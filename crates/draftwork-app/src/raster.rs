// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Drawing of the display list on screen with egui.

use crate::theme;
use crate::view::View;
use egui::epaint::{Mesh, PathShape, PathStroke, TextShape};
use egui::{Color32, FontId, Painter, Pos2, Shape, Stroke};
use draftwork_core::render::{DrawItem, Prim, TextVPos, dash_polyline};
use draftwork_core::{Document, Entity, EntityId, Rgb};
use draftwork_geom::{BBox, Point2, Vec2};
use std::collections::HashMap;
use std::sync::Arc;

/// Primitives of an entity together with their extents.
/// Precomputed triangulation of a filled item (world vertices + triangles).
type FillMesh = (Vec<Point2>, Vec<[u32; 3]>);

pub(crate) struct Cached {
    pub(crate) id: EntityId,
    pub(crate) items: Vec<DrawItem>,
    /// Triangulations of the `Fill` items, parallel to `items`.
    pub(crate) meshes: Vec<Option<FillMesh>>,
    pub(crate) bbox: BBox,
}

/// A display list ready to be adopted: entries, index and overlay (prepared by the
/// thread that built it).
struct Prepared {
    entries: Vec<Arc<Cached>>,
    index: HashMap<EntityId, usize>,
    overlay: Vec<(u32, u32)>,
    images: Vec<(u32, u32)>,
}

impl Prepared {
    fn new(entries: Vec<Cached>) -> Self {
        let entries: Vec<Arc<Cached>> = entries.into_iter().map(Arc::new).collect();
        let index = entries.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        let overlay = overlay_of(&entries);
        let images = images_of(&entries);
        Self { entries, index, overlay, images }
    }
}

/// A display list being built in a background thread.
struct Pending {
    rx: std::sync::mpsc::Receiver<Prepared>,
    /// Document, revision and tolerance it is built for.
    uid: u64,
    revision: u64,
    tol: f64,
}

/// Display list cache. Edits update only the changed entities; a zoom that needs
/// another chord tolerance rebuilds it, on the GPU in a background thread while
/// the previous one stays on screen. The entries are shared, so that a GPU scene
/// can be built from them in another thread.
#[derive(Default)]
pub struct RenderCache {
    pub(crate) entries: Vec<Arc<Cached>>,
    index: HashMap<EntityId, usize>,
    /// Document and revision the entries show.
    uid: u64,
    revision: u64,
    tol: f64,
    valid: bool,
    /// Incremented at every change of the entries (the GPU scene follows it).
    pub(crate) generation: u64,
    /// Incremented when the whole list is rebuilt (GPU base scene).
    pub(crate) full_generation: u64,
    /// Incremented when the list is rebuilt because the document changed as a whole
    /// (another document, a layer change): a GPU base scene of an older epoch
    /// cannot be completed by a delta scene.
    pub(crate) epoch: u64,
    /// Generation of the last change of the entities changed by edits (GPU delta
    /// scene: the entities changed after its base scene was built); see
    /// [`RenderCache::forget_changes`].
    pub(crate) changed: HashMap<EntityId, u64>,
    /// (entry, item) drawn by egui on the GPU path: texts, points, infinite lines.
    pub(crate) overlay: Vec<(u32, u32)>,
    /// (entry, item) of the raster images (drawn by egui below the GPU scene).
    pub(crate) images: Vec<(u32, u32)>,
    pending: Option<Pending>,
}

impl RenderCache {
    pub fn invalidate(&mut self) {
        self.valid = false;
    }

    /// Brings the display list up to date with the document and the view (chord
    /// tolerance ~0.3 pixel).
    ///
    /// With `background` (GPU drawing: any zoom of the geometry is exact) the list
    /// is built twice as fine and rebuilt only after zooming in 4 times or out 128
    /// times, in a background thread that wakes the interface when done;
    /// otherwise it is rebuilt at once after zooming in 2 or out 4 times.
    pub fn update(&mut self, doc: &Document, view: &View, background: Option<&egui::Context>) {
        let want = view.px(0.3);
        let (fine, zoom_in, zoom_out) = if background.is_some() { (0.5, 0.5, 64.0) } else { (1.0, 0.5, 4.0) };
        // A background build finished: adopt it (later edits are applied below).
        if let Some(p) = &self.pending {
            match p.rx.try_recv() {
                Ok(prepared) => {
                    let p = self.pending.take().expect("pending build");
                    if p.uid == doc.uid() {
                        let old = std::mem::take(&mut self.entries);
                        self.index = prepared.index;
                        self.entries = prepared.entries;
                        self.overlay = prepared.overlay;
                        self.images = prepared.images;
                        self.generation += 1;
                        self.full_generation += 1;
                        // Freeing the old list takes time: not in the frame.
                        if old.len() > 1000 {
                            std::thread::spawn(move || drop(old));
                        }
                        (self.uid, self.revision, self.tol, self.valid) = (p.uid, p.revision, p.tol, true);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        // Edits: only the entities the change log names.
        if self.valid && self.uid == doc.uid() && self.revision != doc.revision() {
            match doc.changes_since(self.revision) {
                Some(ids) => self.apply_changes(doc, ids),
                None => self.valid = false,
            }
        }
        if !self.valid || self.uid != doc.uid() || self.tol <= 0.0 {
            self.pending = None;
            self.rebuild(doc, want * fine);
            return;
        }
        if want >= self.tol * zoom_in && want <= self.tol * zoom_out {
            return;
        }
        match background {
            Some(ctx) => {
                if self.pending.is_none() {
                    let snapshot = doc.render_snapshot();
                    let tol = want * fine;
                    let (tx, rx) = std::sync::mpsc::channel();
                    let ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let ents: Vec<&Entity> = snapshot.entities().collect();
                        let _ = tx.send(Prepared::new(build_parallel(&snapshot, &ents, tol)));
                        ctx.request_repaint();
                    });
                    self.pending = Some(Pending { rx, uid: doc.uid(), revision: doc.revision(), tol });
                }
            }
            None => self.rebuild(doc, want * fine),
        }
    }

    /// Builds the whole list at once.
    fn rebuild(&mut self, doc: &Document, tol: f64) {
        let ents: Vec<&Entity> = doc.entities().collect();
        let entries = build_parallel(doc, &ents, tol);
        self.epoch += 1;
        self.changed.clear();
        self.set_entries(entries, true);
        (self.uid, self.revision, self.tol, self.valid) = (doc.uid(), doc.revision(), tol, true);
    }

    /// Rebuilds the entries of the changed entities and keeps the others, in the
    /// drawing order of the document.
    fn apply_changes(&mut self, doc: &Document, ids: Vec<EntityId>) {
        let changed: std::collections::HashSet<EntityId> = ids.into_iter().collect();
        self.revision = doc.revision();
        if changed.is_empty() {
            return;
        }
        // Looked up by id: a walk over the whole drawing would cost more than the edit.
        let ents: Vec<&Entity> = changed.iter().filter_map(|id| doc.entity(*id)).collect();
        let mut fresh: HashMap<EntityId, Arc<Cached>> = build_parallel(doc, &ents, self.tol).into_iter().map(|c| (c.id, Arc::new(c))).collect();
        // Modified entities that keep their place: replaced in the list.
        let in_place = changed.iter().all(|id| self.index.contains_key(id) && fresh.contains_key(id));
        if in_place {
            for (id, c) in fresh {
                let i = self.index[&id];
                self.entries[i] = c;
            }
            self.generation += 1;
            self.overlay = overlay_of(&self.entries);
            self.images = images_of(&self.entries);
        } else {
            // Added or removed entities: the list follows the drawing order again.
            let mut old: HashMap<EntityId, Arc<Cached>> = std::mem::take(&mut self.entries).into_iter().map(|c| (c.id, c)).collect();
            let entries = doc
                .entities()
                .filter_map(|e| if changed.contains(&e.id) { fresh.remove(&e.id) } else { old.remove(&e.id) })
                .collect();
            self.set_shared(entries, false);
        }
        let g = self.generation;
        self.changed.extend(changed.into_iter().map(|id| (id, g)));
    }

    /// The entities changed after generation `since` (see [`RenderCache::changed`]).
    pub(crate) fn changed_since(&self, since: u64) -> impl Iterator<Item = EntityId> + '_ {
        self.changed.iter().filter(move |(_, g)| **g > since).map(|(id, _)| *id)
    }

    /// Forgets the changes up to generation `upto` (a base scene shows them).
    pub(crate) fn forget_changes(&mut self, upto: u64) {
        self.changed.retain(|_, g| *g > upto);
    }

    /// Replaces the list; `full` when it was rebuilt from scratch.
    fn set_entries(&mut self, entries: Vec<Cached>, full: bool) {
        self.set_shared(entries.into_iter().map(Arc::new).collect(), full);
    }

    fn set_shared(&mut self, entries: Vec<Arc<Cached>>, full: bool) {
        self.index = entries.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        self.entries = entries;
        self.overlay = overlay_of(&self.entries);
        self.images = images_of(&self.entries);
        self.generation += 1;
        if full {
            self.full_generation += 1;
        }
    }
}

/// Items of the list drawn by egui when the GPU draws the lines, fills and texts.
fn overlay_of(entries: &[Arc<Cached>]) -> Vec<(u32, u32)> {
    let mut out = vec![];
    for (e, c) in entries.iter().enumerate() {
        for (i, it) in c.items.iter().enumerate() {
            if matches!(it.prim, Prim::Dot { .. } | Prim::Infinite { .. }) {
                out.push((e as u32, i as u32));
            }
        }
    }
    out
}

/// The raster images of the list.
fn images_of(entries: &[Arc<Cached>]) -> Vec<(u32, u32)> {
    let mut out = vec![];
    for (e, c) in entries.iter().enumerate() {
        for (i, it) in c.items.iter().enumerate() {
            if matches!(it.prim, Prim::Image(_)) {
                out.push((e as u32, i as u32));
            }
        }
    }
    out
}

/// Textures of the image files: decoded in a background thread, then uploaded.
enum Picture {
    Loading,
    Ready(egui::TextureHandle),
    Missing,
}

type Pictures = std::sync::Mutex<HashMap<std::path::PathBuf, Picture>>;

fn pictures() -> &'static Pictures {
    static P: std::sync::OnceLock<Pictures> = std::sync::OnceLock::new();
    P.get_or_init(Default::default)
}

/// Decoded pixels waiting to become textures.
type Decoded = std::sync::Mutex<Vec<(std::path::PathBuf, Option<draftwork_plot::images::Pixels>)>>;

fn decoded() -> &'static Decoded {
    static D: std::sync::OnceLock<Decoded> = std::sync::OnceLock::new();
    D.get_or_init(Default::default)
}

/// The texture of an image file, when it is ready (the first request starts
/// decoding it in a background thread).
fn picture(ctx: &egui::Context, file: &std::path::Path) -> Option<egui::TextureHandle> {
    let mut pics = pictures().lock().ok()?;
    for (path, px) in decoded().lock().ok()?.drain(..) {
        let pic = match px {
            Some(px) => {
                let img = egui::ColorImage::from_rgba_unmultiplied([px.width() as usize, px.height() as usize], px.as_raw());
                Picture::Ready(ctx.load_texture(path.to_string_lossy(), img, egui::TextureOptions::LINEAR))
            }
            None => Picture::Missing,
        };
        pics.insert(path, pic);
    }
    match pics.get(file) {
        Some(Picture::Ready(t)) => Some(t.clone()),
        Some(_) => None,
        None => {
            pics.insert(file.to_path_buf(), Picture::Loading);
            let (file, ctx) = (file.to_path_buf(), ctx.clone());
            std::thread::spawn(move || {
                let px = draftwork_plot::images::load(&file);
                if let Ok(mut d) = decoded().lock() {
                    d.push((file, px));
                }
                ctx.request_repaint();
            });
            None
        }
    }
}

/// Display list entries of some entities, converted in parallel (chunks kept in
/// drawing order).
fn build_parallel(doc: &Document, ents: &[&Entity], tol: f64) -> Vec<Cached> {
    if ents.len() < 512 {
        return build_entries(doc, ents, tol);
    }
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16);
    let chunk = ents.len().div_ceil(threads).max(256);
    let parts: Vec<Vec<Cached>> = std::thread::scope(|s| {
        let handles: Vec<_> = ents.chunks(chunk).map(|part| s.spawn(move || build_entries(doc, part, tol))).collect();
        handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    parts.into_iter().flatten().collect()
}

/// Display list entries of some entities.
fn build_entries(doc: &Document, ents: &[&Entity], tol: f64) -> Vec<Cached> {
    let mut out = Vec::with_capacity(ents.len());
    let mut items = Vec::new();
    for e in ents {
        items.clear();
        doc.draw_items(e, tol, &mut items);
        if items.is_empty() {
            continue;
        }
        let meshes = items
            .iter()
            .map(|it| match &it.prim {
                Prim::Fill { loops } => Some(draftwork_geom::triangulate::triangulate(loops)),
                _ => None,
            })
            .collect();
        out.push(Cached { id: e.id, items: std::mem::take(&mut items), meshes, bbox: doc.bbox_of(e.id) });
    }
    out
}

/// Drawing parameters.
#[derive(Clone, Copy)]
pub struct Style {
    pub lineweight: bool,
    pub pdmode: i32,
    pub pdsize: f64,
    pub light_bg: bool,
    /// Color used for WIPEOUT masks (the background).
    pub mask: Color32,
}

pub struct Raster<'a> {
    pub painter: &'a Painter,
    pub view: &'a View,
    pub style: Style,
    vb: BBox,
}

/// Screen width of a line in points (lineweight display on: 96 dpi, as AutoCAD).
pub fn stroke_width(style: &Style, item: &DrawItem) -> f32 {
    if style.lineweight && item.lineweight_mm > 0.25 {
        (item.lineweight_mm * 3.78).clamp(1.0, 12.0) as f32
    } else {
        1.0
    }
}

pub fn color32(c: Rgb, light_bg: bool) -> Color32 {
    // As in AutoCAD: color 7 (white/black) adapts to the background.
    if light_bg && c == Rgb::WHITE {
        Color32::BLACK
    } else if !light_bg && c == Rgb::BLACK {
        Color32::WHITE
    } else {
        Color32::from_rgb(c.0, c.1, c.2)
    }
}

impl<'a> Raster<'a> {
    pub fn new(painter: &'a Painter, view: &'a View, style: Style) -> Self {
        let vb = view.world_bbox();
        Self { painter, view, style, vb }
    }

    fn stroke_width(&self, item: &DrawItem) -> f32 {
        stroke_width(&self.style, item)
    }

    /// Draws the items the GPU scene leaves to egui (points, infinite lines) for
    /// the entities in view.
    pub fn draw_overlay(&self, cache: &RenderCache, items: &[(u32, u32)]) {
        for &(e, i) in items {
            let c = &cache.entries[e as usize];
            let it = &c.items[i as usize];
            if matches!(it.prim, Prim::Infinite { .. }) || c.bbox.is_empty() || c.bbox.intersects(&self.vb) {
                self.item(it, None, 0.0);
            }
        }
    }

    /// Draws the raster images of the cache that are in view (below the GPU scene),
    /// except those of the entities in `skip` (sorted).
    pub fn draw_images(&self, cache: &RenderCache, skip: &[EntityId]) {
        for &(e, i) in &cache.images {
            let c = &cache.entries[e as usize];
            if skip.binary_search(&c.id).is_ok() {
                continue;
            }
            if c.bbox.is_empty() || c.bbox.intersects(&self.vb) {
                self.item(&c.items[i as usize], None, 0.0);
            }
        }
    }

    /// A raster image mapped on its corners, clipped to its boundary.
    fn image(&self, im: &draftwork_core::render::ImagePrim) {
        let Some(tex) = im.file.as_ref().and_then(|f| picture(self.painter.ctx(), f)) else { return };
        let [c0, c1, _, c3] = im.corners;
        let (u, v) = (c1 - c0, c3 - c0);
        let det = u.cross(v);
        if det.abs() < 1e-18 {
            return;
        }
        // Texture coordinates of a point: (a, 1 - b) for p = c0 + a u + b v.
        let uv = |p: Point2| {
            let d = p - c0;
            egui::pos2((d.cross(v) / det) as f32, (1.0 - u.cross(d) / det) as f32)
        };
        let tint = Color32::from_white_alpha((255.0 * (1.0 - im.fade.min(100) as f32 / 100.0)) as u8);
        let mut mesh = Mesh::with_texture(tex.id());
        match &im.clip {
            Some(clip) if clip.len() >= 3 => {
                let (verts, tris) = draftwork_geom::triangulate::triangulate(std::slice::from_ref(clip));
                for p in &verts {
                    mesh.vertices.push(egui::epaint::Vertex { pos: self.view.w2s(*p), uv: uv(*p), color: tint });
                }
                for t in tris {
                    mesh.add_triangle(t[0], t[1], t[2]);
                }
            }
            _ => {
                for p in [im.corners[0], im.corners[1], im.corners[2], im.corners[3]] {
                    mesh.vertices.push(egui::epaint::Vertex { pos: self.view.w2s(p), uv: uv(p), color: tint });
                }
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(0, 2, 3);
            }
        }
        self.painter.add(Shape::mesh(mesh));
    }

    /// Draws the whole cache, except the entities in `skip` (sorted).
    pub fn draw_cache(&self, cache: &RenderCache, skip: &[EntityId]) {
        for c in &cache.entries {
            if !c.bbox.is_empty() && !c.bbox.intersects(&self.vb) && !c.items.iter().any(|i| matches!(i.prim, Prim::Infinite { .. })) {
                continue;
            }
            if skip.binary_search(&c.id).is_ok() {
                continue;
            }
            // Level of detail: sub-pixel entities become a dot (or are skipped).
            if !c.bbox.is_empty() && !c.items.iter().any(|i| matches!(i.prim, Prim::Infinite { .. })) {
                let size = c.bbox.width().max(c.bbox.height()) * self.view.scale;
                if size < 0.4 {
                    continue;
                }
                if size < 1.5 {
                    let p = self.view.w2s(c.bbox.center());
                    let col = c.items.first().map(|i| color32(i.color, self.style.light_bg)).unwrap_or(Color32::GRAY);
                    self.painter.rect_filled(egui::Rect::from_center_size(p, egui::vec2(1.0, 1.0)), 0.0, col);
                    continue;
                }
            }
            for (it, mesh) in c.items.iter().zip(&c.meshes) {
                match (&it.prim, mesh) {
                    (Prim::Fill { .. }, Some((v, t))) => self.fill_mesh(v, t, if it.color == draftwork_core::render::MASK_RGB { self.style.mask } else { color32(it.color, self.style.light_bg) }),
                    _ => self.item(it, None, 0.0),
                }
            }
        }
    }

    /// Highlights the given entities (selection or hover); with `all` false the
    /// paths and texts are left out (drawn by the GPU).
    pub fn highlight(&self, cache: &RenderCache, ids: &[EntityId], glow: Color32, extra: f32, all: bool) {
        for id in ids {
            if let Some(&i) = cache.index.get(id) {
                for it in &cache.entries[i].items {
                    if all || !matches!(it.prim, Prim::Path { .. } | Prim::Text { .. } | Prim::Shx(_)) {
                        self.item(it, Some(glow), extra);
                    }
                }
            }
        }
    }

    /// Draws temporary entities (command previews).
    pub fn draw_entities(&self, doc: &Document, ents: &[Entity], tint: Option<Color32>) {
        let mut items = Vec::new();
        for e in ents {
            items.clear();
            doc.draw_items(e, self.view.px(0.3), &mut items);
            for it in &items {
                self.item(it, tint, 0.0);
            }
        }
    }

    fn pts(&self, pts: &[Point2]) -> Vec<Pos2> {
        pts.iter().map(|p| self.view.w2s(*p)).collect()
    }

    fn item(&self, it: &DrawItem, over: Option<Color32>, extra: f32) {
        let color = over.unwrap_or_else(|| if it.color == draftwork_core::render::MASK_RGB { self.style.mask } else { color32(it.color, self.style.light_bg) });
        let w = self.stroke_width(it) + extra;
        match &it.prim {
            Prim::Path { pts, closed, width } => {
                let wpx = (*width * self.view.scale) as f32;
                let stroke_w = if wpx > w { wpx } else { w };
                self.path(pts, *closed, it.pattern.as_deref().map(|v| v.as_slice()), Stroke::new(stroke_w, color));
            }
            Prim::Fill { loops } => {
                if over.is_some() {
                    for l in loops {
                        self.path(l, true, None, Stroke::new(w, color));
                    }
                } else {
                    let (v, t) = draftwork_geom::triangulate::triangulate(loops);
                    self.fill_mesh(&v, &t, color);
                }
            }
            Prim::Text { anchor, angle, height, h_frac, v_pos, fit_width, text, font, .. } => {
                let family = theme::family_for(font.as_deref());
                self.text(*anchor, *angle, *height, *h_frac, *v_pos, *fit_width, text, color, over.is_some(), family);
            }
            Prim::Shx(t) => {
                for pts in t.paths() {
                    self.path(&pts, false, None, Stroke::new(w, color));
                }
            }
            // The highlight is the frame (a path).
            Prim::Image(im) => {
                if over.is_none() {
                    self.image(im);
                }
            }
            Prim::Dot { pos } => self.point(*pos, color),
            Prim::Infinite { base, dir, ray } => {
                let vb = self.vb;
                let reach = vb.width().max(vb.height()) * 2.0 + base.distance(vb.center());
                let a = if *ray { *base } else { *base - *dir * reach };
                let b = *base + *dir * reach;
                self.path(&[a, b], false, it.pattern.as_deref().map(|v| v.as_slice()), Stroke::new(w, color));
            }
        }
    }

    fn path(&self, pts: &[Point2], closed: bool, pattern: Option<&[f64]>, stroke: Stroke) {
        if pts.len() < 2 {
            return;
        }
        if let Some(pat) = pattern {
            let len: f64 = pat.iter().map(|v| v.abs()).sum();
            // As in AutoCAD: patterns that are too dense are shown as continuous.
            if len * self.view.scale >= 4.0 && len * self.view.scale < 1e6 {
                for dash in dash_polyline(pts, pat, closed) {
                    if dash.len() == 2 && dash[0] == dash[1] {
                        let p = self.view.w2s(dash[0]);
                        self.painter.circle_filled(p, (stroke.width * 0.6).max(0.8), stroke.color);
                    } else {
                        self.painter.add(Shape::line(self.pts(&dash), stroke));
                    }
                }
                return;
            }
        }
        let mut s = self.pts(pts);
        if closed {
            s.push(s[0]);
        }
        // Remove consecutive points that coincide on screen (less tessellation work).
        s.dedup_by(|a, b| (a.x - b.x).abs() < 0.25 && (a.y - b.y).abs() < 0.25);
        if s.len() < 2 {
            let p = s[0];
            self.painter.rect_filled(egui::Rect::from_center_size(p, egui::vec2(1.0, 1.0)), 0.0, stroke.color);
            return;
        }
        self.painter.add(Shape::Path(PathShape {
            points: s,
            closed: false,
            fill: Color32::TRANSPARENT,
            stroke: PathStroke::new(stroke.width, stroke.color),
        }));
    }

    /// Draws a precomputed fill triangulation.
    fn fill_mesh(&self, verts: &[Point2], tris: &[[u32; 3]], color: Color32) {
        if tris.is_empty() {
            return;
        }
        let mut mesh = Mesh::default();
        for p in verts {
            mesh.colored_vertex(self.view.w2s(*p), color);
        }
        for t in tris {
            mesh.add_triangle(t[0], t[1], t[2]);
        }
        self.painter.add(Shape::mesh(mesh));
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &self,
        anchor: Point2,
        angle: f64,
        height: f64,
        h_frac: f64,
        v_pos: TextVPos,
        fit_width: Option<f64>,
        text: &str,
        color: Color32,
        highlight: bool,
        family: egui::FontFamily,
    ) {
        let h_px = height * self.view.scale;
        if h_px < 1.5 || text.is_empty() {
            if h_px >= 0.3 && !text.is_empty() {
                // Text too small: placeholder line as AutoCAD does.
                let len = text.chars().count() as f64 * height * 0.7;
                let dir = Vec2::from_angle(angle);
                self.path(&[anchor, anchor + dir * len], false, None, Stroke::new(1.0, color.gamma_multiply(0.5)));
            }
            return;
        }
        if h_px > 4000.0 {
            return;
        }
        // AutoCAD height = capital letter height ≈ 0.7 em.
        let mut font_px = (h_px / 0.72) as f32;
        let mut galley = self.painter.layout_no_wrap(text.to_string(), FontId::new(font_px, family.clone()), color);
        if let Some(fw) = fit_width {
            let target = (fw * self.view.scale) as f32;
            if galley.size().x > 0.0 {
                font_px *= target / galley.size().x;
                galley = self.painter.layout_no_wrap(text.to_string(), FontId::new(font_px, family.clone()), color);
            }
        }
        let wpx = galley.size().x as f64;
        let h_world = height;
        let up = Vec2::from_angle(angle).perp();
        let dir = Vec2::from_angle(angle);
        let baseline = match v_pos {
            TextVPos::Baseline => anchor,
            TextVPos::Bottom => anchor + up * (h_world * 0.3),
            TextVPos::Middle => anchor - up * (h_world / 2.0),
            TextVPos::Top => anchor - up * h_world,
        };
        let origin = baseline - dir * (h_frac * wpx / self.view.scale);
        // Top-left corner of the galley: ~0.8 em above the baseline.
        let ascent_world = font_px as f64 * 0.80 / self.view.scale;
        let top_left = self.view.w2s(origin + up * ascent_world);
        let shape = TextShape::new(top_left, galley, color).with_angle(-angle as f32);
        if highlight {
            let c = [origin, origin + dir * (wpx / self.view.scale), origin + dir * (wpx / self.view.scale) + up * h_world, origin + up * h_world];
            self.path(&c, true, None, Stroke::new(2.0, color));
        } else {
            self.painter.add(Shape::Text(shape));
        }
    }

    fn point(&self, pos: Point2, color: Color32) {
        let p = self.view.w2s(pos);
        let size = if self.style.pdsize > 0.0 {
            (self.style.pdsize * self.view.scale) as f32
        } else if self.style.pdsize < 0.0 {
            self.view.rect.height() * (-self.style.pdsize as f32) / 100.0
        } else {
            self.view.rect.height() * 0.05
        };
        crate::pointstyle::paint(&self.painter, p, size, self.style.pdmode, color);
    }
}

