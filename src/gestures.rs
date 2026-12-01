//! Lógica dos gestos do Mão Mouse.
//!
//! Transforma o esqueleto das mãos (21 pontos por mão) em ações do mouse,
//! toques de dois dedos e no estado das mãos desenhadas na tela. Não depende
//! do Windows: os testes no fim do arquivo usam mãos simuladas.
//!
//! - Cada mão aparece na tela como uma cópia em escala da sua. A posição vem da
//!   base dos dedos (que quase não se mexe ao fazer a pinça) e o clique sai no
//!   ponto entre o polegar e o indicador da mão desenhada.
//! - A pinça é medida em 3D: girar a mão não dispara cliques falsos.
//! - Quando os dedos começam a se fechar, a mira trava no lugar.
//! - Uma mão (a principal) controla o mouse. Com pinça nas duas mãos ao mesmo
//!   tempo, vira uma tela de toque com dois dedos: afastar = zoom.

use serde::{Deserialize, Serialize};

pub type P2 = (f32, f32);

pub const WRIST: usize = 0;
pub const THUMB_TIP: usize = 4;
pub const INDEX_MCP: usize = 5;
pub const INDEX_DIP: usize = 7;
pub const INDEX_TIP: usize = 8;
pub const MIDDLE_MCP: usize = 9;
pub const MIDDLE_DIP: usize = 11;
pub const MIDDLE_TIP: usize = 12;
pub const TIPS: [usize; 5] = [4, 8, 12, 16, 20];
pub const BONES: [(usize, usize); 21] = [
    (0, 1), (1, 2), (2, 3), (3, 4),
    (0, 5), (5, 6), (6, 7), (7, 8),
    (5, 9), (9, 10), (10, 11), (11, 12),
    (9, 13), (13, 14), (14, 15), (15, 16),
    (13, 17), (0, 17), (17, 18), (18, 19), (19, 20),
];
/// indicador, médio, anelar, mínimo: (base, junta 1, junta 2, ponta)
const FINGERS: [[usize; 4]; 4] = [[5, 6, 7, 8], [9, 10, 11, 12], [13, 14, 15, 16], [17, 18, 19, 20]];
const SCALE_BONES: [(usize, usize); 9] = [(0, 5), (0, 9), (0, 13), (0, 17), (5, 17), (5, 6), (9, 10), (13, 14), (17, 18)];

pub const REGION_CX: f32 = 0.50; // centro da área ativa (fração do quadro da câmera)
pub const REGION_CY: f32 = 0.45;
/// A área ativa é mais baixa que a proporção da tela: chegar na borda de baixo
/// da tela não pode exigir descer a mão até o pulso sair da imagem.
const REGION_H_FACTOR: f32 = 0.8;
pub const REGION_W_MIN: f32 = 0.25;
pub const REGION_W_MAX: f32 = 0.90;
pub const HAND_SCREEN: f32 = 0.085; // tamanho da palma desenhada (fração da altura da tela)
pub const HAND_SIZE_MIN: f32 = 0.6;
pub const HAND_SIZE_MAX: f32 = 2.5;
const CONFIRM_FRAMES: u32 = 2; // quadros seguidos para confirmar uma pinça
const RELEASE_FRAMES: u32 = 2; // toque com duas mãos
const RELEASE_TIME: f64 = 0.08; // s com os dedos abertos para soltar o clique
const RELEASE_TIME_DRAG: f64 = 0.2; // ao arrastar, soltar exige mais certeza
const RELEASE_SPEED_MARGIN: f32 = 0.04; // por palma/s (até 0,15): com a mão rápida (borrada), soltar exige abrir mais
const SURE_PRESENCE: f32 = 0.6; // quadros com menos confiança não mudam o estado da pinça
const STRONG_PINCH: f32 = 0.7; // pinça bem fechada confirma na hora
pub const LOCK_MARGIN: f32 = 0.12; // a mira trava quando a pinça está chegando
const UNLOCK_MARGIN: f32 = 0.06;
const CLOSING_RATE: f32 = 1.2; // dedos fechando mais rápido que isso (por segundo) travam a mira
const CLOSING_HOLD: f64 = 0.12;
const VETO_3D: f32 = 0.45; // em 3D os dedos estão claramente separados (mão de lado): não é pinça
const DRAG_START: f32 = 0.012; // movimento (fração da altura da tela) para começar a arrastar
const FREEZE_AFTER_CLICK: f64 = 0.25;
const AIM_HOLD_PROGRESS: f32 = 0.35; // dedos fechando com a mão quase parada: o cursor para onde está
const AIM_HOLD_SPEED: f32 = 1.5; // palmas/s: acima disso a mão está se movendo de propósito
const AIM_HOLD_RADIUS: f32 = 3.0; // em múltiplos de DRAG_START: mover mais que isso solta a mira
const AIM_HOLD_MAX: f64 = 0.6; // s: sem clique nesse tempo, o cursor volta a seguir a mão
const AIM_RETURN: f32 = 0.12; // s: ao soltar a mira, o cursor desliza até a mão em vez de pular
const LOST_GRACE: f64 = 0.5; // s sem ver a mão antes de considerá-la perdida
const HOLD_GRACE: f64 = 1.2; // o mesmo com o botão apertado (a mão some fácil quando borra no arrasto)
pub const FADE_TIME: f64 = 0.5;
pub const PULSE_TIME: f64 = 0.35;
const TOUCH_WAIT: f64 = 0.18; // s esperando a outra mão antes de clicar (pode ser zoom)
const NEW_HAND_JUMP: f32 = 0.35;
const DUPLICATE: f32 = 0.35;
const SCROLL_ENTER_FRAMES: u32 = 5;
const SCROLL_EXIT_FRAMES: u32 = 4;
const SCROLL_DEAD: f32 = 0.03;
const SCROLL_GAIN: f32 = 9000.0;
const SCROLL_FULL: f32 = 0.15;
const CURL_UP: f32 = 45.0;
const CURL_DOWN: f32 = 90.0;
const R_SMOOTH: f32 = 0.7;
const ANCHOR_FILTER: (f32, f32) = (0.9, 0.006);
const SHAPE_FILTER: (f32, f32) = (2.0, 0.05);

pub const CALIB_STEPS: [(&str, &str); 3] = [
    ("aberta", "Mostre a mão aberta, com os dedos relaxados"),
    ("indicador", "Encoste o polegar na ponta do indicador e segure"),
    ("medio", "Agora encoste o polegar na ponta do dedo médio e segure"),
];
const CALIB_READY: f64 = 0.8;
const CALIB_HOLD: f64 = 1.0;
const CALIB_TIMEOUT: f64 = 15.0;
/// Muda quando a medida da pinça muda: a calibração salva deixa de valer.
pub const SETTINGS_VERSION: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visual {
    Real,
    Esqueleto,
    Mira,
}

impl Visual {
    pub fn next(self) -> Self {
        match self {
            Visual::Real => Visual::Esqueleto,
            Visual::Esqueleto => Visual::Mira,
            Visual::Mira => Visual::Real,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Visual::Real => "Mão real",
            Visual::Esqueleto => "Esqueleto",
            Visual::Mira => "Só a mira",
        }
    }
}

/// Ajustes que ficam salvos entre uma execução e outra.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(default)]
    pub version: u32,
    pub region_w: f32,
    pub on_i: f32,
    pub off_i: f32,
    pub on_m: f32,
    pub off_m: f32,
    pub calibrated: bool,
    pub visual: Visual,
    pub hand_size: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { version: SETTINGS_VERSION, region_w: 0.5, on_i: 0.25, off_i: 0.40, on_m: 0.25, off_m: 0.40,
                   calibrated: false, visual: Visual::Real, hand_size: 1.0 }
    }
}

impl Settings {
    pub fn sanitize(&mut self) {
        if self.version != SETTINGS_VERSION {
            let d = Settings::default();
            (self.on_i, self.off_i, self.on_m, self.off_m) = (d.on_i, d.off_i, d.on_m, d.off_m);
            self.calibrated = false;
            self.version = SETTINGS_VERSION;
        }
        self.region_w = clamp(self.region_w, REGION_W_MIN, REGION_W_MAX);
        self.hand_size = clamp(self.hand_size, HAND_SIZE_MIN, HAND_SIZE_MAX);
        for (on, off) in [(&mut self.on_i, &mut self.off_i), (&mut self.on_m, &mut self.off_m)] {
            *on = clamp(*on, 0.12, 0.40);
            *off = clamp(*off, *on + 0.07, 0.70);
        }
    }
}

pub fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo { lo } else if v > hi { hi } else { v }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn dist(a: P2, b: P2) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn angle3(u: [f32; 3], v: [f32; 3]) -> f32 {
    let nu = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
    let nv = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if nu < 1e-9 || nv < 1e-9 {
        return 0.0;
    }
    let c = (u[0] * v[0] + u[1] * v[1] + u[2] * v[2]) / (nu * nv);
    clamp(c, -1.0, 1.0).acos().to_degrees()
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Distância do ponto `p` ao segmento `a`-`b`.
fn seg_dist3(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> f32 {
    let (ab, ap) = (sub3(b, a), sub3(p, a));
    let len2 = dot3(ab, ab);
    let t = if len2 > 1e-12 { clamp(dot3(ap, ab) / len2, 0.0, 1.0) } else { 0.0 };
    dist3(p, [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t])
}

pub fn percentile(values: &[f32], q: f32) -> f32 {
    let mut s = values.to_vec();
    if s.is_empty() {
        return 0.0;
    }
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pos = (s.len() - 1) as f32 * q;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    s[lo] + (s[hi] - s[lo]) * (pos - lo as f32)
}

/// Limites da pinça a partir das medidas da calibração.
pub fn thresholds_from(closed: f32, opened: f32) -> (f32, f32) {
    let span = (opened - closed).max(0.1);
    let on = clamp(closed + 0.25 * span, 0.12, 0.40);
    let off = clamp(closed + 0.45 * span, on + 0.07, 0.70);
    ((on * 1000.0).round() / 1000.0, (off * 1000.0).round() / 1000.0)
}

/// Filtro "One Euro": tira o tremido com a mão parada sem atrasar quando ela
/// se move rápido.
#[derive(Clone)]
pub struct OneEuro {
    min_cutoff: f32,
    beta: f32,
    x_prev: Option<f32>,
    dx_prev: f32,
    t_prev: f64,
}

impl OneEuro {
    pub fn new((min_cutoff, beta): (f32, f32)) -> Self {
        OneEuro { min_cutoff, beta, x_prev: None, dx_prev: 0.0, t_prev: 0.0 }
    }
    pub fn reset(&mut self) {
        self.x_prev = None;
        self.dx_prev = 0.0;
    }
    fn alpha(dt: f32, cutoff: f32) -> f32 {
        let tau = 1.0 / (2.0 * std::f32::consts::PI * cutoff);
        1.0 / (1.0 + tau / dt)
    }
    pub fn filter(&mut self, x: f32, t: f64) -> f32 {
        let Some(prev) = self.x_prev else {
            self.x_prev = Some(x);
            self.t_prev = t;
            return x;
        };
        let dt = ((t - self.t_prev) as f32).max(1e-4);
        let dx = (x - prev) / dt;
        let a_d = Self::alpha(dt, 1.0);
        let dx_hat = a_d * dx + (1.0 - a_d) * self.dx_prev;
        let cutoff = self.min_cutoff + self.beta * dx_hat.abs();
        let a = Self::alpha(dt, cutoff);
        let x_hat = a * x + (1.0 - a) * prev;
        self.x_prev = Some(x_hat);
        self.dx_prev = dx_hat;
        self.t_prev = t;
        x_hat
    }
}

/// Uma mão vista pela câmera neste quadro.
#[derive(Clone)]
pub struct HandObs {
    pub pts: [P2; 21],               // pixels da câmera (imagem espelhada)
    pub world: Option<[[f32; 3]; 21]>, // metros (3D), se disponível
    pub presence: f32,               // confiança do reconhecimento, 0..1
}

#[derive(Clone)]
pub struct Measures {
    pub pts: [P2; 21],
    pub anchor: P2,     // base do indicador/médio, px da câmera
    pub r_i: f32,       // ponta do polegar até a falange da ponta do indicador / tamanho da palma
    pub r_m: f32,       // o mesmo com o dedo médio
    pub curl: [f32; 4], // quanto cada dedo está dobrado (graus)
    pub palm_px: f32,   // tamanho da palma em px da câmera, como se estivesse de frente
}

pub fn measure(obs: &HandObs) -> Measures {
    let pts = obs.pts;
    let p3 = |i: usize| -> [f32; 3] {
        match &obs.world {
            Some(w) => w[i],
            None => [pts[i].0, pts[i].1, 0.0],
        }
    };
    let size = dist3(p3(WRIST), p3(MIDDLE_MCP)).max(1e-9);
    let mut curl = [0.0; 4];
    for (k, f) in FINGERS.iter().enumerate() {
        curl[k] = angle3(sub3(p3(f[1]), p3(f[0])), sub3(p3(f[2]), p3(f[1])))
            + angle3(sub3(p3(f[2]), p3(f[1])), sub3(p3(f[3]), p3(f[2])));
    }
    let mut palm_px = 0.0;
    if obs.world.is_some() {
        // px por metro: o osso menos inclinado em relação à câmera dá a melhor medida
        let mut ratios: Vec<f32> = SCALE_BONES
            .iter()
            .filter_map(|&(a, b)| {
                let l3 = dist3(p3(a), p3(b));
                (l3 > 0.015).then(|| dist(pts[a], pts[b]) / l3)
            })
            .collect();
        ratios.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if !ratios.is_empty() {
            let ppm = if ratios.len() > 2 { ratios[ratios.len() - 2] } else { ratios[ratios.len() - 1] };
            palm_px = ppm * size;
        }
    }
    if palm_px <= 0.0 {
        palm_px = dist(pts[WRIST], pts[MIDDLE_MCP])
            .max(dist(pts[WRIST], pts[INDEX_MCP]) / 0.95)
            .max(dist(pts[INDEX_MCP], pts[17]) / 0.62)
            .max(1e-6);
    }
    // Pinça: ponta do polegar até a última falange do dedo (o polegar encosta na
    // polpa, não na ponta). Medida na imagem: com os dedos encostados dá ~0,1 e
    // com a mão aberta ~0,7. Em 3D a profundidade estimada é imprecisa e os dedos
    // nunca chegam perto (~0,25 encostados), então o 3D só serve de veto: dedos
    // separados em profundidade, com a mão de lado, não são pinça.
    let flat = |i: usize| [pts[i].0, pts[i].1, 0.0];
    let pinch = |dip: usize, tip: usize| {
        let r2 = seg_dist3(flat(THUMB_TIP), flat(dip), flat(tip)) / palm_px;
        let r3 = seg_dist3(p3(THUMB_TIP), p3(dip), p3(tip)) / size;
        if r3 > VETO_3D { r2.max(r3) } else { r2 }
    };
    let (r_i, r_m) = (pinch(INDEX_DIP, INDEX_TIP), pinch(MIDDLE_DIP, MIDDLE_TIP));
    let anchor = ((pts[INDEX_MCP].0 + pts[MIDDLE_MCP].0) / 2.0, (pts[INDEX_MCP].1 + pts[MIDDLE_MCP].1) / 2.0);
    Measures { pts, anchor, r_i, r_m, curl, palm_px }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    SemMao,
    Mover,
    Clicando,
    Arrastando,
    Rolagem,
    Pausado,
    Calibrando,
    Toque,
    Segunda,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::SemMao => "Sem mão",
            Mode::Mover => "Movendo",
            Mode::Clicando => "Clicando",
            Mode::Arrastando => "Arrastando",
            Mode::Rolagem => "Rolando",
            Mode::Pausado => "Pausado",
            Mode::Calibrando => "Calibrando",
            Mode::Toque => "Toque com 2 mãos",
            Mode::Segunda => "Segunda mão",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Principal,
    Segunda,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PulseKind {
    Left,
    Right,
}

#[derive(Clone, Debug)]
pub struct CalibStatus {
    pub step: usize,
    pub total: usize,
    pub name: &'static str,
    pub text: &'static str,
    pub progress: f32,
    pub ready: bool,
}

/// O que desenhar na tela para uma mão.
#[derive(Clone)]
pub struct View {
    pub visible: bool,
    pub fresh: bool,
    pub fade: f32,
    pub hand: Option<[P2; 21]>,  // pontos da mão desenhada, px da tela
    pub xform: (f32, f32, f32),  // (escala, dx, dy): px da câmera -> px da tela
    pub cam_pts: [P2; 21],       // px da câmera (para recortar a mão real)
    pub palm_cam: f32,
    pub palm: f32,
    pub cursor: Option<P2>,
    pub mode: Mode,
    pub role: Role,
    pub progress_i: f32,
    pub progress_m: f32,
    pub pressed: bool,
    pub dragging: bool,
    pub touching: bool,
    pub scroll: f32,
    pub pulses: Vec<(f64, PulseKind, P2)>,
    pub calib: Option<CalibStatus>,
}

impl View {
    fn new(palm: f32) -> Self {
        View { visible: false, fresh: false, fade: 0.0, hand: None, xform: (1.0, 0.0, 0.0),
               cam_pts: [(0.0, 0.0); 21], palm_cam: 100.0, palm, cursor: None, mode: Mode::SemMao,
               role: Role::Principal, progress_i: 0.0, progress_m: 0.0, pressed: false, dragging: false,
               touching: false, scroll: 0.0, pulses: vec![], calib: None }
    }
}

/// O que a mão precisa saber do controlador.
#[derive(Clone, Copy)]
struct Ctx {
    hand_px: f32,
    margin: f32,
    sw: f32,
    sh: f32,
    region: (f32, f32, f32, f32),
    on_i: f32,
    off_i: f32,
    on_m: f32,
    off_m: f32,
}

/// Acompanha uma mão: suavização, escala na tela e mira travada.
pub struct HandState {
    ax: OneEuro,
    ay: OneEuro,
    shape: Vec<(OneEuro, OneEuro)>,
    pub view: View,
    pub last_seen: f64,
    last_anchor: Option<P2>,
    pub fresh: bool,
    pub m: Option<Measures>,
    pub r_i: f32,
    pub r_m: f32,
    started: bool,
    palm_px: f32,
    pub scale: f32,
    rel: [P2; 21],
    pinch_cam: P2,
    pinch_rel: P2,
    pub target: P2,
    pub progress_i: f32,
    pub progress_m: f32,
    offset: Option<P2>,
    locked: Option<P2>,
    closing_until: f64,
    pub need_open: bool,
    pub presence: f32,
    pub speed: f32, // palmas por segundo
    cam_anchor: Option<P2>,
    grace: f64,
}

impl HandState {
    fn new(hand_px: f32) -> Self {
        HandState {
            ax: OneEuro::new(ANCHOR_FILTER),
            ay: OneEuro::new(ANCHOR_FILTER),
            shape: vec![(OneEuro::new(SHAPE_FILTER), OneEuro::new(SHAPE_FILTER)); 21],
            view: View::new(hand_px),
            last_seen: -1e9,
            last_anchor: None,
            fresh: false,
            m: None,
            r_i: 1.0,
            r_m: 1.0,
            started: false,
            palm_px: 100.0,
            scale: 1.0,
            rel: [(0.0, 0.0); 21],
            pinch_cam: (0.0, 0.0),
            pinch_rel: (0.0, 0.0),
            target: (0.0, 0.0),
            progress_i: 0.0,
            progress_m: 0.0,
            offset: None,
            locked: None,
            closing_until: 0.0,
            need_open: true,
            presence: 0.0,
            speed: 0.0,
            cam_anchor: None,
            grace: LOST_GRACE,
        }
    }

    fn reset(&mut self) {
        self.ax.reset();
        self.ay.reset();
        for (fx, fy) in self.shape.iter_mut() {
            fx.reset();
            fy.reset();
        }
        self.m = None;
        self.started = false;
        self.offset = None;
        self.locked = None;
        self.closing_until = 0.0;
        self.progress_i = 0.0;
        self.progress_m = 0.0;
        self.need_open = true; // só clica depois de ver a mão aberta
        self.speed = 0.0;
        self.cam_anchor = None;
    }

    pub fn alive(&self, now: f64) -> bool {
        now - self.last_seen < self.grace
    }

    fn fade_time(&self) -> f64 {
        FADE_TIME.max(self.grace)
    }

    /// Devolve true se a mão estava sumida há tempo demais e o acompanhamento recomeçou.
    fn update(&mut self, obs: &HandObs, c: &Ctx, now: f64, dt: f32, busy: bool) -> bool {
        let gap = (now - self.last_seen) as f32;
        let restarted = now - self.last_seen > self.grace;
        if restarted {
            self.reset();
        }
        self.last_seen = now;
        self.fresh = true;
        self.presence = obs.presence;
        let m = measure(obs);
        if !self.started {
            self.r_i = m.r_i;
            self.r_m = m.r_m;
            self.palm_px = m.palm_px;
            self.started = true;
        } else {
            let (prev_i, prev_m) = (self.r_i, self.r_m);
            self.r_i += R_SMOOTH * (m.r_i - self.r_i);
            self.r_m += R_SMOOTH * (m.r_m - self.r_m);
            self.palm_px += 0.15 * (m.palm_px - self.palm_px);
            // dedos começando a se fechar: trava a mira antes que eles a arrastem
            if dt > 0.0 && (prev_i - self.r_i).max(prev_m - self.r_m) / dt > CLOSING_RATE {
                self.closing_until = now + CLOSING_HOLD;
            }
        }
        let (r_i, r_m) = (self.r_i, self.r_m);
        self.scale = c.hand_px / clamp(self.palm_px, 15.0, 2000.0);
        if let Some(a) = self.cam_anchor {
            let v = dist(a, m.anchor) / gap.max(1e-3) / self.palm_px.max(1.0);
            self.speed += 0.5 * (v - self.speed);
        }
        self.cam_anchor = Some(m.anchor);

        // formato da mão (suavizado), relativo à base dos dedos, já na escala da tela
        let mut shape = [(0.0f32, 0.0f32); 21];
        for (k, p) in m.pts.iter().enumerate() {
            let (fx, fy) = &mut self.shape[k];
            shape[k] = (fx.filter(p.0, now), fy.filter(p.1, now));
        }
        let anc = ((shape[INDEX_MCP].0 + shape[MIDDLE_MCP].0) / 2.0, (shape[INDEX_MCP].1 + shape[MIDDLE_MCP].1) / 2.0);
        for k in 0..21 {
            self.rel[k] = ((shape[k].0 - anc.0) * self.scale, (shape[k].1 - anc.1) * self.scale);
        }
        self.pinch_cam = ((shape[THUMB_TIP].0 + shape[INDEX_TIP].0) / 2.0, (shape[THUMB_TIP].1 + shape[INDEX_TIP].1) / 2.0);
        let pinch_rel = ((self.pinch_cam.0 - anc.0) * self.scale, (self.pinch_cam.1 - anc.1) * self.scale);
        self.pinch_rel = pinch_rel;

        // posição da mão na tela: a área ativa da câmera vira a tela inteira
        let (x0, y0, rw, rh) = c.region;
        let u = clamp((m.anchor.0 - x0) / rw, 0.0, 1.0);
        let w = clamp((m.anchor.1 - y0) / rh, 0.0, 1.0);
        let ax = self.ax.filter(-c.margin + u * (c.sw - 1.0 + 2.0 * c.margin), now);
        let ay = self.ay.filter(-c.margin + w * (c.sh - 1.0 + 2.0 * c.margin), now);

        let (lock_i, lock_m) = (c.off_i + LOCK_MARGIN, c.off_m + LOCK_MARGIN);
        self.progress_i = clamp((lock_i - r_i) / (lock_i - c.on_i).max(1e-6), 0.0, 1.0);
        self.progress_m = clamp((lock_m - r_m) / (lock_m - c.on_m).max(1e-6), 0.0, 1.0);

        // mira: ponto entre polegar e indicador, travado quando a pinça chega
        if busy || now < self.closing_until || r_i < lock_i || r_m < lock_m {
            if self.locked.is_none() {
                self.locked = Some(self.offset.unwrap_or(pinch_rel));
            }
        } else if r_i > lock_i + UNLOCK_MARGIN && r_m > lock_m + UNLOCK_MARGIN {
            self.locked = None;
        }
        let offset = match (self.locked, self.offset) {
            (Some(l), _) => l,
            (None, None) => pinch_rel,
            (None, Some(o)) => {
                let k = if dt > 0.0 { 1.0 - (-dt / 0.08).exp() } else { 1.0 };
                (lerp(o.0, pinch_rel.0, k), lerp(o.1, pinch_rel.1, k))
            }
        };
        self.offset = Some(offset);
        self.target = (clamp(ax + offset.0, 0.0, c.sw - 1.0), clamp(ay + offset.1, 0.0, c.sh - 1.0));

        if self.need_open && r_i > c.off_i && r_m > c.off_m {
            self.need_open = false;
        }
        self.m = Some(m);
        restarted
    }

    fn pinching(&self, c: &Ctx) -> bool {
        self.r_i < c.on_i && self.r_i <= self.r_m && !self.need_open
    }

    fn lost(&mut self, now: f64, paused: bool) {
        self.fresh = false;
        let fade = clamp(1.0 - ((now - self.last_seen) / self.fade_time()) as f32, 0.0, 1.0);
        let v = &mut self.view;
        v.fresh = false;
        v.fade = fade;
        v.visible = v.fade > 0.0 && v.hand.is_some() && !paused;
    }

    /// A mão desenhada é posicionada de forma que o ponto entre o polegar e o
    /// indicador fique sempre exatamente sobre o cursor (onde o clique sai).
    #[allow(clippy::too_many_arguments)]
    fn set_view(&mut self, cursor: P2, mode: Mode, role: Role, hand_px: f32, flags: ViewFlags) {
        let s = self.scale;
        let hx = cursor.0 - self.pinch_rel.0;
        let hy = cursor.1 - self.pinch_rel.1 - flags.nudge;
        let v = &mut self.view;
        v.visible = true;
        v.fresh = true;
        v.fade = 1.0;
        let mut hand = [(0.0, 0.0); 21];
        for k in 0..21 {
            hand[k] = (hx + self.rel[k].0, hy + self.rel[k].1);
        }
        v.hand = Some(hand);
        v.xform = (s, cursor.0 - s * self.pinch_cam.0, cursor.1 - s * self.pinch_cam.1 - flags.nudge);
        if let Some(m) = &self.m {
            v.cam_pts = m.pts;
        }
        v.palm_cam = self.palm_px;
        v.palm = hand_px;
        v.cursor = Some(cursor);
        v.mode = mode;
        v.role = role;
        v.progress_i = self.progress_i;
        v.progress_m = self.progress_m;
        v.pressed = flags.pressed;
        v.dragging = flags.dragging;
        v.touching = flags.touching;
        v.scroll = flags.scroll;
        v.calib = flags.calib;
        v.pulses = flags.pulses;
    }
}

#[derive(Default)]
struct ViewFlags {
    pressed: bool,
    dragging: bool,
    touching: bool,
    scroll: f32,
    nudge: f32,
    calib: Option<CalibStatus>,
    pulses: Vec<(f64, PulseKind, P2)>,
}

pub trait MouseOut {
    fn move_to(&mut self, x: i32, y: i32);
    fn left_down(&mut self);
    fn left_up(&mut self);
    fn right_click(&mut self);
    fn wheel(&mut self, amount: i32);
    fn left_is_down(&self) -> bool;
}

pub trait TouchOut {
    fn down(&mut self, pts: [P2; 2]) -> bool;
    fn move_to(&mut self, pts: [P2; 2]);
    fn up(&mut self);
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    CalibStart,
    CalibCancel,
    CalibFail,
    CalibDone { on_i: f32, off_i: f32, on_m: f32, off_m: f32 },
    TouchStart,
    TouchEnd,
}

struct Calib {
    step: usize,
    t0: f64,
    hold: f64,
    samples_a: Vec<f32>,
    samples_b: Vec<f32>,
    open: (f32, f32),
    closed: [f32; 2],
}

pub struct Controller {
    pub mouse: Box<dyn MouseOut>,
    pub touch: Option<Box<dyn TouchOut>>,
    pub sw: f32,
    pub sh: f32,
    pub settings: Settings,
    pub settings_dirty: bool,
    drag_px: f32,
    dbl_time: f64,
    dbl_px: f32,
    pub paused: bool,
    calib: Option<Calib>,
    pub events: Vec<Event>,
    pulses: Vec<(f64, PulseKind, P2)>,
    pub primary: usize,
    pub touching: bool,
    pub hands: [HandState; 2],
    prev_t: Option<f64>,
    last_move: Option<(i32, i32)>,
    last_click: Option<(f64, P2)>,
    cursor: Option<P2>,
    touch_cnt: u32,
    touch_release: u32,
    press_cnt: u32,
    release_t: f64,
    right_cnt: u32,
    press_wait: Option<f64>,
    right_latched: bool,
    press_pos: P2,
    press_target: P2, // onde a mão apontava no clique (o clique pode ter sido encaixado em outro ponto)
    dragging: bool,
    freeze: Option<(f64, P2)>,
    aim_hold: Option<(P2, P2, f64)>, // (posição do cursor, alvo da mão, início) quando os dedos começaram a fechar
    aim_offset: P2,                  // diferença que sobra ao soltar a mira; some aos poucos
    aim_armed: bool,                 // a mira solta sem clique só volta depois de abrir os dedos
    scroll_cnt: u32,
    scroll_lost: u32,
    pub scrolling: bool,
    scroll_ref: f32,
    scroll_acc: f32,
    scroll_pos: P2,
    frame_size: (f32, f32),
}

impl Controller {
    pub fn new(mouse: Box<dyn MouseOut>, touch: Option<Box<dyn TouchOut>>, sw: f32, sh: f32,
               mut settings: Settings, double_click_time: f64) -> Self {
        settings.sanitize();
        let hand_px = HAND_SCREEN * sh * settings.hand_size;
        let drag_px = (DRAG_START * sh).max(8.0);
        Controller {
            mouse, touch, sw, sh, settings, settings_dirty: false, drag_px,
            dbl_time: double_click_time, dbl_px: 2.0 * drag_px, paused: false, calib: None,
            events: vec![], pulses: vec![], primary: 0, touching: false,
            hands: [HandState::new(hand_px), HandState::new(hand_px)],
            prev_t: None, last_move: None, last_click: None, cursor: None,
            touch_cnt: 0, touch_release: 0, press_cnt: 0, release_t: 0.0, right_cnt: 0,
            press_wait: None, right_latched: false, press_pos: (0.0, 0.0),
            press_target: (0.0, 0.0), dragging: false,
            freeze: None, aim_hold: None, aim_offset: (0.0, 0.0), aim_armed: true, scroll_cnt: 0, scroll_lost: 0, scrolling: false, scroll_ref: 0.0,
            scroll_acc: 0.0, scroll_pos: (0.0, 0.0), frame_size: (640.0, 480.0),
        }
    }

    pub fn hand_px(&self) -> f32 {
        HAND_SCREEN * self.sh * self.settings.hand_size
    }

    /// Área do quadro da câmera (em px) que corresponde à tela inteira.
    pub fn region(&self, fw: f32, fh: f32) -> (f32, f32, f32, f32) {
        let rw = self.settings.region_w;
        let rh = (rw * (fw / fh) * (self.sh / self.sw) * REGION_H_FACTOR).min(0.95);
        let x0 = clamp(REGION_CX - rw / 2.0, 0.0, 1.0 - rw);
        let y0 = clamp(REGION_CY - rh / 2.0, 0.0, 1.0 - rh);
        (x0 * fw, y0 * fh, rw * fw, rh * fh)
    }

    pub fn change_sensitivity(&mut self, step: f32) -> i32 {
        let s = &mut self.settings;
        s.region_w = ((clamp(s.region_w - step, REGION_W_MIN, REGION_W_MAX)) * 100.0).round() / 100.0;
        self.settings_dirty = true;
        self.sensitivity_percent()
    }

    pub fn sensitivity_percent(&self) -> i32 {
        (100.0 * (REGION_W_MAX - self.settings.region_w) / (REGION_W_MAX - REGION_W_MIN)).round() as i32
    }

    pub fn change_hand_size(&mut self, factor: f32) -> i32 {
        let s = &mut self.settings;
        s.hand_size = ((clamp(s.hand_size * factor, HAND_SIZE_MIN, HAND_SIZE_MAX)) * 100.0).round() / 100.0;
        self.settings_dirty = true;
        (100.0 * s.hand_size).round() as i32
    }

    pub fn cycle_visual(&mut self) -> Visual {
        self.settings.visual = self.settings.visual.next();
        self.settings_dirty = true;
        self.settings.visual
    }

    fn ctx(&self) -> Ctx {
        let st = &self.settings;
        let hp = self.hand_px();
        Ctx { hand_px: hp, margin: hp, sw: self.sw, sh: self.sh,
              region: self.region(self.frame_size.0, self.frame_size.1),
              on_i: st.on_i, off_i: st.off_i, on_m: st.on_m, off_m: st.off_m }
    }

    pub fn main(&self) -> &HandState {
        &self.hands[self.primary]
    }

    pub fn view(&self) -> &View {
        &self.hands[self.primary].view
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.release_all();
            if self.calib.is_some() {
                self.cancel_calibration();
            }
            for h in self.hands.iter_mut() {
                h.view.visible = false;
            }
            self.hands[self.primary].view.mode = Mode::Pausado;
        } else {
            for h in self.hands.iter_mut() {
                h.need_open = true;
            }
            if self.hands[self.primary].view.mode == Mode::Pausado {
                self.hands[self.primary].view.mode = Mode::SemMao;
            }
        }
    }

    pub fn release_all(&mut self) {
        self.mouse.left_up();
        self.end_touch();
        self.dragging = false;
        self.scrolling = false;
        self.press_cnt = 0;
        self.release_t = 0.0;
        self.right_cnt = 0;
        self.scroll_cnt = 0;
        self.press_wait = None;
    }

    fn end_touch(&mut self) {
        if self.touching {
            if let Some(t) = self.touch.as_mut() {
                t.up();
            }
            self.touching = false;
            for h in self.hands.iter_mut() {
                h.need_open = true;
            }
        }
        self.touch_cnt = 0;
        self.touch_release = 0;
    }

    /// true enquanto alguma mão está na tela (o cursor normal fica escondido).
    pub fn hand_active(&self, now: f64) -> bool {
        !self.paused && self.hands.iter().any(|h| now - h.last_seen < h.fade_time())
    }

    pub fn pop_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    pub fn start_calibration(&mut self, now: f64) {
        if self.paused {
            self.set_paused(false);
        }
        self.release_all();
        self.calib = Some(Calib { step: 0, t0: now, hold: 0.0, samples_a: vec![], samples_b: vec![],
                                  open: (1.0, 1.0), closed: [0.0; 2] });
        self.events.push(Event::CalibStart);
    }

    pub fn cancel_calibration(&mut self) {
        if self.calib.take().is_some() {
            for h in self.hands.iter_mut() {
                h.need_open = true;
            }
            self.events.push(Event::CalibCancel);
        }
    }

    pub fn calibrating(&self) -> bool {
        self.calib.is_some()
    }

    pub fn calibration_status(&self, now: f64) -> Option<CalibStatus> {
        let c = self.calib.as_ref()?;
        let (name, text) = CALIB_STEPS[c.step];
        Some(CalibStatus { step: c.step + 1, total: CALIB_STEPS.len(), name, text,
                           progress: clamp((c.hold / CALIB_HOLD) as f32, 0.0, 1.0),
                           ready: now - c.t0 >= CALIB_READY })
    }

    fn calibration_update(&mut self, r_i: f32, r_m: f32, dt: f32, now: f64) {
        let Some(c) = self.calib.as_mut() else { return };
        if now - c.t0 < CALIB_READY {
            return;
        }
        if now - c.t0 > CALIB_READY + CALIB_TIMEOUT {
            self.calib = None;
            for h in self.hands.iter_mut() {
                h.need_open = true;
            }
            self.events.push(Event::CalibFail);
            return;
        }
        let ok = match c.step {
            0 => r_i > 0.35 && r_m > 0.35,
            1 => r_i < 0.65 * c.open.0 && r_i < r_m,
            _ => r_m < 0.65 * c.open.1 && r_m < r_i,
        };
        if !ok {
            return;
        }
        match c.step {
            0 => {
                c.samples_a.push(r_i);
                c.samples_b.push(r_m);
            }
            1 => c.samples_a.push(r_i),
            _ => c.samples_a.push(r_m),
        }
        c.hold += dt as f64;
        if c.hold < CALIB_HOLD {
            return;
        }
        match c.step {
            0 => c.open = (percentile(&c.samples_a, 0.5), percentile(&c.samples_b, 0.5)),
            k => c.closed[k - 1] = percentile(&c.samples_a, 0.7),
        }
        c.step += 1;
        c.t0 = now;
        c.hold = 0.0;
        c.samples_a.clear();
        c.samples_b.clear();
        if c.step == CALIB_STEPS.len() {
            self.finish_calibration();
        }
    }

    fn finish_calibration(&mut self) {
        let c = self.calib.take().unwrap();
        for h in self.hands.iter_mut() {
            h.need_open = true; // você ainda está com a pinça feita: não clicar agora
        }
        // medidas ruins (câmera não viu a pinça direito): não estraga os ajustes
        if c.closed[0] > 0.42 || c.open.0 - c.closed[0] < 0.3 || c.closed[1] > 0.45 {
            self.events.push(Event::CalibFail);
            return;
        }
        let st = &mut self.settings;
        (st.on_i, st.off_i) = thresholds_from(c.closed[0], c.open.0);
        (st.on_m, st.off_m) = thresholds_from(c.closed[1], c.open.1);
        st.calibrated = true;
        self.settings_dirty = true;
        self.events.push(Event::CalibDone { on_i: st.on_i, off_i: st.off_i, on_m: st.on_m, off_m: st.off_m });
    }

    fn assign(&mut self, obs: &[HandObs], fw: f32, now: f64) -> [Option<usize>; 2] {
        let anchor = |o: &HandObs| ((o.pts[INDEX_MCP].0 + o.pts[MIDDLE_MCP].0) / 2.0, (o.pts[INDEX_MCP].1 + o.pts[MIDDLE_MCP].1) / 2.0);
        let mut dets: Vec<(usize, P2, f32)> =
            obs.iter().take(2).enumerate().map(|(k, o)| (k, anchor(o), dist(o.pts[WRIST], o.pts[MIDDLE_MCP]))).collect();
        if dets.len() == 2 && dist(dets[0].1, dets[1].1) < DUPLICATE * dets[0].2.max(dets[1].2) {
            dets.truncate(1); // a mesma mão detectada duas vezes
        }
        let cost = |hs: &HandState, d: &(usize, P2, f32)| -> f32 {
            match (hs.alive(now), hs.last_anchor) {
                (true, Some(a)) => dist(a, d.1),
                _ => 0.0,
            }
        };
        let mut out = [None, None];
        if dets.len() == 1 {
            let alive: Vec<usize> = (0..2).filter(|&i| self.hands[i].alive(now)).collect();
            let mut i = if alive.is_empty() {
                self.primary
            } else {
                *alive.iter().min_by(|&&a, &&b| cost(&self.hands[a], &dets[0]).partial_cmp(&cost(&self.hands[b], &dets[0])).unwrap()).unwrap()
            };
            if alive.len() == 1 && cost(&self.hands[i], &dets[0]) > NEW_HAND_JUMP * fw {
                i = 1 - i; // longe demais da mão anterior: é a outra mão
            }
            out[i] = Some(0);
        } else if dets.len() == 2 {
            let straight = cost(&self.hands[0], &dets[0]) + cost(&self.hands[1], &dets[1]);
            let crossed = cost(&self.hands[0], &dets[1]) + cost(&self.hands[1], &dets[0]);
            out = if straight <= crossed { [Some(0), Some(1)] } else { [Some(1), Some(0)] };
        }
        for i in 0..2 {
            if let Some(k) = out[i] {
                self.hands[i].last_anchor = Some(dets[k].1);
                out[i] = Some(dets[k].0);
            }
        }
        out
    }

    /// `obs`: as mãos vistas neste quadro (até duas), em px da câmera.
    pub fn update(&mut self, obs: &[HandObs], fw: f32, fh: f32, now: f64) {
        let dt = match self.prev_t {
            None => 0.0,
            Some(p) => clamp((now - p) as f32, 0.0, 0.1),
        };
        self.prev_t = Some(now);
        self.frame_size = (fw, fh);
        self.pulses.retain(|p| now - p.0 < PULSE_TIME);

        // com o botão apertado, a mão pode sumir por mais tempo sem soltar
        let holding = self.mouse.left_is_down() || self.touching;
        for (i, h) in self.hands.iter_mut().enumerate() {
            h.grace = if holding && (i == self.primary || self.touching) { HOLD_GRACE } else { LOST_GRACE };
        }
        let assigned = self.assign(obs, fw, now);
        let ctx = self.ctx();
        for i in 0..2 {
            let busy = self.touching || (i == self.primary && (self.mouse.left_is_down() || self.right_latched));
            if let Some(k) = assigned[i] {
                let restarted = self.hands[i].update(&obs[k], &ctx, now, dt, busy);
                if restarted && (i == self.primary || self.touching) {
                    self.release_all(); // sumiu por tempo demais: nada de botão preso
                }
            } else {
                let paused = self.paused;
                self.hands[i].lost(now, paused);
            }
        }

        // a mão principal sumiu: a outra assume o mouse
        let o = 1 - self.primary;
        if !self.hands[self.primary].alive(now) && self.hands[o].alive(now) {
            self.release_all();
            self.primary = o;
            self.hands[o].need_open = true;
        }
        let p = self.primary;
        let o = 1 - p;

        if !self.hands[p].fresh {
            if let Some(c) = self.calib.as_mut() {
                c.t0 += dt as f64; // o tempo sem mão não conta na calibração
            }
            if !self.hands[p].alive(now) {
                self.release_all();
                let v = &mut self.hands[p].view;
                if !self.paused {
                    v.mode = Mode::SemMao;
                }
                v.pressed = false;
                v.dragging = false;
                v.touching = false;
                v.scroll = 0.0;
            }
        }

        if self.paused {
            for h in self.hands.iter_mut() {
                h.view.visible = false;
            }
            self.hands[p].view.mode = Mode::Pausado;
            return;
        }

        if self.touch_logic(&ctx, now) {
            return;
        }
        if self.hands[p].fresh {
            self.main_hand(&ctx, dt, now);
        }
        if self.hands[o].fresh {
            let t = self.hands[o].target;
            self.hands[o].set_view(t, Mode::Segunda, Role::Segunda, ctx.hand_px, ViewFlags::default());
        }
    }

    fn touch_logic(&mut self, c: &Ctx, now: f64) -> bool {
        let (p, o) = (self.primary, 1 - self.primary);
        if self.touching {
            let both = self.hands[p].fresh && self.hands[o].fresh;
            let alive = self.hands[p].alive(now) && self.hands[o].alive(now);
            let holding = both && self.hands[p].r_i < c.off_i && self.hands[o].r_i < c.off_i;
            if holding {
                self.touch_release = 0;
                let pts = [self.hands[p].target, self.hands[o].target];
                if let Some(t) = self.touch.as_mut() {
                    t.move_to(pts);
                }
            } else if both || !alive {
                self.touch_release += 1;
                if self.touch_release >= RELEASE_FRAMES || !alive {
                    self.end_touch();
                    self.events.push(Event::TouchEnd);
                }
            }
            if self.touching {
                for (i, role) in [(p, Role::Principal), (o, Role::Segunda)] {
                    if self.hands[i].fresh {
                        let t = self.hands[i].target;
                        self.hands[i].set_view(t, Mode::Toque, role, c.hand_px, ViewFlags { touching: true, ..Default::default() });
                    }
                }
                return true;
            }
            return false;
        }
        if self.touch.is_none() || !(self.hands[p].fresh && self.hands[o].fresh) || self.mouse.left_is_down()
            || self.scrolling || self.calib.is_some()
        {
            self.touch_cnt = 0;
            return false;
        }
        let both = self.hands[p].pinching(c) && self.hands[o].pinching(c);
        self.touch_cnt = if both { self.touch_cnt + 1 } else { 0 };
        if self.touch_cnt < CONFIRM_FRAMES {
            return false;
        }
        self.press_cnt = 0;
        self.press_wait = None;
        self.touching = true;
        self.touch_release = 0;
        let pts = [self.hands[p].target, self.hands[o].target];
        if let Some(t) = self.touch.as_mut() {
            t.down(pts);
        }
        self.events.push(Event::TouchStart);
        for (i, role) in [(p, Role::Principal), (o, Role::Segunda)] {
            let t = self.hands[i].target;
            self.hands[i].set_view(t, Mode::Toque, role, c.hand_px, ViewFlags { touching: true, ..Default::default() });
        }
        true
    }

    fn main_hand(&mut self, c: &Ctx, dt: f32, now: f64) {
        let (p, o) = (self.primary, 1 - self.primary);
        let (r_i, r_m) = (self.hands[p].r_i, self.hands[p].r_m);
        let m = self.hands[p].m.clone().unwrap();
        let target = self.hands[p].target;

        // calibração: a mão move o cursor, mas não clica
        if self.calib.is_some() {
            self.calibration_update(r_i, r_m, dt, now);
            self.move_cursor(target);
            let calib = self.calibration_status(now);
            self.hands[p].set_view(target, Mode::Calibrando, Role::Principal, c.hand_px, ViewFlags { calib, ..Default::default() });
            return;
        }

        // rolagem: indicador + médio esticados, anelar + mínimo dobrados
        let scroll_pose = m.curl[0] < CURL_UP && m.curl[1] < CURL_UP && m.curl[2] > CURL_DOWN && m.curl[3] > CURL_DOWN
            && r_i > c.off_i && r_m > c.off_m;
        let fh = self.frame_size.1;
        if self.scrolling {
            self.scroll_lost = if scroll_pose { 0 } else { self.scroll_lost + 1 };
            if self.scroll_lost >= SCROLL_EXIT_FRAMES {
                self.scrolling = false;
                self.scroll_cnt = 0;
            }
        } else {
            self.scroll_cnt = if scroll_pose { self.scroll_cnt + 1 } else { 0 };
            if self.scroll_cnt >= SCROLL_ENTER_FRAMES && !self.mouse.left_is_down() {
                self.scrolling = true;
                self.scroll_lost = 0;
                self.scroll_ref = m.anchor.1 / fh;
                self.scroll_acc = 0.0;
                self.scroll_pos = self.cursor.unwrap_or(target);
            }
        }
        if self.scrolling {
            let offset = self.scroll_ref - m.anchor.1 / fh; // > 0: mão acima do ponto inicial
            let beyond = offset.abs() - SCROLL_DEAD;
            if beyond > 0.0 {
                self.scroll_acc += (beyond * SCROLL_GAIN).copysign(offset) * dt;
                if self.scroll_acc.abs() >= 30.0 {
                    let amount = self.scroll_acc as i32;
                    self.mouse.wheel(amount);
                    self.scroll_acc -= amount as f32;
                }
            }
            let amount_view = clamp(beyond / (SCROLL_FULL - SCROLL_DEAD), 0.0, 1.0).copysign(offset);
            let cursor = self.scroll_pos;
            self.move_cursor(cursor);
            let nudge = clamp(offset * c.hand_px * 6.0, -1.2 * c.hand_px, 1.2 * c.hand_px);
            let pulses = self.pulses.clone();
            self.hands[p].set_view(cursor, Mode::Rolagem, Role::Principal, c.hand_px,
                                   ViewFlags { scroll: amount_view, nudge, pulses, ..Default::default() });
            return;
        }

        // clique esquerdo / arrastar: polegar + indicador
        let mut cursor = target;
        let sure = self.hands[p].presence >= SURE_PRESENCE;
        if self.mouse.left_is_down() {
            if sure {
                let off = c.off_i + (RELEASE_SPEED_MARGIN * self.hands[p].speed).min(0.15);
                self.release_t = if r_i > off { self.release_t + dt as f64 } else { 0.0 };
            }
            let need = if self.dragging { RELEASE_TIME_DRAG } else { RELEASE_TIME };
            if self.release_t >= need {
                let pos = self.cursor.unwrap_or(target);
                self.mouse.left_up();
                self.release_t = 0.0;
                self.dragging = false;
                self.freeze = Some((now + FREEZE_AFTER_CLICK, pos));
            } else {
                if !self.dragging && dist(target, self.press_target) > self.drag_px {
                    self.dragging = true;
                }
                cursor = if self.dragging { target } else { self.press_pos };
            }
        } else {
            // os dedos fechando puxam a mão junto: o cursor fica parado até o clique,
            // a não ser que a mão se mova de propósito ou o clique não venha
            let h = &self.hands[p];
            let progress = h.progress_i.max(h.progress_m);
            let closing = progress > AIM_HOLD_PROGRESS && h.speed < AIM_HOLD_SPEED && !h.need_open;
            if progress < 0.5 * AIM_HOLD_PROGRESS {
                self.aim_armed = true;
            }
            let k = if dt > 0.0 { (-dt / AIM_RETURN).exp() } else { 1.0 };
            self.aim_offset = (self.aim_offset.0 * k, self.aim_offset.1 * k);
            self.aim_hold = match self.aim_hold {
                Some((pos, t0, since)) if closing && dist(target, t0) <= AIM_HOLD_RADIUS * self.drag_px && now - since < AIM_HOLD_MAX => {
                    Some((pos, t0, since))
                }
                Some((pos, _, _)) => {
                    self.aim_offset = (pos.0 - target.0, pos.1 - target.1);
                    self.aim_armed = false;
                    None
                }
                None if closing && self.aim_armed => Some((self.cursor.unwrap_or(target), target, now)),
                None => None,
            };
            cursor = match self.aim_hold {
                Some((pos, _, _)) => pos,
                None => (target.0 + self.aim_offset.0, target.1 + self.aim_offset.1),
            };
            let is_pinch = self.hands[p].pinching(c);
            if sure {
                self.press_cnt = if is_pinch { self.press_cnt + 1 } else { 0 };
            }
            let mut ready = sure && is_pinch && (self.press_cnt >= CONFIRM_FRAMES || r_i < c.on_i * STRONG_PINCH);
            let other = &self.hands[o];
            let other_closing = other.progress_i > 0.25 || now < other.closing_until;
            if ready && self.touch.is_some() && other.fresh && !other.need_open && other_closing {
                // a outra mão também está fazendo pinça: pode ser um zoom, espera um pouco
                let start = *self.press_wait.get_or_insert(now);
                if now - start < TOUCH_WAIT {
                    ready = false;
                }
            }
            if !is_pinch {
                self.press_wait = None;
            }
            if ready {
                let mut pos = if self.frozen(now, target) { self.freeze.unwrap().1 } else { cursor };
                if let Some((t, lp)) = self.last_click {
                    if now - t < self.dbl_time && dist(pos, lp) < self.dbl_px {
                        pos = lp; // duplo clique sai no mesmo ponto
                    }
                }
                self.move_cursor(pos);
                self.mouse.left_down();
                self.press_cnt = 0;
                self.release_t = 0.0;
                self.press_wait = None;
                self.press_pos = pos;
                self.press_target = target;
                self.dragging = false;
                self.freeze = None;
                self.aim_hold = None;
                self.aim_offset = (0.0, 0.0);
                self.last_click = Some((now, pos));
                self.pulses.push((now, PulseKind::Left, pos));
                cursor = pos;
            }
        }

        // clique direito: polegar + médio
        if !self.mouse.left_is_down() {
            if self.right_latched {
                if r_m > c.off_m {
                    self.right_latched = false;
                }
            } else {
                let is_right = r_m < c.on_m && r_m < r_i && !self.hands[p].need_open;
                if sure {
                    self.right_cnt = if is_right { self.right_cnt + 1 } else { 0 };
                }
                if sure && is_right && (self.right_cnt >= CONFIRM_FRAMES || r_m < c.on_m * STRONG_PINCH) {
                    let pos = if self.frozen(now, target) { self.freeze.unwrap().1 } else { cursor };
                    self.move_cursor(pos);
                    self.mouse.right_click();
                    self.aim_hold = None;
                    self.aim_offset = (0.0, 0.0);
                    self.right_latched = true;
                    self.right_cnt = 0;
                    self.freeze = Some((now + FREEZE_AFTER_CLICK, pos));
                    self.pulses.push((now, PulseKind::Right, pos));
                }
            }
            if self.frozen(now, target) {
                cursor = self.freeze.unwrap().1;
            }
        }

        self.move_cursor(cursor);
        let mode = if self.dragging {
            Mode::Arrastando
        } else if self.mouse.left_is_down() {
            Mode::Clicando
        } else {
            Mode::Mover
        };
        let flags = ViewFlags { pressed: self.mouse.left_is_down(), dragging: self.dragging,
                                pulses: self.pulses.clone(), ..Default::default() };
        self.hands[p].set_view(cursor, mode, Role::Principal, c.hand_px, flags);
    }

    fn frozen(&mut self, now: f64, target: P2) -> bool {
        match self.freeze {
            None => false,
            Some((until, pos)) => {
                if now >= until || dist(target, pos) > self.drag_px {
                    self.freeze = None;
                    false
                } else {
                    true
                }
            }
        }
    }

    fn move_cursor(&mut self, pos: P2) {
        let p = (pos.0.round() as i32, pos.1.round() as i32);
        if Some(p) != self.last_move {
            self.mouse.move_to(p.0, p.1);
            self.last_move = Some(p);
        }
        self.cursor = Some(pos);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    const OPEN: [P2; 21] = [
        (0.50, 0.75), (0.44, 0.70), (0.40, 0.65), (0.37, 0.60), (0.35, 0.56),
        (0.45, 0.55), (0.44, 0.47), (0.435, 0.42), (0.43, 0.38),
        (0.50, 0.54), (0.50, 0.45), (0.50, 0.40), (0.50, 0.35),
        (0.55, 0.55), (0.555, 0.47), (0.56, 0.42), (0.565, 0.38),
        (0.59, 0.58), (0.60, 0.52), (0.61, 0.48), (0.615, 0.45),
    ];
    const K: f32 = 0.09 / 100.8; // metros por px da câmera (palma de 9 cm)

    fn pose(changes: &[(usize, P2)]) -> [P2; 21] {
        let mut p = OPEN;
        for &(i, v) in changes {
            p[i] = v;
        }
        p
    }
    fn pinch_l() -> [P2; 21] {
        pose(&[(7, (0.38, 0.50)), (8, (0.36, 0.55))])
    }
    fn pinch_r() -> [P2; 21] {
        pose(&[(11, (0.42, 0.50)), (12, (0.36, 0.555))])
    }
    fn peace() -> [P2; 21] {
        pose(&[(15, (0.555, 0.53)), (16, (0.55, 0.58)), (19, (0.59, 0.60)), (20, (0.58, 0.62)),
               (3, (0.47, 0.62)), (4, (0.53, 0.60))])
    }
    fn interp(a: &[P2; 21], b: &[P2; 21], t: f32) -> [P2; 21] {
        let mut o = *a;
        for i in 0..21 {
            o[i] = (a[i].0 + (b[i].0 - a[i].0) * t, a[i].1 + (b[i].1 - a[i].1) * t);
        }
        o
    }
    fn obs(p: &[P2; 21], dx: f32, dy: f32, zs: &[(usize, f32)]) -> HandObs {
        let mut pts = [(0.0, 0.0); 21];
        let mut world = [[0.0; 3]; 21];
        for i in 0..21 {
            let (x, y) = ((p[i].0 + dx) * 640.0, (p[i].1 + dy) * 480.0);
            pts[i] = (x, y);
            world[i] = [x * K, y * K, zs.iter().find(|z| z.0 == i).map(|z| z.1).unwrap_or(0.0)];
        }
        HandObs { pts, world: Some(world), presence: 1.0 }
    }

    #[derive(Default)]
    struct Log {
        ev: Vec<String>,
        pos: (i32, i32),
        down: bool,
        touch: Vec<(String, [P2; 2])>,
    }
    struct FakeMouse(Rc<RefCell<Log>>);
    impl MouseOut for FakeMouse {
        fn move_to(&mut self, x: i32, y: i32) {
            self.0.borrow_mut().pos = (x, y);
        }
        fn left_down(&mut self) {
            let mut l = self.0.borrow_mut();
            l.down = true;
            let p = l.pos;
            l.ev.push(format!("LD{p:?}"));
        }
        fn left_up(&mut self) {
            let mut l = self.0.borrow_mut();
            if l.down {
                l.down = false;
                let p = l.pos;
                l.ev.push(format!("LU{p:?}"));
            }
        }
        fn right_click(&mut self) {
            self.0.borrow_mut().ev.push("RC".into());
        }
        fn wheel(&mut self, a: i32) {
            self.0.borrow_mut().ev.push(format!("W{}", a.signum()));
        }
        fn left_is_down(&self) -> bool {
            self.0.borrow().down
        }
    }
    struct FakeTouch(Rc<RefCell<Log>>);
    impl TouchOut for FakeTouch {
        fn down(&mut self, p: [P2; 2]) -> bool {
            self.0.borrow_mut().touch.push(("down".into(), p));
            true
        }
        fn move_to(&mut self, p: [P2; 2]) {
            self.0.borrow_mut().touch.push(("move".into(), p));
        }
        fn up(&mut self) {
            self.0.borrow_mut().touch.push(("up".into(), [(0.0, 0.0); 2]));
        }
    }

    struct Rig {
        c: Controller,
        log: Rc<RefCell<Log>>,
        t: f64,
    }
    impl Rig {
        fn new() -> Self {
            let log = Rc::new(RefCell::new(Log::default()));
            let c = Controller::new(Box::new(FakeMouse(log.clone())), Some(Box::new(FakeTouch(log.clone()))),
                                    1920.0, 1080.0, Settings::default(), 0.5);
            Rig { c, log, t: 0.0 }
        }
        fn run(&mut self, n: usize, hands: &[HandObs]) {
            for _ in 0..n {
                self.t += 1.0 / 30.0;
                self.c.update(hands, 640.0, 480.0, self.t);
            }
        }
        fn one(&mut self, n: usize, p: &[P2; 21]) {
            self.run(n, &[obs(p, 0.0, 0.0, &[])]);
        }
        fn kinds(&self) -> Vec<String> {
            self.log.borrow().ev.iter().map(|e| e.chars().take(2).collect()).collect()
        }
        fn clear(&mut self) {
            self.log.borrow_mut().ev.clear();
            self.log.borrow_mut().touch.clear();
        }
        fn pos(&self) -> (i32, i32) {
            self.log.borrow().pos
        }
    }

    #[test]
    fn mover_e_mira_presa_ao_cursor() {
        let mut r = Rig::new();
        r.one(20, &OPEN);
        let v = r.c.view().clone();
        assert_eq!(v.mode, Mode::Mover);
        let hand = v.hand.unwrap();
        assert!((dist(hand[0], hand[9]) - r.c.hand_px()).abs() < 3.0);
        let mid = ((hand[4].0 + hand[8].0) / 2.0, (hand[4].1 + hand[8].1) / 2.0);
        assert!(dist(mid, v.cursor.unwrap()) < 1.0);
        let p0 = r.pos();
        r.run(20, &[obs(&OPEN, 0.1, 0.0, &[])]);
        assert!(r.pos().0 - p0.0 > 380, "{p0:?} -> {:?}", r.pos());
        assert!(r.kinds().is_empty());
    }

    #[test]
    fn pinca_clica_exatamente_na_mira() {
        let mut r = Rig::new();
        r.one(30, &OPEN);
        let c0 = r.pos();
        for i in 1..=6 {
            r.one(1, &interp(&OPEN, &pinch_l(), i as f32 / 6.0));
        }
        r.one(6, &pinch_l());
        assert_eq!(r.kinds(), vec!["LD"]);
        let press = r.pos();
        assert!(dist((press.0 as f32, press.1 as f32), (c0.0 as f32, c0.1 as f32)) <= 3.0, "{c0:?} {press:?}");
        for i in 1..=3 {
            r.one(1, &interp(&pinch_l(), &OPEN, i as f32 / 3.0));
        }
        r.one(3, &OPEN);
        assert_eq!(r.kinds(), vec!["LD", "LU"]);
        assert_eq!(r.pos(), press, "soltou no mesmo ponto");
    }

    #[test]
    fn arrastar_so_com_movimento_de_verdade() {
        let mut r = Rig::new();
        r.one(30, &OPEN);
        r.one(4, &pinch_l());
        let down = r.pos();
        r.run(8, &[obs(&pinch_l(), 0.002, 0.0, &[])]);
        assert!(!r.c.view().dragging && r.pos() == down);
        r.run(10, &[obs(&pinch_l(), 0.04, 0.0, &[])]);
        assert!(r.c.view().dragging && r.pos().0 > down.0 + 100);
        r.run(2, &[obs(&OPEN, 0.04, 0.0, &[])]);
        assert!(r.c.mouse.left_is_down(), "soltou cedo demais");
        r.run(4, &[obs(&OPEN, 0.04, 0.0, &[])]);
        assert_eq!(r.kinds(), vec!["LD", "LU"]);
    }

    #[test]
    fn mao_escorregando_ao_fechar_nao_tira_a_mira() {
        let mut r = Rig::new();
        r.one(30, &OPEN);
        let c0 = r.pos();
        // a mão inteira desce um pouco enquanto os dedos fecham (~20 px na tela)
        for i in 1..=6 {
            let k = i as f32 / 6.0;
            r.run(1, &[obs(&interp(&OPEN, &pinch_l(), k), 0.0, 0.005 * k, &[])]);
        }
        r.run(4, &[obs(&pinch_l(), 0.0, 0.005, &[])]);
        assert_eq!(r.kinds(), vec!["LD"]);
        let press = r.pos();
        // a mira só para quando a pinça já está fechando: sobra menos da metade do escorregão
        assert!(dist((press.0 as f32, press.1 as f32), (c0.0 as f32, c0.1 as f32)) <= 7.0, "{c0:?} {press:?}");
    }

    #[test]
    fn pinca_pela_metade_nao_prende_o_cursor() {
        let mut r = Rig::new();
        r.one(30, &OPEN);
        let half = interp(&OPEN, &pinch_l(), 0.7);
        r.one(30, &half);
        assert!(r.kinds().is_empty());
        assert!(r.c.main().progress_i > AIM_HOLD_PROGRESS, "a pinça pela metade tem que ligar a mira parada");
        // passado o tempo máximo da mira, o cursor volta a seguir a mão, sem pulo
        let start = r.pos();
        let mut prev = start;
        let mut max_step = 0;
        for i in 1..=15 {
            r.run(1, &[obs(&half, 0.002 * i as f32, 0.0, &[])]);
            max_step = max_step.max((r.pos().0 - prev.0).abs());
            prev = r.pos();
        }
        assert!(r.pos().0 - start.0 > 80, "{start:?} -> {:?}", r.pos());
        assert!(max_step < 30, "passo máximo {max_step}");
    }

    #[test]
    fn quadro_incerto_nao_solta_o_arrasto() {
        let mut r = Rig::new();
        r.one(30, &OPEN);
        r.one(4, &pinch_l());
        r.run(10, &[obs(&pinch_l(), 0.04, 0.0, &[])]);
        assert!(r.c.view().dragging);
        let mut blur = obs(&OPEN, 0.04, 0.0, &[]);
        blur.presence = 0.45;
        r.run(10, &[blur]);
        assert!(r.c.mouse.left_is_down(), "quadros com pouca confiança não soltam");
        r.run(8, &[obs(&OPEN, 0.04, 0.0, &[])]);
        assert_eq!(r.kinds(), vec!["LD", "LU"]);
    }

    #[test]
    fn duplo_clique_no_mesmo_ponto() {
        let mut r = Rig::new();
        r.one(30, &OPEN);
        r.one(4, &pinch_l());
        r.one(4, &OPEN);
        r.run(4, &[obs(&pinch_l(), 0.004, 0.0, &[])]);
        r.run(4, &[obs(&OPEN, 0.004, 0.0, &[])]);
        let ev = r.log.borrow().ev.clone();
        assert_eq!(r.kinds(), vec!["LD", "LU", "LD", "LU"]);
        assert_eq!(ev[0], ev[2], "{ev:?}");
    }

    #[test]
    fn clique_direito() {
        let mut r = Rig::new();
        r.one(30, &OPEN);
        r.one(10, &pinch_r());
        r.one(10, &OPEN);
        assert_eq!(r.kinds(), vec!["RC"]);
    }

    #[test]
    fn mao_girada_nao_clica() {
        let mut r = Rig::new();
        r.one(30, &OPEN);
        r.run(15, &[obs(&pinch_l(), 0.0, 0.0, &[(4, 0.06), (3, 0.04)])]);
        assert!(r.kinds().is_empty(), "{:?}", r.kinds());
    }

    #[test]
    fn rolagem() {
        let mut r = Rig::new();
        r.one(30, &OPEN);
        r.one(8, &peace());
        assert_eq!(r.c.view().mode, Mode::Rolagem);
        let cur = r.pos();
        r.run(15, &[obs(&peace(), 0.0, -0.12, &[])]);
        assert!(r.kinds().iter().all(|k| k == "W1") && !r.kinds().is_empty());
        assert!(r.c.view().scroll > 0.5 && r.pos() == cur);
        r.clear();
        r.run(15, &[obs(&peace(), 0.0, 0.12, &[])]);
        assert!(r.kinds().iter().all(|k| k == "W-") && !r.kinds().is_empty());
        r.one(10, &OPEN);
        assert_eq!(r.c.view().mode, Mode::Mover);
    }

    #[test]
    fn mao_perdida_solta_o_botao_e_camera_lenta() {
        let mut r = Rig::new();
        r.one(30, &OPEN);
        r.one(5, &pinch_l());
        assert!(r.c.mouse.left_is_down());
        r.run(3, &[]);
        assert!(r.c.mouse.left_is_down() && r.c.view().visible);
        r.run(45, &[]);
        assert!(!r.c.mouse.left_is_down() && !r.c.view().visible && !r.c.hand_active(r.t));
        // some por 0,5 s com a pinça feita (mão borrada no arrasto): continua apertado
        r.one(10, &OPEN);
        r.one(5, &pinch_l());
        r.t += 0.25;
        r.c.update(&[], 640.0, 480.0, r.t);
        r.t += 0.25;
        r.c.update(&[obs(&pinch_l(), 0.0, 0.0, &[])], 640.0, 480.0, r.t);
        assert!(r.c.mouse.left_is_down(), "perda curta não pode soltar");
        // some por mais de 1,2 s: solta, e só clica de novo depois de abrir a mão
        r.t += 1.5;
        r.c.update(&[], 640.0, 480.0, r.t);
        assert!(!r.c.mouse.left_is_down());
        r.one(5, &pinch_l());
        assert!(!r.c.mouse.left_is_down(), "não pode clicar antes de abrir a mão");
    }

    #[test]
    fn pausa() {
        let mut r = Rig::new();
        r.one(10, &OPEN);
        r.one(5, &pinch_l());
        r.c.set_paused(true);
        assert!(!r.c.mouse.left_is_down() && !r.c.view().visible);
        let n = r.kinds().len();
        r.one(10, &pinch_r());
        assert_eq!(r.kinds().len(), n);
        assert_eq!(r.c.view().mode, Mode::Pausado);
        r.c.set_paused(false);
        r.one(10, &OPEN);
        assert!(r.c.view().visible);
    }

    #[test]
    fn calibracao_boa_ruim_e_sem_pinca() {
        let mut r = Rig::new();
        r.c.start_calibration(r.t);
        r.one(60, &OPEN);
        assert_eq!(r.c.calibration_status(r.t).unwrap().step, 2);
        r.run(30, &[]);
        assert_eq!(r.c.calibration_status(r.t).unwrap().step, 2);
        r.one(64, &pinch_l());
        assert_eq!(r.c.calibration_status(r.t).unwrap().step, 3);
        r.one(64, &pinch_r());
        assert!(!r.c.calibrating() && r.kinds().is_empty(), "{:?}", r.kinds());
        let ev = r.c.pop_events();
        assert!(matches!(ev.last(), Some(Event::CalibDone { .. })), "{ev:?}");
        let s = r.c.settings.clone();
        assert!(s.calibrated && s.on_i >= 0.12 && s.on_i < s.off_i && s.on_i <= 0.40);
        r.one(20, &OPEN);
        r.one(5, &pinch_l());
        r.one(5, &OPEN);
        assert_eq!(r.kinds(), vec!["LD", "LU"]);
        // pinça "mal vista" (dedos não chegam a encostar): recusa e mantém os ajustes
        let before = r.c.settings.on_i;
        let half = interp(&OPEN, &pinch_l(), 0.62);
        r.c.start_calibration(r.t);
        r.one(60, &OPEN);
        r.one(64, &half);
        r.one(64, &pinch_r());
        let ev = r.c.pop_events();
        assert!(ev.contains(&Event::CalibFail), "{ev:?}");
        assert_eq!(r.c.settings.on_i, before);
        // sem pinça: desiste depois do tempo limite
        r.c.start_calibration(r.t);
        r.one(60 + 30 * 16, &OPEN);
        assert!(!r.c.calibrating() && r.c.pop_events().contains(&Event::CalibFail));
    }

    #[test]
    fn mao_aparecendo_em_pinca_nao_clica() {
        let mut r = Rig::new();
        r.one(10, &pinch_l());
        assert!(r.kinds().is_empty());
        r.one(5, &OPEN);
        r.one(5, &pinch_l());
        assert_eq!(r.kinds(), vec!["LD"]);
    }

    const L: f32 = -0.17;
    const R: f32 = 0.17;

    #[test]
    fn duas_maos_e_toque() {
        let mut r = Rig::new();
        r.run(15, &[obs(&OPEN, L, 0.0, &[])]);
        let first = r.c.primary;
        r.run(15, &[obs(&OPEN, L, 0.0, &[]), obs(&OPEN, R, 0.0, &[])]);
        assert_eq!(r.c.primary, first);
        let (vm, vs) = (r.c.hands[first].view.clone(), r.c.hands[1 - first].view.clone());
        assert!(vm.visible && vs.visible && vm.role == Role::Principal && vs.role == Role::Segunda);
        assert!(vm.cursor.unwrap().0 < vs.cursor.unwrap().0);
        // lista trocada: cada mão continua na sua janela
        r.run(5, &[obs(&OPEN, R, 0.0, &[]), obs(&OPEN, L, 0.0, &[])]);
        assert!(r.c.hands[first].view.cursor.unwrap().0 < r.c.hands[1 - first].view.cursor.unwrap().0);
        // pinça só na segunda: nada
        r.run(10, &[obs(&OPEN, L, 0.0, &[]), obs(&pinch_l(), R, 0.0, &[])]);
        assert!(r.kinds().is_empty() && r.log.borrow().touch.is_empty());
        r.run(10, &[obs(&OPEN, L, 0.0, &[]), obs(&OPEN, R, 0.0, &[])]);
        // pinça nas duas: toque de dois dedos, afastando
        let half = interp(&OPEN, &pinch_l(), 0.6);
        r.run(2, &[obs(&half, L, 0.0, &[]), obs(&half, R, 0.0, &[])]);
        r.run(4, &[obs(&pinch_l(), L, 0.0, &[]), obs(&pinch_l(), R, 0.0, &[])]);
        assert!(r.c.touching && r.kinds().is_empty());
        let d0 = { let t = &r.log.borrow().touch; dist(t[0].1[0], t[0].1[1]) };
        for i in 1..=10 {
            let d = 0.01 * i as f32;
            r.run(1, &[obs(&pinch_l(), L - d, 0.0, &[]), obs(&pinch_l(), R + d, 0.0, &[])]);
        }
        let d1 = { let t = &r.log.borrow().touch; let mv = t.iter().rev().find(|x| x.0 == "move").unwrap(); dist(mv.1[0], mv.1[1]) };
        assert!(d1 > d0 + 150.0, "{d0} {d1}");
        r.run(4, &[obs(&OPEN, L - 0.1, 0.0, &[]), obs(&OPEN, R + 0.1, 0.0, &[])]);
        assert!(!r.c.touching && r.log.borrow().touch.last().unwrap().0 == "up" && r.kinds().is_empty());
        // espera curta: a outra mão a caminho vira toque, não clique
        r.clear();
        r.run(10, &[obs(&OPEN, L, 0.0, &[]), obs(&OPEN, R, 0.0, &[])]);
        r.run(3, &[obs(&pinch_l(), L, 0.0, &[]), obs(&half, R, 0.0, &[])]);
        assert!(r.kinds().is_empty());
        r.run(3, &[obs(&pinch_l(), L, 0.0, &[]), obs(&pinch_l(), R, 0.0, &[])]);
        assert!(r.log.borrow().touch.first().map(|t| t.0 == "down").unwrap_or(false) && r.kinds().is_empty());
        r.run(5, &[obs(&OPEN, L, 0.0, &[]), obs(&OPEN, R, 0.0, &[])]);
        // a outra desiste: o clique sai depois da espera
        r.clear();
        r.run(10, &[obs(&OPEN, L, 0.0, &[]), obs(&OPEN, R, 0.0, &[])]);
        r.run(12, &[obs(&pinch_l(), L, 0.0, &[]), obs(&half, R, 0.0, &[])]);
        assert_eq!(r.kinds(), vec!["LD"]);
        r.run(5, &[obs(&OPEN, L, 0.0, &[]), obs(&OPEN, R, 0.0, &[])]);
        // a principal sai: a outra assume (sem clicar enquanto está em pinça)
        r.clear();
        r.run(20, &[obs(&pinch_l(), R, 0.0, &[])]);
        assert_ne!(r.c.primary, first);
        assert!(r.kinds().is_empty());
        r.run(5, &[obs(&OPEN, R, 0.0, &[])]);
        r.run(5, &[obs(&pinch_l(), R, 0.0, &[])]);
        r.run(5, &[obs(&OPEN, R, 0.0, &[])]);
        assert_eq!(r.kinds(), vec!["LD", "LU"]);
        // mesma mão detectada duas vezes conta como uma
        r.run(30, &[]);
        r.run(10, &[obs(&OPEN, 0.0, 0.0, &[]), obs(&OPEN, 0.004, 0.0, &[])]);
        assert_eq!(r.c.hands.iter().filter(|h| h.view.visible).count(), 1);
    }

    #[test]
    fn ajustes() {
        let s: Settings = serde_json::from_str(r#"{"visual":"esqueleto","hand_size":9,"on_i":0.45,"off_i":0.642}"#).unwrap();
        let mut s = s;
        s.sanitize();
        assert_eq!(s.visual, Visual::Esqueleto);
        assert_eq!(s.hand_size, HAND_SIZE_MAX);
        assert!(s.on_i <= 0.40 && s.off_i <= 0.70, "limites fora da faixa são corrigidos");
        assert!(!s.calibrated && s.version == SETTINGS_VERSION, "calibração da medida antiga não vale");
        assert_eq!(thresholds_from(0.1, 1.0), (0.325, 0.505));
    }
}
