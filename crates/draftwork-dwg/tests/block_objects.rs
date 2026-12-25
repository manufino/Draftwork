// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Dimensions tied to objects inside blocks (DIMASSOC naming the inserts they are in),
//! read from AutoCAD files, found for new dimensions, followed when the inserts move
//! as AutoCAD follows them, and written to and read from DXF and DWG files.
//! `tests/data/block_objects_*.dwg` were made with AutoCAD: a block PEZZO (a line from
//! 0,0 to 40,0 and a circle at 20,20 of radius 10) inserted at 200,0, a block GRUPPO
//! holding a PEZZO, inserted at 100,100; a linear dimension of the line of the first
//! PEZZO, a radius of its circle, a linear dimension of the line of the PEZZO in GRUPPO.
//! `DRAFTWORK_OUT=folder` keeps the files.

use draftwork_core::entity::{DimensionType, Insert};
use draftwork_core::geom::{Affine2, Point2};
use draftwork_core::{Document, EntityKind};
use draftwork_dwg::DwgVersion;

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

/// Per dimension (by type and measurement before the changes): its main points,
/// rounded, and its references, with the depth of the objects inside blocks.
fn dims(d: &Document) -> Vec<(u8, Vec<(i64, i64)>, Vec<usize>)> {
    let r = |q: Point2| ((q.x * 1000.0).round() as i64, (q.y * 1000.0).round() as i64);
    let mut v: Vec<_> = d
        .entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) => {
                let pts = match x.dim_type {
                    DimensionType::Radius => vec![r(x.definition_point), r(x.def_point2)],
                    _ => vec![r(x.def_point2), r(x.def_point3), r(x.definition_point)],
                };
                Some((x.dim_type as u8, pts, x.assoc.iter().map(|a| a.inner.map_or(0, |i| i.indices().len())).collect()))
            }
            _ => None,
        })
        .collect();
    v.sort();
    v
}

/// The changes made in AutoCAD: the PEZZO at 200,0 moved by 5,10, GRUPPO rotated by
/// 30° about 100,100.
fn change(d: &mut Document) {
    let find = |d: &Document, f: &dyn Fn(&Insert) -> bool| d.entities().find(|e| matches!(&e.kind, EntityKind::Insert(i) if f(i))).unwrap().id;
    let pezzo = find(d, &|i| i.block == "PEZZO" && i.insert == p(200.0, 0.0));
    let gruppo = find(d, &|i| i.block == "GRUPPO");
    d.begin("TEST");
    d.transform_entities(&[pezzo], &Affine2::translation(p(5.0, 10.0)));
    d.commit();
    d.begin("TEST");
    d.transform_entities(&[gruppo], &Affine2::rotate_about(p(100.0, 100.0), 30f64.to_radians()));
    d.commit();
}

fn data(name: &str) -> String {
    format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn dimensions_of_objects_inside_blocks() {
    let pts = |v: &[(f64, f64)]| v.iter().map(|q| ((q.0 * 1000.0).round() as i64, (q.1 * 1000.0).round() as i64)).collect::<Vec<_>>();
    let rad = DimensionType::Radius as u8;
    let lin = DimensionType::Linear as u8;
    let mut read = vec![
        (lin, pts(&[(200.0, 0.0), (240.0, 0.0), (240.0, -20.0)]), vec![1, 1]),
        (rad, pts(&[(220.0, 20.0), (228.3205, 25.547)]), vec![1]),
        (lin, pts(&[(100.0, 100.0), (140.0, 100.0), (140.0, 80.0)]), vec![2, 2]),
    ];
    // As AutoCAD left them after the same changes.
    let mut changed = vec![
        (lin, pts(&[(205.0, 10.0), (245.0, 10.0), (245.0, -10.0)]), vec![1, 1]),
        (rad, pts(&[(225.0, 30.0), (233.3205, 35.547)]), vec![1]),
        (lin, pts(&[(100.0, 100.0), (134.641, 120.0), (134.641, 80.0)]), vec![2, 2]),
    ];
    read.sort();
    changed.sort();
    let close = |a: &[(u8, Vec<(i64, i64)>, Vec<usize>)], b: &[(u8, Vec<(i64, i64)>, Vec<usize>)]| {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.0 == y.0 && x.2 == y.2 && x.1.iter().zip(&y.1).all(|(p, q)| (p.0 - q.0).abs() <= 1 && (p.1 - q.1).abs() <= 1))
    };
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for f in ["block_objects_2000.dwg", "block_objects_2018.dwg"] {
        let (d, _, _) = draftwork_dwg::read_file(data(f)).unwrap();
        assert!(d.dropped.is_empty(), "{f} {:?}", d.dropped);
        assert!(close(&dims(&d), &read), "{f} {:?}", dims(&d));
        // A new dimension on the same points is tied to the same objects.
        for e in d.entities() {
            if let EntityKind::Dimension(x) = &e.kind {
                assert_eq!(d.find_references(x), x.assoc, "{f}");
            }
        }
        let mut moved = d.clone();
        change(&mut moved);
        assert!(close(&dims(&moved), &changed), "{f} {:?}", dims(&moved));
        for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2013, DwgVersion::R2018] {
            let path = dir.join(format!("draftwork_blocks_{v:?}_{f}"));
            draftwork_dwg::write_native(&d, &path, v).unwrap();
            let (mut r, _, _) = draftwork_dwg::read_file(&path).unwrap();
            assert!(r.dropped.is_empty(), "{f} {v:?} {:?}", r.dropped);
            assert!(close(&dims(&r), &read), "{f} {v:?} {:?}", dims(&r));
            change(&mut r);
            assert!(close(&dims(&r), &changed), "{f} {v:?}");
            if std::env::var_os("DRAFTWORK_OUT").is_none() {
                let _ = std::fs::remove_file(&path);
            }
        }
        let text = draftwork_dxf::write_string(&d);
        if let Some(out) = std::env::var_os("DRAFTWORK_OUT") {
            std::fs::write(std::path::Path::new(&out).join(format!("draftwork_blocks_{f}.dxf")), &text).unwrap();
        }
        let (mut r, _) = draftwork_dxf::read_bytes(text.as_bytes()).unwrap();
        assert!(r.dropped.is_empty(), "{f} DXF {:?}", r.dropped);
        assert!(close(&dims(&r), &read), "{f} DXF {:?}", dims(&r));
        change(&mut r);
        assert!(close(&dims(&r), &changed), "{f} DXF");
    }
}
