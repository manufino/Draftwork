// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Editing commands based on selection + transformation.

use crate::draw::ghost;
use crate::engine::{Command, Ctx};
use crate::prompt::{Input, InputMode, Prompt, Step};
use draftwork_core::entity::*;
use draftwork_core::geometry::polyline_curves;
use draftwork_core::{Document, Entity, EntityId};
use draftwork_geom::{Affine2, Curve, Point2, Vec2, rad_to_deg};

const SELECT_MSG: &str = "Select objects";

/// Uses the pre-selection when present, otherwise asks to select objects.
fn select_or_prompt(ctx: &mut Ctx, ids: &mut Vec<EntityId>) -> Option<Step> {
    let pre = ctx.take_selection();
    if pre.is_empty() {
        Some(Step::Prompt(Prompt::select(SELECT_MSG)))
    } else {
        ctx.print(draftwork_i18n::tf!("{} found", pre.len()));
        *ids = pre;
        None
    }
}

/// Handles the selection input; returns `Some(step)` when the command must end/repeat.
fn finish_selection(ctx: &mut Ctx, ids: &mut Vec<EntityId>) -> Option<Step> {
    *ids = ctx.take_selection();
    if ids.is_empty() {
        ctx.print("No objects selected.");
        Some(Step::Done)
    } else {
        None
    }
}

fn transformed(doc: &Document, ids: &[EntityId], t: &Affine2) -> Vec<Entity> {
    ids.iter().filter_map(|id| doc.entity(*id)).map(|e| e.transformed(t)).collect()
}

fn copy_entities(ctx: &mut Ctx, ids: &[EntityId], t: &Affine2) -> Vec<EntityId> {
    let copies = transformed(ctx.doc, ids, t);
    let new: Vec<EntityId> = copies.into_iter().map(|e| ctx.doc.add(e)).collect();
    for id in &new {
        if matches!(ctx.doc.entity(*id).map(|e| &e.kind), Some(EntityKind::Dimension(_))) {
            ctx.doc.refresh_dimension(*id, t);
        }
    }
    ctx.doc.copy_groups(ids, &new);
    ctx.doc.copy_associations(ids, &new);
    new
}

// ------------------------------------------------------------------ ERASE

#[derive(Default)]
pub struct EraseCmd {
    ids: Vec<EntityId>,
}

impl EraseCmd {
    fn erase(&self, ctx: &mut Ctx) -> Step {
        for id in &self.ids {
            ctx.doc.erase(*id);
        }
        Step::Done
    }
}

impl Command for EraseCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        match select_or_prompt(ctx, &mut self.ids) {
            Some(s) => s,
            None => self.erase(ctx),
        }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::SelectionDone => finish_selection(ctx, &mut self.ids).unwrap_or_else(|| self.erase(ctx)),
            _ => Step::Done,
        }
    }
}

// ------------------------------------------------------------------ MOVE / COPY

#[derive(Default)]
pub struct MoveCmd {
    copy: bool,
    ids: Vec<EntityId>,
    base: Option<Point2>,
    displacement_mode: bool,
    copies: Vec<Vec<EntityId>>,
}

impl MoveCmd {
    pub fn copy() -> Self {
        Self { copy: true, ..Default::default() }
    }

    fn base_prompt(&self) -> Step {
        Step::Prompt(
            Prompt::point("Specify base point")
                .keywords(&[("Displacement", "D")])
                .with_default("Displacement"),
        )
    }

    fn second_prompt(&self) -> Step {
        let base = self.base.unwrap();
        if self.copy {
            let mut kws = vec![("Exit", "X")];
            if !self.copies.is_empty() {
                kws.push(("Undo", "U"));
            }
            let p = Prompt::point("Specify second point").keywords(&kws).with_base(base);
            let p = if self.copies.is_empty() {
                p.with_default("use first point as displacement")
            } else {
                p.with_default("Exit")
            };
            Step::Prompt(p)
        } else {
            Step::Prompt(
                Prompt::point("Specify second point")
                    .with_default("use first point as displacement")
                    .with_base(base),
            )
        }
    }

    fn apply(&mut self, ctx: &mut Ctx, delta: Vec2) -> Step {
        let t = Affine2::translation(delta);
        if self.copy {
            let c = copy_entities(ctx, &self.ids, &t);
            self.copies.push(c);
            self.second_prompt()
        } else {
            ctx.doc.transform_entities(&self.ids, &t);
            Step::Done
        }
    }
}

impl Command for MoveCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        match select_or_prompt(ctx, &mut self.ids) {
            Some(s) => s,
            None => self.base_prompt(),
        }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        if let Input::SelectionDone = input {
            return finish_selection(ctx, &mut self.ids).unwrap_or_else(|| self.base_prompt());
        }
        if self.displacement_mode {
            return match input {
                Input::Point(d) => self.apply(ctx, d),
                _ => Step::Done,
            };
        }
        match (self.base, input) {
            (None, Input::Point(p)) => {
                self.base = Some(p);
                self.second_prompt()
            }
            (None, Input::Keyword(_) | Input::Enter) => {
                self.displacement_mode = true;
                Step::Prompt(Prompt::point("Specify displacement").with_default("0,0").with_base(Point2::ZERO))
            }
            (Some(b), Input::Point(p)) => self.apply(ctx, p - b),
            (Some(b), Input::Enter) => {
                if self.copy && !self.copies.is_empty() {
                    Step::Done
                } else {
                    // The base point is used as displacement vector.
                    let s = self.apply(ctx, b);
                    if self.copy { Step::Done } else { s }
                }
            }
            (Some(_), Input::Keyword(k)) if k == "U" => {
                if let Some(last) = self.copies.pop() {
                    for id in last {
                        ctx.doc.erase(id);
                    }
                }
                self.second_prompt()
            }
            (Some(_), Input::Keyword(_)) => Step::Done,
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        match self.base {
            Some(b) => {
                let mut v = transformed(doc, &self.ids, &Affine2::translation(cursor - b));
                v.push(ghost(Line::new(b, cursor)));
                v
            }
            None => vec![],
        }
    }

    fn highlighted(&self) -> Vec<EntityId> {
        self.ids.clone()
    }
}

// ------------------------------------------------------------------ ROTATE

#[derive(Default)]
pub struct RotateCmd {
    ids: Vec<EntityId>,
    base: Option<Point2>,
    copy: bool,
}

impl RotateCmd {
    fn angle_prompt(&self) -> Step {
        Step::Prompt(
            Prompt::new("Specify rotation angle", InputMode::Angle)
                .keywords(&[("Copy", "C")])
                .with_default("0")
                .with_base(self.base.unwrap()),
        )
    }
}

impl Command for RotateCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        ctx.print("Current positive angle in UCS: ANGDIR=counterclockwise ANGBASE=0");
        match select_or_prompt(ctx, &mut self.ids) {
            Some(s) => s,
            None => Step::Prompt(Prompt::point("Specify base point")),
        }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match (self.base, input) {
            (_, Input::SelectionDone) => finish_selection(ctx, &mut self.ids)
                .unwrap_or_else(|| Step::Prompt(Prompt::point("Specify base point"))),
            (None, Input::Point(p)) => {
                self.base = Some(p);
                self.angle_prompt()
            }
            (Some(_), Input::Keyword(_)) => {
                self.copy = !self.copy;
                ctx.print(if self.copy { "Rotating a copy of the selected objects." } else { "Rotating the selected objects." });
                self.angle_prompt()
            }
            (Some(b), inp) => {
                let a = match inp {
                    Input::Value(a) => a,
                    Input::Point(p) => (p - b).angle(),
                    _ => 0.0,
                };
                let t = Affine2::rotate_about(b, a);
                if self.copy {
                    copy_entities(ctx, &self.ids, &t);
                } else {
                    ctx.doc.transform_entities(&self.ids, &t);
                }
                Step::Done
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        match self.base {
            Some(b) if b.distance(cursor) > 0.0 => {
                let mut v = transformed(doc, &self.ids, &Affine2::rotate_about(b, (cursor - b).angle()));
                v.push(ghost(Line::new(b, cursor)));
                v
            }
            _ => vec![],
        }
    }

    fn highlighted(&self) -> Vec<EntityId> {
        self.ids.clone()
    }
}

// ------------------------------------------------------------------ SCALE

#[derive(Default)]
pub struct ScaleCmd {
    ids: Vec<EntityId>,
    base: Option<Point2>,
    copy: bool,
}

impl ScaleCmd {
    fn factor_prompt(&self) -> Step {
        Step::Prompt(
            Prompt::value("Specify scale factor")
                .keywords(&[("Copy", "C")])
                .with_default("1")
                .with_base(self.base.unwrap()),
        )
    }
}

impl Command for ScaleCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        match select_or_prompt(ctx, &mut self.ids) {
            Some(s) => s,
            None => Step::Prompt(Prompt::point("Specify base point")),
        }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match (self.base, input) {
            (_, Input::SelectionDone) => finish_selection(ctx, &mut self.ids)
                .unwrap_or_else(|| Step::Prompt(Prompt::point("Specify base point"))),
            (None, Input::Point(p)) => {
                self.base = Some(p);
                self.factor_prompt()
            }
            (Some(_), Input::Keyword(_)) => {
                self.copy = !self.copy;
                self.factor_prompt()
            }
            (Some(b), inp) => {
                let f = match inp {
                    Input::Value(v) => v,
                    Input::Point(p) => p.distance(b),
                    _ => 1.0,
                };
                if f <= 0.0 {
                    ctx.print("Value must be positive and nonzero.");
                    return self.factor_prompt();
                }
                let t = Affine2::scale_about(b, f);
                if self.copy {
                    copy_entities(ctx, &self.ids, &t);
                } else {
                    ctx.doc.transform_entities(&self.ids, &t);
                }
                Step::Done
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        match self.base {
            Some(b) if b.distance(cursor) > 0.0 => {
                let mut v = transformed(doc, &self.ids, &Affine2::scale_about(b, b.distance(cursor)));
                v.push(ghost(Line::new(b, cursor)));
                v
            }
            _ => vec![],
        }
    }

    fn highlighted(&self) -> Vec<EntityId> {
        self.ids.clone()
    }
}

// ------------------------------------------------------------------ MIRROR

#[derive(Default)]
pub struct MirrorCmd {
    ids: Vec<EntityId>,
    p1: Option<Point2>,
    p2: Option<Point2>,
}

impl Command for MirrorCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        match select_or_prompt(ctx, &mut self.ids) {
            Some(s) => s,
            None => Step::Prompt(Prompt::point("Specify first point of mirror line")),
        }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match (self.p1, self.p2, input) {
            (_, _, Input::SelectionDone) => finish_selection(ctx, &mut self.ids).unwrap_or_else(|| {
                Step::Prompt(Prompt::point("Specify first point of mirror line"))
            }),
            (None, _, Input::Point(p)) => {
                self.p1 = Some(p);
                Step::Prompt(Prompt::point("Specify second point of mirror line").with_base(p))
            }
            (Some(a), None, Input::Point(p)) => {
                if a.distance(p) == 0.0 {
                    return Step::Prompt(Prompt::point("Specify second point of mirror line").with_base(a));
                }
                self.p2 = Some(p);
                Step::Prompt(
                    Prompt::new("Erase source objects?", InputMode::Keyword)
                        .keywords(&[("Yes", "Y"), ("No", "N")])
                        .with_default("No"),
                )
            }
            (Some(a), Some(b), inp) => {
                let t = Affine2::mirror(a, b);
                let erase = matches!(inp, Input::Keyword(ref k) if k == "Y");
                if erase {
                    ctx.doc.transform_entities(&self.ids, &t);
                } else {
                    copy_entities(ctx, &self.ids, &t);
                }
                Step::Done
            }
            _ => Step::Done,
        }
    }

    fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        let (a, b) = match (self.p1, self.p2) {
            (Some(a), None) => (a, cursor),
            (Some(a), Some(b)) => (a, b),
            _ => return vec![],
        };
        if a.distance(b) == 0.0 {
            return vec![];
        }
        let mut v = transformed(doc, &self.ids, &Affine2::mirror(a, b));
        v.push(ghost(Line::new(a, b)));
        v
    }

    fn highlighted(&self) -> Vec<EntityId> {
        self.ids.clone()
    }
}

// ------------------------------------------------------------------ EXPLODE

#[derive(Default)]
pub struct ExplodeCmd {
    ids: Vec<EntityId>,
}

/// Breaks an entity into its components (None if it cannot be exploded).
pub fn explode_entity(doc: &Document, e: &Entity) -> Option<Vec<Entity>> {
    let parts: Vec<Entity> = match &e.kind {
        EntityKind::Polyline(pl) => polyline_curves(pl)
            .into_iter()
            .map(|c| match c {
                Curve::Segment { a, b } => Entity::new(Line::new(a, b)).with_props_of(e),
                Curve::Arc { center, radius, start, end } => {
                    Entity::new(Arc { center, radius, start_angle: start, end_angle: end }).with_props_of(e)
                }
                Curve::Circle { center, radius } => Entity::new(Circle { center, radius }).with_props_of(e),
            })
            .collect(),
        EntityKind::Insert(ins) => {
            // The contents of a reference belong to another drawing (XREF Bind first).
            let block = doc.block(&ins.block).filter(|b| b.xref.is_none())?;
            let mut out = Vec::new();
            for r in 0..ins.rows.max(1) {
                for c in 0..ins.columns.max(1) {
                    let t = ins.transform(block.base, c, r);
                    for be in &block.entities {
                        let mut ne = be.transformed(&t);
                        if ne.layer == "0" {
                            ne.layer = e.layer.clone();
                        }
                        out.push(ne);
                    }
                }
            }
            // As in AutoCAD, the attribute values are dropped: the attribute
            // definitions of the block come back with their tags.
            out
        }
        EntityKind::Dimension(d) => {
            let block = doc.block(&d.block)?;
            block.entities.iter().map(|be| be.transformed(&d.block_transform)).collect()
        }
        EntityKind::MText(m) => {
            // Fractions and heights: texts and the bars of the fractions, as AutoCAD
            // explodes them.
            if let Some(l) = doc.mtext_layout(m) {
                let mut out = vec![];
                // Texts in other fonts take styles of their own, as AutoCAD.
                let (styles, _) = doc.explode_styles(m, &l);
                for (p, style) in l.pieces.into_iter().zip(styles) {
                    let mut t = p.text;
                    t.style = style;
                    // Lines of the text as codes of a text (AutoCAD).
                    for (on, code) in [(p.strike, "%%K"), (p.overline, "%%O"), (p.underline, "%%U")] {
                        if on {
                            t.value.insert_str(0, code);
                        }
                    }
                    if p.h_frac > 0.0 {
                        t.h_align = if p.h_frac < 1.0 { HAlign::Center } else { HAlign::Right };
                        t.align_point = Some(t.insert);
                    }
                    let mut ne = Entity::new(t).with_props_of(e);
                    if let Some(c) = p.color.filter(|c| *c != draftwork_core::color::Color::ByBlock) {
                        ne.color = c;
                    }
                    out.push(ne);
                }
                for ([a, b], c) in l.lines {
                    let mut ne = Entity::new(Line::new(a, b)).with_props_of(e);
                    if let Some(c) = c.filter(|c| *c != draftwork_core::color::Color::ByBlock) {
                        ne.color = c;
                    }
                    out.push(ne);
                }
                return Some(out);
            }
            let lines = m.plain_lines();
            let step = m.height * draftwork_core::geometry::MTEXT_LINE_FACTOR * m.line_spacing;
            let down = -Vec2::from_angle(m.rotation).perp();
            lines
                .iter()
                .enumerate()
                .filter(|(_, l)| !l.trim().is_empty())
                .map(|(i, l)| {
                    let mut t = Text::new(m.insert + down * (m.height + step * i as f64), m.height, l);
                    t.rotation = m.rotation;
                    t.style = m.style.clone();
                    (t.width_factor, t.oblique) = doc.mtext_style_look(&m.style);
                    Entity::new(t).with_props_of(e)
                })
                .collect()
        }
        EntityKind::Table(t) => {
            // Lines and texts, as AutoCAD explodes a table.
            let mut out: Vec<Entity> = t.grid_lines().into_iter().map(|[a, b]| Entity::new(Line::new(a, b)).with_props_of(e)).collect();
            for (c, s) in t.cell_texts() {
                let mut tx = Text::new(c, t.text_height, &s);
                tx.rotation = t.rotation;
                tx.h_align = HAlign::Middle;
                tx.align_point = Some(c);
                out.push(Entity::new(tx).with_props_of(e));
            }
            out
        }
        EntityKind::Leader(l) => {
            // Leader line, arrowhead (solid) and text.
            let mut out = vec![Entity::new(Polyline::from_points(&l.vertices, false)).with_props_of(e)];
            if l.arrow && l.vertices.len() >= 2 && l.arrow_size > 0.0 {
                let (tip, next) = (l.vertices[0], l.vertices[1]);
                let d = (tip - next).normalize();
                let n = d.perp();
                let base = tip - d * l.arrow_size;
                let (a, b) = (base + n * (l.arrow_size / 6.0), base - n * (l.arrow_size / 6.0));
                out.push(Entity::new(Solid { points: [tip, a, b, b] }).with_props_of(e));
            }
            if let Some(m) = &l.text {
                out.push(Entity::new(EntityKind::MText(m.clone())).with_props_of(e));
            }
            out
        }
        _ => return None,
    };
    Some(parts)
}

impl ExplodeCmd {
    fn run(&self, ctx: &mut Ctx) -> Step {
        let mut n = 0;
        for id in &self.ids {
            let Some(e) = ctx.doc.entity(*id).cloned() else { continue };
            // The styles AutoCAD makes for the fonts of a multiline text.
            if let EntityKind::MText(m) = &e.kind {
                let added = ctx.doc.mtext_layout(m).map(|l| ctx.doc.explode_styles(m, &l).1).unwrap_or_default();
                if !added.is_empty() {
                    ctx.doc.edit_tables(|d| added.into_iter().for_each(|s| {
                        d.text_styles.insert(s);
                    }));
                }
            }
            match explode_entity(ctx.doc, &e) {
                Some(parts) => {
                    ctx.doc.erase(*id);
                    for p in parts {
                        ctx.doc.add(p);
                    }
                    n += 1;
                }
                None => ctx.print(draftwork_i18n::tf!("1 {} object cannot be exploded.", e.type_name())),
            }
        }
        if n > 0 {
            ctx.print(draftwork_i18n::tf!("{} objects exploded.", n));
        }
        Step::Done
    }
}

impl Command for ExplodeCmd {
    fn start(&mut self, ctx: &mut Ctx) -> Step {
        match select_or_prompt(ctx, &mut self.ids) {
            Some(s) => s,
            None => self.run(ctx),
        }
    }

    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step {
        match input {
            Input::SelectionDone => finish_selection(ctx, &mut self.ids).unwrap_or_else(|| self.run(ctx)),
            _ => Step::Done,
        }
    }
}

/// Formats an angle in degrees for messages.
pub fn deg(a: f64) -> String {
    format!("{:.4}", rad_to_deg(a)).trim_end_matches('0').trim_end_matches('.').to_string()
}
