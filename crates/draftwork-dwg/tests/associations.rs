// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Associative dimensions in every DWG version. `DRAFTWORK_OUT=folder` keeps the files.

use draftwork_core::dimension::DimGeom;
use draftwork_core::entity::{Arc, Circle, Line, Polyline};
use draftwork_core::geom::{Affine2, Point2};
use draftwork_core::{Document, Entity, EntityKind};
use draftwork_dwg::DwgVersion;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

fn sample() -> Document {
    let mut d = Document::new();
    d.add(Entity::new(Line::new(p(0.0, 0.0), p(100.0, 0.0))));
    d.add(Entity::new(Polyline::from_points(&[p(0.0, 100.0), p(100.0, 100.0), p(100.0, 150.0), p(0.0, 150.0)], true)));
    d.add(Entity::new(Circle { center: p(300.0, 0.0), radius: 40.0 }));
    d.add(Entity::new(Arc { center: p(350.0, 200.0), radius: 50.0, start_angle: 0.0, end_angle: std::f64::consts::PI }));
    let linear = |a: Point2, b: Point2, l: Point2, angle: f64, aligned: bool| DimGeom::Linear { p1: a, p2: b, line_point: l, angle, aligned };
    let up = std::f64::consts::FRAC_PI_2;
    d.create_dimension(linear(p(0.0, 0.0), p(100.0, 0.0), p(50.0, -20.0), 0.0, false));
    d.create_dimension(linear(p(100.0, 100.0), p(100.0, 150.0), p(120.0, 120.0), up, true));
    d.create_dimension(linear(p(50.0, 0.0), p(0.0, 100.0), p(-30.0, 50.0), up, false));
    d.create_dimension(linear(p(300.0, 0.0), p(300.0, 40.0), p(360.0, 20.0), up, false));
    d.create_dimension(DimGeom::Radius { center: p(300.0, 0.0), radius: 40.0, text_point: p(360.0, 40.0), chord: None });
    d.create_dimension(DimGeom::Diameter { center: p(300.0, 0.0), radius: 40.0, text_point: p(260.0, 60.0), chord: None });
    d.create_dimension(DimGeom::Ordinate { origin: Point2::ZERO, feature: p(0.0, 150.0), end: p(-40.0, 150.0), x: false });
    d.create_dimension(linear(p(300.0, 200.0), p(350.0, 200.0), p(350.0, 120.0), 0.0, false));
    d.create_dimension(DimGeom::Angular { vertex: p(350.0, 200.0), a1: 0.0, a2: std::f64::consts::PI, arc_point: p(350.0, 280.0) });
    d.create_dimension(linear(p(50.0, 100.0), p(0.0, 150.0), p(-60.0, 120.0), up, false));
    d
}

/// Slot, position of the object in the drawing, point, segment and parameter.
fn refs(d: &Document) -> Vec<Vec<(u8, usize, i64, u32, i64)>> {
    d.entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) => Some(x.assoc.iter().map(|r| (r.slot, d.entity_position(r.id).unwrap(), r.kind.code(), r.segment, (r.param * 1e6).round() as i64)).collect()),
            _ => None,
        })
        .collect()
}

#[test]
fn every_version() {
    let d = sample();
    assert_eq!(refs(&d).iter().map(Vec::len).collect::<Vec<_>>(), [2, 2, 2, 2, 1, 1, 1, 2, 3, 2]);
    // An intersection.
    let mut d = d;
    let (line, pl) = {
        let mut it = d.entities().map(|e| e.id);
        (it.next().unwrap(), it.next().unwrap())
    };
    let cross = d.add(Entity::new(Line::new(p(70.0, -10.0), p(70.0, 10.0))));
    let id = d.create_dimension(DimGeom::Linear { p1: p(70.0, 0.0), p2: p(100.0, 0.0), line_point: p(0.0, -60.0), angle: 0.0, aligned: false });
    let r = draftwork_core::DimRef { slot: 0, id: line, other: Some(cross), kind: draftwork_core::PointRef::Intersection, segment: 0, param: 0.7, inner: None };
    let near = draftwork_core::DimRef { slot: 1, id: line, other: None, kind: draftwork_core::PointRef::Near, segment: 0, param: 1.0, inner: None };
    assert_ne!(line, pl);
    d.set_references(id, vec![r, near]);
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2013, DwgVersion::R2018] {
        let path = dir.join(format!("draftwork_assoc_{v:?}.dwg"));
        draftwork_dwg::write_native(&d, &path, v).unwrap();
        let (mut r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        assert_eq!(refs(&r), refs(&d), "{v:?}");
        assert!(r.dropped.is_empty() && !r.can_undo());
        // They are live: the line moves and its dimension follows.
        let line = r.entities().next().unwrap().id;
        r.begin("MOVE");
        r.transform_entities(&[line], &Affine2::translation(p(0.0, 5.0)));
        r.commit();
        let dim = r.entities().find_map(|e| if let EntityKind::Dimension(x) = &e.kind { Some(x.clone()) } else { None }).unwrap();
        assert!(dim.def_point2.approx_eq(p(0.0, 5.0), 1e-9), "{v:?}");
        if std::env::var_os("DRAFTWORK_OUT").is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
    let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&d).as_bytes()).unwrap();
    assert_eq!(refs(&r), refs(&d), "dxf");
}

/// A drawing of AutoCAD (`DRAFTWORK_ACAD=file`): prints what its dimensions follow.
#[test]
fn autocad_file() {
    let Some(f) = std::env::var_os("DRAFTWORK_ACAD") else { return };
    let (d, _, _) = draftwork_dwg::read_file(f).unwrap();
    for r in refs(&d) {
        println!("{r:?}");
    }
    println!("dropped {:?}", d.dropped);
}
