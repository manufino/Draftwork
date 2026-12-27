// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Fields of texts, multiline texts, attribute definitions and attributes kept in
//! every DWG version (FIELD objects, as AutoCAD writes them). `DRAFTWORK_OUT=folder`
//! keeps the files.

use draftwork_core::entity::{AttDef, Circle, Insert, MText, Text};
use draftwork_core::Block;
use draftwork_core::fields::object_code;
use draftwork_core::geom::Point2;
use draftwork_core::{Document, Entity, EntityKind};
use draftwork_dwg::DwgVersion;

fn sample() -> Document {
    let mut d = Document::new();
    let c = d.add(Entity::new(Circle { center: Point2::new(100.0, 0.0), radius: 10.0 }));
    let mut m = MText::new(Point2::ZERO, 2.5, "A=314.16 R=10.0");
    m.field = Some(format!("A={} R={}", object_code(c, "Area", "%lu2%pr2"), object_code(c, "Radius", "%lu2%pr1")));
    d.add(Entity::new(m));
    let mut t = Text::new(Point2::new(0.0, -10.0), 2.5, "plan");
    t.field = Some(r#"%<\AcVar Filename \f "%fn2">%"#.into());
    d.add(Entity::new(t));
    let mut b = Block::new("BK", Point2::ZERO);
    let mut a = AttDef::new(Point2::ZERO, 2.5, "TAG", "Prompt", "by king");
    a.text.field = Some(r"by %<\AcVar Login>%".into());
    b.entities.push(Entity::new(a));
    d.insert_block(b.clone());
    let mut ins = Insert::new("BK", Point2::new(0.0, -30.0));
    ins.attributes = b.attributes_for(&ins, &[]);
    d.add(Entity::new(ins));
    d
}

/// The fields of the drawing: the text of each with the objects it names by kind.
fn fields(d: &Document) -> Vec<String> {
    let kind = |id: u64| d.entity(draftwork_core::EntityId(id)).map_or("?", |e| e.type_name());
    let name = |code: &str| {
        let mut out = code.to_string();
        for id in draftwork_core::fields::objects(code) {
            out = out.replace(&format!("%<\\_ObjId {}>%", id.0), &format!("%<{}>%", kind(id.0)));
        }
        out
    };
    let mut v: Vec<String> = d
        .entities()
        .chain(d.blocks().flat_map(|b| b.entities.iter()))
        .flat_map(|e| match &e.kind {
            EntityKind::Text(t) => t.field.iter().cloned().collect::<Vec<_>>(),
            EntityKind::MText(m) => m.field.iter().cloned().collect(),
            EntityKind::AttDef(a) => a.text.field.iter().map(|f| format!("def {f}")).collect(),
            EntityKind::Insert(i) => i.attributes.iter().filter_map(|a| a.text.field.as_ref().map(|f| format!("att {f}"))).collect(),
            _ => vec![],
        })
        .map(|f| name(&f))
        .collect();
    v.sort();
    v
}

#[test]
fn every_version() {
    let d = sample();
    assert_eq!(fields(&d).len(), 4);
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2013, DwgVersion::R2018] {
        let path = dir.join(format!("draftwork_fields_{v:?}.dwg"));
        draftwork_dwg::write_native(&d, &path, v).unwrap();
        let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        assert_eq!(fields(&r), fields(&d), "{v:?}");
        if std::env::var_os("DRAFTWORK_OUT").is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// The drawing properties and the creation date in DXF and every DWG version (a
/// record in DXF and DWG 2000, the summary section from 2004), for their fields.
#[test]
fn drawing_properties() {
    let mut d = sample();
    let p = &mut d.header.properties;
    (p.title, p.subject, p.author, p.keywords, p.comments) = ("Tit\u{e8}".into(), "Sub".into(), "Ann".into(), "k1 k2".into(), "Note".into());
    (p.last_saved_by, p.revision, p.hyperlink_base) = ("king".into(), "R7".into(), "http://h.example".into());
    p.custom = vec![("Prog".into(), "XYZ".into()), ("Job".into(), "12".into())];
    d.header.created = Some(2_461_000.75);
    let check = |r: &Document, what: &str| {
        assert_eq!(r.header.properties, d.header.properties, "{what}");
        assert!((r.header.created.unwrap() - 2_461_000.75).abs() < 1e-6, "{what} {:?}", r.header.created);
    };
    let (r, _) = draftwork_dxf::read_bytes(draftwork_dxf::write_string(&d).as_bytes()).unwrap();
    check(&r, "dxf");
    let dir = std::env::var_os("DRAFTWORK_OUT").map(Into::into).unwrap_or_else(std::env::temp_dir);
    for v in [DwgVersion::R2000, DwgVersion::R2004, DwgVersion::R2010, DwgVersion::R2018] {
        let path = dir.join(format!("draftwork_props_{v:?}.dwg"));
        draftwork_dwg::write_native(&d, &path, v).unwrap();
        let (r, _, _) = draftwork_dwg::read_file(&path).unwrap();
        check(&r, &format!("{v:?}"));
        if std::env::var_os("DRAFTWORK_OUT").is_none() {
            let _ = std::fs::remove_file(&path);
        }
    }
}
