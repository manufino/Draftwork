// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! AutoCAD SHX shape fonts ("shapes 1.0" and "unifont 1.0"): the glyphs are vector
//! programs turned into polylines, so SHX texts look the same on screen, in PDF and on
//! printers. The fonts are read from the AutoCAD installation or from the folders set
//! with [`set_search_paths`].

use draftwork_geom::{Point2, Vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// A glyph: strokes in font units and the advance along the baseline.
#[derive(Clone, Debug, Default)]
pub struct Glyph {
    pub strokes: Vec<Vec<Point2>>,
    pub advance: f64,
}

/// A parsed SHX font.
#[derive(Debug)]
pub struct ShxFont {
    pub name: String,
    /// Height of the capital letters in font units (text height = this).
    pub above: f64,
    pub below: f64,
    shapes: HashMap<u32, Vec<u8>>,
    unicode: bool,
    glyphs: Mutex<GlyphCache>,
}

/// Glyphs built so far (`None`: the font does not have the character); the common
/// characters are indexed directly.
#[derive(Debug, Default)]
struct GlyphCache {
    low: Vec<Option<Option<Arc<Glyph>>>>,
    high: HashMap<u32, Option<Arc<Glyph>>>,
}

/// Characters below this code are cached in a table.
const LOW: u32 = 0x800;

impl GlyphCache {
    fn get(&self, code: u32) -> Option<&Option<Arc<Glyph>>> {
        if code < LOW { self.low.get(code as usize).and_then(|g| g.as_ref()) } else { self.high.get(&code) }
    }

    fn insert(&mut self, code: u32, g: Option<Arc<Glyph>>) {
        if code < LOW {
            if self.low.is_empty() {
                self.low = vec![None; LOW as usize];
            }
            self.low[code as usize] = Some(g);
        } else {
            self.high.insert(code, g);
        }
    }
}

/// The 16 standard vector directions (1 unit along X or Y, half units in between).
const DIRS: [(f64, f64); 16] = [
    (1.0, 0.0),
    (1.0, 0.5),
    (1.0, 1.0),
    (0.5, 1.0),
    (0.0, 1.0),
    (-0.5, 1.0),
    (-1.0, 1.0),
    (-1.0, 0.5),
    (-1.0, 0.0),
    (-1.0, -0.5),
    (-1.0, -1.0),
    (-0.5, -1.0),
    (0.0, -1.0),
    (0.5, -1.0),
    (1.0, -1.0),
    (1.0, -0.5),
];

impl ShxFont {
    /// Parses a compiled SHX file.
    pub fn parse(data: &[u8]) -> Option<ShxFont> {
        let end = data.iter().position(|b| *b == 0x1A)?;
        let header = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
        let mut p = end + 1;
        let u16le = |d: &[u8], i: usize| -> Option<u16> { Some(u16::from_le_bytes([*d.get(i)?, *d.get(i + 1)?])) };
        let mut shapes = HashMap::new();
        let (name, above, below, unicode);
        if header.contains("unifont") {
            let count = u32::from_le_bytes(data.get(p..p + 4)?.try_into().ok()?);
            let info_len = u16le(data, p + 4)? as usize;
            p += 6;
            let info = data.get(p..p + info_len)?;
            let z = info.iter().position(|b| *b == 0).unwrap_or(info.len());
            name = String::from_utf8_lossy(&info[..z]).trim().to_string();
            above = *info.get(z + 1).unwrap_or(&8) as f64;
            below = *info.get(z + 2).unwrap_or(&0) as f64;
            p += info_len;
            unicode = true;
            for _ in 1..count {
                let (Some(num), Some(len)) = (u16le(data, p), u16le(data, p + 2)) else { break };
                let def = data.get(p + 4..p + 4 + len as usize)?;
                shapes.insert(num as u32, strip_name(def).to_vec());
                p += 4 + len as usize;
            }
        } else if header.contains("shapes") {
            let count = u16le(data, p + 4)? as usize;
            p += 6;
            let mut index = vec![];
            for i in 0..count {
                index.push((u16le(data, p + i * 4)?, u16le(data, p + i * 4 + 2)? as usize));
            }
            p += count * 4;
            let mut info = (String::new(), 8.0, 0.0);
            for (num, len) in index {
                let def = data.get(p..p + len)?;
                p += len;
                if num == 0 {
                    let z = def.iter().position(|b| *b == 0).unwrap_or(def.len());
                    info = (String::from_utf8_lossy(&def[..z]).trim().to_string(), *def.get(z + 1).unwrap_or(&8) as f64, *def.get(z + 2).unwrap_or(&0) as f64);
                } else {
                    shapes.insert(num as u32, strip_name(def).to_vec());
                }
            }
            (name, above, below) = info;
            unicode = false;
        } else {
            return None;
        }
        Some(ShxFont { name, above: if above > 0.0 { above } else { 8.0 }, below, shapes, unicode, glyphs: Mutex::new(GlyphCache::default()) })
    }

    pub fn load(path: &Path) -> Option<ShxFont> {
        ShxFont::parse(&std::fs::read(path).ok()?)
    }

    /// Glyph of a character (cached). Missing characters return `None`.
    pub fn glyph(&self, c: char) -> Option<Arc<Glyph>> {
        let mut cache = self.glyphs.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure(&mut cache, c as u32);
        cache.get(c as u32).cloned().flatten()
    }

    /// Calls `f` with the glyphs of the characters of a text (missing ones replaced
    /// by '?', `None` when that is missing too), with one lock of the cache. The
    /// glyphs stay at the same address as long as the font lives.
    pub fn with_glyphs<R>(&self, text: &str, f: impl FnOnce(&[Option<&Glyph>]) -> R) -> R {
        let mut cache = self.glyphs.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure(&mut cache, '?' as u32);
        for c in text.chars() {
            self.ensure(&mut cache, c as u32);
        }
        let q = cache.get('?' as u32).and_then(|g| g.as_deref());
        // A missing space only advances (it is not a missing character to show).
        let glyphs: Vec<Option<&Glyph>> = text.chars().map(|c| cache.get(c as u32).and_then(|g| g.as_deref()).or(if c.is_whitespace() { None } else { q })).collect();
        f(&glyphs)
    }

    fn ensure(&self, cache: &mut GlyphCache, code: u32) {
        if cache.get(code).is_some() {
            return;
        }
        let g = self.shapes.get(&code).map(|def| {
            let mut st = Interp { pos: Point2::ZERO, scale: 1.0, pen: true, stack: vec![], strokes: vec![], current: vec![], depth: 0 };
            st.run(self, def);
            st.flush();
            Arc::new(Glyph { strokes: st.strokes, advance: st.pos.x })
        });
        cache.insert(code, g);
    }
}

/// Removes the shape name (NUL terminated) at the start of a definition.
fn strip_name(def: &[u8]) -> &[u8] {
    match def.iter().position(|b| *b == 0) {
        Some(z) => &def[z + 1..],
        None => def,
    }
}

/// Shape program interpreter.
struct Interp {
    pos: Point2,
    scale: f64,
    pen: bool,
    stack: Vec<Point2>,
    strokes: Vec<Vec<Point2>>,
    current: Vec<Point2>,
    depth: u32,
}

impl Interp {
    fn flush(&mut self) {
        if self.current.len() >= 2 {
            self.strokes.push(std::mem::take(&mut self.current));
        } else {
            self.current.clear();
        }
    }

    fn move_to(&mut self, to: Point2, draw: bool) {
        if draw && self.pen {
            if self.current.is_empty() {
                self.current.push(self.pos);
            }
            self.current.push(to);
        }
        self.pos = to;
    }

    /// Arc from the current position: `center`, start/end angles, counter-clockwise flag.
    fn arc(&mut self, center: Point2, r: f64, a0: f64, sweep: f64, draw: bool) {
        let n = ((sweep.abs() / (std::f64::consts::PI / 16.0)).ceil() as usize).max(2);
        for i in 1..=n {
            let a = a0 + sweep * i as f64 / n as f64;
            self.move_to(center + Vec2::from_angle(a) * r, draw);
        }
    }

    fn bulge(&mut self, dx: f64, dy: f64, b: f64, draw: bool) {
        let to = self.pos + Vec2::new(dx, dy) * self.scale;
        if b.abs() < 1e-9 {
            self.move_to(to, draw);
            return;
        }
        let from = self.pos;
        let chord = from.distance(to);
        let sweep = 4.0 * b.atan();
        let r = chord / (2.0 * (sweep / 2.0).sin()).abs();
        let mid = from.midpoint(to);
        let dir = (to - from).normalize();
        let d = (r * r - chord * chord / 4.0).max(0.0).sqrt();
        // Counter-clockwise (positive bulge): the center is on the left of the chord
        // (|bulge| <= 1 is a minor arc).
        let left = dir.perp();
        let center = if b > 0.0 { mid + left * d } else { mid - left * d };
        let a0 = (from - center).angle();
        self.arc(center, r, a0, sweep, draw);
        self.pos = to;
    }

    fn run(&mut self, font: &ShxFont, code: &[u8]) {
        self.depth += 1;
        if self.depth > 16 {
            return;
        }
        let mut i = 0;
        let mut skip_next = false;
        let byte = |i: usize| code.get(i).copied().unwrap_or(0);
        let sbyte = |i: usize| code.get(i).copied().unwrap_or(0) as i8 as f64;
        while i < code.len() {
            let c = code[i];
            i += 1;
            let draw = !skip_next;
            let was_skip = skip_next;
            skip_next = false;
            match c {
                0 => break,
                1 => {
                    if draw {
                        self.pen = true;
                    }
                }
                2 => {
                    if draw {
                        self.flush();
                        self.pen = false;
                    }
                }
                3 => {
                    if draw && byte(i) > 0 {
                        self.scale /= byte(i) as f64;
                    }
                    i += 1;
                }
                4 => {
                    if draw {
                        self.scale *= byte(i) as f64;
                    }
                    i += 1;
                }
                5 => {
                    if draw {
                        self.stack.push(self.pos);
                    }
                }
                6 => {
                    if draw {
                        self.flush();
                        if let Some(p) = self.stack.pop() {
                            self.pos = p;
                        }
                    }
                }
                7 => {
                    let num = if font.unicode {
                        let n = (byte(i) as u32) << 8 | byte(i + 1) as u32;
                        i += 2;
                        n
                    } else {
                        let n = byte(i) as u32;
                        i += 1;
                        n
                    };
                    // A subshape is a shape: it starts with the pen down (gdt.shx draws
                    // the stroke of the diameter symbol this way).
                    if draw && let Some(sub) = font.shapes.get(&num) {
                        self.pen = true;
                        self.run(font, sub);
                    }
                }
                8 => {
                    let to = self.pos + Vec2::new(sbyte(i), sbyte(i + 1)) * self.scale;
                    i += 2;
                    if draw {
                        self.move_to(to, true);
                    }
                }
                9 => loop {
                    let (dx, dy) = (sbyte(i), sbyte(i + 1));
                    i += 2;
                    if dx == 0.0 && dy == 0.0 || i >= code.len() {
                        break;
                    }
                    if draw {
                        let to = self.pos + Vec2::new(dx, dy) * self.scale;
                        self.move_to(to, true);
                    }
                },
                10 => {
                    let r = byte(i) as f64 * self.scale;
                    let spec = byte(i + 1);
                    i += 2;
                    if draw && r > 0.0 {
                        let (start, count, ccw) = octants(spec);
                        let a0 = start as f64 * std::f64::consts::FRAC_PI_4;
                        let sweep = count as f64 * std::f64::consts::FRAC_PI_4 * if ccw { 1.0 } else { -1.0 };
                        let center = self.pos - Vec2::from_angle(a0) * r;
                        self.arc(center, r, a0, sweep, true);
                    }
                }
                11 => {
                    let (so, eo) = (byte(i) as f64, byte(i + 1) as f64);
                    let r = ((byte(i + 2) as u32) << 8 | byte(i + 3) as u32) as f64 * self.scale;
                    let spec = byte(i + 4);
                    i += 5;
                    if draw && r > 0.0 {
                        let (start, count, ccw) = octants(spec);
                        let oct = std::f64::consts::FRAC_PI_4;
                        let sign = if ccw { 1.0 } else { -1.0 };
                        let a0 = start as f64 * oct + sign * so / 256.0 * oct;
                        let a1 = (start as f64 + sign * (count as f64 - 1.0)) * oct + sign * eo / 256.0 * oct;
                        let sweep = if eo == 0.0 { sign * (count as f64 * oct - so / 256.0 * oct) } else { a1 - a0 };
                        let center = self.pos - Vec2::from_angle(a0) * r;
                        self.arc(center, r, a0, sweep, true);
                    }
                }
                12 => {
                    let (dx, dy, b) = (sbyte(i), sbyte(i + 1), sbyte(i + 2));
                    i += 3;
                    if draw {
                        self.bulge(dx, dy, b / 127.0, true);
                    }
                }
                13 => loop {
                    let (dx, dy) = (sbyte(i), sbyte(i + 1));
                    i += 2;
                    if dx == 0.0 && dy == 0.0 || i >= code.len() {
                        break;
                    }
                    let b = sbyte(i);
                    i += 1;
                    if draw {
                        self.bulge(dx, dy, b / 127.0, true);
                    }
                },
                // Vertical text only: horizontal text skips the next command.
                14 => skip_next = true,
                v => {
                    let len = (v >> 4) as f64;
                    let (dx, dy) = DIRS[(v & 0x0F) as usize];
                    if draw {
                        let to = self.pos + Vec2::new(dx, dy) * len * self.scale;
                        self.move_to(to, true);
                    }
                }
            }
            let _ = was_skip;
        }
        self.depth -= 1;
    }
}

/// Octant arc specification byte `(-)0SC`: bit 7 = clockwise, S = start octant,
/// C = number of octants (0 = 8). Returns (start, count, counter-clockwise).
fn octants(spec: u8) -> (i32, i32, bool) {
    let ccw = spec & 0x80 == 0;
    let v = (spec & 0x7F) as i32;
    let start = (v >> 4) & 7;
    let count = if v & 7 == 0 { 8 } else { v & 7 };
    (start, count, ccw)
}

// ------------------------------------------------------------------ font registry

fn search_paths() -> &'static RwLock<Vec<PathBuf>> {
    static P: OnceLock<RwLock<Vec<PathBuf>>> = OnceLock::new();
    P.get_or_init(|| RwLock::new(default_paths()))
}

/// Font folders of the AutoCAD installations (Fonts, and Support where AutoCAD
/// keeps gdt.shx, simplex.shx...) and the Draftwork user font folder.
fn default_paths() -> Vec<PathBuf> {
    let mut v = vec![];
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    if let Some(a) = &appdata {
        v.push(a.join("Draftwork").join("fonts"));
    }
    let subdirs = |dir: &std::path::Path| -> Vec<PathBuf> {
        let mut d: Vec<PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
        d.sort();
        d.reverse();
        d
    };
    for root in [r"C:\Program Files\Autodesk", r"C:\Program Files (x86)\Autodesk"] {
        for install in subdirs(std::path::Path::new(root)) {
            v.extend([install.join("Fonts"), install.join("UserDataCache").join("Support")].into_iter().filter(|p| p.is_dir()));
        }
    }
    // %APPDATA%\Autodesk\AutoCAD 20xx\Rxx.x\<language>\Support
    if let Some(a) = &appdata {
        for product in subdirs(&a.join("Autodesk")) {
            for release in subdirs(&product) {
                for lang in subdirs(&release) {
                    let support = lang.join("Support");
                    if support.is_dir() {
                        v.push(support);
                    }
                }
            }
        }
    }
    v
}

/// Replaces the folders searched for SHX fonts.
pub fn set_search_paths(paths: Vec<PathBuf>) {
    if let Ok(mut p) = search_paths().write() {
        *p = paths;
    }
    if let Ok(mut c) = cache().lock() {
        c.clear();
    }
}

/// Adds a folder (e.g. the folder of the opened drawing) in front of the search paths.
pub fn add_search_path(path: PathBuf) {
    if let Ok(mut p) = search_paths().write() {
        if !p.contains(&path) {
            p.insert(0, path);
            if let Ok(mut c) = cache().lock() {
                c.retain(|_, f| f.is_some());
            }
        }
    }
}

fn cache() -> &'static Mutex<HashMap<String, Option<Arc<ShxFont>>>> {
    static C: OnceLock<Mutex<HashMap<String, Option<Arc<ShxFont>>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// SHX font by file name (e.g. "romans.shx" or "romans"), loaded once.
pub fn font(name: &str) -> Option<Arc<ShxFont>> {
    let key = name.trim().to_lowercase();
    if !(key.ends_with(".shx") || !key.contains('.')) || key.is_empty() {
        return None;
    }
    let file = if key.ends_with(".shx") { key.clone() } else { format!("{key}.shx") };
    if let Some(f) = cache().lock().ok()?.get(&file) {
        return f.clone();
    }
    let found = search_paths().read().ok()?.iter().map(|d| d.join(&file)).find(|p| p.is_file()).and_then(|p| ShxFont::load(&p)).map(Arc::new);
    cache().lock().ok()?.insert(file, found.clone());
    found
}

/// Advance of a text line with the font (`height` = cap height): its width along the
/// baseline, as placed by [`layout`].
pub fn advance(font: &ShxFont, text: &str, height: f64, width_factor: f64) -> f64 {
    let s = height / font.above;
    font.with_glyphs(text, |glyphs| glyphs.iter().map(|g| g.map_or(height * 0.6, |g| g.advance * s)).sum::<f64>() * width_factor)
}

/// Strokes of a text line with the font, `height` = cap height, starting at the origin
/// on the baseline and along +X; `width_factor` stretches horizontally. Returns the
/// strokes and the total advance.
pub fn layout(font: &ShxFont, text: &str, height: f64, width_factor: f64) -> (Vec<Vec<Point2>>, f64) {
    let s = height / font.above;
    let mut x = 0.0;
    let mut out = vec![];
    for c in text.chars() {
        let g = font.glyph(c).or_else(|| if c.is_whitespace() { None } else { font.glyph('?') });
        if let Some(g) = g {
            for st in &g.strokes {
                out.push(st.iter().map(|p| Point2::new(x + p.x * s * width_factor, p.y * s)).collect());
            }
            x += g.advance * s * width_factor;
        } else {
            x += height * 0.6 * width_factor;
        }
    }
    (out, x)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny "shapes 1.0" font: shape 65 ('A') draws a 1x1 square and advances 2.
    fn tiny_font() -> Vec<u8> {
        let mut d = b"AutoCAD-86 shapes 1.0\r\n\x1a".to_vec();
        let info: &[u8] = b"TINY\0\x04\x00\x00\x00";
        // 'A': pen down, 4 vectors (length 4: up, right, down, left), pen up, move 8 right.
        let a: &[u8] = &[b'A', 0, 1, 0x44, 0x40, 0x4C, 0x48, 2, 0x80, 0];
        d.extend_from_slice(&0u16.to_le_bytes()); // first
        d.extend_from_slice(&65u16.to_le_bytes()); // last
        d.extend_from_slice(&2u16.to_le_bytes()); // count
        for (num, def) in [(0u16, info), (65u16, a)] {
            d.extend_from_slice(&num.to_le_bytes());
            d.extend_from_slice(&(def.len() as u16).to_le_bytes());
        }
        d.extend_from_slice(info);
        d.extend_from_slice(a);
        d
    }

    #[test]
    fn parses_vectors_and_advance() {
        let f = ShxFont::parse(&tiny_font()).unwrap();
        assert_eq!(f.name, "TINY");
        assert_eq!(f.above, 4.0);
        let g = f.glyph('A').unwrap();
        assert_eq!(g.strokes.len(), 1);
        assert_eq!(g.strokes[0].len(), 5);
        assert!(g.strokes[0][2].approx_eq(Point2::new(4.0, 4.0), 1e-9));
        assert_eq!(g.advance, 8.0);
        // Height 2 → scale 0.5: "AA" advances 8 units.
        let (strokes, w) = layout(&f, "AA", 2.0, 1.0);
        assert_eq!(strokes.len(), 2);
        assert!((w - 8.0).abs() < 1e-9);
    }

    #[test]
    fn placed_text_matches_the_layout() {
        use crate::render::{ShxText, TextVPos};
        let f = Arc::new(ShxFont::parse(&tiny_font()).unwrap());
        let (strokes, w) = layout(&f, "AA", 2.0, 1.0);
        // Centered on (10, 5).
        let t = ShxText { font: f.clone(), anchor: Point2::new(10.0, 5.0), angle: 0.0, height: 2.0, width_factor: 1.0, h_frac: 0.5, v_pos: TextVPos::Baseline, fit_width: None, text: "AA".into(), oblique: 0.0 };
        let paths = t.paths();
        assert_eq!(paths.len(), strokes.len());
        for (p, s) in paths.iter().zip(&strokes) {
            for (a, b) in p.iter().zip(s) {
                assert!(a.approx_eq(Point2::new(b.x + 10.0 - w / 2.0, b.y + 5.0), 1e-9), "{a:?} {b:?}");
            }
        }
        // Fit to twice the width: stretched along the baseline only.
        let t = ShxText { fit_width: Some(2.0 * w), h_frac: 0.0, anchor: Point2::ZERO, ..t };
        let max = |v: &[Vec<Point2>], f: fn(&Point2) -> f64| v.iter().flatten().map(f).fold(f64::MIN, f64::max);
        assert!((max(&t.paths(), |p| p.x) - 2.0 * max(&strokes, |p| p.x)).abs() < 1e-9);
        assert!((max(&t.paths(), |p| p.y) - max(&strokes, |p| p.y)).abs() < 1e-9);
        // A missing character ('B', no '?' either) only advances.
        let t = ShxText { fit_width: None, text: "AB".into(), ..t };
        assert_eq!(t.paths().len(), 1);
        // Obliqued 45°: each point moves forward by its height.
        let o = ShxText { oblique: 45f64.to_radians(), text: "AA".into(), ..t.clone() };
        for (p, q) in o.paths().iter().flatten().zip(ShxText { text: "AA".into(), ..t.clone() }.paths().iter().flatten()) {
            assert!(p.approx_eq(Point2::new(q.x + q.y, q.y), 1e-9), "{p:?} {q:?}");
        }
    }

    #[test]
    fn positive_bulge_is_counterclockwise() {
        let mut it = Interp { pos: Point2::ZERO, scale: 1.0, pen: true, stack: vec![], strokes: vec![], current: vec![], depth: 0 };
        // Half circle from (0,0) to (8,0), counter-clockwise: it passes below the chord.
        it.bulge(8.0, 0.0, 1.0, true);
        it.flush();
        let min_y = it.strokes[0].iter().map(|p| p.y).fold(f64::MAX, f64::min);
        assert!((min_y + 4.0).abs() < 1e-6, "{min_y}");
        assert!(it.pos.approx_eq(Point2::new(8.0, 0.0), 1e-9));
    }

    #[test]
    fn octant_spec() {
        assert_eq!(octants(0x34), (3, 4, true));
        assert_eq!(octants(0x90), (1, 8, false));
        assert_eq!(octants(0xC4), (4, 4, false));
    }

    #[test]
    fn installed_autocad_font_if_present() {
        // Uses an AutoCAD installation when available; skipped otherwise.
        let Some(f) = font("romans.shx") else { return };
        let g = f.glyph('H').expect("H in romans");
        assert!(!g.strokes.is_empty() && g.advance > 0.0);
        let (_, w) = layout(&f, "HELLO", 2.5, 1.0);
        assert!(w > 5.0 && w < 15.0, "{w}");
    }
}
