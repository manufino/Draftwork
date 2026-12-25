// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Dimension commands: linear, aligned, radius, diameter, jogged radius, angular,
//! arc length, continue, baseline.

use crate::engine::{Command, Ctx};
use crate::prompt::{Input, Prompt, Step};
use draftwork_core::dimension::{DimGeom, build};
use draftwork_core::entity::*;
use draftwork_core::{Document, Entity, EntityId};
use draftwork_geom::intersect::line_line;
use draftwork_geom::{Point2, Vec2};
use std::f64::consts::{FRAC_PI_2, PI};

/// Preview entities of a dimension definition.
fn preview_of(doc: &Document, g: &DimGeom) -> Vec<Entity> {
    build(&doc.current_dim_style(), g, None).entities
}

fn fmt_measure(doc: &Document, id: EntityId) -> String {
    fmt_measure_as(doc, id, "Dimension text = {}")
}

fn fmt_measure_as(doc: &Document, id: EntityId, label: &str) -> String {
    match doc.entity(id).map(|e| &e.kind) {
        Some(EntityKind::Dimension(d)) => draftwork_i18n::tf!(label, doc.current_dim_style().format(d.measurement)),
        _ => String::new(),
    }
}

// ------------------------------------------------------------------ DIMLINEAR / DIMALIGNED

#[derive(Default)]
pub struct DimLinearCmd {
    aligned: bool,
    p1: Option<Point2>,
    p2: Option<Point2>,
    /// Forced orientation: Some(0) horizontal, Some(π/2) vertical.
    forced: Option<f64>,
    select_object: bool,
}

impl DimLinearCmd {
    pub fn aligned() -> Self {
        Self { aligned: true, ..Default::default() }
    }

    fn geom(&self, cursor: Point2) -> Option<DimGeom> {
        let (p1, p2) = (self.p1?, self.p2?);
        let angle = if self.aligned {
            p1.angle_to(p2)
        } else if let Some(a) = self.forced {
            a
        } else {
            // AutoCAD rule: cursor above/below the points → horizontal, left/right → vertical.
            let (minx, maxx) = (p1.x.min(p2.x), p1.x.max(p2.x));
            let (miny, maxy) = (p1.y.min(p2.y), p1.y.max(p2.y));
            let out_x = if cursor.x < minx { minx - cursor.x } else if cursor.x > maxx { cursor.x - maxx } else { 0.0 };
            let out_y = if cursor.y < miny { miny - cursor.y } else if cursor.y > maxy { cursor.y - maxy } else { 0.0 };
            if out_x > out_y { FRAC_PI_2 } else { 0.0 }
        };
        Some(DimGeom::Linear { p1, p2, line_point: cursor, angle, aligned: self.aligned })
    }

    fn location_prompt(&self) -> Step {
        let p = Prompt::point("Specify dimension line location");
        Step::Prompt(if self.aligned { p } else { p.keywords(&[("Horizontal", "H"), ("Vertical", "V")]) })
    }
}

impl Command for DimLinearCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::point("Specify first extension line origin").with_default("select object"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Enter if self.p1.is_none() => {
                self.select_object = true;
                Step::Prompt(Prompt::entity("Select object to dimension"))
            }
            Input::Entity(id, _) if self.select_object => {
                let ends = match ctx.doc.entity(id).map(|e| e.kind.clone()) {
                    Some(EntityKind::Line(l)) => Some((l.start, l.end)),
                    Some(EntityKind::Arc(a)) => Some((a.start_point(), a.end_point())),
                    Some(EntityKind::Circle(c)) => Some((c.center.polar(PI, c.radius), c.center.polar(0.0, c.radius))),
                    _ => None,
                };
                match ends {
                    Some((a, b)) => {
                        self.p1 = Some(a);
                        self.p2 = Some(b);
                        self.location_prompt()
                    }
                    None => {
                        ctx.print("Select a line, an arc or a circle.");
                        Step::Prompt(Prompt::entity("Select object to dimension"))
                    }
                }
            }
            Input::Point(p) if self.p1.is_none() => {
                self.p1 = Some(p);
                Step::Prompt(Prompt::point("Specify second extension line origin").with_base(p))
            }
            Input::Point(p) if self.p2.is_none() => {
                self.p2 = Some(p);
                self.location_prompt()
            }
            Input::Keyword(k) => {
                self.forced = Some(if k == "V" { FRAC_PI_2 } else { 0.0 });
                self.location_prompt()
            }
            Input::Point(p) => {
                if let Some(g) = self.geom(p) {
                    let id = ctx.doc.create_dimension(g);
                    ctx.vars.last_dim = Some(id);
                    ctx.print(fmt_measure(ctx.doc, id));
                }
                Step::Done
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        self.geom(cursor).map(|g| preview_of(doc, &g)).unwrap_or_default()
    }
}

// ------------------------------------------------------------------ DIMRADIUS / DIMDIAMETER

#[derive(Default)]
pub struct DimRadiusCmd {
    diameter: bool,
    circle: Option<(Point2, f64)>,
}

impl DimRadiusCmd {
    pub fn diameter() -> Self {
        Self { diameter: true, circle: None }
    }

    fn geom(&self, p: Point2) -> Option<DimGeom> {
        let (center, radius) = self.circle?;
        Some(if self.diameter {
            DimGeom::Diameter { center, radius, text_point: p, chord: None }
        } else {
            DimGeom::Radius { center, radius, text_point: p, chord: None }
        })
    }
}

impl Command for DimRadiusCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::entity("Select an arc or a circle"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Entity(id, _) => {
                self.circle = match ctx.doc.entity(id).map(|e| e.kind.clone()) {
                    Some(EntityKind::Circle(c)) => Some((c.center, c.radius)),
                    Some(EntityKind::Arc(a)) => Some((a.center, a.radius)),
                    _ => None,
                };
                if self.circle.is_none() {
                    ctx.print("The selected object is not an arc or a circle.");
                    return Step::Prompt(Prompt::entity("Select an arc or a circle"));
                }
                Step::Prompt(Prompt::point("Specify dimension line location").with_base(self.circle.unwrap().0))
            }
            Input::Point(p) => {
                if let Some(g) = self.geom(p) {
                    let id = ctx.doc.create_dimension(g);
                    ctx.print(fmt_measure(ctx.doc, id));
                }
                Step::Done
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        self.geom(cursor).map(|g| preview_of(doc, &g)).unwrap_or_default()
    }
}

// ------------------------------------------------------------------ DIMJOGGED

/// DIMJOGGED: the radius of a large arc or circle, drawn from a center chosen nearer,
/// with a jog (AutoCAD LARGE_RADIAL_DIMENSION).
#[derive(Default)]
pub struct DimJoggedCmd {
    circle: Option<(Point2, f64)>,
    shown: Option<Point2>,
    text: Option<Point2>,
}

impl DimJoggedCmd {
    fn geom(&self, p: Point2) -> Option<DimGeom> {
        let (center, radius) = self.circle?;
        let shown = self.shown?;
        let text_point = self.text.unwrap_or(p);
        let dir = (text_point - center).normalize();
        let chord = center + if dir.length() > 0.0 { dir } else { Vec2::X } * radius;
        // Until it is placed, the jog halfway.
        let jog = if self.text.is_some() { p } else { shown.midpoint(chord) };
        Some(DimGeom::JoggedRadius { center, chord, shown, jog, text_point })
    }
}

impl Command for DimJoggedCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::entity("Select an arc or a circle"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Entity(id, _) => {
                self.circle = match ctx.doc.entity(id).map(|e| e.kind.clone()) {
                    Some(EntityKind::Circle(c)) => Some((c.center, c.radius)),
                    Some(EntityKind::Arc(a)) => Some((a.center, a.radius)),
                    _ => None,
                };
                if self.circle.is_none() {
                    ctx.print("The selected object is not an arc or a circle.");
                    return Step::Prompt(Prompt::entity("Select an arc or a circle"));
                }
                Step::Prompt(Prompt::point("Specify center location override"))
            }
            Input::Point(p) if self.shown.is_none() => {
                self.shown = Some(p);
                if let Some((_, r)) = self.circle {
                    ctx.print(draftwork_i18n::tf!("Dimension text = {}", ctx.doc.current_dim_style().format(r)));
                }
                Step::Prompt(Prompt::point("Specify dimension line location").with_base(p))
            }
            Input::Point(p) if self.text.is_none() => {
                self.text = Some(p);
                Step::Prompt(Prompt::point("Specify jog location"))
            }
            Input::Point(p) => {
                if let Some(g) = self.geom(p) {
                    ctx.doc.create_dimension(g);
                }
                Step::Done
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        self.geom(cursor).map(|g| preview_of(doc, &g)).unwrap_or_default()
    }
}

// ------------------------------------------------------------------ DIMANGULAR

#[derive(Default)]
pub struct DimAngularCmd {
    first: Option<(Line, Point2)>,
    second: Option<(Line, Point2)>,
    arc: Option<(Point2, f64, f64)>,
}

impl DimAngularCmd {
    /// Vertex and the pair of rays enclosing the cursor direction.
    fn geom(&self, p: Point2) -> Option<DimGeom> {
        if let Some((c, a1, a2)) = self.arc {
            return Some(DimGeom::Angular { vertex: c, a1, a2, arc_point: p });
        }
        let (l1, _) = self.first?;
        let (l2, _) = self.second?;
        draftwork_core::dimension::angular_between([l1.start, l1.end], [l2.start, l2.end], p)
    }
}

impl Command for DimAngularCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::entity("Select arc or first line"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Entity(id, p) => {
                match ctx.doc.entity(id).map(|e| e.kind.clone()) {
                    Some(EntityKind::Arc(a)) if self.first.is_none() => {
                        self.arc = Some((a.center, a.start_angle, a.end_angle));
                        return Step::Prompt(Prompt::point("Specify dimension arc line location"));
                    }
                    Some(k) if line_at(&k, p).is_some() => {
                        let l = line_at(&k, p).unwrap();
                        if self.first.is_none() {
                            self.first = Some((l, p));
                            return Step::Prompt(Prompt::entity("Select second line"));
                        }
                        self.second = Some((l, p));
                        let a = self.first.unwrap().0;
                        if line_line(a.start, a.end, l.start, l.end).is_none() {
                            ctx.print("The lines are parallel.");
                            return Step::Done;
                        }
                        return Step::Prompt(Prompt::point("Specify dimension arc line location"));
                    }
                    _ => ctx.print("Select a line or an arc."),
                }
                Step::Prompt(Prompt::entity(if self.first.is_none() { "Select arc or first line" } else { "Select second line" }))
            }
            Input::Point(p) => {
                // Between two lines: tied to them, as AutoCAD does.
                let id = match (self.first, self.second) {
                    (Some((a, _)), Some((b, _))) => ctx.doc.create_line_angle([a.start, a.end], [b.start, b.end], p),
                    _ => self.geom(p).map(|g| ctx.doc.create_dimension(g)),
                };
                if let Some(id) = id {
                    ctx.print(fmt_measure_as(ctx.doc, id, "Angle = {}"));
                }
                Step::Done
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        self.geom(cursor).map(|g| preview_of(doc, &g)).unwrap_or_default()
    }
}

/// A line, or the straight segment of a polyline nearest to `p`.
fn line_at(kind: &EntityKind, p: Point2) -> Option<Line> {
    match kind {
        EntityKind::Line(l) => Some(*l),
        EntityKind::Polyline(pl) => (0..pl.segment_count())
            .filter_map(|i| {
                let (v1, v2) = pl.segment(i);
                if v1.bulge.abs() > 1e-12 || v1.pos == v2.pos {
                    return None;
                }
                let d = v2.pos - v1.pos;
                let t = ((p - v1.pos).dot(d) / d.dot(d)).clamp(0.0, 1.0);
                Some((p.distance(v1.pos + d * t), Line { start: v1.pos, end: v2.pos }))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1),
        _ => None,
    }
}

// ------------------------------------------------------------------ DIMARC

/// The arc of an arc or of the arc segment of a polyline nearest to `p`: center,
/// radius, start and end angle (counter-clockwise).
fn arc_at(kind: &EntityKind, p: Point2) -> Option<(Point2, f64, f64, f64)> {
    match kind {
        EntityKind::Arc(a) => Some((a.center, a.radius, a.start_angle, a.end_angle)),
        EntityKind::Polyline(pl) => {
            let dist = |i: usize| {
                let (v1, v2) = pl.segment(i);
                match draftwork_geom::arc::bulge_to_arc(v1.pos, v2.pos, v1.bulge) {
                    Some((c, r, start, sweep)) => {
                        let inside = draftwork_geom::normalize_angle(((p - c).angle() - start) * sweep.signum()) <= sweep.abs();
                        if inside { (p.distance(c) - r).abs() } else { p.distance(v1.pos).min(p.distance(v2.pos)) }
                    }
                    None => {
                        let d = v2.pos - v1.pos;
                        let t = if d.length() > 0.0 { ((p - v1.pos).dot(d) / d.dot(d)).clamp(0.0, 1.0) } else { 0.0 };
                        p.distance(v1.pos + d * t)
                    }
                }
            };
            let i = (0..pl.segment_count()).min_by(|a, b| dist(*a).total_cmp(&dist(*b)))?;
            let (v1, v2) = pl.segment(i);
            let (c, r, start, sweep) = draftwork_geom::arc::bulge_to_arc(v1.pos, v2.pos, v1.bulge)?;
            Some(if sweep > 0.0 { (c, r, start, start + sweep) } else { (c, r, start + sweep, start) })
        }
        _ => None,
    }
}

/// DIMARC: the length of an arc, of all of it or of a part (AutoCAD ARC_DIMENSION).
#[derive(Default)]
pub struct DimArcCmd {
    arc: Option<(Point2, f64, f64, f64)>,
    /// The ends of a partial dimension, as angles.
    part: Option<(f64, f64)>,
    /// First point of a partial dimension being picked.
    first: Option<f64>,
    picking: bool,
    leader: bool,
}

impl DimArcCmd {
    fn geom(&self, p: Point2) -> Option<DimGeom> {
        let (center, radius, a1, a2) = self.arc?;
        let (a1, a2) = self.part.unwrap_or((a1, a2));
        Some(DimGeom::ArcLength { center, radius, a1, a2, arc_point: p, partial: self.part.is_some(), leader: self.leader })
    }

    fn location(&self) -> Step {
        let Some((c, _, a1, a2)) = self.arc else { return Step::Done };
        let (a1, a2) = self.part.unwrap_or((a1, a2));
        // A leader only for arcs of more than a right angle, as AutoCAD offers it.
        let mut kws = vec![("Partial", "P")];
        if draftwork_geom::ccw_sweep(a1, a2) > FRAC_PI_2 {
            kws.push(if self.leader { ("No leader", "N") } else { ("Leader", "L") });
        }
        Step::Prompt(Prompt::point("Specify arc length dimension location").keywords(&kws).with_base(c))
    }

    /// Angle of `p` on the arc, kept between its ends.
    fn on_arc(&self, p: Point2) -> Option<f64> {
        let (c, _, a1, a2) = self.arc?;
        let sweep = draftwork_geom::ccw_sweep(a1, a2);
        let t = draftwork_geom::normalize_angle((p - c).angle() - a1);
        // Outside the arc: the nearer end.
        let t = if t <= sweep { t } else if t - sweep < 2.0 * PI - t { sweep } else { 0.0 };
        Some(a1 + t)
    }
}

impl Command for DimArcCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::entity("Select arc or polyline arc segment"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Entity(id, p) => {
                self.arc = ctx.doc.entity(id).and_then(|e| arc_at(&e.kind, p));
                if self.arc.is_none() {
                    ctx.print("The selected object is not an arc or a polyline arc segment.");
                    return Step::Prompt(Prompt::entity("Select arc or polyline arc segment"));
                }
                self.location()
            }
            Input::Keyword(k) if k == "P" => {
                self.picking = true;
                self.first = None;
                Step::Prompt(Prompt::point("Specify first point for arc length dimension"))
            }
            Input::Keyword(k) if k == "L" || k == "N" => {
                self.leader = k == "L";
                self.location()
            }
            Input::Point(p) if self.picking => {
                let Some(t) = self.on_arc(p) else { return Step::Done };
                let Some(first) = self.first else {
                    self.first = Some(t);
                    return Step::Prompt(Prompt::point("Specify second point for arc length dimension"));
                };
                self.picking = false;
                // From the end nearer the start of the arc.
                let a1 = self.arc.map(|a| a.2).unwrap_or(0.0);
                let from = |a: f64| draftwork_geom::normalize_angle(a - a1);
                self.part = Some(if from(first) <= from(t) { (first, t) } else { (t, first) });
                self.location()
            }
            Input::Point(p) => {
                if let Some(g) = self.geom(p) {
                    let id = ctx.doc.create_dimension(g);
                    ctx.print(fmt_measure(ctx.doc, id));
                }
                Step::Done
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        if self.picking {
            return vec![];
        }
        self.geom(cursor).map(|g| preview_of(doc, &g)).unwrap_or_default()
    }
}

// ------------------------------------------------------------------ DIMCONTINUE / DIMBASELINE

/// Continued or baseline linear dimensions starting from the last one.
#[derive(Default)]
pub struct DimContinueCmd {
    baseline: bool,
    /// (fixed first point, previous second point, dimension line point, angle, aligned).
    state: Option<(Point2, Point2, Point2, f64, bool)>,
    count: usize,
}

impl DimContinueCmd {
    pub fn baseline() -> Self {
        Self { baseline: true, ..Default::default() }
    }

    fn load(&mut self, doc: &Document, id: EntityId) -> bool {
        if let Some(EntityKind::Dimension(d)) = doc.entity(id).map(|e| &e.kind) {
            if matches!(d.dim_type, DimensionType::Linear | DimensionType::Aligned) {
                let angle = if d.dim_type == DimensionType::Aligned { d.def_point2.angle_to(d.def_point3) } else { d.rotation };
                self.state = Some((d.def_point2, d.def_point3, d.definition_point, angle, d.dim_type == DimensionType::Aligned));
                return true;
            }
        }
        false
    }

    fn geom(&self, doc: &Document, p: Point2) -> Option<DimGeom> {
        let (first, prev, line_pt, angle, aligned) = self.state?;
        if self.baseline {
            // Each baseline dimension is offset by DIMDLI away from the measured points.
            let st = doc.current_dim_style();
            let n = Vec2::from_angle(angle).perp();
            let side = (line_pt - first).dot(n).signum();
            let off = n * side * st.baseline_spacing * st.scale * (self.count as f64 + 1.0);
            Some(DimGeom::Linear { p1: first, p2: p, line_point: line_pt + off, angle, aligned })
        } else {
            Some(DimGeom::Linear { p1: prev, p2: p, line_point: line_pt, angle, aligned })
        }
    }

    fn next_prompt(&self) -> Step {
        Step::Prompt(Prompt::point("Specify second extension line origin").with_default("Done"))
    }
}

impl Command for DimContinueCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        if let Some(id) = ctx.vars.last_dim {
            if self.load(ctx.doc, id) {
                return self.next_prompt();
            }
        }
        Step::Prompt(Prompt::entity("Select base linear dimension"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Entity(id, _) => {
                if self.load(ctx.doc, id) {
                    self.next_prompt()
                } else {
                    ctx.print("Select a linear or aligned dimension.");
                    Step::Prompt(Prompt::entity("Select base linear dimension"))
                }
            }
            Input::Point(p) => {
                if let Some(g) = self.geom(ctx.doc, p) {
                    let id = ctx.doc.create_dimension(g);
                    ctx.print(fmt_measure(ctx.doc, id));
                    ctx.vars.last_dim = Some(id);
                    if let Some(s) = self.state.as_mut() {
                        s.1 = p;
                    }
                    self.count += 1;
                }
                self.next_prompt()
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        self.geom(doc, cursor).map(|g| preview_of(doc, &g)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use crate::{Engine, default_registry};
    use draftwork_core::{Document, EntityKind};
    use draftwork_geom::Point2;

    #[test]
    fn linear_then_continue() {
        let mut e = Engine::new(default_registry());
        let mut d = Document::new();
        let mut s = vec![];
        let c = Point2::ZERO;
        for t in ["DLI", "0,0", "100,0", "50,-20", "DCO", "150,0", "250,0", ""] {
            e.text(t, c, &mut d, &mut s, 0.1);
        }
        let dims: Vec<f64> = d
            .entities()
            .filter_map(|x| match &x.kind {
                EntityKind::Dimension(dm) => Some(dm.measurement),
                _ => None,
            })
            .collect();
        assert_eq!(dims, vec![100.0, 50.0, 100.0]);
    }

    /// DIMJOGGED: the radius of a circle from a shown center, with the jog halfway
    /// between the two lines.
    #[test]
    fn jogged_radius_dimension() {
        use draftwork_core::entity::Circle;
        use draftwork_core::{DimensionType, Entity};
        let mut e = Engine::new(default_registry());
        let mut d = Document::new();
        let mut s = vec![];
        d.add(Entity::new(Circle { center: Point2::ZERO, radius: 50.0 }));
        for t in ["DJO", "50,0", "80,-20", "60,20", "70,0"] {
            e.text(t, Point2::ZERO, &mut d, &mut s, 0.1);
        }
        let dims: Vec<_> = d
            .entities()
            .filter_map(|x| match &x.kind {
                EntityKind::Dimension(dm) if dm.dim_type == DimensionType::JoggedRadius => Some(dm.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(dims.len(), 1);
        let dm = &dims[0];
        let near = |a: Point2, b: Point2| a.distance(b) < 1e-3;
        assert!((dm.measurement - 50.0).abs() < 1e-9);
        // As AutoCAD makes it from the same points.
        assert!(near(dm.def_point2, Point2::new(47.43416, 15.81139)) && near(dm.def_point3, Point2::new(80.0, -20.0)), "{dm:?}");
        assert!(near(dm.def_point4, Point2::new(70.0, 0.0)) && near(dm.text_mid_point, Point2::new(60.0, 20.0)), "{dm:?}");
        // The jog of the drawing, as AutoCAD draws it.
        let lines: Vec<_> = d
            .block(&dm.block)
            .unwrap()
            .entities
            .iter()
            .filter_map(|x| match &x.kind {
                EntityKind::Line(l) => Some(l.clone()),
                _ => None,
            })
            .collect();
        assert!(lines.iter().any(|l| near(l.start, Point2::new(56.0, -28.0)) && near(l.end, Point2::new(84.0, 28.0))));
    }

    /// DIMARC: a whole arc, a part of it with a leader, the arc segment of a polyline.
    #[test]
    fn arc_length_dimensions() {
        use draftwork_core::entity::{Arc, Polyline};
        use draftwork_core::{DimensionType, Entity};
        use std::f64::consts::PI;
        let mut e = Engine::new(default_registry());
        let mut d = Document::new();
        let mut s = vec![];
        d.add(Entity::new(Arc { center: Point2::ZERO, radius: 10.0, start_angle: 0.0, end_angle: PI }));
        let mut pl = Polyline::from_points(&[Point2::new(20.0, 0.0), Point2::new(40.0, 0.0), Point2::new(60.0, 0.0)], false);
        pl.vertices[0].bulge = 1.0;
        d.add(Entity::new(pl));
        let c = Point2::ZERO;
        let on = |a: f64| format!("{},{}", 10.0 * f64::cos(a.to_radians()), 10.0 * f64::sin(a.to_radians()));
        let steps = ["DAR".to_string(), "0,10".into(), "0,15".into(), "DAR".into(), "0,10".into(), "P".into(), on(150.0), on(30.0), "L".into(), "0,20".into(), "DAR".into(), "30,-10".into(), "30,-15".into()];
        for t in &steps {
            e.text(t, c, &mut d, &mut s, 0.1);
        }
        let dims: Vec<_> = d
            .entities()
            .filter_map(|x| match &x.kind {
                EntityKind::Dimension(dm) if dm.dim_type == DimensionType::ArcLength => Some(((dm.measurement * 1000.0).round() as i64, dm.arc_partial, dm.arc_leader)),
                _ => None,
            })
            .collect();
        let mm = |v: f64| (v * 1000.0).round() as i64;
        assert_eq!(dims, vec![(mm(10.0 * PI), false, false), (mm(10.0 * PI * 2.0 / 3.0), true, true), (mm(10.0 * PI), false, false)]);
    }
}
