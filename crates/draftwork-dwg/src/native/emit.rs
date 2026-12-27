// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Writes the decoded objects as an in-memory ASCII DXF for the DXF reader.

use super::objects::{Obj, V};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

struct Out {
    s: String,
}

impl Out {
    fn pair(&mut self, code: i32, v: &str) {
        let _ = write!(self.s, "{code}\n{v}\n");
    }
}

/// Builds the DXF text from the decoded objects (in object map order). Without
/// `vertices` the LWPOLYLINEs have none: the caller hands them over apart.
pub fn to_dxf(version: &str, header: &[super::header::HeaderVar], objs: &[Obj], vertices: bool) -> String {
    let by_handle: HashMap<u64, usize> = objs
        .iter()
        .enumerate()
        .map(|(i, o)| (o.handle, i))
        .collect();
    let blocks: Vec<&Obj> = objs.iter().filter(|o| o.kind == "BLOCK_HEADER").collect();
    let find = |n: &str| {
        blocks
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(n))
            .map(|b| b.handle)
            .unwrap_or(0)
    };
    let model = find("*Model_Space");
    // The active paper space is named by the block control object; the others get a number.
    let paper = objs
        .iter()
        .find(|o| o.kind == "BLOCK_CONTROL")
        .map(|o| o.link)
        .filter(|h| by_handle.contains_key(h))
        .unwrap_or_else(|| find("*Paper_Space"));
    let block_names = unique_block_names(&blocks, paper);
    let names: HashMap<u64, String> = objs
        .iter()
        .filter(|o| matches!(o.kind.as_str(), "LAYER" | "LTYPE" | "STYLE" | "DIMSTYLE" | "APPID"))
        .map(|o| (o.handle, o.name.clone()))
        .chain(block_names)
        .collect();
    // Resolved owner of every entity.
    let owner_of = |o: &Obj| match o.entmode {
        1 => paper,
        2 => model,
        _ => o.owner,
    };
    let mut children: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, o) in objs.iter().enumerate() {
        if o.is_entity {
            children.entry(owner_of(o)).or_default().push(i);
        }
    }
    // Entities of a block/polyline/insert: the owned list first (it keeps the drawing
    // order), then any other entity pointing to the owner.
    let members = |owner: u64, owned: &[u64]| -> Vec<usize> {
        let mut seen = HashSet::new();
        let mut list = vec![];
        for h in owned {
            if let Some(&i) = by_handle.get(h)
                && objs[i].is_entity
                && seen.insert(i)
            {
                list.push(i);
            }
        }
        for &i in children.get(&owner).map(|v| v.as_slice()).unwrap_or(&[]) {
            if seen.insert(i) {
                list.push(i);
            }
        }
        list
    };
    // Layout ↔ block record.
    let layout_of: HashMap<u64, u64> = objs
        .iter()
        .filter(|o| o.kind == "LAYOUT")
        .map(|o| (o.link, o.handle))
        .collect();

    let mut out = Out {
        s: String::with_capacity(objs.len() * 200),
    };
    let name = |h: u64| names.get(&h).cloned().unwrap_or_default();
    out.pair(0, "SECTION");
    out.pair(2, "HEADER");
    out.pair(9, "$ACADVER");
    out.pair(1, version);
    for (var, codes) in header {
        out.pair(9, var);
        for (code, v) in codes {
            out.pair(*code, &value_text(v, &name));
        }
    }
    out.pair(0, "ENDSEC");

    out.pair(0, "SECTION");
    out.pair(2, "TABLES");
    for (table, kind) in [
        ("LTYPE", "LTYPE"),
        ("LAYER", "LAYER"),
        ("STYLE", "STYLE"),
        ("DIMSTYLE", "DIMSTYLE"),
        ("BLOCK_RECORD", "BLOCK_HEADER"),
    ] {
        out.pair(0, "TABLE");
        out.pair(2, table);
        for o in objs.iter().filter(|o| o.kind == kind) {
            out.pair(0, table);
            out.pair(2, &name(o.handle));
            if kind == "BLOCK_HEADER" {
                out.pair(5, &format!("{:X}", o.handle));
                if let Some(l) = layout_of.get(&o.handle) {
                    out.pair(340, &format!("{l:X}"));
                }
            } else {
                // Viewports refer to their frozen layers, multileaders to styles and
                // linetypes, by handle.
                out.pair(5, &format!("{:X}", o.handle));
                write_codes(&mut out, o, &name);
            }
        }
        out.pair(0, "ENDTAB");
    }
    out.pair(0, "ENDSEC");

    let write_entity = |out: &mut Out, i: usize, vp_id: &mut i64| {
        let o = &objs[i];
        out.pair(0, &o.kind);
        if o.kind == "VIEWPORT" {
            out.pair(69, &vp_id.to_string());
            *vp_id += 1;
        }
        write_codes(out, o, &name);
        for v in o.vertices.iter().filter(|_| vertices) {
            out.pair(10, &v.pos.x.to_string());
            out.pair(20, &v.pos.y.to_string());
            if v.start_width != 0.0 || v.end_width != 0.0 {
                out.pair(40, &v.start_width.to_string());
                out.pair(41, &v.end_width.to_string());
            }
            if v.bulge != 0.0 {
                out.pair(42, &v.bulge.to_string());
            }
        }
        // Inserts with attributes: AutoCAD 2000 files name only the first and the last,
        // the others point to the insert as their owner.
        let attributes = o.kind == "INSERT" && (!o.owned.is_empty() || o.codes.iter().any(|(c, _)| *c == 66));
        if o.kind == "POLYLINE" || attributes {
            for c in members(o.handle, &o.owned) {
                let k = &objs[c].kind;
                if k == "VERTEX" || k == "ATTRIB" {
                    out.pair(0, k);
                    write_codes(out, &objs[c], &name);
                }
            }
            out.pair(0, "SEQEND");
        }
    };

    out.pair(0, "SECTION");
    out.pair(2, "BLOCKS");
    for b in &blocks {
        if b.handle == model {
            continue;
        }
        out.pair(0, "BLOCK");
        out.pair(2, &name(b.handle));
        write_codes(&mut out, b, &name);
        let mut vp = 1;
        for i in members(b.handle, &b.owned) {
            write_entity(&mut out, i, &mut vp);
        }
        out.pair(0, "ENDBLK");
    }
    out.pair(0, "ENDSEC");

    out.pair(0, "SECTION");
    out.pair(2, "ENTITIES");
    let ms = blocks.iter().find(|b| b.handle == model);
    let mut vp = 1;
    for i in members(model, ms.map(|b| b.owned.as_slice()).unwrap_or(&[])) {
        write_entity(&mut out, i, &mut vp);
    }
    out.pair(0, "ENDSEC");

    out.pair(0, "SECTION");
    out.pair(2, "OBJECTS");
    // The dictionaries of the groups and of the multileader styles hold their names.
    let group_owners: HashSet<u64> = objs.iter().filter(|o| o.kind == "GROUP" || o.kind == "MLEADERSTYLE").map(|o| o.owner).collect();
    // The fields of the texts: the ACAD_FIELD dictionaries in their extension
    // dictionaries (with the text that owns them), the TEXT dictionaries, the fields.
    let entry = |o: &Obj, key: &str| -> Option<u64> {
        let i = o.codes.iter().position(|(c, v)| *c == 3 && matches!(v, V::S(s) if s == key))?;
        match o.codes.get(i + 1) {
            Some((350 | 360, V::H(h))) => Some(*h),
            _ => None,
        }
    };
    let dictionaries = || objs.iter().filter(|o| o.kind == "DICTIONARY");
    let text_owners: HashSet<u64> = dictionaries().filter(|o| entry(o, "ACAD_FIELD").is_some()).map(|o| o.handle).collect();
    let field_dicts: HashSet<u64> = dictionaries().filter_map(|o| entry(o, "ACAD_FIELD")).chain(text_owners.iter().copied()).collect();
    let written = |o: &Obj| match o.kind.as_str() {
        "LAYOUT" | "IMAGEDEF" | "MLINESTYLE" | "GROUP" | "DIMASSOC" | "BREAKDATA" | "MLEADERSTYLE" | "FIELD" => true,
        "DICTIONARY" => group_owners.contains(&o.handle) || field_dicts.contains(&o.handle),
        // The drawing properties (AutoCAD 2000 files).
        "XRECORD" => o.codes.iter().any(|(c, v)| *c == 1 && matches!(v, V::S(s) if s == "DWGPROPS COOKIE")),
        _ => false,
    };
    for o in objs.iter().filter(|o| written(o)) {
        out.pair(0, &o.kind);
        write_codes(&mut out, o, &name);
        if text_owners.contains(&o.handle) {
            out.pair(330, &format!("{:X}", o.owner));
        }
    }
    out.pair(0, "ENDSEC");
    out.pair(0, "EOF");
    out.s
}

/// Block names as AutoCAD shows them: anonymous blocks are stored as "*D", "*U"...
/// and numbered when the drawing is loaded; extra paper space blocks become
/// "*Paper_Space0", "*Paper_Space1"...
fn unique_block_names(blocks: &[&Obj], active_paper: u64) -> Vec<(u64, String)> {
    let mut counters: HashMap<String, usize> = HashMap::new();
    let mut used: HashSet<String> = blocks.iter().map(|b| b.name.to_uppercase()).collect();
    let mut out = vec![];
    for b in blocks {
        let upper = b.name.to_uppercase();
        let name = if upper == "*PAPER_SPACE" {
            if b.handle == active_paper {
                b.name.clone()
            } else {
                next_free(&mut counters, &mut used, "*Paper_Space", 0)
            }
        } else if b.name.len() == 2 && b.name.starts_with('*') {
            next_free(&mut counters, &mut used, &b.name, 1)
        } else {
            b.name.clone()
        };
        out.push((b.handle, name));
    }
    out
}

fn next_free(
    counters: &mut HashMap<String, usize>,
    used: &mut HashSet<String>,
    prefix: &str,
    first: usize,
) -> String {
    let n = counters.entry(prefix.to_uppercase()).or_insert(first);
    loop {
        let cand = format!("{prefix}{n}");
        *n += 1;
        if used.insert(cand.to_uppercase()) {
            return cand;
        }
    }
}

fn write_codes(out: &mut Out, o: &Obj, name: &dyn Fn(u64) -> String) {
    for (code, v) in &o.codes {
        out.pair(*code, &value_text(v, name));
    }
}

/// DXF text of a value.
fn value_text(v: &V, name: &dyn Fn(u64) -> String) -> String {
    match v {
        V::S(s) => s.replace("\r\n", "\\P").replace(['\n', '\r'], "\\P"),
        V::F(f) => {
            if f.is_finite() {
                format!("{f}")
            } else {
                "0".into()
            }
        }
        V::I(i) => i.to_string(),
        V::H(h) => format!("{h:X}"),
        V::Name(h) => name(*h),
    }
}
