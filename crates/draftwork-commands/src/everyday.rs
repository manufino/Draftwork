// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Everyday commands: AREA, MEASURE, DIVIDE, DRAWORDER, OVERKILL, PEDIT, FIND,
//! SELECTSIMILAR and the layer tools LAYISO, LAYUNISO, LAYMRG, LAYDEL.

use crate::draw::ghost;
use crate::engine::{Command, Ctx, Request};
use crate::prompt::{Input, InputMode, Prompt, Step};
use draftwork_core::entity::*;
use draftwork_core::{Document, Entity, EntityId};
use draftwork_geom::{Point2, Vec2};
use draftwork_i18n::tf;
use std::collections::HashSet;
use std::f64::consts::TAU;

// ------------------------------------------------------------------ AREA

pub use draftwork_core::geometry::object_area;
use draftwork_core::geometry::ring_area;

/// AREA: by points or by object, adding and subtracting areas.
#[derive(Default)]
pub struct AreaCmd {
    pts: Vec<Point2>,
    /// 1 adding, -1 subtracting, 0 a single area.
    sign: i8,
    object: bool,
    total: f64,
}

impl AreaCmd {
    fn first(&self) -> Step {
        let kws: &[(&str, &str)] = match self.sign {
            1 => &[("Object", "O"), ("Subtract area", "S")],
            -1 => &[("Object", "O"), ("Add area", "A")],
            _ => &[("Object", "O"), ("Add area", "A"), ("Subtract area", "S")],
        };
        Step::Prompt(Prompt::point("Specify first corner point").keywords(kws))
    }

    fn report(&mut self, ctx: &mut Ctx, area: f64, length: f64) -> bool {
        let h = &ctx.doc.header;
        let text = tf!("Area = {},  Perimeter = {}", h.format_area(area), h.format_length(length));
        ctx.print(text);
        if self.sign == 0 {
            return false;
        }
        self.total += area * self.sign as f64;
        let text = tf!("Total area = {}", ctx.doc.header.format_area(self.total));
        ctx.print(text);
        true
    }
}

impl Command for AreaCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        self.first()
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Entity(id, _) if self.object => {
                let Some((a, l)) = ctx.doc.entity(id).and_then(|e| object_area(&e.kind)) else {
                    ctx.print("The object has no area.");
                    return Step::Prompt(Prompt::entity("Select object"));
                };
                if self.report(ctx, a, l) { Step::Prompt(Prompt::entity("Select object")) } else { Step::Done }
            }
            Input::Enter if self.object && self.sign != 0 => {
                self.object = false;
                self.first()
            }
            Input::Point(p) if !self.object => {
                self.pts.push(p);
                Step::Prompt(Prompt::point("Specify next point").with_base(p))
            }
            Input::Enter if self.pts.len() >= 3 => {
                let (a, l) = ring_area(&std::mem::take(&mut self.pts));
                if self.report(ctx, a, l) { self.first() } else { Step::Done }
            }
            Input::Keyword(k) if self.pts.is_empty() => {
                match k.as_str() {
                    "O" => {
                        self.object = true;
                        return Step::Prompt(Prompt::entity("Select object"));
                    }
                    "A" => self.sign = 1,
                    _ => self.sign = -1,
                }
                self.first()
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, _doc: &Document, cursor: Point2) -> Vec<Entity> {
        if self.pts.is_empty() {
            return vec![];
        }
        let mut pts = self.pts.clone();
        pts.push(cursor);
        vec![ghost(Polyline::from_points(&pts, true))]
    }
}

// ------------------------------------------------------------------ MEASURE / DIVIDE

/// Points along an object at the given distances from its start, with its direction.
fn points_along(doc: &Document, id: EntityId, at: impl Fn(f64, bool) -> Vec<f64>) -> Vec<(Point2, f64)> {
    let Some(e) = doc.entity(id) else { return vec![] };
    let mut pts: Vec<Point2> = vec![];
    for c in doc.world_curves(e) {
        let t = c.tessellate(c.length().max(1e-9) / 1e6);
        let skip = usize::from(pts.last().zip(t.first()).is_some_and(|(a, b)| a.approx_eq(*b, 1e-9)));
        pts.extend(t.into_iter().skip(skip));
    }
    if pts.len() < 2 {
        return vec![];
    }
    let closed = pts[0].approx_eq(pts[pts.len() - 1], 1e-9);
    let mut cum = vec![0.0];
    for w in pts.windows(2) {
        cum.push(cum[cum.len() - 1] + w[0].distance(w[1]));
    }
    at(cum[cum.len() - 1], closed)
        .into_iter()
        .map(|d| {
            let k = cum.partition_point(|x| *x < d).clamp(1, pts.len() - 1);
            let seg = cum[k] - cum[k - 1];
            (pts[k - 1].lerp(pts[k], if seg > 0.0 { (d - cum[k - 1]) / seg } else { 0.0 }), (pts[k] - pts[k - 1]).angle())
        })
        .collect()
}

/// MEASURE (points every given length) and DIVIDE (a number of equal parts).
#[derive(Default)]
pub struct MeasureCmd {
    divide: bool,
    id: Option<EntityId>,
    /// Block to insert instead of points, and whether it follows the object.
    block: Option<String>,
    align: bool,
}

impl MeasureCmd {
    pub fn divide() -> Self {
        Self { divide: true, ..Default::default() }
    }

    fn ask(&self) -> Step {
        let p = Prompt::value(if self.divide { "Enter the number of segments" } else { "Specify length of segment" });
        Step::Prompt(if self.block.is_none() { p.keywords(&[("Block", "B")]) } else { p })
    }
}

impl Command for MeasureCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::entity(if self.divide { "Select object to divide" } else { "Select object to measure" }))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match (self.id, input) {
            (None, Input::Entity(id, _)) => {
                let ok = ctx.doc.entity(id).is_some_and(|e| {
                    matches!(
                        e.kind,
                        EntityKind::Line(_) | EntityKind::Arc(_) | EntityKind::Circle(_) | EntityKind::Ellipse(_) | EntityKind::Polyline(_) | EntityKind::Spline(_)
                    )
                });
                if !ok {
                    ctx.print("The object cannot be divided.");
                    return Step::Done;
                }
                self.id = Some(id);
                self.ask()
            }
            (Some(_), Input::Keyword(k)) if k == "B" => Step::Prompt(Prompt::text("Enter the name of the block to insert")),
            (Some(_), Input::Text(t)) => match ctx.doc.block(t.trim()).filter(|b| !b.is_anonymous()).map(|b| b.name.clone()) {
                Some(name) => {
                    self.block = Some(name);
                    Step::Prompt(Prompt::new("Align block with object?", InputMode::Keyword).keywords(&[("Yes", "Y"), ("No", "N")]))
                }
                None => {
                    ctx.print(tf!("Block \"{}\" not found.", t.trim()));
                    self.ask()
                }
            },
            (Some(_), Input::Keyword(k)) => {
                self.align = k == "Y";
                self.ask()
            }
            (Some(id), Input::Value(v)) => {
                let pts = if self.divide {
                    if !(2.0..=32767.0).contains(&v) || v.fract() != 0.0 {
                        ctx.print("Enter a whole number from 2 to 32767.");
                        return self.ask();
                    }
                    let k = v as usize;
                    points_along(ctx.doc, id, |len, closed| (usize::from(!closed)..k).map(|i| len * i as f64 / k as f64).collect())
                } else {
                    if v <= 0.0 {
                        ctx.print("The length must be positive.");
                        return self.ask();
                    }
                    points_along(ctx.doc, id, |len, _| {
                        let k = ((len / v) * (1.0 + 1e-9)).floor().min(32767.0) as usize;
                        (1..=k).map(|i| v * i as f64).filter(|d| *d <= len * (1.0 + 1e-9)).collect()
                    })
                };
                let count = pts.len();
                for (p, angle) in pts {
                    let kind = match &self.block {
                        Some(b) => {
                            let mut ins = Insert::new(b, p);
                            ins.rotation = if self.align { angle } else { 0.0 };
                            if let Some(def) = ctx.doc.block(b) {
                                ins.attributes = def.attributes_for(&ins, &[]);
                            }
                            EntityKind::Insert(ins)
                        }
                        None => EntityKind::Point(PointEnt { pos: p }),
                    };
                    let e = ctx.doc.new_entity(kind);
                    ctx.doc.add(e);
                }
                ctx.print(if self.block.is_some() { tf!("{} blocks inserted.", count) } else { tf!("{} points created.", count) });
                Step::Done
            }
            _ => Step::Done,
        }
    }
}

// ------------------------------------------------------------------ DRAWORDER

/// DRAWORDER: brings objects to the front or sends them to the back.
#[derive(Default)]
pub struct DrawOrderCmd {
    ids: Vec<EntityId>,
    /// Reference objects being selected: "A" above, "U" under.
    near: String,
}

impl DrawOrderCmd {
    fn ask(&self) -> Step {
        Step::Prompt(Prompt::new("Enter object ordering option", InputMode::Keyword).keywords(&[("Above objects", "A"), ("Under objects", "U"), ("Front", "F"), ("Back", "B")]))
    }
}

impl Command for DrawOrderCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        self.ids = ctx.take_selection();
        if self.ids.is_empty() { Step::Prompt(Prompt::select("Select objects")) } else { self.ask() }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::SelectionDone if !self.near.is_empty() => {
                let reference = std::mem::take(ctx.selection);
                ctx.doc.reorder_near(&self.ids, &reference, self.near == "A");
                Step::Done
            }
            Input::SelectionDone => {
                self.ids = ctx.take_selection();
                if self.ids.is_empty() { Step::Done } else { self.ask() }
            }
            Input::Keyword(k) if k == "A" || k == "U" => {
                self.near = k;
                ctx.selection.clear();
                Step::Prompt(Prompt::select("Select reference objects"))
            }
            Input::Keyword(k) if !self.ids.is_empty() => {
                ctx.doc.reorder(&self.ids, k == "F");
                Step::Done
            }
            _ => Step::Done,
        }
    }
}

// ------------------------------------------------------------------ OVERKILL

/// What identifies duplicates: properties and geometry (a line whichever its direction).
fn same_object(a: &Entity, b: &Entity) -> bool {
    let props = a.layer.eq_ignore_ascii_case(&b.layer)
        && a.color == b.color
        && a.linetype.eq_ignore_ascii_case(&b.linetype)
        && a.linetype_scale == b.linetype_scale
        && a.lineweight == b.lineweight;
    props
        && match (&a.kind, &b.kind) {
            (EntityKind::Line(x), EntityKind::Line(y)) => {
                let eq = |p: Point2, q: Point2| p.approx_eq(q, 1e-6);
                (eq(x.start, y.start) && eq(x.end, y.end)) || (eq(x.start, y.end) && eq(x.end, y.start))
            }
            (x, y) => x == y,
        }
}

/// Duplicates and zero-length lines among `ids` (the first of each is kept).
pub fn duplicates(doc: &Document, ids: &[EntityId]) -> Vec<EntityId> {
    let mut items: Vec<(EntityId, &Entity)> = ids.iter().filter_map(|id| Some((*id, doc.entity(*id)?))).collect();
    items.sort_by_key(|(id, _)| doc.entity_position(*id));
    let mut out = vec![];
    // Sorted by extents, so that only neighbours are compared.
    let mut order: Vec<usize> = (0..items.len()).collect();
    let key = |i: usize| doc.bbox_of(items[i].0).min;
    order.sort_by(|a, b| key(*a).x.total_cmp(&key(*b).x).then(a.cmp(b)));
    let mut removed = HashSet::new();
    for (k, &i) in order.iter().enumerate() {
        if let EntityKind::Line(l) = &items[i].1.kind
            && l.start.distance(l.end) < 1e-9
        {
            removed.insert(i);
        }
        for &j in &order[k + 1..] {
            if key(j).x - key(i).x > 1e-6 {
                break;
            }
            let (first, last) = (i.min(j), i.max(j));
            if !removed.contains(&first) && !removed.contains(&last) && same_object(items[first].1, items[last].1) {
                removed.insert(last);
            }
        }
    }
    out.extend(items.iter().enumerate().filter(|(i, _)| removed.contains(i)).map(|(_, (id, _))| *id));
    out
}

/// Collinear lines with the same properties that overlap or touch: the line that takes
/// their place and those to delete.
pub fn collinear(doc: &Document, ids: &[EntityId]) -> Vec<(EntityId, Line, Vec<EntityId>)> {
    const TOL: f64 = 1e-6;
    struct L<'a> {
        id: EntityId,
        e: &'a Entity,
        a: Point2,
        b: Point2,
        angle: f64,
        offset: f64,
    }
    let ext = ids.iter().fold(draftwork_geom::BBox::EMPTY, |b, id| b.union(&doc.bbox_of(*id)));
    let mut lines: Vec<L> = ids
        .iter()
        .filter_map(|id| {
            let e = doc.entity(*id)?;
            let EntityKind::Line(l) = &e.kind else { return None };
            // Always in the same direction: to the right, or up when vertical.
            let d = l.end - l.start;
            let flip = d.x < -1e-9 || (d.x.abs() <= 1e-9 && d.y < 0.0);
            let (a, b) = if flip { (l.end, l.start) } else { (l.start, l.end) };
            if a.distance(b) < TOL {
                return None;
            }
            let u = (b - a).normalize();
            let v = a - ext.center();
            Some(L { id: *id, e, a, b, angle: (b - a).angle(), offset: u.x * v.y - u.y * v.x })
        })
        .collect();
    // Near in angle and offset (rounded), then along the line.
    let key = |l: &L| ((l.angle * 1e6).round() as i64, (l.offset * 1e4).round() as i64);
    let layer = |l: &L| l.e.layer.to_uppercase();
    lines.sort_by(|p, q| key(p).cmp(&key(q)).then_with(|| layer(p).cmp(&layer(q))).then(p.a.x.total_cmp(&q.a.x)).then(p.a.y.total_cmp(&q.a.y)));
    let mut out: Vec<(EntityId, Line, Vec<EntityId>)> = vec![];
    let mut used = vec![false; lines.len()];
    for i in 0..lines.len() {
        if used[i] {
            continue;
        }
        let first = &lines[i];
        let u = (first.b - first.a).normalize();
        let (mut end, mut gone) = (first.b, vec![]);
        for j in i + 1..lines.len() {
            let l = &lines[j];
            if key(l) != key(first) || layer(l) != layer(first) {
                break;
            }
            let along = |p: Point2| (p - first.a).dot(u);
            if along(l.a) > along(end) + TOL {
                break;
            }
            let off = |p: Point2| (u.x * (p.y - first.a.y) - u.y * (p.x - first.a.x)).abs();
            let props = l.e.color == first.e.color
                && l.e.linetype.eq_ignore_ascii_case(&first.e.linetype)
                && l.e.linetype_scale == first.e.linetype_scale
                && l.e.lineweight == first.e.lineweight;
            if used[j] || !props || off(l.a) > TOL || off(l.b) > TOL {
                continue;
            }
            used[j] = true;
            gone.push(l.id);
            if along(l.b) > along(end) {
                end = l.b;
            }
        }
        if !gone.is_empty() {
            out.push((first.id, Line::new(first.a, end), gone));
        }
    }
    out
}

/// Arcs with the same center, radius and properties that overlap or touch: the object
/// that takes their place (an arc, or a circle when they go all round) and those to
/// delete. Arcs on a circle of the same kind go into the circle.
pub fn overlapping_arcs(doc: &Document, ids: &[EntityId]) -> Vec<(EntityId, EntityKind, Vec<EntityId>)> {
    const TOL: f64 = 1e-6;
    const ANG: f64 = 1e-9;
    let props = |a: &Entity, b: &Entity| {
        a.color == b.color && a.linetype.eq_ignore_ascii_case(&b.linetype) && a.linetype_scale == b.linetype_scale && a.lineweight == b.lineweight
    };
    let round = |v: f64| (v / TOL).round() as i64;
    // Same layer, center and radius (rounded); then the same properties.
    let mut groups: std::collections::HashMap<(String, i64, i64, i64), Vec<Vec<(EntityId, &Entity)>>> = Default::default();
    for id in ids {
        let Some(e) = doc.entity(*id) else { continue };
        let (c, r) = match &e.kind {
            EntityKind::Arc(a) => (a.center, a.radius),
            EntityKind::Circle(c) => (c.center, c.radius),
            _ => continue,
        };
        let lists = groups.entry((e.layer.to_uppercase(), round(c.x), round(c.y), round(r))).or_default();
        match lists.iter_mut().find(|l| props(l[0].1, e)) {
            Some(l) => l.push((*id, e)),
            None => lists.push(vec![(*id, e)]),
        }
    }
    let mut out = vec![];
    let mut groups: Vec<_> = groups.into_values().flatten().filter(|l| l.len() > 1).collect();
    // In the order of the drawing, as the first object of each group is kept.
    groups.iter_mut().for_each(|l| l.sort_by_key(|(id, _)| doc.entity_position(*id)));
    groups.sort_by_key(|l| doc.entity_position(l[0].0));
    for list in groups {
        if let Some((circle, _)) = list.iter().find(|(_, e)| matches!(e.kind, EntityKind::Circle(_))) {
            // The circle stays (duplicate circles are taken by the duplicates).
            let gone: Vec<EntityId> = list.iter().filter(|(_, e)| matches!(e.kind, EntityKind::Arc(_))).map(|(id, _)| *id).collect();
            if !gone.is_empty() {
                out.push((*circle, doc.entity(*circle).unwrap().kind.clone(), gone));
            }
            continue;
        }
        // Spans from the start angle, counter-clockwise, sorted by their start.
        let mut spans: Vec<(f64, f64, Vec<EntityId>, Arc)> = list
            .iter()
            .filter_map(|(id, e)| {
                let EntityKind::Arc(a) = &e.kind else { return None };
                let s = a.start_angle.rem_euclid(TAU);
                let mut sweep = (a.end_angle - a.start_angle).rem_euclid(TAU);
                if sweep < ANG {
                    sweep = TAU;
                }
                Some((s, s + sweep, vec![*id], *a))
            })
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f64, f64, Vec<EntityId>, Arc)> = vec![];
        for s in spans {
            match merged.last_mut() {
                Some(m) if s.0 <= m.1 + ANG => {
                    m.1 = m.1.max(s.1);
                    m.2.extend(s.2);
                }
                _ => merged.push(s),
            }
        }
        // The last one may go on past the full turn into the first.
        if merged.len() > 1 && merged.last().unwrap().1 - TAU >= merged[0].0 - ANG {
            let last = merged.pop().unwrap();
            let first = &mut merged[0];
            first.1 = (first.1 + TAU).max(last.1);
            first.0 = last.0;
            first.2.extend(last.2);
        }
        for (s, e, mut members, arc) in merged {
            if members.len() < 2 {
                continue;
            }
            // The first in the drawing takes the place of the others.
            members.sort_by_key(|id| doc.entity_position(*id));
            let keep = members.remove(0);
            let kind = if e - s >= TAU - ANG {
                EntityKind::Circle(Circle { center: arc.center, radius: arc.radius })
            } else {
                EntityKind::Arc(Arc { start_angle: s.rem_euclid(TAU), end_angle: e.rem_euclid(TAU), ..arc })
            };
            out.push((keep, kind, members));
        }
    }
    out
}

/// OVERKILL: removes duplicate objects and lines without length, and joins the
/// collinear lines and the arcs that overlap or touch.
#[derive(Default)]
pub struct OverkillCmd;

impl OverkillCmd {
    fn run(ctx: &mut Ctx, ids: Vec<EntityId>) -> Step {
        let dup = duplicates(ctx.doc, &ids);
        for id in &dup {
            ctx.doc.erase(*id);
        }
        ctx.print(tf!("{} duplicates deleted.", dup.len()));
        let mut joined = 0;
        for (id, line, gone) in collinear(ctx.doc, &ids) {
            for g in &gone {
                ctx.doc.erase(*g);
            }
            joined += gone.len();
            ctx.doc.modify(id, |e| e.kind = EntityKind::Line(line));
        }
        ctx.print(tf!("{} collinear lines joined.", joined));
        let ids: Vec<EntityId> = ids.into_iter().filter(|id| ctx.doc.entity(*id).is_some()).collect();
        let mut arcs = 0;
        for (id, kind, gone) in overlapping_arcs(ctx.doc, &ids) {
            for g in &gone {
                ctx.doc.erase(*g);
            }
            arcs += gone.len();
            ctx.doc.modify(id, |e| e.kind = kind);
        }
        if arcs > 0 {
            ctx.print(tf!("{} overlapping arcs joined.", arcs));
        }
        Step::Done
    }
}

impl Command for OverkillCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        let ids = ctx.take_selection();
        if ids.is_empty() { Step::Prompt(Prompt::select("Select objects")) } else { Self::run(ctx, ids) }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::SelectionDone => {
                let ids = ctx.take_selection();
                Self::run(ctx, ids)
            }
            _ => Step::Done,
        }
    }
}

// ------------------------------------------------------------------ PEDIT

/// The same polyline from its end to its start.
pub fn reversed(p: &Polyline) -> Polyline {
    let k = p.vertices.len();
    let mut out = Polyline { vertices: Vec::with_capacity(k), closed: p.closed, frame: None };
    for i in (0..k).rev() {
        // The segment leaving this vertex now is the one that arrived at it.
        let seg = &p.vertices[(i + k - 1) % k];
        out.vertices.push(PolyVertex { pos: p.vertices[i].pos, bulge: -seg.bulge, start_width: seg.end_width, end_width: seg.start_width });
    }
    out
}

/// PEDIT: close, open, join, width, reverse and straighten a polyline (lines and arcs
/// become polylines first).
#[derive(Default)]
pub struct PeditCmd {
    id: Option<EntityId>,
    joining: bool,
    width: bool,
    /// The vertex being edited, and what is asked for it ("I" insert, "M" move).
    vertex: Option<usize>,
    vertex_op: String,
}

/// The polyline through the same vertices made of pairs of tangent arcs.
pub fn fitted(p: &Polyline) -> Polyline {
    let pos: Vec<Point2> = p.vertices.iter().map(|v| v.pos).collect();
    let k = pos.len();
    if k < 3 {
        return p.clone();
    }
    // Direction at a vertex: that of the circle through it and its neighbours.
    let tangent = |a: Point2, b: Point2, c: Point2| {
        let (u, v) = (b - a, c - b);
        let (lu, lv) = (u.length(), v.length());
        if lu < 1e-12 || lv < 1e-12 { (c - a).normalize() } else { (u.normalize() * lv + v.normalize() * lu).normalize() }
    };
    let mirror = |t: Vec2, chord: Vec2| {
        let c = chord.normalize();
        (c * (2.0 * t.dot(c)) - t).normalize()
    };
    let dirs: Vec<Vec2> = (0..k)
        .map(|i| {
            if !p.closed && i == 0 {
                mirror(tangent(pos[0], pos[1], pos[2]), pos[1] - pos[0])
            } else if !p.closed && i == k - 1 {
                mirror(tangent(pos[k - 3], pos[k - 2], pos[k - 1]), pos[k - 1] - pos[k - 2])
            } else {
                tangent(pos[(i + k - 1) % k], pos[i], pos[(i + 1) % k])
            }
        })
        .collect();
    // Bulge of the arc leaving `a` along `t` and ending in `b`.
    let bulge = |a: Point2, t: Vec2, b: Point2| {
        let c = b - a;
        ((t.x * c.y - t.y * c.x).atan2(t.dot(c)) / 2.0).tan()
    };
    let mut out = Polyline { vertices: vec![], closed: p.closed, frame: None };
    for i in 0..k {
        let v = &p.vertices[i];
        if !p.closed && i == k - 1 {
            out.vertices.push(PolyVertex { bulge: 0.0, ..v.clone() });
            break;
        }
        let (a, b, ta, tb) = (pos[i], pos[(i + 1) % k], dirs[i], dirs[(i + 1) % k]);
        // Biarc with equal tangent lengths.
        let (c, s) = (b - a, ta + tb);
        let (cs, q) = (c.dot(s), 2.0 * (1.0 - ta.dot(tb)));
        let d = if q < 1e-9 { if cs.abs() < 1e-12 { 0.0 } else { c.dot(c) / (2.0 * cs) } } else { (-cs + (cs * cs + q * c.dot(c)).sqrt()) / q };
        let joint = (a + ta * d).lerp(b - tb * d, 0.5);
        let mid = (v.start_width + v.end_width) / 2.0;
        if d <= 1e-12 || !joint.x.is_finite() {
            out.vertices.push(PolyVertex { bulge: 0.0, ..v.clone() });
            continue;
        }
        out.vertices.push(PolyVertex { pos: a, bulge: bulge(a, ta, joint), start_width: v.start_width, end_width: mid });
        out.vertices.push(PolyVertex { pos: joint, bulge: -bulge(b, -tb, joint), start_width: mid, end_width: v.end_width });
    }
    out
}

/// The cubic B-spline that has the vertices as control points, as a polyline.
pub fn splined(p: &Polyline) -> Polyline {
    let k = p.vertices.len();
    if k < 3 {
        return p.clone();
    }
    let w = p.vertices[0].start_width;
    let mut pts: Vec<Point2> = p.vertices.iter().map(|v| v.pos).collect();
    let (degree, knots) = if p.closed {
        pts.extend_from_within(0..3);
        (3, (0..pts.len() + 4).map(|i| i as f64).collect())
    } else {
        let d = 3.min(k - 1);
        (d, draftwork_geom::spline::clamped_uniform_knots(k, d))
    };
    let mut t = draftwork_geom::spline::tessellate_nurbs(degree, &pts, &[], &knots, (pts.len() - degree) * 8);
    if p.closed {
        t.pop();
    }
    let mut out = Polyline::from_points(&t, p.closed);
    out.vertices.iter_mut().for_each(|v| (v.start_width, v.end_width) = (w, w));
    out
}

/// PEDIT Fit and Spline: from the frame, when the polyline is already a curve made
/// from one (as AutoCAD), else from its vertices; the frame is kept for Decurve.
pub fn refit(p: &mut Polyline, spline: bool) {
    let mut base = p.clone();
    if let Some(f) = p.frame() {
        base.vertices = f.vertices.clone();
    }
    base.frame = None;
    if base.vertices.len() < 3 {
        return;
    }
    *p = if spline { splined(&base) } else { fitted(&base) };
    p.set_frame(spline, base.vertices);
}

/// PEDIT Decurve: the frame of a fitted or splined polyline, else the same vertices
/// with straight segments.
pub fn decurved(p: &mut Polyline) {
    if let Some(f) = p.frame() {
        p.vertices = f.vertices.clone();
    }
    p.frame = None;
    p.vertices.iter_mut().for_each(|v| v.bulge = 0.0);
}

impl PeditCmd {
    fn options(&self, ctx: &Ctx) -> Step {
        let closed = self.id.and_then(|id| ctx.doc.entity(id)).is_some_and(|e| matches!(&e.kind, EntityKind::Polyline(p) if p.closed));
        let first = if closed { ("Open", "O") } else { ("Close", "C") };
        Step::Prompt(
            Prompt::new("Enter an option", InputMode::Keyword)
                .keywords(&[first, ("Join", "J"), ("Width", "W"), ("Edit vertex", "E"), ("Fit curve", "F"), ("Spline curve", "S"), ("Decurve", "D"), ("Reverse", "R")]),
        )
    }

    fn polyline<'a>(&self, doc: &'a Document) -> Option<&'a Polyline> {
        match doc.entity(self.id?).map(|e| &e.kind) {
            Some(EntityKind::Polyline(p)) => Some(p),
            _ => None,
        }
    }

    fn vertex_options(&mut self) -> Step {
        self.vertex_op.clear();
        Step::Prompt(Prompt::new("Enter a vertex editing option", InputMode::Keyword).keywords(&[
            ("Next", "N"),
            ("Previous", "P"),
            ("Insert vertex", "I"),
            ("Move vertex", "M"),
            ("Delete vertex", "D"),
            ("Break", "B"),
            ("Exit", "X"),
        ]))
    }

    /// An answer while a vertex is edited.
    fn vertex_input(&mut self, ctx: &mut Ctx, i: usize, input: Input) -> Step {
        let Some((k, closed)) = self.polyline(ctx.doc).map(|p| (p.vertices.len(), p.closed)) else { return Step::Done };
        match input {
            Input::Point(q) if self.vertex_op == "I" => {
                self.edit(ctx, |p| {
                    // The new vertex takes the rest of the segment, straight.
                    let w = p.vertices[i].end_width;
                    p.vertices[i].bulge = 0.0;
                    p.vertices.insert(i + 1, PolyVertex { pos: q, bulge: 0.0, start_width: w, end_width: w });
                });
            }
            Input::Point(q) if self.vertex_op == "M" => self.edit(ctx, |p| p.vertices[i].pos = q),
            Input::Keyword(o) => match o.as_str() {
                "N" if i + 1 < k => self.vertex = Some(i + 1),
                "N" if closed => self.vertex = Some(0),
                "P" if i > 0 => self.vertex = Some(i - 1),
                "P" if closed => self.vertex = Some(k - 1),
                "I" | "M" => {
                    let msg = if o == "I" { "Specify location for new vertex" } else { "Specify new location for marked vertex" };
                    self.vertex_op = o;
                    let base = self.polyline(ctx.doc).map(|p| p.vertices[i].pos).unwrap_or_default();
                    return Step::Prompt(Prompt::point(msg).with_base(base));
                }
                "D" if k > if closed { 3 } else { 2 } => {
                    self.edit(ctx, |p| {
                        p.vertices.remove(i);
                        let before = if i > 0 { i - 1 } else { p.vertices.len() - 1 };
                        p.vertices[before].bulge = 0.0;
                    });
                    self.vertex = Some(i.min(k - 2));
                }
                "D" => ctx.print("The polyline has too few vertices."),
                "B" => return self.break_at(ctx, i, k, closed),
                "X" => {
                    self.vertex = None;
                    return self.options(ctx);
                }
                _ => {}
            },
            Input::Enter if self.vertex_op.is_empty() => {
                self.vertex = None;
                return self.options(ctx);
            }
            _ => {}
        }
        self.vertex_options()
    }

    /// Two polylines from the marked vertex on (a closed one opens there).
    fn break_at(&mut self, ctx: &mut Ctx, i: usize, k: usize, closed: bool) -> Step {
        if !closed && (i == 0 || i + 1 == k) {
            ctx.print("The polyline cannot be broken at its ends.");
            return self.vertex_options();
        }
        let Some(mut e) = self.id.and_then(|id| ctx.doc.entity(id)).cloned() else { return Step::Done };
        let EntityKind::Polyline(p) = &mut e.kind else { return Step::Done };
        if closed {
            self.edit(ctx, |p| {
                p.vertices.rotate_left(i);
                let first = PolyVertex { bulge: 0.0, ..p.vertices[0].clone() };
                p.vertices.push(first);
                p.closed = false;
            });
            self.vertex = Some(0);
        } else {
            p.vertices.drain(..i);
            ctx.doc.add(e);
            self.edit(ctx, |p| {
                p.vertices.truncate(i + 1);
                p.vertices[i].bulge = 0.0;
            });
        }
        self.vertex_options()
    }

    fn edit(&self, ctx: &mut Ctx, f: impl FnOnce(&mut Polyline)) {
        let Some(id) = self.id else { return };
        ctx.doc.modify(id, |e| {
            if let EntityKind::Polyline(p) = &mut e.kind {
                f(p);
            }
        });
    }
}

impl Command for PeditCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::entity("Select polyline"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        let Some(id) = self.id else {
            let Input::Entity(id, _) = input else { return Step::Done };
            if ctx.doc.is_locked(id) {
                ctx.print("The object is on a locked layer.");
                return Step::Done;
            }
            let kind = ctx.doc.entity(id).map(|e| e.kind.clone());
            match kind {
                Some(EntityKind::Polyline(_)) => {}
                Some(k @ (EntityKind::Line(_) | EntityKind::Arc(_))) => {
                    let Some(p) = as_polyline(&k) else { return Step::Done };
                    ctx.doc.modify(id, |e| e.kind = EntityKind::Polyline(p));
                }
                _ => {
                    ctx.print("The object is not a polyline, a line or an arc.");
                    return Step::Done;
                }
            }
            self.id = Some(id);
            return self.options(ctx);
        };
        if let Some(i) = self.vertex {
            return self.vertex_input(ctx, i, input);
        }
        match input {
            Input::SelectionDone if self.joining => {
                self.joining = false;
                let others: Vec<EntityId> = ctx.take_selection().into_iter().filter(|o| *o != id).collect();
                let kinds: Vec<EntityKind> = std::iter::once(id).chain(others.iter().copied()).filter_map(|i| Some(ctx.doc.entity(i)?.kind.clone())).collect();
                let joined = crate::more2::join_kinds(&kinds).and_then(|k| as_polyline(&k));
                match joined.filter(|_| !others.is_empty()) {
                    Some(p) => {
                        for o in &others {
                            ctx.doc.erase(*o);
                        }
                        ctx.doc.modify(id, |e| e.kind = EntityKind::Polyline(p));
                        ctx.print(tf!("{} objects joined into 1.", others.len() + 1));
                    }
                    None => ctx.print("Cannot join: the objects must touch at their ends."),
                }
                self.options(ctx)
            }
            Input::Value(w) if self.width => {
                self.width = false;
                let w = w.max(0.0);
                self.edit(ctx, |p| {
                    for v in &mut p.vertices {
                        v.start_width = w;
                        v.end_width = w;
                    }
                    // The frame too: Decurve keeps the width.
                    if p.frame().is_some() {
                        let f = std::sync::Arc::make_mut(p.frame.as_mut().unwrap());
                        f.vertices.iter_mut().for_each(|v| (v.start_width, v.end_width) = (w, w));
                    }
                });
                self.options(ctx)
            }
            Input::Keyword(k) => {
                match k.as_str() {
                    "C" => self.edit(ctx, |p| {
                        p.closed = p.vertices.len() >= 3 || p.vertices.iter().any(|v| v.bulge != 0.0);
                        // A curve is made again from its frame, closed.
                        if let Some(spline) = p.frame().map(|f| f.spline) {
                            refit(p, spline);
                        }
                    }),
                    "O" => self.edit(ctx, |p| {
                        p.closed = false;
                        if let Some(spline) = p.frame().map(|f| f.spline) {
                            refit(p, spline);
                        }
                    }),
                    "D" => self.edit(ctx, decurved),
                    "F" => self.edit(ctx, |p| refit(p, false)),
                    "S" => self.edit(ctx, |p| refit(p, true)),
                    "E" => {
                        self.vertex = Some(0);
                        return self.vertex_options();
                    }
                    "R" => self.edit(ctx, |p| {
                        let open = !p.closed;
                        // The frame is turned round too.
                        let frame = p.frame().map(|f| (f.spline, reversed(&Polyline { vertices: f.vertices.clone(), closed: p.closed, frame: None }).vertices));
                        *p = reversed(p);
                        if let Some((spline, f)) = frame {
                            p.set_frame(spline, f);
                        }
                        // An open polyline has no segment leaving its last vertex.
                        if let Some(v) = p.vertices.last_mut().filter(|_| open) {
                            v.bulge = 0.0;
                        }
                    }),
                    "J" => {
                        self.joining = true;
                        ctx.selection.clear();
                        return Step::Prompt(Prompt::select("Select objects"));
                    }
                    "W" => {
                        self.width = true;
                        return Step::Prompt(Prompt::value("Specify new width for all segments"));
                    }
                    _ => {}
                }
                self.options(ctx)
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        let Some((p, i)) = self.polyline(doc).zip(self.vertex).filter(|(p, i)| *i < p.vertices.len()) else { return vec![] };
        let at = p.vertices[i].pos;
        // A cross on the marked vertex, sized on the polyline.
        let r = EntityKind::Polyline(p.clone()).local_bbox();
        let s = r.width().max(r.height()) / 60.0;
        let mark = |dx: f64, dy: f64| ghost(Line::new(at - Vec2::new(dx, dy), at + Vec2::new(dx, dy)));
        let mut out = vec![mark(s, s), mark(s, -s)];
        let mut q = p.clone();
        match self.vertex_op.as_str() {
            "M" => q.vertices[i].pos = cursor,
            "I" => {
                q.vertices[i].bulge = 0.0;
                q.vertices.insert(i + 1, PolyVertex::new(cursor));
            }
            _ => return out,
        }
        out.push(ghost(q));
        out
    }
}

/// A line, an arc or a polyline as a polyline (PEDIT).
fn as_polyline(k: &EntityKind) -> Option<Polyline> {
    match k {
        EntityKind::Polyline(p) => Some(p.clone()),
        EntityKind::Line(l) => Some(Polyline::from_points(&[l.start, l.end], false)),
        EntityKind::Arc(a) => {
            let sweep = draftwork_geom::ccw_sweep(a.start_angle, a.end_angle);
            let at = |t: f64| a.center + Vec2::from_angle(t) * a.radius;
            Some(Polyline { vertices: vec![PolyVertex::with_bulge(at(a.start_angle), (sweep / 4.0).tan()), PolyVertex::new(at(a.end_angle))], closed: false, frame: None })
        }
        _ => None,
    }
}

// ------------------------------------------------------------------ FIND

/// Replaces `find` with `with` ignoring case; the number of replacements.
pub fn replace_text(s: &mut String, find: &str, with: &str) -> usize {
    if find.is_empty() {
        return 0;
    }
    let (chars, pat): (Vec<char>, Vec<char>) = (s.chars().collect(), find.chars().collect());
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let (mut out, mut i, mut count) = (String::with_capacity(s.len()), 0, 0);
    while i < chars.len() {
        if i + pat.len() <= chars.len() && pat.iter().enumerate().all(|(k, p)| same(chars[i + k], *p)) {
            out.push_str(with);
            i += pat.len();
            count += 1;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    *s = out;
    count
}

/// The editable strings of an entity.
fn texts_mut(k: &mut EntityKind) -> Vec<&mut String> {
    match k {
        EntityKind::Text(t) => vec![&mut t.value],
        EntityKind::MText(m) => vec![&mut m.value],
        EntityKind::Leader(l) => l.text.iter_mut().map(|m| &mut m.value).collect(),
        EntityKind::Table(t) => t.cells.iter_mut().collect(),
        EntityKind::Insert(i) => i.attributes.iter_mut().map(|a| &mut a.text.value).collect(),
        _ => vec![],
    }
}

/// FIND: replaces a text in the whole drawing space (texts, leaders, tables and
/// attribute values).
#[derive(Default)]
pub struct FindCmd {
    find: Option<String>,
}

impl Command for FindCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::text("Enter the text to find"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        let Input::Text(t) = input else { return Step::Done };
        let Some(find) = self.find.clone() else {
            if t.is_empty() {
                return Step::Done;
            }
            self.find = Some(t);
            return Step::Prompt(Prompt::text("Enter the replacement text"));
        };
        let ids: Vec<EntityId> = ctx.doc.entities().map(|e| e.id).collect();
        let (mut count, mut objects) = (0, 0);
        for id in ids {
            if ctx.doc.is_locked(id) {
                continue;
            }
            let Some(mut e) = ctx.doc.entity(id).cloned() else { continue };
            // An AutoCAD table becomes an editable one, if there is something to replace.
            if let Some(t) = ctx.doc.table_of(&e) {
                e.kind = EntityKind::Table(t);
            }
            let k: usize = texts_mut(&mut e.kind).into_iter().map(|s| replace_text(s, &find, &t)).sum();
            if k > 0 {
                ctx.doc.replace(id, e);
                count += k;
                objects += 1;
            }
        }
        ctx.print(tf!("{} occurrences replaced in {} objects.", count, objects));
        Step::Done
    }
}

// ------------------------------------------------------------------ SELECTSIMILAR

/// SELECTSIMILAR: selects the objects of the same type on the same layer (and, for
/// block references, of the same block).
#[derive(Default)]
pub struct SelectSimilarCmd;

impl SelectSimilarCmd {
    fn run(ctx: &mut Ctx, ids: Vec<EntityId>) -> Step {
        let key = |e: &Entity| {
            let block = if let EntityKind::Insert(i) = &e.kind { i.block.to_uppercase() } else { String::new() };
            (e.kind.type_name(), e.layer.to_uppercase(), block)
        };
        let keys: HashSet<_> = ids.iter().filter_map(|id| ctx.doc.entity(*id)).map(key).collect();
        *ctx.selection = ctx.doc.entities().filter(|e| ctx.doc.is_visible(e) && keys.contains(&key(e))).map(|e| e.id).collect();
        let k = ctx.selection.len();
        ctx.print(tf!("{} found", k));
        Step::Done
    }
}

impl Command for SelectSimilarCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        let ids = std::mem::take(ctx.selection);
        if ids.is_empty() { Step::Prompt(Prompt::select("Select objects")) } else { Self::run(ctx, ids) }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::SelectionDone => {
                let ids = std::mem::take(ctx.selection);
                Self::run(ctx, ids)
            }
            _ => Step::Done,
        }
    }
}

// ------------------------------------------------------------------ LAYISO / LAYUNISO

/// LAYISO: turns off every layer but those of the selected objects.
#[derive(Default)]
pub struct LayIsoCmd;

impl LayIsoCmd {
    fn run(ctx: &mut Ctx) -> Step {
        let keep: HashSet<String> = std::mem::take(ctx.selection).iter().filter_map(|id| Some(ctx.doc.entity(*id)?.layer.to_uppercase())).collect();
        if keep.is_empty() {
            return Step::Done;
        }
        let off: Vec<_> = ctx.doc.layers.iter().filter(|l| l.on && !keep.contains(&l.name.to_uppercase())).cloned().collect();
        ctx.vars.isolated = off.iter().map(|l| l.name.clone()).collect();
        for mut l in off {
            l.on = false;
            ctx.doc.set_layer(l);
        }
        // The current layer must stay visible.
        if !keep.contains(&ctx.doc.header.current_layer.to_uppercase())
            && let Some(name) = ctx.doc.layers.iter().find(|l| keep.contains(&l.name.to_uppercase())).map(|l| l.name.clone())
        {
            ctx.doc.header.current_layer = name;
        }
        ctx.requests.push(Request::Regen);
        ctx.print(tf!("{} layers isolated.", keep.len()));
        Step::Done
    }
}

impl Command for LayIsoCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        if ctx.selection.is_empty() { Step::Prompt(Prompt::select("Select objects on the layers to isolate")) } else { Self::run(ctx) }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::SelectionDone => Self::run(ctx),
            _ => Step::Done,
        }
    }
}

/// LAYUNISO: turns on again the layers LAYISO turned off.
#[derive(Default)]
pub struct LayUnisoCmd;

impl Command for LayUnisoCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        for name in std::mem::take(&mut ctx.vars.isolated) {
            if let Some(mut l) = ctx.doc.layers.get(&name).cloned().filter(|l| !l.on) {
                l.on = true;
                ctx.doc.set_layer(l);
            }
        }
        ctx.requests.push(Request::Regen);
        ctx.print("Layers restored.");
        Step::Done
    }

    fn input(&mut self, _ctx: &mut Ctx, _input: Input) -> Step {
        Step::Done
    }
}

// ------------------------------------------------------------------ LAYMRG / LAYDEL

/// LAYMRG (moves the objects of a layer to another one, then deletes it) and LAYDEL
/// (deletes a layer with its objects). Both work in the model space only: in a layout
/// or in the block editor the objects of the rest of the drawing are not at hand.
#[derive(Default)]
pub struct LayDelCmd {
    merge: bool,
    layer: Option<String>,
    target: Option<String>,
}

impl LayDelCmd {
    pub fn merge() -> Self {
        Self { merge: true, ..Default::default() }
    }

    fn confirm(&self, ctx: &mut Ctx) -> Step {
        let name = self.layer.clone().unwrap_or_default();
        match &self.target {
            Some(t) => ctx.print(tf!("Layer \"{}\" will be merged into \"{}\" and deleted.", name, t)),
            None => ctx.print(tf!("Layer \"{}\" and all its objects will be deleted.", name)),
        }
        Step::Prompt(Prompt::new("Do you wish to continue?", InputMode::Keyword).keywords(&[("Yes", "Y"), ("No", "N")]))
    }

    fn run(&self, ctx: &mut Ctx) {
        let Some(name) = &self.layer else { return };
        let ids: Vec<EntityId> = ctx.doc.entities().filter(|e| e.uses_layer(name)).map(|e| e.id).collect();
        for id in ids {
            match &self.target {
                Some(t) => {
                    ctx.doc.modify(id, |e| e.layers_mut().into_iter().filter(|l| l.eq_ignore_ascii_case(name)).for_each(|l| *l = t.clone()));
                }
                // A part of an object goes to layer 0: the object is on another one.
                None if ctx.doc.entity(id).is_some_and(|e| !e.layer.eq_ignore_ascii_case(name)) => {
                    ctx.doc.modify(id, |e| e.layers_mut().into_iter().filter(|l| l.eq_ignore_ascii_case(name)).for_each(|l| *l = "0".into()));
                }
                None => {
                    ctx.doc.erase(id);
                }
            }
        }
        // The objects in blocks and layouts follow.
        let target = self.target.clone();
        let result = ctx.doc.edit_tables(|d| {
            d.retain_block_entities(|e| {
                let own = e.layer.eq_ignore_ascii_case(name);
                let to = target.clone().unwrap_or_else(|| "0".into());
                e.layers_mut().into_iter().filter(|l| l.eq_ignore_ascii_case(name)).for_each(|l| *l = to.clone());
                !own || target.is_some()
            });
            d.delete_layer(name)
        });
        match result {
            Ok(()) => ctx.print(tf!("Layer \"{}\" deleted.", name)),
            Err(e) => ctx.print(e),
        }
        ctx.requests.push(Request::Regen);
    }
}

impl Command for LayDelCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        if ctx.vars.paper.is_some() || ctx.vars.block_editor.is_some() {
            ctx.print("This command works in the model space only.");
            return Step::Done;
        }
        Step::Prompt(Prompt::entity(if self.merge { "Select an object on the layer to merge" } else { "Select an object on the layer to delete" }))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Entity(id, _) => {
                let Some(name) = ctx.doc.entity(id).map(|e| e.layer.clone()) else { return Step::Done };
                if self.layer.is_some() {
                    if self.layer.as_ref().is_some_and(|l| l.eq_ignore_ascii_case(&name)) {
                        ctx.print("The target layer is the same.");
                        return Step::Done;
                    }
                    self.target = Some(name);
                    return self.confirm(ctx);
                }
                if name == "0" || name.eq_ignore_ascii_case(&ctx.doc.header.current_layer) {
                    ctx.print("Cannot delete layer 0 or the current layer");
                    return Step::Done;
                }
                self.layer = Some(name);
                if self.merge { Step::Prompt(Prompt::entity("Select an object on the target layer")) } else { self.confirm(ctx) }
            }
            Input::Keyword(k) if k == "Y" => {
                self.run(ctx);
                Step::Done
            }
            _ => Step::Done,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, default_registry};
    use std::f64::consts::PI;

    struct H {
        e: Engine,
        d: Document,
        s: Vec<EntityId>,
    }

    impl H {
        fn new() -> Self {
            Self { e: Engine::new(default_registry()), d: Document::new(), s: vec![] }
        }
        fn run(&mut self, t: &[&str]) {
            for t in t {
                self.e.text(t, Point2::new(1e4, 1e4), &mut self.d, &mut self.s, 0.1);
            }
        }
        fn click(&mut self, x: f64, y: f64) {
            self.e.point(Point2::new(x, y), &mut self.d, &mut self.s, 0.1);
        }
        fn ids(&self) -> Vec<EntityId> {
            self.d.entities().map(|e| e.id).collect()
        }
        fn said(&self, t: &str) -> bool {
            self.e.history.iter().any(|l| l.contains(t))
        }
    }

    #[test]
    fn areas() {
        // A square with a half-circle side: 100 + pi * 25 / 2.
        let mut p = Polyline::from_points(&[Point2::ZERO, Point2::new(10.0, 0.0), Point2::new(10.0, 10.0), Point2::new(0.0, 10.0)], true);
        p.vertices[1].bulge = 1.0;
        let (a, l) = object_area(&EntityKind::Polyline(p.clone())).unwrap();
        assert!((a - (100.0 + PI * 12.5)).abs() < 1e-9 && (l - (30.0 + PI * 5.0)).abs() < 1e-9, "{a} {l}");
        // The same bulge inwards, and the other direction of travel.
        p.vertices[1].bulge = -1.0;
        assert!((object_area(&EntityKind::Polyline(p.clone())).unwrap().0 - (100.0 - PI * 12.5)).abs() < 1e-9);
        let (ra, rl) = object_area(&EntityKind::Polyline(reversed(&p))).unwrap();
        assert!((ra - (100.0 - PI * 12.5)).abs() < 1e-9 && (rl - (30.0 + PI * 5.0)).abs() < 1e-9);
        let mut h = H::new();
        h.run(&["AREA", "0,0", "10,0", "10,10", "0,10", ""]);
        assert!(h.said("Area = 100.0000,  Perimeter = 40.0000"), "{:?}", h.e.history);
        // Add a square, subtract a smaller one.
        h.run(&["AREA", "A", "0,0", "10,0", "10,10", "0,10", "", "S", "0,0", "2,0", "2,2", "0,2", ""]);
        assert!(h.said("Total area = 96.0000"), "{:?}", h.e.history);
    }

    #[test]
    fn measure_and_divide() {
        let points = |h: &H| -> Vec<Point2> {
            h.d.entities()
                .filter_map(|e| match &e.kind {
                    EntityKind::Point(p) => Some(p.pos),
                    _ => None,
                })
                .collect()
        };
        let mut h = H::new();
        h.run(&["LINE", "0,0", "100,0", "", "DIVIDE"]);
        h.click(50.0, 0.0);
        h.run(&["4"]);
        assert_eq!(points(&h).iter().map(|p| p.x.round() as i32).collect::<Vec<_>>(), [25, 50, 75]);
        h.run(&["U"]);
        assert!(points(&h).is_empty(), "one undo step");
        h.run(&["MEASURE"]);
        h.click(50.0, 0.0);
        h.run(&["30"]);
        assert_eq!(points(&h).iter().map(|p| p.x.round() as i32).collect::<Vec<_>>(), [30, 60, 90]);
        // A closed object gets as many points as parts.
        let mut h = H::new();
        h.run(&["CIRCLE", "0,0", "10", "DIVIDE"]);
        h.click(10.0, 0.0);
        h.run(&["4"]);
        assert_eq!(points(&h).len(), 4);
    }

    #[test]
    fn draw_order_and_undo() {
        let mut h = H::new();
        h.run(&["CIRCLE", "0,0", "1", "CIRCLE", "10,0", "1", "CIRCLE", "20,0", "1"]);
        let ids = h.ids();
        h.s = vec![ids[0]];
        h.run(&["DRAWORDER", "F"]);
        assert_eq!(h.ids(), [ids[1], ids[2], ids[0]]);
        h.run(&["U"]);
        assert_eq!(h.ids(), ids);
        h.s = vec![ids[1], ids[2]];
        h.run(&["DRAWORDER", "B"]);
        assert_eq!(h.ids(), [ids[1], ids[2], ids[0]], "the relative order is kept");
        h.run(&["U"]);
        assert_eq!(h.ids(), ids);
    }

    #[test]
    fn overkill_keeps_one() {
        let mut h = H::new();
        h.run(&["LINE", "0,0", "10,0", "", "LINE", "10,0", "0,0", "", "LINE", "0,0", "10,1", "", "CIRCLE", "5,5", "2", "CIRCLE", "5,5", "2"]);
        let ids = h.ids();
        h.s = ids.clone();
        h.run(&["OVERKILL"]);
        assert_eq!(h.ids(), [ids[0], ids[2], ids[3]]);
    }

    #[test]
    fn pedit_operations() {
        let mut h = H::new();
        h.run(&["PLINE", "0,0", "10,0", "10,10", "", "PEDIT"]);
        h.click(5.0, 0.0);
        h.run(&["C", "W", "2", ""]);
        let pl = |h: &H| match &h.d.entities().next().unwrap().kind {
            EntityKind::Polyline(p) => p.clone(),
            _ => panic!(),
        };
        assert!(pl(&h).closed && pl(&h).vertices.iter().all(|v| v.start_width == 2.0));
        h.run(&["PEDIT"]);
        h.click(5.0, 0.0);
        h.run(&["O", "R", ""]);
        assert!(!pl(&h).closed && pl(&h).vertices[0].pos.approx_eq(Point2::new(10.0, 10.0), 1e-9));
        // A line becomes a polyline and joins another one.
        let mut h = H::new();
        h.run(&["LINE", "0,0", "10,0", "", "LINE", "10,0", "10,10", "", "PEDIT"]);
        h.click(5.0, 0.0);
        h.run(&["J"]);
        // The application collects the selection.
        h.s = vec![h.ids()[1]];
        h.run(&["", ""]);
        assert_eq!(h.d.entity_count(), 1, "{:?}", h.e.history);
        assert_eq!(pl(&h).vertices.len(), 3);
    }

    #[test]
    fn find_and_replace() {
        let mut s = "Vite M8, VITE m10".to_string();
        assert_eq!(replace_text(&mut s, "vite", "Screw"), 2);
        assert_eq!(s, "Screw M8, Screw m10");
        let mut h = H::new();
        h.d.add(Entity::new(Text::new(Point2::ZERO, 2.5, "Foro 8 mm")));
        h.run(&["FIND", "foro", "Hole"]);
        assert!(h.d.entities().any(|e| matches!(&e.kind, EntityKind::Text(t) if t.value == "Hole 8 mm")), "{:?}", h.e.history);
    }

    #[test]
    fn select_similar() {
        let mut h = H::new();
        h.run(&["CIRCLE", "0,0", "1", "LINE", "0,0", "9,0", "", "CIRCLE", "20,0", "3"]);
        let ids = h.ids();
        h.s = vec![ids[0]];
        h.run(&["SELECTSIMILAR"]);
        assert_eq!(h.s, [ids[0], ids[2]]);
    }

    #[test]
    fn layer_tools() {
        let mut h = H::new();
        let on = |h: &H, l: &str| h.d.layers.get(l).unwrap().on;
        for (l, x) in [("A", 0.0), ("B", 50.0)] {
            let mut e = Entity::new(Line::new(Point2::new(x, 0.0), Point2::new(x + 10.0, 0.0)));
            e.layer = l.into();
            h.d.add(e);
        }
        let ids = h.ids();
        h.s = vec![ids[0]];
        h.run(&["LAYISO"]);
        assert!(on(&h, "A") && !on(&h, "B") && !on(&h, "0"));
        h.run(&["LAYUNISO"]);
        assert!(on(&h, "B") && on(&h, "0"));
        h.d.header.current_layer = "0".into();
        h.run(&["LAYMRG"]);
        h.click(5.0, 0.0);
        h.click(55.0, 0.0);
        h.run(&["Y"]);
        assert!(h.d.layers.get("A").is_none() && h.d.entities().all(|e| e.layer == "B"), "{:?}", h.e.history);
        h.run(&["U"]);
        assert!(h.d.layers.get("A").is_some() && h.d.entity(ids[0]).unwrap().layer == "A");
        // LAYDEL answers: No keeps everything.
        h.run(&["LAYDEL"]);
        h.click(55.0, 0.0);
        h.run(&["N"]);
        assert_eq!(h.d.entity_count(), 2);
        h.run(&["LAYDEL"]);
        h.click(55.0, 0.0);
        h.run(&["Y"]);
        assert!(h.d.layers.get("B").is_none() && h.d.entity_count() == 1);
        // The objects in blocks are deleted too, and come back with one undo.
        let mut b = draftwork_core::Block::new("X", Point2::ZERO);
        b.entities.push(h.d.entity(ids[0]).unwrap().clone());
        h.d.insert_block(b);
        h.run(&["LAYDEL"]);
        h.click(5.0, 0.0);
        h.run(&["Y"]);
        assert!(h.d.layers.get("A").is_none() && h.d.entity_count() == 0);
        assert!(h.d.block("X").unwrap().entities.is_empty());
        h.run(&["U"]);
        assert!(h.d.layers.get("A").is_some() && h.d.entity_count() == 1 && h.d.block("X").unwrap().entities.len() == 1);
    }

    #[test]
    fn draw_order_near_objects() {
        let mut h = H::new();
        for i in 0..4 {
            h.d.add(Entity::new(Line::new(Point2::new(0.0, i as f64), Point2::new(5.0, i as f64))));
        }
        let id = h.ids();
        h.s = vec![id[0]];
        h.run(&["DRAWORDER", "A", "1,2", ""]);
        assert_eq!(h.ids(), [id[1], id[2], id[0], id[3]]);
        h.s = vec![id[3], id[0]];
        h.run(&["DRAWORDER", "U", "1,1", ""]);
        assert_eq!(h.ids(), [id[0], id[3], id[1], id[2]]);
        h.d.undo();
        h.d.undo();
        assert_eq!(h.ids(), id);
    }

    #[test]
    fn blocks_along_an_object() {
        let mut h = H::new();
        h.d.insert_block(draftwork_core::Block::new("B", Point2::ZERO));
        h.d.add(Entity::new(Line::new(Point2::ZERO, Point2::new(0.0, 10.0))));
        h.run(&["DIVIDE"]);
        h.click(0.0, 3.0);
        h.run(&["B", "B", "Y", "2"]);
        let EntityKind::Insert(i) = &h.d.entities().last().unwrap().kind else { panic!() };
        assert!(i.insert.approx_eq(Point2::new(0.0, 5.0), 1e-6) && (i.rotation - PI / 2.0).abs() < 1e-9);
    }

    #[test]
    fn overkill_joins_collinear_lines() {
        let mut h = H::new();
        let mut add = |a: (f64, f64), b: (f64, f64)| h.d.add(Entity::new(Line::new(Point2::new(a.0, a.1), Point2::new(b.0, b.1))));
        // Overlapping (one the other way round), touching, apart and parallel.
        add((1000.0, 0.0), (1010.0, 10.0));
        add((1015.0, 15.0), (1005.0, 5.0));
        add((1015.0, 15.0), (1020.0, 20.0));
        add((1021.0, 21.0), (1030.0, 30.0));
        add((1000.0, 1.0), (1010.0, 11.0));
        let v = add((0.0, 0.0), (0.0, 5.0));
        add((0.0, 9.0), (0.0, 4.0));
        h.s = h.ids();
        h.run(&["OVERKILL"]);
        assert_eq!(h.d.entity_count(), 4);
        let EntityKind::Line(l) = &h.d.entities().next().unwrap().kind else { panic!() };
        assert!(l.start.approx_eq(Point2::new(1000.0, 0.0), 1e-9) && l.end.approx_eq(Point2::new(1020.0, 20.0), 1e-9));
        assert!((h.d.bbox_of(v).height() - 9.0).abs() < 1e-9);
    }

    #[test]
    fn overkill_joins_overlapping_arcs() {
        let mut h = H::new();
        let deg = |d: f64| d.to_radians();
        // On a circle.
        let c = h.d.add(Entity::new(Circle { center: Point2::new(200.0, 0.0), radius: 5.0 }));
        let mut add = |cx: f64, r: f64, s: f64, e: f64| h.d.add(Entity::new(Arc { center: Point2::new(cx, 0.0), radius: r, start_angle: deg(s), end_angle: deg(e) }));
        // Overlapping and touching across 0°, one apart; another radius.
        let a = add(0.0, 10.0, 300.0, 20.0);
        add(0.0, 10.0, 10.0, 90.0);
        add(0.0, 10.0, 90.0, 120.0);
        let apart = add(0.0, 10.0, 150.0, 200.0);
        add(0.0, 12.0, 100.0, 150.0);
        // All round: a circle.
        let b = add(100.0, 5.0, 0.0, 200.0);
        add(100.0, 5.0, 180.0, 10.0);
        add(200.0, 5.0, 30.0, 60.0);
        h.s = h.ids();
        h.run(&["OVERKILL"]);
        assert_eq!(h.d.entity_count(), 5);
        let EntityKind::Arc(x) = &h.d.entity(a).unwrap().kind else { panic!() };
        assert!((x.start_angle - deg(300.0)).abs() < 1e-9 && (x.end_angle - deg(120.0)).abs() < 1e-9, "{x:?}");
        assert!(h.d.entity(apart).is_some());
        assert!(matches!(h.d.entity(b).unwrap().kind, EntityKind::Circle(_)));
        assert!(matches!(h.d.entity(c).unwrap().kind, EntityKind::Circle(_)));
        assert!(h.said("4 overlapping arcs joined"));
    }

    #[test]
    fn fit_is_smooth_and_passes_through_the_vertices() {
        for closed in [false, true] {
            let pts: Vec<Point2> = [(0.0, 0.0), (10.0, 5.0), (20.0, 0.0), (25.0, 12.0)].iter().map(|p| Point2::new(p.0, p.1)).collect();
            let f = fitted(&Polyline::from_points(&pts, closed));
            assert!(pts.iter().all(|p| f.vertices.iter().any(|v| v.pos.approx_eq(*p, 1e-9))));
            let k = f.segment_count();
            // The direction at the end of every arc is that at the start of the next.
            let dir = |i: usize, end: bool| {
                let (a, b) = f.segment(i);
                (b.pos - a.pos).angle() + if end { 2.0 } else { -2.0 } * a.bulge.atan()
            };
            for i in 0..if closed { k } else { k - 1 } {
                let d = dir(i, true) - dir((i + 1) % k, false);
                assert!((d / TAU - (d / TAU).round()).abs() < 1e-9, "{closed} {i} {d}");
            }
        }
        // Points on a circle give that circle.
        let pts: Vec<Point2> = (0..4).map(|i| Point2::new(3.0, 4.0) + Vec2::from_angle(i as f64 * PI / 2.0) * 7.0).collect();
        let (a, _) = object_area(&EntityKind::Polyline(fitted(&Polyline::from_points(&pts, true)))).unwrap();
        assert!((a - PI * 49.0).abs() < 1e-6, "{a}");
    }

    /// Decurve brings back the vertices a fitted or splined polyline was made from,
    /// also after a move or a reverse; not after its vertices are edited.
    #[test]
    fn decurve_brings_back_the_frame() {
        let pts: Vec<Point2> = [(0.0, 0.0), (10.0, 5.0), (20.0, 0.0), (30.0, 8.0)].iter().map(|p| Point2::new(p.0, p.1)).collect();
        let mut h = H::new();
        let id = h.d.add(Entity::new(Polyline::from_points(&pts, false)));
        let at = |h: &H| match &h.d.entity(id).unwrap().kind {
            EntityKind::Polyline(p) => (p.vertices.iter().map(|v| (v.pos.x.round(), v.pos.y.round())).collect::<Vec<_>>(), p.vertices.iter().all(|v| v.bulge == 0.0)),
            _ => panic!(),
        };
        let frame = |d: f64| (pts.iter().map(|p| (p.x + d, p.y)).collect::<Vec<_>>(), true);
        for option in ["F", "S"] {
            h.run(&["PEDIT"]);
            h.click(0.0, 0.0);
            // Fitted twice, then splined from the frame: the frame stays the same.
            h.run(&[option, "F", option, ""]);
            assert!(at(&h).0.len() > 4);
            h.run(&["PEDIT"]);
            h.click(0.0, 0.0);
            h.run(&["D", ""]);
            assert_eq!(at(&h), frame(0.0), "{option}");
        }
        // Moved and reversed.
        h.run(&["PEDIT"]);
        h.click(0.0, 0.0);
        h.run(&["S", ""]);
        h.d.transform_entities(&[id], &draftwork_geom::Affine2::translation(Vec2::new(100.0, 0.0)));
        h.run(&["PEDIT"]);
        h.click(100.0, 0.0);
        h.run(&["R", "D", ""]);
        let mut back = frame(100.0);
        back.0.reverse();
        assert_eq!(at(&h), back);
        // A vertex moved: Decurve straightens what is there.
        h.run(&["PEDIT"]);
        h.click(100.0, 0.0);
        h.run(&["F", ""]);
        let n = at(&h).0.len();
        h.d.modify(id, |e| {
            if let EntityKind::Polyline(p) = &mut e.kind {
                p.vertices[1].pos.y += 1.0;
            }
        });
        h.run(&["PEDIT"]);
        h.click(100.0, 0.0);
        h.run(&["D", ""]);
        assert_eq!(at(&h).0.len(), n);
        assert!(at(&h).1);
    }

    #[test]
    fn pedit_spline_and_vertices() {
        let pts: Vec<Point2> = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].iter().map(|p| Point2::new(p.0, p.1)).collect();
        let s = splined(&Polyline::from_points(&pts, false));
        assert!(s.vertices[0].pos.approx_eq(pts[0], 1e-9) && s.vertices.last().unwrap().pos.approx_eq(pts[3], 1e-9));
        let c = splined(&Polyline::from_points(&pts, true));
        assert!(c.closed && c.vertices.len() == 32 && !c.vertices[0].pos.approx_eq(c.vertices[31].pos, 1e-6));
        let mut h = H::new();
        let id = h.d.add(Entity::new(Polyline::from_points(&pts, false)));
        h.run(&["PEDIT"]);
        h.click(5.0, 0.0);
        h.run(&["E", "N", "I", "20,5", "N", "M", "21,5", "N", "D"]);
        let at = |h: &H, id| match &h.d.entity(id).unwrap().kind {
            EntityKind::Polyline(p) => p.vertices.iter().map(|v| (v.pos.x, v.pos.y)).collect::<Vec<_>>(),
            _ => panic!(),
        };
        assert_eq!(at(&h, id), [(0.0, 0.0), (10.0, 0.0), (21.0, 5.0), (0.0, 10.0)]);
        h.run(&["P", "B", "X", ""]);
        assert!(!h.e.is_active());
        assert_eq!(at(&h, id), [(0.0, 0.0), (10.0, 0.0), (21.0, 5.0)]);
        assert_eq!(at(&h, h.ids()[1]), [(21.0, 5.0), (0.0, 10.0)]);
        // A closed one opens at the vertex.
        let sq = h.d.add(Entity::new(Polyline::from_points(&pts.iter().map(|p| *p + Vec2::new(100.0, 0.0)).collect::<Vec<_>>(), true)));
        h.run(&["PEDIT"]);
        h.click(105.0, 0.0);
        h.run(&["E", "N", "B", "X", ""]);
        let v = at(&h, sq);
        assert!(v.len() == 5 && v[0] == v[4] && v[0] == (110.0, 0.0));
    }
}
