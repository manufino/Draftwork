// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Grips of the selected objects and their editing.

use draftwork_core::entity::*;
use draftwork_geom::{Point2, Vec2, arc_from_3_points, arc_midpoint, normalize_angle};
use std::f64::consts::FRAC_PI_2;

/// Grips of the parameters of dynamic blocks are numbered from here.
pub const DYNAMIC: usize = 1000;

/// Grip points of an entity.
pub fn grip_points(k: &EntityKind) -> Vec<Point2> {
    match k {
        EntityKind::Line(l) => vec![l.start, l.end, l.start.midpoint(l.end)],
        EntityKind::Circle(c) => {
            let mut v = vec![c.center];
            v.extend((0..4).map(|i| c.center.polar(i as f64 * FRAC_PI_2, c.radius)));
            v
        }
        EntityKind::Arc(a) => vec![
            a.start_point(),
            a.end_point(),
            arc_midpoint(a.center, a.radius, a.start_angle, a.end_angle),
            a.center,
        ],
        EntityKind::Polyline(pl) => pl.vertices.iter().map(|v| v.pos).collect(),
        EntityKind::Ellipse(e) => vec![e.center, e.center + e.major_axis, e.center - e.major_axis],
        EntityKind::Point(p) => vec![p.pos],
        EntityKind::Text(t) => vec![t.insert],
        EntityKind::AttDef(a) => vec![a.text.insert],
        EntityKind::MText(m) => vec![m.insert],
        EntityKind::Insert(i) => vec![i.insert],
        EntityKind::XLine(x) => vec![x.base],
        EntityKind::Solid(s) => s.points.to_vec(),
        EntityKind::Dimension(d) => match d.dim_type {
            DimensionType::Linear | DimensionType::Aligned => vec![d.def_point2, d.def_point3, d.definition_point, d.text_mid_point],
            DimensionType::Angular3Point | DimensionType::ArcLength => vec![d.definition_point],
            DimensionType::Angular => vec![d.def_point5],
            DimensionType::Ordinate => vec![d.def_point2, d.def_point3],
            DimensionType::JoggedRadius => vec![d.def_point3, d.def_point4, d.text_mid_point],
            _ => vec![d.text_mid_point],
        },
        EntityKind::Leader(l) => l.vertices.clone(),
        EntityKind::Table(t) => vec![t.insert],
        _ => vec![],
    }
}

/// Entities to preview while dragging a grip (dimensions are rebuilt on the fly).
pub fn preview_entities(doc: &draftwork_core::Document, e: &draftwork_core::Entity, kind: EntityKind) -> Vec<draftwork_core::Entity> {
    if let EntityKind::Dimension(d) = &kind {
        if let Some(list) = doc.dimension_entities(d) {
            return list.into_iter().map(|x| x.with_props_of(e)).collect();
        }
    }
    let mut ne = e.clone();
    ne.kind = kind;
    vec![ne]
}

/// New geometry after moving grip `idx` to `to`.
pub fn apply_grip(k: &EntityKind, idx: usize, to: Point2) -> Option<EntityKind> {
    let mut n = k.clone();
    match &mut n {
        EntityKind::Line(l) => match idx {
            0 => l.start = to,
            1 => l.end = to,
            _ => {
                let d = to - l.start.midpoint(l.end);
                l.start += d;
                l.end += d;
            }
        },
        EntityKind::Circle(c) => {
            if idx == 0 {
                c.center = to;
            } else {
                let r = c.center.distance(to);
                if r <= 0.0 {
                    return None;
                }
                c.radius = r;
            }
        }
        EntityKind::Arc(a) => {
            let (s, e, m) = (a.start_point(), a.end_point(), arc_midpoint(a.center, a.radius, a.start_angle, a.end_angle));
            if idx == 3 {
                let d = to - a.center;
                a.center += d;
            } else {
                let (p1, p2, p3) = match idx {
                    0 => (to, m, e),
                    1 => (s, m, to),
                    _ => (s, to, e),
                };
                let na = arc_from_3_points(p1, p2, p3)?;
                *a = Arc { center: na.center, radius: na.radius, start_angle: na.start_angle, end_angle: na.end_angle };
            }
        }
        EntityKind::Polyline(pl) => {
            pl.vertices.get_mut(idx)?.pos = to;
        }
        EntityKind::Ellipse(e) => {
            if idx == 0 {
                e.center = to;
            } else {
                let v: Vec2 = to - e.center;
                if v.length() <= 0.0 {
                    return None;
                }
                let minor = e.major_axis.length() * e.ratio;
                e.major_axis = if idx == 1 { v } else { -v };
                e.ratio = (minor / v.length()).min(1.0);
            }
        }
        EntityKind::Point(p) => p.pos = to,
        EntityKind::Text(t) => {
            let d = to - t.insert;
            t.insert = to;
            t.align_point = t.align_point.map(|p| p + d);
        }
        EntityKind::AttDef(a) => {
            let d = to - a.text.insert;
            a.text.insert = to;
            a.text.align_point = a.text.align_point.map(|p| p + d);
        }
        EntityKind::MText(m) => m.insert = to,
        EntityKind::Insert(i) => {
            let d = to - i.insert;
            i.insert = to;
            for a in &mut i.attributes {
                a.text.insert += d;
                a.text.align_point = a.text.align_point.map(|p| p + d);
            }
        }
        EntityKind::XLine(x) => x.base = to,
        EntityKind::Solid(s) => *s.points.get_mut(idx)? = to,
        EntityKind::Dimension(d) => match (d.dim_type, idx) {
            (DimensionType::Linear | DimensionType::Aligned, 0) => d.def_point2 = to,
            (DimensionType::Linear | DimensionType::Aligned, 1) => d.def_point3 = to,
            (DimensionType::Linear | DimensionType::Aligned, _) => d.definition_point = to,
            (DimensionType::Angular3Point | DimensionType::ArcLength, _) => d.definition_point = to,
            (DimensionType::Angular, _) => d.def_point5 = to,
            (DimensionType::Ordinate, 0) => d.def_point2 = to,
            (DimensionType::Ordinate, _) => d.def_point3 = to,
            (DimensionType::JoggedRadius, 0) => d.def_point3 = to,
            (DimensionType::JoggedRadius, 1) => d.def_point4 = to,
            (DimensionType::JoggedRadius, _) => {
                // The text turns the dimension around the center.
                let c = d.definition_point;
                let dir = (to - c).normalize();
                if dir.length() > 0.0 {
                    d.def_point2 = c + dir * c.distance(d.def_point2);
                }
                d.text_mid_point = to;
            }
            _ => d.text_mid_point = to,
        },
        EntityKind::Table(t) => t.insert = to,
        EntityKind::Leader(l) => {
            // Arrowhead and intermediate vertices move alone; the landing (last two
            // vertices) moves with its text.
            let n_v = l.vertices.len();
            let delta = to - *l.vertices.get(idx)?;
            if idx + 2 >= n_v && n_v >= 3 && idx > 0 {
                for v in &mut l.vertices[idx..] {
                    *v += delta;
                }
                if let Some(m) = &mut l.text {
                    m.insert += delta;
                }
            } else {
                l.vertices[idx] = to;
            }
        }
        _ => return None,
    }
    if let EntityKind::Arc(a) = &mut n {
        a.start_angle = normalize_angle(a.start_angle);
        a.end_angle = normalize_angle(a.end_angle);
    }
    Some(n)
}
