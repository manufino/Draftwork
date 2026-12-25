// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! More dimension commands: DIMORDINATE, QDIM, DIMEDIT, DIMTEDIT, DIMSPACE, DIMBREAK,
//! DIMCENTER, CENTERMARK and CENTERLINE.

use crate::draw::ghost;
use crate::engine::{Command, Ctx};
use crate::prompt::{Input, InputMode, Prompt, Step};
use draftwork_core::dimension::{DimGeom, build};
use draftwork_core::entity::*;
use draftwork_core::{Document, Entity, EntityId};
use draftwork_geom::{BBox, Point2, Vec2};
use draftwork_i18n::tf;
use std::f64::consts::FRAC_PI_2;

fn preview_of(doc: &Document, g: &DimGeom) -> Vec<Entity> {
    build(&doc.current_dim_style(), g, None).entities
}

fn dimension(doc: &Document, id: EntityId) -> Option<&Dimension> {
    match &doc.entity(id)?.kind {
        EntityKind::Dimension(d) => Some(d),
        _ => None,
    }
}

/// Changes a dimension and draws it again.
fn edit(ctx: &mut Ctx, id: EntityId, f: impl FnOnce(&mut Dimension)) {
    ctx.doc.modify(id, |e| {
        if let EntityKind::Dimension(d) = &mut e.kind {
            f(d);
        }
    });
    ctx.doc.regenerate_dimension(id);
}

/// The dimensions of the selection that can be drawn again.
fn take_dimensions(ctx: &mut Ctx) -> Vec<EntityId> {
    let ids: Vec<EntityId> = ctx.take_selection().into_iter().filter(|id| dimension(ctx.doc, *id).is_some_and(|d| draftwork_core::dimension::geom_of(d).is_some())).collect();
    if ids.is_empty() {
        ctx.print("No dimensions selected.");
    }
    ids
}

// ------------------------------------------------------------------ DIMORDINATE

#[derive(Default)]
pub struct DimOrdinateCmd {
    feature: Option<Point2>,
    /// Forced datum: true X, false Y.
    datum: Option<bool>,
}

impl DimOrdinateCmd {
    fn geom(&self, p: Point2) -> Option<DimGeom> {
        let feature = self.feature?;
        let d = p - feature;
        Some(DimGeom::Ordinate { origin: Point2::ZERO, feature, end: p, x: self.datum.unwrap_or(d.x.abs() < d.y.abs()) })
    }

    fn ask(&self) -> Step {
        let p = Prompt::point("Specify leader endpoint").keywords(&[("X datum", "X"), ("Y datum", "Y")]);
        Step::Prompt(match self.feature {
            Some(f) => p.with_base(f),
            None => p,
        })
    }
}

impl Command for DimOrdinateCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::point("Specify feature location"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Point(p) if self.feature.is_none() => {
                self.feature = Some(p);
                self.ask()
            }
            Input::Keyword(k) => {
                self.datum = Some(k == "X");
                self.ask()
            }
            Input::Point(p) => {
                if let Some(g) = self.geom(p) {
                    let id = ctx.doc.create_dimension(g);
                    if let Some(m) = dimension(ctx.doc, id).map(|d| d.measurement) {
                        let text = ctx.doc.current_dim_style().format(m);
                        ctx.print(tf!("Dimension text = {}", text));
                    }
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

// ------------------------------------------------------------------ QDIM

/// QDIM: several dimensions at once from the ends and centers of the objects.
#[derive(Default)]
pub struct QDimCmd {
    pts: Vec<Point2>,
    mode: String,
}

impl QDimCmd {
    fn collect(&mut self, ctx: &mut Ctx) -> Step {
        let ids = std::mem::take(ctx.selection);
        for k in ids.iter().filter_map(|id| ctx.doc.entity(*id)).map(|e| &e.kind) {
            match k {
                EntityKind::Line(l) => self.pts.extend([l.start, l.end]),
                EntityKind::Polyline(p) => self.pts.extend(p.vertices.iter().map(|v| v.pos)),
                EntityKind::Circle(c) => self.pts.push(c.center),
                EntityKind::Arc(a) => self.pts.push(a.center),
                EntityKind::Insert(i) => self.pts.push(i.insert),
                EntityKind::Point(p) => self.pts.push(p.pos),
                _ => {}
            }
        }
        if self.pts.is_empty() {
            ctx.print("No objects selected.");
            return Step::Done;
        }
        self.ask()
    }

    fn ask(&self) -> Step {
        Step::Prompt(Prompt::point("Specify dimension line position").keywords(&[("Continuous", "C"), ("Baseline", "B"), ("Ordinate", "O")]))
    }

    fn geoms(&self, doc: &Document, p: Point2) -> Vec<DimGeom> {
        let bb = BBox::from_points(self.pts.iter().copied());
        let out = |v: f64, lo: f64, hi: f64| (lo - v).max(v - hi).max(0.0);
        let vertical = out(p.x, bb.min.x, bb.max.x) > out(p.y, bb.min.y, bb.max.y);
        // Coordinates along the dimension line and across it.
        let along = |q: &Point2| if vertical { q.y } else { q.x };
        let far = |q: &Point2| if vertical { (q.x - p.x).abs() } else { (q.y - p.y).abs() };
        let mut pts = self.pts.clone();
        pts.sort_by(|a, b| along(a).total_cmp(&along(b)));
        // Of the points in the same position, the nearest to the dimension line.
        let mut stops: Vec<Point2> = vec![];
        for q in pts {
            match stops.last_mut() {
                Some(l) if (along(l) - along(&q)).abs() < 1e-6 => {
                    if far(&q) < far(l) {
                        *l = q;
                    }
                }
                _ => stops.push(q),
            }
        }
        let angle = if vertical { FRAC_PI_2 } else { 0.0 };
        let linear = |a: Point2, b: Point2, line_point: Point2| DimGeom::Linear { p1: a, p2: b, line_point, angle, aligned: false };
        match self.mode.as_str() {
            "O" => stops
                .iter()
                .map(|f| DimGeom::Ordinate { origin: Point2::ZERO, feature: *f, end: if vertical { Point2::new(p.x, f.y) } else { Point2::new(f.x, p.y) }, x: !vertical })
                .collect(),
            "B" => {
                let st = doc.current_dim_style();
                let n = Vec2::from_angle(angle).perp();
                let side = if (p - bb.center()).dot(n) < 0.0 { -1.0 } else { 1.0 };
                let step = n * (side * st.baseline_spacing * st.scale);
                stops.iter().skip(1).enumerate().map(|(i, q)| linear(stops[0], *q, p + step * i as f64)).collect()
            }
            _ => stops.windows(2).map(|w| linear(w[0], w[1], p)).collect(),
        }
    }
}

impl Command for QDimCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        if ctx.selection.is_empty() { Step::Prompt(Prompt::select("Select geometry to dimension")) } else { self.collect(ctx) }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::SelectionDone => self.collect(ctx),
            Input::Keyword(k) => {
                self.mode = k;
                self.ask()
            }
            Input::Point(p) => {
                let list = self.geoms(ctx.doc, p);
                for g in &list {
                    ctx.vars.last_dim = Some(ctx.doc.create_dimension(*g));
                }
                ctx.print(tf!("{} dimensions created.", list.len()));
                Step::Done
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        if self.pts.is_empty() {
            return vec![];
        }
        self.geoms(doc, cursor).iter().take(200).flat_map(|g| preview_of(doc, g)).collect()
    }
}

// ------------------------------------------------------------------ DIMASSOC / DIMDISASSOCIATE / DIMREASSOCIATE

/// DIMASSOC: 2, new dimensions follow the objects; 1, they do not.
pub struct DimAssocCmd;

impl Command for DimAssocCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::value("Enter new value for DIMASSOC (1 or 2)").with_default(1 + ctx.doc.header.dim_assoc as i32))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Value(v) if v == 1.0 || v == 2.0 => ctx.doc.header.dim_assoc = v == 2.0,
            Input::Value(_) => return self.start(ctx),
            _ => {}
        }
        Step::Done
    }
}

/// DIMDISASSOCIATE frees the selected dimensions; DIMREASSOCIATE ties them to the objects
/// their points lie on.
#[derive(Default)]
pub struct DimTieCmd {
    tie: bool,
}

impl DimTieCmd {
    pub fn tie() -> Self {
        Self { tie: true }
    }

    fn run(&self, ctx: &mut Ctx) -> Step {
        let mut count = 0;
        for id in take_dimensions(ctx) {
            let Some(d) = dimension(ctx.doc, id) else { continue };
            let refs = if self.tie { ctx.doc.find_references(d) } else { vec![] };
            if refs != d.assoc {
                ctx.doc.set_references(id, refs);
                count += 1;
            }
        }
        ctx.print(tf!("{} dimensions changed.", count));
        Step::Done
    }
}

impl Command for DimTieCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        if ctx.selection.is_empty() { Step::Prompt(Prompt::select("Select dimensions")) } else { self.run(ctx) }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::SelectionDone => self.run(ctx),
            _ => Step::Done,
        }
    }
}

// ------------------------------------------------------------------ DIMEDIT

#[derive(Default)]
pub struct DimEditCmd {
    option: String,
    value: f64,
    text: String,
}

impl DimEditCmd {
    fn select(&mut self, ctx: &mut Ctx) -> Step {
        if ctx.selection.is_empty() { Step::Prompt(Prompt::select("Select dimensions")) } else { self.run(ctx) }
    }

    fn run(&self, ctx: &mut Ctx) -> Step {
        for id in take_dimensions(ctx) {
            match self.option.as_str() {
                "N" => edit(ctx, id, |d| d.text = self.text.clone()),
                "R" => edit(ctx, id, |d| d.text_rotation = self.value),
                "O" => edit(ctx, id, |d| {
                    if matches!(d.dim_type, DimensionType::Linear | DimensionType::Aligned) {
                        d.oblique = self.value;
                    }
                }),
                _ => edit(ctx, id, |d| {
                    d.text_moved = false;
                    d.text_rotation = 0.0;
                }),
            }
        }
        Step::Done
    }
}

impl Command for DimEditCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(
            Prompt::new("Enter type of dimension editing", InputMode::Keyword)
                .keywords(&[("Home", "H"), ("New text", "N"), ("Rotate", "R"), ("Oblique", "O")])
                .with_default("Home"),
        )
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::SelectionDone => self.run(ctx),
            Input::Keyword(k) => {
                self.option = k;
                match self.option.as_str() {
                    "N" => Step::Prompt(Prompt::text("Enter the dimension text (<> is the measurement)").with_default("<>")),
                    "R" => Step::Prompt(Prompt::new("Specify angle for dimension text", InputMode::Angle)),
                    "O" => Step::Prompt(Prompt::new("Enter obliquing angle (Enter for none)", InputMode::Angle)),
                    _ => self.select(ctx),
                }
            }
            Input::Text(t) if self.option == "N" => {
                self.text = if t.trim() == "<>" { String::new() } else { t };
                self.select(ctx)
            }
            Input::Value(v) if self.option == "R" || self.option == "O" => {
                self.value = v;
                self.select(ctx)
            }
            // The measurement, no angle, or Home.
            Input::Enter => {
                if self.option.is_empty() {
                    self.option = "H".into();
                }
                self.select(ctx)
            }
            _ => Step::Done,
        }
    }
}

// ------------------------------------------------------------------ DIMTEDIT

/// DIMTEDIT: moves the text of a dimension, with the dimension line of a linear one.
#[derive(Default)]
pub struct DimTextEditCmd {
    id: Option<EntityId>,
    angle: bool,
}

/// The dimension with its text centered on `p`.
fn with_text_at(doc: &Document, d: &Dimension, p: Point2) -> Dimension {
    let mut d = d.clone();
    d.text_mid_point = p;
    d.text_moved = true;
    if matches!(d.dim_type, DimensionType::Linear | DimensionType::Aligned) {
        let st = doc.effective_dim_style(&d);
        let angle = if d.dim_type == DimensionType::Aligned { d.def_point2.angle_to(d.def_point3) } else { d.rotation };
        // The text stays above its line.
        let up = Vec2::from_angle(draftwork_core::dimension::readable(angle)).perp();
        let lift = if st.text_above { (st.text_gap + st.text_height / 2.0) * st.scale } else { 0.0 };
        let on = p - up * lift;
        d.definition_point += up * (on - d.definition_point).dot(up);
    }
    d
}

impl DimTextEditCmd {
    fn ask(&self) -> Step {
        Step::Prompt(Prompt::point("Specify new location for dimension text").keywords(&[("Left", "L"), ("Right", "R"), ("Center", "C"), ("Home", "H"), ("Angle", "A")]))
    }
}

impl Command for DimTextEditCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::entity("Select dimension"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match (self.id, input) {
            (None, Input::Entity(id, _)) => {
                if ctx.doc.is_locked(id) {
                    ctx.print("The object is on a locked layer.");
                } else if dimension(ctx.doc, id).is_some_and(|d| draftwork_core::dimension::geom_of(d).is_some()) {
                    self.id = Some(id);
                    return self.ask();
                } else {
                    ctx.print("No dimensions selected.");
                }
                Step::Done
            }
            (Some(id), Input::Keyword(k)) if k == "H" => {
                edit(ctx, id, |d| {
                    d.text_moved = false;
                    d.text_rotation = 0.0;
                });
                Step::Done
            }
            // Along the dimension line (DIMJUST), as an override of the style, as AutoCAD.
            (Some(id), Input::Keyword(k)) if k == "L" || k == "R" || k == "C" => {
                let just = match k.as_str() {
                    "L" => 1,
                    "R" => 2,
                    _ => 0,
                };
                let style = dimension(ctx.doc, id).and_then(|d| ctx.doc.dim_styles.get(&d.style)).map_or(0, |st| st.text_just);
                edit(ctx, id, |d| {
                    d.overrides.text_just = (just != style).then_some(just);
                    d.text_moved = false;
                });
                Step::Done
            }
            (Some(_), Input::Keyword(_)) => {
                self.angle = true;
                Step::Prompt(Prompt::new("Specify angle for dimension text", InputMode::Angle))
            }
            (Some(id), Input::Value(v)) if self.angle => {
                edit(ctx, id, |d| d.text_rotation = v);
                Step::Done
            }
            (Some(id), Input::Point(p)) if !self.angle => {
                if let Some(new) = dimension(ctx.doc, id).map(|d| with_text_at(ctx.doc, d, p)) {
                    edit(ctx, id, |d| *d = new);
                }
                Step::Done
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        if self.angle {
            return vec![];
        }
        let Some(d) = self.id.and_then(|id| dimension(doc, id)) else { return vec![] };
        doc.dimension_entities(&with_text_at(doc, d, cursor)).unwrap_or_default()
    }

    fn highlighted(&self) -> Vec<EntityId> {
        self.id.into_iter().collect()
    }
}

// ------------------------------------------------------------------ DIMSPACE

/// DIMSPACE: equal distances between parallel linear dimensions.
#[derive(Default)]
pub struct DimSpaceCmd {
    base: Option<EntityId>,
    ids: Vec<EntityId>,
}

/// Direction of the dimension line of a linear dimension.
fn linear_angle(d: &Dimension) -> Option<f64> {
    match d.dim_type {
        DimensionType::Linear => Some(d.rotation),
        DimensionType::Aligned => Some(d.def_point2.angle_to(d.def_point3)),
        _ => None,
    }
}

impl DimSpaceCmd {
    fn space(&self, ctx: &mut Ctx, spacing: f64) -> Step {
        let Some((base, a)) = self.base.and_then(|id| dimension(ctx.doc, id)).and_then(|d| Some((d.definition_point, linear_angle(d)?))) else { return Step::Done };
        let n = Vec2::from_angle(a).perp();
        let mut list: Vec<(f64, EntityId)> = self
            .ids
            .iter()
            .filter_map(|id| {
                let d = dimension(ctx.doc, *id)?;
                let parallel = (linear_angle(d)? - a).sin().abs() < 1e-6;
                parallel.then(|| ((d.definition_point - base).dot(n), *id))
            })
            .collect();
        list.sort_by(|x, y| x.0.abs().total_cmp(&y.0.abs()));
        // Dimensions on the two sides of the base go away from it on their own.
        let mut count = [0.0, 0.0];
        for (off, id) in &list {
            let side = usize::from(*off < 0.0);
            if spacing > 0.0 {
                count[side] += 1.0;
            }
            let target = n * (count[side] * spacing * if side == 1 { -1.0 } else { 1.0 } - off);
            edit(ctx, *id, |d| {
                d.definition_point += target;
                d.text_mid_point += target;
            });
        }
        ctx.print(tf!("{} dimensions moved.", list.len()));
        Step::Done
    }
}

impl Command for DimSpaceCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        ctx.selection.clear();
        Step::Prompt(Prompt::entity("Select base dimension"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::Entity(id, _) if self.base.is_none() => {
                if dimension(ctx.doc, id).and_then(linear_angle).is_none() {
                    ctx.print("Select a linear or aligned dimension.");
                    return Step::Done;
                }
                self.base = Some(id);
                Step::Prompt(Prompt::select("Select dimensions to space"))
            }
            Input::SelectionDone => {
                self.ids = take_dimensions(ctx);
                self.ids.retain(|id| Some(*id) != self.base);
                if self.ids.is_empty() {
                    return Step::Done;
                }
                Step::Prompt(Prompt::value("Enter the spacing (0 to align)").keywords(&[("Automatic", "A")]).with_default("Automatic"))
            }
            Input::Value(v) if v >= 0.0 => self.space(ctx, v),
            Input::Enter | Input::Keyword(_) => {
                // Twice the text height, as AutoCAD.
                let h = self.base.and_then(|id| dimension(ctx.doc, id)).map(|d| ctx.doc.effective_dim_style(d)).map(|s| s.text_height * s.scale);
                self.space(ctx, 2.0 * h.unwrap_or(2.5))
            }
            _ => Step::Done,
        }
    }
}

// ------------------------------------------------------------------ DIMCENTER / CENTERMARK / CENTERLINE

/// Center marks of circles and arcs, as lines: a small cross (DIMCENTER) or axes that
/// pass the circle (CENTERMARK).
#[derive(Default)]
pub struct CenterMarkCmd {
    axes: bool,
}

impl CenterMarkCmd {
    pub fn axes() -> Self {
        Self { axes: true }
    }
}

/// A line of the drawing with the center linetype, when it is loaded.
fn center_line(doc: &Document, a: Point2, b: Point2) -> Entity {
    let mut e = doc.new_entity(Line::new(a, b));
    if let Some(lt) = doc.linetypes.get("CENTER") {
        e.linetype = lt.name.clone();
    }
    e
}

impl Command for CenterMarkCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::entity("Select an arc or a circle"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        let Input::Entity(id, _) = input else { return Step::Done };
        let circle = match ctx.doc.entity(id).map(|e| &e.kind) {
            Some(EntityKind::Circle(c)) => Some((c.center, c.radius)),
            Some(EntityKind::Arc(a)) => Some((a.center, a.radius)),
            _ => None,
        };
        let Some((c, r)) = circle else {
            ctx.print("The selected object is not an arc or a circle.");
            return Step::Prompt(Prompt::entity("Select an arc or a circle"));
        };
        let st = ctx.doc.current_dim_style();
        let size = if self.axes { r + st.arrow_size * st.scale } else { st.arrow_size * st.scale };
        for d in [Vec2::new(size, 0.0), Vec2::new(0.0, size)] {
            let e = if self.axes { center_line(ctx.doc, c - d, c + d) } else { ctx.doc.new_entity(Line::new(c - d, c + d)) };
            ctx.doc.add(e);
        }
        if self.axes { Step::Prompt(Prompt::entity("Select an arc or a circle")) } else { Step::Done }
    }
}

/// CENTERLINE: the line halfway between two lines.
#[derive(Default)]
pub struct CenterLineCmd {
    first: Option<Line>,
}

/// The line halfway between two lines (paired by their nearest ends).
pub fn middle_line(a: &Line, b: &Line) -> Option<Line> {
    let straight = a.start.distance(b.start) + a.end.distance(b.end);
    let crossed = a.start.distance(b.end) + a.end.distance(b.start);
    let (s, e) = if straight <= crossed { (b.start, b.end) } else { (b.end, b.start) };
    let m = Line::new(a.start.midpoint(s), a.end.midpoint(e));
    (m.start.distance(m.end) > 1e-9).then_some(m)
}

impl Command for CenterLineCmd {
    fn start(&mut self, _ctx: &mut Ctx) -> Step {
        Step::Prompt(Prompt::entity("Select first line"))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        let Input::Entity(id, _) = input else { return Step::Done };
        let Some(EntityKind::Line(l)) = ctx.doc.entity(id).map(|e| e.kind.clone()) else {
            ctx.print("Select a line.");
            return Step::Prompt(Prompt::entity(if self.first.is_some() { "Select second line" } else { "Select first line" }));
        };
        let Some(first) = self.first else {
            self.first = Some(l);
            return Step::Prompt(Prompt::entity("Select second line"));
        };
        if let Some(m) = middle_line(&first, &l) {
            let st = ctx.doc.current_dim_style();
            let ext = (m.end - m.start).normalize() * (st.arrow_size * st.scale);
            let e = center_line(ctx.doc, m.start - ext, m.end + ext);
            ctx.doc.add(e);
        }
        Step::Done
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        let Some(first) = &self.first else { return vec![] };
        match doc.pick(cursor, 1e-6).and_then(|id| doc.entity(id)).map(|e| &e.kind) {
            Some(EntityKind::Line(l)) => middle_line(first, l).map(ghost).into_iter().collect(),
            _ => vec![],
        }
    }
}

// ------------------------------------------------------------------ DIMBREAK

/// DIMBREAK: breaks the lines of a dimension where objects cross them (all of them, or
/// one picked), between two points, or removes its breaks; several dimensions at once
/// with Multiple.
#[derive(Default)]
pub struct DimBreakCmd {
    dim: Option<EntityId>,
    many: Vec<EntityId>,
    first: Option<Point2>,
}

/// Adds the objects crossing a dimension to its breaks; how many were added.
fn break_by_crossing(ctx: &mut Ctx, id: EntityId) -> usize {
    let Some(d) = dimension(ctx.doc, id).cloned() else { return 0 };
    let new: Vec<DimBreak> = ctx.doc.crossing_dimension(&d).into_iter().map(DimBreak::Object).filter(|b| !d.breaks.contains(b)).collect();
    if !new.is_empty() {
        edit(ctx, id, |d| d.breaks.extend(new.iter().copied()));
    }
    new.len()
}

fn remove_breaks(ctx: &mut Ctx, id: EntityId) -> bool {
    let had = dimension(ctx.doc, id).is_some_and(|d| !d.breaks.is_empty());
    if had {
        edit(ctx, id, |d| d.breaks.clear());
    }
    had
}

impl DimBreakCmd {
    fn how(&self) -> Step {
        Step::Prompt(Prompt::entity("Select object to break dimension").keywords(&[("Auto", "A"), ("Manual", "M"), ("Remove", "R")]).with_default("Auto"))
    }

    fn done(ctx: &mut Ctx, changed: usize) -> Step {
        ctx.print(tf!("{} dimensions changed.", changed));
        Step::Done
    }
}

impl Command for DimBreakCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        ctx.selection.clear();
        Step::Prompt(Prompt::entity("Select dimension to add/remove break").keywords(&[("Multiple", "M")]))
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        let drawn = |ctx: &Ctx, id: EntityId| dimension(ctx.doc, id).is_some_and(|d| draftwork_core::dimension::geom_of(d).is_some());
        match (self.dim, input) {
            // Several dimensions: all their crossings, or no more breaks.
            (None, Input::Keyword(k)) if k == "M" && self.many.is_empty() => Step::Prompt(Prompt::select("Select dimensions")),
            (None, Input::SelectionDone) => {
                self.many = take_dimensions(ctx);
                if self.many.is_empty() {
                    return Step::Done;
                }
                Step::Prompt(Prompt::new("Enter an option", InputMode::Keyword).keywords(&[("Break", "B"), ("Remove", "R")]).with_default("Break"))
            }
            (None, Input::Keyword(k)) if !self.many.is_empty() => {
                let ids = std::mem::take(&mut self.many);
                let n = if k == "R" { ids.into_iter().filter(|id| remove_breaks(ctx, *id)).count() } else { ids.into_iter().filter(|id| break_by_crossing(ctx, *id) > 0).count() };
                Self::done(ctx, n)
            }
            (None, Input::Enter) if !self.many.is_empty() => {
                let ids = std::mem::take(&mut self.many);
                let n = ids.into_iter().filter(|id| break_by_crossing(ctx, *id) > 0).count();
                Self::done(ctx, n)
            }
            (None, Input::Entity(id, _)) => {
                if !drawn(ctx, id) {
                    ctx.print("Select a dimension.");
                    return self.start(ctx);
                }
                self.dim = Some(id);
                self.how()
            }
            // One dimension: by the object picked, by all, between two points.
            (Some(dim), Input::Entity(id, _)) => {
                let Some(d) = dimension(ctx.doc, dim).cloned() else { return Step::Done };
                if !ctx.doc.crossing_dimension(&d).contains(&id) {
                    ctx.print("The object does not cross the dimension.");
                    return self.how();
                }
                let added = !d.breaks.contains(&DimBreak::Object(id));
                if added {
                    edit(ctx, dim, |d| d.breaks.push(DimBreak::Object(id)));
                }
                Self::done(ctx, usize::from(added))
            }
            (Some(dim), Input::Enter) => {
                let n = break_by_crossing(ctx, dim);
                Self::done(ctx, usize::from(n > 0))
            }
            (Some(dim), Input::Keyword(k)) => match k.as_str() {
                "M" => Step::Prompt(Prompt::point("Specify first break point")),
                "R" => {
                    let n = usize::from(remove_breaks(ctx, dim));
                    Self::done(ctx, n)
                }
                _ => {
                    let n = break_by_crossing(ctx, dim);
                    Self::done(ctx, usize::from(n > 0))
                }
            },
            (Some(_), Input::Point(p)) if self.first.is_none() => {
                self.first = Some(p);
                Step::Prompt(Prompt::point("Specify second break point").with_base(p))
            }
            (Some(dim), Input::Point(q)) => {
                let Some(p) = self.first else { return Step::Done };
                edit(ctx, dim, |d| d.breaks.push(DimBreak::Manual(p, q)));
                Self::done(ctx, 1)
            }
            _ => Step::Done,
        }
    }
}
