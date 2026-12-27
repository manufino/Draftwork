// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Native DWG writer: the files it writes are read back with the native reader.

use std::path::Path;

const SAMPLE: &str = "0\nSECTION\n2\nENTITIES\n\
0\nLINE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n100\n21\n50\n31\n0\n\
0\nCIRCLE\n8\nWALLS\n62\n1\n10\n20\n20\n30\n30\n0\n40\n5\n\
0\nARC\n8\n0\n10\n0\n20\n0\n30\n0\n40\n10\n50\n0\n51\n90\n\
0\nTEXT\n8\n0\n10\n5\n20\n5\n30\n0\n40\n2.5\n1\nHello \\U+00E8\n\
0\nLWPOLYLINE\n8\n0\n90\n3\n70\n1\n10\n0\n20\n0\n10\n10\n20\n0\n10\n10\n20\n10\n\
0\nENDSEC\n0\nEOF\n";

/// The document written in every version the native writer has, each read back.
fn round_trips(doc: &draftwork_core::Document) -> Vec<draftwork_core::Document> {
    use draftwork_dwg::native::Ver;
    let versions: [(Ver, &[u8]); 5] =
        [(Ver::R2000, b"AC1015"), (Ver::R2004, b"AC1018"), (Ver::R2010, b"AC1024"), (Ver::R2013, b"AC1027"), (Ver::R2018, b"AC1032")];
    versions
        .iter()
        .map(|(ver, magic)| {
            let bytes = draftwork_dwg::native::write::write_version(doc, *ver).expect("native writer");
            assert_eq!(&bytes[..6], *magic);
            draftwork_dwg::native::read_document(&bytes).expect("native reader").0
        })
        .collect()
}

#[test]
fn written_dwg_reads_back() {
    let (doc, _) = draftwork_dxf::read_bytes(SAMPLE.as_bytes()).unwrap();
    assert_eq!(doc.entity_count(), 5);
    for back in round_trips(&doc) {
        assert_eq!(back.entity_count(), doc.entity_count());
        let kinds = |d: &draftwork_core::Document| {
            let mut v: Vec<&str> = d.entities().map(|e| e.kind.type_name()).collect();
            v.sort();
            v
        };
        assert_eq!(kinds(&back), kinds(&doc));
        assert!(back.layers.contains("WALLS"));
        // Entity handles (previous / next links) are read before the layer.
        let circle = back.entities().find(|e| e.kind.type_name() == "CIRCLE").unwrap();
        assert_eq!(circle.layer, "WALLS");
        assert!(back.entities().filter(|e| e.kind.type_name() != "CIRCLE").all(|e| e.layer == "0"));
        let a: Vec<_> = doc.entities().map(|e| doc.bbox_of(e.id)).collect();
        let b: Vec<_> = back.entities().map(|e| back.bbox_of(e.id)).collect();
        for (x, y) in a.iter().zip(&b) {
            assert!((x.min.x - y.min.x).abs() < 1e-9 && (x.max.y - y.max.y).abs() < 1e-9, "{x:?} {y:?}");
        }
    }
}

/// Every drawing of the local test folder `dxf_dwg/` (not versioned) survives a
/// round trip through the native writer. Nothing happens when the folder is missing.
#[test]
#[ignore = "slow: the local drawings; cargo test -- --ignored"]
fn local_samples_round_trip() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dxf_dwg");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        let doc = match ext.as_str() {
            "dxf" => draftwork_dxf::read_file(&path).unwrap().0,
            "dwg" => draftwork_dwg::read_file(&path).unwrap().0,
            _ => continue,
        };
        for back in round_trips(&doc) {
            assert_eq!(back.entity_count(), doc.entity_count(), "{}", path.display());
        }
    }
}

/// A Draftwork table keeps its cells (extended data of its insert) through a DWG.
#[test]
fn table_keeps_its_cells() {
    use draftwork_core::{EntityKind, Table};
    use draftwork_core::geom::Point2;
    let mut doc = draftwork_core::Document::new();
    let mut t = Table::new(Point2::new(5.0, 7.0), 2, 3, 8.0, 30.0, 2.5);
    for (i, c) in t.cells.iter_mut().enumerate() {
        *c = format!("Cell {i} è");
    }
    let e = doc.new_entity(t.clone());
    doc.add(e);
    for back in round_trips(&doc) {
        let tables: Vec<&Table> = back
            .entities()
            .filter_map(|e| match &e.kind {
                EntityKind::Table(t) => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(tables.len(), 1, "{:?}", back.entities().map(|e| e.kind.type_name()).collect::<Vec<_>>());
        assert_eq!(tables[0].cells, t.cells);
        assert_eq!(tables[0].insert, t.insert);
    }
}

#[test]
fn images_and_wipeouts_round_trip() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/image_2018.dwg");
    let (doc, _) = draftwork_dwg::native::read_document(&std::fs::read(path).unwrap()).unwrap();
    for back in round_trips(&doc) {
        let pick = |d: &draftwork_core::Document, kind: &str| -> Vec<(String, draftwork_core::EntityKind)> {
            d.entities().filter(|e| e.kind.type_name() == kind).map(|e| (e.layer.clone(), e.kind.clone())).collect()
        };
        assert_eq!(pick(&back, "HATCH"), pick(&doc, "HATCH"));
        let (a, b) = (pick(&doc, "IMAGE"), pick(&back, "IMAGE"));
        assert_eq!((a.len(), b.len()), (1, 1));
        let (draftwork_core::EntityKind::Image(x), draftwork_core::EntityKind::Image(y)) = (&a[0].1, &b[0].1) else { panic!() };
        assert_eq!(a[0].0, b[0].0);
        assert_eq!((&x.path, x.width, x.height, &x.clip, x.clipping, x.fade), (&y.path, y.width, y.height, &y.clip, y.clipping, y.fade));
        assert!((x.u - y.u).length() < 1e-12 && (x.v - y.v).length() < 1e-12 && x.insert.approx_eq(y.insert, 1e-12));
    }
}

/// Unit formats, limits and alternate units of a dimension style survive DXF and
/// every DWG version.
#[test]
fn dimension_style_units_round_trip() {
    use draftwork_core::{AngleUnit, DimStyle, LinearUnit};
    let mut doc = draftwork_core::Document::new();
    let mut st = DimStyle::iso25("ARCH");
    st.unit = LinearUnit::Architectural;
    st.decimals = 4;
    st.zero_suppression = 3;
    st.linear_factor = 2.0;
    st.limits = true;
    st.tol_decimals = 3;
    st.tol_height = 0.7;
    st.angle_unit = AngleUnit::DegMinSec;
    st.angle_decimals = Some(2);
    st.alt_units = true;
    st.alt_factor = 25.4;
    st.alt_decimals = 1;
    st.alt_suffix = " mm".into();
    st.suffix = "L=<>".into();
    doc.dim_styles.insert(st.clone());
    let check = |d: &draftwork_core::Document, what: &str| {
        let s = d.dim_styles.get("ARCH").unwrap_or_else(|| panic!("{what}: no style"));
        assert_eq!(
            (s.unit, s.decimals, s.zero_suppression, s.linear_factor, s.limits, s.tol_decimals, s.angle_unit, s.angle_decimals),
            (st.unit, st.decimals, st.zero_suppression, st.linear_factor, st.limits, st.tol_decimals, st.angle_unit, st.angle_decimals),
            "{what}"
        );
        assert_eq!((s.alt_units, s.alt_factor, s.alt_decimals, s.alt_suffix.as_str(), s.suffix.as_str()), (true, 25.4, 1, " mm", "L=<>"), "{what}");
        assert!((s.tol_height - 0.7).abs() < 1e-12, "{what}");
    };
    let (back, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&doc).as_bytes()).unwrap();
    check(&back, "dxf");
    for (i, back) in round_trips(&doc).iter().enumerate() {
        check(back, &format!("dwg {i}"));
    }
}

#[test]
fn drawing_units_and_limits_round_trip() {
    use draftwork_core::geom::Point2;
    let mut doc = draftwork_core::Document::new();
    let h = &mut doc.header;
    (h.lunits, h.luprec, h.aunits, h.auprec, h.angdir, h.insunits) = (4, 3, 1, 4, true, 1);
    (h.limmin, h.limmax, h.limcheck) = (Point2::new(-10.0, -5.0), Point2::new(500.0, 300.0), true);
    h.ucs = draftwork_core::Ucs { origin: Point2::new(100.0, 50.0), angle: 30f64.to_radians() };
    doc.add(draftwork_core::Entity::new(draftwork_core::entity::Line::new(Point2::ZERO, Point2::new(10.0, 0.0))));
    let want = doc.header.clone();
    let dxf = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&doc).as_bytes()).unwrap().0;
    for back in round_trips(&doc).into_iter().chain([dxf]) {
        let h = &back.header;
        assert_eq!((h.lunits, h.luprec, h.aunits, h.auprec, h.angdir, h.insunits), (want.lunits, want.luprec, want.aunits, want.auprec, want.angdir, want.insunits));
        assert_eq!((h.limmin, h.limmax, h.limcheck), (want.limmin, want.limmax, want.limcheck));
        assert!(h.ucs.origin.distance(want.ucs.origin) < 1e-9 && (h.ucs.angle - want.ucs.angle).abs() < 1e-9, "{:?}", h.ucs);
    }
}

/// True colours of layers and objects are written from AutoCAD 2004 on; AutoCAD 2000
/// has the nearest index colour, and saving in it says so.
#[test]
fn true_colors_round_trip_and_are_reported_in_2000() {
    use draftwork_core::color::Rgb;
    use draftwork_core::geom::Point2;
    use draftwork_core::{Color, Entity, Layer};
    let mut doc = draftwork_core::Document::new();
    let mut l = Layer::new("ORANGE");
    l.color = Color::True(Rgb(250, 120, 10));
    doc.layers.insert(l);
    let mut e = Entity::new(draftwork_core::entity::Line::new(Point2::ZERO, Point2::new(10.0, 0.0))).with_color(Color::True(Rgb(10, 20, 30)));
    e.layer = "ORANGE".into();
    doc.add(e);
    let versions = [false, true, true, true, true];
    for (back, has_true) in round_trips(&doc).iter().zip(versions) {
        let layer = back.layers.get("ORANGE").unwrap().color;
        let line = back.entities().next().unwrap().color;
        if has_true {
            assert_eq!((layer, line), (Color::True(Rgb(250, 120, 10)), Color::True(Rgb(10, 20, 30))));
        } else {
            assert!(matches!((layer, line), (Color::Aci(_), Color::Aci(_))), "{layer:?} {line:?}");
        }
    }
    let lost = draftwork_dwg::simplified(&doc, draftwork_dwg::DwgVersion::R2000);
    assert_eq!(lost.values().copied().collect::<Vec<_>>(), vec![2]);
    assert!(draftwork_dwg::simplified(&doc, draftwork_dwg::DwgVersion::R2004).is_empty());
}
