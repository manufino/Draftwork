// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Dimensions keep their meaning when they are copied, transformed and undone.

use draftwork_commands::{Engine, default_registry};
use draftwork_core::dimension::{DimGeom, geom_of};
use draftwork_core::geom::Point2;
use draftwork_core::{Dimension, Document, EntityId, EntityKind};

struct H(Engine, Document, Vec<EntityId>);

fn harness() -> (H, EntityId) {
    let mut d = Document::new();
    let id = d.create_dimension(DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(100.0, 0.0), line_point: Point2::new(0.0, 20.0), angle: 0.0, aligned: false });
    d.clear_history();
    (H(Engine::new(default_registry()), d, vec![id]), id)
}

impl H {
    fn run(&mut self, t: &[&str]) {
        t.iter().for_each(|t| self.0.text(t, Point2::ZERO, &mut self.1, &mut self.2, 0.1));
    }
    fn dim(&self, id: EntityId) -> Dimension {
        match &self.1.entity(id).unwrap().kind {
            EntityKind::Dimension(d) => d.clone(),
            _ => panic!(),
        }
    }
    fn texts(&self, id: EntityId) -> Vec<String> {
        let mut v = vec![];
        self.1.visit_world_kinds(self.1.entity(id).unwrap(), &draftwork_core::geom::Affine2::IDENTITY, 0, &mut |k| {
            if let EntityKind::Text(t) = k {
                v.push(t.value.clone());
            }
        });
        v
    }
}

#[test]
fn rotated() {
    let (mut h, id) = harness();
    h.run(&["ROTATE", "0,0", "90"]);
    let Some(DimGeom::Linear { angle, .. }) = geom_of(&h.dim(id)) else { panic!() };
    assert!((angle.sin().abs() - 1.0).abs() < 1e-9, "{angle}");
    assert!((h.dim(id).measurement - 100.0).abs() < 1e-9);
}

#[test]
fn scaled() {
    let (mut h, id) = harness();
    h.run(&["SCALE", "0,0", "2"]);
    assert!((h.dim(id).measurement - 200.0).abs() < 1e-9);
    assert_eq!(h.texts(id), ["200"]);
    h.run(&["U"]);
    assert_eq!(h.texts(id), ["100"]);
}

#[test]
fn a_changed_copy_leaves_the_original_alone() {
    let (mut h, id) = harness();
    h.run(&["COPY", "0,0", "0,500", ""]);
    let copy = h.1.entities().last().unwrap().id;
    let before = (h.texts(id), h.1.bbox_of(id));
    h.1.begin("GRIP");
    h.1.modify(copy, |e| {
        if let EntityKind::Dimension(d) = &mut e.kind {
            d.def_point3.x += 50.0;
        }
    });
    h.1.regenerate_dimension(copy);
    h.1.commit();
    assert_eq!(h.texts(copy), ["150"]);
    assert_eq!((h.texts(id), h.1.bbox_of(id)), before);
    h.1.undo();
    assert_eq!(h.texts(copy), ["100"]);
}

#[test]
fn mirrored_text_reads_the_right_way() {
    let (mut h, id) = harness();
    h.run(&["MIRROR", "0,0", "0,10", "N"]);
    let copy = h.1.entities().last().unwrap().id;
    assert_ne!(copy, id);
    h.1.visit_world_kinds(h.1.entity(copy).unwrap(), &draftwork_core::geom::Affine2::IDENTITY, 0, &mut |k| {
        if let EntityKind::Text(t) = k {
            assert!(t.rotation.cos() > 0.99 && t.width_factor > 0.0, "{t:?}");
        }
    });
    assert_eq!(h.texts(copy), ["100"]);
}

#[test]
fn stretched() {
    let (mut h, id) = harness();
    h.2.clear();
    h.run(&["STRETCH"]);
    h.0.last_window = Some(draftwork_core::geom::BBox::new(Point2::new(90.0, -5.0), Point2::new(120.0, 30.0)));
    h.2.push(id);
    h.run(&["", "0,0", "25,0"]);
    assert_eq!(h.texts(id), ["125"]);
    assert!((h.dim(id).definition_point.y - 20.0).abs() < 1e-9);
}

#[test]
fn ordinate_space_center_and_text() {
    let (mut h, id) = harness();
    h.2.clear();
    h.run(&["DIMORDINATE", "30,40", "32,80"]);
    let o = h.1.entities().last().unwrap().id;
    assert!(h.dim(o).ordinate_x);
    assert_eq!(h.texts(o), ["30"]);
    h.run(&["DIMORDINATE", "30,40", "Y", "32,80"]);
    let o = h.1.entities().last().unwrap().id;
    assert_eq!(h.texts(o), ["40"]);
    // Text: new, rotated, moved with its line, home again.
    h.2 = vec![id];
    h.run(&["DIMEDIT", "N", "L=<>"]);
    assert_eq!(h.texts(id), ["L=100"]);
    h.2 = vec![id];
    h.run(&["DIMEDIT", "O", "60"]);
    assert!((h.dim(id).oblique - 60f64.to_radians()).abs() < 1e-9);
    let p = h.dim(id).definition_point;
    h.0.run("DIMTEDIT", &mut h.1, &mut h.2, 0.1);
    h.0.point(Point2::new(60.0, 20.0), &mut h.1, &mut h.2, 0.1);
    h.run(&["80,50"]);
    assert!(h.dim(id).text_moved && h.dim(id).text_mid_point.approx_eq(Point2::new(80.0, 50.0), 1e-9));
    assert!(h.dim(id).definition_point.y > p.y + 20.0);
    h.2 = vec![id];
    h.run(&["DIMEDIT", "H"]);
    assert!(!h.dim(id).text_moved);
    // Left, then centered again: an override of the style, as AutoCAD.
    for (k, just) in [("L", Some(1)), ("R", Some(2)), ("C", None)] {
        let on = Point2::new(60.0, h.dim(id).definition_point.y);
        h.0.run("DIMTEDIT", &mut h.1, &mut h.2, 0.1);
        h.0.point(on, &mut h.1, &mut h.2, 0.1);
        h.run(&[k]);
        assert_eq!(h.dim(id).overrides.text_just, just, "{k}");
    }
}

#[test]
fn spaced() {
    let (mut h, id) = harness();
    let mut add = |y: f64| h.1.create_dimension(DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(100.0, 0.0), line_point: Point2::new(0.0, y), angle: 0.0, aligned: false });
    let (a, b, c) = (add(60.0), add(33.0), add(-50.0));
    h.2.clear();
    h.0.run("DIMSPACE", &mut h.1, &mut h.2, 0.1);
    h.0.point(Point2::new(20.0, 20.0), &mut h.1, &mut h.2, 0.1);
    h.2 = vec![a, b, c];
    h.run(&["", "10"]);
    let y = |i| h.dim(i).definition_point.y;
    assert_eq!([y(id), y(b), y(a), y(c)].map(|v| v.round()), [20.0, 30.0, 40.0, 10.0]);
}

#[test]
fn quick_dimensions() {
    let (mut h, id) = harness();
    h.1.erase(id);
    h.2.clear();
    h.run(&["PLINE", "0,0", "30,0", "30,10", "50,10", ""]);
    h.2 = h.1.entities().map(|e| e.id).collect();
    h.run(&["QDIM", "25,-20"]);
    let m: Vec<f64> = h.1.entities().filter_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d.measurement) } else { None }).collect();
    assert_eq!(m, [30.0, 20.0]);
    h.run(&["U"]);
    h.2 = h.1.entities().map(|e| e.id).collect();
    h.run(&["QDIM", "B", "25,-20"]);
    let m: Vec<f64> = h.1.entities().filter_map(|e| if let EntityKind::Dimension(d) = &e.kind { Some(d.measurement) } else { None }).collect();
    assert_eq!(m, [30.0, 50.0]);
}
