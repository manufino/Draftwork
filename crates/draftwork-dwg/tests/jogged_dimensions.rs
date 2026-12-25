// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Jogged radius dimensions (LARGE_RADIAL_DIMENSION) read from AutoCAD files and
//! written to and read from DXF and DWG files of every version.
//! `tests/data/jogged_*.dwg` were made with AutoCAD (of a circle and of an arc).
//! `DRAFTWORK_OUT=folder` keeps the files.

use draftwork_core::dimension::DimGeom;
use draftwork_core::geom::Point2;
use draftwork_core::{DimensionType, Document, EntityKind};
use draftwork_dwg::DwgVersion;

type Jog = (i64, (i64, i64), (i64, i64), (i64, i64), (i64, i64), (i64, i64));

/// Radius, center, point on the arc, shown center, jog and text of every jogged radius.
fn jogs(d: &Document) -> Vec<Jog> {
    let r = |v: f64| (v * 1000.0).round() as i64;
    let p = |p: Point2| (r(p.x), r(p.y));
    let mut v: Vec<_> = d
        .entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) if x.dim_type == DimensionType::JoggedRadius => {
                Some((r(x.measurement), p(x.definition_point), p(x.def_point2), p(x.def_point3), p(x.def_point4), p(x.text_mid_point)))
            }
            _ => None,
        })
        .collect();
    v.sort();
    v
}

/// How many jogged radii follow a circle or an arc.
fn tied(d: &Document) -> usize {
    d.entities().filter(|e| matches!(&e.kind, EntityKind::Dimension(x) if x.dim_type == DimensionType::JoggedRadius && x.assoc.len() == 1)).count()
}

fn out() -> std::path::PathBuf {
    std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir)
}

fn check(doc: &Document, name: &str, want: &[Jog]) {
    for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2013, DwgVersion::R2018] {
        let path = out().join(format!("draftwork_jog_{name}_{v:?}.dwg"));
        draftwork_dwg::write_native(doc, &path, v).unwrap();
        let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        assert!(r.dropped.is_empty(), "{name} {v:?} {:?}", r.dropped);
        assert_eq!(jogs(&r), want, "{name} {v:?}");
        assert_eq!(tied(&r), tied(doc), "{name} {v:?}");
        if std::env::var_os("DRAFTWORK_OUT").is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
    let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(doc).as_bytes()).unwrap();
    assert_eq!(jogs(&r), want, "{name} DXF");
    assert_eq!(tied(&r), tied(doc), "{name} DXF");
}

#[test]
fn jogged_dimensions_of_autocad() {
    let want = vec![
        (50000, (0, 0), (47434, 15811), (80000, -20000), (70000, 0), (60000, 20000)),
        (100000, (200000, 0), (283488, 55043), (250000, 0), (281785, 37438), (271065, 46852)),
    ];
    for f in ["jogged_2000.dwg", "jogged_2007.dwg", "jogged_2018.dwg"] {
        let (d, _, _) = draftwork_dwg::read_file(format!("{}/tests/data/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert_eq!(jogs(&d), want, "{f}");
        // Tied to their circle and arc, as AutoCAD tied them.
        assert!(d.dropped.is_empty(), "{f} {:?}", d.dropped);
        assert_eq!(tied(&d), 2, "{f}");
        check(&d, &format!("kept_{f}"), &want);
        let mut drawn = d.clone();
        assert_eq!(drawn.regenerate_dimensions(|x| x.dim_type == DimensionType::JoggedRadius), 2);
        check(&drawn, &format!("drawn_{f}"), &want);
    }
}

#[test]
fn jogged_dimensions_in_every_version() {
    let mut d = Document::new();
    let center = Point2::new(-100.0, 0.0);
    d.create_dimension(DimGeom::JoggedRadius { center, chord: Point2::new(0.0, 0.0), shown: Point2::new(-40.0, -30.0), jog: Point2::new(-20.0, -5.0), text_point: Point2::new(-10.0, 0.0) });
    let want = jogs(&d);
    assert_eq!(want.len(), 1);
    assert_eq!(want[0].0, 100000);
    // The jog is where it is drawn: halfway between the two lines.
    assert_eq!(want[0].4 .1, -15000);
    check(&d, "new", &want);
}

/// The arc symbol (DIMARCSYM) and the jog angle (DIMJOGANG) of the dimension styles:
/// fields of AutoCAD 2007 and later, xdata of AutoCAD 2000 and 2004.
#[test]
fn arc_symbol_and_jog_angle_of_the_styles() {
    let styles = |d: &Document| -> Vec<(String, u8, i64)> {
        let mut v: Vec<_> = d.dim_styles.iter().filter(|s| s.name.starts_with("STILE")).map(|s| (s.name.clone(), s.arc_symbol, (s.jog_angle.to_degrees() * 1000.0).round() as i64)).collect();
        v.sort();
        v
    };
    let want = vec![("STILE2".to_string(), 1, 30000), ("STILE3".to_string(), 2, 60000)];
    for f in ["dimstyle_arc_jog_2000.dwg", "dimstyle_arc_jog_2004.dwg", "dimstyle_arc_jog_2018.dwg"] {
        let (d, _, _) = draftwork_dwg::read_file(format!("{}/tests/data/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert_eq!(styles(&d), want, "{f}");
        for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2018] {
            let path = out().join(format!("draftwork_dimstyle_{v:?}_{f}"));
            draftwork_dwg::write_native(&d, &path, v).unwrap();
            let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
            assert_eq!(styles(&r), want, "{f} {v:?}");
            if std::env::var_os("DRAFTWORK_OUT").is_none() {
                let _ = std::fs::remove_file(&path);
            }
        }
        let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&d).as_bytes()).unwrap();
        assert_eq!(styles(&r), want, "{f} DXF");
    }
}
