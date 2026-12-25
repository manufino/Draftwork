// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Angular dimensions between two lines tied to them (DIMASSOC), read from AutoCAD
//! files, followed when the lines change as AutoCAD follows them, and written to and
//! read from DXF and DWG files of every version.
//! `tests/data/line_angles_*.dwg` were made with AutoCAD: angles between two lines,
//! a line and a straight segment of a polyline, two segments of the same polyline, a
//! line and a segment of an old polyline (POLYLINE).
//! `DRAFTWORK_OUT=folder` keeps the files.

use draftwork_core::{Document, EntityId, EntityKind};
use draftwork_dwg::DwgVersion;
use draftwork_core::geom::{Affine2, Point2};

fn p(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}

/// The points of every angle between two lines (13, 14, 15, 10, 16), rounded, with
/// how many of them are tied.
fn angles(d: &Document) -> Vec<(Vec<(i64, i64)>, usize)> {
    let r = |q: Point2| ((q.x * 1000.0).round() as i64, (q.y * 1000.0).round() as i64);
    let mut v: Vec<_> = d
        .entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) if x.dim_type == draftwork_core::entity::DimensionType::Angular => {
                Some((vec![r(x.def_point2), r(x.def_point3), r(x.def_point4), r(x.definition_point), r(x.def_point5)], x.assoc.len()))
            }
            _ => None,
        })
        .collect();
    v.sort();
    v
}

/// The object whose first point is `at`.
fn starting_at(d: &Document, at: Point2) -> EntityId {
    d.entities()
        .find(|e| match &e.kind {
            EntityKind::Line(l) => l.start.approx_eq(at, 1e-9),
            EntityKind::Polyline(pl) => pl.vertices[0].pos.approx_eq(at, 1e-9),
            _ => false,
        })
        .map(|e| e.id)
        .unwrap()
}

/// The changes made in AutoCAD, one at a time.
fn change(d: &mut Document) {
    let moves = [
        (p(0.0, 0.0), Affine2::translation(p(0.0, 10.0))),
        (p(210.0, -50.0), Affine2::rotate_about(p(260.0, 60.0), 20f64.to_radians())),
        (p(300.0, 300.0), Affine2::translation(p(-10.0, 20.0))),
    ];
    for (at, t) in moves {
        let id = if at == p(0.0, 0.0) {
            // The horizontal line, not the other one from the same point.
            d.entities().find(|e| matches!(&e.kind, EntityKind::Line(l) if l.start == at && l.end == p(100.0, 0.0))).unwrap().id
        } else {
            starting_at(d, at)
        };
        d.begin("TEST");
        d.transform_entities(&[id], &t);
        d.commit();
    }
    let both = [starting_at(d, p(0.0, 200.0)), starting_at(d, p(0.0, 300.0))];
    d.begin("TEST");
    d.transform_entities(&both, &Affine2::translation(p(50.0, 30.0)));
    d.commit();
}

fn data(name: &str) -> String {
    format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn line_angles_of_autocad() {
    let pts = |v: [(f64, f64); 5]| v.iter().map(|q| ((q.0 * 1000.0).round() as i64, (q.1 * 1000.0).round() as i64)).collect::<Vec<_>>();
    let mut read = vec![
        (pts([(0.0, 0.0), (70.0, 70.0), (0.0, 0.0), (100.0, 0.0), (61.0905, 16.3692)]), 4),
        (pts([(210.0, -50.0), (260.0, 60.0), (200.0, 0.0), (300.0, 0.0), (292.736, 24.065)]), 4),
        (pts([(100.0, 300.0), (100.0, 400.0), (0.0, 200.0), (100.0, 200.0), (73.0742, 246.6369)]), 4),
        (pts([(100.0, 300.0), (100.0, 400.0), (0.0, 300.0), (100.0, 300.0), (85.8579, 324.4949)]), 4),
        (pts([(300.0, 200.0), (400.0, 250.0), (300.0, 300.0), (400.0, 300.0), (389.5292, 282.7896)]), 4),
    ];
    // As AutoCAD left them after the same changes.
    let mut changed = vec![
        (pts([(0.0, 0.0), (70.0, 70.0), (0.0, 10.0), (100.0, 10.0), (71.0905, 26.3692)]), 4),
        (pts([(250.6376, -60.4672), (260.0, 60.0), (200.0, 0.0), (300.0, 0.0), (312.1461, 30.8688)]), 4),
        (pts([(150.0, 330.0), (150.0, 430.0), (50.0, 230.0), (150.0, 230.0), (123.0742, 276.6369)]), 4),
        (pts([(150.0, 330.0), (150.0, 430.0), (50.0, 330.0), (150.0, 330.0), (135.8579, 354.4949)]), 4),
        (pts([(300.0, 200.0), (400.0, 250.0), (290.0, 320.0), (390.0, 320.0), (429.5292, 302.7896)]), 4),
    ];
    read.sort();
    changed.sort();
    // AutoCAD writes its points to 4 decimals here: compared to 1/1000.
    let close = |a: &[(Vec<(i64, i64)>, usize)], b: &[(Vec<(i64, i64)>, usize)]| {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.1 == y.1 && x.0.iter().zip(&y.0).all(|(p, q)| (p.0 - q.0).abs() <= 1 && (p.1 - q.1).abs() <= 1))
    };
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for f in ["line_angles_2000.dwg", "line_angles_2007.dwg", "line_angles_2018.dwg"] {
        let (d, _, _) = draftwork_dwg::read_file(data(f)).unwrap();
        assert!(d.dropped.is_empty(), "{f} {:?}", d.dropped);
        assert!(close(&angles(&d), &read), "{f} {:?}", angles(&d));
        let mut moved = d.clone();
        change(&mut moved);
        assert!(close(&angles(&moved), &changed), "{f} {:?}", angles(&moved));
        for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2013, DwgVersion::R2018] {
            let path = dir.join(format!("draftwork_angles_{v:?}_{f}"));
            draftwork_dwg::write_native(&d, &path, v).unwrap();
            let (mut r, _, _) = draftwork_dwg::read_file(&path).unwrap();
            assert!(r.dropped.is_empty(), "{f} {v:?} {:?}", r.dropped);
            assert!(close(&angles(&r), &read), "{f} {v:?}");
            change(&mut r);
            assert!(close(&angles(&r), &changed), "{f} {v:?}");
            if std::env::var_os("DRAFTWORK_OUT").is_none() {
                let _ = std::fs::remove_file(&path);
            }
        }
        let text = draftwork_dxf::write_string(&d);
        if let Some(out) = std::env::var_os("DRAFTWORK_OUT") {
            std::fs::write(std::path::Path::new(&out).join(format!("draftwork_angles_{f}.dxf")), &text).unwrap();
        }
        let (mut r, _) = draftwork_dxf::read_bytes(text.as_bytes()).unwrap();
        assert!(r.dropped.is_empty(), "{f} DXF {:?}", r.dropped);
        change(&mut r);
        assert!(close(&angles(&r), &changed), "{f} DXF");
    }
}
