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
    let r = draftwork_core::DimRef { slot: 0, id: line, other: Some(cross), kind: draftwork_core::PointRef::Intersection, segment: 0, param: 0.7, inner: None, other_inner: None, viewport: None };
    let near = draftwork_core::DimRef { slot: 1, id: line, other: None, kind: draftwork_core::PointRef::Near, segment: 0, param: 1.0, inner: None, other_inner: None, viewport: None };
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

/// Dimensions of two layouts (the active one and another) tied to objects of their
/// layout: kept in DXF and DWG files, and they follow them.
#[test]
fn layouts() {
    use draftwork_core::{Block, Layout};
    let mut d = sample();
    for (name, block, tab) in [("One", "*Paper_Space", 1), ("Two", "*Paper_Space4", 2)] {
        d.layouts.push(Layout { name: name.into(), block: block.into(), paper_width: 420.0, paper_height: 297.0, tab_order: tab });
        d.insert_block(Block::new(block, Point2::ZERO));
        let mut paper = d.extract_space(block);
        let y = 10.0 * tab as f64;
        paper.add(Entity::new(Circle { center: p(200.0, y), radius: 5.0 }));
        paper.add(Entity::new(Line::new(p(20.0, y), p(80.0, y))));
        paper.create_dimension(DimGeom::Linear { p1: p(20.0, y), p2: p(80.0, y), line_point: p(50.0, y + 20.0), angle: 0.0, aligned: false });
        d.merge_space(block, &paper);
    }
    // The objects named by their places in the layout blocks (a file adds the overall
    // viewport before them).
    let places = |d: &Document| -> Vec<(String, Vec<(u8, bool, i64)>)> {
        let mut out: Vec<_> = d
            .layouts
            .iter()
            .filter_map(|l| d.block(&l.block).map(|b| (l.name.clone(), b)))
            .flat_map(|(name, b)| {
                b.entities.iter().filter_map(move |e| match &e.kind {
                    EntityKind::Dimension(x) => {
                        let line = |i: u64| matches!(b.entities.get(i as usize).map(|e| &e.kind), Some(EntityKind::Line(_)));
                        Some((name.clone(), x.assoc.iter().map(|r| (r.slot, line(r.id.0), r.kind.code())).collect()))
                    }
                    _ => None,
                })
            })
            .collect();
        out.sort();
        out
    };
    let want = places(&d);
    assert_eq!(want.iter().map(|(_, r)| r.iter().filter(|x| x.1).count()).collect::<Vec<_>>(), [2, 2]);
    let check = |r: &Document, what: &str| {
        assert_eq!(places(r), want, "{what}");
        assert_eq!(refs(r), refs(&d), "{what}");
        // The line of a layout moves and its dimension follows.
        let l = r.layouts.iter().find(|l| l.name == "Two").unwrap();
        let mut paper = r.extract_space(&l.block);
        let line = paper.entities().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().id;
        paper.begin("MOVE");
        paper.transform_entities(&[line], &Affine2::translation(p(0.0, 5.0)));
        paper.commit();
        let dim = paper.entities().find_map(|e| if let EntityKind::Dimension(x) = &e.kind { Some(x.clone()) } else { None }).unwrap();
        assert!(dim.def_point2.approx_eq(p(20.0, 25.0), 1e-9), "{what} {:?}", dim.def_point2);
    };
    let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&d).as_bytes()).unwrap();
    check(&r, "dxf");
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2018] {
        let path = dir.join(format!("draftwork_assoc_layouts_{v:?}.dwg"));
        draftwork_dwg::write_native(&d, &path, v).unwrap();
        let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        check(&r, &format!("{v:?}"));
        if std::env::var_os("DRAFTWORK_OUT").is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Intersections of objects inside a block, with each other and with an object of the
/// model: kept in DXF and DWG files, and they follow the insert.
#[test]
fn crossings_inside_blocks() {
    use draftwork_core::entity::Insert;
    use draftwork_core::{Block, BlockPath, DimRef, EntityId, PointRef};
    let mut d = Document::new();
    let mut b = Block::new("BX", Point2::ZERO);
    b.entities = vec![Entity::new(Line::new(p(0.0, 0.0), p(100.0, 0.0))), Entity::new(Line::new(p(60.0, -20.0), p(60.0, 20.0)))];
    d.insert_block(b);
    let ins = d.add(Entity::new(Insert::new("BX", p(0.0, 300.0))));
    let line = d.add(Entity::new(Line::new(p(30.0, 270.0), p(30.0, 330.0))));
    let id = d.create_dimension(DimGeom::Linear { p1: p(60.0, 300.0), p2: p(30.0, 300.0), line_point: p(45.0, 260.0), angle: 0.0, aligned: false });
    let at = |i: u32| BlockPath::new(&[i]);
    let cross = |slot: u8, id: EntityId, inner: Option<BlockPath>, other_inner: Option<BlockPath>| DimRef { slot, id, other: Some(ins), kind: PointRef::Intersection, segment: 0, param: 0.5, inner, other_inner, viewport: None };
    d.set_references(id, vec![cross(0, ins, at(0), at(1)), cross(1, line, None, at(0))]);
    let crossings = |d: &Document| -> Vec<(u8, Option<BlockPath>, Option<BlockPath>, bool)> {
        d.entities()
            .filter_map(|e| match &e.kind {
                EntityKind::Dimension(x) => Some(x.assoc.iter().map(|r| (r.slot, r.inner, r.other_inner, matches!(d.entity(r.id).map(|e| &e.kind), Some(EntityKind::Insert(_))))).collect::<Vec<_>>()),
                _ => None,
            })
            .flatten()
            .collect()
    };
    let want = crossings(&d);
    assert_eq!(want, [(0, at(0), at(1), true), (1, None, at(0), false)]);
    let check = |mut r: Document, what: &str| {
        assert_eq!(crossings(&r), want, "{what}");
        // The insert moves and both points follow it.
        let ins = r.entities().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().id;
        r.begin("MOVE");
        r.transform_entities(&[ins], &Affine2::translation(p(5.0, 7.0)));
        r.commit();
        let dim = r.entities().find_map(|e| if let EntityKind::Dimension(x) = &e.kind { Some(x.clone()) } else { None }).unwrap();
        assert!(dim.def_point2.approx_eq(p(65.0, 307.0), 1e-9) && dim.def_point3.approx_eq(p(30.0, 307.0), 1e-9), "{what} {:?} {:?}", dim.def_point2, dim.def_point3);
    };
    let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&d).as_bytes()).unwrap();
    check(r, "dxf");
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2018] {
        let path = dir.join(format!("draftwork_assoc_crossings_{v:?}.dwg"));
        draftwork_dwg::write_native(&d, &path, v).unwrap();
        let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        check(r, &format!("{v:?}"));
        if std::env::var_os("DRAFTWORK_OUT").is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// A dimension of a layout tied to a line of the model through a viewport at half
/// scale: kept in DXF and DWG files, it follows the line and the viewport.
#[test]
fn layout_to_model() {
    use draftwork_core::entity::Viewport;
    use draftwork_core::{Block, DimRef, EntityId, Layout, PointRef};
    let mut d = Document::new();
    let line = d.add(Entity::new(Line::new(p(0.0, 0.0), p(100.0, 0.0))));
    d.layouts.push(Layout { name: "One".into(), block: "*Paper_Space".into(), paper_width: 420.0, paper_height: 297.0, tab_order: 1 });
    d.insert_block(Block::new("*Paper_Space", Point2::ZERO));
    let mut paper = d.extract_space("*Paper_Space");
    let vp = Viewport { center: p(110.0, 60.0), width: 200.0, height: 100.0, view_center: p(50.0, 0.0), view_height: 200.0, id: 2, ..Default::default() };
    paper.add(Entity::new(vp));
    paper.create_dimension(DimGeom::Linear { p1: p(85.0, 60.0), p2: p(135.0, 60.0), line_point: p(110.0, 80.0), angle: 0.0, aligned: false });
    d.merge_space("*Paper_Space", &paper);
    // Tied by hand: the viewport is the first object of the layout.
    let mut b = d.block("*Paper_Space").unwrap().clone();
    let EntityKind::Dimension(x) = &mut b.entities[1].kind else { panic!() };
    let tie = |slot: u8, kind: PointRef| DimRef { slot, id: line, other: None, kind, segment: 0, param: (slot as f64), inner: None, other_inner: None, viewport: Some(EntityId(0)) };
    x.assoc = vec![tie(0, PointRef::Start), tie(1, PointRef::End)];
    d.insert_block(b);
    let dim = |d: &Document| {
        let b = d.block("*Paper_Space").unwrap();
        b.entities.iter().find_map(|e| if let EntityKind::Dimension(x) = &e.kind { Some(x.clone()) } else { None }).unwrap()
    };
    let check = |mut r: Document, what: &str| {
        let x = dim(&r);
        assert_eq!(x.assoc.iter().map(|r| (r.slot, r.viewport.is_some(), r.kind.code())).collect::<Vec<_>>(), [(0, true, 13), (1, true, 1)], "{what}");
        // The line moves in the model: the dimension follows it on the paper.
        let line = r.entities().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().id;
        r.begin("MOVE");
        r.transform_entities(&[line], &Affine2::translation(p(0.0, 20.0)));
        r.commit();
        let x = dim(&r);
        assert!(x.def_point2.approx_eq(p(85.0, 70.0), 1e-9) && x.def_point3.approx_eq(p(135.0, 70.0), 1e-9), "{what} {:?}", x.def_point2);
        // Undone with the move.
        r.undo();
        assert!(dim(&r).def_point2.approx_eq(p(85.0, 60.0), 1e-9), "{what}");
        // The view of the viewport is panned: the dimension follows it.
        let mut paper = r.extract_space("*Paper_Space");
        let v = paper.entities().find(|e| matches!(&e.kind, EntityKind::Viewport(v) if v.id != 1)).unwrap().id;
        paper.modify(v, |e| {
            if let EntityKind::Viewport(v) = &mut e.kind {
                v.view_center = p(40.0, 0.0);
            }
        });
        r.merge_space("*Paper_Space", &paper);
        assert!(dim(&r).def_point2.approx_eq(p(90.0, 60.0), 1e-9), "{what} {:?}", dim(&r).def_point2);
    };
    let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&d).as_bytes()).unwrap();
    check(r, "dxf");
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2018] {
        let path = dir.join(format!("draftwork_assoc_layout_model_{v:?}.dwg"));
        draftwork_dwg::write_native(&d, &path, v).unwrap();
        let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        check(r, &format!("{v:?}"));
        if std::env::var_os("DRAFTWORK_OUT").is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
}
