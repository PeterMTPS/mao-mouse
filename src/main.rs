//! Mão Mouse: controle o Windows com as mãos, pela webcam.

mod camera;
mod draw;
mod gestures;
mod text;
mod tracker;
mod win;

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

use draw::{Action, CYAN, GREEN, RED, YELLOW};
use gestures::{Controller, Event, HandObs, MouseOut, Settings, TouchOut};
use win::UiEvent;

const HK_PAUSE: i32 = 1;
const HK_QUIT: i32 = 2;
const HK_CALIB: i32 = 3;
const HK_PANEL: i32 = 4;
const HK_VISUAL: i32 = 5;
const DARK_LEVEL: f32 = 45.0;

struct Args {
    camera: usize,
    no_mouse: bool,
    show_cursor: bool,
    keep_console: bool,
    gpu: bool,
    log: Option<String>,
}

fn parse_args() -> Args {
    let mut a = Args { camera: 0, no_mouse: false, show_cursor: false, keep_console: false, gpu: false, log: None };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--camera" => a.camera = it.next().and_then(|s| s.parse().ok()).unwrap_or(0),
            "--sem-mouse" => a.no_mouse = true,
            "--mostrar-cursor" => a.show_cursor = true,
            "--manter-console" => a.keep_console = true,
            "--gpu" => a.gpu = true,
            "--registro" => a.log = it.next(),
            other => println!("Opção desconhecida ignorada: {other}"),
        }
    }
    a
}

/// Pasta com `models/` e `ajustes.json`: a do executável ou, se não tiver os
/// modelos, a atual (útil com `cargo run`).
fn app_dir() -> PathBuf {
    let exe = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    match exe {
        Some(d) if d.join("models").exists() => d,
        _ => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    }
}

fn load_settings(path: &Path) -> Settings {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_settings(path: &Path, s: &Settings) {
    if let Ok(txt) = serde_json::to_string_pretty(s) {
        if let Err(e) = std::fs::write(path, txt) {
            println!("Não consegui salvar os ajustes ({e}).");
        }
    }
}

/// Tabela para clarear a imagem quando o ambiente está escuro (ganho + gama).
fn light_lut(mean: f32) -> Option<[u8; 256]> {
    if mean >= 100.0 {
        return None;
    }
    let gain = (120.0 / mean.max(1.0)).min(3.5);
    let mut lut = [0u8; 256];
    for (i, v) in lut.iter_mut().enumerate() {
        *v = ((i as f32 / 255.0).powf(0.8) * 255.0 * gain.powf(0.85)).min(255.0) as u8;
    }
    Some(lut)
}

/// Uma linha por quadro: tempo, botão apertado, nº de mãos e, para cada mão,
/// confiança, 21 pontos na imagem (x, y) e 21 pontos em 3D (x, y, z em metros).
fn write_log(w: &mut impl Write, t: f64, dets: &[tracker::HandDet], left_down: bool) {
    let mut line = format!("{t:.4},{},{}", left_down as u8, dets.len());
    for d in dets {
        line += &format!(",{:.3}", d.presence);
        for p in &d.pts {
            line += &format!(",{:.1},{:.1}", p[0], p[1]);
        }
        for p in &d.world {
            line += &format!(",{:.5},{:.5},{:.5}", p[0], p[1], p[2]);
        }
    }
    let _ = writeln!(w, "{line}");
}

fn make_hand_windows(hand_px: f32) -> Result<(Vec<win::Layered>, i32), String> {
    let size = (hand_px * 5.5) as i32;
    let wins = (0..2).map(|i| win::Layered::new(size, size, &format!("Mao Mouse - mao {}", i + 1))).collect::<Result<Vec<_>, _>>()?;
    Ok((wins, size))
}

fn main() {
    // usado pelo iniciar.bat depois que o app fecha, caso ele tenha travado
    if std::env::args().nth(1).as_deref() == Some("--restaurar-cursor") {
        win::restore_cursors();
        return;
    }
    let args = parse_args();
    win::dpi_aware();
    win::restore_cursors();
    win::install_safety_nets();
    println!("Mão Mouse: iniciando...");
    if let Err(e) = run(&args) {
        win::emergency_restore();
        win::restore_console();
        eprintln!("\nO Mão Mouse precisou fechar: {e}");
        std::process::exit(1);
    }
}

fn run(args: &Args) -> Result<(), String> {
    let dir = app_dir();
    let models = dir.join("models");
    let settings_path = dir.join("ajustes.json");
    let settings = load_settings(&settings_path);

    let wake = unsafe { windows::Win32::System::Threading::CreateEventW(None, false, false, None) }.map_err(|e| e.to_string())?;
    println!("Abrindo a câmera...");
    let cam = camera::Camera::open(args.camera, wake)
        .map_err(|e| format!("não consegui abrir a câmera {}: {e}. Feche Teams/Zoom/etc. ou tente --camera 1.", args.camera))?;
    println!("Câmera: {} ({}x{}, até {:.0} fps)", cam.info.name, cam.info.w, cam.info.h, cam.info.fps);
    let mut det = tracker::Detector::new(&models, args.gpu)
        .map_err(|e| format!("não consegui carregar os modelos de mão em {}: {e}", models.display()))?;
    println!("Reconhecimento no {}.", det.backend);

    let (sw, sh) = win::screen_size();
    let mouse: Box<dyn MouseOut> = if args.no_mouse { Box::new(win::DryMouse::new()) } else { Box::new(win::WinMouse) };
    let touch: Option<Box<dyn TouchOut>> = if args.no_mouse {
        Some(Box::new(win::DryTouch))
    } else {
        let t = win::WinTouch::new();
        if t.ok {
            Some(Box::new(t))
        } else {
            println!("Aviso: este Windows não aceita toque simulado; o zoom com as duas mãos fica desligado.");
            None
        }
    };
    let mut hider = if args.no_mouse || args.show_cursor { None } else { Some(win::CursorHider::new()) };
    let mut ctrl = Controller::new(mouse, touch, sw as f32, sh as f32, settings, win::double_click_time());
    let mut fonts = text::Fonts::load();
    let (mut hand_wins, mut ov) = make_hand_windows(ctrl.hand_px())?;
    let mut toast_win = win::Layered::new((sw as f32 * 0.8) as i32, (sh as f32 * 0.3) as i32, "Mao Mouse - aviso")?;
    let mut toast = draw::Toast::new((sh as f32 / 1080.0).max(0.75));
    let mut panel = win::Panel::new(draw::PANEL_W as i32, draw::PANEL_H as i32)?;
    let failed = panel.register_hotkeys(&[(HK_PAUSE, win::VK_F8_, "F8"), (HK_QUIT, win::VK_F8_, "Shift+F8"),
                                          (HK_CALIB, win::VK_F9_, "F9"), (HK_PANEL, win::VK_F7_, "F7"), (HK_VISUAL, win::VK_F6_, "F6")]);
    if !failed.is_empty() {
        println!("Aviso: outro programa já usa {}. Use os botões do painel.", failed.join(", "));
    }

    let start = Instant::now();
    let now = || start.elapsed().as_secs_f64();
    toast.show("Mão Mouse ligado", Some("Mostre a mão para a câmera · F8 pausa · Shift+F8 fecha"), 5.0, None, GREEN, now());
    println!("Tela {sw}x{sh}. Mostre a mão para a câmera.");
    println!("F6 visual · F7 painel · F8 pausa · F9 calibra · Shift+F8 fecha");
    if args.no_mouse {
        println!("Modo --sem-mouse: o mouse não será movido.");
    }
    if !args.keep_console {
        win::minimize_console();
    }

    let mut log = match &args.log {
        Some(path) => Some(BufWriter::new(File::create(path).map_err(|e| format!("não consegui criar {path}: {e}"))?)),
        None => None,
    };
    let mut auto_calib = !ctrl.settings.calibrated;
    let mut lut: Option<[u8; 256]> = None;
    let mut frames = 0u64;
    let (mut fps, mut ms, mut prev_t) = (0.0f32, 0.0f32, now());
    let (mut dark, mut dark_warned, mut next_top) = (false, -1e9, 0.0);
    let mut origin = [(0i32, 0i32); 2];
    let mut touch_tips = 2;
    let mut quit = false;

    while !quit {
        win::wait_and_pump(wake, 33);
        let t = now();

        let mut actions = vec![];
        for ev in win::take_events() {
            match ev {
                UiEvent::Hotkey(HK_PAUSE) | UiEvent::Char('p' | 'P') => actions.push(Action::Pausar),
                UiEvent::Hotkey(HK_QUIT) | UiEvent::Close | UiEvent::Char('q' | 'Q') => actions.push(Action::Sair),
                UiEvent::Hotkey(HK_CALIB) | UiEvent::Char('c' | 'C') => actions.push(Action::Calibrar),
                UiEvent::Hotkey(HK_PANEL) => actions.push(Action::Esconder),
                UiEvent::Hotkey(HK_VISUAL) | UiEvent::Char('v' | 'V') => actions.push(Action::Visual),
                UiEvent::Key(k) if k == win::VK_ESCAPE_ => actions.push(Action::Sair),
                UiEvent::Click(x, y) => {
                    let (x, y) = (x as f32, y as f32);
                    for ((bx, by, bw, bh), a, _) in draw::panel_buttons() {
                        if x >= bx && x <= bx + bw && y >= by && y <= by + bh {
                            actions.push(a);
                        }
                    }
                }
                UiEvent::Char(c @ ('+' | '=' | '-' | '_')) => {
                    let pct = ctrl.change_sensitivity(if c == '+' || c == '=' { 0.05 } else { -0.05 });
                    toast.show(&format!("Sensibilidade {pct}%"), Some("+ / - no painel"), 1.5, None, GREEN, t);
                }
                UiEvent::Char(c @ ('[' | ']')) => {
                    let pct = ctrl.change_hand_size(if c == ']' { 1.15 } else { 1.0 / 1.15 });
                    toast.show(&format!("Tamanho da mão {pct}%"), Some("[ / ] no painel"), 1.5, None, GREEN, t);
                }
                _ => {}
            }
        }
        for a in actions {
            match a {
                Action::Sair => quit = true,
                Action::Pausar => {
                    ctrl.set_paused(!ctrl.paused);
                    if ctrl.paused {
                        toast.show("Pausado", Some("F8 para voltar a usar as mãos"), 3.0, None, GREEN, t);
                    } else {
                        toast.show("Mão Mouse ativo", None, 1.5, None, GREEN, t);
                    }
                }
                Action::Calibrar => {
                    if ctrl.calibrating() { ctrl.cancel_calibration() } else { ctrl.start_calibration(t) }
                }
                Action::Visual => {
                    let v = ctrl.cycle_visual();
                    toast.show(&format!("Visual: {}", v.name()), Some("F6 troca de novo"), 1.8, None, GREEN, t);
                }
                Action::Esconder => {
                    let show = !panel.shown;
                    panel.show(show);
                    if !show {
                        toast.show("Painel escondido", Some("F7 mostra de novo"), 2.5, None, GREEN, t);
                    }
                }
            }
        }
        if quit || win::QUIT.load(Ordering::SeqCst) {
            break;
        }
        if cam.failed.load(Ordering::SeqCst) {
            return Err("a câmera parou de enviar imagens".into());
        }

        let Some(mut frame) = cam.take() else {
            toast.update(t, &mut fonts, &mut toast_win, sw, sh);
            continue;
        };
        frames += 1;
        let (fw, fh) = (frame.w, frame.h);

        // brilho médio (amostrado) a cada 10 quadros
        if frames % 10 == 1 {
            let step = 997;
            let n = frame.rgb.len() / step;
            let mean = frame.rgb.iter().step_by(step).map(|&v| v as f32).sum::<f32>() / n.max(1) as f32;
            dark = mean < DARK_LEVEL;
            lut = light_lut(mean);
            if dark && t - dark_warned > 90.0 {
                toast.show("Pouca luz", Some("Acenda uma luz de frente para você: a câmera vê melhor as mãos"), 5.0, None, YELLOW, t);
                dark_warned = t;
            }
        }
        if let Some(l) = &lut {
            for v in frame.rgb.iter_mut() {
                *v = l[*v as usize];
            }
        }

        let t0 = Instant::now();
        let dets = det.process(&tracker::Image { w: fw, h: fh, rgb: &frame.rgb })?;
        ms = ms * 0.9 + t0.elapsed().as_secs_f32() * 1000.0 * 0.1;
        let obs: Vec<HandObs> = dets
            .iter()
            .map(|d| {
                let mut pts = [(0.0, 0.0); 21];
                for (k, p) in d.pts.iter().enumerate() {
                    pts[k] = (p[0], p[1]);
                }
                HandObs { pts, world: Some(d.world), presence: d.presence }
            })
            .collect();
        if !obs.is_empty() && auto_calib && !ctrl.paused {
            ctrl.start_calibration(t);
            auto_calib = false;
        }
        ctrl.update(&obs, fw as f32, fh as f32, t);
        if let Some(w) = log.as_mut() {
            write_log(w, t, &dets, ctrl.mouse.left_is_down());
            if frames % 30 == 0 {
                let _ = w.flush(); // não perde o registro se o app travar
            }
        }

        for ev in ctrl.pop_events() {
            match ev {
                Event::CalibDone { on_i, off_i, on_m, off_m } => {
                    toast.show("Pronto! Clique ajustado para a sua mão", Some("F9 calibra de novo"), 3.0, None, GREEN, t);
                    println!("Calibrado: indicador {on_i:.2}/{off_i:.2}, médio {on_m:.2}/{off_m:.2}");
                }
                Event::CalibFail => toast.show("Não consegui calibrar", Some("Mais luz ajuda. Aperte F9 para tentar de novo"), 4.0, None, RED, t),
                Event::CalibCancel => toast.show("Calibração cancelada", Some("Usando os ajustes anteriores"), 2.5, None, GREEN, t),
                Event::TouchStart if touch_tips > 0 => {
                    touch_tips -= 1;
                    toast.show("Toque com as duas mãos", Some("Afaste ou aproxime as mãos para dar zoom"), 2.5, None, CYAN, t);
                }
                _ => {}
            }
        }
        if let Some(st) = ctrl.calibration_status(t) {
            let text = if obs.is_empty() { "Mostre a mão para a câmera" } else { st.text };
            toast.show(&format!("Calibração {}/{}", st.step, st.total), Some(text), 0.6, Some(st.progress), YELLOW, t);
        }
        if ctrl.settings_dirty {
            save_settings(&settings_path, &ctrl.settings);
            ctrl.settings_dirty = false;
            if (ctrl.hand_px() * 5.5) as i32 != ov {
                (hand_wins, ov) = make_hand_windows(ctrl.hand_px())?;
            }
        }

        if let Some(h) = hider.as_mut() {
            h.set_hidden(ctrl.hand_active(t));
        }
        let visual = ctrl.settings.visual;
        let fref = draw::FrameRef { w: fw, h: fh, rgb: &frame.rgb };
        for i in 0..2 {
            let v = &ctrl.hands[i].view;
            let win_ = &mut hand_wins[i];
            if !(v.visible && v.hand.is_some()) {
                win_.hide();
                continue;
            }
            if v.fresh {
                let hand = v.hand.unwrap();
                let cx = hand.iter().map(|p| p.0).sum::<f32>() / 21.0;
                let cy = hand.iter().map(|p| p.1).sum::<f32>() / 21.0;
                origin[i] = ((cx - ov as f32 / 2.0) as i32, (cy - ov as f32 / 2.0) as i32);
                let (bw, bh) = (win_.w as usize, win_.h as usize);
                draw::draw_hand(win_.buf(), bw, bh, origin[i].0 as f32, origin[i].1 as f32, v, t, visual, Some(&fref));
            }
            // mão não vista neste quadro: a última imagem vai sumindo
            win_.present(origin[i].0, origin[i].1, (255.0 * v.fade) as u8, None);
        }
        toast.update(t, &mut fonts, &mut toast_win, sw, sh);

        if panel.shown {
            let hands: Vec<[gestures::P2; 21]> = obs.iter().map(|o| o.pts).collect();
            let info = draw::PanelInfo { fps, ms, backend: det.backend, dark, camera: &cam.info.name };
            panel.set_image(draw::render_panel(&mut fonts, &fref, &ctrl, &hands, &info));
        }
        if t >= next_top {
            // o Windows às vezes põe a barra de tarefas por cima das janelas "topmost"
            for w in &hand_wins {
                w.keep_on_top();
            }
            toast_win.keep_on_top();
            next_top = t + 0.5;
        }
        let inst = 1.0 / ((t - prev_t) as f32).max(1e-3);
        fps = if fps == 0.0 { inst } else { fps * 0.9 + inst * 0.1 };
        prev_t = t;
    }

    ctrl.release_all();
    if let Some(h) = hider.as_mut() {
        h.set_hidden(false);
    }
    Ok(())
}
