// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Geometric operations on single entities (blocks are not resolved here).

use crate::entity::*;
use draftwork_geom::{
    Affine2, BBox, Curve, Point2, Vec2, arc_segments, bulge_to_arc, ccw_sweep, normalize_angle,
    spline,
};
use std::f64::consts::{PI, TAU};

/// Kind of object snap point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SnapKind {
    Endpoint,
    Midpoint,
    Center,
    Node,
    Quadrant,
    Intersection,
    Insertion,
    Perpendicular,
    Tangent,
    Nearest,
    Grid,
}

/// Average character width / height ratio used to estimate text extents.
pub const TEXT_CHAR_WIDTH: f64 = 0.72;
/// Default MTEXT line spacing (5/3 of the height, as AutoCAD).
pub const MTEXT_LINE_FACTOR: f64 = 5.0 / 3.0;

/// Points of a polyline with tessellated arcs.
pub fn polyline_points(pl: &Polyline, tol: f64) -> Vec<Point2> {
    let mut out = Vec::with_capacity(pl.vertices.len() * 2);
    if pl.vertices.is_empty() {
        return out;
    }
    out.push(pl.vertices[0].pos);
    for i in 0..pl.segment_count() {
        let (a, b) = pl.segment(i);
        match bulge_to_arc(a.pos, b.pos, a.bulge) {
            Some((c, r, start, sweep)) => {
                let pts = draftwork_geom::tessellate_sweep(c, r, start, sweep, tol);
                out.extend_from_slice(&pts[1..]);
            }
            None => out.push(b.pos),
        }
    }
    out
}

/// Elementary curves making up a polyline.
pub fn polyline_curves(pl: &Polyline) -> Vec<Curve> {
    (0..pl.segment_count())
        .filter_map(|i| {
            let (a, b) = pl.segment(i);
            match bulge_to_arc(a.pos, b.pos, a.bulge) {
                Some((center, radius, start, sweep)) => {
                    let (s, e) = if sweep > 0.0 { (start, start + sweep) } else { (start + sweep, start) };
                    Some(Curve::Arc {
                        center,
                        radius,
                        start: normalize_angle(s),
                        end: normalize_angle(e),
                    })
                }
                None if a.pos.distance(b.pos) > 0.0 => Some(Curve::Segment { a: a.pos, b: b.pos }),
                None => None,
            }
        })
        .collect()
}

/// Points of an ellipse (or elliptical arc).
/// The outline of a closed curve entity as a polygon (clipping boundaries of
/// viewports): polylines, circles, ellipses and splines.
pub fn closed_outline(kind: &EntityKind, tol: f64) -> Option<Vec<Point2>> {
    let mut pts = match kind {
        EntityKind::Polyline(p) => polyline_points(p, tol),
        EntityKind::Circle(c) => draftwork_geom::tessellate_arc(c.center, c.radius, 0.0, TAU, tol),
        EntityKind::Ellipse(e) => ellipse_points(e, tol),
        EntityKind::Spline(s) => spline_points(s),
        _ => return None,
    };
    while pts.len() > 3 && pts.first().zip(pts.last()).is_some_and(|(a, b)| a.approx_eq(*b, 1e-9)) {
        pts.pop();
    }
    (pts.len() >= 3).then_some(pts)
}

pub fn ellipse_points(e: &Ellipse, tol: f64) -> Vec<Point2> {
    let sweep = if e.is_full() { TAU } else { ccw_sweep(e.start_param, e.end_param) };
    let n = arc_segments(e.major_axis.length(), sweep, tol).max(8);
    (0..=n).map(|i| e.point_at(e.start_param + sweep * i as f64 / n as f64)).collect()
}

/// Points of a spline (NURBS when defined, otherwise through the fit points).
pub fn spline_points(s: &Spline) -> Vec<Point2> {
    let n = s.control_points.len();
    if n > s.degree && s.knots.len() >= n + s.degree + 1 {
        let segs = (n * 12).clamp(16, 4000);
        spline::tessellate_nurbs(s.degree, &s.control_points, &s.weights, &s.knots, segs)
    } else if s.fit_points.len() >= 2 {
        spline::catmull_rom(&s.fit_points, 12)
    } else {
        s.control_points.clone()
    }
}

pub(crate) fn points_to_segments(pts: &[Point2]) -> Vec<Curve> {
    pts.windows(2)
        .filter(|w| w[0] != w[1])
        .map(|w| Curve::Segment { a: w[0], b: w[1] })
        .collect()
}

/// Computed TEXT layout: left baseline origin, direction, estimated width.
#[derive(Clone, Copy, Debug)]
pub struct TextFrame {
    pub origin: Point2,
    pub angle: f64,
    pub width: f64,
    pub height: f64,
}

impl TextFrame {
    /// Four corners of the frame (bottom-left, bottom-right, top-right, top-left).
    pub fn corners(&self) -> [Point2; 4] {
        let dx = Vec2::from_angle(self.angle);
        let dy = dx.perp();
        let o = self.origin;
        [o, o + dx * self.width, o + dx * self.width + dy * self.height, o + dy * self.height]
    }
}

/// Frame of a TEXT with the width estimated from the number of characters.
pub fn text_frame(t: &Text) -> TextFrame {
    text_frame_sized(t, None)
}

/// Frame of a TEXT; `natural` is the measured width of the text at its height and
/// width factor (fonts with known glyphs), otherwise it is estimated.
pub fn text_frame_sized(t: &Text, natural: Option<f64>) -> TextFrame {
    let chars = t.value.chars().count().max(1) as f64;
    let estimate = chars * t.height * TEXT_CHAR_WIDTH * t.width_factor.max(0.01);
    let natural = natural.filter(|w| *w > 1e-12);
    let mut width = natural.unwrap_or(estimate);
    let mut angle = t.rotation;
    let anchor = t.anchor();
    let mut height = t.height;
    if matches!(t.h_align, HAlign::Aligned | HAlign::Fit) {
        if let Some(p2) = t.align_point {
            width = t.insert.distance(p2);
            angle = t.insert.angle_to(p2);
            if t.h_align == HAlign::Aligned {
                // The height changes with the width (aspect ratio kept).
                height = match natural {
                    Some(n) => t.height * width / n,
                    None => width / (chars * TEXT_CHAR_WIDTH),
                };
            }
            return TextFrame { origin: t.insert, angle, width, height };
        }
    }
    let ox = match t.h_align {
        HAlign::Left | HAlign::Aligned | HAlign::Fit => 0.0,
        HAlign::Center | HAlign::Middle => -width / 2.0,
        HAlign::Right => -width,
    };
    let oy = if t.h_align == HAlign::Middle {
        -height / 2.0
    } else {
        match t.v_align {
            VAlign::Baseline => 0.0,
            VAlign::Bottom => height * 0.3,
            VAlign::Middle => -height / 2.0,
            VAlign::Top => -height,
        }
    };
    let dx = Vec2::from_angle(angle);
    let origin = anchor + dx * ox + dx.perp() * oy;
    TextFrame { origin, angle, width, height }
}

/// Frame of an MTEXT with the line widths estimated from the number of characters.
pub fn mtext_frame(m: &MText) -> TextFrame {
    mtext_frame_sized(m, None)
}

/// Frame of an MTEXT; `longest` is the measured width of its longest line (fonts
/// with known glyphs), otherwise it is estimated.
pub fn mtext_frame_sized(m: &MText, longest: Option<f64>) -> TextFrame {
    let lines = m.plain_lines();
    let n = lines.len().max(1) as f64;
    let est = match longest.filter(|w| *w > 1e-12) {
        Some(w) => w,
        None => lines.iter().map(|l| l.chars().count()).max().unwrap_or(1).max(1) as f64 * m.height * TEXT_CHAR_WIDTH,
    };
    let width = if m.width > 0.0 { m.width.min(est.max(m.height)) } else { est };
    let height = m.height + (n - 1.0) * m.height * MTEXT_LINE_FACTOR * m.line_spacing;
    let a = m.attachment.clamp(1, 9) - 1;
    let ox = match a % 3 {
        0 => 0.0,
        1 => -width / 2.0,
        _ => -width,
    };
    let oy = match a / 3 {
        0 => -height,
        1 => -height / 2.0,
        _ => 0.0,
    };
    let dx = Vec2::from_angle(m.rotation);
    TextFrame { origin: m.insert + dx * ox + dx.perp() * oy, angle: m.rotation, width, height }
}

/// Converts the direction vector into a "readable" angle after mirroring (MIRRTEXT=0).
fn readable_angle(t: &Affine2, angle: f64) -> f64 {
    let d = t.apply_vec(Vec2::from_angle(angle));
    let mut a = d.angle();
    if t.is_mirroring() && d.x < -1e-9 {
        a += PI;
    }
    normalize_angle(a)
}

impl EntityKind {
    /// Applies an affine transform. Non-conformal transforms turn
    /// circles/arcs into ellipses.
    pub fn transform(&mut self, t: &Affine2) {
        let s = t.scale_factor();
        let mirror = t.is_mirroring();
        match self {
            EntityKind::Line(l) => {
                l.start = t.apply(l.start);
                l.end = t.apply(l.end);
            }
            EntityKind::Circle(c) => {
                if t.is_conformal(1e-9) {
                    c.center = t.apply(c.center);
                    c.radius *= s;
                } else {
                    let e = Ellipse {
                        center: c.center,
                        major_axis: Vec2::new(c.radius, 0.0),
                        ratio: 1.0,
                        start_param: 0.0,
                        end_param: TAU,
                    };
                    *self = EntityKind::Ellipse(e);
                    self.transform(t);
                }
            }
            EntityKind::Arc(a) => {
                if t.is_conformal(1e-9) {
                    let sp = t.apply(a.start_point());
                    let ep = t.apply(a.end_point());
                    a.center = t.apply(a.center);
                    a.radius *= s;
                    let sa = normalize_angle((sp - a.center).angle());
                    let ea = normalize_angle((ep - a.center).angle());
                    if mirror {
                        a.start_angle = ea;
                        a.end_angle = sa;
                    } else {
                        a.start_angle = sa;
                        a.end_angle = ea;
                    }
                } else {
                    let e = Ellipse {
                        center: a.center,
                        major_axis: Vec2::new(a.radius, 0.0),
                        ratio: 1.0,
                        start_param: a.start_angle,
                        end_param: a.end_angle,
                    };
                    *self = EntityKind::Ellipse(e);
                    self.transform(t);
                }
            }
            EntityKind::Ellipse(e) => transform_ellipse(e, t),
            EntityKind::Polyline(pl) => {
                let vertex = |v: &mut crate::entity::PolyVertex| {
                    v.pos = t.apply(v.pos);
                    v.start_width *= s;
                    v.end_width *= s;
                    if mirror {
                        v.bulge = -v.bulge;
                    }
                };
                // The frame goes with the curve (if it still is its curve).
                let framed = pl.frame().is_some();
                pl.vertices.iter_mut().for_each(vertex);
                if framed {
                    let f = std::sync::Arc::make_mut(pl.frame.as_mut().unwrap());
                    f.vertices.iter_mut().for_each(vertex);
                    f.curve.iter_mut().for_each(|p| *p = t.apply(*p));
                } else {
                    pl.frame = None;
                }
            }
            EntityKind::Point(p) => p.pos = t.apply(p.pos),
            EntityKind::Text(tx) | EntityKind::AttDef(crate::entity::AttDef { text: tx, .. }) => {
                tx.insert = t.apply(tx.insert);
                tx.align_point = tx.align_point.map(|p| t.apply(p));
                tx.height *= s;
                tx.rotation = readable_angle(t, tx.rotation);
            }
            EntityKind::MText(m) => {
                m.insert = t.apply(m.insert);
                m.height *= s;
                m.width *= s;
                m.rotation = readable_angle(t, m.rotation);
            }
            EntityKind::Spline(sp) => {
                for p in sp.control_points.iter_mut().chain(sp.fit_points.iter_mut()) {
                    *p = t.apply(*p);
                }
            }
            EntityKind::Insert(ins) => {
                if let Some(m) = &mut ins.mleader {
                    let m = std::sync::Arc::make_mut(m);
                    m.moved = m.moved.then(t);
                }
                ins.insert = t.apply(ins.insert);
                let phi = t.rotation_angle();
                if mirror {
                    ins.rotation = normalize_angle(phi - ins.rotation);
                    ins.scale = Vec2::new(ins.scale.x * s, -ins.scale.y * s);
                } else {
                    ins.rotation = normalize_angle(phi + ins.rotation);
                    ins.scale = ins.scale * s;
                }
                ins.column_spacing *= s;
                ins.row_spacing *= s;
                for a in &mut ins.attributes {
                    let mut k = EntityKind::Text(a.text.clone());
                    k.transform(t);
                    if let EntityKind::Text(tx) = k {
                        a.text = tx;
                    }
                }
            }
            EntityKind::Hatch(h) => {
                for lp in &mut h.loops {
                    for v in &mut lp.vertices {
                        v.pos = t.apply(v.pos);
                        if mirror {
                            v.bulge = -v.bulge;
                        }
                    }
                }
                for pl in &mut h.pattern_lines {
                    pl.base = t.apply(pl.base);
                    pl.offset = t.apply_vec(pl.offset);
                    pl.angle = t.apply_vec(Vec2::from_angle(pl.angle)).angle();
                    for d in &mut pl.dashes {
                        *d *= s;
                    }
                }
                h.angle = normalize_angle(h.angle + t.rotation_angle());
                h.scale *= s;
            }
            EntityKind::Solid(so) => {
                for p in &mut so.points {
                    *p = t.apply(*p);
                }
            }
            EntityKind::Dimension(d) => {
                d.definition_point = t.apply(d.definition_point);
                d.text_mid_point = t.apply(d.text_mid_point);
                d.def_point2 = t.apply(d.def_point2);
                d.def_point3 = t.apply(d.def_point3);
                d.def_point4 = t.apply(d.def_point4);
                d.def_point5 = t.apply(d.def_point5);
                for b in &mut d.breaks {
                    if let DimBreak::Manual(p, q) = b {
                        *p = t.apply(*p);
                        *q = t.apply(*q);
                    }
                }
                // An arc runs counter-clockwise from its first end: mirrored, from the other.
                if d.dim_type == DimensionType::ArcLength && t.determinant() < 0.0 {
                    std::mem::swap(&mut d.def_point2, &mut d.def_point3);
                }
                let turned = |a: f64| t.apply_vec(Vec2::from_angle(a)).angle();
                // A dimension line has no sense: kept in the range of readable texts.
                d.rotation = turned(d.rotation);
                if d.oblique != 0.0 {
                    d.oblique = turned(d.oblique);
                }
                if d.text_rotation != 0.0 {
                    d.text_rotation = turned(d.text_rotation);
                }
                let x = t.apply_vec(Vec2::new(1.0, 0.0));
                if d.dim_type == DimensionType::Ordinate && x.y.abs() > x.x.abs() {
                    d.ordinate_x = !d.ordinate_x;
                }
                if !matches!(d.dim_type, DimensionType::Angular | DimensionType::Angular3Point) {
                    d.measurement *= s;
                }
                d.block_transform = d.block_transform.then(t);
            }
            EntityKind::XLine(x) => {
                x.base = t.apply(x.base);
                x.direction = t.apply_vec(x.direction).normalize();
            }
            EntityKind::Viewport(v) => {
                v.center = t.apply(v.center);
                v.width *= s;
                v.height *= s;
                if let Some(c) = &mut v.clip {
                    c.iter_mut().for_each(|p| *p = t.apply(*p));
                }
            }
            EntityKind::Table(tb) => {
                tb.insert = t.apply(tb.insert);
                tb.rotation = t.apply_vec(Vec2::from_angle(tb.rotation)).angle();
                for h in &mut tb.row_heights {
                    *h *= s;
                }
                for w in &mut tb.col_widths {
                    *w *= s;
                }
                tb.text_height *= s;
            }
            EntityKind::Leader(l) => {
                for p in &mut l.vertices {
                    *p = t.apply(*p);
                }
                l.arrow_size *= s;
                if let Some(m) = &mut l.text {
                    m.insert = t.apply(m.insert);
                    m.height *= s;
                    m.width *= s;
                    m.rotation = readable_angle(t, m.rotation);
                }
            }
            EntityKind::Image(im) => {
                im.insert = t.apply(im.insert);
                im.u = t.apply_vec(im.u);
                im.v = t.apply_vec(im.v);
            }
            EntityKind::Tolerance(tl) => {
                tl.insert = t.apply(tl.insert);
                tl.direction = t.apply_vec(tl.direction).normalize();
            }
            EntityKind::MLine(ml) => {
                ml.scale *= s;
                for v in &mut ml.vertices {
                    v.pos = t.apply(v.pos);
                    v.dir = t.apply_vec(v.dir).normalize();
                    v.miter = t.apply_vec(v.miter).normalize();
                    for p in v.params.iter_mut().chain(v.fills.iter_mut()) {
                        for d in p.iter_mut() {
                            *d *= s;
                        }
                    }
                }
            }
        }
    }

    /// Real geometric curves (for snaps, intersections, TRIM). INSERTs
    /// and texts return no curves: they are handled by the document.
    pub fn curves(&self) -> Vec<Curve> {
        match self {
            EntityKind::Line(l) => vec![Curve::Segment { a: l.start, b: l.end }],
            EntityKind::Circle(c) => vec![Curve::Circle { center: c.center, radius: c.radius }],
            EntityKind::Arc(a) => vec![Curve::Arc {
                center: a.center,
                radius: a.radius,
                start: a.start_angle,
                end: a.end_angle,
            }],
            EntityKind::Ellipse(e) => {
                let tol = e.major_axis.length() * 1e-3;
                points_to_segments(&ellipse_points(e, tol))
            }
            EntityKind::Polyline(pl) => polyline_curves(pl),
            EntityKind::Spline(s) => points_to_segments(&spline_points(s)),
            EntityKind::Solid(s) => {
                let p = s.points;
                points_to_segments(&[p[0], p[1], p[3], p[2], p[0]])
            }
            EntityKind::MLine(ml) => ml.element_paths().iter().flatten().flat_map(|p| points_to_segments(p)).collect(),
            // Sized by the dimension style: see `Document::kind_pick_curves`.
            EntityKind::Tolerance(_) => vec![],
            // The frame of the image (or its clipping boundary).
            EntityKind::Image(im) => {
                let mut b = im.boundary();
                b.push(b[0]);
                points_to_segments(&b)
            }
            EntityKind::XLine(x) => {
                // Very long finite representation, used for intersections.
                let l = 1e7;
                let a = if x.ray { x.base } else { x.base - x.direction * l };
                vec![Curve::Segment { a, b: x.base + x.direction * l }]
            }
            EntityKind::Viewport(v) if v.id <= 1 => vec![],
            EntityKind::Leader(l) => points_to_segments(&l.vertices),
            EntityKind::Table(t) => t.grid_lines().into_iter().map(|[a, b]| Curve::Segment { a, b }).collect(),
            EntityKind::Viewport(v) => {
                let mut c = v.outline();
                c.push(c[0]);
                points_to_segments(&c)
            }
            EntityKind::Point(_)
            | EntityKind::Text(_)
            | EntityKind::AttDef(_)
            | EntityKind::MText(_)
            | EntityKind::Insert(_)
            | EntityKind::Hatch(_)
            | EntityKind::Dimension(_) => vec![],
        }
    }

    /// Curves used for picking (includes text frames and hatch boundaries).
    pub fn pick_curves(&self) -> Vec<Curve> {
        match self {
            EntityKind::Text(t) | EntityKind::AttDef(crate::entity::AttDef { text: t, .. }) => {
                let c = text_frame(t).corners();
                points_to_segments(&[c[0], c[1], c[2], c[3], c[0]])
            }
            EntityKind::MText(m) => {
                let c = mtext_frame(m).corners();
                points_to_segments(&[c[0], c[1], c[2], c[3], c[0]])
            }
            EntityKind::Leader(l) => {
                let mut v = points_to_segments(&l.vertices);
                if let Some(m) = &l.text {
                    let c = mtext_frame(m).corners();
                    v.extend(points_to_segments(&[c[0], c[1], c[2], c[3], c[0]]));
                }
                v
            }
            EntityKind::Hatch(h) => h
                .loops
                .iter()
                .flat_map(|lp| {
                    polyline_curves(&Polyline { vertices: lp.vertices.clone(), closed: true, frame: None })
                })
                .collect(),
            EntityKind::Point(p) => vec![Curve::Segment { a: p.pos, b: p.pos }],
            _ => self.curves(),
        }
    }

    /// Characteristic snap points (intersections, perpendicular and tangent excluded).
    pub fn snap_points(&self) -> Vec<(SnapKind, Point2)> {
        let mut out = Vec::new();
        match self {
            EntityKind::Line(l) => {
                out.push((SnapKind::Endpoint, l.start));
                out.push((SnapKind::Endpoint, l.end));
                out.push((SnapKind::Midpoint, l.start.midpoint(l.end)));
            }
            EntityKind::Circle(c) => {
                out.push((SnapKind::Center, c.center));
                for q in (Curve::Circle { center: c.center, radius: c.radius }).quadrants() {
                    out.push((SnapKind::Quadrant, q));
                }
            }
            EntityKind::Arc(a) => {
                let cv = Curve::Arc {
                    center: a.center,
                    radius: a.radius,
                    start: a.start_angle,
                    end: a.end_angle,
                };
                out.push((SnapKind::Center, a.center));
                out.push((SnapKind::Endpoint, a.start_point()));
                out.push((SnapKind::Endpoint, a.end_point()));
                out.push((SnapKind::Midpoint, cv.midpoint().unwrap()));
                for q in cv.quadrants() {
                    out.push((SnapKind::Quadrant, q));
                }
            }
            EntityKind::Ellipse(e) => {
                out.push((SnapKind::Center, e.center));
                if e.is_full() {
                    for u in [0.0, PI / 2.0, PI, 1.5 * PI] {
                        out.push((SnapKind::Quadrant, e.point_at(u)));
                    }
                } else {
                    out.push((SnapKind::Endpoint, e.point_at(e.start_param)));
                    out.push((SnapKind::Endpoint, e.point_at(e.end_param)));
                }
            }
            EntityKind::Polyline(pl) => {
                for v in &pl.vertices {
                    out.push((SnapKind::Endpoint, v.pos));
                }
                for c in polyline_curves(pl) {
                    if let Some(m) = c.midpoint() {
                        out.push((SnapKind::Midpoint, m));
                    }
                    if let Curve::Arc { center, .. } = c {
                        out.push((SnapKind::Center, center));
                    }
                }
            }
            EntityKind::Point(p) => out.push((SnapKind::Node, p.pos)),
            EntityKind::Text(t) | EntityKind::AttDef(crate::entity::AttDef { text: t, .. }) => {
                out.push((SnapKind::Insertion, t.insert));
                if let Some(a) = t.align_point {
                    out.push((SnapKind::Insertion, a));
                }
            }
            EntityKind::MText(m) => out.push((SnapKind::Insertion, m.insert)),
            EntityKind::Spline(s) => {
                let pts = spline_points(s);
                if let (Some(a), Some(b)) = (pts.first(), pts.last()) {
                    out.push((SnapKind::Endpoint, *a));
                    out.push((SnapKind::Endpoint, *b));
                }
            }
            EntityKind::Insert(i) => out.push((SnapKind::Insertion, i.insert)),
            EntityKind::Solid(s) => {
                for p in s.points {
                    out.push((SnapKind::Endpoint, p));
                }
            }
            EntityKind::Tolerance(t) => out.push((SnapKind::Insertion, t.insert)),
            EntityKind::MLine(ml) => {
                for i in 0..ml.vertices.len() {
                    for e in 0..ml.vertices[i].params.len() {
                        out.push((SnapKind::Endpoint, ml.element_point(i, e)));
                    }
                }
            }
            EntityKind::Image(im) => {
                out.push((SnapKind::Insertion, im.insert));
                for p in im.boundary() {
                    out.push((SnapKind::Endpoint, p));
                }
            }
            EntityKind::Dimension(d) => {
                out.push((SnapKind::Node, d.definition_point));
                out.push((SnapKind::Node, d.def_point2));
                out.push((SnapKind::Node, d.def_point3));
            }
            EntityKind::XLine(x) => out.push((SnapKind::Endpoint, x.base)),
            EntityKind::Viewport(v) if v.id <= 1 => {}
            EntityKind::Viewport(v) => {
                for c in v.outline() {
                    out.push((SnapKind::Endpoint, c));
                }
            }
            EntityKind::Hatch(_) => {}
            EntityKind::Table(t) => {
                for c in t.corners() {
                    out.push((SnapKind::Endpoint, c));
                }
            }
            EntityKind::Leader(l) => {
                for p in &l.vertices {
                    out.push((SnapKind::Endpoint, *p));
                }
                if let Some(m) = &l.text {
                    out.push((SnapKind::Insertion, m.insert));
                }
            }
        }
        out
    }

    /// Local bounding box (for INSERT/DIMENSION only the definition points).
    pub fn local_bbox(&self) -> BBox {
        match self {
            EntityKind::Text(t) | EntityKind::AttDef(crate::entity::AttDef { text: t, .. }) => BBox::from_points(text_frame(t).corners()),
            EntityKind::MText(m) => BBox::from_points(mtext_frame(m).corners()),
            EntityKind::Point(p) => BBox::new(p.pos, p.pos),
            EntityKind::Insert(i) => BBox::new(i.insert, i.insert),
            EntityKind::Tolerance(t) => BBox::new(t.insert, t.insert),
            EntityKind::Dimension(d) => BBox::from_points([
                d.definition_point,
                d.text_mid_point,
                d.def_point2,
                d.def_point3,
            ]),
            EntityKind::XLine(x) => BBox::new(x.base, x.base),
            _ => {
                let mut b = BBox::EMPTY;
                for c in self.pick_curves() {
                    b = b.union(&c.bbox());
                }
                b
            }
        }
    }
}

fn transform_ellipse(e: &mut Ellipse, t: &Affine2) {
    let major = t.apply_vec(e.major_axis);
    let minor = t.apply_vec(e.minor_axis());
    e.center = t.apply(e.center);
    if t.is_conformal(1e-9) {
        e.major_axis = major;
        if t.is_mirroring() && !e.is_full() {
            let (s, en) = (e.start_param, e.end_param);
            e.start_param = normalize_angle(-en);
            e.end_param = normalize_angle(-s);
        }
        return;
    }
    // General case: the curve c + M cos u + N sin u is still an ellipse; find the principal
    // axes through the angle u0 that makes M' and N' orthogonal.
    let m = major;
    let n = minor;
    let u0 = 0.5 * (2.0 * m.dot(n)).atan2(m.length_sq() - n.length_sq());
    let a = m * u0.cos() + n * u0.sin();
    let b = n * u0.cos() - m * u0.sin();
    let (axis, other, shift) =
        if a.length() >= b.length() { (a, b, u0) } else { (b, -a, u0 + PI / 2.0) };
    let ratio = if axis.length() > 0.0 { other.length() / axis.length() } else { 1.0 };
    let flip = axis.cross(other) < 0.0;
    e.major_axis = axis;
    e.ratio = ratio.min(1.0);
    if !e.is_full() {
        let conv = |u: f64| if flip { normalize_angle(-(u - shift)) } else { normalize_angle(u - shift) };
        let (s, en) = (conv(e.start_param), conv(e.end_param));
        if flip {
            e.start_param = en;
            e.end_param = s;
        } else {
            e.start_param = s;
            e.end_param = en;
        }
    }
}

/// Area and perimeter of a ring of points (closed).
pub fn ring_area(pts: &[Point2]) -> (f64, f64) {
    let (mut a, mut p) = (0.0, 0.0);
    for i in 0..pts.len() {
        let (u, v) = (pts[i], pts[(i + 1) % pts.len()]);
        a += u.x * v.y - v.x * u.y;
        p += u.distance(v);
    }
    (a.abs() / 2.0, p)
}

/// Area and length of an object (an open one is closed by a straight segment for the
/// area, as AutoCAD does; its length is that of the object).
pub fn object_area(k: &EntityKind) -> Option<(f64, f64)> {
    match k {
        EntityKind::Circle(c) => Some((PI * c.radius * c.radius, TAU * c.radius)),
        EntityKind::Polyline(p) if p.vertices.len() >= 2 => {
            // Shoelace of the vertices plus the circular segments of the arcs.
            let pos: Vec<Point2> = p.vertices.iter().map(|v| v.pos).collect();
            let mut twice = 0.0;
            for i in 0..pos.len() {
                let (u, v) = (pos[i], pos[(i + 1) % pos.len()]);
                twice += u.x * v.y - v.x * u.y;
            }
            let (mut area, mut len) = (twice / 2.0, 0.0);
            for i in 0..p.segment_count() {
                let (u, v) = p.segment(i);
                let chord = u.pos.distance(v.pos);
                if u.bulge.abs() < 1e-12 {
                    len += chord;
                } else {
                    let sweep = 4.0 * u.bulge.atan();
                    let r = chord / (2.0 * (sweep / 2.0).sin().abs());
                    len += r * sweep.abs();
                    area += r * r * (sweep - sweep.sin()) / 2.0;
                }
            }
            Some((area.abs(), len))
        }
        EntityKind::Ellipse(e) if e.is_full() => {
            let a = e.major_axis.length();
            let pts = ellipse_points(e, a * 1e-6);
            Some((PI * a * a * e.ratio, pts.windows(2).map(|w| w[0].distance(w[1])).sum()))
        }
        EntityKind::Spline(s) => {
            let pts = spline_points(s);
            (pts.len() >= 3).then(|| (ring_area(&pts).0, pts.windows(2).map(|w| w[0].distance(w[1])).sum()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirrored_arc_keeps_shape() {
        let mut k = EntityKind::Arc(Arc {
            center: Point2::new(0.0, 0.0),
            radius: 1.0,
            start_angle: 0.0,
            end_angle: PI / 2.0,
        });
        k.transform(&Affine2::mirror(Point2::ZERO, Point2::new(0.0, 1.0)));
        if let EntityKind::Arc(a) = k {
            assert!(a.start_point().approx_eq(Point2::new(0.0, 1.0), 1e-9));
            assert!(a.end_point().approx_eq(Point2::new(-1.0, 0.0), 1e-9));
        } else {
            panic!()
        }
    }

    #[test]
    fn nonuniform_circle_becomes_ellipse() {
        let mut k = EntityKind::Circle(Circle { center: Point2::ZERO, radius: 1.0 });
        k.transform(&Affine2::scale(2.0, 1.0));
        match k {
            EntityKind::Ellipse(e) => {
                assert!((e.major_axis.length() - 2.0).abs() < 1e-9);
                assert!((e.ratio - 0.5).abs() < 1e-9);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn polyline_bulge_curves() {
        let pl = Polyline {
            vertices: vec![
                PolyVertex::with_bulge(Point2::new(0.0, 0.0), 1.0),
                PolyVertex::new(Point2::new(2.0, 0.0)),
            ],
            closed: false,
            frame: None,
        };
        let c = polyline_curves(&pl);
        assert_eq!(c.len(), 1);
        assert!(matches!(c[0], Curve::Arc { .. }));
        let bb = c[0].bbox();
        assert!((bb.min.y + 1.0).abs() < 1e-9);
    }
}
