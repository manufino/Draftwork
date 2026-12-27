// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! GUI-independent *display list* generation.
//!
//! Every entity is converted into simple primitives in world coordinates
//! (polylines, filled areas, texts, points) with color, linetype and lineweight
//! already resolved (ByLayer/ByBlock, layer 0 inside blocks, etc.).

use crate::color::{Color, Rgb};
use crate::document::Document;
use crate::entity::*;
use crate::geometry::{MTEXT_LINE_FACTOR, ellipse_points, polyline_points, spline_points};
use crate::style::{Layer, LineWeight};
use draftwork_geom::{Affine2, Point2, Vec2, tessellate_arc};
use std::f64::consts::TAU;
use std::sync::Arc as Shared;

/// Pattern name marking a WIPEOUT mask (solid fill drawn with the background color).
pub const WIPEOUT_PATTERN: &str = "_WIPEOUT";
/// Sentinel color of mask fills: renderers replace it with the background.
pub const MASK_RGB: Rgb = Rgb(1, 2, 3);

/// Vertical position of the text with respect to its anchor point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextVPos {
    Baseline,
    Bottom,
    Middle,
    Top,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    /// Polyline (width in drawing units; 0 = thin line).
    Path { pts: Vec<Point2>, closed: bool, width: f64 },
    /// Filled area (rings with the even-odd rule).
    Fill { loops: Vec<Vec<Point2>> },
    /// Text line. `h_frac` = fraction of the width to shift to the left (0, 0.5, 1).
    Text {
        anchor: Point2,
        angle: f64,
        height: f64,
        width_factor: f64,
        h_frac: f64,
        v_pos: TextVPos,
        /// When present the text must fit this width (Aligned/Fit).
        fit_width: Option<f64>,
        text: String,
        /// TrueType font file of the text style (e.g. "arial.ttf"); `None` = default font.
        font: Option<Shared<str>>,
        /// Obliquing angle (radians, from the vertical, positive leaning forward).
        oblique: f64,
    },
    /// Text line of an SHX font: the renderers draw the strokes of its glyphs
    /// ([`ShxText::paths`], or each glyph once on the GPU with [`ShxText::chars`]).
    Shx(Shared<ShxText>),
    /// Raster image (drawn below the other primitives by the screen renderer).
    Image(Shared<ImagePrim>),
    Dot { pos: Point2 },
    /// Infinite line or ray: clipped to the view by the renderer.
    Infinite { base: Point2, dir: Vec2, ray: bool },
}

/// A raster image placed in the drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct ImagePrim {
    /// The image file found on disk (`None`: missing, only the frame is drawn).
    pub file: Option<std::path::PathBuf>,
    /// Corners of the whole image: lower-left, lower-right, upper-right, upper-left
    /// (the image is drawn mapped on them).
    pub corners: [Point2; 4],
    /// Visible part when clipped.
    pub clip: Option<Vec<Point2>>,
    /// Fade 0..100 (blend towards the background).
    pub fade: u8,
}

/// A text line with an SHX font, placed as a [`Prim::Text`].
#[derive(Clone, Debug)]
pub struct ShxText {
    pub font: Shared<crate::shx::ShxFont>,
    pub anchor: Point2,
    pub angle: f64,
    pub height: f64,
    pub width_factor: f64,
    pub h_frac: f64,
    pub v_pos: TextVPos,
    pub fit_width: Option<f64>,
    pub text: String,
    /// Obliquing angle (radians).
    pub oblique: f64,
}

impl PartialEq for ShxText {
    fn eq(&self, o: &Self) -> bool {
        Shared::ptr_eq(&self.font, &o.font)
            && self.anchor == o.anchor
            && self.angle == o.angle
            && self.height == o.height
            && self.width_factor == o.width_factor
            && self.h_frac == o.h_frac
            && self.v_pos == o.v_pos
            && self.fit_width == o.fit_width
            && self.text == o.text
            && self.oblique == o.oblique
    }
}

impl ShxText {
    /// The glyphs of the text with the affine map from font units to the drawing
    /// (a point `p` of a glyph is at `origin + ax * p.x + ay * p.y`). Same placement
    /// rules as the PDF writer: horizontal fraction, vertical position, fit width.
    pub fn chars(&self, mut f: impl FnMut(&crate::shx::Glyph, Point2, Vec2, Vec2)) {
        let wf = self.width_factor.max(0.01);
        let s = self.height / self.font.above;
        self.font.with_glyphs(&self.text, |glyphs| {
            let advance = |g: &Option<&crate::shx::Glyph>| match g {
                Some(g) => g.advance * s * wf,
                None => self.height * 0.6 * wf,
            };
            let w: f64 = glyphs.iter().map(advance).sum();
            let (sx, w) = match self.fit_width {
                Some(fw) if w > 1e-12 => (fw / w, fw),
                _ => (1.0, w),
            };
            let dir = Vec2::from_angle(self.angle);
            let up = dir.perp();
            let base = match self.v_pos {
                TextVPos::Baseline => self.anchor,
                TextVPos::Bottom => self.anchor + up * (self.height * 0.3),
                TextVPos::Middle => self.anchor - up * (self.height / 2.0),
                TextVPos::Top => self.anchor - up * self.height,
            };
            let mut origin = base - dir * (self.h_frac * w);
            let (ax, ay) = (dir * (s * wf * sx), (up + dir * self.oblique.tan()) * s);
            for g in glyphs {
                if let Some(g) = g {
                    f(g, origin, ax, ay);
                }
                origin += dir * (advance(g) * sx);
            }
        })
    }

    /// The strokes of the text in drawing coordinates.
    pub fn paths(&self) -> Vec<Vec<Point2>> {
        let mut out = vec![];
        self.chars(|g, o, ax, ay| {
            for st in &g.strokes {
                out.push(st.iter().map(|p| o + ax * p.x + ay * p.y).collect());
            }
        });
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DrawItem {
    pub color: Rgb,
    /// Linetype pattern already scaled (None = continuous).
    pub pattern: Option<Shared<Vec<f64>>>,
    pub lineweight_mm: f64,
    pub prim: Prim,
}

/// Inheritance context for entities nested in blocks.
#[derive(Clone)]
struct Inherit<'a> {
    xf: Affine2,
    layer: Option<&'a Layer>,
    color: Rgb,
    linetype: Option<String>,
    lineweight: LineWeight,
    ltscale: f64,
    depth: u32,
}

const MAX_DEPTH: u32 = 16;
const MAX_HATCH_LINES: usize = 20_000;

impl Document {
    /// TrueType font file of a text style (lower case), if any.
    pub(crate) fn ttf_of(&self, style: &str) -> Option<Shared<str>> {
        let st = self.text_styles.get(style).or_else(|| self.text_styles.get("Standard"))?;
        let f = st.font.trim().to_lowercase();
        let f = f.rsplit(['\\', '/']).next().unwrap_or(&f).to_string();
        (f.ends_with(".ttf") || f.ends_with(".ttc") || f.ends_with(".otf")).then(|| Shared::from(f.as_str()))
    }

    /// SHX font of a text style, when the style uses one that can be loaded.
    pub(crate) fn shx_of(&self, style: &str) -> Option<std::sync::Arc<crate::shx::ShxFont>> {
        let st = self.text_styles.get(style).or_else(|| self.text_styles.get("Standard"))?;
        crate::shx::font(&st.font)
    }

    /// The file of an image as AutoCAD finds it: the stored path, the path relative
    /// to the drawing folder, or the file name in the drawing folder.
    pub fn image_file(&self, path: &str) -> Option<std::path::PathBuf> {
        let stored = std::path::PathBuf::from(path.trim().replace('\\', std::path::MAIN_SEPARATOR_STR));
        if stored.is_absolute() && stored.is_file() {
            return Some(stored);
        }
        let dir = self.file_path.as_ref().and_then(|f| f.parent())?;
        let rel = dir.join(&stored);
        if rel.is_file() {
            return Some(rel);
        }
        let by_name = dir.join(stored.file_name()?);
        by_name.is_file().then_some(by_name)
    }

    /// Generates the draw primitives of a model space entity.
    pub fn draw_items(&self, e: &Entity, tol: f64, out: &mut Vec<DrawItem>) {
        let ctx = Inherit {
            xf: Affine2::IDENTITY,
            layer: None,
            color: Rgb::WHITE,
            linetype: None,
            lineweight: LineWeight::Default,
            ltscale: 1.0,
            depth: 0,
        };
        if self.hidden_by_refedit(e.id) {
            return;
        }
        let first = out.len();
        self.draw_inner(e, tol, &ctx, out);
        // What is not part of the block edited in place is dimmed.
        if self.outside_refedit(e.id) {
            for item in &mut out[first..] {
                if item.color != MASK_RGB {
                    let Rgb(r, g, b) = item.color;
                    let dim = |v: u8| (v as u16 * 2 / 5 + 128 * 3 / 5) as u8;
                    item.color = Rgb(dim(r), dim(g), dim(b));
                }
            }
        }
    }

    fn draw_inner<'a>(&'a self, e: &Entity, tol: f64, ctx: &Inherit<'a>, out: &mut Vec<DrawItem>) {
        // Inside blocks, entities on layer 0 take the layer of the insert.
        let layer = if ctx.depth > 0 && e.layer == "0" {
            ctx.layer.unwrap_or_else(|| self.layer_or_default(&e.layer))
        } else {
            self.layer_or_default(&e.layer)
        };
        if !layer.is_visible() || e.invisible {
            return;
        }
        let color = match e.color {
            Color::ByLayer => layer.color.rgb(),
            Color::ByBlock => if ctx.depth > 0 { ctx.color } else { Rgb::WHITE },
            c => c.rgb(),
        };
        let lt_name = if e.linetype.eq_ignore_ascii_case("ByLayer") {
            Some(layer.linetype.clone())
        } else if e.linetype.eq_ignore_ascii_case("ByBlock") {
            ctx.linetype.clone()
        } else {
            Some(e.linetype.clone())
        };
        let lineweight = match e.lineweight {
            LineWeight::ByLayer => layer.lineweight,
            LineWeight::ByBlock => ctx.lineweight,
            w => w,
        };
        let ltscale = ctx.ltscale * e.linetype_scale;
        let pattern = lt_name.as_deref().and_then(|n| self.linetypes.get(n)).and_then(|lt| {
            if lt.is_continuous() {
                None
            } else {
                let s = self.header.ltscale * ltscale;
                Some(Shared::new(lt.pattern.iter().map(|v| v * s).collect::<Vec<_>>()))
            }
        });

        // Entity in world coordinates.
        let kind = if ctx.depth == 0 {
            std::borrow::Cow::Borrowed(&e.kind)
        } else {
            let mut k = e.kind.clone();
            k.transform(&ctx.xf);
            std::borrow::Cow::Owned(k)
        };

        let mut push = |prim: Prim, pattern: Option<Shared<Vec<f64>>>| {
            out.push(DrawItem { color, pattern, lineweight_mm: lineweight.mm(), prim });
        };

        match kind.as_ref() {
            EntityKind::Line(l) => {
                push(Prim::Path { pts: vec![l.start, l.end], closed: false, width: 0.0 }, pattern)
            }
            EntityKind::Circle(c) => push(
                Prim::Path {
                    pts: tessellate_arc(c.center, c.radius, 0.0, TAU, tol),
                    closed: true,
                    width: 0.0,
                },
                pattern,
            ),
            EntityKind::Arc(a) => push(
                Prim::Path {
                    pts: tessellate_arc(a.center, a.radius, a.start_angle, a.end_angle, tol),
                    closed: false,
                    width: 0.0,
                },
                pattern,
            ),
            EntityKind::Ellipse(el) => push(
                Prim::Path { pts: ellipse_points(el, tol), closed: el.is_full(), width: 0.0 },
                pattern,
            ),
            EntityKind::Polyline(pl) => {
                let width = pl.vertices.first().map(|v| v.start_width.max(v.end_width)).unwrap_or(0.0);
                let mut pts = polyline_points(pl, tol);
                if pl.closed && pts.len() > 1 && pts.first() == pts.last() {
                    pts.pop();
                }
                push(Prim::Path { pts, closed: pl.closed, width }, pattern)
            }
            EntityKind::Spline(s) => {
                push(Prim::Path { pts: spline_points(s), closed: s.closed, width: 0.0 }, pattern)
            }
            EntityKind::Point(p) => push(Prim::Dot { pos: p.pos }, None),
            EntityKind::Solid(s) => {
                let p = s.points;
                push(Prim::Fill { loops: vec![vec![p[0], p[1], p[3], p[2]]] }, None)
            }
            EntityKind::Tolerance(t) => {
                drop(push);
                let st = self.dim_styles.get(&t.style).cloned().unwrap_or_else(|| self.current_dim_style());
                let c = |c: &Color| match c {
                    Color::ByLayer | Color::ByBlock => color,
                    c => c.rgb(),
                };
                let (line_c, text_c) = (c(&st.line_color), c(&st.text_color));
                let lay = self.tolerance_layout(t);
                for l in lay.lines {
                    out.push(DrawItem { color: line_c, pattern: None, lineweight_mm: lineweight.mm(), prim: Prim::Path { pts: l.to_vec(), closed: false, width: 0.0 } });
                }
                for p in lay.texts {
                    out.push(DrawItem { color: text_c, pattern: None, lineweight_mm: lineweight.mm(), prim: p });
                }
            }
            EntityKind::MLine(ml) => {
                drop(push);
                let item = |prim: Prim, color: Rgb, pattern: Option<Shared<Vec<f64>>>| DrawItem { color, pattern, lineweight_mm: lineweight.mm(), prim };
                let el_color = |c: &Color| match c {
                    Color::ByLayer | Color::ByBlock => color,
                    c => c.rgb(),
                };
                let paths = ml.element_paths();
                let ends = ml.outer_elements();
                let last = ml.vertices.len().saturating_sub(1);
                // Fill between the outer lines, below them.
                if ml.style.flags & 1 != 0
                    && let Some((a, b)) = ends
                    && ml.vertices.len() > 1
                {
                    let mut ring: Vec<Point2> = (0..=last).map(|i| ml.element_point(i, a)).collect();
                    ring.extend((0..=last).rev().map(|i| ml.element_point(i, b)));
                    out.push(item(Prim::Fill { loops: vec![ring] }, el_color(&ml.style.fill), None));
                }
                for (e, pieces) in paths.into_iter().enumerate() {
                    let el = ml.style.elements.get(e);
                    let c = el.map_or(color, |x| el_color(&x.color));
                    let lt = el.map(|x| x.linetype.as_str()).unwrap_or("BYLAYER");
                    let pat = if lt.eq_ignore_ascii_case("BYLAYER") || lt.eq_ignore_ascii_case("BYBLOCK") {
                        pattern.clone()
                    } else {
                        self.linetypes.get(lt).filter(|l| !l.is_continuous()).map(|l| {
                            let s = self.header.ltscale * ltscale;
                            Shared::new(l.pattern.iter().map(|v| v * s).collect::<Vec<_>>())
                        })
                    };
                    for p in pieces {
                        out.push(item(Prim::Path { pts: p, closed: false, width: 0.0 }, c, pat.clone()));
                    }
                }
                // Ends and joints.
                if let Some((a, b)) = ends.filter(|_| ml.vertices.len() > 1) {
                    let f = ml.style.flags;
                    let mut lines: Vec<Vec<Point2>> = vec![];
                    if f & 2 != 0 {
                        let inner = if ml.closed { 0..=last } else { 1..=last.saturating_sub(1) };
                        for i in inner.filter(|i| *i <= last && !(!ml.closed && (*i == 0 || *i == last))) {
                            lines.push(vec![ml.element_point(i, a), ml.element_point(i, b)]);
                        }
                    }
                    if !ml.closed {
                        for (i, line, round, suppressed, outward) in [(0, 16, 64, ml.suppress_start, -1.0), (last, 256, 1024, ml.suppress_end, 1.0)] {
                            if suppressed {
                                continue;
                            }
                            let (p, q) = (ml.element_point(i, a), ml.element_point(i, b));
                            if f & line != 0 {
                                lines.push(vec![p, q]);
                            }
                            if f & round != 0 {
                                // Half circle from one outer line to the other, outwards.
                                let c = p.midpoint(q);
                                let r = p.distance(c);
                                let out_dir = ml.vertices[i].dir * outward;
                                let a0 = (p - c).angle();
                                let sweep = if (p - c).cross(out_dir) > 0.0 { std::f64::consts::PI } else { -std::f64::consts::PI };
                                let n = 24;
                                lines.push((0..=n).map(|k| c + Vec2::from_angle(a0 + sweep * k as f64 / n as f64) * r).collect());
                            }
                        }
                    }
                    for l in lines {
                        out.push(item(Prim::Path { pts: l, closed: false, width: 0.0 }, color, None));
                    }
                }
            }
            EntityKind::Image(im) => {
                let clip = im.clipped().then(|| im.boundary());
                push(Prim::Image(Shared::new(ImagePrim { file: self.image_file(&im.path), corners: im.corners(), clip, fade: im.fade })), None);
                // The frame (AutoCAD IMAGEFRAME 1: shown and plotted).
                push(Prim::Path { pts: im.boundary(), closed: true, width: 0.0 }, None);
            }
            // The overall paper space viewport (id 1) is the sheet itself: not drawn.
            EntityKind::Viewport(v) if v.id <= 1 => {}
            EntityKind::Viewport(v) => push(Prim::Path { pts: v.outline(), closed: true, width: 0.0 }, None),
            EntityKind::XLine(x) => {
                push(Prim::Infinite { base: x.base, dir: x.direction, ray: x.ray }, pattern)
            }
            // Attribute definition: the tag is shown outside blocks; inside an insert
            // only constant attributes are drawn (with their value), the others are
            // replaced by the attributes of the insert.
            EntityKind::AttDef(a) => {
                let t = if ctx.depth == 0 {
                    a.text.clone()
                } else if a.constant && !a.invisible {
                    Text { value: a.default.clone(), ..a.text.clone() }
                } else {
                    return;
                };
                match self.shx_of(&t.style) {
                    Some(f) => {
                        for p in shx_prims(&f, text_prim(&t)) {
                            push(p, None);
                        }
                    }
                    None => push(with_font(text_prim(&t), self.ttf_of(&t.style)), None),
                }
            }
            EntityKind::Text(t) => match self.shx_of(&t.style) {
                Some(f) => {
                    for p in shx_prims(&f, text_prim(t)) {
                        push(p, None);
                    }
                }
                None => push(with_font(text_prim(t), self.ttf_of(&t.style)), None),
            },
            EntityKind::Table(t) => {
                for [a, b] in t.grid_lines() {
                    push(Prim::Path { pts: vec![a, b], closed: false, width: 0.0 }, None);
                }
                let shx = self.shx_of("Standard");
                for (center, text) in t.cell_texts() {
                    let p = Prim::Text {
                        anchor: center,
                        angle: t.rotation,
                        height: t.text_height,
                        width_factor: 1.0,
                        h_frac: 0.5,
                        v_pos: TextVPos::Middle,
                        fit_width: None,
                        text,
                        font: None,
                        oblique: 0.0,
                    };
                    match &shx {
                        Some(f) => shx_prims(f, p).into_iter().for_each(|q| push(q, None)),
                        None => push(with_font(p, self.ttf_of("Standard")), None),
                    }
                }
            }
            EntityKind::Leader(l) => {
                if l.vertices.len() >= 2 {
                    push(Prim::Path { pts: l.vertices.clone(), closed: false, width: 0.0 }, pattern.clone());
                    if l.arrow && l.arrow_size > 0.0 {
                        // Closed filled arrowhead at the first vertex.
                        let (tip, next) = (l.vertices[0], l.vertices[1]);
                        let d = (tip - next).normalize();
                        let n = d.perp();
                        let base = tip - d * l.arrow_size;
                        let tri = vec![tip, base + n * (l.arrow_size / 6.0), base - n * (l.arrow_size / 6.0)];
                        push(Prim::Fill { loops: vec![tri] }, None);
                    }
                }
                if let Some(m) = &l.text {
                    for (p, _) in self.mtext_prims(m) {
                        push(p, None);
                    }
                }
            }
            EntityKind::MText(m) => {
                drop(push);
                if let Some(bg) = &m.background {
                    let c = self.mtext_frame(m).corners();
                    let mid = c[0].midpoint(c[2]);
                    // The margin of AutoCAD: a part of the text height, around it.
                    let pad = m.height * (bg.scale - 1.0).max(0.0);
                    let (u, v) = (Point2::from_angle(m.rotation), Point2::from_angle(m.rotation).perp());
                    let quad: Vec<Point2> = c
                        .iter()
                        .map(|p| {
                            let d = *p - mid;
                            *p + u * (pad * d.dot(u).signum()) + v * (pad * d.dot(v).signum())
                        })
                        .collect();
                    let rgb = match bg.color {
                        Some(Color::Aci(i)) => crate::color::aci_to_rgb(i),
                        Some(Color::True(rgb)) => rgb,
                        _ => MASK_RGB,
                    };
                    out.push(DrawItem { color: rgb, pattern: None, lineweight_mm: 0.0, prim: Prim::Fill { loops: vec![quad] } });
                }
                for (prim, c) in self.mtext_prims(m) {
                    // Colors of the formatting: by block is that of the text.
                    let color = match c {
                        None | Some(Color::ByBlock) => color,
                        Some(Color::ByLayer) => layer.color.rgb(),
                        Some(c) => c.rgb(),
                    };
                    out.push(DrawItem { color, pattern: None, lineweight_mm: lineweight.mm(), prim });
                }
            }
            EntityKind::Hatch(h) => {
                let loops: Vec<Vec<Point2>> = h
                    .loops
                    .iter()
                    .map(|lp| {
                        let mut pts = polyline_points(
                            &Polyline { vertices: lp.vertices.clone(), closed: true, frame: None },
                            tol,
                        );
                        if pts.len() > 1 && pts.first() == pts.last() {
                            pts.pop();
                        }
                        pts
                    })
                    .filter(|l| l.len() >= 3)
                    .collect();
                if h.pattern == WIPEOUT_PATTERN {
                    out.push(DrawItem { color: MASK_RGB, pattern: None, lineweight_mm: 0.0, prim: Prim::Fill { loops } });
                } else if let Some(g) = &h.gradient {
                    for (tri, rgb) in gradient_pieces(&loops, g) {
                        out.push(DrawItem { color: rgb, pattern: None, lineweight_mm: 0.0, prim: Prim::Fill { loops: vec![tri] } });
                    }
                } else if h.solid {
                    push(Prim::Fill { loops }, None);
                } else {
                    for seg in hatch_pattern_segments(&loops, &h.effective_pattern(), tol) {
                        push(Prim::Path { pts: seg, closed: false, width: 0.0 }, None);
                    }
                }
            }
            EntityKind::Insert(ins) => {
                drop(push);
                if ctx.depth >= MAX_DEPTH {
                    return;
                }
                let Some(block) = self.block(&ins.block) else { return };
                let child_ctx_base = Inherit {
                    xf: Affine2::IDENTITY,
                    layer: Some(layer),
                    color,
                    linetype: lt_name.clone(),
                    lineweight,
                    ltscale,
                    depth: ctx.depth + 1,
                };
                for r in 0..ins.rows.max(1) {
                    for c in 0..ins.columns.max(1) {
                        // The original (untransformed) INSERT defines the local matrix.
                        let local = match &e.kind {
                            EntityKind::Insert(orig) => orig.transform(block.base, c, r),
                            _ => continue,
                        };
                        let child = Inherit { xf: local.then(&ctx.xf), ..child_ctx_base.clone() };
                        for be in &block.entities {
                            self.draw_inner(be, tol, &child, out);
                        }
                    }
                }
                for a in &ins.attributes {
                    if let Some(p) = a.props.as_ref().filter(|_| !a.invisible && !a.hidden) {
                        // Already in place: only what it inherits from the insert.
                        let t = p.entity(EntityKind::Text(a.text.clone()));
                        self.draw_inner(&t, tol, &child_ctx_base, out);
                    } else if !a.invisible && !a.hidden {
                        out.push(DrawItem {
                            color,
                            pattern: None,
                            lineweight_mm: lineweight.mm(),
                            prim: text_prim(&a.text),
                        });
                    }
                }
            }
            EntityKind::Dimension(d) => {
                drop(push);
                if ctx.depth >= MAX_DEPTH {
                    return;
                }
                if let Some(block) = self.block(&d.block) {
                    let orig_xf = match &e.kind {
                        EntityKind::Dimension(o) => o.block_transform,
                        _ => Affine2::IDENTITY,
                    };
                    let child = Inherit {
                        xf: orig_xf.then(&ctx.xf),
                        layer: Some(layer),
                        color,
                        linetype: lt_name.clone(),
                        lineweight,
                        ltscale,
                        depth: ctx.depth + 1,
                    };
                    for be in &block.entities {
                        self.draw_inner(be, tol, &child, out);
                    }
                }
            }
        }
    }
}

/// Sets the TrueType font of a text primitive.
fn with_font(p: Prim, f: Option<Shared<str>>) -> Prim {
    match p {
        Prim::Text { anchor, angle, height, width_factor, h_frac, v_pos, fit_width, text, oblique, .. } => {
            Prim::Text { anchor, angle, height, width_factor, h_frac, v_pos, fit_width, text, font: f, oblique }
        }
        p => p,
    }
}

/// A text primitive drawn with an SHX font.
fn shx_prims(font: &Shared<crate::shx::ShxFont>, p: Prim) -> Vec<Prim> {
    let Prim::Text { anchor, angle, height, width_factor, h_frac, v_pos, fit_width, text, oblique, .. } = p else { return vec![p] };
    vec![Prim::Shx(Shared::new(ShxText { font: font.clone(), anchor, angle, height, width_factor, h_frac, v_pos, fit_width, text, oblique }))]
}

fn text_prim(t: &Text) -> Prim {
    let fit = matches!(t.h_align, HAlign::Aligned | HAlign::Fit) && t.align_point.is_some();
    if fit {
        let p2 = t.align_point.unwrap();
        return Prim::Text {
            anchor: t.insert,
            angle: t.insert.angle_to(p2),
            height: t.height,
            width_factor: t.width_factor,
            h_frac: 0.0,
            v_pos: TextVPos::Baseline,
            fit_width: Some(t.insert.distance(p2)),
            text: crate::text::decode_percent_codes(&t.value),
            font: None,
            oblique: t.oblique,
        };
    }
    let h_frac = match t.h_align {
        HAlign::Center | HAlign::Middle => 0.5,
        HAlign::Right => 1.0,
        _ => 0.0,
    };
    let v_pos = if t.h_align == HAlign::Middle {
        TextVPos::Middle
    } else {
        match t.v_align {
            VAlign::Baseline => TextVPos::Baseline,
            VAlign::Bottom => TextVPos::Bottom,
            VAlign::Middle => TextVPos::Middle,
            VAlign::Top => TextVPos::Top,
        }
    };
    Prim::Text {
        anchor: t.anchor(),
        angle: t.rotation,
        height: t.height,
        width_factor: t.width_factor,
        h_frac,
        v_pos,
        fit_width: None,
        text: crate::text::decode_percent_codes(&t.value),
        font: None,
        oblique: t.oblique,
    }
}

impl Document {
    /// Primitives of a multiline text with their fonts and the colors of its
    /// formatting: laid out with it, or line by line.
    fn mtext_prims(&self, m: &MText) -> Vec<(Prim, Option<Color>)> {
        let style_shx = self.shx_of(&m.style);
        let style_ttf = self.ttf_of(&m.style);
        let Some(l) = self.mtext_layout(m) else {
            // Width and obliquing of the style, as AutoCAD.
            let (wf, ob) = self.mtext_style_look(&m.style);
            return mtext_prims(m)
                .into_iter()
                .map(|p| match p {
                    Prim::Text { width_factor: _, oblique: _, anchor, angle, height, h_frac, v_pos, fit_width, text, font } => {
                        Prim::Text { anchor, angle, height, width_factor: wf, h_frac, v_pos, fit_width, text, font, oblique: ob }
                    }
                    p => p,
                })
                .flat_map(|p| match &style_shx {
                    Some(f) => shx_prims(f, p),
                    None => vec![with_font(p, style_ttf.clone())],
                })
                .map(|p| (p, None))
                .collect();
        };
        let mut out = vec![];
        for piece in &l.pieces {
            let t = &piece.text;
            let p = Prim::Text {
                anchor: t.insert,
                angle: t.rotation,
                height: t.height,
                width_factor: t.width_factor,
                h_frac: piece.h_frac,
                v_pos: TextVPos::Baseline,
                fit_width: None,
                text: crate::text::decode_percent_codes(&t.value),
                font: None,
                oblique: t.oblique,
            };
            let prims = match (&piece.font, &style_shx) {
                (crate::mtext::Font::Shx(f), _) | (crate::mtext::Font::Style, Some(f)) => shx_prims(f, p),
                (crate::mtext::Font::Ttf(f), _) => vec![with_font(p, Some(f.clone()))],
                (crate::mtext::Font::Style, None) => vec![with_font(p, style_ttf.clone())],
            };
            out.extend(prims.into_iter().map(|p| (p, piece.color)));
        }
        out.extend(l.lines.iter().chain(&l.rules).map(|(b, c)| (Prim::Path { pts: b.to_vec(), closed: false, width: 0.0 }, *c)));
        out
    }
}

fn mtext_prims(m: &MText) -> Vec<Prim> {
    let lines = m.plain_lines();
    let n = lines.len().max(1) as f64;
    let step = m.height * MTEXT_LINE_FACTOR * m.line_spacing;
    let total = m.height + (n - 1.0) * step;
    let a = m.attachment.clamp(1, 9) - 1;
    let dx = Vec2::from_angle(m.rotation);
    let up = dx.perp();
    let top_offset = match a / 3 {
        0 => 0.0,
        1 => total / 2.0,
        _ => total,
    };
    let h_frac = match a % 3 {
        0 => 0.0,
        1 => 0.5,
        _ => 1.0,
    };
    lines
        .into_iter()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .map(|(i, text)| {
            let baseline = top_offset - m.height - i as f64 * step;
            Prim::Text {
                anchor: m.insert + up * baseline,
                angle: m.rotation,
                height: m.height,
                width_factor: 1.0,
                h_frac,
                v_pos: TextVPos::Baseline,
                fit_width: None,
                text,
                font: None,
                oblique: 0.0,
            }
        })
        .collect()
}

/// Splits a polyline according to a dash pattern (lengths in world units).
/// Dots (length 0) become degenerate segments `[p, p]`.
pub fn dash_polyline(pts: &[Point2], pattern: &[f64], closed: bool) -> Vec<Vec<Point2>> {
    let total: f64 = pattern.iter().map(|v| v.abs()).sum();
    if pattern.is_empty() || total <= 0.0 || pts.len() < 2 {
        return vec![pts.to_vec()];
    }
    let mut path: Vec<Point2> = pts.to_vec();
    if closed {
        path.push(pts[0]);
    }
    let mut out: Vec<Vec<Point2>> = Vec::new();
    let mut idx = 0usize; // current pattern element
    let mut remaining = pattern[0].abs(); // remaining length of the current element
    let mut current: Vec<Point2> = Vec::new();
    let draw = |i: usize| pattern[i] >= 0.0;
    if pattern[0] == 0.0 {
        out.push(vec![path[0], path[0]]);
    }
    for w in path.windows(2) {
        let (a, b) = (w[0], w[1]);
        let seg_len = a.distance(b);
        if seg_len == 0.0 {
            continue;
        }
        let dir = (b - a) / seg_len;
        let mut pos = 0.0;
        if draw(idx) && pattern[idx] > 0.0 && current.is_empty() {
            current.push(a);
        }
        while seg_len - pos > remaining {
            pos += remaining;
            let p = a + dir * pos;
            if draw(idx) && pattern[idx] > 0.0 {
                current.push(p);
                out.push(std::mem::take(&mut current));
            }
            idx = (idx + 1) % pattern.len();
            remaining = pattern[idx].abs();
            if pattern[idx] == 0.0 {
                out.push(vec![p, p]);
            } else if draw(idx) {
                current.push(p);
            }
            if out.len() > 200_000 {
                return vec![pts.to_vec()];
            }
        }
        remaining -= seg_len - pos;
        if draw(idx) && pattern[idx] > 0.0 {
            current.push(b);
        }
    }
    if current.len() >= 2 {
        out.push(current);
    }
    out
}

/// Generates the segments of a pattern hatch inside the boundaries (even-odd rule).
pub fn hatch_pattern_segments(
    loops: &[Vec<Point2>],
    families: &[PatternLine],
    tol: f64,
) -> Vec<Vec<Point2>> {
    let mut out = Vec::new();
    for fam in families {
        let rot = Affine2::rotation(-fam.angle);
        let back = Affine2::rotation(fam.angle);
        let rloops: Vec<Vec<Point2>> =
            loops.iter().map(|l| l.iter().map(|p| rot.apply(*p)).collect()).collect();
        let base = rot.apply(fam.base);
        let off = rot.apply_vec(fam.offset);
        if off.y.abs() < tol.max(1e-12) * 0.5 {
            continue;
        }
        let (mut ymin, mut ymax) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in rloops.iter().flatten() {
            ymin = ymin.min(p.y);
            ymax = ymax.max(p.y);
        }
        if !ymin.is_finite() {
            continue;
        }
        let k0 = ((ymin - base.y) / off.y).floor() as i64;
        let k1 = ((ymax - base.y) / off.y).ceil() as i64;
        let (k0, k1) = (k0.min(k1), k0.max(k1));
        if (k1 - k0) as usize > MAX_HATCH_LINES {
            continue;
        }
        let pat_len: f64 = fam.dashes.iter().map(|v| v.abs()).sum();
        let mut xs: Vec<f64> = Vec::new();
        for k in k0..=k1 {
            let y = base.y + k as f64 * off.y;
            let x0 = base.x + k as f64 * off.x;
            xs.clear();
            for lp in &rloops {
                let n = lp.len();
                for i in 0..n {
                    let a = lp[i];
                    let b = lp[(i + 1) % n];
                    if (a.y <= y && b.y > y) || (b.y <= y && a.y > y) {
                        xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                    }
                }
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            for pair in xs.chunks_exact(2) {
                let (xa, xb) = (pair[0], pair[1]);
                if pat_len <= 0.0 {
                    out.push(vec![back.apply(Point2::new(xa, y)), back.apply(Point2::new(xb, y))]);
                } else {
                    // Align the pattern phase with the line origin.
                    let phase = (xa - x0).rem_euclid(pat_len);
                    let mut x = xa - phase;
                    let mut i = 0usize;
                    let mut guard = 0;
                    while x < xb && guard < 100_000 {
                        let d = fam.dashes[i % fam.dashes.len()];
                        let len = d.abs();
                        if d >= 0.0 {
                            let s = x.max(xa);
                            let e = (x + len).min(xb);
                            if e >= s && (d == 0.0 || e > s) {
                                out.push(vec![
                                    back.apply(Point2::new(s, y)),
                                    back.apply(Point2::new(e, y)),
                                ]);
                            }
                        }
                        x += len;
                        i += 1;
                        guard += 1;
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashes_split_line() {
        let pts = [Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)];
        let d = dash_polyline(&pts, &[2.0, -1.0], false);
        // 0-2, 3-5, 6-8, 9-10
        assert_eq!(d.len(), 4);
        assert!(d[1][0].approx_eq(Point2::new(3.0, 0.0), 1e-9));
        assert!(d[3][1].approx_eq(Point2::new(10.0, 0.0), 1e-9));
    }

    #[test]
    fn hatch_square() {
        let sq = vec![
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 10.0),
            Point2::new(0.0, 10.0),
        ];
        let fam = PatternLine {
            angle: 0.0,
            base: Point2::ZERO,
            offset: Vec2::new(0.0, 1.0),
            dashes: vec![],
        };
        let segs = hatch_pattern_segments(&[sq], &[fam], 0.01);
        assert!(segs.len() >= 9 && segs.len() <= 11);
    }
}

/// A gradient fill as small triangles, each with its colour: every way of drawing (screen,
/// GPU, PDF, printers) knows how to fill them.
fn gradient_pieces(loops: &[Vec<Point2>], g: &crate::entity::Gradient) -> Vec<(Vec<Point2>, Rgb)> {
    let (pts, tris) = draftwork_geom::triangulate::triangulate(loops);
    if tris.is_empty() {
        return vec![];
    }
    // The frame of the gradient: along its angle, and across.
    let (along, across) = (draftwork_geom::Vec2::from_angle(g.angle), draftwork_geom::Vec2::from_angle(g.angle + std::f64::consts::FRAC_PI_2));
    let (mut u0, mut u1, mut v0, mut v1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for p in &pts {
        let (u, v) = (p.dot(along), p.dot(across));
        (u0, u1, v0, v1) = (u0.min(u), u1.max(u), v0.min(v), v1.max(v));
    }
    let (du, dv) = ((u1 - u0).max(1e-12), (v1 - v0).max(1e-12));
    // Pieces small enough for the colour to look smooth.
    let size = du.max(dv) / 48.0;
    let mut out = vec![];
    let mut stack: Vec<[Point2; 3]> = tris.iter().map(|t| [pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]]).collect();
    while let Some([a, b, c]) = stack.pop() {
        let (ab, bc, ca) = (a.distance(b), b.distance(c), c.distance(a));
        let longest = ab.max(bc).max(ca);
        if longest > size && out.len() + stack.len() < 60_000 {
            // Halved across its longest side.
            if longest == ab {
                let m = a.midpoint(b);
                stack.push([a, m, c]);
                stack.push([m, b, c]);
            } else if longest == bc {
                let m = b.midpoint(c);
                stack.push([a, b, m]);
                stack.push([a, m, c]);
            } else {
                let m = c.midpoint(a);
                stack.push([a, b, m]);
                stack.push([m, b, c]);
            }
            continue;
        }
        let m = Point2::new((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
        let t = g.amount((m.dot(along) - u0) / du, (m.dot(across) - v0) / dv);
        out.push((vec![a, b, c], g.color_at(t)));
    }
    out
}

