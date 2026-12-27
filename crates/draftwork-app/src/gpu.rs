// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! GPU drawing of the drawing (wgpu, through an egui paint callback).
//!
//! The lines, fills and texts of the display list are uploaded once to GPU buffers, in
//! world coordinates; every frame only the view transform (a few bytes) changes,
//! so panning, zooming, moving the cursor or a window costs the same whatever the
//! size of the drawing. Lines are instanced quads widened in the vertex shader
//! (screen width in points, or drawing units for wide polylines) with an
//! antialiased edge; fills are triangles. The draw order of the entities is kept
//! by drawing alternating runs of lines, fills and glyphs. Glyphs are quads cut
//! out of the distance field atlas of `glyphs.rs`; points and infinite lines stay
//! with egui (`Raster::draw_overlay`).
//!
//! SHX texts are strokes: each glyph is uploaded once (segments in font units, in
//! a GPU library shared by all the scenes) and each character of a text is a record
//! with its placement (origin and axes) and colour; the vertex shader reads both
//! from storage buffers, so a segment of a character costs 8 bytes instead of a
//! line instance. Without storage buffers in the vertex stage the characters are
//! expanded into lines.
//!
//! An edit does not rebuild the whole scene: the edited entities are hidden in the
//! base scene (their bytes in the GPU buffers are zeroed) and drawn by a small
//! delta scene; the base is rebuilt when the delta grows large.

use crate::raster::{Cached, RenderCache, Style, color32, stroke_width};
use draftwork_core::EntityId;
use std::collections::{HashMap, HashSet};
use bytemuck::{Pod, Zeroable};
use eframe::egui_wgpu::{self, wgpu};
use eframe::wgpu::util::DeviceExt;
use egui::Color32;
use draftwork_core::render::{MASK_RGB, Prim, dash_polyline};
use draftwork_geom::{BBox, Point2};
use std::ops::Range;
use std::sync::Arc;

/// Dashes per path above which a linetype is drawn continuous.
const MAX_DASHES: usize = 20_000;

/// A line segment: end points relative to the scene origin, premultiplied colour,
/// width in points and in drawing units (the larger one is used).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Seg {
    a: [f32; 2],
    b: [f32; 2],
    /// The points before `a` and after `b` in the polyline (`a` and `b` themselves
    /// at its ends): the ends of the quad are cut along the bisectors, so that
    /// the segments of a polyline meet edge to edge, without overlapping (their
    /// antialiased edges would add up into brighter dots) nor gaps.
    prev: [f32; 2],
    next: [f32; 2],
    color: [u8; 4],
    width: [f32; 2],
}

/// Adds the segments of a polyline (repeated points dropped; closed: the last
/// segment goes back to the first point).
fn push_line(segs: &mut Vec<Seg>, pts: impl Iterator<Item = [f32; 2]>, closed: bool, color: [u8; 4], width: [f32; 2]) {
    let mut p: Vec<[f32; 2]> = Vec::new();
    for q in pts {
        if p.last() != Some(&q) {
            p.push(q);
        }
    }
    if closed && p.len() > 2 && p.first() == p.last() {
        p.pop();
    }
    let n = p.len();
    if n < 2 {
        return;
    }
    let closed = closed && n > 2;
    let count = if closed { n } else { n - 1 };
    for i in 0..count {
        let (a, b) = (p[i], p[(i + 1) % n]);
        let prev = if i > 0 { p[i - 1] } else if closed { p[n - 1] } else { a };
        let next = if i + 2 < n || closed { p[(i + 2) % n] } else { b };
        segs.push(Seg { a, b, prev, next, color, width });
    }
}

/// A glyph: quad (lower-left corner and sides, relative to the scene origin) and
/// its rectangle in the atlas (pixels).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TextInst {
    p0: [f32; 2],
    ex: [f32; 2],
    ey: [f32; 2],
    uv: [f32; 4],
    color: [u8; 4],
}

/// A character of an SHX text: a point `p` of its glyph is drawn at
/// `o + ax * p.x + ay * p.y` (relative to the scene origin).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShxChar {
    o: [f32; 2],
    ax: [f32; 2],
    ay: [f32; 2],
    color: [u8; 4],
    width: f32,
    /// First segment of the glyph in the library.
    glyph: u32,
    /// Instance of the first segment of the character in the scene.
    first: u32,
}

/// A segment of an SHX character: its character record (the segment of the glyph
/// is `glyph + instance - first`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShxRef {
    chr: u32,
}

/// The segments of the SHX glyphs used so far, in font units, shared by all the
/// scenes (uploaded again when glyphs are added).
#[derive(Default)]
struct ShxLib {
    segs: Vec<[f32; 4]>,
    /// Glyph (address in the font cache, where it stays) → its segments.
    glyphs: HashMap<usize, (u32, u32), crate::glyphs::Fast>,
    version: u64,
}

impl ShxLib {
    fn glyph(&mut self, g: &draftwork_core::shx::Glyph) -> (u32, u32) {
        let key = g as *const _ as usize;
        if let Some(r) = self.glyphs.get(&key) {
            return *r;
        }
        let start = self.segs.len() as u32;
        for st in &g.strokes {
            for k in st.windows(2).filter(|k| k[0] != k[1]) {
                self.segs.push([k[0].x as f32, k[0].y as f32, k[1].x as f32, k[1].y as f32]);
            }
        }
        let r = (start, self.segs.len() as u32 - start);
        self.glyphs.insert(key, r);
        self.version += 1;
        r
    }
}

fn shx_lib() -> &'static std::sync::Mutex<ShxLib> {
    static L: std::sync::OnceLock<std::sync::Mutex<ShxLib>> = std::sync::OnceLock::new();
    L.get_or_init(Default::default)
}

/// Whether the SHX characters are drawn from the glyph library (storage buffers in
/// the vertex shader); otherwise they are expanded into lines.
static SHX_GPU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vtx {
    pos: [f32; 2],
    color: [u8; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, PartialEq)]
struct Uniforms {
    /// View center relative to the scene origin.
    center: [f32; 2],
    /// Points per drawing unit.
    scale: f32,
    /// One physical pixel in points (antialiasing width).
    feather: f32,
    /// Size of the drawing area in points.
    size: [f32; 2],
    /// 1 when the target is an sRGB format (colours converted to linear).
    srgb: f32,
    _pad: f32,
    /// Highlight: colour replacing the line colours (alpha 0 = none) and extra
    /// width in points.
    over: [f32; 4],
    extra: f32,
    _pad2: f32,
    /// Size of the glyph atlas in pixels.
    atlas: [f32; 2],
}

#[derive(Clone, Debug)]
enum Run {
    Segs(Range<u32>),
    Tris(Range<u32>),
    Texts(Range<u32>),
    Shx(Range<u32>),
}

/// Lines and glyphs of some entities, sorted and merged (highlight pass).
#[derive(Default)]
pub struct Ranges {
    segs: Vec<Range<u32>>,
    tris: Vec<Range<u32>>,
    texts: Vec<Range<u32>>,
    shx: Vec<Range<u32>>,
}

/// Line, fill and glyph ranges of an entity in a scene (SHX: its segments and its
/// characters).
#[derive(Clone, Debug)]
pub struct Parts {
    segs: Range<u32>,
    tris: Range<u32>,
    texts: Range<u32>,
    shx: Range<u32>,
    chars: Range<u32>,
}

impl Parts {
    fn is_empty(&self) -> bool {
        self.segs.is_empty() && self.tris.is_empty() && self.texts.is_empty() && self.chars.is_empty()
    }
}

/// The drawing as GPU geometry: the whole cache (base scene) or only the entities
/// edited since it was built (delta scene, drawn over the base where they are hidden).
#[derive(Default)]
pub struct Scene {
    pub origin: Point2,
    segs: Vec<Seg>,
    tris: Vec<Vtx>,
    texts: Vec<TextInst>,
    shx: Vec<ShxRef>,
    chars: Vec<ShxChar>,
    runs: Vec<Run>,
    /// Lines, fills and glyphs of each entity.
    parts: HashMap<EntityId, Parts>,
    /// Unique number of the scene: its GPU buffers are uploaded once.
    generation: u64,
    /// GPU buffers created in advance (background scenes), taken when first drawn.
    uploaded: std::sync::Mutex<Option<Uploaded>>,
}

/// A finished background scene: the scene, its key, the cache generation and full
/// generation it was built from, and the build time in ms.
pub type ReadyScene = (Scene, SceneKey, (u64, u64), f64);

/// A base scene built in a background thread from a snapshot of the cache entries
/// (shared, so the snapshot costs one pointer per entity).
pub struct PendingScene {
    rx: std::sync::mpsc::Receiver<(Scene, f64)>,
    key: SceneKey,
    /// Cache generation and full generation of the snapshot.
    gens: (u64, u64),
}

impl PendingScene {
    pub fn start(cache: &RenderCache, style: Style, key: SceneKey, ctx: &egui::Context) -> Self {
        let entries = cache.entries.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let t = std::time::Instant::now();
            let scene = Scene::build_entries(&entries, &style);
            if let Some(device) = DEVICE.get() {
                *scene.uploaded.lock().unwrap_or_else(|e| e.into_inner()) = Some(Uploaded::new(device, &scene));
            }
            let _ = tx.send((scene, t.elapsed().as_secs_f64() * 1000.0));
            ctx.request_repaint();
        });
        Self { rx, key, gens: (cache.generation, cache.full_generation) }
    }

    /// The scene when it is ready (with its key, generations and build time in ms);
    /// `Err` when the build failed.
    pub fn take(&mut self) -> Result<Option<ReadyScene>, ()> {
        match self.rx.try_recv() {
            Ok((s, ms)) => Ok(Some((s, self.key, self.gens, ms))),
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(()),
        }
    }
}

/// Source of unique scene numbers.
static SCENES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Scene {
    /// The base scene of the whole display list cache.
    pub fn build(cache: &RenderCache, style: &Style) -> Self {
        Self::build_entries(&cache.entries, style)
    }

    /// The base scene of display list entries (also from another thread: the glyph
    /// atlas and the SHX library are locked for one text at a time, so the frames
    /// are not held up).
    pub fn build_entries(entries: &[Arc<Cached>], style: &Style) -> Self {
        let mut bb = BBox::default();
        for c in entries {
            if !c.bbox.is_empty() {
                bb = bb.union(&c.bbox);
            }
        }
        let origin = if bb.is_empty() { Point2::ZERO } else { bb.center() };
        Self::of(entries.iter().map(|c| &**c), origin, style)
    }

    /// The delta scene: the entries of `ids`, in the coordinates of the base scene.
    pub fn build_subset(cache: &RenderCache, style: &Style, ids: &HashSet<EntityId>, origin: Point2) -> Self {
        Self::of(cache.entries.iter().filter(|c| ids.contains(&c.id)).map(|c| &**c), origin, style)
    }

    fn of<'a>(entries: impl Iterator<Item = &'a Cached>, origin: Point2, style: &Style) -> Self {
        let generation = SCENES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let rel = |p: &Point2| [(p.x - origin.x) as f32, (p.y - origin.y) as f32];
        let mut s = Scene { origin, generation, ..Default::default() };
        let shx_gpu = SHX_GPU.load(std::sync::atomic::Ordering::Relaxed);
        let mut quads = Vec::new();
        for c in entries {
            let (seg0, tri0, txt0) = (s.segs.len() as u32, s.tris.len() as u32, s.texts.len() as u32);
            let (shx0, chr0) = (s.shx.len() as u32, s.chars.len() as u32);
            for (it, mesh) in c.items.iter().zip(&c.meshes) {
                let color = if it.color == MASK_RGB { style.mask } else { color32(it.color, style.light_bg) }.to_array();
                match &it.prim {
                    Prim::Path { pts, closed, width } => {
                        let w = [stroke_width(style, it), *width as f32];
                        let start = s.segs.len();
                        let dashes = it.pattern.as_ref().filter(|p| p.iter().map(|v| v.abs()).sum::<f64>() > 0.0).map(|p| dash_polyline(pts, p, *closed));
                        match dashes.filter(|d| d.iter().map(|x| x.len()).sum::<usize>() <= MAX_DASHES) {
                            Some(dashes) => {
                                for d in dashes {
                                    if d.len() == 2 && d[0] == d[1] {
                                        // A dot of the linetype.
                                        let p = rel(&d[0]);
                                        s.segs.push(Seg { a: p, b: p, prev: p, next: p, color, width: [w[0] * 1.2, 0.0] });
                                    } else {
                                        push_line(&mut s.segs, d.iter().map(rel), false, color, w);
                                    }
                                }
                            }
                            // Zero length segments (a circle repeats its first point, a
                            // closed polyline may too) would be drawn as dots: dropped.
                            None => push_line(&mut s.segs, pts.iter().map(rel), *closed, color, w),
                        }
                        s.push_run(0, start, s.segs.len());
                    }
                    Prim::Fill { loops } => {
                        let start = s.tris.len();
                        let owned;
                        let (v, t) = match mesh {
                            Some(m) => (&m.0, &m.1),
                            None => {
                                owned = draftwork_geom::triangulate::triangulate(loops);
                                (&owned.0, &owned.1)
                            }
                        };
                        for tri in t {
                            for &k in tri {
                                s.tris.push(Vtx { pos: rel(&v[k as usize]), color });
                            }
                        }
                        s.push_run(1, start, s.tris.len());
                    }
                    Prim::Text { anchor, angle, height, width_factor, h_frac, v_pos, fit_width, text, font, oblique } => {
                        quads.clear();
                        let mut atlas = crate::glyphs::atlas().lock().unwrap_or_else(|e| e.into_inner());
                        atlas.layout(font.as_deref(), text, *anchor, *angle, *height, *width_factor, *h_frac, *v_pos, *fit_width, *oblique, &mut quads);
                        let start = s.texts.len();
                        for q in &quads {
                            s.texts.push(TextInst {
                                p0: rel(&q.p0),
                                ex: [q.ex.x as f32, q.ex.y as f32],
                                ey: [q.ey.x as f32, q.ey.y as f32],
                                uv: q.uv,
                                color,
                            });
                        }
                        drop(atlas);
                        s.push_run(2, start, s.texts.len());
                    }
                    Prim::Shx(t) => {
                        let width = stroke_width(style, it);
                        if shx_gpu && s.chars.len() < MAX_SHX_CHARS && s.shx.len() < MAX_SHX_SEGS {
                            let mut lib = shx_lib().lock().unwrap_or_else(|e| e.into_inner());
                            let start = s.shx.len();
                            t.chars(|gl, o, ax, ay| {
                                let (g0, n) = lib.glyph(gl);
                                if n == 0 {
                                    return;
                                }
                                let chr = s.chars.len() as u32;
                                let first = s.shx.len() as u32;
                                s.chars.push(ShxChar { o: rel(&o), ax: [ax.x as f32, ax.y as f32], ay: [ay.x as f32, ay.y as f32], color, width, glyph: g0, first });
                                s.shx.resize(s.shx.len() + n as usize, ShxRef { chr });
                            });
                            s.push_run(3, start, s.shx.len());
                        } else {
                            let start = s.segs.len();
                            for pts in t.paths() {
                                push_line(&mut s.segs, pts.iter().map(rel), false, color, [width, 0.0]);
                            }
                            s.push_run(0, start, s.segs.len());
                        }
                    }
                    // Points, infinite lines and images are drawn by egui.
                    Prim::Dot { .. } | Prim::Infinite { .. } | Prim::Image(_) => {}
                }
            }
            s.parts.insert(
                c.id,
                Parts {
                    segs: seg0..s.segs.len() as u32,
                    tris: tri0..s.tris.len() as u32,
                    texts: txt0..s.texts.len() as u32,
                    shx: shx0..s.shx.len() as u32,
                    chars: chr0..s.chars.len() as u32,
                },
            );
        }
        s
    }

    /// Whether an entity is in this scene.
    pub fn has(&self, id: EntityId) -> bool {
        self.parts.contains_key(&id)
    }

    /// Line ranges of some entities, sorted and merged (few draw calls even when
    /// the whole drawing is selected).
    pub fn ranges_of<'a>(&self, ids: impl Iterator<Item = &'a EntityId>) -> Ranges {
        let parts: Vec<&Parts> = ids.filter_map(|id| self.parts.get(id)).collect();
        let merged = |v: Vec<Range<u32>>| {
            let mut v: Vec<Range<u32>> = v.into_iter().filter(|r| !r.is_empty()).collect();
            v.sort_by_key(|r| r.start);
            let mut out: Vec<Range<u32>> = Vec::with_capacity(v.len());
            for r in v {
                match out.last_mut() {
                    Some(last) if last.end >= r.start => last.end = last.end.max(r.end),
                    _ => out.push(r),
                }
            }
            out
        };
        Ranges {
            segs: merged(parts.iter().map(|p| p.segs.clone()).collect()),
            tris: merged(parts.iter().map(|p| p.tris.clone()).collect()),
            texts: merged(parts.iter().map(|p| p.texts.clone()).collect()),
            shx: merged(parts.iter().map(|p| p.shx.clone()).collect()),
        }
    }

    /// Lines and fills of some entities (to hide them in the base scene).
    pub fn parts_of(&self, ids: &[EntityId]) -> Vec<Parts> {
        ids.iter().filter_map(|id| self.parts.get(id)).filter(|p| !p.is_empty()).cloned().collect()
    }

    /// Extends the last run or starts one; `kind`: 0 lines, 1 fills, 2 glyphs, 3 SHX
    /// segments.
    fn push_run(&mut self, kind: u8, start: usize, end: usize) {
        if start == end {
            return;
        }
        let r = start as u32..end as u32;
        match (self.runs.last_mut(), kind) {
            (Some(Run::Segs(last)), 0) | (Some(Run::Tris(last)), 1) | (Some(Run::Texts(last)), 2) | (Some(Run::Shx(last)), 3) if last.end == r.start => last.end = r.end,
            _ => self.runs.push(match kind {
                0 => Run::Segs(r),
                1 => Run::Tris(r),
                2 => Run::Texts(r),
                _ => Run::Shx(r),
            }),
        }
    }
}

const SHADER: &str = r#"
struct U {
    center: vec2<f32>,
    scale: f32,
    feather: f32,
    size: vec2<f32>,
    srgb: f32,
    pad: f32,
    over: vec4<f32>,
    extra: f32,
    pad2: f32,
    atlas: vec2<f32>,
};
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var atlas_tex: texture_2d<f32>;
@group(1) @binding(1) var atlas_smp: sampler;

// World (relative to the scene origin) -> points from the center of the area, y down.
fn to_pt(p: vec2<f32>) -> vec2<f32> {
    return vec2<f32>((p.x - u.center.x) * u.scale, -(p.y - u.center.y) * u.scale);
}

fn to_clip(s: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(s.x * 2.0 / u.size.x, -s.y * 2.0 / u.size.y, 0.0, 1.0);
}

fn out_color(c: vec4<f32>) -> vec4<f32> {
    if (u.srgb > 0.5) {
        let a = max(c.a, 0.0001);
        let lin = pow(c.rgb / a, vec3<f32>(2.2)) * a;
        return vec4<f32>(lin, c.a);
    }
    return c;
}

struct SegOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    // Distance from the center line and half of the line width, in points.
    @location(1) d: f32,
    @location(2) half: f32,
};

@vertex
fn vs_seg(@builtin(vertex_index) vi: u32,
          @location(0) a: vec2<f32>, @location(1) b: vec2<f32>,
          @location(2) prev: vec2<f32>, @location(3) next: vec2<f32>,
          @location(4) color: vec4<f32>, @location(5) w: vec2<f32>) -> SegOut {
    return seg_vertex(vi, a, b, prev, next, color, w);
}

struct ShxChar {
    o: vec2<f32>,
    ax: vec2<f32>,
    ay: vec2<f32>,
    color: u32,
    width: f32,
    glyph: u32,
    first: u32,
};
@group(2) @binding(0) var<storage, read> shx_segs: array<vec4<f32>>;
@group(2) @binding(1) var<storage, read> shx_chars: array<ShxChar>;

@vertex
fn vs_shx(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32, @location(0) chr: u32) -> SegOut {
    let c = shx_chars[chr];
    let s = shx_segs[c.glyph + ii - c.first];
    let a = c.o + c.ax * s.x + c.ay * s.y;
    let b = c.o + c.ax * s.z + c.ay * s.w;
    return seg_vertex(vi, a, b, a, b, unpack4x8unorm(c.color), vec2<f32>(c.width, 0.0));
}

// Offset of a corner at a joint: along the bisector of the two normals, as far as
// to stay `reach` from both lines (limited for very sharp turns).
fn miter(n: vec2<f32>, other: vec2<f32>, reach: f32) -> vec2<f32> {
    var m = n + other;
    let ml = length(m);
    if (ml < 0.001) {
        return n * reach;
    }
    m = m / ml;
    return m * reach / max(dot(m, n), 0.25);
}

fn seg_vertex(vi: u32, a: vec2<f32>, b: vec2<f32>, prev: vec2<f32>, next: vec2<f32>, color: vec4<f32>, w: vec2<f32>) -> SegOut {
    let sa = to_pt(a);
    let sb = to_pt(b);
    var dir = sb - sa;
    let len = length(dir);
    if (len < 0.000001) {
        dir = vec2<f32>(1.0, 0.0);
    } else {
        dir = dir / len;
    }
    let n = vec2<f32>(-dir.y, dir.x);
    let width = max(w.x, w.y * u.scale) + u.extra;
    let half = width * 0.5;
    let reach = half + u.feather;
    // Thin lines end exactly at their end points: extended, the antialiased edges
    // of two segments of a polyline or circle would overlap at every joint and
    // show as brighter dots. Thick lines get square caps so that the segments join.
    var ext = 0.0;
    if (width > 1.5 || len < 0.000001) {
        ext = reach;
    }
    let side = select(-1.0, 1.0, (vi & 1u) == 1u);
    var p = sa - dir * ext + n * side * reach;
    if ((vi & 2u) == 2u) {
        p = sb + dir * ext + n * side * reach;
        // A joint only when the next point is another point: compared as stored
        // (the same point transformed twice may differ in the last bits, and a
        // direction taken from that noise would collapse the quad).
        let dn = to_pt(next) - sb;
        if (any(next != b) && length(dn) > 0.01 && len > 0.000001) {
            let d1 = normalize(dn);
            p = sb + miter(n, vec2<f32>(-d1.y, d1.x), reach) * side;
        }
    } else {
        let dp = sa - to_pt(prev);
        if (any(prev != a) && length(dp) > 0.01 && len > 0.000001) {
            let d0 = normalize(dp);
            p = sa + miter(n, vec2<f32>(-d0.y, d0.x), reach) * side;
        }
    }
    var o: SegOut;
    o.pos = to_clip(p);
    o.color = color;
    if (u.over.a > 0.0) {
        o.color = u.over;
    }
    o.d = side * reach;
    o.half = half;
    return o;
}

@fragment
fn fs_seg(i: SegOut) -> @location(0) vec4<f32> {
    // Coverage of the pixel: full inside the line, fading over one pixel.
    let k = clamp((i.half + u.feather * 0.5 - abs(i.d)) / u.feather, 0.0, 1.0);
    return out_color(i.color * k);
}

struct TriOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_tri(@location(0) p: vec2<f32>, @location(1) color: vec4<f32>) -> TriOut {
    var o: TriOut;
    o.pos = to_clip(to_pt(p));
    o.color = color;
    return o;
}

@fragment
fn fs_tri(i: TriOut) -> @location(0) vec4<f32> {
    return out_color(i.color);
}

struct TextOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    // The glyph cell (texel centers at its border), to keep the samples inside it.
    @location(2) @interpolate(flat) cell: vec4<f32>,
};

@vertex
fn vs_text(@builtin(vertex_index) vi: u32,
           @location(0) p0: vec2<f32>, @location(1) ex: vec2<f32>, @location(2) ey: vec2<f32>,
           @location(3) uv: vec4<f32>, @location(4) color: vec4<f32>) -> TextOut {
    let cx = f32(vi & 1u);
    let cy = f32((vi >> 1u) & 1u);
    var o: TextOut;
    o.pos = to_clip(to_pt(p0 + ex * cx + ey * cy));
    // Atlas rows grow downwards: the bottom of the quad is the last row of the cell.
    o.uv = vec2<f32>(mix(uv.x, uv.z, cx), mix(uv.w, uv.y, cy)) / u.atlas;
    o.cell = (uv + vec4<f32>(0.5, 0.5, -0.5, -0.5)) / vec4<f32>(u.atlas, u.atlas);
    o.color = color;
    if (u.over.a > 0.0) {
        o.color = u.over;
    }
    return o;
}

fn coverage(uv: vec2<f32>, cell: vec4<f32>, w: f32, bias: f32) -> f32 {
    let d = textureSampleLevel(atlas_tex, atlas_smp, clamp(uv, cell.xy, cell.zw), 0.0).r - 0.5;
    return clamp((d + bias) / w + 0.5, 0.0, 1.0);
}

@fragment
fn fs_text(i: TextOut) -> @location(0) vec4<f32> {
    // Distance to the outline (0.5 on it) turned into a one pixel wide edge.
    let dx = dpdx(i.uv);
    let dy = dpdy(i.uv);
    let uv = clamp(i.uv, i.cell.xy, i.cell.zw);
    let d0 = textureSample(atlas_tex, atlas_smp, uv).r - 0.5;
    let w = max(fwidth(d0), 0.0001);
    // Reduced glyphs (more than one atlas texel per pixel): four samples in the
    // pixel, so that thin strokes do not vanish, and strokes a little bolder (as
    // hinted small text).
    let texels = max(length(dx), length(dy)) * u.atlas.x;
    var a = clamp(d0 / w + 0.5, 0.0, 1.0);
    if (texels > 1.0) {
        let bias = 0.3 * w;
        a = 0.25 * (coverage(i.uv + 0.25 * (dx + dy), i.cell, w, bias) + coverage(i.uv + 0.25 * (dx - dy), i.cell, w, bias)
            + coverage(i.uv - 0.25 * (dx + dy), i.cell, w, bias) + coverage(i.uv - 0.25 * (dx - dy), i.cell, w, bias));
    }
    return out_color(i.color * a);
}
"#;

/// A vertex buffer split in pieces: a drawing with millions of segments is larger
/// than the largest buffer of the device (256 MB by default).
#[derive(Default)]
struct Chunked {
    bufs: Vec<wgpu::Buffer>,
    /// Records of each piece (but the last) and bytes of a record.
    per: u32,
    size: u64,
}

/// Parts of `r` in pieces of `per` records: piece and range inside it.
fn pieces(r: Range<u32>, per: u32) -> impl Iterator<Item = (usize, Range<u32>)> {
    let mut at = r.start;
    std::iter::from_fn(move || {
        if at >= r.end || per == 0 {
            return None;
        }
        let piece = at / per;
        let end = r.end.min((piece + 1).saturating_mul(per));
        let part = at - piece * per..end - piece * per;
        at = end;
        Some((piece as usize, part))
    })
}

/// What is left of `r` without the sorted, disjoint ranges `skip`.
fn remaining(r: &Range<u32>, skip: &[Range<u32>]) -> Vec<Range<u32>> {
    let (mut out, mut at) = (vec![], r.start);
    for s in &skip[skip.partition_point(|s| s.end <= r.start)..] {
        if s.start >= r.end {
            break;
        }
        if s.start > at {
            out.push(at..s.start);
        }
        at = at.max(s.end);
    }
    if at < r.end {
        out.push(at..r.end);
    }
    out
}

impl Chunked {
    /// `multiple`: records that must stay in the same piece (3 for triangles).
    fn new<T: Pod>(device: &wgpu::Device, label: &str, data: &[T], multiple: usize) -> Self {
        let size = std::mem::size_of::<T>();
        let per = (device.limits().max_buffer_size.min(1 << 28) as usize / size / multiple * multiple).max(multiple);
        let bufs = data
            .chunks(per)
            .map(|c| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents: bytemuck::cast_slice(c),
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                })
            })
            .collect();
        Self { bufs, per: per as u32, size: size as u64 }
    }

    fn zero(&self, queue: &wgpu::Queue, r: Range<u32>) {
        for (i, p) in pieces(r, self.per) {
            if let Some(b) = self.bufs.get(i) {
                queue.write_buffer(b, p.start as u64 * self.size, &vec![0u8; p.len() * self.size as usize]);
            }
        }
    }

    /// Draws the records `r` as instances of a quad, or as vertices.
    fn draw(&self, pass: &mut wgpu::RenderPass<'static>, r: Range<u32>, instances: bool) {
        for (i, p) in pieces(r, self.per) {
            let Some(b) = self.bufs.get(i) else { continue };
            pass.set_vertex_buffer(0, b.slice(..));
            if instances { pass.draw(0..4, p) } else { pass.draw(p, 0..1) }
        }
    }
}

/// SHX characters (and their segments) above which the next texts of a scene are
/// expanded into lines: their buffers cannot be split.
const MAX_SHX_CHARS: usize = 2_000_000;
const MAX_SHX_SEGS: usize = 50_000_000;

/// The GPU buffers of a scene.
struct Buffers {
    generation: u64,
    segs: Chunked,
    tris: Chunked,
    texts: Chunked,
    shx: Option<wgpu::Buffer>,
    chars: Option<wgpu::Buffer>,
    /// Bind group of the characters and the glyph library (and its version).
    shx_bind: Option<(wgpu::BindGroup, u64)>,
    runs: Vec<Run>,
    last_use: u64,
    /// Number of hidden parts already zeroed in the buffers.
    hidden: usize,
}

/// The GPU buffers of a scene before they are drawn: created when the scene is first
/// drawn, or by the thread that built it (the device can be used from any thread),
/// so that adopting a large background scene costs nothing in the frame.
struct Uploaded {
    segs: Chunked,
    tris: Chunked,
    texts: Chunked,
    shx: Option<wgpu::Buffer>,
    chars: Option<wgpu::Buffer>,
}

impl Uploaded {
    fn new(device: &wgpu::Device, s: &Scene) -> Self {
        let buffer = |label, contents: &[u8], usage| {
            (!contents.is_empty()).then(|| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage: usage | wgpu::BufferUsages::COPY_DST }))
        };
        let vertex = wgpu::BufferUsages::VERTEX;
        Self {
            segs: Chunked::new(device, "draftwork lines", &s.segs, 1),
            tris: Chunked::new(device, "draftwork fills", &s.tris, 3),
            texts: Chunked::new(device, "draftwork texts", &s.texts, 1),
            shx: buffer("draftwork shx", bytemuck::cast_slice(&s.shx), vertex),
            chars: buffer("draftwork shx chars", bytemuck::cast_slice(&s.chars), wgpu::BufferUsages::STORAGE),
        }
    }
}

/// The device of the renderer, for the background threads.
static DEVICE: std::sync::OnceLock<wgpu::Device> = std::sync::OnceLock::new();

/// Scenes kept on the GPU (drawing, model of the layout viewports, a previous one).
const KEEP_SCENES: usize = 4;

/// GPU objects, kept in the egui renderer's callback resources.
struct Gpu {
    seg_pipe: wgpu::RenderPipeline,
    tri_pipe: wgpu::RenderPipeline,
    text_pipe: wgpu::RenderPipeline,
    shx_pipe: Option<wgpu::RenderPipeline>,
    shx_layout: wgpu::BindGroupLayout,
    /// The SHX glyph library on the GPU and its version.
    shx_lib: Option<(wgpu::Buffer, u64)>,
    layout: wgpu::BindGroupLayout,
    /// Glyph atlas: texture layout, sampler, texture bind group and its version.
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    atlas: Option<(wgpu::Texture, wgpu::BindGroup, u32)>,
    atlas_version: u64,
    /// Uniforms of each pass of a frame (see [`Slot`]), created on demand.
    slots: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    srgb: bool,
    scenes: Vec<Buffers>,
    uses: u64,
}

impl Gpu {
    fn slot(&mut self, device: &wgpu::Device, i: usize) -> &wgpu::Buffer {
        while self.slots.len() <= i {
            let b = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("draftwork view"),
                size: std::mem::size_of::<Uniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let g = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("draftwork view"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: b.as_entire_binding() }],
            });
            self.slots.push((b, g));
        }
        &self.slots[i].0
    }
}

/// Creates the pipelines; false when wgpu is not the renderer.
pub fn init(cc: &eframe::CreationContext<'_>) -> bool {
    let Some(rs) = cc.wgpu_render_state.as_ref() else {
        return false;
    };
    let device = &rs.device;
    let _ = DEVICE.set(device.clone());
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("draftwork drawing"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });

    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("draftwork view"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        }],
    });

    let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("draftwork glyphs"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
        ],
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("draftwork glyphs"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("draftwork drawing"),
        bind_group_layouts: &[Some(&layout), Some(&tex_layout)],
        immediate_size: 0,
    });
    let target = [Some(wgpu::ColorTargetState {
        format: rs.target_format,
        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    })];
    let pipeline = |vs: &str, fs: &str, buffers: &[Option<wgpu::VertexBufferLayout>], topology| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("draftwork drawing"),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &module, entry_point: Some(vs), compilation_options: Default::default(), buffers },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(), targets: &target }),
            primitive: wgpu::PrimitiveState { topology, ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    let seg_attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2, 4 => Unorm8x4, 5 => Float32x2];
    let seg_pipe = pipeline(
        "vs_seg",
        "fs_seg",
        &[Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Seg>() as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &seg_attrs })],
        wgpu::PrimitiveTopology::TriangleStrip,
    );
    let tri_attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Unorm8x4];
    let tri_pipe = pipeline(
        "vs_tri",
        "fs_tri",
        &[Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Vtx>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &tri_attrs })],
        wgpu::PrimitiveTopology::TriangleList,
    );
    let text_attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x4, 4 => Unorm8x4];
    let text_pipe = pipeline(
        "vs_text",
        "fs_text",
        &[Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<TextInst>() as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &text_attrs })],
        wgpu::PrimitiveTopology::TriangleStrip,
    );
    // SHX characters: storage buffers read by the vertex shader.
    let storage = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    let shx_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("draftwork shx"), entries: &[storage(0), storage(1)] });
    let vertex_storage = rs.adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::VERTEX_STORAGE)
        && device.limits().max_storage_buffers_per_shader_stage >= 2
        && std::env::var_os("DRAFTWORK_NO_GPU_SHX").is_none();
    let shx_pipe = vertex_storage.then(|| {
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("draftwork shx"),
            bind_group_layouts: &[Some(&layout), Some(&tex_layout), Some(&shx_layout)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Uint32];
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("draftwork shx"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_shx"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<ShxRef>() as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &attrs })],
            },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_seg"), compilation_options: Default::default(), targets: &target }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    });
    SHX_GPU.store(shx_pipe.is_some(), std::sync::atomic::Ordering::Relaxed);
    let gpu = Gpu { seg_pipe, tri_pipe, text_pipe, shx_pipe, shx_layout, shx_lib: None, tex_layout, sampler, atlas: None, atlas_version: 0, layout, slots: vec![], srgb: rs.target_format.is_srgb(), scenes: vec![], uses: 0 };
    rs.renderer.write().callback_resources.insert(gpu);
    true
}

/// Pass of a frame: each one has its own uniforms (view and highlight).
#[derive(Clone, Copy)]
pub struct Slot(pub usize);

impl Slot {
    pub const DRAWING: Slot = Slot(0);
    pub const SELECTION: Slot = Slot(1);
    pub const HOVER: Slot = Slot(2);
    pub const GRIP: Slot = Slot(3);
    /// First slot of the layout viewports on the canvas.
    pub const VIEWPORTS: usize = 4;
    /// First slot of the plot preview.
    pub const PREVIEW: usize = 100;
}

/// The paint callback of one frame.
pub struct Draw {
    scene: Arc<Scene>,
    uniforms: Uniforms,
    /// Highlight pass: the line ranges drawn again with the highlight colour.
    highlight: Option<Ranges>,
    slot: Slot,
    /// Parts of the scene hidden (edited entities drawn by the delta scene); the
    /// list only grows for a scene.
    hide: Option<Arc<Vec<Parts>>>,
    /// Ranges left out of this pass only (layers frozen in a viewport): unlike `hide`
    /// the buffers, shared by every view of the scene, are not touched.
    skip: Option<Ranges>,
}

impl Draw {
    pub fn new(scene: Arc<Scene>, view: &crate::view::View, pixels_per_point: f32) -> Self {
        let uniforms = Uniforms {
            center: [(view.center.x - scene.origin.x) as f32, (view.center.y - scene.origin.y) as f32],
            scale: view.scale as f32,
            feather: 1.0 / pixels_per_point.max(0.1),
            size: [view.rect.width().max(1.0), view.rect.height().max(1.0)],
            srgb: 0.0,
            _pad: 0.0,
            over: [0.0; 4],
            extra: 0.0,
            _pad2: 0.0,
            atlas: [1.0, 1.0],
        };
        Self { scene, uniforms, highlight: None, slot: Slot::DRAWING, hide: None, skip: None }
    }

    /// The highlight pass of `ranges` (see [`Scene::ranges_of`]).
    pub fn highlight(mut self, slot: Slot, ranges: Ranges, color: Color32, extra: f32) -> Self {
        self.slot = slot;
        self.uniforms.over = color.to_normalized_gamma_f32();
        self.uniforms.extra = extra;
        self.highlight = Some(ranges);
        self
    }

    pub fn hide(mut self, parts: Arc<Vec<Parts>>) -> Self {
        self.hide = Some(parts);
        self
    }

    /// Leaves out some entities in this pass only.
    pub fn without(mut self, ids: &[EntityId]) -> Self {
        self.skip = (!ids.is_empty()).then(|| self.scene.ranges_of(ids.iter()));
        self
    }

    pub fn slot(mut self, slot: Slot) -> Self {
        self.slot = slot;
        self
    }

    pub fn shape(self, rect: egui::Rect) -> egui::Shape {
        egui::Shape::Callback(egui_wgpu::Callback::new_paint_callback(rect, self))
    }
}

impl egui_wgpu::CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(g) = resources.get_mut::<Gpu>() else { return vec![] };
        let s = &self.scene;
        g.uses += 1;
        let uses = g.uses;
        match g.scenes.iter_mut().find(|b| b.generation == s.generation) {
            Some(b) => b.last_use = uses,
            None => {
                if g.scenes.len() >= KEEP_SCENES
                    && let Some(i) = g.scenes.iter().enumerate().min_by_key(|(_, b)| b.last_use).map(|(i, _)| i)
                {
                    g.scenes.swap_remove(i);
                }
                // Buffers already created by the background thread, or created now.
                let up = s.uploaded.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_else(|| Uploaded::new(device, s));
                g.scenes.push(Buffers {
                    generation: s.generation,
                    segs: up.segs,
                    tris: up.tris,
                    texts: up.texts,
                    shx: up.shx,
                    chars: up.chars,
                    shx_bind: None,
                    runs: s.runs.clone(),
                    last_use: uses,
                    hidden: 0,
                });
            }
        }
        // Hide the parts added to the list since the last frame: zeroed lines and
        // triangles draw nothing.
        if let (Some(hide), Some(b)) = (&self.hide, g.scenes.iter_mut().find(|b| b.generation == s.generation)) {
            for p in hide.iter().skip(b.hidden) {
                b.segs.zero(queue, p.segs.clone());
                b.tris.zero(queue, p.tris.clone());
                b.texts.zero(queue, p.texts.clone());
                if let (Some(buf), false) = (&b.chars, p.chars.is_empty()) {
                    let size = std::mem::size_of::<ShxChar>() as u64;
                    queue.write_buffer(buf, p.chars.start as u64 * size, &vec![0u8; p.chars.len() * size as usize]);
                }
            }
            b.hidden = hide.len();
        }
        // Glyph atlas: uploaded again when glyphs were added (texture recreated when
        // it grew).
        let atlas_size = {
            let a = crate::glyphs::atlas().lock().unwrap_or_else(|e| e.into_inner());
            if g.atlas_version != a.version || g.atlas.is_none() {
                if g.atlas.as_ref().is_none_or(|t| t.2 != a.size) {
                    let texture = device.create_texture(&wgpu::TextureDescriptor {
                        label: Some("draftwork glyphs"),
                        size: wgpu::Extent3d { width: a.size, height: a.size, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::R8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    });
                    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("draftwork glyphs"),
                        layout: &g.tex_layout,
                        entries: &[
                            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&g.sampler) },
                        ],
                    });
                    g.atlas = Some((texture, bind, a.size));
                }
                if let Some((texture, _, _)) = &g.atlas {
                    queue.write_texture(
                        wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                        &a.pixels,
                        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(a.size), rows_per_image: Some(a.size) },
                        wgpu::Extent3d { width: a.size, height: a.size, depth_or_array_layers: 1 },
                    );
                }
                g.atlas_version = a.version;
            }
            a.size
        };
        // SHX glyph library (grows when texts use new glyphs) and the bind group of
        // the scene with it.
        if !s.chars.is_empty() {
            let lib = shx_lib().lock().unwrap_or_else(|e| e.into_inner());
            if !lib.segs.is_empty() && g.shx_lib.as_ref().is_none_or(|l| l.1 != lib.version) {
                let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("draftwork shx glyphs"),
                    contents: bytemuck::cast_slice(&lib.segs),
                    usage: wgpu::BufferUsages::STORAGE,
                });
                g.shx_lib = Some((buf, lib.version));
            }
        }
        if let (Some((lib, version)), Some(b)) = (&g.shx_lib, g.scenes.iter_mut().find(|b| b.generation == s.generation))
            && let Some(chars) = &b.chars
            && b.shx_bind.as_ref().is_none_or(|x| x.1 != *version)
        {
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("draftwork shx"),
                layout: &g.shx_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: lib.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: chars.as_entire_binding() }],
            });
            b.shx_bind = Some((bind, *version));
        }
        let mut u = self.uniforms;
        u.srgb = if g.srgb { 1.0 } else { 0.0 };
        u.atlas = [atlas_size as f32; 2];
        queue.write_buffer(g.slot(device, self.slot.0), 0, bytemuck::bytes_of(&u));
        vec![]
    }

    fn paint(&self, _info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        let Some(g) = resources.get::<Gpu>() else { return };
        let Some(sb) = g.scenes.iter().find(|b| b.generation == self.scene.generation) else { return };
        let Some((_, bind)) = g.slots.get(self.slot.0) else { return };
        pass.set_bind_group(0, bind, &[]);
        if let Some((_, atlas, _)) = &g.atlas {
            pass.set_bind_group(1, atlas, &[]);
        }
        if let Some(ranges) = &self.highlight {
            pass.set_pipeline(&g.seg_pipe);
            for r in &ranges.segs {
                sb.segs.draw(pass, r.clone(), true);
            }
            if g.atlas.is_some() {
                pass.set_pipeline(&g.text_pipe);
                for r in &ranges.texts {
                    sb.texts.draw(pass, r.clone(), true);
                }
            }
            if let (Some(b), Some(pipe), Some((shx, _))) = (&sb.shx, &g.shx_pipe, &sb.shx_bind) {
                pass.set_pipeline(pipe);
                pass.set_bind_group(2, shx, &[]);
                pass.set_vertex_buffer(0, b.slice(..));
                for r in &ranges.shx {
                    pass.draw(0..4, r.clone());
                }
            }
            return;
        }
        let none = Ranges::default();
        let skip = self.skip.as_ref().unwrap_or(&none);
        for run in &sb.runs {
            match run {
                Run::Segs(r) => {
                    pass.set_pipeline(&g.seg_pipe);
                    for r in remaining(r, &skip.segs) {
                        sb.segs.draw(pass, r, true);
                    }
                }
                Run::Tris(r) => {
                    pass.set_pipeline(&g.tri_pipe);
                    for r in remaining(r, &skip.tris) {
                        sb.tris.draw(pass, r, false);
                    }
                }
                Run::Texts(r) => {
                    if g.atlas.is_some() {
                        pass.set_pipeline(&g.text_pipe);
                        for r in remaining(r, &skip.texts) {
                            sb.texts.draw(pass, r, true);
                        }
                    }
                }
                Run::Shx(r) => {
                    if let (Some(b), Some(pipe), Some((shx, _))) = (&sb.shx, &g.shx_pipe, &sb.shx_bind) {
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(2, shx, &[]);
                        pass.set_vertex_buffer(0, b.slice(..));
                        for r in remaining(r, &skip.shx) {
                            pass.draw(0..4, r);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_across_buffer_pieces() {
        let p = |r| pieces(r, 10).collect::<Vec<_>>();
        assert_eq!(p(3..7), [(0, 3..7)]);
        assert_eq!(p(8..23), [(0, 8..10), (1, 0..10), (2, 0..3)]);
        assert_eq!(p(10..20), [(1, 0..10)]);
        assert!(p(5..5).is_empty());
    }

    #[test]
    fn skipped_ranges_are_left_out() {
        let skip = [2..4, 6..8, 20..30];
        assert_eq!(remaining(&(0..10), &skip), [0..2, 4..6, 8..10]);
        assert_eq!(remaining(&(3..7), &skip), [4..6]);
        assert_eq!(remaining(&(8..20), &skip), [8..20]);
        assert!(remaining(&(21..29), &skip).is_empty());
        assert_eq!(remaining(&(0..5), &[]), [0..5]);
    }
}

/// Key of the scene: cache rebuild and the style values baked into the colours
/// and widths.
#[derive(Clone, Copy, PartialEq)]
pub struct SceneKey {
    pub generation: u64,
    pub lineweight: bool,
    pub light_bg: bool,
    pub mask: Color32,
}
