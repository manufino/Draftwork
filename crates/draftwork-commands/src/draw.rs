// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Drawing commands.

use crate::engine::{Command, Ctx};
use crate::prompt::{Input, InputMode, Prompt, Step};
use draftwork_core::entity::*;
use draftwork_core::{Document, Entity, EntityId};
use draftwork_geom::{Point2, Vec2, arc_from_3_points, normalize_angle, sweep_to_bulge};
use std::f64::consts::{PI, TAU};

/// Temporary entity used for previews.
pub fn ghost(kind: impl Into<EntityKind>) -> Entity {
    Entity::new(kind)
}

fn fmt(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Value from a Value/Point input (distance from the base point).
fn value_from(input: &Input, base: Point2) -> Option<f64> {
    match input {
        Input::Value(v) => Some(*v),
        Input::Point(p) => Some(p.distance(base)),
        _ => None,
    }
}

// ------------------------------------------------------------------ LINE

#[derive(Default)]
pub struct LineCmd {
    first: Option<Point2>,
    last: Option<Point2>,
    created: Vec<(EntityId, Point2)>,
}

impl LineCmd {
    fn next_prompt(&self) -> Step {
        let mut p = Prompt::point("Specify next point").with_base(self.last.unwrap());
        p = if self.created.len() >= 2 {
            p.keywords(&[("Close", "C"), ("Undo", "U")])
        } else {
            p.keywords(&[("Undo", "U")])
        };
        Step::Prompt(p)
    }
}

impl Command for LineCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::point("Specify first point"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Point(p) => {
                match self.last {
                    None => self.first = Some(p),
                    Some(last) if last.distance(p) > 0.0 => {
                        let id = ctx.doc.add(ctx.doc.new_entity(Line::new(last, p)));
                        self.created.push((id, last));
                    }
                    Some(_) => {}
                }
                self.last = Some(p);
                self.next_prompt()
            }
            Input::Keyword(k) if k == "U" => {
                match self.created.pop() {
                    Some((id, start)) => {
                        ctx.doc.erase(id);
                        self.last = Some(start);
                        self.next_prompt()
                    }
                    None => {
                        self.first = None;
                        self.last = None;
                        ctx.print("All segments have already been undone.");
                        Step::Prompt(Prompt::point("Specify first point"))
                    }
                }
            }
            Input::Keyword(k) if k == "C" => {
                if let (Some(last), Some(first)) = (self.last, self.first) {
                    ctx.doc.add(ctx.doc.new_entity(Line::new(last, first)));
                }
                Step::Done
            }
            Input::Enter => Step::Done,
            _ => match self.last {
                Some(_) => self.next_prompt(),
                None => Step::Prompt(Prompt::point("Specify first point")),
            },
        }
    }

    fn preview(&self, _doc: &Document, cursor: Point2) -> Vec<Entity> {
        self.last.map(|l| vec![ghost(Line::new(l, cursor))]).unwrap_or_default()
    }
}

// ------------------------------------------------------------------ PLINE

#[derive(Default)]
pub struct PlineCmd {
    verts: Vec<PolyVertex>,
    arc_mode: bool,
    width: f64,
    state: PlineState,
}

#[derive(Default, PartialEq)]
enum PlineState {
    #[default]
    Start,
    Next,
    Width,
}

impl PlineCmd {
    fn last(&self) -> Point2 {
        self.verts.last().unwrap().pos
    }

    /// Tangent direction at the end of the last segment.
    fn end_tangent(&self) -> Vec2 {
        let n = self.verts.len();
        if n < 2 {
            return Vec2::X;
        }
        let a = self.verts[n - 2];
        let b = self.verts[n - 1];
        let chord = (b.pos - a.pos).normalize();
        let sweep = 4.0 * a.bulge.atan();
        chord.rotate(sweep / 2.0)
    }

    fn bulge_to(&self, end: Point2) -> f64 {
        let start = self.last();
        let t = self.end_tangent();
        let c = end - start;
        if c.length() == 0.0 {
            return 0.0;
        }
        let phi = t.cross(c).atan2(t.dot(c));
        (phi / 2.0).tan()
    }

    fn next_prompt(&self) -> Step {
        let closable = self.verts.len() >= 2;
        let p = if self.arc_mode {
            let mut kws = vec![("Line", "L")];
            if closable {
                kws.push(("Close", "C"));
            }
            kws.push(("Undo", "U"));
            kws.push(("Width", "W"));
            Prompt::point("Specify endpoint of arc").keywords(&kws)
        } else {
            let mut kws = vec![("Arc", "A")];
            if closable {
                kws.push(("Close", "C"));
            }
            kws.push(("Undo", "U"));
            kws.push(("Width", "W"));
            Prompt::point("Specify next point").keywords(&kws)
        };
        Step::Prompt(p.with_base(self.last()))
    }

    fn polyline(&self, closed: bool) -> Polyline {
        Polyline { vertices: self.verts.clone(), closed, frame: None }
    }

    fn finish(&mut self, ctx: &mut Ctx, closed: bool) -> Step {
        if self.verts.len() >= 2 {
            let mut pl = self.polyline(closed);
            if !closed {
                if let Some(v) = pl.vertices.last_mut() {
                    v.bulge = 0.0;
                }
            }
            ctx.doc.add(ctx.doc.new_entity(pl));
        }
        Step::Done
    }
}

impl Command for PlineCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        self.width = ctx.vars.pline_width;
        Step::Prompt(Prompt::point("Specify start point"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        if self.state == PlineState::Width {
            if let Some(w) = value_from(&input, self.last()) {
                self.width = w.max(0.0);
                ctx.vars.pline_width = self.width;
                if let Some(v) = self.verts.last_mut() {
                    v.start_width = self.width;
                    v.end_width = self.width;
                }
            }
            self.state = PlineState::Next;
            return self.next_prompt();
        }
        match input {
            Input::Point(p) => {
                if self.state == PlineState::Start {
                    self.state = PlineState::Next;
                    ctx.print(draftwork_i18n::tf!("Current line width is {}", fmt(self.width)));
                } else if self.last().distance(p) == 0.0 {
                    return self.next_prompt();
                } else if self.arc_mode {
                    let b = self.bulge_to(p);
                    self.verts.last_mut().unwrap().bulge = b;
                }
                self.verts.push(PolyVertex {
                    pos: p,
                    bulge: 0.0,
                    start_width: self.width,
                    end_width: self.width,
                });
                self.next_prompt()
            }
            Input::Keyword(k) => match k.as_str() {
                "A" => {
                    self.arc_mode = true;
                    self.next_prompt()
                }
                "L" => {
                    self.arc_mode = false;
                    self.next_prompt()
                }
                "C" => {
                    if self.arc_mode && self.verts.len() >= 2 {
                        let first = self.verts[0].pos;
                        let b = self.bulge_to(first);
                        self.verts.last_mut().unwrap().bulge = b;
                    }
                    self.finish(ctx, true)
                }
                "U" => {
                    if self.verts.len() > 1 {
                        self.verts.pop();
                        self.verts.last_mut().unwrap().bulge = 0.0;
                        self.next_prompt()
                    } else {
                        self.verts.clear();
                        self.state = PlineState::Start;
                        Step::Prompt(Prompt::point("Specify start point"))
                    }
                }
                "W" => {
                    self.state = PlineState::Width;
                    Step::Prompt(
                        Prompt::value("Specify width")
                            .with_default(fmt(self.width))
                            .with_base(self.last()),
                    )
                }
                _ => self.next_prompt(),
            },
            Input::Enter => self.finish(ctx, false),
            _ => {
                if self.verts.is_empty() {
                    Step::Prompt(Prompt::point("Specify start point"))
                } else {
                    self.next_prompt()
                }
            }
        }
    }

    fn cancel(&mut self, ctx: &mut Ctx) {
        // As in AutoCAD, ESC keeps the polyline drawn so far.
        let _ = self.finish(ctx, false);
    }

    fn preview(&self, _doc: &Document, cursor: Point2) -> Vec<Entity> {
        if self.verts.is_empty() || self.state == PlineState::Start {
            return vec![];
        }
        let mut pl = self.polyline(false);
        if self.arc_mode {
            pl.vertices.last_mut().unwrap().bulge = self.bulge_to(cursor);
        }
        pl.vertices.push(PolyVertex { pos: cursor, bulge: 0.0, start_width: self.width, end_width: self.width });
        vec![ghost(pl)]
    }
}

// ------------------------------------------------------------------ CIRCLE

#[derive(Default)]
pub struct CircleCmd {
    state: CircleState,
    pts: Vec<Point2>,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum CircleState {
    #[default]
    Center,
    Radius,
    Diameter,
    TwoPoint,
    ThreePoint,
}

impl CircleCmd {
    fn center_prompt() -> Step {
        Step::Prompt(
            Prompt::point("Specify center point for circle")
                .keywords(&[("3P", "3P"), ("2P", "2P")]),
        )
    }
}

impl Command for CircleCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Self::center_prompt()
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        use CircleState::*;
        match (self.state, input) {
            (Center, Input::Point(p)) => {
                self.pts = vec![p];
                self.state = Radius;
                Step::Prompt(
                    Prompt::value("Specify radius of circle")
                        .keywords(&[("Diameter", "D")])
                        .with_default(fmt(ctx.vars.circle_radius))
                        .with_base(p),
                )
            }
            (Center, Input::Keyword(k)) if k == "3P" => {
                self.state = ThreePoint;
                self.pts.clear();
                Step::Prompt(Prompt::point("Specify first point on circle"))
            }
            (Center, Input::Keyword(k)) if k == "2P" => {
                self.state = TwoPoint;
                self.pts.clear();
                Step::Prompt(Prompt::point("Specify first end point of circle's diameter"))
            }
            (Radius, Input::Keyword(k)) if k == "D" => {
                self.state = Diameter;
                Step::Prompt(
                    Prompt::value("Specify diameter of circle")
                        .with_default(fmt(ctx.vars.circle_radius * 2.0))
                        .with_base(self.pts[0]),
                )
            }
            (Radius | Diameter, inp) => {
                let c = self.pts[0];
                let mut r = match inp {
                    Input::Enter => Some(if self.state == Diameter {
                        ctx.vars.circle_radius * 2.0
                    } else {
                        ctx.vars.circle_radius
                    }),
                    other => value_from(&other, c),
                };
                if self.state == Diameter {
                    r = r.map(|d| d / 2.0);
                }
                match r {
                    Some(r) if r > 0.0 => {
                        ctx.vars.circle_radius = r;
                        ctx.doc.add(ctx.doc.new_entity(Circle { center: c, radius: r }));
                        Step::Done
                    }
                    _ => {
                        ctx.print("Value must be positive and nonzero.");
                        Step::Prompt(Prompt::value("Specify radius of circle").with_base(c))
                    }
                }
            }
            (TwoPoint, Input::Point(p)) => {
                self.pts.push(p);
                if self.pts.len() == 2 {
                    let c = self.pts[0].midpoint(p);
                    let r = self.pts[0].distance(p) / 2.0;
                    if r > 0.0 {
                        ctx.doc.add(ctx.doc.new_entity(Circle { center: c, radius: r }));
                    }
                    Step::Done
                } else {
                    Step::Prompt(
                        Prompt::point("Specify second end point of circle's diameter").with_base(p),
                    )
                }
            }
            (ThreePoint, Input::Point(p)) => {
                self.pts.push(p);
                match self.pts.len() {
                    1 => Step::Prompt(Prompt::point("Specify second point on circle").with_base(p)),
                    2 => Step::Prompt(Prompt::point("Specify third point on circle").with_base(p)),
                    _ => {
                        match draftwork_geom::circle_from_3_points(self.pts[0], self.pts[1], p) {
                            Some((c, r)) => {
                                ctx.doc.add(ctx.doc.new_entity(Circle { center: c, radius: r }));
                            }
                            None => ctx.print("The points are collinear: cannot create the circle."),
                        }
                        Step::Done
                    }
                }
            }
            (_, Input::Enter) => Step::Done,
            _ => Self::center_prompt(),
        }
    }

    fn preview(&self, _doc: &Document, cursor: Point2) -> Vec<Entity> {
        use CircleState::*;
        match self.state {
            Radius if !self.pts.is_empty() => vec![ghost(Circle {
                center: self.pts[0],
                radius: self.pts[0].distance(cursor).max(1e-9),
            })],
            Diameter => vec![ghost(Circle {
                center: self.pts[0],
                radius: (self.pts[0].distance(cursor) / 2.0).max(1e-9),
            })],
            TwoPoint if self.pts.len() == 1 => vec![ghost(Circle {
                center: self.pts[0].midpoint(cursor),
                radius: (self.pts[0].distance(cursor) / 2.0).max(1e-9),
            })],
            ThreePoint if self.pts.len() == 2 => {
                draftwork_geom::circle_from_3_points(self.pts[0], self.pts[1], cursor)
                    .map(|(c, r)| vec![ghost(Circle { center: c, radius: r })])
                    .unwrap_or_default()
            }
            _ => vec![],
        }
    }
}

// ------------------------------------------------------------------ ARC

#[derive(Default)]
pub struct ArcCmd {
    state: ArcState,
    start: Option<Point2>,
    second: Option<Point2>,
    center: Option<Point2>,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum ArcState {
    #[default]
    Start,
    Second,
    End,
    CenterFirst,
    CenterStart,
    CenterEnd,
}

fn arc_center_start_end(c: Point2, s: Point2, e: Point2) -> Arc {
    Arc {
        center: c,
        radius: c.distance(s),
        start_angle: normalize_angle((s - c).angle()),
        end_angle: normalize_angle((e - c).angle()),
    }
}

impl Command for ArcCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::point("Specify start point of arc").keywords(&[("Center", "C")]))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        use ArcState::*;
        match (self.state, input) {
            (Start, Input::Point(p)) => {
                self.start = Some(p);
                self.state = Second;
                Step::Prompt(
                    Prompt::point("Specify second point of arc")
                        .keywords(&[("Center", "C")])
                        .with_base(p),
                )
            }
            (Start, Input::Keyword(_)) => {
                self.state = CenterFirst;
                Step::Prompt(Prompt::point("Specify center point of arc"))
            }
            (Second, Input::Keyword(_)) => {
                self.state = CenterEnd;
                Step::Prompt(Prompt::point("Specify center point of arc").with_base(self.start.unwrap()))
            }
            (Second, Input::Point(p)) => {
                self.second = Some(p);
                self.state = End;
                Step::Prompt(Prompt::point("Specify endpoint of arc").with_base(p))
            }
            (End, Input::Point(p)) => {
                match arc_from_3_points(self.start.unwrap(), self.second.unwrap(), p) {
                    Some(a) => {
                        ctx.doc.add(ctx.doc.new_entity(Arc {
                            center: a.center,
                            radius: a.radius,
                            start_angle: a.start_angle,
                            end_angle: a.end_angle,
                        }));
                    }
                    None => ctx.print("The points are collinear: cannot create the arc."),
                }
                Step::Done
            }
            (CenterFirst, Input::Point(p)) => {
                self.center = Some(p);
                self.state = CenterStart;
                Step::Prompt(Prompt::point("Specify start point of arc").with_base(p))
            }
            (CenterStart, Input::Point(p)) => {
                self.start = Some(p);
                self.state = CenterEnd;
                Step::Prompt(Prompt::point("Specify endpoint of arc").with_base(self.center.unwrap()))
            }
            (CenterEnd, Input::Point(p)) => {
                if self.center.is_none() {
                    // Start → center → end path.
                    self.center = Some(p);
                    return Step::Prompt(Prompt::point("Specify endpoint of arc").with_base(p));
                }
                let (c, s) = (self.center.unwrap(), self.start.unwrap());
                if c.distance(s) > 0.0 {
                    ctx.doc.add(ctx.doc.new_entity(arc_center_start_end(c, s, p)));
                }
                Step::Done
            }
            (_, Input::Enter) => Step::Done,
            _ => Step::Prompt(Prompt::point("Specify point")),
        }
    }

    fn preview(&self, _doc: &Document, cursor: Point2) -> Vec<Entity> {
        use ArcState::*;
        match self.state {
            End => arc_from_3_points(self.start.unwrap(), self.second.unwrap(), cursor)
                .map(|a| {
                    vec![ghost(Arc {
                        center: a.center,
                        radius: a.radius,
                        start_angle: a.start_angle,
                        end_angle: a.end_angle,
                    })]
                })
                .unwrap_or_default(),
            Second => vec![ghost(Line::new(self.start.unwrap(), cursor))],
            CenterStart => vec![ghost(Line::new(self.center.unwrap(), cursor))],
            CenterEnd => match (self.center, self.start) {
                (Some(c), Some(s)) if c.distance(s) > 0.0 => {
                    vec![ghost(arc_center_start_end(c, s, cursor)), ghost(Line::new(c, cursor))]
                }
                _ => vec![],
            },
            _ => vec![],
        }
    }
}

// ------------------------------------------------------------------ RECTANG

#[derive(Default)]
pub struct RectangCmd {
    first: Option<Point2>,
    /// The first point is the rectangle center (option "Center").
    centered: bool,
    /// Dimensions typed with the "Quote" option: (length, width).
    dims: Option<(f64, f64)>,
    stage: u8,
}

pub fn rectangle(a: Point2, b: Point2) -> Polyline {
    Polyline::from_points(&[a, Point2::new(b.x, a.y), b, Point2::new(a.x, b.y)], true)
}

impl RectangCmd {
    /// Rectangle variant that starts from the center point.
    pub fn centered() -> Self {
        Self { centered: true, ..Default::default() }
    }

    fn first_prompt(&self) -> Step {
        let msg = if self.centered { "Specify center point" } else { "Specify first corner point" };
        Step::Prompt(Prompt::point(msg).keywords(&[("Center", "C")]))
    }

    fn second_prompt(&self) -> Step {
        let a = self.first.unwrap();
        Step::Prompt(Prompt::point("Specify other corner point").keywords(&[("Dimensions", "D")]).with_base(a))
    }

    /// Opposite corners for a cursor position (handles center mode and fixed dimensions).
    fn corners(&self, cursor: Point2) -> Option<(Point2, Point2)> {
        let a = self.first?;
        let mut d = cursor - a;
        if let Some((l, w)) = self.dims {
            let sx = if d.x < 0.0 { -1.0 } else { 1.0 };
            let sy = if d.y < 0.0 { -1.0 } else { 1.0 };
            d = Vec2::new(sx * l, sy * w);
            if self.centered {
                d = d / 2.0;
            }
        }
        Some(if self.centered { (a - d, a + d) } else { (a, a + d) })
    }
}

impl Command for RectangCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        self.first_prompt()
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match (self.stage, input) {
            (0, Input::Keyword(_)) => {
                self.centered = !self.centered;
                self.first_prompt()
            }
            (0, Input::Point(p)) => {
                self.first = Some(p);
                self.stage = 1;
                self.second_prompt()
            }
            (1, Input::Keyword(_)) => {
                self.stage = 2;
                Step::Prompt(Prompt::value("Specify length for rectangles").with_default(ctx.vars.circle_radius))
            }
            (2, Input::Value(l)) if l > 0.0 => {
                self.dims = Some((l, 0.0));
                self.stage = 3;
                Step::Prompt(Prompt::value("Specify width for rectangles"))
            }
            (3, Input::Value(w)) if w > 0.0 => {
                self.dims = self.dims.map(|(l, _)| (l, w));
                self.stage = 1;
                // As in AutoCAD, the last click only chooses the quadrant.
                Step::Prompt(Prompt::point("Specify other corner point").with_base(self.first.unwrap()))
            }
            (1, Input::Point(b)) => {
                if let Some((p, q)) = self.corners(b) {
                    if (p.x - q.x).abs() > 0.0 && (p.y - q.y).abs() > 0.0 {
                        ctx.doc.add(ctx.doc.new_entity(rectangle(p, q)));
                    }
                }
                Step::Done
            }
            (_, Input::Enter) => Step::Done,
            (0, _) => self.first_prompt(),
            (1, _) => self.second_prompt(),
            _ => {
                ctx.print("Value must be positive and nonzero.");
                self.stage = 1;
                self.second_prompt()
            }
        }
    }

    fn preview(&self, _doc: &Document, cursor: Point2) -> Vec<Entity> {
        if self.stage != 1 {
            return vec![];
        }
        self.corners(cursor).map(|(a, b)| vec![ghost(rectangle(a, b))]).unwrap_or_default()
    }
}

// ------------------------------------------------------------------ POLYGON

#[derive(Default)]
pub struct PolygonCmd {
    sides: u32,
    center: Option<Point2>,
    inscribed: bool,
    stage: u8,
}

pub fn polygon(center: Point2, sides: u32, radius_pt: Point2, inscribed: bool) -> Polyline {
    let n = sides.max(3) as usize;
    let r = center.distance(radius_pt);
    let a0 = (radius_pt - center).angle();
    let step = TAU / n as f64;
    let (vr, off) = if inscribed { (r, 0.0) } else { (r / (PI / n as f64).cos(), step / 2.0) };
    let pts: Vec<Point2> = (0..n).map(|i| center.polar(a0 + off + step * i as f64, vr)).collect();
    Polyline::from_points(&pts, true)
}

impl Command for PolygonCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        self.sides = ctx.vars.polygon_sides;
        self.inscribed = ctx.vars.polygon_inscribed;
        Step::Prompt(Prompt::value("Enter number of sides").with_default(self.sides))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match self.stage {
            0 => {
                if let Input::Value(v) = input {
                    let n = v.round() as i64;
                    if !(3..=1024).contains(&n) {
                        ctx.print("Requires an integer between 3 and 1024.");
                        return self.start(ctx);
                    }
                    self.sides = n as u32;
                }
                ctx.vars.polygon_sides = self.sides;
                self.stage = 1;
                Step::Prompt(Prompt::point("Specify center of polygon"))
            }
            1 => match input {
                Input::Point(p) => {
                    self.center = Some(p);
                    self.stage = 2;
                    let def = if self.inscribed { "I" } else { "C" };
                    Step::Prompt(
                        Prompt::new("Enter an option", InputMode::Keyword)
                            .keywords(&[("Inscribed in circle", "I"), ("Circumscribed about circle", "C")])
                            .with_default(def),
                    )
                }
                Input::Enter => Step::Done,
                _ => Step::Prompt(Prompt::point("Specify center of polygon")),
            },
            2 => {
                if let Input::Keyword(k) = &input {
                    self.inscribed = k == "I";
                }
                ctx.vars.polygon_inscribed = self.inscribed;
                self.stage = 3;
                Step::Prompt(Prompt::value("Specify radius of circle").with_base(self.center.unwrap()))
            }
            _ => {
                let c = self.center.unwrap();
                let rp = match input {
                    Input::Point(p) => p,
                    Input::Value(v) => c + Point2::new(v, 0.0).rotate(if self.inscribed { 0.0 } else { PI / 2.0 }),
                    Input::Enter => return Step::Done,
                    _ => return Step::Prompt(Prompt::value("Specify radius of circle").with_base(c)),
                };
                if rp.distance(c) > 0.0 {
                    ctx.doc.add(ctx.doc.new_entity(polygon(c, self.sides, rp, self.inscribed)));
                }
                Step::Done
            }
        }
    }

    fn preview(&self, _doc: &Document, cursor: Point2) -> Vec<Entity> {
        match (self.stage, self.center) {
            (3, Some(c)) if c.distance(cursor) > 0.0 => {
                vec![ghost(polygon(c, self.sides, cursor, self.inscribed))]
            }
            _ => vec![],
        }
    }
}

// ------------------------------------------------------------------ ELLIPSE

#[derive(Default)]
pub struct EllipseCmd {
    by_center: bool,
    p1: Option<Point2>,
    p2: Option<Point2>,
}

impl EllipseCmd {
    /// Ellipse from the axis points and the distance to the other semi-axis.
    fn build(&self, other: f64) -> Option<Ellipse> {
        let (p1, p2) = (self.p1?, self.p2?);
        let (center, major) = if self.by_center { (p1, p2 - p1) } else { (p1.midpoint(p2), p2 - p1.midpoint(p2)) };
        let a = major.length();
        if a <= 0.0 || other <= 0.0 {
            return None;
        }
        let (major, ratio) = if other > a { (major.perp().normalize() * other, a / other) } else { (major, other / a) };
        Some(Ellipse { center, major_axis: major, ratio, start_param: 0.0, end_param: TAU })
    }

    fn center(&self) -> Point2 {
        if self.by_center { self.p1.unwrap() } else { self.p1.unwrap().midpoint(self.p2.unwrap()) }
    }
}

impl Command for EllipseCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::point("Specify axis endpoint of ellipse").keywords(&[("Center", "C")]))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Keyword(k) if k == "C" && self.p1.is_none() => {
                self.by_center = true;
                Step::Prompt(Prompt::point("Specify center of ellipse"))
            }
            Input::Point(p) if self.p1.is_none() => {
                self.p1 = Some(p);
                let msg = if self.by_center { "Specify endpoint of axis" } else { "Specify other endpoint of axis" };
                Step::Prompt(Prompt::point(msg).with_base(p))
            }
            Input::Point(p) if self.p2.is_none() => {
                self.p2 = Some(p);
                Step::Prompt(Prompt::value("Specify distance to other axis").with_base(self.center()))
            }
            Input::Point(_) | Input::Value(_) if self.p2.is_some() => {
                let d = value_from(&input, self.center()).unwrap_or(0.0);
                if let Some(e) = self.build(d) {
                    ctx.doc.add(ctx.doc.new_entity(e));
                }
                Step::Done
            }
            Input::Enter => Step::Done,
            _ => self.start(ctx),
        }
    }

    fn preview(&self, _doc: &Document, cursor: Point2) -> Vec<Entity> {
        match (self.p1, self.p2) {
            (Some(a), None) => vec![ghost(Line::new(a, cursor))],
            (Some(_), Some(_)) => {
                let c = self.center();
                self.build(c.distance(cursor)).map(|e| vec![ghost(e), ghost(Line::new(c, cursor))]).unwrap_or_default()
            }
            _ => vec![],
        }
    }
}

// ------------------------------------------------------------------ POINT

#[derive(Default)]
pub struct PointCmd;

impl Command for PointCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        ctx.print(draftwork_i18n::tf!("Current point modes: PDMODE={} PDSIZE={}", ctx.doc.header.pdmode, fmt(ctx.doc.header.pdsize)));
        Step::Prompt(Prompt::point("Specify a point"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Point(p) => {
                ctx.doc.add(ctx.doc.new_entity(PointEnt { pos: p }));
                // Like "Multiple points" in the ribbon: continues until Enter/ESC.
                Step::Prompt(Prompt::point("Specify a point"))
            }
            _ => Step::Done,
        }
    }
}

// ------------------------------------------------------------------ TEXT (DTEXT)

#[derive(Default)]
pub struct TextCmd {
    insert: Option<Point2>,
    height: f64,
    rotation: f64,
    stage: u8,
    line: usize,
}

impl TextCmd {
    fn line_pos(&self) -> Point2 {
        let ins = self.insert.unwrap();
        let down = -Vec2::from_angle(self.rotation).perp();
        ins + down * (self.height * 5.0 / 3.0 * self.line as f64)
    }
}

impl Command for TextCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        ctx.print(draftwork_i18n::tf!(
            "Current text style: \"{}\"  Text height: {}",
            ctx.doc.header.current_text_style,
            fmt(ctx.doc.header.text_size)
        ));
        Step::Prompt(Prompt::point("Specify start point of text"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match self.stage {
            0 => match input {
                Input::Point(p) => {
                    self.insert = Some(p);
                    self.stage = 1;
                    Step::Prompt(
                        Prompt::value("Specify height")
                            .with_default(fmt(ctx.doc.header.text_size))
                            .with_base(p),
                    )
                }
                _ => Step::Done,
            },
            1 => {
                self.height = value_from(&input, self.insert.unwrap()).unwrap_or(ctx.doc.header.text_size);
                if self.height <= 0.0 {
                    self.height = ctx.doc.header.text_size;
                }
                ctx.doc.header.text_size = self.height;
                self.stage = 2;
                Step::Prompt(
                    Prompt::new("Specify rotation angle of text", InputMode::Angle)
                        .with_default(fmt(draftwork_geom::rad_to_deg(ctx.vars.text_rotation)))
                        .with_base(self.insert.unwrap()),
                )
            }
            2 => {
                self.rotation = match input {
                    Input::Value(a) => a,
                    Input::Point(p) => (p - self.insert.unwrap()).angle(),
                    _ => ctx.vars.text_rotation,
                };
                ctx.vars.text_rotation = self.rotation;
                self.stage = 3;
                Step::Prompt(Prompt::text("Enter text"))
            }
            _ => match input {
                Input::Text(s) => {
                    let mut t = Text::new(self.line_pos(), self.height, &s);
                    t.rotation = self.rotation;
                    t.style = ctx.doc.header.current_text_style.clone();
                    ctx.doc.add(ctx.doc.new_entity(t));
                    self.line += 1;
                    Step::Prompt(Prompt::text("Enter text"))
                }
                _ => Step::Done,
            },
        }
    }

    fn preview(&self, _doc: &Document, _cursor: Point2) -> Vec<Entity> {
        if self.stage == 3 {
            // Text cursor: vertical line at the insertion point of the current line.
            let p = self.line_pos();
            let up = Vec2::from_angle(self.rotation).perp() * self.height;
            vec![ghost(Line::new(p, p + up))]
        } else {
            vec![]
        }
    }
}

// ------------------------------------------------------------------ MTEXT

#[derive(Default)]
pub struct MTextCmd {
    a: Option<Point2>,
    b: Option<Point2>,
}

impl Command for MTextCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        ctx.print(draftwork_i18n::tf!("Text height: {}", fmt(ctx.doc.header.text_size)));
        Step::Prompt(Prompt::point("Specify first corner"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Point(p) if self.a.is_none() => {
                self.a = Some(p);
                Step::Prompt(Prompt::point("Specify opposite corner").with_base(p))
            }
            Input::Point(p) if self.b.is_none() => {
                self.b = Some(p);
                Step::Prompt(Prompt::text("Enter text (\\P for a new line)"))
            }
            Input::Text(s) => {
                let (a, b) = (self.a.unwrap(), self.b.unwrap());
                let top_left = Point2::new(a.x.min(b.x), a.y.max(b.y));
                let mut m = MText::new(top_left, ctx.doc.header.text_size, &s);
                m.width = (a.x - b.x).abs();
                m.style = ctx.doc.header.current_text_style.clone();
                ctx.doc.add(ctx.doc.new_entity(m));
                Step::Done
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, _doc: &Document, cursor: Point2) -> Vec<Entity> {
        match (self.a, self.b) {
            (Some(a), None) => vec![ghost(rectangle(a, cursor))],
            (Some(a), Some(b)) => vec![ghost(rectangle(a, b))],
            _ => vec![],
        }
    }
}

// ------------------------------------------------------------------ FIELD

/// FIELD: the field is chosen in the Field window (its code comes back as text, as a
/// script may type it), then placed as a multiline text.
#[derive(Default)]
pub struct FieldCmd {
    code: Option<String>,
    height: Option<f64>,
    asking_height: bool,
}

impl FieldCmd {
    fn place_prompt() -> Step {
        Step::Prompt(Prompt::point("Specify start point").keywords(&[("Height", "H")]))
    }

    fn choose_prompt() -> Step {
        Step::Prompt(Prompt::entity("Choose the field in the window, or select an object for it").accept_text())
    }
}

impl Command for FieldCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        ctx.requests.push(crate::engine::Request::FieldDialog(None));
        Self::choose_prompt()
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match (self.code.is_some(), input) {
            // An object for a field of its properties: the window again.
            (false, Input::Entity(id, _)) => {
                ctx.requests.push(crate::engine::Request::FieldDialog(Some(id)));
                Self::choose_prompt()
            }
            (false, Input::Text(code)) => {
                let code = code.trim().to_string();
                if !code.contains("%<") {
                    ctx.print("Not a field.");
                    return Step::Done;
                }
                self.code = Some(code);
                ctx.print(draftwork_i18n::tf!(
                    "Current text style: \"{}\"  Text height: {}",
                    ctx.doc.header.current_text_style,
                    fmt(ctx.doc.header.text_size)
                ));
                Self::place_prompt()
            }
            (true, Input::Keyword(_)) => {
                self.asking_height = true;
                Step::Prompt(Prompt::value("Specify height").with_default(fmt(ctx.doc.header.text_size)))
            }
            (true, input) if self.asking_height => {
                if let Input::Value(h) = input.clone() {
                    if h > 0.0 {
                        self.height = Some(h);
                        ctx.doc.header.text_size = h;
                    }
                }
                self.asking_height = false;
                Self::place_prompt()
            }
            (true, Input::Point(p)) => {
                let code = self.code.take().unwrap_or_default();
                let fields = draftwork_core::fields::FieldContext::new(ctx.doc.file_path.as_deref());
                // What AutoCAD shows for a field it cannot work out.
                let value = draftwork_core::fields::evaluate(ctx.doc, &code, &fields, true).unwrap_or_else(|| "####".into());
                let mut m = MText::new(p, self.height.unwrap_or(ctx.doc.header.text_size), &value);
                m.style = ctx.doc.header.current_text_style.clone();
                m.field = Some(code);
                ctx.doc.add(ctx.doc.new_entity(m));
                Step::Done
            }
            (true, Input::Enter) => Self::place_prompt(),
            _ => Step::Done,
        }
    }
}

// ------------------------------------------------------------------ XLINE / RAY

#[derive(Default)]
pub struct XLineCmd {
    ray: bool,
    base: Option<Point2>,
    fixed_dir: Option<Vec2>,
}

impl XLineCmd {
    pub fn ray() -> Self {
        Self { ray: true, ..Default::default() }
    }

    fn through_prompt(&self) -> Step {
        Step::Prompt(Prompt::point("Specify through point").with_base(self.base.unwrap()))
    }
}

impl Command for XLineCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        if self.ray {
            Step::Prompt(Prompt::point("Specify start point"))
        } else {
            Step::Prompt(Prompt::point("Specify a point").keywords(&[("Hor", "H"), ("Ver", "V")]))
        }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Keyword(k) if self.base.is_none() => {
                self.fixed_dir = Some(if k == "V" { Vec2::Y } else { Vec2::X });
                Step::Prompt(Prompt::point("Specify through point"))
            }
            Input::Point(p) => {
                if let Some(d) = self.fixed_dir {
                    ctx.doc.add(ctx.doc.new_entity(XLine { base: p, direction: d, ray: false }));
                    return Step::Prompt(Prompt::point("Specify through point"));
                }
                match self.base {
                    None => {
                        self.base = Some(p);
                        self.through_prompt()
                    }
                    Some(b) => {
                        if b.distance(p) > 0.0 {
                            ctx.doc.add(ctx.doc.new_entity(XLine { base: b, direction: (p - b).normalize(), ray: self.ray }));
                        }
                        self.through_prompt()
                    }
                }
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, _doc: &Document, cursor: Point2) -> Vec<Entity> {
        if let Some(d) = self.fixed_dir {
            return vec![ghost(XLine { base: cursor, direction: d, ray: false })];
        }
        match self.base {
            Some(b) if b.distance(cursor) > 0.0 => {
                vec![ghost(XLine { base: b, direction: (cursor - b).normalize(), ray: self.ray })]
            }
            _ => vec![],
        }
    }
}

/// Converts a signed sweep into a bulge (re-exported for other modules).
pub fn bulge_for(sweep: f64) -> f64 {
    sweep_to_bulge(sweep)
}
