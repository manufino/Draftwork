// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Dimensions keep their definition in every DWG version. `DRAFTWORK_OUT=folder` keeps
//! the files.

use draftwork_core::dimension::DimGeom;
use draftwork_core::geom::{Affine2, Point2};
use draftwork_core::{Dimension, DimensionType, Document, EntityKind};
use draftwork_dwg::DwgVersion;

fn change(d: &mut Document, id: draftwork_core::EntityId, f: impl FnOnce(&mut Dimension)) {
    d.modify(id, |e| {
        if let EntityKind::Dimension(x) = &mut e.kind {
            f(x);
        }
    });
    assert!(d.regenerate_dimension(id));
}

fn sample() -> Document {
    let p = Point2::new;
    let mut d = Document::new();
    let linear = |y: f64| DimGeom::Linear { p1: p(0.0, y), p2: p(100.0, y), line_point: p(0.0, y + 20.0), angle: 0.0, aligned: false };
    let id = d.create_dimension(linear(0.0));
    change(&mut d, id, |x| x.oblique = 60f64.to_radians());
    let id = d.create_dimension(linear(100.0));
    change(&mut d, id, |x| (x.text_moved, x.text_mid_point, x.text_rotation) = (true, p(80.0, 140.0), 0.5));
    let id = d.create_dimension(linear(200.0));
    d.transform_entities(&[id], &Affine2::rotation(30f64.to_radians()));
    let id = d.create_dimension(linear(300.0));
    d.transform_entities(&[id], &Affine2::scale(2.0, 2.0));
    d.create_dimension(DimGeom::Ordinate { origin: Point2::ZERO, feature: p(300.0, 50.0), end: p(310.0, 100.0), x: true });
    d.create_dimension(DimGeom::Ordinate { origin: Point2::ZERO, feature: p(300.0, 50.0), end: p(400.0, 50.0), x: false });
    let id = d.create_dimension(DimGeom::Angular { vertex: p(500.0, 0.0), a1: 0.2, a2: 1.2, arc_point: Point2::new(500.0, 0.0).polar(0.6, 60.0) });
    change(&mut d, id, |x| {
        x.dim_type = DimensionType::Angular;
        (x.def_point2, x.def_point3) = (p(500.0, 0.0), Point2::new(500.0, 0.0).polar(0.2, 50.0));
        (x.def_point4, x.definition_point) = (p(500.0, 0.0), Point2::new(500.0, 0.0).polar(1.2, 50.0));
        x.def_point5 = Point2::new(500.0, 0.0).polar(0.6, 60.0);
    });
    d.create_dimension(DimGeom::Radius { center: p(700.0, 0.0), radius: 30.0, text_point: p(760.0, 40.0), chord: None });
    d
}

fn key(d: &Document) -> Vec<String> {
    d.entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) => {
                use DimensionType::*;
                let f = |v: f64| format!("{:.6}", v + 0.0).replace("-0.000000", "0.000000");
                let p = |q: Point2| format!("({},{})", f(q.x), f(q.y));
                let mut s = format!("{:?} {} {} {} m{}", x.dim_type, p(x.definition_point), p(x.def_point2), p(x.text_mid_point), f(x.measurement));
                if !matches!(x.dim_type, Radius | Diameter) {
                    s += &p(x.def_point3);
                }
                if matches!(x.dim_type, Angular | Angular3Point) {
                    s += &p(x.def_point4);
                }
                if x.dim_type == Angular {
                    s += &p(x.def_point5);
                }
                Some(s + &format!(" x{} moved{} rot{} obl{} line{}", x.ordinate_x, x.text_moved, f(x.text_rotation), f(x.oblique), f(x.rotation)))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn every_version() {
    let d = sample();
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2013, DwgVersion::R2018] {
        let path = dir.join(format!("draftwork_dims_{v:?}.dwg"));
        draftwork_dwg::write_native(&d, &path, v).unwrap();
        let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        assert_eq!(key(&r), key(&d), "{v:?}");
        if std::env::var_os("DRAFTWORK_OUT").is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
}
