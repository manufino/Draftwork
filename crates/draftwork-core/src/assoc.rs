// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Associative dimensions: definition points tied to points of other objects of the
//! model space, followed when the objects change (DXF: DIMASSOC objects).

use crate::document::Document;
use crate::entity::{Arc, DimBreak, Dimension, DimensionType, Entity, EntityId, EntityKind};
use crate::history::Change;
use draftwork_geom::{Affine2, BBox, Point2, Vec2, arc_midpoint, bulge_to_arc, normalize_angle};
use std::borrow::Cow;
use std::collections::HashMap;

/// What a definition point follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointRef {
    Start,
    End,
    Mid,
    Center,
    Quadrant,
    Node,
    Insert,
    /// A point on a curve, at its parameter (perpendicular and tangent points too).
    Near,
    /// Where the object meets `DimRef::other`.
    Intersection,
    /// The same, also on the extensions of the lines.
    Apparent,
}

impl PointRef {
    /// The object snap number of a DIMASSOC (code 72).
    pub fn code(self) -> i64 {
        match self {
            PointRef::Start => 13,
            PointRef::End => 1,
            PointRef::Mid => 2,
            PointRef::Center => 3,
            PointRef::Node => 4,
            PointRef::Quadrant => 5,
            PointRef::Insert => 7,
            PointRef::Intersection => 6,
            PointRef::Near => 10,
            PointRef::Apparent => 11,
        }
    }

    pub fn from_code(c: i64) -> Option<Self> {
        use PointRef::*;
        // Perpendicular and tangent: the point of the curve they were found on.
        if c == 8 || c == 9 {
            return Some(Near);
        }
        [Start, End, Mid, Center, Node, Quadrant, Insert, Near, Intersection, Apparent].into_iter().find(|k| k.code() == c)
    }
}

/// A definition point tied to an object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DimRef {
    /// Place among the points of the dimension, as in a DIMASSOC: 0 and 1 the ends of a
    /// linear dimension or the rays of an angle, 2 its vertex; 1 the circle of a radius
    /// or diameter and the feature of an ordinate.
    pub slot: u8,
    pub id: EntityId,
    /// The second object of an intersection.
    pub other: Option<EntityId>,
    pub kind: PointRef,
    /// Segment of a polyline, from 1 (0 for other objects).
    pub segment: u32,
    /// Parameter on the curve (the angle of a quadrant).
    pub param: f64,
    /// An object inside the blocks of the insert `id`, not the insert itself.
    pub inner: Option<BlockPath>,
    /// The same for `other`.
    pub other_inner: Option<BlockPath>,
    /// A dimension of a layout tied to objects of the model: the viewport of the layout
    /// they are seen through (`id` and `other` are objects of the model).
    pub viewport: Option<EntityId>,
}

/// Where an object inside the blocks of an insert is: its place among the objects of
/// the block of the insert and, when it is in a nested insert, among those of the
/// blocks inside, from the outermost (as the inserts a DIMASSOC names before it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockPath {
    len: u8,
    index: [u32; 4],
}

impl BlockPath {
    /// The deepest an object is followed.
    pub const MAX: usize = 4;

    pub fn new(indices: &[u32]) -> Option<Self> {
        if indices.is_empty() || indices.len() > Self::MAX {
            return None;
        }
        let mut index = [0; 4];
        index[..indices.len()].copy_from_slice(indices);
        Some(Self { len: indices.len() as u8, index })
    }

    pub fn indices(&self) -> &[u32] {
        &self.index[..self.len as usize]
    }
}

/// The points of an object a dimension can follow.
fn candidates(k: &EntityKind) -> Vec<(PointRef, u32, f64, Point2)> {
    use PointRef::*;
    let quads = |c: Point2, r: f64| (0..4).map(move |i| i as f64 * std::f64::consts::FRAC_PI_2).map(move |a| (Quadrant, 0, a, c.polar(a, r)));
    match k {
        EntityKind::Line(l) => vec![(Start, 0, 0.0, l.start), (End, 0, 1.0, l.end), (Mid, 0, 0.5, l.start.midpoint(l.end))],
        EntityKind::Arc(a) => {
            let on = |t: f64| normalize_angle(t - a.start_angle) <= normalize_angle(a.end_angle - a.start_angle);
            let mut v = vec![
                (Start, 0, a.start_angle, a.start_point()),
                (End, 0, a.end_angle, a.end_point()),
                (Mid, 0, 0.0, arc_midpoint(a.center, a.radius, a.start_angle, a.end_angle)),
                (Center, 0, 0.0, a.center),
            ];
            v.extend(quads(a.center, a.radius).filter(|q| on(q.2)));
            v
        }
        EntityKind::Circle(c) => std::iter::once((Center, 0, 0.0, c.center)).chain(quads(c.center, c.radius)).collect(),
        EntityKind::Ellipse(e) => vec![(Center, 0, 0.0, e.center)],
        EntityKind::Polyline(p) => {
            let mut v = vec![];
            for i in 0..p.segment_count() {
                let (a, b) = p.segment(i);
                let n = i as u32 + 1;
                if i == 0 {
                    v.push((Start, n, 0.0, a.pos));
                }
                if i + 1 < p.segment_count() || !p.closed {
                    v.push((End, n, 1.0, b.pos));
                }
                let mid = match bulge_to_arc(a.pos, b.pos, a.bulge) {
                    Some((c, r, start, sweep)) => c.polar(start + sweep / 2.0, r),
                    None => a.pos.midpoint(b.pos),
                };
                v.push((Mid, n, 0.5, mid));
            }
            v.extend(arcs(k).into_iter().map(|a| (Center, a.segment, 0.0, a.center)));
            v
        }
        EntityKind::Point(p) => vec![(Node, 0, 0.0, p.pos)],
        EntityKind::Insert(i) => vec![(Insert, 0, 0.0, i.insert)],
        _ => vec![],
    }
}

/// An arc of an object: an arc, or an arc segment of a polyline.
#[derive(Clone, Copy)]
struct ArcOf {
    /// Segment of the polyline, from 1 (0 for an arc).
    segment: u32,
    center: Point2,
    radius: f64,
    /// Angles of its first and last point, as AutoCAD gives them to its ends.
    start: f64,
    end: f64,
    /// Signed: negative for a clockwise segment.
    sweep: f64,
    from: Point2,
    to: Point2,
}

impl ArcOf {
    /// Whether the angle `t` is on it.
    fn holds(&self, t: f64) -> bool {
        let lo = if self.sweep >= 0.0 { self.start } else { self.start + self.sweep };
        let sweep = self.sweep.abs();
        normalize_angle(t - lo) <= sweep + 1e-9 || normalize_angle(lo - t) <= 1e-9
    }
}

/// The arcs of an object.
fn arcs(k: &EntityKind) -> Vec<ArcOf> {
    match k {
        EntityKind::Arc(a) => vec![ArcOf {
            segment: 0,
            center: a.center,
            radius: a.radius,
            start: a.start_angle,
            end: a.end_angle,
            sweep: normalize_angle(a.end_angle - a.start_angle),
            from: a.start_point(),
            to: a.end_point(),
        }],
        EntityKind::Polyline(p) => (0..p.segment_count())
            .filter_map(|i| {
                let (a, b) = p.segment(i);
                let (center, radius, start, sweep) = bulge_to_arc(a.pos, b.pos, a.bulge)?;
                let start = normalize_angle(start);
                Some(ArcOf { segment: i as u32 + 1, center, radius, start, end: start + sweep, sweep, from: a.pos, to: b.pos })
            })
            .collect(),
        _ => vec![],
    }
}

/// Where a reference is on an object.
fn locate(k: &EntityKind, r: &DimRef) -> Option<Point2> {
    match (k, r.kind) {
        (EntityKind::Polyline(p), PointRef::Start | PointRef::End) => {
            let n = p.vertices.len();
            // The end of an arc segment has the angle of its point.
            let end = match arcs(k).into_iter().find(|a| a.segment == r.segment.max(1)) {
                Some(a) => {
                    let off = |t: f64| normalize_angle(r.param - t).min(normalize_angle(t - r.param));
                    off(a.end) < off(a.start)
                }
                None => r.param > 0.5,
            };
            let v = r.segment.max(1) as usize - 1 + usize::from(r.kind == PointRef::End && end);
            let v = if v == n && p.closed { 0 } else { v };
            p.vertices.get(v).map(|v| v.pos)
        }
        // AutoCAD also writes the start of a line or arc as an end with its parameter.
        (EntityKind::Line(l), PointRef::End) if r.param < 0.5 => Some(l.start),
        (_, PointRef::Near) => on_curve(k, r),
        (EntityKind::Circle(c), PointRef::Quadrant) => Some(c.center.polar(r.param, c.radius)),
        (EntityKind::Arc(a), PointRef::Quadrant) => Some(a.center.polar(r.param, a.radius)),
        (EntityKind::Polyline(_), PointRef::Center) => arcs(k).into_iter().find(|a| a.segment == r.segment).map(|a| a.center),
        _ => candidates(k).into_iter().find(|(kind, seg, _, _)| *kind == r.kind && (*seg == r.segment || *seg == 0)).map(|c| c.3),
    }
}

/// The point of a curve at the parameter of a reference.
fn on_curve(k: &EntityKind, r: &DimRef) -> Option<Point2> {
    match k {
        EntityKind::Line(l) => Some(l.start.lerp(l.end, r.param)),
        EntityKind::Circle(c) => Some(c.center.polar(r.param, c.radius)),
        EntityKind::Arc(a) => Some(a.center.polar(r.param, a.radius)),
        EntityKind::Polyline(p) => {
            let i = r.segment.max(1) as usize - 1;
            if i >= p.segment_count() {
                return None;
            }
            let (a, b) = p.segment(i);
            match bulge_to_arc(a.pos, b.pos, a.bulge) {
                Some((c, radius, ..)) => Some(c.polar(r.param, radius)),
                None => Some(a.pos.lerp(b.pos, r.param)),
            }
        }
        _ => None,
    }
}

/// Points of a dimension that can be tied: (slot, point).
fn slots(d: &Dimension) -> Vec<(u8, Point2)> {
    match d.dim_type {
        DimensionType::Linear | DimensionType::Aligned => vec![(0, d.def_point2), (1, d.def_point3)],
        // The ends of an arc length are on the arc, its center (def_point4) the third.
        DimensionType::Angular3Point | DimensionType::ArcLength => vec![(0, d.def_point2), (1, d.def_point3), (2, d.def_point4)],
        DimensionType::Ordinate => vec![(1, d.def_point2)],
        // The ends of the two lines of an angle.
        DimensionType::Angular => vec![(0, d.def_point2), (1, d.def_point3), (2, d.def_point4), (3, d.definition_point)],
        _ => vec![],
    }
}

/// The straight segments of an object: (segment, start, end).
fn straights(k: &EntityKind) -> Vec<(u32, Point2, Point2)> {
    match k {
        EntityKind::Line(l) => vec![(0, l.start, l.end)],
        EntityKind::Polyline(p) => (0..p.segment_count())
            .filter_map(|i| {
                let (a, b) = p.segment(i);
                (bulge_to_arc(a.pos, b.pos, a.bulge).is_none() && !near(a.pos, b.pos)).then_some((i as u32 + 1, a.pos, b.pos))
            })
            .collect(),
        _ => vec![],
    }
}

/// Center of a radius or diameter dimension.
fn circle_of(d: &Dimension) -> Option<(Point2, f64)> {
    match d.dim_type {
        DimensionType::Radius | DimensionType::JoggedRadius => Some((d.definition_point, d.definition_point.distance(d.def_point2))),
        DimensionType::Diameter => {
            let c = d.definition_point.midpoint(d.def_point2);
            Some((c, c.distance(d.def_point2)))
        }
        _ => None,
    }
}

fn circle(k: &EntityKind) -> Option<(Point2, f64)> {
    match k {
        EntityKind::Circle(c) => Some((c.center, c.radius)),
        EntityKind::Arc(Arc { center, radius, .. }) => Some((*center, *radius)),
        _ => None,
    }
}

fn near(a: Point2, b: Point2) -> bool {
    a.distance(b) <= tolerance(a)
}

fn tolerance(p: Point2) -> f64 {
    1e-9 * (1.0 + p.x.abs().max(p.y.abs()))
}

/// Where `p`, a point in the angle between the lines of `d`, goes in that of `n`: at
/// the same distance from the vertex and the same fraction of the angle.
fn line_angle_moved(d: &Dimension, n: &Dimension, p: Point2) -> Option<Point2> {
    use crate::dimension::{DimGeom, angular_between};
    let (l1, l2) = ([d.def_point2, d.def_point3], [d.def_point4, d.definition_point]);
    let (m1, m2) = ([n.def_point2, n.def_point3], [n.def_point4, n.definition_point]);
    let Some(DimGeom::Angular { vertex, a1, a2, .. }) = angular_between(l1, l2, d.def_point5) else { return None };
    let (v, _, _) = draftwork_geom::intersect::line_line(m1[0], m1[1], m2[0], m2[1])?;
    // Each ray on the same line, the same way along it.
    let ray = |a: f64| -> f64 {
        let on = |l: [Point2; 2], m: [Point2; 2]| {
            let d = (l[1] - l[0]).angle();
            let same = Vec2::from_angle(a).dot(Vec2::from_angle(d)) > 0.0;
            let e = (m[1] - m[0]).angle();
            (Vec2::from_angle(a).cross(Vec2::from_angle(d)).abs() < 1e-9).then_some(if same { e } else { e + std::f64::consts::PI })
        };
        on(l1, m1).or_else(|| on(l2, m2)).unwrap_or(a)
    };
    let (b1, b2) = (ray(a1), ray(a2));
    let sweep = normalize_angle(a2 - a1);
    let f = if sweep > 0.0 { normalize_angle((p - vertex).angle() - a1) / sweep } else { 0.0 };
    // A point outside the angle (the text, moved) keeps its angle from the first ray.
    let t = if f <= 1.0 { b1 + f * normalize_angle(b2 - b1) } else { b1 + normalize_angle((p - vertex).angle() - a1) };
    Some(v.polar(t, p.distance(vertex)))
}

/// The references of a dimension that follow its object through a change of its
/// structure (vertices added, a reversed polyline, a line become a polyline).
fn followed(r: &DimRef, before: &EntityKind, after: &EntityKind) -> Option<DimRef> {
    let same_shape = match (before, after) {
        (EntityKind::Polyline(a), EntityKind::Polyline(b)) => {
            let kept = a.vertices.iter().all(|v| b.vertices.iter().any(|w| near(v.pos, w.pos)));
            let moved = a.vertices.iter().zip(&b.vertices).any(|(v, w)| !near(v.pos, w.pos));
            a.vertices.len() == b.vertices.len() && a.closed == b.closed && !(kept && moved)
        }
        _ => std::mem::discriminant(before) == std::mem::discriminant(after),
    };
    if same_shape {
        return Some(*r);
    }
    // Points that are not of the object alone are lost.
    if r.other.is_some() {
        return None;
    }
    let p = locate(before, r)?;
    // On an arc segment of a polyline: on the same arc, wherever it went.
    if let (EntityKind::Polyline(_), EntityKind::Polyline(_)) = (before, after)
        && let Some(a) = arcs(before).into_iter().find(|a| a.segment == r.segment)
    {
        let ends = matches!(r.kind, PointRef::Start | PointRef::End);
        let same = |b: &ArcOf| near(a.center, b.center) && (a.radius - b.radius).abs() <= tolerance(a.center) && (!ends || near(p, b.from) || near(p, b.to));
        if let Some(b) = arcs(after).into_iter().find(same) {
            let (kind, param) = match r.kind {
                _ if !ends => (r.kind, r.param),
                _ if near(p, b.from) => (PointRef::Start, b.start),
                _ => (PointRef::End, b.end),
            };
            return Some(DimRef { kind, segment: b.segment, param, ..*r });
        }
    }
    candidates(after).into_iter().find(|c| near(c.3, p)).map(|(kind, segment, param, _)| DimRef { kind, segment, param, ..*r })
}

impl Dimension {
    /// True when it names objects: those it is tied to, those that break it.
    pub fn names_objects(&self) -> bool {
        !self.assoc.is_empty() || self.breaks.iter().any(|b| matches!(b, DimBreak::Object(_)))
    }

    /// The objects it names given by `f` (dropped where `f` gives none). In the blocks of
    /// the layouts they are named by their places in the block.
    pub fn map_objects(&mut self, f: impl Fn(EntityId) -> Option<EntityId>) {
        self.assoc = self
            .assoc
            .iter()
            .filter_map(|r| {
                // Through a viewport: the objects are of the model.
                if let Some(v) = r.viewport {
                    return Some(DimRef { viewport: Some(f(v)?), ..*r });
                }
                let other = match r.other {
                    Some(o) => Some(f(o)?),
                    None => None,
                };
                Some(DimRef { id: f(r.id)?, other, ..*r })
            })
            .collect();
        self.breaks = self
            .breaks
            .iter()
            .filter_map(|b| match b {
                DimBreak::Object(o) => f(*o).map(DimBreak::Object),
                m => Some(*m),
            })
            .collect();
    }
}

impl Document {
    /// The object a reference names, where it is in the model: an object of the model
    /// or one inside the blocks of the insert `id`, placed where the insert shows it.
    pub fn referenced(&self, id: EntityId, inner: Option<BlockPath>) -> Option<Cow<'_, EntityKind>> {
        let mut kind = &self.entity(id)?.kind;
        let Some(path) = inner else { return Some(Cow::Borrowed(kind)) };
        let mut t = Affine2::IDENTITY;
        for &i in path.indices() {
            let EntityKind::Insert(ins) = kind else { return None };
            let b = self.block(&ins.block)?;
            t = ins.transform(b.base, 0, 0).then(&t);
            kind = &b.entities.get(i as usize)?.kind;
        }
        let mut k = kind.clone();
        k.transform(&t);
        Some(Cow::Owned(k))
    }

    /// The objects within `tol` of `p`, the last drawn first, each insert followed by
    /// the objects inside its blocks there.
    fn objects_at(&self, p: Point2, tol: f64) -> Vec<(EntityId, Option<BlockPath>, Cow<'_, EntityKind>)> {
        let mut out = vec![];
        for id in self.query(&BBox::new(p, p).inflate(tol)).into_iter().rev() {
            let Some(e) = self.entity(id) else { continue };
            out.push((id, None, Cow::Borrowed(&e.kind)));
            if let EntityKind::Insert(ins) = &e.kind {
                self.inside(id, ins, &Affine2::IDENTITY, &mut vec![], p, tol, &mut out);
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn inside(&self, id: EntityId, ins: &crate::entity::Insert, outer: &Affine2, path: &mut Vec<u32>, p: Point2, tol: f64, out: &mut Vec<(EntityId, Option<BlockPath>, Cow<'_, EntityKind>)>) {
        let Some(b) = self.block(&ins.block) else { return };
        if b.xref.is_some() || path.len() >= BlockPath::MAX {
            return;
        }
        let t = ins.transform(b.base, 0, 0).then(outer);
        for (i, e) in b.entities.iter().enumerate().rev() {
            path.push(i as u32);
            if let EntityKind::Insert(nested) = &e.kind {
                self.inside(id, nested, &t, path, p, tol, out);
            } else {
                let local = e.kind.local_bbox();
                if !local.is_empty() && BBox::from_points(local.corners().map(|c| t.apply(c))).inflate(tol).contains_point(p) {
                    let mut k = e.kind.clone();
                    k.transform(&t);
                    out.push((id, BlockPath::new(path), Cow::Owned(k)));
                }
            }
            path.pop();
        }
    }

    /// The references of the definition points of `d` to the objects they lie on.
    pub fn find_references(&self, d: &Dimension) -> Vec<DimRef> {
        if let Some((c, radius)) = circle_of(d) {
            let p = d.def_point2;
            let tol = tolerance(p) + radius * 1e-9;
            return self
                .objects_at(p, tol)
                .into_iter()
                .find(|o| circle(&o.2).is_some_and(|(k, r)| near(k, c) && (r - radius).abs() <= tol))
                .map(|(id, inner, _)| DimRef { slot: 1, id, other: None, kind: PointRef::Center, segment: 0, param: 0.0, inner, other_inner: None, viewport: None })
                .into_iter()
                .collect();
        }
        if d.dim_type == DimensionType::ArcLength {
            return self.arc_references(d);
        }
        if d.dim_type == DimensionType::Angular {
            return self.line_references(d);
        }
        slots(d)
            .into_iter()
            .filter_map(|(slot, p)| {
                // Ends and centers before midpoints and quadrants; the objects inside a
                // block before the point it is inserted at.
                let rank = |k: PointRef| match k {
                    PointRef::Mid => 1,
                    PointRef::Quadrant => 2,
                    PointRef::Insert => 3,
                    _ => 0,
                };
                let mut best: Option<(i32, DimRef)> = None;
                for (id, inner, k) in self.objects_at(p, tolerance(p)) {
                    for (kind, segment, param, q) in candidates(&k) {
                        if near(p, q) && best.is_none_or(|b| rank(kind) < b.0) {
                            best = Some((rank(kind), DimRef { slot, id, other: None, kind, segment, param, inner, other_inner: None, viewport: None }));
                        }
                    }
                }
                best.map(|b| b.1)
            })
            .collect()
    }

    /// The references of an arc length dimension: the arc it measures (an arc or an
    /// arc segment of a polyline: its center and radius), at its ends or, for a part
    /// of it, at the angles of the part, as AutoCAD ties them.
    fn arc_references(&self, d: &Dimension) -> Vec<DimRef> {
        let c = d.def_point4;
        let radius = c.distance(d.def_point2);
        let tol = tolerance(c) + radius * 1e-9;
        let (a1, a2) = ((d.def_point2 - c).angle(), (d.def_point3 - c).angle());
        let on = |a: &ArcOf| near(a.center, c) && (a.radius - radius).abs() <= tol && a.holds(a1) && a.holds(a2);
        let p = d.def_point2;
        let Some((id, inner, arc)) = self.objects_at(p, tol).into_iter().find_map(|(id, inner, k)| Some((id, inner, arcs(&k).into_iter().find(on)?))) else {
            return vec![];
        };
        let end = |slot: u8, p: Point2, t: f64| {
            let (kind, param) = if near(p, arc.from) {
                (PointRef::Start, arc.start)
            } else if near(p, arc.to) {
                (PointRef::End, arc.end)
            } else {
                (PointRef::Near, t)
            };
            DimRef { slot, id, other: None, kind, segment: arc.segment, param, inner, other_inner: None, viewport: None }
        };
        // The center has the angle where the arc starts counter-clockwise.
        let param = normalize_angle(arc.start.min(arc.start + arc.sweep));
        vec![end(0, d.def_point2, a1), end(1, d.def_point3, a2), DimRef { slot: 2, id, other: None, kind: PointRef::Center, segment: arc.segment, param, inner, other_inner: None, viewport: None }]
    }

    /// The references of the angle between two lines: the ends of the lines (or straight
    /// segments of polylines) it was drawn from, as AutoCAD ties them.
    fn line_references(&self, d: &Dimension) -> Vec<DimRef> {
        let mut out = vec![];
        for (slot, p, q) in [(0, d.def_point2, d.def_point3), (2, d.def_point4, d.definition_point)] {
            let found = self.objects_at(p, tolerance(p)).into_iter().find_map(|(id, inner, k)| {
                straights(&k).into_iter().find_map(|(segment, a, b)| {
                    let r = |slot: u8, kind: PointRef| DimRef { slot, id, other: None, kind, segment, param: if kind == PointRef::End { 1.0 } else { 0.0 }, inner, other_inner: None, viewport: None };
                    if near(p, a) && near(q, b) {
                        Some([r(slot, PointRef::Start), r(slot + 1, PointRef::End)])
                    } else if near(p, b) && near(q, a) {
                        Some([r(slot, PointRef::End), r(slot + 1, PointRef::Start)])
                    } else {
                        None
                    }
                })
            });
            out.extend(found.into_iter().flatten());
        }
        out
    }

    /// Where a reference is now.
    fn reference_point(&self, r: &DimRef) -> Option<Point2> {
        reference_point_by(r, &|id, inner| self.referenced(id, inner))
    }
}

/// Where a reference is now, its objects given by `kind`.
fn reference_point_by<'a>(r: &DimRef, kind: &dyn Fn(EntityId, Option<BlockPath>) -> Option<Cow<'a, EntityKind>>) -> Option<Point2> {
    {
        let k = &*kind(r.id, r.inner)?;
        if !matches!(r.kind, PointRef::Intersection | PointRef::Apparent) {
            return locate(k, r);
        }
        let o = &*kind(r.other?, r.other_inner)?;
        // The straight lines they are on, or the curves; the meeting nearest to the point.
        if let (EntityKind::Line(a), EntityKind::Line(b)) = (k, o) {
            return draftwork_geom::intersect::line_line(a.start, a.end, b.start, b.end).map(|x| x.0);
        }
        let hint = on_curve(k, r)?;
        let (a, b) = (k.curves(), o.curves());
        a.iter()
            .flat_map(|x| b.iter().flat_map(move |y| draftwork_geom::intersect::intersect(x, y, 1e-9)))
            .min_by(|p, q| p.distance(hint).total_cmp(&q.distance(hint)))
    }
}

impl Document {
    /// Of the references read from a file, those that can be found on their objects.
    /// One that is not where its point of the dimension is stays as it is: the point
    /// goes to its object when the object changes, as with AutoCAD (it is kept in the
    /// file as well).
    pub fn checked_references(&self, id: EntityId, refs: Vec<DimRef>) -> Vec<DimRef> {
        let Some(EntityKind::Dimension(d)) = self.entity(id).map(|e| &e.kind) else { return vec![] };
        let close = |a: Point2, b: Point2| a.distance(b) <= 1e-7 * (1.0 + a.x.abs().max(a.y.abs()));
        // AutoCAD ties the first point of an arc length to its first extension line,
        // which may be the end of the arc counter-clockwise.
        let swapped = d.dim_type == DimensionType::ArcLength
            && refs.iter().any(|r| r.slot < 2)
            && refs.iter().filter(|r| r.slot < 2).all(|r| self.reference_point(r).is_some_and(|p| close(p, if r.slot == 0 { d.def_point3 } else { d.def_point2 })));
        let refs: Vec<DimRef> = if swapped { refs.into_iter().map(|r| DimRef { slot: if r.slot < 2 { 1 - r.slot } else { r.slot }, ..r }).collect() } else { refs };
        let mut refs = refs;
        refs.sort_by_key(|r| r.slot);
        refs.into_iter()
            .filter(|r| match circle_of(d) {
                Some(_) => self.referenced(r.id, r.inner).and_then(|k| circle(&k)).is_some(),
                None => slots(d).iter().any(|s| s.0 == r.slot) && self.reference_point(r).is_some(),
            })
            .collect()
    }

    /// `d` with its points where its references are now. `own`: the dimension itself
    /// was edited, so its line stays where it is.
    fn follow(&self, d: &Dimension, own: bool) -> Dimension {
        self.follow_by(d, own, &|id, inner| self.referenced(id, inner))
    }

    /// The same, the objects given by `kind`.
    fn follow_by<'a>(&self, d: &Dimension, own: bool, kind: &dyn Fn(EntityId, Option<BlockPath>) -> Option<Cow<'a, EntityKind>>) -> Dimension {
        let at = |slot: u8| d.assoc.iter().find(|r| r.slot == slot).and_then(|r| reference_point_by(r, kind));
        let mut n = d.clone();
        match d.dim_type {
            DimensionType::Linear | DimensionType::Aligned => {
                n.def_point2 = at(0).unwrap_or(d.def_point2);
                n.def_point3 = at(1).unwrap_or(d.def_point3);
                let (m1, m2) = (n.def_point2 - d.def_point2, n.def_point3 - d.def_point3);
                let same = (m1 - m2).length() <= tolerance(d.def_point2) + tolerance(d.def_point3);
                if own || m1.length() + m2.length() == 0.0 {
                } else if same {
                    n.definition_point += m1;
                    n.text_mid_point += m1;
                } else if d.dim_type == DimensionType::Aligned {
                    // Same distance from the measured points.
                    let normal = |a: Point2, b: Point2| (b - a).normalize().perp();
                    let off = (d.definition_point - d.def_point3).dot(normal(d.def_point2, d.def_point3));
                    n.definition_point = n.def_point3 + normal(n.def_point2, n.def_point3) * off;
                } else {
                    // On the same dimension line, across from the second point, as
                    // AutoCAD keeps it.
                    let dir = Vec2::from_angle(d.rotation);
                    n.definition_point = d.definition_point + dir * (n.def_point3 - d.definition_point).dot(dir);
                }
            }
            DimensionType::Radius | DimensionType::Diameter => {
                let found = d.assoc.iter().find_map(|r| circle(&*kind(r.id, r.inner)?));
                if let (Some((c0, r0)), Some((c, r))) = (circle_of(d), found) {
                    let dir = (d.def_point2 - c0).normalize();
                    let dir = if dir.length() == 0.0 { Vec2::X } else { dir };
                    n.def_point2 = c + dir * r;
                    n.definition_point = if d.dim_type == DimensionType::Radius { c } else { c - dir * r };
                    n.def_point3 = n.def_point2;
                    if !own && (!near(c, c0) || (r - r0).abs() > tolerance(c)) {
                        n.text_mid_point += n.def_point2 - d.def_point2;
                    }
                }
            }
            DimensionType::Ordinate => {
                n.def_point2 = at(1).unwrap_or(d.def_point2);
                if !own {
                    // Along the measured axis only, as AutoCAD does.
                    let m = n.def_point2 - d.def_point2;
                    let m = if d.ordinate_x { Vec2::new(m.x, 0.0) } else { Vec2::new(0.0, m.y) };
                    n.def_point3 += m;
                    n.text_mid_point += m;
                }
            }
            DimensionType::Angular3Point => {
                n.def_point2 = at(0).unwrap_or(d.def_point2);
                n.def_point3 = at(1).unwrap_or(d.def_point3);
                n.def_point4 = at(2).unwrap_or(d.def_point4);
                if !own {
                    n.definition_point += n.def_point4 - d.def_point4;
                    n.text_mid_point += n.def_point4 - d.def_point4;
                }
            }
            DimensionType::JoggedRadius => {
                let found = d.assoc.iter().find_map(|r| circle(&*kind(r.id, r.inner)?));
                if let (Some((c0, _)), Some((c, r))) = (circle_of(d), found) {
                    let dir = (d.def_point2 - c0).normalize();
                    let dir = if dir.length() == 0.0 { Vec2::X } else { dir };
                    n.definition_point = c;
                    n.def_point2 = c + dir * r;
                    if !own {
                        // The shown center and the jog move with the center, the text
                        // with the point on the arc.
                        n.def_point3 += c - c0;
                        n.def_point4 += c - c0;
                        n.text_mid_point += n.def_point2 - d.def_point2;
                    }
                }
            }
            DimensionType::ArcLength => {
                n.def_point2 = at(0).unwrap_or(d.def_point2);
                n.def_point3 = at(1).unwrap_or(d.def_point3);
                n.def_point4 = at(2).unwrap_or(d.def_point4);
                if !own {
                    // The dimension arc keeps its distance from the arc.
                    let (c0, c) = (d.def_point4, n.def_point4);
                    let grown = c.distance(n.def_point2) - c0.distance(d.def_point2);
                    let v = d.definition_point - c0;
                    let len = v.length();
                    n.definition_point = if len > 0.0 { c + v * ((len + grown).max(0.0) / len) } else { c };
                }
            }
            DimensionType::Angular => {
                n.def_point2 = at(0).unwrap_or(d.def_point2);
                n.def_point3 = at(1).unwrap_or(d.def_point3);
                n.def_point4 = at(2).unwrap_or(d.def_point4);
                n.definition_point = at(3).unwrap_or(d.definition_point);
                if !own && let Some((p, t)) = line_angle_moved(d, &n, d.def_point5).zip(line_angle_moved(d, &n, d.text_mid_point)) {
                    // The arc keeps its radius and its place in the angle, as AutoCAD
                    // does; the text too (drawn again in the middle if not moved).
                    n.def_point5 = p;
                    n.text_mid_point = t;
                }
            }
        }
        n
    }

    /// Before a transaction is closed: the dimensions tied to the objects it changed
    /// follow them.
    pub(crate) fn update_associations(&mut self) {
        let Some(tx) = &self.tx else { return };
        // The first state of every changed object.
        let mut before: HashMap<EntityId, EntityKind> = HashMap::new();
        for c in &tx.changes {
            match c {
                Change::Modified { before: b, .. } => {
                    before.entry(b.id).or_insert_with(|| b.kind.clone());
                }
                Change::Removed { entity, .. } => {
                    before.entry(entity.id).or_insert_with(|| entity.kind.clone());
                }
                _ => {}
            }
        }
        if before.is_empty() {
            return;
        }
        let dims: Vec<EntityId> = self
            .entities()
            .filter(|e| matches!(&e.kind, EntityKind::Dimension(d) if !d.assoc.is_empty() && d.assoc.iter().all(|r| r.viewport.is_none()) && (before.contains_key(&e.id) || d.assoc.iter().any(|r| before.contains_key(&r.id) || r.other.is_some_and(|o| before.contains_key(&o))))))
            .map(|e| e.id)
            .collect();
        for id in dims {
            let Some(Entity { kind: EntityKind::Dimension(d), .. }) = self.entity(id).cloned() else { continue };
            let mut tied = d.clone();
            tied.assoc = d
                .assoc
                .iter()
                .filter_map(|r| match (before.get(&r.id), self.entity(r.id)) {
                    // Inside a block: the insert moved, the object is the same.
                    (Some(_), Some(_)) if r.inner.is_some() => Some(*r),
                    (Some(b), Some(e)) => followed(r, b, &e.kind),
                    // Erased: kept, an undo brings the object back.
                    _ => Some(*r),
                })
                .collect();
            let own = before.contains_key(&id);
            let new = self.follow(&tied, own);
            let moved = [
                (new.def_point2, d.def_point2),
                (new.def_point3, d.def_point3),
                (new.def_point4, d.def_point4),
                (new.definition_point, d.definition_point),
            ]
            .iter()
            .any(|(a, b)| !near(*a, *b));
            if moved || tied.assoc != d.assoc {
                self.modify(id, |e| e.kind = EntityKind::Dimension(if moved { new } else { tied }));
            }
            if moved {
                self.regenerate_dimension(id);
            }
        }
        // Dimensions broken by objects, moved or whose objects changed: their gaps
        // follow.
        let broken: Vec<EntityId> = self
            .entities()
            .filter(|e| {
                matches!(&e.kind, EntityKind::Dimension(d)
                    if d.breaks.iter().any(|b| matches!(b, DimBreak::Object(o) if before.contains_key(o) || before.contains_key(&e.id))))
            })
            .map(|e| e.id)
            .collect();
        for id in broken {
            self.regenerate_dimension(id);
        }
        self.follow_in_layouts(&|id| before.contains_key(&id));
    }

    /// The dimensions of the layouts tied to objects of the model through a viewport
    /// follow them, where the viewport shows them, when `changed` holds for one of
    /// them.
    pub(crate) fn follow_in_layouts(&mut self, changed: &dyn Fn(EntityId) -> bool) {
        if self.extracted {
            return;
        }
        let mut updates: Vec<(String, usize, Dimension)> = vec![];
        for l in &self.layouts {
            let Some(b) = self.block(&l.block) else { continue };
            for (i, e) in b.entities.iter().enumerate() {
                let EntityKind::Dimension(d) = &e.kind else { continue };
                let Some(v) = d.assoc.iter().find_map(|r| r.viewport) else { continue };
                if !d.assoc.iter().any(|r| changed(r.id) || r.other.is_some_and(changed)) {
                    continue;
                }
                let Some(EntityKind::Viewport(vp)) = b.entities.get(v.0 as usize).map(|e| &e.kind) else { continue };
                let t = vp.model_to_paper();
                let seen = |id: EntityId, inner: Option<BlockPath>| {
                    let mut k = self.referenced(id, inner)?.into_owned();
                    k.transform(&t);
                    Some(Cow::Owned(k))
                };
                let n = self.follow_by(d, false, &seen);
                let moved = [(n.def_point2, d.def_point2), (n.def_point3, d.def_point3), (n.def_point4, d.def_point4), (n.definition_point, d.definition_point)]
                    .iter()
                    .any(|(a, b)| !near(*a, *b));
                if moved {
                    updates.push((l.block.clone(), i, n));
                }
            }
        }
        if updates.is_empty() {
            return;
        }
        let built: Vec<(String, usize, Dimension)> = updates.into_iter().filter_map(|(b, i, d)| Some((b, i, self.rebuilt_dimension(&d)?))).collect();
        let store = |doc: &mut Document| {
            for (name, i, d) in built {
                let Some(mut b) = doc.block(&name).cloned() else { continue };
                if let Some(e) = b.entities.get_mut(i) {
                    e.kind = EntityKind::Dimension(d);
                    e.touched = true;
                }
                doc.insert_block(b);
            }
        };
        if self.tx.is_some() {
            self.edit_tables(store);
        } else {
            store(self);
        }
    }

    /// After the objects of block `name` were edited (in place or in the block editor):
    /// `places[i]` is where its object `i` went (none: erased). The dimensions tied to
    /// objects inside it name them there and follow them; the points tied to erased
    /// objects are no longer tied, as with AutoCAD.
    pub fn block_edited(&mut self, name: &str, places: &[Option<usize>]) {
        // The path of an object inside the blocks of an insert, after the editing (none:
        // erased), and whether it goes through the block.
        let remap = |d: &Document, id: EntityId, inner: Option<BlockPath>| -> (Option<Option<BlockPath>>, bool) {
            let Some(path) = inner else { return (Some(None), false) };
            let Some(mut kind) = d.entity(id).map(|e| &e.kind) else { return (Some(inner), false) };
            let (mut out, mut through) = (vec![], false);
            for &i in path.indices() {
                let EntityKind::Insert(ins) = kind else { return (Some(inner), through) };
                let Some(b) = d.block(&ins.block) else { return (Some(inner), through) };
                let i = if b.name.eq_ignore_ascii_case(name) {
                    through = true;
                    match places.get(i as usize).copied().flatten() {
                        Some(n) => n as u32,
                        None => return (None, true),
                    }
                } else {
                    i
                };
                out.push(i);
                let Some(e) = b.entities.get(i as usize) else { return (None, through) };
                kind = &e.kind;
            }
            (Some(BlockPath::new(&out)), through)
        };
        let mut changed = vec![];
        for e in self.entities() {
            let EntityKind::Dimension(d) = &e.kind else { continue };
            let mut through = false;
            let refs: Vec<DimRef> = d
                .assoc
                .iter()
                .filter_map(|r| {
                    let (inner, a) = remap(self, r.id, r.inner);
                    let (other_inner, b) = match r.other {
                        Some(o) => remap(self, o, r.other_inner),
                        None => (Some(None), false),
                    };
                    through |= a || b;
                    Some(DimRef { inner: inner?, other_inner: other_inner?, ..*r })
                })
                .collect();
            if through {
                changed.push((e.id, d.clone(), refs));
            }
        }
        for (id, d, refs) in changed {
            let tied = Dimension { assoc: refs, ..d.clone() };
            let new = self.follow(&tied, false);
            self.modify(id, |e| e.kind = EntityKind::Dimension(new));
            self.regenerate_dimension(id);
        }
    }

    /// After a copy of `from` into `to` (in the same order): the copied dimensions follow
    /// the copied objects.
    pub fn copy_associations(&mut self, from: &[EntityId], to: &[EntityId]) {
        if from.len() != to.len() {
            return;
        }
        let map: HashMap<EntityId, EntityId> = from.iter().copied().zip(to.iter().copied()).collect();
        for (a, b) in from.iter().zip(to) {
            let Some(EntityKind::Dimension(d)) = self.entity(*a).map(|e| &e.kind) else { continue };
            // Breaks by objects copied with it: by the copies.
            let breaks: Vec<DimBreak> = d
                .breaks
                .iter()
                .map(|b| match b {
                    DimBreak::Object(o) => DimBreak::Object(*map.get(o).unwrap_or(o)),
                    m => *m,
                })
                .collect();
            if breaks != d.breaks {
                self.modify(*b, |e| {
                    if let EntityKind::Dimension(x) = &mut e.kind {
                        x.breaks = breaks;
                    }
                });
                self.regenerate_dimension(*b);
            }
            let Some(EntityKind::Dimension(d)) = self.entity(*a).map(|e| &e.kind) else { continue };
            let refs: Vec<DimRef> = d.assoc.iter().filter_map(|r| {
                let other = match r.other {
                    Some(o) => Some(*map.get(&o)?),
                    None => None,
                };
                Some(DimRef { id: *map.get(&r.id)?, other, ..*r })
            }).collect();
            if !refs.is_empty() {
                self.set_references(*b, refs);
            }
        }
    }

    /// The breaks of a dimension, its block as it is (read from a file).
    pub fn set_breaks(&mut self, id: EntityId, breaks: Vec<DimBreak>) {
        self.modify(id, |e| {
            if let EntityKind::Dimension(d) = &mut e.kind {
                d.breaks = breaks;
            }
        });
    }

    pub fn set_references(&mut self, id: EntityId, refs: Vec<DimRef>) {
        self.modify(id, |e| {
            if let EntityKind::Dimension(d) = &mut e.kind {
                d.assoc = refs;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dimension::DimGeom;
    use crate::entity::{Circle, Line, Polyline};
    use draftwork_geom::Affine2;

    fn p(x: f64, y: f64) -> Point2 {
        Point2::new(x, y)
    }

    fn dim(d: &Document, id: EntityId) -> Dimension {
        match &d.entity(id).unwrap().kind {
            EntityKind::Dimension(x) => x.clone(),
            _ => panic!(),
        }
    }

    fn edit(d: &mut Document, f: impl FnOnce(&mut Document)) {
        d.begin("TEST");
        f(d);
        d.commit();
    }

    fn linear(a: Point2, b: Point2, l: Point2, aligned: bool) -> DimGeom {
        DimGeom::Linear { p1: a, p2: b, line_point: l, angle: if aligned { a.angle_to(b) } else { 0.0 }, aligned }
    }

    #[test]
    fn follows_lines_and_undo() {
        let mut d = Document::new();
        let l = d.add(Entity::new(Line::new(p(0.0, 0.0), p(100.0, 0.0))));
        let m = d.create_dimension(linear(p(0.0, 0.0), p(100.0, 0.0), p(0.0, -20.0), false));
        assert_eq!(dim(&d, m).assoc.len(), 2);
        // The whole line: the dimension goes with it.
        edit(&mut d, |d| d.transform_entities(&[l], &Affine2::translation(p(5.0, 7.0))));
        let x = dim(&d, m);
        assert!(x.def_point2.approx_eq(p(5.0, 7.0), 1e-9) && (x.definition_point.y + 13.0).abs() < 1e-9 && (x.measurement - 100.0).abs() < 1e-9);
        // One end: the measure changes.
        edit(&mut d, |d| {
            d.modify(l, |e| e.kind = EntityKind::Line(Line::new(p(5.0, 7.0), p(155.0, 7.0))));
        });
        assert!((dim(&d, m).measurement - 150.0).abs() < 1e-9);
        d.undo();
        assert!((dim(&d, m).measurement - 100.0).abs() < 1e-9);
        // Moving the dimension alone moves its line only.
        edit(&mut d, |d| d.transform_entities(&[m], &Affine2::translation(p(50.0, -10.0))));
        let x = dim(&d, m);
        assert!(x.def_point2.approx_eq(p(5.0, 7.0), 1e-9) && (x.definition_point.y + 23.0).abs() < 1e-9, "{x:?}");
        // Both together: no double move.
        edit(&mut d, |d| d.transform_entities(&[l, m], &Affine2::translation(p(0.0, 100.0))));
        let x = dim(&d, m);
        assert!(x.def_point2.approx_eq(p(5.0, 107.0), 1e-9) && (x.definition_point.y - 77.0).abs() < 1e-9);
        edit(&mut d, |d| {
            d.erase(l);
        });
        assert_eq!(dim(&d, m).assoc.len(), 2);
    }

    /// Angles between two lines follow them, as AutoCAD moves them (its numbers).
    #[test]
    fn line_angles_follow() {
        let mut d = Document::new();
        let a = d.add(Entity::new(Line::new(p(200.0, 0.0), p(300.0, 0.0))));
        let b = d.add(Entity::new(Line::new(p(210.0, -50.0), p(260.0, 60.0))));
        let m = d.create_line_angle([p(200.0, 0.0), p(300.0, 0.0)], [p(210.0, -50.0), p(260.0, 60.0)], p(292.73595672, 24.06497734)).unwrap();
        let x = dim(&d, m);
        assert!(x.dim_type == DimensionType::Angular && x.assoc.len() == 4 && x.def_point2 == p(210.0, -50.0) && x.definition_point == p(300.0, 0.0));
        assert!((x.measurement.to_degrees() - 65.556).abs() < 1e-3, "{}", x.measurement.to_degrees());
        // The second line turned by 20° about its end.
        edit(&mut d, |d| d.transform_entities(&[b], &Affine2::rotate_about(p(260.0, 60.0), 20f64.to_radians())));
        let x = dim(&d, m);
        assert!(x.def_point2.approx_eq(p(250.6376, -60.4672), 1e-4) && x.def_point5.approx_eq(p(312.1461, 30.8688), 1e-4), "{x:?}");
        assert!((x.measurement.to_degrees() - 85.556).abs() < 1e-3);
        // The first line moved: the vertex too.
        edit(&mut d, |d| d.transform_entities(&[a], &Affine2::translation(p(0.0, 10.0))));
        assert!(dim(&d, m).def_point4 == p(200.0, 10.0));
        // A straight segment of a polyline and a line.
        let pl = d.add(Entity::new(Polyline::from_points(&[p(0.0, 300.0), p(100.0, 300.0), p(100.0, 400.0)], false)));
        d.add(Entity::new(Line::new(p(0.0, 200.0), p(100.0, 200.0))));
        let m = d.create_line_angle([p(0.0, 200.0), p(100.0, 200.0)], [p(100.0, 300.0), p(100.0, 400.0)], p(73.07417596, 246.63689527)).unwrap();
        let r = dim(&d, m).assoc;
        assert!(r.len() == 4 && r[0].segment == 2 && r[0].kind == PointRef::Start && r[1].kind == PointRef::End, "{r:?}");
        edit(&mut d, |d| d.transform_entities(&[pl], &Affine2::translation(p(50.0, 30.0))));
        let x = dim(&d, m);
        assert!(x.def_point2 == p(150.0, 330.0) && x.def_point3 == p(150.0, 430.0) && x.def_point4 == p(0.0, 200.0), "{x:?}");
        assert!((x.measurement.to_degrees() - 90.0).abs() < 1e-9);
    }

    #[test]
    fn follows_circles() {
        let mut d = Document::new();
        let c = d.add(Entity::new(Circle { center: p(0.0, 0.0), radius: 10.0 }));
        let r = d.create_dimension(DimGeom::Radius { center: p(0.0, 0.0), radius: 10.0, text_point: p(30.0, 0.0), chord: None });
        let m = d.create_dimension(DimGeom::Diameter { center: p(0.0, 0.0), radius: 10.0, text_point: p(0.0, 30.0), chord: None });
        edit(&mut d, |d| {
            d.modify(c, |e| e.kind = EntityKind::Circle(Circle { center: p(100.0, 0.0), radius: 25.0 }));
        });
        assert!((dim(&d, r).measurement - 25.0).abs() < 1e-9 && (dim(&d, m).measurement - 50.0).abs() < 1e-9);
        assert!(dim(&d, r).text_mid_point.approx_eq(p(145.0, 0.0), 1e-9));
    }

    /// Arc lengths follow their arc, whole or in part; jogged radii their circle.
    #[test]
    fn arc_lengths_and_jogged_radii_follow() {
        use std::f64::consts::PI;
        let mut d = Document::new();
        let arc = |c: Point2, r: f64| EntityKind::Arc(Arc { center: c, radius: r, start_angle: 0.0, end_angle: PI });
        let a = d.add(Entity::new(Arc { center: p(0.0, 0.0), radius: 10.0, start_angle: 0.0, end_angle: PI }));
        let whole = d.create_dimension(DimGeom::ArcLength { center: p(0.0, 0.0), radius: 10.0, a1: 0.0, a2: PI, arc_point: p(0.0, 15.0), partial: false, leader: false });
        let part = d.create_dimension(DimGeom::ArcLength { center: p(0.0, 0.0), radius: 10.0, a1: PI / 4.0, a2: PI / 2.0, arc_point: p(0.0, 20.0), partial: true, leader: false });
        let kinds = |m| dim(&d, m).assoc.iter().map(|r| r.kind).collect::<Vec<_>>();
        assert_eq!(kinds(whole), [PointRef::Start, PointRef::End, PointRef::Center]);
        assert_eq!(kinds(part), [PointRef::Near, PointRef::Near, PointRef::Center]);
        // Moved and made larger: the whole arc and its part follow, at their distance.
        edit(&mut d, |d| {
            d.modify(a, |e| e.kind = arc(p(100.0, 0.0), 20.0));
        });
        let (w, q) = (dim(&d, whole), dim(&d, part));
        assert!((w.measurement - 20.0 * PI).abs() < 1e-9 && (q.measurement - 20.0 * PI / 4.0).abs() < 1e-9, "{w:?} {q:?}");
        assert!(w.definition_point.approx_eq(p(100.0, 25.0), 1e-9) && q.def_point4.approx_eq(p(100.0, 0.0), 1e-9), "{w:?}");
        d.undo();
        assert!((dim(&d, whole).measurement - 10.0 * PI).abs() < 1e-9);
        // A jogged radius: its center, shown center, jog and text go with the circle.
        let c = d.add(Entity::new(Circle { center: p(0.0, 100.0), radius: 50.0 }));
        let j = d.create_dimension(DimGeom::JoggedRadius { center: p(0.0, 100.0), chord: p(50.0, 100.0), shown: p(30.0, 80.0), jog: p(40.0, 90.0), text_point: p(45.0, 100.0) });
        assert_eq!(dim(&d, j).assoc.len(), 1);
        edit(&mut d, |d| {
            d.modify(c, |e| e.kind = EntityKind::Circle(Circle { center: p(10.0, 100.0), radius: 60.0 }));
        });
        let x = dim(&d, j);
        assert!((x.measurement - 60.0).abs() < 1e-9 && x.def_point2.approx_eq(p(70.0, 100.0), 1e-9), "{x:?}");
        assert!(x.def_point3.approx_eq(p(40.0, 80.0), 1e-9) && x.text_mid_point.approx_eq(p(65.0, 100.0), 1e-9), "{x:?}");
    }

    /// Arc lengths of arc segments of polylines, clockwise or not, whole or in part:
    /// tied as AutoCAD ties them, they follow their segment when it changes and when
    /// vertices are added before it.
    #[test]
    fn arc_lengths_of_polyline_segments_follow() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let mut d = Document::new();
        let pl = |pts: &[(Point2, f64)]| {
            let mut l = Polyline::from_points(&pts.iter().map(|v| v.0).collect::<Vec<_>>(), false);
            for (v, b) in l.vertices.iter_mut().zip(pts) {
                v.bulge = b.1;
            }
            EntityKind::Polyline(l)
        };
        let q = (FRAC_PI_2 / 4.0).tan();
        let shape = |dx: f64| vec![(p(dx, 0.0), 0.0), (p(40.0 + dx, 0.0), q), (p(60.0 + dx, 20.0), 0.0), (p(60.0 + dx, 50.0), q), (p(40.0 + dx, 70.0), 0.0)];
        let a = d.add(Entity::new(Polyline::default()));
        d.modify(a, |e| e.kind = pl(&shape(0.0)));
        let b = d.add(Entity::new(Polyline::default()));
        d.modify(b, |e| e.kind = pl(&[(p(0.0, -100.0), 0.0), (p(40.0, -100.0), -q), (p(60.0, -120.0), 0.0)]));
        let arc = |center: Point2, a1: f64, a2: f64, partial: bool| DimGeom::ArcLength { center, radius: 20.0, a1, a2, arc_point: center + Vec2::new(30.0, 0.0), partial, leader: false };
        let whole = d.create_dimension(arc(p(40.0, 20.0), -FRAC_PI_2, 0.0, false));
        let part = d.create_dimension(arc(p(40.0, 50.0), 0.5, 1.0, true));
        let cw = d.create_dimension(arc(p(40.0, -120.0), 0.0, FRAC_PI_2, false));
        let refs = |d: &Document, m| dim(d, m).assoc.iter().map(|r| (r.kind, r.segment, (r.param * 1e6).round() / 1e6)).collect::<Vec<_>>();
        let r6 = |x: f64| (x * 1e6).round() / 1e6;
        assert_eq!(refs(&d, whole), [(PointRef::Start, 2, r6(1.5 * PI)), (PointRef::End, 2, r6(2.0 * PI)), (PointRef::Center, 2, r6(1.5 * PI))]);
        assert_eq!(refs(&d, part), [(PointRef::Near, 4, 0.5), (PointRef::Near, 4, 1.0), (PointRef::Center, 4, 0.0)]);
        assert_eq!(refs(&d, cw), [(PointRef::End, 2, 0.0), (PointRef::Start, 2, r6(FRAC_PI_2)), (PointRef::Center, 2, 0.0)]);
        assert!(dim(&d, cw).assoc.iter().all(|r| r.id == b));
        // Moved: they go with it.
        edit(&mut d, |d| {
            d.modify(a, |e| e.kind = pl(&shape(10.0)));
        });
        assert!(dim(&d, whole).def_point4.approx_eq(p(50.0, 20.0), 1e-9) && dim(&d, part).def_point2.approx_eq(p(50.0, 50.0).polar(0.5, 20.0), 1e-9));
        // A vertex added before them: the same segments, now the next ones.
        let mut more = shape(10.0);
        more.insert(0, (p(-20.0, 0.0), 0.0));
        edit(&mut d, |d| {
            d.modify(a, |e| e.kind = pl(&more));
        });
        assert_eq!(refs(&d, whole).iter().map(|r| r.1).collect::<Vec<_>>(), [3, 3, 3]);
        assert_eq!(refs(&d, part).iter().map(|r| r.1).collect::<Vec<_>>(), [5, 5, 5]);
        // The segment made a half circle: the whole arc is measured again.
        more[2].1 = 1.0;
        edit(&mut d, |d| {
            d.modify(a, |e| e.kind = pl(&more));
        });
        let w = dim(&d, whole);
        assert!((w.measurement - PI * 800f64.sqrt() / 2.0).abs() < 1e-9 && w.def_point4.approx_eq(p(60.0, 10.0), 1e-9), "{w:?}");
        d.undo();
        assert!((dim(&d, whole).measurement - 10.0 * PI).abs() < 1e-9);
    }

    #[test]
    fn follows_the_right_vertex_when_vertices_change() {
        let mut d = Document::new();
        let sq = [p(0.0, 0.0), p(50.0, 0.0), p(50.0, 30.0), p(0.0, 30.0)];
        let l = d.add(Entity::new(Polyline::from_points(&sq, true)));
        let m = d.create_dimension(linear(sq[2], sq[3], p(25.0, 40.0), true));
        let len = |d: &Document| dim(d, m).measurement;
        let set = |d: &mut Document, pts: &[Point2]| {
            let pl = Polyline::from_points(pts, true);
            edit(d, |d| {
                d.modify(l, |e| e.kind = EntityKind::Polyline(pl));
            });
        };
        // A vertex added before them, then the order reversed: nothing moves.
        set(&mut d, &[sq[0], p(25.0, -5.0), sq[1], sq[2], sq[3]]);
        assert!((len(&d) - 50.0).abs() < 1e-9 && dim(&d, m).assoc.len() == 2);
        set(&mut d, &[sq[3], sq[2], sq[1], p(25.0, -5.0), sq[0]]);
        assert!(dim(&d, m).def_point2.approx_eq(sq[2], 1e-9) && dim(&d, m).assoc.len() == 2);
        // A vertex moved: followed.
        set(&mut d, &[sq[3], p(80.0, 30.0), sq[1], p(25.0, -5.0), sq[0]]);
        assert!((len(&d) - 80.0).abs() < 1e-9);
        // The vertex deleted: no longer tied, the dimension stays.
        set(&mut d, &[sq[3], sq[1], p(25.0, -5.0), sq[0]]);
        assert!(dim(&d, m).assoc.len() == 1 && (len(&d) - 80.0).abs() < 1e-9);
    }

    #[test]
    fn copies_follow_copies() {
        let mut d = Document::new();
        let l = d.add(Entity::new(Line::new(p(0.0, 0.0), p(100.0, 0.0))));
        let m = d.create_dimension(linear(p(0.0, 0.0), p(100.0, 0.0), p(0.0, -20.0), false));
        let from = [l, m];
        let to: Vec<EntityId> = from.iter().map(|i| d.entity(*i).unwrap().clone()).collect::<Vec<_>>().into_iter().map(|e| d.add(e)).collect();
        assert!(dim(&d, to[1]).assoc.is_empty(), "a copy is not tied to the original");
        d.copy_associations(&from, &to);
        assert!(dim(&d, to[1]).assoc.iter().all(|r| r.id == to[0]) && dim(&d, to[1]).assoc.len() == 2);
        // Off: nothing is tied.
        d.header.dim_assoc = false;
        let n = d.create_dimension(linear(p(0.0, 0.0), p(100.0, 0.0), p(0.0, -20.0), false));
        assert!(dim(&d, n).assoc.is_empty());
    }

    #[test]
    fn intersections_and_wrong_references() {
        let mut d = Document::new();
        let a = d.add(Entity::new(Line::new(p(0.0, 0.0), p(100.0, 0.0))));
        let b = d.add(Entity::new(Line::new(p(30.0, -10.0), p(30.0, 10.0))));
        let m = d.create_dimension(linear(p(30.0, 0.0), p(100.0, 0.0), p(0.0, -20.0), false));
        let cross = DimRef { slot: 0, id: a, other: Some(b), kind: PointRef::Intersection, segment: 0, param: 0.3, inner: None, other_inner: None, viewport: None };
        let end = DimRef { slot: 1, id: a, other: None, kind: PointRef::End, segment: 0, param: 1.0, inner: None, other_inner: None, viewport: None };
        // One that is not where the point is stays, one that cannot be found does not.
        let start = DimRef { kind: PointRef::Start, ..end };
        assert_eq!(d.checked_references(m, vec![cross, start]), [cross, start]);
        assert_eq!(d.checked_references(m, vec![cross, DimRef { id: EntityId(9999), ..end }]), [cross]);
        assert_eq!(d.checked_references(m, vec![cross, end]), [cross, end]);
        d.set_references(m, vec![cross, end]);
        // The second line moves, then the first one.
        edit(&mut d, |d| d.transform_entities(&[b], &Affine2::translation(p(20.0, 0.0))));
        assert!((dim(&d, m).measurement - 50.0).abs() < 1e-9);
        edit(&mut d, |d| d.transform_entities(&[a], &Affine2::translation(p(0.0, 5.0))));
        assert!(dim(&d, m).def_point2.approx_eq(p(50.0, 5.0), 1e-9));
    }
}
