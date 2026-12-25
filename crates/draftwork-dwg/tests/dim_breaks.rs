// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Breaks of dimensions (DIMBREAK, BREAKDATA objects) read from AutoCAD files and
//! written to and read from DXF and DWG files of every version.
//! `tests/data/dim_breaks_*.dwg` were made with AutoCAD: a dimension broken by three
//! lines (Auto), one with two manual breaks, one with both kinds.
//! `DRAFTWORK_OUT=folder` keeps the files.

use draftwork_core::{DimBreak, Document, EntityKind};
use draftwork_dwg::DwgVersion;

/// The breaks of every dimension, by the height of its line: manual ones by their
/// points, the others by the X of the line that makes them.
fn breaks(d: &Document) -> Vec<(i64, Vec<(i64, i64)>)> {
    let r = |v: f64| (v * 1000.0).round() as i64;
    let mut v: Vec<_> = d
        .entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) => {
                let mut b: Vec<(i64, i64)> = x
                    .breaks
                    .iter()
                    .map(|b| match b {
                        DimBreak::Manual(p, q) => (r(p.x), r(q.x)),
                        DimBreak::Object(o) => match d.entity(*o).map(|e| &e.kind) {
                            Some(EntityKind::Line(l)) => (r(l.start.x), -1),
                            _ => (0, 0),
                        },
                    })
                    .collect();
                b.sort();
                Some((r(x.definition_point.y), b))
            }
            _ => None,
        })
        .collect();
    v.sort();
    v
}

/// The dimension lines of every dimension (their Y and the X of their ends), by height.
fn dimension_lines(d: &Document) -> Vec<(i64, Vec<(i64, i64)>)> {
    let r = |v: f64| (v * 1000.0).round() as i64;
    let mut v: Vec<_> = d
        .entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) => {
                let y = x.definition_point.y;
                let mut l: Vec<(i64, i64)> = d
                    .block(&x.block)?
                    .entities
                    .iter()
                    .filter_map(|e| match &e.kind {
                        EntityKind::Line(l) if (l.start.y - y).abs() < 1e-9 && (l.end.y - y).abs() < 1e-9 => Some((r(l.start.x.min(l.end.x)), r(l.start.x.max(l.end.x)))),
                        _ => None,
                    })
                    .collect();
                l.sort();
                Some((r(y), l))
            }
            _ => None,
        })
        .collect();
    v.sort();
    v
}

fn data(name: &str) -> String {
    format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn dimension_breaks_of_autocad() {
    let expected = vec![
        (20000, vec![(20000, -1), (40000, -1), (60000, -1)]),
        (120000, vec![(20000, 25000), (60000, 70000)]),
        (220000, vec![(30000, -1), (60000, 70000)]),
    ];
    // Drawn by Draftwork as AutoCAD draws them (its dimension lines go under the
    // arrows, AutoCAD's stop at them).
    let drawn = vec![
        (20000, vec![(0, 18125), (21875, 38125), (41875, 58125), (61875, 100000)]),
        (120000, vec![(0, 20000), (25000, 60000), (70000, 100000)]),
        (220000, vec![(0, 28125), (31875, 60000), (70000, 100000)]),
    ];
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for f in ["dim_breaks_2000.dwg", "dim_breaks_2007.dwg", "dim_breaks_2018.dwg"] {
        let (d, _, _) = draftwork_dwg::read_file(data(f)).unwrap();
        assert!(d.dropped.is_empty(), "{f} {:?}", d.dropped);
        assert_eq!(breaks(&d), expected, "{f}");
        let mut again = d.clone();
        again.regenerate_dimensions(|_| true);
        assert_eq!(dimension_lines(&again), drawn, "{f}");
        for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2013, DwgVersion::R2018] {
            let path = dir.join(format!("draftwork_breaks_{v:?}_{f}"));
            draftwork_dwg::write_native(&again, &path, v).unwrap();
            let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
            assert!(r.dropped.is_empty(), "{f} {v:?} {:?}", r.dropped);
            assert_eq!(breaks(&r), expected, "{f} {v:?}");
            assert_eq!(dimension_lines(&r), drawn, "{f} {v:?}");
            if std::env::var_os("DRAFTWORK_OUT").is_none() {
                let _ = std::fs::remove_file(&path);
            }
        }
        let text = draftwork_dxf::write_string(&again);
        if let Some(out) = std::env::var_os("DRAFTWORK_OUT") {
            std::fs::write(std::path::Path::new(&out).join(format!("draftwork_breaks_{f}.dxf")), &text).unwrap();
        }
        let (r, _) = draftwork_dxf::read_bytes(text.as_bytes()).unwrap();
        assert!(r.dropped.is_empty(), "{f} DXF {:?}", r.dropped);
        assert_eq!(breaks(&r), expected, "{f} DXF");
    }
}
