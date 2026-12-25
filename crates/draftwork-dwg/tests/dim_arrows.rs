// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Arrowheads and colors of the dimension styles (DIMBLK, DIMSAH, DIMBLK1, DIMBLK2,
//! DIMLDRBLK, DIMCLRD, DIMCLRE, DIMCLRT) read from AutoCAD files, drawn as AutoCAD draws
//! them and written to and read from DXF and DWG files of every version.
//! `tests/data/dim_arrows_*.dwg` were made with AutoCAD: a style PUNTI with dots and
//! colors 1, 3, 5; a style DUE with an oblique first arrowhead, an architectural tick
//! second one and an open leader one; linear, radius and diameter dimensions.
//! `DRAFTWORK_OUT=folder` keeps the files.

use draftwork_core::{Color, Document, EntityKind};
use draftwork_dwg::DwgVersion;

type Style = (String, String, String, String, Color, Color, Color);

fn styles(d: &Document) -> Vec<Style> {
    let mut v: Vec<Style> = d
        .dim_styles
        .iter()
        .filter(|s| s.name == "PUNTI" || s.name == "DUE")
        .map(|s| (s.name.clone(), s.arrow1.clone(), s.arrow2.clone(), s.leader_arrow.clone(), s.line_color, s.ext_color, s.text_color))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// What the dimensions are drawn with, by style: the kinds of their entities and colors.
fn drawn(d: &Document) -> Vec<(String, Vec<String>)> {
    let mut d = d.clone();
    d.regenerate_dimensions(|_| true);
    let mut v: Vec<(String, Vec<String>)> = d
        .entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) => {
                let mut k: Vec<String> = d
                    .block(&x.block)?
                    .entities
                    .iter()
                    .map(|e| {
                        let kind = match &e.kind {
                            EntityKind::Polyline(p) => format!("Polyline w{:.3}", p.vertices[0].start_width),
                            EntityKind::Line(_) => "Line".into(),
                            EntityKind::Solid(_) => "Solid".into(),
                            EntityKind::Text(_) | EntityKind::MText(_) => "Text".into(),
                            _ => "Other".into(),
                        };
                        format!("{kind} {:?}", e.color)
                    })
                    .collect();
                k.sort();
                k.dedup();
                Some((format!("{} {:?}", x.style, x.dim_type), k))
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
fn dimension_arrows_of_autocad() {
    let s = |v: &str| v.to_string();
    let expected = vec![
        (s("DUE"), s("_Oblique"), s("_ArchTick"), s("_Open"), Color::ByBlock, Color::ByBlock, Color::ByBlock),
        (s("PUNTI"), s("_Dot"), s("_Dot"), s(""), Color::Aci(1), Color::Aci(3), Color::Aci(5)),
    ];
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for f in ["dim_arrows_2000.dwg", "dim_arrows_2018.dwg"] {
        let (d, _, _) = draftwork_dwg::read_file(data(f)).unwrap();
        assert_eq!(styles(&d), expected, "{f}");
        assert!(d.missing_arrow_blocks().is_empty(), "{f}");
        let lines = drawn(&d);
        // The dots of PUNTI: wide polylines (2.5 × 0.5), red; its extension lines green.
        let punti = &lines.iter().find(|l| l.0.starts_with("PUNTI")).unwrap().1;
        assert!(punti.contains(&s("Polyline w1.250 Aci(1)")) && punti.contains(&s("Line Aci(3)")) && punti.contains(&s("Text Aci(5)")), "{punti:?}");
        // The ticks of DUE: a line (oblique) and a wide polyline (architectural tick).
        let due = &lines.iter().find(|l| l.0.starts_with("DUE Linear")).unwrap().1;
        assert!(due.contains(&s("Polyline w0.375 ByBlock")) && !due.iter().any(|k| k.starts_with("Solid")), "{due:?}");
        for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2013, DwgVersion::R2018] {
            let path = dir.join(format!("draftwork_arrows_{v:?}_{f}"));
            draftwork_dwg::write_native(&d, &path, v).unwrap();
            let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
            assert_eq!(styles(&r), expected, "{f} {v:?}");
            assert_eq!(drawn(&r), lines, "{f} {v:?}");
            if std::env::var_os("DRAFTWORK_OUT").is_none() {
                let _ = std::fs::remove_file(&path);
            }
        }
        let text = draftwork_dxf::write_string(&d);
        let (r, _) = draftwork_dxf::read_bytes(text.as_bytes()).unwrap();
        assert_eq!(styles(&r), expected, "{f} DXF");
        assert_eq!(drawn(&r), lines, "{f} DXF");
    }
}

/// A style of Draftwork with arrowheads of AutoCAD: their blocks are added when saving.
#[test]
fn arrow_blocks_added_when_saving() {
    let mut d = Document::new();
    let mut st = draftwork_core::DimStyle::iso25("FRECCE");
    st.arrow1 = "_Dot".into();
    st.arrow2 = "_Integral".into();
    d.dim_styles.insert(st);
    assert_eq!(d.missing_arrow_blocks().len(), 2);
    let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&d).as_bytes()).unwrap();
    let st = r.dim_styles.get("FRECCE").unwrap();
    assert_eq!((st.arrow1.as_str(), st.arrow2.as_str()), ("_Dot", "_Integral"));
    assert!(r.block("_Dot").is_some_and(|b| b.entities.len() == 2) && r.missing_arrow_blocks().is_empty());
}
