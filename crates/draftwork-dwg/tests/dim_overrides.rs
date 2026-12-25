// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Overrides of the dimension style on single dimensions (DIMOVERRIDE, the ACAD DSTYLE
//! xdata) read from AutoCAD files, used to draw the dimensions again and written to and
//! read from DXF and DWG files of every version.
//! `tests/data/dim_overrides_*.dwg` were made with AutoCAD: a linear dimension with
//! DIMDEC 3, DIMPOST "<> mm", DIMLFAC 2, DIMTXSTY ROM, DIMCLRD 1, DIMCLRT 3,
//! DIMLUNIT 4, DIMZIN 8, DIMRND 0.5, DIMTAD 0, DIMGAP 1, DIMDSEP ","; an angular one
//! with DIMAUNIT 1, DIMADEC 2, DIMAZIN 2, DIMBLK _DOT.
//! `DRAFTWORK_OUT=folder` keeps the files.

use draftwork_core::entity::{DimValue, DimensionType};
use draftwork_core::{Document, EntityKind};
use draftwork_dwg::DwgVersion;

/// The overrides of every dimension, by kind.
fn overrides(d: &Document) -> Vec<(bool, Vec<(i16, DimValue)>)> {
    let mut v: Vec<_> = d
        .entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) => Some((x.dim_type == DimensionType::Linear, x.overrides.other.clone())),
            _ => None,
        })
        .collect();
    v.sort_by_key(|x| x.0);
    v
}

/// The texts of the dimensions, drawn again by Draftwork, by kind.
fn texts(d: &Document) -> Vec<String> {
    let mut d = d.clone();
    d.regenerate_dimensions(|_| true);
    let mut v: Vec<(bool, String)> = d
        .entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) => Some((x.dim_type == DimensionType::Linear, d.block(&x.block)?.entities.iter().find_map(|e| match &e.kind {
                EntityKind::Text(t) => Some(format!("{} {}", t.value, t.style)),
                EntityKind::MText(t) => Some(format!("{} {}", t.value, t.style)),
                _ => None,
            })?)),
            _ => None,
        })
        .collect();
    v.sort();
    v.into_iter().map(|x| x.1).collect()
}

fn data(name: &str) -> String {
    format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn dimension_overrides_of_autocad() {
    use DimValue::*;
    let expected = vec![
        (false, vec![(79, Int(2)), (179, Int(2)), (275, Int(1)), (342, Text("_Dot".into()))]),
        (
            true,
            vec![
                (3, Text("<> mm".into())),
                (45, Real(0.5)),
                (77, Int(0)),
                (78, Int(8)),
                (144, Real(2.0)),
                (147, Real(1.0)),
                (176, Int(1)),
                (178, Int(3)),
                (271, Int(3)),
                (277, Int(4)),
                (278, Int(44)),
                (340, Text("ROM".into())),
            ],
        ),
    ];
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for f in ["dim_overrides_2000.dwg", "dim_overrides_2018.dwg"] {
        let (d, _, _) = draftwork_dwg::read_file(data(f)).unwrap();
        assert_eq!(overrides(&d), expected, "{f}");
        // As AutoCAD draws them.
        let drawn = texts(&d);
        assert_eq!(drawn, ["90°0' Standard", "16'-8\" mm ROM"], "{f}");
        for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2013, DwgVersion::R2018] {
            let path = dir.join(format!("draftwork_overrides_{v:?}_{f}"));
            draftwork_dwg::write_native(&d, &path, v).unwrap();
            let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
            assert_eq!(overrides(&r), expected, "{f} {v:?}");
            assert_eq!(texts(&r), drawn, "{f} {v:?}");
            if std::env::var_os("DRAFTWORK_OUT").is_none() {
                let _ = std::fs::remove_file(&path);
            }
        }
        let text = draftwork_dxf::write_string(&d);
        if let Some(out) = std::env::var_os("DRAFTWORK_OUT") {
            std::fs::write(std::path::Path::new(&out).join(format!("draftwork_overrides_{f}.dxf")), &text).unwrap();
        }
        let (r, _) = draftwork_dxf::read_bytes(text.as_bytes()).unwrap();
        assert_eq!(overrides(&r), expected, "{f} DXF");
        assert_eq!(texts(&r), drawn, "{f} DXF");
    }
}
