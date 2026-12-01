//! Reconhecimento das mãos com os modelos de palma e de pontos do MediaPipe
//! (convertidos para ONNX).
//!
//! palma (192x192, com tarjas) -> NMS ponderado -> recorte girado da mão
//! -> 21 pontos (224x224). No quadro seguinte o recorte sai dos próprios
//! pontos, então a palma só é procurada quando falta mão.

use ort::session::Session;
use ort::value::Tensor;
use std::f32::consts::PI;
use std::path::Path;

const PALM: usize = 192;
const LM: usize = 224;
const PALM_SCORE: f32 = 0.3; // baixo de propósito: o modelo dos pontos confirma se é mão
const NMS_IOU: f32 = 0.3;
const PRESENCE: f32 = 0.5; // mão nova
const PRESENCE_TRACK: f32 = 0.4; // mão que já estava sendo acompanhada
const MAX_HANDS: usize = 2;
const COAST_FRAMES: u32 = 2; // quadros que uma mão perdida continua sendo procurada onde deveria estar
const TRACK_IDS: [usize; 12] = [0, 1, 2, 3, 5, 6, 9, 10, 13, 14, 17, 18];

/// Imagem RGB (3 bytes por pixel, de cima para baixo).
pub struct Image<'a> {
    pub w: usize,
    pub h: usize,
    pub rgb: &'a [u8],
}

#[derive(Clone, Debug)]
pub struct HandDet {
    pub pts: [[f32; 3]; 21],   // px da imagem (x, y) + profundidade relativa
    pub world: [[f32; 3]; 21], // metros, centrado na mão
    pub presence: f32,
}

struct Track {
    pts: [[f32; 3]; 21],
    vel: (f32, f32), // deslocamento da palma por quadro, px
    missed: u32,
}

fn palm_center(p: &[[f32; 3]; 21]) -> (f32, f32) {
    let ids = [0, 5, 9, 13, 17];
    (ids.iter().map(|&i| p[i][0]).sum::<f32>() / 5.0, ids.iter().map(|&i| p[i][1]).sum::<f32>() / 5.0)
}

/// Recorte do próximo quadro: sai dos pontos do último, adiantado pela velocidade
/// da mão e um pouco maior quando ela se move rápido (senão ela sai do recorte).
fn predicted_roi(t: &Track) -> Roi {
    let mut r = roi_from_landmarks(&t.pts);
    let k = 0.8 * (t.missed + 1) as f32;
    r.cx += t.vel.0 * k;
    r.cy += t.vel.1 * k;
    let speed = t.vel.0.hypot(t.vel.1) * k / r.size;
    r.size *= 1.0 + (1.5 * speed).min(0.25);
    r
}

#[derive(Clone, Copy, Debug)]
struct Roi {
    cx: f32,
    cy: f32,
    size: f32,
    rot: f32,
}

impl Roi {
    /// ponto (u, v) da entrada n x n -> pixel da imagem
    fn to_image(&self, u: f32, v: f32, n: usize) -> (f32, f32) {
        let k = self.size / n as f32;
        let (lx, ly) = ((u - n as f32 / 2.0) * k, (v - n as f32 / 2.0) * k);
        let (s, c) = self.rot.sin_cos();
        (self.cx + c * lx - s * ly, self.cy + s * lx + c * ly)
    }
    /// matriz (saída n x n -> imagem)
    fn matrix(&self, n: usize) -> [f32; 6] {
        let k = self.size / n as f32;
        let (s, c) = self.rot.sin_cos();
        let h = n as f32 / 2.0;
        [k * c, -k * s, self.cx - h * k * (c - s), k * s, k * c, self.cy - h * k * (s + c)]
    }
}

fn norm_rad(r: f32) -> f32 {
    r - 2.0 * PI * ((r + PI) / (2.0 * PI)).floor()
}

struct PalmDet {
    score: f32,
    bx: [f32; 4],
    kps: [f32; 14],
}

fn iou(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let ix = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let iy = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let inter = ix * iy;
    let u = (a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - inter;
    if u > 0.0 { inter / u } else { 0.0 }
}

/// NMS ponderado (como o MediaPipe): caixas sobrepostas viram a média ponderada.
fn weighted_nms(mut dets: Vec<PalmDet>) -> Vec<PalmDet> {
    dets.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap());
    let mut out = vec![];
    while !dets.is_empty() {
        let top_box = dets[0].bx;
        let top_score = dets[0].score;
        let (group, rest): (Vec<PalmDet>, Vec<PalmDet>) = dets.into_iter().partition(|d| iou(&top_box, &d.bx) > NMS_IOU);
        let wsum: f32 = group.iter().map(|d| d.score).sum();
        let mut bx = [0.0; 4];
        let mut kps = [0.0; 14];
        for d in &group {
            for i in 0..4 {
                bx[i] += d.bx[i] * d.score / wsum;
            }
            for i in 0..14 {
                kps[i] += d.kps[i] * d.score / wsum;
            }
        }
        out.push(PalmDet { score: top_score, bx, kps });
        dets = rest;
    }
    out
}

fn roi_from_palm(d: &PalmDet) -> Roi {
    let [x1, y1, x2, y2] = d.bx;
    let (w, h) = (x2 - x1, y2 - y1);
    let (mut cx, mut cy) = ((x1 + x2) / 2.0, (y1 + y2) / 2.0);
    let (p0, p2) = ((d.kps[0], d.kps[1]), (d.kps[4], d.kps[5]));
    let r = norm_rad(PI / 2.0 - (-(p2.1 - p0.1)).atan2(p2.0 - p0.0));
    // desloca meia altura na direção dos dedos e aumenta 2,6x (quadrado)
    cx += 0.5 * h * r.sin();
    cy -= 0.5 * h * r.cos();
    Roi { cx, cy, size: w.max(h) * 2.6, rot: r }
}

fn roi_from_landmarks(p: &[[f32; 3]; 21]) -> Roi {
    let (x0, y0) = (p[0][0], p[0][1]);
    let x1 = ((p[6][0] + p[14][0]) / 2.0 + p[10][0]) / 2.0;
    let y1 = ((p[6][1] + p[14][1]) / 2.0 + p[10][1]) / 2.0;
    let r = norm_rad(PI / 2.0 - (-(y1 - y0)).atan2(x1 - x0));
    let xs: Vec<f32> = TRACK_IDS.iter().map(|&i| p[i][0]).collect();
    let ys: Vec<f32> = TRACK_IDS.iter().map(|&i| p[i][1]).collect();
    let mm = |v: &[f32]| v.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &x| (lo.min(x), hi.max(x)));
    let ((xl, xh), (yl, yh)) = (mm(&xs), mm(&ys));
    let (acx, acy) = ((xl + xh) / 2.0, (yl + yh) / 2.0);
    let (s, c) = (-r).sin_cos();
    let px: Vec<f32> = xs.iter().zip(&ys).map(|(&x, &y)| (x - acx) * c - (y - acy) * s).collect();
    let py: Vec<f32> = xs.iter().zip(&ys).map(|(&x, &y)| (x - acx) * s + (y - acy) * c).collect();
    let ((pxl, pxh), (pyl, pyh)) = (mm(&px), mm(&py));
    let (pcx, pcy) = ((pxl + pxh) / 2.0, (pyl + pyh) / 2.0);
    let (w, h) = (pxh - pxl, pyh - pyl);
    let (sr, cr) = r.sin_cos();
    let mut cx = pcx * cr - pcy * sr + acx;
    let mut cy = pcx * sr + pcy * cr + acy;
    cx += 0.1 * h * sr;
    cy -= 0.1 * h * cr;
    Roi { cx, cy, size: w.max(h) * 2.0, rot: r }
}

/// Recorte n x n com rotação/escala (bilinear, borda preta), valores em 0..1.
fn warp(img: &Image, m: &[f32; 6], n: usize, out: &mut Vec<f32>) {
    out.clear();
    out.resize(n * n * 3, 0.0);
    let (w, h) = (img.w as i32, img.h as i32);
    for v in 0..n {
        for u in 0..n {
            let (fu, fv) = (u as f32 + 0.5, v as f32 + 0.5);
            let sx = m[0] * fu + m[1] * fv + m[2] - 0.5;
            let sy = m[3] * fu + m[4] * fv + m[5] - 0.5;
            let (x0, y0) = (sx.floor() as i32, sy.floor() as i32);
            let (ax, ay) = (sx - x0 as f32, sy - y0 as f32);
            let o = (v * n + u) * 3;
            for (dy, wy) in [(0, 1.0 - ay), (1, ay)] {
                let y = y0 + dy;
                if y < 0 || y >= h || wy == 0.0 {
                    continue;
                }
                for (dx, wx) in [(0, 1.0 - ax), (1, ax)] {
                    let x = x0 + dx;
                    if x < 0 || x >= w || wx == 0.0 {
                        continue;
                    }
                    let i = ((y * w + x) * 3) as usize;
                    let wt = wx * wy / 255.0;
                    out[o] += img.rgb[i] as f32 * wt;
                    out[o + 1] += img.rgb[i + 1] as f32 * wt;
                    out[o + 2] += img.rgb[i + 2] as f32 * wt;
                }
            }
        }
    }
}

/// Redução rápida por média em blocos k x k (inteiros).
fn box_reduce(img: &Image, k: usize) -> (Vec<u8>, usize, usize) {
    let (rw, rh) = (img.w / k, img.h / k);
    let mut acc = vec![0u32; rw * 3];
    let mut out = vec![0u8; rw * rh * 3];
    let div = (k * k) as u32;
    for ry in 0..rh {
        acc.iter_mut().for_each(|a| *a = 0);
        for dy in 0..k {
            let start = (ry * k + dy) * img.w * 3;
            let row = &img.rgb[start..start + rw * k * 3];
            for (rx, chunk) in row.chunks_exact(k * 3).enumerate() {
                let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
                for px in chunk.chunks_exact(3) {
                    r += px[0] as u32;
                    g += px[1] as u32;
                    b += px[2] as u32;
                }
                acc[rx * 3] += r;
                acc[rx * 3 + 1] += g;
                acc[rx * 3 + 2] += b;
            }
        }
        for (o, a) in out[ry * rw * 3..(ry + 1) * rw * 3].iter_mut().zip(&acc) {
            *o = (a / div) as u8;
        }
    }
    (out, rw, rh)
}

fn gen_anchors() -> Vec<(f32, f32)> {
    let mut a = Vec::with_capacity(2016);
    for y in 0..24 {
        for x in 0..24 {
            for _ in 0..2 {
                a.push(((x as f32 + 0.5) / 24.0, (y as f32 + 0.5) / 24.0));
            }
        }
    }
    for y in 0..12 {
        for x in 0..12 {
            for _ in 0..6 {
                a.push(((x as f32 + 0.5) / 12.0, (y as f32 + 0.5) / 12.0));
            }
        }
    }
    a
}

pub struct Detector {
    _env: ort::environment::Environment,
    palm: Session,
    lm: Session,
    anchors: Vec<(f32, f32)>,
    tracked: Vec<Track>,
    frame_i: u64,
    pub backend: &'static str,
    buf: Vec<f32>,
}

impl Detector {
    pub fn new(models: &Path, prefer_gpu: bool) -> Result<Self, String> {
        let env = ort::init().with_name("mao-mouse").build().map_err(|e| e.to_string())?;
        let palm_path = models.join("palm_detection_mediapipe_2023feb.onnx");
        let lm_path = models.join("handpose_estimation_mediapipe_2023feb.onnx");
        let load = |gpu: bool| -> Result<(Session, Session), String> {
            let b = Session::builder(&env).map_err(|e| e.to_string())?;
            let mut b = if gpu {
                let dml = ort::ep::DirectML::default()
                    .with_performance_preference(ort::ep::directml::PerformancePreference::HighPerformance);
                b.with_execution_providers([dml.build().error_on_failure()]).map_err(|e| e.to_string())?
            } else {
                b.with_execution_providers([ort::ep::CPU::default().build()]).map_err(|e| e.to_string())?
            };
            let palm = b.commit_from_file(&palm_path).map_err(|e| e.to_string())?;
            let lm = b.commit_from_file(&lm_path).map_err(|e| e.to_string())?;
            Ok((palm, lm))
        };
        let (palm, lm, backend) = match prefer_gpu.then(|| load(true)) {
            Some(Ok((p, l))) => (p, l, "placa de vídeo (DirectML)"),
            other => {
                if let Some(Err(e)) = other {
                    eprintln!("Placa de vídeo indisponível ({e}); usando o processador.");
                }
                let (p, l) = load(false)?;
                (p, l, "processador")
            }
        };
        Ok(Detector { _env: env, palm, lm, anchors: gen_anchors(), tracked: vec![], frame_i: 0,
                      backend, buf: Vec::with_capacity(LM * LM * 3) })
    }

    fn detect_palms(&mut self, img: &Image) -> Result<Vec<PalmDet>, String> {
        // reduz por média em blocos antes do bilinear (menos serrilhado: acha
        // mãos pequenas e cortadas na borda com mais facilidade) e põe tarjas pretas
        let scale = PALM as f32 / img.w.max(img.h) as f32;
        let px = (PALM as f32 - img.w as f32 * scale) / 2.0;
        let py = (PALM as f32 - img.h as f32 * scale) / 2.0;
        let k = (img.w.max(img.h) / PALM).max(1);
        let (small, rw, rh) = box_reduce(img, k);
        let reduced = Image { w: rw, h: rh, rgb: &small };
        let sk = scale * k as f32;
        let m = [1.0 / sk, 0.0, -px / sk, 0.0, 1.0 / sk, -py / sk];
        warp(&reduced, &m, PALM, &mut self.buf);
        let input = Tensor::from_array(([1usize, PALM, PALM, 3], self.buf.clone())).map_err(|e| e.to_string())?;
        let out = self.palm.run(ort::inputs!["input_1" => input]).map_err(|e| e.to_string())?;
        let (_, raw) = out["Identity"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let (_, sc) = out["Identity_1"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let n = PALM as f32;
        let mut dets = vec![];
        for (i, &s) in sc.iter().enumerate() {
            let score = 1.0 / (1.0 + (-s.clamp(-100.0, 100.0)).exp());
            if score < PALM_SCORE {
                continue;
            }
            let r = &raw[i * 18..i * 18 + 18];
            let (ax, ay) = self.anchors[i];
            let (cx, cy) = (r[0] / n + ax, r[1] / n + ay);
            let (w, h) = (r[2] / n, r[3] / n);
            let to_img = |x: f32, y: f32| ((x * n - px) / scale, (y * n - py) / scale);
            let (x1, y1) = to_img(cx - w / 2.0, cy - h / 2.0);
            let (x2, y2) = to_img(cx + w / 2.0, cy + h / 2.0);
            let mut kps = [0.0; 14];
            for k in 0..7 {
                let (kx, ky) = to_img(r[4 + 2 * k] / n + ax, r[5 + 2 * k] / n + ay);
                kps[2 * k] = kx;
                kps[2 * k + 1] = ky;
            }
            dets.push(PalmDet { score, bx: [x1, y1, x2, y2], kps });
        }
        Ok(weighted_nms(dets))
    }

    fn landmarks(&mut self, img: &Image, roi: &Roi) -> Result<HandDet, String> {
        warp(img, &roi.matrix(LM), LM, &mut self.buf);
        let input = Tensor::from_array(([1usize, LM, LM, 3], self.buf.clone())).map_err(|e| e.to_string())?;
        let out = self.lm.run(ort::inputs!["input_1" => input]).map_err(|e| e.to_string())?;
        let get = |name: &str| -> Result<Vec<f32>, String> {
            Ok(out[name].try_extract_tensor::<f32>().map_err(|e| e.to_string())?.1.to_vec())
        };
        // Identity_2 (mão esquerda/direita) não é usado
        let (lm, presence, world) = (get("Identity")?, get("Identity_1")?, get("Identity_3")?);
        let mut pts = [[0.0; 3]; 21];
        let mut wl = [[0.0; 3]; 21];
        let k = roi.size / LM as f32;
        for i in 0..21 {
            let (x, y) = roi.to_image(lm[i * 3], lm[i * 3 + 1], LM);
            pts[i] = [x, y, lm[i * 3 + 2] * k];
            wl[i] = [world[i * 3], world[i * 3 + 1], world[i * 3 + 2]];
        }
        Ok(HandDet { pts, world: wl, presence: presence[0] })
    }

    /// Acha/acompanha até duas mãos neste quadro.
    pub fn process(&mut self, img: &Image) -> Result<Vec<HandDet>, String> {
        self.frame_i += 1;
        let mut found: Vec<(HandDet, (f32, f32))> = vec![];
        let mut coasting: Vec<Track> = vec![];
        for t in std::mem::take(&mut self.tracked) {
            let h = self.landmarks(img, &predicted_roi(&t))?;
            if h.presence >= PRESENCE_TRACK {
                let (a, b) = (palm_center(&t.pts), palm_center(&h.pts));
                let n = (t.missed + 1) as f32;
                found.push((h, ((b.0 - a.0) / n, (b.1 - a.1) / n)));
            } else if t.missed < COAST_FRAMES {
                coasting.push(Track { missed: t.missed + 1, ..t });
            }
        }
        // a palma é procurada quando falta mão ou uma acabou de se perder (no mesmo
        // quadro, para não perder tempo); com uma mão só, a cada 3 quadros
        let need_palm = found.len() < MAX_HANDS && (found.is_empty() || !coasting.is_empty() || self.frame_i % 3 == 0);
        if need_palm {
            for d in self.detect_palms(img)? {
                if found.len() >= MAX_HANDS {
                    break;
                }
                let r = roi_from_palm(&d);
                let known = found.iter().any(|(h, _)| {
                    let o = roi_from_landmarks(&h.pts);
                    (r.cx - o.cx).hypot(r.cy - o.cy) < 0.5 * o.size
                });
                if known {
                    continue;
                }
                let mut h = self.landmarks(img, &r)?;
                if h.presence >= 0.3 {
                    // mão nova: segunda passada com o recorte calculado pelos próprios pontos
                    h = self.landmarks(img, &roi_from_landmarks(&h.pts))?;
                }
                if h.presence >= PRESENCE {
                    found.push((h, (0.0, 0.0)));
                }
            }
        }
        // a mesma mão achada duas vezes: fica a de maior confiança
        found.sort_by(|a, b| b.0.presence.partial_cmp(&a.0.presence).unwrap());
        let mut uniq: Vec<(HandDet, (f32, f32))> = vec![];
        for (h, v) in found {
            let dup = uniq.iter().any(|(u, _)| {
                let palm = (u.pts[0][0] - u.pts[9][0]).hypot(u.pts[0][1] - u.pts[9][1]);
                (h.pts[9][0] - u.pts[9][0]).hypot(h.pts[9][1] - u.pts[9][1]) < 0.3 * palm
            });
            if !dup {
                uniq.push((h, v));
            }
        }
        self.tracked = uniq.iter().map(|(h, v)| Track { pts: h.pts, vel: *v, missed: 0 }).collect();
        for c in coasting {
            let palm = (c.pts[0][0] - c.pts[9][0]).hypot(c.pts[0][1] - c.pts[9][1]);
            let (cx, cy) = palm_center(&c.pts);
            let near = self.tracked.iter().any(|t| {
                let (x, y) = palm_center(&t.pts);
                (x - cx).hypot(y - cy) < palm
            });
            if !near && self.tracked.len() < MAX_HANDS {
                self.tracked.push(c);
            }
        }
        Ok(uniq.into_iter().map(|(h, _)| h).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ancoras_e_recorte() {
        assert_eq!(gen_anchors().len(), 2016);
        // mão em pé: rotação zero; recorte de volta para a imagem
        let roi = Roi { cx: 300.0, cy: 200.0, size: 224.0, rot: 0.0 };
        let (x, y) = roi.to_image(112.0, 112.0, LM);
        assert!((x - 300.0).abs() < 1e-3 && (y - 200.0).abs() < 1e-3);
        // apontando para a direita: rotação de 90 graus
        let d = PalmDet { score: 1.0, bx: [0.0, 0.0, 10.0, 10.0], kps: [0.0, 0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] };
        let r = roi_from_palm(&d);
        assert!((r.rot - PI / 2.0).abs() < 1e-4, "{}", r.rot);
        assert!(r.cx > 5.0, "desloca na direção dos dedos");
    }
}
