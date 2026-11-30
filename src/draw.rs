//! Desenho do Mão Mouse: as mãos na tela (mão real recortada da câmera,
//! esqueleto ou só a mira), os avisos e o painel com a câmera.
//!
//! Todas as imagens são BGRA com alfa pré-multiplicado (o formato que o
//! Windows usa nas janelas transparentes). O tiny-skia desenha em RGBA; para
//! sair BGRA basta passar as cores com vermelho e azul trocados (`col`).

use tiny_skia::{Color, FillRule, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, PixmapMut, Stroke, Transform};

use crate::gestures::{BONES, Controller, Mode, P2, PULSE_TIME, PulseKind, Role, TIPS, View, Visual, clamp};
use crate::text::Fonts;

pub type Rgb = (u8, u8, u8);
pub const WHITE: Rgb = (255, 255, 255);
pub const INK: Rgb = (28, 32, 38);
pub const SKY: Rgb = (150, 214, 255);
pub const GREEN: Rgb = (60, 215, 110);
pub const ORANGE: Rgb = (255, 165, 0);
pub const PURPLE: Rgb = (175, 95, 235);
pub const CYAN: Rgb = (40, 205, 235);
pub const YELLOW: Rgb = (255, 215, 40);
pub const RED: Rgb = (255, 95, 95);
pub const GRAY: Rgb = (175, 175, 175);
const RIM: Rgb = (170, 232, 255);
const REAL_OPACITY: f32 = 0.88;

fn col(c: Rgb, a: f32) -> Color {
    Color::from_rgba8(c.2, c.1, c.0, (clamp(a, 0.0, 1.0) * 255.0) as u8)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = clamp(t, 0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

fn bgra(c: Rgb, a: u8) -> [u8; 4] {
    [c.2, c.1, c.0, a]
}

fn paint(c: Rgb, a: f32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(col(c, a));
    p.anti_alias = true;
    p
}

fn circle(pm: &mut PixmapMut, p: P2, r: f32, c: Rgb, a: f32) {
    if let Some(path) = PathBuilder::from_circle(p.0, p.1, r.max(0.5)) {
        pm.fill_path(&path, &paint(c, a), FillRule::Winding, Transform::identity(), None);
    }
}

fn ring(pm: &mut PixmapMut, p: P2, r: f32, width: f32, c: Rgb, a: f32) {
    if let Some(path) = PathBuilder::from_circle(p.0, p.1, r.max(0.5)) {
        pm.stroke_path(&path, &paint(c, a), &Stroke { width, ..Default::default() }, Transform::identity(), None);
    }
}

fn polyline(pm: &mut PixmapMut, segs: &[(P2, P2)], width: f32, c: Rgb, a: f32) {
    let mut pb = PathBuilder::new();
    for &(p, q) in segs {
        pb.move_to(p.0, p.1);
        pb.line_to(q.0, q.1);
    }
    if let Some(path) = pb.finish() {
        let st = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
        pm.stroke_path(&path, &paint(c, a), &st, Transform::identity(), None);
    }
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = r * 0.4477; // curva parecida com um arco de círculo
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + k, x + k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn fill_rrect(pm: &mut PixmapMut, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgb, a: f32) {
    if let Some(p) = rounded_rect(x, y, w, h, r) {
        pm.fill_path(&p, &paint(c, a), FillRule::Winding, Transform::identity(), None);
    }
}

/// Quadro da câmera (RGB) para desenhar.
pub struct FrameRef<'a> {
    pub w: usize,
    pub h: usize,
    pub rgb: &'a [u8],
}

impl FrameRef<'_> {
    fn bilinear(&self, x: f32, y: f32) -> (f32, f32, f32) {
        let x = clamp(x, 0.0, (self.w - 1) as f32);
        let y = clamp(y, 0.0, (self.h - 1) as f32);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (ax, ay) = (x - x0 as f32, y - y0 as f32);
        let px = |xx: usize, yy: usize, c: usize| self.rgb[(yy * self.w + xx) * 3 + c] as f32;
        let ch = |c| {
            let top = px(x0, y0, c) * (1.0 - ax) + px(x1, y0, c) * ax;
            let bot = px(x0, y1, c) * (1.0 - ax) + px(x1, y1, c) * ax;
            top * (1.0 - ay) + bot * ay
        };
        (ch(0), ch(1), ch(2))
    }
}

/// Desfoque rápido (média móvel) numa máscara de 8 bits.
fn box_blur(m: &mut [u8], w: usize, h: usize, r: usize) {
    if r == 0 {
        return;
    }
    let mut tmp = vec![0u8; m.len()];
    let win = (2 * r + 1) as u32;
    for y in 0..h {
        let row = &m[y * w..(y + 1) * w];
        let mut sum: u32 = 0;
        for i in 0..=r.min(w - 1) {
            sum += row[i] as u32;
        }
        for x in 0..w {
            tmp[y * w + x] = (sum / win) as u8;
            if x + r + 1 < w {
                sum += row[x + r + 1] as u32;
            }
            if x >= r {
                sum -= row[x - r] as u32;
            }
        }
    }
    for x in 0..w {
        let mut sum: u32 = 0;
        for i in 0..=r.min(h - 1) {
            sum += tmp[i * w + x] as u32;
        }
        for y in 0..h {
            m[y * w + x] = (sum / win) as u8;
            if y + r + 1 < h {
                sum += tmp[(y + r + 1) * w + x] as u32;
            }
            if y >= r {
                sum -= tmp[(y - r) * w + x] as u32;
            }
        }
    }
}

/// Desenha uma mão (e o ponto de clique) em `buf` (bw x bh), cujo canto
/// superior esquerdo fica em (ox, oy) na tela.
#[allow(clippy::too_many_arguments)]
pub fn draw_hand(buf: &mut [u8], bw: usize, bh: usize, ox: f32, oy: f32, v: &View, now: f64, visual: Visual, frame: Option<&FrameRef>) {
    buf.fill(0);
    let Some(hand) = v.hand else { return };
    let pw: Vec<P2> = hand.iter().map(|p| (p.0 - ox, p.1 - oy)).collect();
    let t = (v.palm * 0.085).round().max(3.0);

    if visual == Visual::Real {
        if let Some(f) = frame {
            real_hand(buf, bw, bh, ox, oy, v, f);
        }
    }
    let Some(mut pm) = PixmapMut::from_bytes(buf, bw as u32, bh as u32) else { return };
    match visual {
        Visual::Real => tip_feedback(&mut pm, &pw, t, v),
        Visual::Esqueleto => skeleton(&mut pm, &pw, t, v),
        Visual::Mira => {}
    }

    // destaque dos dedos durante a calibração
    if let Some(c) = &v.calib {
        if c.ready {
            let targets: &[usize] = match c.name {
                "aberta" => &TIPS,
                "indicador" => &[4, 8],
                _ => &[4, 12],
            };
            let wave = 0.5 + 0.5 * (now * 7.0).sin() as f32;
            for &i in targets {
                ring(&mut pm, pw[i], t * 0.62 * (2.0 + 0.6 * wave), 2.5, YELLOW, 0.95);
            }
        }
    }

    let r = v.palm * 0.17;
    if let Some(cur) = v.cursor {
        let c = (cur.0 - ox, cur.1 - oy);
        if v.mode == Mode::Rolagem {
            scroll_indicator(&mut pm, c, r, v.scroll);
        } else {
            pointer(&mut pm, c, r, v);
        }
    }
    for &(t0, kind, pos) in &v.pulses {
        let k = clamp(((now - t0) / PULSE_TIME) as f32, 0.0, 1.0);
        let color = if kind == PulseKind::Left { GREEN } else { PURPLE };
        ring(&mut pm, (pos.0 - ox, pos.1 - oy), r * (1.0 + 1.6 * k), 3.0, color, 0.9 * (1.0 - k));
    }
}

/// Recorta a mão da imagem da câmera (máscara no formato da mão, feita com os
/// 21 pontos) e a põe na tela, translúcida, com uma borda de luz.
fn real_hand(buf: &mut [u8], bw: usize, bh: usize, ox: f32, oy: f32, v: &View, f: &FrameRef) {
    let (s, tx, ty) = v.xform;
    let pts = v.cam_pts;
    let palm = v.palm_cam.max(20.0);
    let (mut dx, mut dy) = (pts[0].0 - pts[9].0, pts[0].1 - pts[9].1);
    let n = (dx * dx + dy * dy).sqrt().max(1e-3);
    dx /= n;
    dy /= n;
    let fore = (pts[0].0 + dx * 0.8 * palm, pts[0].1 + dy * 0.8 * palm);
    let (ex, ey) = (tx - ox, ty - oy); // janela: X = s*x + ex
    let q = |p: P2| (s * p.0 + ex, s * p.1 + ey);
    let sp = palm * s; // palma na tela
    let pad = 0.35 * sp;
    let all: Vec<P2> = pts.iter().map(|&p| q(p)).chain(std::iter::once(q(fore))).collect();
    let (mut lx, mut hx, mut ly, mut hy) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for p in &all {
        lx = lx.min(p.0);
        hx = hx.max(p.0);
        ly = ly.min(p.1);
        hy = hy.max(p.1);
    }
    let x0 = (lx - pad).floor().max(0.0) as i32;
    let x1 = ((hx + pad).ceil() as i32).min(bw as i32);
    let y0 = (ly - pad).floor().max(0.0) as i32;
    let y1 = ((hy + pad).ceil() as i32).min(bh as i32);
    if x1 - x0 < 4 || y1 - y0 < 4 {
        return;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let Some(mut mask) = Mask::new(w as u32, h as u32) else { return };
    let tr = Transform::from_translate(-x0 as f32, -y0 as f32);
    let mut pb = PathBuilder::new();
    for (k, &i) in [0usize, 1, 2, 5, 9, 13, 17].iter().enumerate() {
        let p = q(pts[i]);
        if k == 0 { pb.move_to(p.0, p.1) } else { pb.line_to(p.0, p.1) }
    }
    pb.close();
    if let Some(path) = pb.finish() {
        mask.fill_path(&path, FillRule::Winding, true, tr);
    }
    let fill_stroke = |mask: &mut Mask, segs: &[(P2, P2)], width: f32| {
        let mut pb = PathBuilder::new();
        for &(a, b) in segs {
            pb.move_to(a.0, a.1);
            pb.line_to(b.0, b.1);
        }
        let st = Stroke { width: width.max(1.0), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
        if let Some(path) = pb.finish().and_then(|p| p.stroke(&st, 1.0)) {
            mask.fill_path(&path, FillRule::Winding, true, tr);
        }
    };
    let thumb: Vec<(P2, P2)> = BONES.iter().filter(|b| b.1 <= 4).map(|&(a, b)| (q(pts[a]), q(pts[b]))).collect();
    let rest: Vec<(P2, P2)> = BONES.iter().filter(|b| b.1 > 4).map(|&(a, b)| (q(pts[a]), q(pts[b]))).collect();
    fill_stroke(&mut mask, &thumb, 0.24 * sp);
    fill_stroke(&mut mask, &rest, 0.21 * sp);
    fill_stroke(&mut mask, &[(q(pts[0]), q(fore))], 0.75 * sp);

    let mut sil = mask.data().to_vec();
    let r = (0.045 * sp).round().max(1.0) as usize;
    box_blur(&mut sil, w, h, r);
    box_blur(&mut sil, w, h, r);
    let mut wide = sil.clone();
    box_blur(&mut wide, w, h, 2 * r);
    box_blur(&mut wide, w, h, 2 * r);

    let qw = q(pts[0]);
    let fore_len = 0.8 * sp;
    for yy in 0..h {
        let yw = (y0 + yy as i32) as f32 + 0.5;
        for xx in 0..w {
            let i = yy * w + xx;
            let (sv, wv) = (sil[i] as f32 / 255.0, wide[i] as f32 / 255.0);
            if sv < 0.004 && wv < 0.004 {
                continue;
            }
            let xw = (x0 + xx as i32) as f32 + 0.5;
            let along = ((xw - qw.0) * dx + (yw - qw.1) * dy) / fore_len;
            let fade = clamp(1.0 - along, 0.0, 1.0);
            let a = sv * fade * REAL_OPACITY;
            let g = clamp((wv - sv).max(0.0) * 1.8, 0.0, 1.0) * fade * 0.8; // brilho por fora
            if a < 0.004 && g < 0.004 {
                continue;
            }
            let (r_, g_, b_) = f.bilinear((xw - ex) / s - 0.5, (yw - ey) / s - 0.5);
            let o = ((y0 as usize + yy) * bw + x0 as usize + xx) * 4;
            let inv = 1.0 - g;
            buf[o] = (RIM.2 as f32 * g + b_ * a * inv) as u8;
            buf[o + 1] = (RIM.1 as f32 * g + g_ * a * inv) as u8;
            buf[o + 2] = (RIM.0 as f32 * g + r_ * a * inv) as u8;
            buf[o + 3] = (255.0 * (g + a * inv)) as u8;
        }
    }
}

/// Na mão real: pontinhos nas pontas do polegar/indicador/médio que acendem
/// conforme a pinça se aproxima.
fn tip_feedback(pm: &mut PixmapMut, p: &[P2], t: f32, v: &View) {
    let accent = if v.touching || v.role == Role::Segunda { CYAN } else if v.dragging { ORANGE } else { GREEN };
    let (pi, pmid) = (v.progress_i, v.progress_m);
    let thumb_c = if pi >= pmid { accent } else { PURPLE };
    for (i, mut prog, c) in [(4usize, pi.max(pmid), thumb_c), (8, pi, accent), (12, pmid, PURPLE)] {
        if (v.pressed || v.touching) && (i == 4 || i == 8) {
            prog = 1.0;
        }
        if prog > 0.1 {
            circle(pm, p[i], t * (0.35 + 0.35 * prog), c, 0.5 + 0.45 * prog);
        }
    }
}

fn skeleton(pm: &mut PixmapMut, p: &[P2], t: f32, v: &View) {
    let poly = [0usize, 1, 2, 5, 9, 13, 17];
    let mut pb = PathBuilder::new();
    for (k, &i) in poly.iter().enumerate() {
        if k == 0 { pb.move_to(p[i].0, p[i].1) } else { pb.line_to(p[i].0, p[i].1) }
    }
    pb.close();
    if let Some(path) = pb.finish() {
        pm.fill_path(&path, &paint(WHITE, 0.16), FillRule::Winding, Transform::identity(), None);
    }
    let segs: Vec<(P2, P2)> = BONES.iter().map(|&(a, b)| (p[a], p[b])).collect();
    polyline(pm, &segs, t + 4.0, INK, 0.45);
    polyline(pm, &segs, t, WHITE, 0.82);
    for (i, &q) in p.iter().enumerate() {
        if !TIPS.contains(&i) {
            circle(pm, q, t * 0.42, SKY, 0.92);
        }
    }
    let accent = if v.touching || v.role == Role::Segunda { CYAN } else if v.dragging { ORANGE } else { GREEN };
    let (pi, pmid) = (v.progress_i, v.progress_m);
    for &i in &TIPS {
        let (mut c, mut grow) = (SKY, 0.0);
        if i == 8 || (i == 4 && pi >= pmid) {
            c = mix(SKY, accent, pi);
            grow = pi;
        } else if i == 4 || i == 12 {
            c = mix(SKY, PURPLE, pmid);
            grow = pmid;
        }
        if (v.pressed || v.touching) && (i == 4 || i == 8) {
            c = accent;
            grow = 1.0;
        }
        circle(pm, p[i], t * 0.62 * (1.0 + 0.35 * grow), c, 0.96);
    }
}

fn pointer(pm: &mut PixmapMut, c: P2, r: f32, v: &View) {
    let p = v.progress_i.max(v.progress_m);
    let second = v.role == Role::Segunda && !v.touching;
    let rr = r * (1.0 - 0.3 * p) * if second { 0.85 } else { 1.0 };
    let accent = if v.touching || second {
        CYAN
    } else if v.dragging {
        ORANGE
    } else if v.progress_m > v.progress_i {
        PURPLE
    } else {
        GREEN
    };
    if v.pressed || v.touching {
        circle(pm, c, rr * 0.95, accent, 0.94);
    } else if p > 0.0 {
        circle(pm, c, rr * 0.85 * p, accent, 0.85);
    }
    ring(pm, c, rr, 5.0, INK, 0.62);
    ring(pm, c, rr, 2.0, WHITE, if second { 0.66 } else { 0.98 });
    if !(v.pressed || v.touching) {
        circle(pm, c, 2.2, INK, 0.8);
        circle(pm, c, 1.4, WHITE, 1.0);
    }
}

fn scroll_indicator(pm: &mut PixmapMut, c: P2, r: f32, amount: f32) {
    let h = r * 2.3;
    polyline(pm, &[((c.0, c.1 - h), (c.0, c.1 + h))], r * 1.5, INK, 0.72);
    polyline(pm, &[((c.0, c.1 - h), (c.0, c.1 + h))], r * 1.1, CYAN, 0.28);
    for dir in [1.0f32, -1.0] {
        let active = amount * dir > 0.02;
        let size = if active { r * (0.55 + 0.45 * amount.abs()) } else { r * 0.45 };
        let apex = c.1 - dir * h * 0.92;
        let base = apex + dir * size;
        let half = size * 0.85;
        let mut pb = PathBuilder::new();
        pb.move_to(c.0, apex);
        pb.line_to(c.0 - half, base);
        pb.line_to(c.0 + half, base);
        pb.close();
        if let Some(path) = pb.finish() {
            let (color, a) = if active { (CYAN, 1.0) } else { (WHITE, 0.6) };
            pm.fill_path(&path, &paint(color, a), FillRule::Winding, Transform::identity(), None);
        }
    }
    circle(pm, c, r * 0.28, WHITE, 0.92);
}

/// Aviso em forma de pílula escura com texto e barra de progresso opcional.
pub fn render_toast(fonts: &mut Fonts, title: &str, subtitle: Option<&str>, progress: Option<f32>, accent: Rgb, scale: f32) -> (Vec<u8>, usize, usize) {
    let (ts, ss) = (26.0 * scale, 19.0 * scale);
    let (pad_x, pad_y, gap) = (28.0 * scale, 14.0 * scale, 3.0 * scale);
    let (bar_gap, bar_h) = (10.0 * scale, (6.0 * scale).max(4.0));
    let tw = fonts.width(title, ts, true);
    let sw = subtitle.map(|s| fonts.width(s, ss, false)).unwrap_or(0.0);
    let content = tw.max(sw).max(if progress.is_some() { 280.0 * scale } else { 0.0 });
    let w = (content + 2.0 * pad_x).ceil() as usize;
    let mut h = 2.0 * pad_y + fonts.line_height(ts, true);
    if subtitle.is_some() {
        h += gap + fonts.line_height(ss, false);
    }
    if progress.is_some() {
        h += bar_gap + bar_h;
    }
    let h = h.ceil() as usize;
    let mut buf = vec![0u8; w * h * 4];
    if let Some(mut pm) = PixmapMut::from_bytes(&mut buf, w as u32, h as u32) {
        fill_rrect(&mut pm, 0.0, 0.0, w as f32, h as f32, 20.0 * scale, INK, 0.9);
    }
    let mut y = pad_y;
    fonts.draw(&mut buf, w, h, (w as f32 - tw) / 2.0, y, title, ts, bgra(WHITE, 255), true);
    y += fonts.line_height(ts, true);
    if let Some(s) = subtitle {
        y += gap;
        fonts.draw(&mut buf, w, h, (w as f32 - sw) / 2.0, y, s, ss, bgra((228, 228, 228), 255), false);
        y += fonts.line_height(ss, false);
    }
    if let Some(p) = progress {
        y += bar_gap;
        if let Some(mut pm) = PixmapMut::from_bytes(&mut buf, w as u32, h as u32) {
            let (x0, x1) = (pad_x, w as f32 - pad_x);
            fill_rrect(&mut pm, x0, y, x1 - x0, bar_h, bar_h / 2.0, WHITE, 0.25);
            if p > 0.01 {
                fill_rrect(&mut pm, x0, y, (x1 - x0) * clamp(p, 0.0, 1.0), bar_h, bar_h / 2.0, accent, 1.0);
            }
        }
    }
    (buf, w, h)
}

/// Avisos no alto da tela, com sumiço suave.
pub struct Toast {
    content: Option<(String, Option<String>, Option<i32>, Rgb)>,
    until: f64,
    shown: Option<(String, Option<String>, Option<i32>, Rgb)>,
    alpha: i32,
    size: (i32, i32),
    pub scale: f32,
}

impl Toast {
    pub fn new(scale: f32) -> Self {
        Toast { content: None, until: 0.0, shown: None, alpha: -1, size: (0, 0), scale }
    }

    pub fn show(&mut self, title: &str, subtitle: Option<&str>, secs: f64, progress: Option<f32>, accent: Rgb, now: f64) {
        self.content = Some((title.to_string(), subtitle.map(|s| s.to_string()), progress.map(|p| (p * 100.0) as i32), accent));
        self.until = now + secs;
    }

    pub fn update(&mut self, now: f64, fonts: &mut Fonts, win: &mut crate::win::Layered, screen_w: i32, screen_h: i32) {
        let Some(content) = self.content.clone() else { return };
        let remaining = self.until - now;
        let alpha = if remaining > 0.0 { 255 } else { (255.0 * clamp((1.0 + remaining / 0.35) as f32, 0.0, 1.0)) as i32 };
        if alpha <= 0 {
            win.hide();
            self.content = None;
            self.shown = None;
            return;
        }
        if self.shown.as_ref() != Some(&content) {
            let (title, sub, prog, accent) = &content;
            let (img, w, h) = render_toast(fonts, title, sub.as_deref(), prog.map(|p| p as f32 / 100.0), *accent, self.scale);
            let (ww, wh) = (win.w as usize, win.h as usize);
            let buf = win.buf();
            let (cw, ch) = (w.min(ww), h.min(wh));
            for y in 0..ch {
                buf[y * ww * 4..y * ww * 4 + cw * 4].copy_from_slice(&img[y * w * 4..y * w * 4 + cw * 4]);
            }
            self.size = (cw as i32, ch as i32);
            self.shown = Some(content);
            self.alpha = -1;
        }
        if alpha != self.alpha {
            let (w, h) = self.size;
            win.present((screen_w - w) / 2, (screen_h as f32 * 0.035) as i32, alpha as u8, Some((w, h)));
            self.alpha = alpha;
        }
    }
}

pub const PANEL_W: usize = 440;
pub const PANEL_H: usize = 414;
const PREVIEW_H: usize = 248;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Pausar,
    Calibrar,
    Visual,
    Esconder,
    Sair,
}

pub struct PanelInfo<'a> {
    pub fps: f32,
    pub ms: f32,
    pub backend: &'a str,
    pub dark: bool,
    pub camera: &'a str,
}

pub fn panel_buttons() -> Vec<((f32, f32, f32, f32), Action, &'static str)> {
    let labels = [(Action::Pausar, "Pausar (F8)"), (Action::Calibrar, "Calibrar (F9)"), (Action::Visual, "Visual (F6)"),
                  (Action::Esconder, "Esconder (F7)"), (Action::Sair, "Sair")];
    let (x0, y, gap, h) = (8.0, 318.0, 6.0, 38.0);
    let w = (PANEL_W as f32 - 2.0 * x0 - gap * 4.0) / 5.0;
    labels.iter().enumerate().map(|(i, &(a, l))| ((x0 + i as f32 * (w + gap), y, w, h), a, l)).collect()
}

/// Imagem do painel: câmera com os pontos das mãos, estado, medidores, botões e ajuda.
pub fn render_panel(fonts: &mut Fonts, frame: &FrameRef, ctrl: &Controller, hands: &[[P2; 21]], info: &PanelInfo) -> Vec<u8> {
    let (w, h) = (PANEL_W, PANEL_H);
    let mut buf = vec![0u8; w * h * 4];
    // fundo
    for px in buf.chunks_exact_mut(4) {
        px.copy_from_slice(&[38, 32, 28, 255]);
    }
    // câmera (encaixada em 440 x 248)
    let k = (w as f32 / frame.w as f32).min(PREVIEW_H as f32 / frame.h as f32);
    let (dw, dh) = ((frame.w as f32 * k) as usize, (frame.h as f32 * k) as usize);
    let (offx, offy) = ((w - dw) / 2, (PREVIEW_H - dh) / 2);
    for y in 0..dh {
        let sy = ((y as f32 + 0.5) / k) as usize;
        for x in 0..dw {
            let sx = ((x as f32 + 0.5) / k) as usize;
            let s = (sy.min(frame.h - 1) * frame.w + sx.min(frame.w - 1)) * 3;
            let o = ((y + offy) * w + x + offx) * 4;
            buf[o] = frame.rgb[s + 2];
            buf[o + 1] = frame.rgb[s + 1];
            buf[o + 2] = frame.rgb[s];
        }
    }
    let to_p = |p: P2| (offx as f32 + p.0 * k, offy as f32 + p.1 * k);
    if let Some(mut pm) = PixmapMut::from_bytes(&mut buf, w as u32, h as u32) {
        let (rx, ry, rw, rh) = ctrl.region(frame.w as f32, frame.h as f32);
        let (a, b) = (to_p((rx, ry)), to_p((rx + rw, ry + rh)));
        let rect = [(a, (b.0, a.1)), ((b.0, a.1), b), (b, (a.0, b.1)), ((a.0, b.1), a)];
        polyline(&mut pm, &rect, 1.5, ORANGE, 0.9);
        for hp in hands {
            let segs: Vec<(P2, P2)> = BONES.iter().map(|&(i, j)| (to_p(hp[i]), to_p(hp[j]))).collect();
            polyline(&mut pm, &segs, 2.0, WHITE, 0.9);
            for &p in hp.iter() {
                circle(&mut pm, to_p(p), 2.2, SKY, 1.0);
            }
        }
        if let (Some(m), true) = (&ctrl.main().m, ctrl.main().fresh) {
            circle(&mut pm, to_p(m.anchor), 4.0, ORANGE, 1.0);
        }
        // barra de cima
        fill_rrect(&mut pm, 0.0, 0.0, w as f32, 28.0, 0.0, INK, 0.72);
        // botões
        for (r, a, _) in panel_buttons() {
            let (bx, by, bw, bh) = r;
            let c = if a == Action::Sair { (120, 45, 45) } else { (58, 64, 74) };
            fill_rrect(&mut pm, bx, by, bw, bh, 8.0, c, 1.0);
        }
    }
    // textos da barra de cima
    let mode = if ctrl.paused { Mode::Pausado } else { ctrl.view().mode };
    let color = match mode {
        Mode::SemMao => RED,
        Mode::Arrastando => ORANGE,
        Mode::Rolagem | Mode::Toque => CYAN,
        Mode::Pausado => GRAY,
        Mode::Calibrando => YELLOW,
        _ => GREEN,
    };
    fonts.draw(&mut buf, w, h, 10.0, 3.0, mode.label(), 17.0, bgra(color, 255), true);
    let right = format!("{} mão(s) · {:.0} fps · {:.0} ms", hands.len(), info.fps, info.ms);
    let rw_ = fonts.width(&right, 13.0, false);
    fonts.draw(&mut buf, w, h, w as f32 - rw_ - 10.0, 6.0, &right, 13.0, bgra((215, 215, 215), 255), false);
    if info.dark {
        let msg = "Pouca luz: acenda uma luz na sua frente";
        fonts.draw(&mut buf, w, h, 10.0, PREVIEW_H as f32 - 24.0, msg, 14.0, bgra(YELLOW, 255), true);
    }

    // medidores da pinça e ajustes
    let st = &ctrl.settings;
    let y0 = PREVIEW_H as f32 + 10.0;
    let main = ctrl.main();
    for (row, (label, r, on, off)) in [("indicador", main.r_i, st.on_i, st.off_i), ("médio", main.r_m, st.on_m, st.off_m)].iter().enumerate() {
        let y = y0 + row as f32 * 24.0;
        fonts.draw(&mut buf, w, h, 10.0, y, label, 13.0, bgra((225, 225, 225), 255), false);
        if let Some(mut pm) = PixmapMut::from_bytes(&mut buf, w as u32, h as u32) {
            let (bx, bw) = (80.0, 120.0);
            fill_rrect(&mut pm, bx, y + 6.0, bw, 7.0, 3.5, (80, 80, 80), 1.0);
            if main.fresh {
                let fill = clamp(1.0 - r, 0.0, 1.0);
                let c = if *r < *on { GREEN } else if *r < off + crate::gestures::LOCK_MARGIN { YELLOW } else { (200, 200, 200) };
                fill_rrect(&mut pm, bx, y + 6.0, bw * fill, 7.0, 3.5, c, 1.0);
            }
            for (thr, c) in [(*on, GREEN), (*off, WHITE)] {
                let tx = bx + bw * clamp(1.0 - thr, 0.0, 1.0);
                polyline(&mut pm, &[((tx, y + 2.0), (tx, y + 17.0))], 1.5, c, 1.0);
            }
        }
    }
    let lines = [
        format!("Visual: {}", st.visual.name()),
        format!("Sensibilidade: {}%  (+ / -)", ctrl.sensitivity_percent()),
        format!("Tamanho da mão: {}%  ([ / ])", (st.hand_size * 100.0).round()),
    ];
    for (i, l) in lines.iter().enumerate() {
        fonts.draw(&mut buf, w, h, 222.0, y0 + i as f32 * 17.0 - 2.0, l, 13.0, bgra((225, 225, 225), 255), false);
    }
    // rótulos dos botões
    for (r, _, label) in panel_buttons() {
        let (bx, by, bw, bh) = r;
        let lw = fonts.width(label, 13.0, true);
        fonts.draw(&mut buf, w, h, bx + (bw - lw) / 2.0, by + (bh - fonts.line_height(13.0, true)) / 2.0, label, 13.0, bgra(WHITE, 255), true);
    }
    // ajuda
    let help = [
        "Pinça polegar + indicador: clique · segure para arrastar",
        "Polegar + médio: botão direito · sinal de paz: rolar · pinça nas 2 mãos: zoom",
        &format!("Câmera: {} · reconhecimento no {}", info.camera, info.backend),
    ];
    for (i, l) in help.iter().enumerate() {
        fonts.draw(&mut buf, w, h, 10.0, 362.0 + i as f32 * 14.0, l, 12.0, bgra((200, 200, 200), 255), false);
    }
    buf
}
