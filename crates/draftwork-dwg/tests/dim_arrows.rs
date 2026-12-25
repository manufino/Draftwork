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

/// The arrowheads of a dimension that are a block of the drawing: in place, scaled by
/// the arrow size, turned along the dimension line and of the dimension line color.
fn user_arrows(d: &Document) -> Vec<(i64, i64, i64, i64, Color)> {
    let r = |v: f64| (v * 1000.0).round() as i64;
    let mut v: Vec<_> = d
        .entities()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) => d.block(&x.block),
            _ => None,
        })
        .flat_map(|b| b.entities.iter())
        .filter_map(|e| match &e.kind {
            EntityKind::Insert(i) if i.block == "TICK" => {
                Some((r(i.insert.x), r(i.insert.y), r(i.scale.x), (i.rotation.to_degrees().rem_euclid(360.0) * 1000.0).round() as i64 % 360_000, e.color))
            }
            _ => None,
        })
        .collect();
    v.sort_by_key(|x| (x.0, x.1, x.2, x.3));
    v
}

/// A block of the drawing as arrowhead (a user arrow): inserted as AutoCAD inserts it
/// (the same in a drawing made with AutoCAD), drawn closed filled if the drawing lacks
/// it, kept in DXF and DWG.
#[test]
fn user_arrow_blocks() {
    use draftwork_core::geom::Point2;
    use draftwork_core::{Block, DimGeom, Entity};
    let p = Point2::new;
    let mut d = Document::new();
    let mut st = d.current_dim_style();
    st.arrow1 = "TICK".into();
    st.arrow2 = "TICK".into();
    st.arrow_size = 2.5;
    st.line_color = Color::Aci(1);
    let name = st.name.clone();
    d.dim_styles.insert(st);
    d.header.current_dim_style = name;
    let dims = |d: &mut Document| {
        d.begin("TEST");
        d.create_dimension(DimGeom::Linear { p1: p(0.0, 0.0), p2: p(100.0, 0.0), line_point: p(50.0, -20.0), angle: 0.0, aligned: false });
        d.create_dimension(DimGeom::Linear { p1: p(100.0, 0.0), p2: p(150.0, 50.0), line_point: p(85.0, 15.0), angle: std::f64::consts::FRAC_PI_4, aligned: true });
        d.commit();
    };
    // Without the block: closed filled.
    let mut lacking = d.clone();
    dims(&mut lacking);
    assert!(user_arrows(&lacking).is_empty());
    let mut b = Block::new("TICK", Point2::ZERO);
    b.entities.push(Entity::new(draftwork_core::Line::new(p(0.0, 0.0), p(-1.0, 0.5))));
    b.entities.push(Entity::new(draftwork_core::Circle { center: p(-0.5, 0.0), radius: 0.2 }));
    d.insert_block(b);
    dims(&mut d);
    // As AutoCAD inserted them in the same dimensions.
    let red = Color::Aci(1);
    let mut autocad = vec![(0, -20000, 2500, 180_000, red), (100_000, -20000, 2500, 0, red), (85_000, 15000, 2500, 225_000, red), (135_000, 65000, 2500, 45_000, red)];
    autocad.sort_by_key(|x| (x.0, x.1, x.2, x.3));
    assert_eq!(user_arrows(&d), autocad);
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2013, DwgVersion::R2018] {
        let path = dir.join(format!("draftwork_user_arrows_{v:?}.dwg"));
        draftwork_dwg::write_native(&d, &path, v).unwrap();
        let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        assert!(r.dropped.is_empty(), "{v:?} {:?}", r.dropped);
        assert_eq!(user_arrows(&r), autocad, "{v:?}");
        let mut again = r.clone();
        again.regenerate_dimensions(|_| true);
        assert_eq!(user_arrows(&again), autocad, "{v:?}");
        if std::env::var_os("DRAFTWORK_OUT").is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
    let text = draftwork_dxf::write_string(&d);
    if let Some(out) = std::env::var_os("DRAFTWORK_OUT") {
        std::fs::write(std::path::Path::new(&out).join("draftwork_user_arrows.dxf"), &text).unwrap();
    }
    let (r, _) = draftwork_dxf::read_bytes(text.as_bytes()).unwrap();
    assert_eq!(r.dim_styles.get(&d.header.current_dim_style).map(|s| s.arrow1.clone()), Some("TICK".into()));
    assert_eq!(user_arrows(&r), autocad);
}

/// The fit options of a style (DIMATFIT, DIMTIX, DIMSOXD, DIMTOFL) and its horizontal
/// text (DIMTIH, DIMTOH), its text moved (DIMTMOVE) kept in DXF and DWG.
#[test]
fn fit_options_kept() {
    let mut d = Document::new();
    let mut st = draftwork_core::DimStyle::iso25("ADATTA");
    st.fit = 1;
    st.text_inside = true;
    st.suppress_outside_arrows = true;
    st.force_line = false;
    st.outside_horizontal = true;
    st.text_move = 1;
    d.dim_styles.insert(st);
    let get = |r: &Document| r.dim_styles.get("ADATTA").map(|s| (s.fit, s.text_inside, s.suppress_outside_arrows, s.force_line, s.inside_horizontal, s.outside_horizontal, s.text_move));
    let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&d).as_bytes()).unwrap();
    assert_eq!(get(&r), Some((1, true, true, false, false, true, 1)));
    for v in [DwgVersion::R2000, DwgVersion::R2010, DwgVersion::R2018] {
        let path = std::env::temp_dir().join(format!("draftwork_fit_{v:?}.dwg"));
        draftwork_dwg::write_native(&d, &path, v).unwrap();
        let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        assert_eq!(get(&r), Some((1, true, true, false, false, true, 1)), "{v:?}");
        let _ = std::fs::remove_file(&path);
    }
}
