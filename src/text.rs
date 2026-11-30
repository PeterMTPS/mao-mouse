//! Texto com acentos (fonte Segoe UI do Windows) desenhado em imagens BGRA
//! com alfa pré-multiplicado.

use std::collections::HashMap;

pub struct Fonts {
    regular: Option<fontdue::Font>,
    bold: Option<fontdue::Font>,
    cache: HashMap<(char, u32, bool), (fontdue::Metrics, Vec<u8>)>,
}

fn load(names: &[&str]) -> Option<fontdue::Font> {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    names.iter().find_map(|n| {
        let bytes = std::fs::read(format!("{dir}\\Fonts\\{n}")).ok()?;
        fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()
    })
}

impl Fonts {
    pub fn load() -> Self {
        Fonts {
            regular: load(&["segoeui.ttf", "arial.ttf"]),
            bold: load(&["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf"]),
            cache: HashMap::new(),
        }
    }

    fn font(&self, bold: bool) -> Option<&fontdue::Font> {
        if bold { self.bold.as_ref().or(self.regular.as_ref()) } else { self.regular.as_ref() }
    }

    fn glyph(&mut self, c: char, size: f32, bold: bool) -> Option<&(fontdue::Metrics, Vec<u8>)> {
        let key = (c, (size * 4.0) as u32, bold);
        if !self.cache.contains_key(&key) {
            let g = self.font(bold)?.rasterize(c, size);
            if self.cache.len() > 2000 {
                self.cache.clear();
            }
            self.cache.insert(key, g);
        }
        self.cache.get(&key)
    }

    /// Largura do texto em pixels.
    pub fn width(&mut self, text: &str, size: f32, bold: bool) -> f32 {
        text.chars().map(|c| self.glyph(c, size, bold).map(|g| g.0.advance_width).unwrap_or(size * 0.5)).sum()
    }

    /// Altura de uma linha (subida + descida).
    pub fn line_height(&self, size: f32, bold: bool) -> f32 {
        self.font(bold).and_then(|f| f.horizontal_line_metrics(size)).map(|m| m.ascent - m.descent).unwrap_or(size * 1.3)
    }

    /// Desenha `text` com o topo da linha em `y`. `bgra`: cor sem pré-multiplicar.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, buf: &mut [u8], bw: usize, bh: usize, x: f32, y: f32, text: &str, size: f32, bgra: [u8; 4], bold: bool) {
        let ascent = self.font(bold).and_then(|f| f.horizontal_line_metrics(size)).map(|m| m.ascent).unwrap_or(size);
        let baseline = y + ascent;
        let mut pen = x;
        for c in text.chars() {
            let Some((m, bmp)) = self.glyph(c, size, bold).map(|g| (g.0, g.1.clone())) else { continue };
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
            for row in 0..m.height {
                let py = gy + row as i32;
                if py < 0 || py >= bh as i32 {
                    continue;
                }
                for col in 0..m.width {
                    let px = gx + col as i32;
                    if px < 0 || px >= bw as i32 {
                        continue;
                    }
                    let cov = bmp[row * m.width + col] as u32 * bgra[3] as u32 / 255;
                    if cov == 0 {
                        continue;
                    }
                    let i = (py as usize * bw + px as usize) * 4;
                    let inv = 255 - cov;
                    for k in 0..3 {
                        buf[i + k] = ((bgra[k] as u32 * cov + buf[i + k] as u32 * inv) / 255) as u8;
                    }
                    buf[i + 3] = ((255 * cov + buf[i + 3] as u32 * inv) / 255) as u8;
                }
            }
            pen += m.advance_width;
        }
    }
}
