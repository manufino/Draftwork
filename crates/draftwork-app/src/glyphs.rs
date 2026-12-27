// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Glyph atlas for the GPU text: every glyph is rasterized once as a signed
//! distance field (SDF), so that the GPU draws it sharp and antialiased at any size
//! and rotation. Texts are laid out here in world coordinates with the same rules
//! as the egui drawing (`Raster::text`): height of the capitals, alignments, fit.

use ab_glyph::{Font, FontArc, GlyphId, PxScale};
use draftwork_core::render::TextVPos;
use draftwork_geom::{Point2, Vec2};
use std::collections::HashMap;
use std::sync::Mutex;

/// A fast hasher for the small integer keys of the glyph caches (the default one
/// is made for untrusted keys and costs most of the text layout time).
#[derive(Default)]
pub(crate) struct FastHasher(u64);

impl std::hash::Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(*b as u64);
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }
    fn write_u16(&mut self, v: u16) {
        self.write_u64(v as u64);
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
}

pub(crate) type Fast = std::hash::BuildHasherDefault<FastHasher>;

/// Font, glyph id and glyph of a character (`None`: no font has it).
type Found = Option<(usize, GlyphId, Glyph)>;

/// Size of the em square of the rasterized glyphs, in atlas pixels.
const EM_PX: f32 = 64.0;
/// Reach of the distance field around the outline, in atlas pixels.
const SPREAD: i32 = 8;
const START_SIZE: u32 = 2048;
const MAX_SIZE: u32 = 8192;

/// A glyph of the atlas: rectangle (pixels) and its place around the pen
/// position on the baseline (em units, padding included; y up).
#[derive(Clone, Copy, Debug)]
struct Glyph {
    uv: [f32; 4],
    plane: [f32; 4],
    advance: f32,
    /// Blank glyph (space): nothing to draw.
    blank: bool,
}

/// A glyph to draw: its quad in world coordinates (lower-left corner and the two
/// sides) and its atlas rectangle in pixels.
pub struct Quad {
    pub p0: Point2,
    pub ex: Vec2,
    pub ey: Vec2,
    pub uv: [f32; 4],
}

pub struct Atlas {
    pub size: u32,
    pub pixels: Vec<u8>,
    /// Incremented when pixels change (upload to the GPU).
    pub version: u64,
    glyphs: HashMap<(usize, GlyphId), Glyph, Fast>,
    /// Loaded fonts by file name (None: not found).
    names: HashMap<String, Option<usize>>,
    /// Font chain of a text style font name, as given.
    chains: HashMap<Option<String>, Vec<usize>>,
    /// Font, glyph id and glyph of a character for a font chain (first font of the
    /// chain).
    chars: HashMap<(usize, char), Found, Fast>,
    /// Kerning of glyph pairs (em).
    kerns: HashMap<(usize, u16, u16), f32, Fast>,
    /// Layout buffer, reused.
    scratch: Vec<(Glyph, f64)>,
    fonts: Vec<FontArc>,
    /// Shelf packing: current row.
    x: u32,
    y: u32,
    row: u32,
}

/// The atlas shared by the scenes (built on the interface thread, uploaded by the
/// paint callbacks).
pub fn atlas() -> &'static Mutex<Atlas> {
    static A: std::sync::OnceLock<Mutex<Atlas>> = std::sync::OnceLock::new();
    A.get_or_init(|| {
        let mut a = Atlas {
            size: START_SIZE,
            pixels: vec![0; (START_SIZE * START_SIZE) as usize],
            version: 1,
            glyphs: HashMap::default(),
            names: HashMap::new(),
            chains: HashMap::new(),
            chars: HashMap::default(),
            kerns: HashMap::default(),
            scratch: vec![],
            fonts: vec![],
            x: 0,
            y: 0,
            row: 0,
        };
        // Last fallbacks: Arial (the CAD font), then the interface font.
        a.font("arial.ttf");
        if let Ok(f) = FontArc::try_from_slice(crate::theme::PLEX_SANS) {
            a.fonts.push(f);
        }
        Mutex::new(a)
    })
}

impl Atlas {
    /// Index of a font by file name, loaded from the system fonts once.
    fn font(&mut self, name: &str) -> Option<usize> {
        let key = name.trim().to_lowercase();
        let key = key.rsplit(['\\', '/']).next().unwrap_or(&key).to_string();
        if let Some(i) = self.names.get(&key) {
            return *i;
        }
        let i = crate::theme::load_system_font(&[key.as_str()]).and_then(|data| FontArc::try_from_vec(data).ok()).map(|f| {
            self.fonts.push(f);
            self.fonts.len() - 1
        });
        self.names.insert(key, i);
        i
    }

    /// Fonts to try for a text: its own, then Arial, then the interface font.
    fn chain(&mut self, font: Option<&str>) -> Vec<usize> {
        if let Some(c) = self.chains.get(&font.map(str::to_string)) {
            return c.clone();
        }
        let mut v: Vec<usize> = font.and_then(|f| self.font(f)).into_iter().collect();
        for i in 0..self.fonts.len().min(2) {
            if !v.contains(&i) {
                v.push(i);
            }
        }
        self.chains.insert(font.map(str::to_string), v.clone());
        v
    }

    /// The font of the chain having a character, its glyph id and its glyph
    /// (`None` when no font has it, or when the atlas is full).
    fn find(&mut self, chain: &[usize], ch: char) -> Found {
        let key = (chain[0], ch);
        if let Some(r) = self.chars.get(&key) {
            return *r;
        }
        let found = chain.iter().map(|&i| (i, self.fonts[i].glyph_id(ch))).find(|(_, id)| id.0 != 0 || ch == ' ');
        let r = match found {
            Some((fi, id)) => Some((fi, id, self.glyph(fi, id)?)),
            None => None,
        };
        self.chars.insert(key, r);
        r
    }

    /// Kerning between two glyphs of a font (em).
    fn kern(&mut self, font: usize, a: GlyphId, b: GlyphId) -> f32 {
        *self.kerns.entry((font, a.0, b.0)).or_insert_with(|| {
            let f = &self.fonts[font];
            f.kern_unscaled(a, b) / f.units_per_em().unwrap_or(1000.0)
        })
    }

    /// A glyph, rasterized on first use; `None` when the atlas is full.
    fn glyph(&mut self, font: usize, id: GlyphId) -> Option<Glyph> {
        if let Some(g) = self.glyphs.get(&(font, id)) {
            return Some(*g);
        }
        let f = self.fonts[font].clone();
        let upem = f.units_per_em().unwrap_or(1000.0);
        let advance = f.h_advance_unscaled(id) / upem;
        let scale = PxScale::from(EM_PX * f.height_unscaled() / upem);
        let outlined = f.outline_glyph(id.with_scale_and_position(scale, ab_glyph::point(0.0, 0.0)));
        let Some(outlined) = outlined else {
            let g = Glyph { uv: [0.0; 4], plane: [0.0; 4], advance, blank: true };
            self.glyphs.insert((font, id), g);
            return Some(g);
        };
        let b = outlined.px_bounds();
        let (w, h) = ((b.max.x - b.min.x).ceil() as i32, (b.max.y - b.min.y).ceil() as i32);
        let (cw, ch) = ((w + 2 * SPREAD).max(1) as u32, (h + 2 * SPREAD).max(1) as u32);
        let (px, py) = self.place(cw, ch)?;
        // Coverage, then the distance field around it.
        let mut cov = vec![0f32; (cw * ch) as usize];
        outlined.draw(|x, y, c| {
            let (x, y) = (x as i32 + SPREAD, y as i32 + SPREAD);
            if x >= 0 && y >= 0 && (x as u32) < cw && (y as u32) < ch {
                cov[(y as u32 * cw + x as u32) as usize] = c;
            }
        });
        let sdf = distance_field(&cov, cw as usize, ch as usize);
        for y in 0..ch {
            let row = ((py + y) * self.size + px) as usize;
            self.pixels[row..row + cw as usize].copy_from_slice(&sdf[(y * cw) as usize..((y + 1) * cw) as usize]);
        }
        self.version += 1;
        let s = SPREAD as f32;
        let g = Glyph {
            uv: [px as f32, py as f32, (px + cw) as f32, (py + ch) as f32],
            // Pixel rows grow downwards: the top of the cell is above the baseline.
            plane: [(b.min.x - s) / EM_PX, -(b.min.y - s + ch as f32) / EM_PX, (b.min.x - s + cw as f32) / EM_PX, -(b.min.y - s) / EM_PX],
            advance,
            blank: false,
        };
        self.glyphs.insert((font, id), g);
        Some(g)
    }

    /// Room for a cell, growing the atlas when needed.
    fn place(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        loop {
            if self.x + w > self.size {
                self.x = 0;
                self.y += self.row;
                self.row = 0;
            }
            if self.y + h <= self.size && w <= self.size {
                let p = (self.x, self.y);
                // A gap so that filtering never reads the next glyph.
                self.x += w + 4;
                self.row = self.row.max(h + 4);
                return Some(p);
            }
            if self.size >= MAX_SIZE {
                return None;
            }
            // Twice as large; the existing glyphs keep their pixel positions.
            let n = self.size * 2;
            let mut pixels = vec![0; (n * n) as usize];
            for y in 0..self.size {
                let (src, dst) = ((y * self.size) as usize, (y * n) as usize);
                pixels[dst..dst + self.size as usize].copy_from_slice(&self.pixels[src..src + self.size as usize]);
            }
            self.pixels = pixels;
            self.size = n;
            self.version += 1;
        }
    }

    /// Lays out a text line and appends its glyph quads (see `Raster::text` for the
    /// meaning of the parameters).
    #[allow(clippy::too_many_arguments)]
    pub fn layout(
        &mut self,
        font: Option<&str>,
        text: &str,
        anchor: Point2,
        angle: f64,
        height: f64,
        width_factor: f64,
        h_frac: f64,
        v_pos: TextVPos,
        fit_width: Option<f64>,
        oblique: f64,
        out: &mut Vec<Quad>,
    ) {
        let chain = self.chain(font);
        if chain.is_empty() {
            return;
        }
        // As egui: the em size of the font is the capital height / 0.72.
        let mut em = height / 0.72;
        let wf = if width_factor > 0.0 { width_factor } else { 1.0 };
        // Glyphs and pen positions in em.
        let mut glyphs = std::mem::take(&mut self.scratch);
        glyphs.clear();
        let mut pen = 0.0;
        let mut prev: Option<(usize, GlyphId)> = None;
        for ch in text.chars() {
            let Some((fi, id, g)) = self.find(&chain, ch) else { continue };
            if let Some((_, pid)) = prev.filter(|(pf, _)| *pf == fi) {
                pen += self.kern(fi, pid, id) as f64;
            }
            glyphs.push((g, pen));
            pen += g.advance as f64;
            prev = Some((fi, id));
        }
        let mut width = pen * em * wf;
        if let Some(fw) = fit_width.filter(|_| width > 0.0) {
            em *= fw / width;
            width = fw;
        }
        let dir = Vec2::from_angle(angle);
        let up = dir.perp();
        let baseline = match v_pos {
            TextVPos::Baseline => anchor,
            TextVPos::Bottom => anchor + up * (height * 0.3),
            TextVPos::Middle => anchor - up * (height / 2.0),
            TextVPos::Top => anchor - up * height,
        };
        let origin = baseline - dir * (h_frac * width);
        // Obliqued: each point leans forward by its height over the base line.
        let lean = oblique.tan();
        for &(g, x) in &glyphs {
            if g.blank {
                continue;
            }
            let [x0, y0, x1, y1] = g.plane.map(|v| v as f64);
            out.push(Quad {
                p0: origin + dir * ((x + x0) * em * wf + y0 * em * lean) + up * (y0 * em),
                ex: dir * ((x1 - x0) * em * wf),
                ey: (up + dir * lean) * ((y1 - y0) * em),
                uv: g.uv,
            });
        }
        self.scratch = glyphs;
    }
}

/// Signed distance field of a coverage image: 0.5 on the outline, 1 inside and 0
/// outside at `SPREAD` pixels (exact Euclidean distance transform, two passes).
fn distance_field(cov: &[f32], w: usize, h: usize) -> Vec<u8> {
    let inside: Vec<bool> = cov.iter().map(|c| *c >= 0.5).collect();
    let to_inside = edt(&inside, w, h, true);
    let to_outside = edt(&inside, w, h, false);
    (0..w * h)
        .map(|i| {
            // Positive inside; half a pixel between the two pixel centers of the edge,
            // refined by the coverage on the edge pixels (no staircase when enlarged).
            let c = cov[i];
            // (The rasterizer leaves tiny coverages around the glyph box: not edges.)
            let d = if c > 0.02 && c < 0.98 {
                c - 0.5
            } else if inside[i] {
                to_outside[i] - 0.5
            } else {
                -(to_inside[i] - 0.5)
            };
            let v = 0.5 + d / (2.0 * SPREAD as f32);
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        })
        .collect()
}

/// Distance from every pixel to the nearest pixel where `mask == target` (8SSEDT).
fn edt(mask: &[bool], w: usize, h: usize, target: bool) -> Vec<f32> {
    const FAR: (i32, i32) = (9999, 9999);
    let mut g: Vec<(i32, i32)> = mask.iter().map(|m| if *m == target { (0, 0) } else { FAR }).collect();
    let d2 = |p: (i32, i32)| p.0 * p.0 + p.1 * p.1;
    let cmp = |g: &mut Vec<(i32, i32)>, x: usize, y: usize, ox: i32, oy: i32| {
        let (nx, ny) = (x as i32 + ox, y as i32 + oy);
        if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
            return;
        }
        let o = g[ny as usize * w + nx as usize];
        let c = (o.0 + ox, o.1 + oy);
        if d2(c) < d2(g[y * w + x]) {
            g[y * w + x] = c;
        }
    };
    for y in 0..h {
        for x in 0..w {
            cmp(&mut g, x, y, -1, 0);
            cmp(&mut g, x, y, 0, -1);
            cmp(&mut g, x, y, -1, -1);
            cmp(&mut g, x, y, 1, -1);
        }
        for x in (0..w).rev() {
            cmp(&mut g, x, y, 1, 0);
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            cmp(&mut g, x, y, 1, 0);
            cmp(&mut g, x, y, 0, 1);
            cmp(&mut g, x, y, -1, 1);
            cmp(&mut g, x, y, 1, 1);
        }
        for x in 0..w {
            cmp(&mut g, x, y, -1, 0);
        }
    }
    g.into_iter().map(|p| (d2(p) as f32).sqrt()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quads(text: &str, angle: f64, wf: f64, h_frac: f64, fit: Option<f64>) -> Vec<Quad> {
        let mut out = vec![];
        atlas().lock().unwrap().layout(None, text, Point2::new(10.0, 20.0), angle, 2.5, wf, h_frac, TextVPos::Baseline, fit, 0.0, &mut out);
        out
    }

    /// Horizontal extent of the glyph quads.
    fn span(q: &[Quad]) -> (f64, f64) {
        let lo = q.iter().map(|q| q.p0.x).fold(f64::MAX, f64::min);
        let hi = q.iter().map(|q| q.p0.x + q.ex.x).fold(f64::MIN, f64::max);
        (lo, hi)
    }

    #[test]
    fn distance_field_is_half_on_the_outline() {
        // A filled square in a 20 x 20 image.
        let (w, h) = (20, 20);
        let cov: Vec<f32> = (0..w * h).map(|i| if (5..15).contains(&(i % w)) && (5..15).contains(&(i / w)) { 1.0 } else { 0.0 }).collect();
        let d = distance_field(&cov, w, h);
        // 4.5 pixels inside: 0.5 + 4.5 / (2 * SPREAD).
        assert_eq!(d[10 * w + 10], ((0.5 + 4.5 / (2.0 * SPREAD as f32)) * 255.0).round() as u8);
        // The corner of the image is 7.07 pixels from the square, inside the spread.
        assert_eq!(d[0], ((0.5 - (50f32.sqrt() - 0.5) / (2.0 * SPREAD as f32)) * 255.0).round() as u8);
        // The two pixels across the edge straddle 0.5.
        assert!(d[10 * w + 5] > 128 && d[10 * w + 4] < 128);
    }

    #[test]
    fn layout_follows_alignment_width_factor_and_fit() {
        let left = quads("HELLO", 0.0, 1.0, 0.0, None);
        assert_eq!(left.len(), 5);
        let (l0, l1) = span(&left);
        assert!((l0 - 10.0).abs() < 0.5, "{l0}");
        // Right aligned: the text ends at the anchor.
        let (r0, r1) = span(&quads("HELLO", 0.0, 1.0, 1.0, None));
        assert!((r1 - 10.0).abs() < 0.5 && r0 < 10.0, "{r0} {r1}");
        // Width factor 0.5: half as wide, same height.
        let half = quads("HELLO", 0.0, 0.5, 0.0, None);
        let (h0, h1) = span(&half);
        assert!(((h1 - h0) - (l1 - l0) / 2.0).abs() < 0.3, "{} {}", h1 - h0, l1 - l0);
        assert!((half[0].ey.y - left[0].ey.y).abs() < 1e-9);
        // Fit: the advance width becomes the requested one.
        let (f0, f1) = span(&quads("HELLO", 0.0, 1.0, 0.0, Some(40.0)));
        assert!((f1 - f0 - 40.0).abs() < 2.0, "{}", f1 - f0);
        // Rotated by 90 degrees: the text goes up.
        let up = quads("HELLO", std::f64::consts::FRAC_PI_2, 1.0, 0.0, None);
        assert!(up[4].p0.y > up[0].p0.y + 5.0 && (up[4].p0.x - up[0].p0.x).abs() < 1.0);
        // A space is not drawn.
        assert_eq!(quads("A B", 0.0, 1.0, 0.0, None).len(), 2);
    }
}
