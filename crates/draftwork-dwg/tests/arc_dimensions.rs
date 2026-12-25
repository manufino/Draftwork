// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Arc length dimensions (ARC_DIMENSION) read from AutoCAD files and written to and
//! read from DXF and DWG files of every version. `tests/data/arc_dims_*.dwg` were made
//! with AutoCAD (a partial one, a whole one and one with a leader).
//! `DRAFTWORK_OUT=folder` keeps the files.

use draftwork_core::dimension::DimGeom;
use draftwork_core::{DimensionType, Document, EntityKind};
use draftwork_core::geom::Point2;
use draftwork_dwg::DwgVersion;
use std::f64::consts::PI;

/// Measurement, center, arc ends, partial and leader of every arc length dimension.
fn arcs(d: &Document) -> Vec<(i64, (i64, i64), (i64, i64), (i64, i64), bool, bool)> {
    let r = |v: f64| (v * 1000.0).round() as i64;
    let p = |p: Point2| (r(p.x), r(p.y));
    let mut v: Vec<_> = d
        .entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) if x.dim_type == DimensionType::ArcLength => Some((r(x.measurement), p(x.def_point4), p(x.def_point2), p(x.def_point3), x.arc_partial, x.arc_leader)),
            _ => None,
        })
        .collect();
    v.sort();
    v
}

/// The kinds of points (DIMASSOC codes) every arc length dimension is tied to, by
/// measurement.
fn ties(d: &Document) -> Vec<(i64, Vec<i64>)> {
    let mut v: Vec<_> = d
        .entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) if x.dim_type == DimensionType::ArcLength => Some(((x.measurement * 1000.0).round() as i64, x.assoc.iter().map(|r| r.kind.code()).collect())),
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
fn arc_dimensions_of_autocad() {
    let expected = vec![
        (10472, (100000, 0), (110000, 0), (105000, 8660), false, false),
        (20944, (0, -40000), (10000, -22679), (-10000, -22679), true, false),
        (31416, (200000, 0), (210000, 0), (190000, 0), false, true),
    ];
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for f in ["arc_dims_2000.dwg", "arc_dims_2007.dwg", "arc_dims_2018.dwg"] {
        let (d, _, _) = draftwork_dwg::read_file(data(f)).unwrap();
        assert_eq!(arcs(&d), expected, "{f}");
        // Tied to their arcs as AutoCAD tied them: ends (or points) and center.
        assert!(d.dropped.is_empty(), "{f} {:?}", d.dropped);
        let tied = vec![(10472, vec![13, 1, 3]), (20944, vec![10, 10, 3]), (31416, vec![13, 1, 3])];
        assert_eq!(ties(&d), tied, "{f}");
        // Written again, untouched and drawn again by Draftwork.
        let mut drawn = d.clone();
        drawn.regenerate_dimensions(|x| x.dim_type == DimensionType::ArcLength);
        for (doc, what) in [(&d, "kept"), (&drawn, "drawn")] {
            for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2018] {
                let path = dir.join(format!("draftwork_arcdim_{what}_{v:?}_{f}"));
                draftwork_dwg::write_native(doc, &path, v).unwrap();
                let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
                assert!(r.dropped.is_empty(), "{f} {what} {v:?} {:?}", r.dropped);
                assert_eq!(arcs(&r), expected, "{f} {what} {v:?}");
                assert_eq!(ties(&r), tied, "{f} {what} {v:?}");
                if std::env::var_os("DRAFTWORK_OUT").is_none() {
                    let _ = std::fs::remove_file(&path);
                }
            }
            let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(doc).as_bytes()).unwrap();
            assert_eq!(arcs(&r).len(), 3, "{f} {what} DXF");
            assert_eq!(ties(&r), tied, "{f} {what} DXF");
        }
    }
}

#[test]
fn arc_dimensions_in_every_version() {
    let mut d = Document::new();
    let c = Point2::new(5.0, 5.0);
    d.create_dimension(DimGeom::ArcLength { center: c, radius: 10.0, a1: 0.25 * PI, a2: 1.5 * PI, arc_point: Point2::new(5.0, 20.0), partial: false, leader: true });
    d.create_dimension(DimGeom::ArcLength { center: c, radius: 10.0, a1: 1.75 * PI, a2: 0.1 * PI, arc_point: Point2::new(20.0, 5.0), partial: true, leader: false });
    let want = arcs(&d);
    assert_eq!(want.len(), 2);
    assert!(want.iter().any(|a| a.0 == (10.0 * 1.25 * PI * 1000.0).round() as i64 && a.5));
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2013, DwgVersion::R2018] {
        let path = dir.join(format!("draftwork_arcdims_{v:?}.dwg"));
        draftwork_dwg::write_native(&d, &path, v).unwrap();
        let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        assert!(r.dropped.is_empty(), "{v:?} {:?}", r.dropped);
        assert_eq!(arcs(&r), want, "{v:?}");
        if std::env::var_os("DRAFTWORK_OUT").is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
    let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&d).as_bytes()).unwrap();
    assert_eq!(arcs(&r), want, "DXF");
    // Mirrored, the same arc is measured.
    let ids: Vec<_> = d.entities().map(|e| e.id).collect();
    d.transform_entities(&ids, &draftwork_core::geom::Affine2::mirror(Point2::ZERO, Point2::new(0.0, 1.0)));
    d.regenerate_dimensions(|_| true);
    let mut after: Vec<i64> = arcs(&d).iter().map(|a| a.0).collect();
    let mut before: Vec<i64> = want.iter().map(|a| a.0).collect();
    after.sort();
    before.sort();
    assert_eq!(after, before);
}

/// Arc length dimensions of arc segments of a polyline, whole and partial, tied by
/// AutoCAD to the segments (`tests/data/arc_dims_polyline_*.dwg`, and
/// `arc_dims_heavy_polyline_*.dwg` with a POLYLINE, tied to its vertices): kept tied in
/// DXF and DWG files of every version.
#[test]
fn arc_dimensions_of_polyline_segments() {
    let segments = |d: &Document| {
        let mut v: Vec<_> = d
            .entities()
            .filter_map(|e| match &e.kind {
                EntityKind::Dimension(x) if x.dim_type == DimensionType::ArcLength => {
                    Some(((x.measurement * 1000.0).round() as i64, x.assoc.iter().map(|r| (r.kind.code(), r.segment)).collect::<Vec<_>>()))
                }
                _ => None,
            })
            .collect();
        v.sort();
        v
    };
    let tied = vec![(11132, vec![(10, 4), (10, 4), (3, 4)]), (31416, vec![(13, 2), (1, 2), (3, 2)])];
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for f in ["arc_dims_polyline_2000.dwg", "arc_dims_polyline_2004.dwg", "arc_dims_polyline_2018.dwg", "arc_dims_heavy_polyline_2000.dwg", "arc_dims_heavy_polyline_2018.dwg"] {
        let (d, _, _) = draftwork_dwg::read_file(data(f)).unwrap();
        assert!(d.dropped.is_empty(), "{f} {:?}", d.dropped);
        assert_eq!(segments(&d), tied, "{f}");
        for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2018] {
            let path = dir.join(format!("draftwork_arcdim_polyline_{v:?}_{f}"));
            draftwork_dwg::write_native(&d, &path, v).unwrap();
            let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
            assert!(r.dropped.is_empty(), "{f} {v:?} {:?}", r.dropped);
            assert_eq!(segments(&r), tied, "{f} {v:?}");
            if std::env::var_os("DRAFTWORK_OUT").is_none() {
                let _ = std::fs::remove_file(&path);
            }
        }
        let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&d).as_bytes()).unwrap();
        assert_eq!(segments(&r), tied, "{f} DXF");
    }
}

/// A part of a clockwise arc segment, measured and tied in Draftwork: written clockwise
/// as AutoCAD writes it, read back the same, still tied.
#[test]
fn partial_arc_dimension_of_a_clockwise_segment() {
    use draftwork_core::{Entity, Polyline};
    let mut d = Document::new();
    let q = -(PI / 8.0).tan();
    let mut l = Polyline::from_points(&[Point2::new(0.0, 0.0), Point2::new(60.0, 50.0), Point2::new(80.0, 70.0)], false);
    l.vertices[1].bulge = q;
    d.add(Entity::new(EntityKind::Polyline(l)));
    let c = Point2::new(80.0, 50.0);
    d.create_dimension(DimGeom::ArcLength { center: c, radius: 20.0, a1: 2.2, a2: 2.9, arc_point: c.polar(2.55, 30.0), partial: true, leader: false });
    let want = arcs(&d);
    let tied = |d: &Document| d.entities().find_map(|e| match &e.kind {
        EntityKind::Dimension(x) => Some(x.assoc.iter().map(|r| (r.slot, r.kind.code(), r.segment, (r.param * 1e6).round() as i64)).collect::<Vec<_>>()),
        _ => None,
    });
    let refs = tied(&d);
    assert_eq!(refs, Some(vec![(0, 10, 2, 2_200_000), (1, 10, 2, 2_900_000), (2, 3, 2, 1_570_796)]));
    let text = draftwork_dxf::write_string(&d);
    assert!(text.contains("\n 40\n2.9\n 41\n2.2\n"), "written clockwise");
    let (r, _) = draftwork_dxf::read_bytes(text.as_bytes()).unwrap();
    assert_eq!(arcs(&r), want, "DXF");
    assert_eq!(tied(&r), refs, "DXF");
    let dir = std::env::temp_dir();
    for v in [DwgVersion::R2000, DwgVersion::R2018] {
        let path = dir.join(format!("draftwork_arcdim_clockwise_{v:?}.dwg"));
        draftwork_dwg::write_native(&d, &path, v).unwrap();
        let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(r.dropped.is_empty(), "{v:?} {:?}", r.dropped);
        assert_eq!(arcs(&r), want, "{v:?}");
        assert_eq!(tied(&r), refs, "{v:?}");
    }
}
