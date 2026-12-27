// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! FIELD places a multiline text with the field chosen (its code typed, as the Field
//! window gives it).

use draftwork_commands::{Engine, Request, default_registry};
use draftwork_core::entity::Circle;
use draftwork_core::fields::object_code;
use draftwork_core::geom::Point2;
use draftwork_core::{Document, Entity, EntityKind};

#[test]
fn field_of_an_object() {
    let mut d = Document::new();
    let c = d.add(Entity::new(Circle { center: Point2::ZERO, radius: 10.0 }));
    let mut e = Engine::new(default_registry());
    let mut sel = vec![];
    let code = object_code(c, "Area", "%lu2%pr2");
    for t in ["FIELD", code.as_str(), "H", "5", "10,20"] {
        e.text(t, Point2::ZERO, &mut d, &mut sel, 0.1);
    }
    assert!(e.take_requests().contains(&Request::FieldDialog(None)));
    let m = d.entities().find_map(|e| match &e.kind {
        EntityKind::MText(m) => Some(m.clone()),
        _ => None,
    });
    let m = m.unwrap();
    assert_eq!((m.value.as_str(), m.field.as_deref(), m.height, m.insert), ("314.16", Some(code.as_str()), 5.0, Point2::new(10.0, 20.0)));
    assert!(!e.is_active());
}
