// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Native DWG writer: AutoCAD 2000 (AC1015) files, with no external tools.
//!
//! The document is first written as DXF by `draftwork-dxf` (the same records AutoCAD
//! reads), then every DXF record is encoded as the DWG object with the same handle.
//! R2000 is read by every AutoCAD release from 2000 on and by all the other CAD
//! programs, and its file layout has no compression:
//!
//! ```text
//! file header + section locators | header variables | classes | thumbnail
//! | objects | object map | free space | template
//! ```
//!
//! AutoCAD 2004, 2010, 2013 and 2018 files hold the same objects in their own
//! encoding, in the paged and compressed container of [`r2004`].

pub mod bitw;
pub mod dxfin;
pub mod enc;
pub mod hdr;
pub mod dynamic;
mod keep;
pub mod preview;
pub mod r2004;
pub mod tables;

use crate::native::Ver;
use bitw::{BitW, crc8};
use dxfin::{Dxf, Rec};
use enc::Ctx;
use std::collections::{BTreeMap, HashMap};

const HEADER_END: [u8; 16] = [0x95, 0xA0, 0x4E, 0x28, 0x99, 0x82, 0x1A, 0xE5, 0x5E, 0x41, 0xE0, 0x5F, 0x9D, 0x3A, 0x4D, 0x00];
const VARS_BEGIN: [u8; 16] = [0xCF, 0x7B, 0x1F, 0x23, 0xFD, 0xDE, 0x38, 0xA9, 0x5F, 0x7C, 0x68, 0xB8, 0x4E, 0x6D, 0x33, 0x5F];
const CLASSES_BEGIN: [u8; 16] = [0x8D, 0xA1, 0xC4, 0xB8, 0xC4, 0xA9, 0xF8, 0xC5, 0xC0, 0xDC, 0xF4, 0x5F, 0xE7, 0xCF, 0xB6, 0x8A];
const THUMB_BEGIN: [u8; 16] = [0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28, 0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B];

fn not(s: &[u8; 16]) -> [u8; 16] {
    s.map(|b| !b)
}

/// Entity types with an encoder (see [`enc::entity`]).
const ENTITY_KINDS: [&str; 30] = [
    "TEXT", "ATTRIB", "ATTDEF", "INSERT", "ARC", "CIRCLE", "LINE", "DIMENSION", "ARC_DIMENSION", "LARGE_RADIAL_DIMENSION", "POINT", "SOLID", "VIEWPORT",
    "ELLIPSE", "SPLINE", "RAY", "XLINE", "MTEXT", "LEADER", "LWPOLYLINE", "HATCH", "WIPEOUT", "IMAGE", "MLINE", "TOLERANCE",
    "SEQEND", "BLOCK", "MULTILEADER", "POLYLINE", "VERTEX",
];

/// Writes the document as an AutoCAD 2000 DWG.
pub fn write_r2000(doc: &draftwork_core::Document) -> Result<Vec<u8>, String> {
    let written = draftwork_dxf::write_string_apart(doc);
    let dxf = dxfin::parse(&written.text)?;
    let (w, h) = preview::BMP_SIZE;
    let image = preview::bmp(&preview::render(doc, w, h));
    let p = build(dxf, written.vertices, doc.preserved.as_deref().filter(|p| p.version == "AC1015"), &written.sources, &written.untouched)?;
    Ok(assemble(&p.vars, &p.classes, &p.objects, p.objects.len() as u32, p.metric, &image))
}

/// Writes the document as an AutoCAD 2004 DWG (R2004 container, compressed
/// sections, objects in their 2004 form).
pub fn write_r2004(doc: &draftwork_core::Document) -> Result<Vec<u8>, String> {
    write_version(doc, Ver::R2004)
}

/// Writes the document as an AutoCAD 2018 DWG.
pub fn write_r2018(doc: &draftwork_core::Document) -> Result<Vec<u8>, String> {
    write_version(doc, Ver::R2018)
}

/// Writes the document in the given version (2000, 2004, 2010, 2013 or 2018; 2007
/// is written as 2004).
pub fn write_version(doc: &draftwork_core::Document, ver: Ver) -> Result<Vec<u8>, String> {
    if ver == Ver::R2000 {
        return write_r2000(doc);
    }
    let ver = if ver == Ver::R2007 { Ver::R2004 } else { ver };
    let same = |p: &&draftwork_core::preserve::Preserved| Ver::from_magic(p.version.as_bytes()) == Some(ver);
    bitw::set_version(ver);
    let with_states = match doc.preserved.as_deref().filter(same) {
        Some(_) => dynamic::with_states(doc),
        None => std::borrow::Cow::Borrowed(doc),
    };
    bitw::set_version(Ver::R2000);
    let doc = &*with_states;
    let written = draftwork_dxf::write_string_apart(doc);
    let dxf = dxfin::parse(&written.text)?;
    // The preview: a BMP up to 2010, a PNG from 2013 (as AutoCAD writes them).
    let preview = if ver >= Ver::R2013 {
        let (w, h) = preview::PNG_SIZE;
        (preview::png(&preview::render(doc, w, h)), true)
    } else {
        let (w, h) = preview::BMP_SIZE;
        (preview::bmp(&preview::render(doc, w, h)), false)
    };
    bitw::set_version(ver);
    let parts = build(dxf, written.vertices, doc.preserved.as_deref().filter(same), &written.sources, &written.untouched);
    keep::set_hung(None);
    let file = parts.map(|p| assemble_r2004(&p, ver, &preview));
    bitw::set_version(Ver::R2000);
    file
}

/// Free handles above the DXF's handle seed.
pub(crate) struct Handles(u64);

impl Handles {
    fn take(&mut self) -> u64 {
        let h = self.0;
        self.0 += 1;
        h
    }
}

fn table_map(dxf: &Dxf, table: &str) -> HashMap<String, u64> {
    dxf.table(table)
        .map(|t| t.entries.iter().map(|r| (r.s(2).to_uppercase(), r.handle())).collect())
        .unwrap_or_default()
}

/// Encodes a parsed DXF as an AutoCAD 2000 file.
pub fn encode(dxf: Dxf) -> Result<Vec<u8>, String> {
    let p = build(dxf, Default::default(), None, &Default::default(), &Default::default())?;
    Ok(assemble(&p.vars, &p.classes, &p.objects, p.objects.len() as u32, p.metric, &[]))
}

/// The encoded contents of a file: header variables, classes, objects by handle.
struct Parts {
    vars: Vec<u8>,
    /// The drawing properties (AcDb:SummaryInfo), from AutoCAD 2004.
    summary: Vec<u8>,
    classes: Vec<Rec>,
    objects: BTreeMap<u64, Vec<u8>>,
    metric: u16,
    handseed: u64,
}

/// Encodes the objects and the header variables of a parsed DXF.
fn build(
    mut dxf: Dxf,
    vertices: draftwork_dxf::PolyVertices,
    preserved: Option<&draftwork_core::preserve::Preserved>,
    sources: &HashMap<u64, u64>,
    untouched: &std::collections::HashSet<u64>,
) -> Result<Parts, String> {
    let max_handle = all_handles(&dxf).max().unwrap_or(0);
    let seed = dxf.header.get("$HANDSEED").map(|r| r.h(5)).unwrap_or(0).max(max_handle + 1);
    let mut next = Handles(seed);

    // ---------------------------------------------------------------- context
    let mut ctx = Ctx {
        layers: table_map(&dxf, "LAYER"),
        ltypes: table_map(&dxf, "LTYPE"),
        styles: table_map(&dxf, "STYLE"),
        dimstyles: table_map(&dxf, "DIMSTYLE"),
        blocks: table_map(&dxf, "BLOCK_RECORD"),
        appids: table_map(&dxf, "APPID"),
        groups: dxf.objects.iter().filter(|r| matches!(r.kind.as_str(), "GROUP" | "DIMASSOC" | "BREAKDATA")).map(Rec::handle).collect(),
        vertices,
        ..Default::default()
    };
    // What is kept of the file: chosen before anything is encoded, so that the objects
    // can name their dictionaries and the blocks their entities.
    let dictionaries: std::collections::HashSet<u64> = dxf
        .entities
        .iter()
        .chain(dxf.blocks.iter())
        .filter(|r| r.pairs.iter().any(|(c, v)| *c == 102 && v.starts_with("{ACAD_XDICTIONARY")))
        .map(Rec::handle)
        .collect();
    let kept = preserved.map(|p| {
        let mut k = keep::Keep::new(p, &dxf, sources, &|h| dictionaries.contains(&h), &mut next);
        k.classes(&mut dxf);
        k.hang_eed(&ctx.appids);
        k
    });
    let (kept, shared) = match kept {
        Some(mut k) => {
            let h = std::sync::Arc::new(std::mem::take(&mut k.hung));
            (Some(k), Some(h))
        }
        None => (None, None),
    };
    keep::set_hung(shared.clone());
    ctx.ltype_bylayer = ctx.ltype("ByLayer");
    ctx.ltype_byblock = ctx.ltype("ByBlock");
    ctx.ltype_continuous = ctx.ltype("Continuous");
    ctx.model = ctx.block("*Model_Space");
    ctx.paper = ctx.block("*Paper_Space");
    for (i, c) in dxf.classes.iter().enumerate() {
        ctx.classes.insert(c.s(1).to_uppercase(), 500 + i as u16);
    }
    ctx.placeholder = dxf.objects.iter().find(|r| r.kind == "ACDBPLACEHOLDER").map(Rec::handle).unwrap_or(0);
    if ctx.model == 0 {
        return Err("the drawing has no *Model_Space block".into());
    }

    // ---------------------------------------------------------------- blocks
    // Entities of every block record in file order (BLOCKS, then ENTITIES), the
    // attributes of the inserts apart.
    let mut owned: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut infos: HashMap<u64, tables::BlockInfo> = HashMap::new();
    let mut attribs: enc::Attribs = HashMap::new();
    let mut entity_recs: Vec<Rec> = Vec::new();
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    {
        let mut current_block: Option<u64> = None;
        let mut insert: Option<(u64, Vec<u64>)> = None;
        let all: Vec<Rec> = dxf.blocks.iter().chain(dxf.entities.iter()).cloned().collect();
        for r in all {
            match r.kind.as_str() {
                "BLOCK" => {
                    let rec = r.owner();
                    current_block = Some(rec);
                    infos.insert(
                        rec,
                        tables::BlockInfo {
                            block: r.handle(),
                            endblk: 0,
                            first: 0,
                            last: 0,
                            flags: r.i(70, 0),
                            base: r.pt(10),
                            description: r.s(4),
                            unloaded: r.i(71, 0) != 0,
                            path: if r.i(70, 0) & 4 != 0 { r.s(1) } else { String::new() },
                            entities: vec![],
                        },
                    );
                    entity_recs.push(r);
                }
                "ENDBLK" => {
                    if let Some(info) = current_block.and_then(|b| infos.get_mut(&b)) {
                        info.endblk = r.handle();
                    }
                    current_block = None;
                    entity_recs.push(r);
                }
                // (And the vertices of a polyline.)
                "ATTRIB" | "VERTEX" => {
                    if let Some((_, list)) = insert.as_mut() {
                        list.push(r.handle());
                    }
                    entity_recs.push(r);
                }
                "SEQEND" => {
                    if let Some((ins, list)) = insert.take()
                        && !list.is_empty()
                    {
                        attribs.insert(ins, (list.clone(), r.handle()));
                        for (i, h) in list.iter().enumerate() {
                            let prev = if i > 0 { list[i - 1] } else { 0 };
                            let nxt = list.get(i + 1).copied().unwrap_or(0);
                            ctx.links.insert(*h, (prev, nxt));
                        }
                    }
                    entity_recs.push(r);
                }
                kind if ENTITY_KINDS.contains(&kind) => {
                    insert = (matches!(kind, "INSERT" | "POLYLINE") && r.i(66, 0) == 1).then(|| (r.handle(), vec![]));
                    owned.entry(r.owner()).or_default().push(r.handle());
                    entity_recs.push(r);
                }
                kind => *skipped.entry(kind.to_string()).or_default() += 1,
            }
        }
    }
    // AutoCAD 2000: the entities kept are linked with the others of their block.
    if let Some(k) = kept.as_ref().filter(|_| !bitw::r2004()) {
        for record in infos.keys() {
            let extra = k.entities_of(*record);
            if !extra.is_empty() {
                owned.entry(*record).or_default().extend(extra);
            }
        }
    }
    for (owner, list) in &owned {
        for (i, h) in list.iter().enumerate() {
            let prev = if i > 0 { list[i - 1] } else { 0 };
            let nxt = list.get(i + 1).copied().unwrap_or(0);
            ctx.links.insert(*h, (prev, nxt));
        }
        if let Some(info) = infos.get_mut(owner) {
            info.first = list.first().copied().unwrap_or(0);
            info.last = list.last().copied().unwrap_or(0);
            info.entities = list.clone();
        }
    }
    if let Some(k) = kept.as_ref().filter(|_| bitw::r2004()) {
        for (record, info) in infos.iter_mut() {
            info.entities.extend(k.entities_of(*record));
        }
    }
    if !skipped.is_empty() {
        log::warn!("DWG writer: entities not written: {skipped:?}");
    }

    // ---------------------------------------------------------------- objects
    let mut objects: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
    let mut hh = hdr::HeaderHandles::default();

    // Tables.
    for (name, table) in &dxf.tables {
        let head = table.head.handle();
        let mut entries: Vec<u64> = vec![];
        let mut extra: Vec<u64> = vec![];
        let typ: u16 = match name.as_str() {
            "VPORT" => 64,
            "LTYPE" => 56,
            "LAYER" => 50,
            "STYLE" => 52,
            "VIEW" => 60,
            "UCS" => 62,
            "APPID" => 66,
            "DIMSTYLE" => 68,
            "BLOCK_RECORD" => 48,
            _ => continue,
        };
        for full in &table.entries {
            let r = &full.without_xdata();
            let h = r.handle();
            let bytes = match name.as_str() {
                "VPORT" => tables::vport(r),
                "LTYPE" => tables::ltype(r),
                "LAYER" => tables::layer(r, &ctx),
                "STYLE" => tables::style(r),
                "APPID" => tables::appid(r),
                "DIMSTYLE" => tables::dimstyle(r, full, &ctx),
                "BLOCK_RECORD" => {
                    let Some(info) = infos.get(&h) else {
                        return Err(format!("block record {} has no BLOCK", r.s(2)));
                    };
                    tables::block_header(r, info)
                }
                _ => {
                    log::warn!("DWG writer: {name} entries not written");
                    continue;
                }
            };
            objects.insert(h, bytes);
            let special = match name.as_str() {
                "BLOCK_RECORD" => h == ctx.model || h == ctx.paper,
                "LTYPE" => h == ctx.ltype_bylayer || h == ctx.ltype_byblock,
                _ => false,
            };
            if !special {
                entries.push(h);
            }
        }
        match name.as_str() {
            "BLOCK_RECORD" => extra = vec![ctx.model, ctx.paper],
            "LTYPE" => extra = vec![ctx.ltype_byblock, ctx.ltype_bylayer],
            _ => {}
        }
        objects.insert(head, tables::control(typ, head, &entries, &extra));
        match typ {
            48 => hh.block_control = head,
            50 => hh.layer_control = head,
            52 => hh.style_control = head,
            56 => hh.ltype_control = head,
            60 => hh.view_control = head,
            62 => hh.ucs_control = head,
            64 => hh.vport_control = head,
            66 => hh.appid_control = head,
            68 => hh.dimstyle_control = head,
            _ => {}
        }
    }
    // The VX control object exists before R2004 only.
    if !bitw::r2004() {
        hh.vx_control = next.take();
        objects.insert(hh.vx_control, tables::control(70, hh.vx_control, &[], &[]));
    }
    for (field, typ) in [(&mut hh.view_control, 60u16), (&mut hh.ucs_control, 62)] {
        if *field == 0 {
            *field = next.take();
            objects.insert(*field, tables::control(typ, *field, &[], &[]));
        }
    }

    // The drawing properties: from AutoCAD 2004 in their own section, not a record of
    // the named object dictionary.
    let props = dxf.objects.iter().position(|r| r.kind == "XRECORD" && r.get(1) == Some("DWGPROPS COOKIE"));
    let mut summary = vec![];
    if let Some(i) = props.filter(|_| bitw::r2004()) {
        let r = dxf.objects.remove(i);
        summary = summary_info(&r, bitw::r2007());
        let h = format!("{:X}", r.handle());
        if let Some(root) = dxf.objects.iter_mut().find(|r| r.kind == "DICTIONARY") {
            if let Some(at) = root.pairs.windows(2).position(|w| w[0].0 == 3 && w[0].1 == "DWGPROPS" && w[1].1.trim().eq_ignore_ascii_case(&h)) {
                root.pairs.drain(at..at + 2);
            }
        }
    }

    // Dictionaries: the named object dictionary is the first one.
    let root_idx = dxf.objects.iter().position(|r| r.kind == "DICTIONARY").ok_or("the drawing has no dictionary")?;
    let root = dxf.objects[root_idx].handle();
    let item = |dxf: &Dxf, name: &str| -> u64 {
        let r = &dxf.objects[root_idx];
        let names: Vec<&str> = r.all(3).collect();
        let items: Vec<&str> = r.all(350).chain(r.all(360)).collect();
        names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(name))
            .and_then(|i| items.get(i))
            .and_then(|v| u64::from_str_radix(v.trim(), 16).ok())
            .unwrap_or(0)
    };
    hh.dict_named = root;
    hh.dict_group = item(&dxf, "ACAD_GROUP");
    hh.dict_layout = item(&dxf, "ACAD_LAYOUT");
    hh.dict_plotstylename = item(&dxf, "ACAD_PLOTSTYLENAME");
    hh.dict_mlinestyle = item(&dxf, "ACAD_MLINESTYLE");
    hh.dict_plotsettings = item(&dxf, "ACAD_PLOTSETTINGS");
    let add_root = |dxf: &mut Dxf, name: &str, h: u64| {
        let r = &mut dxf.objects[root_idx];
        r.pairs.push((3, name.to_string()));
        r.pairs.push((350, format!("{h:X}")));
    };
    for (name, h) in kept.iter().flat_map(|k| k.root.iter()) {
        if item(&dxf, name) == 0 {
            add_root(&mut dxf, name, *h);
        }
    }
    if hh.dict_plotsettings == 0 {
        hh.dict_plotsettings = item(&dxf, "ACAD_PLOTSETTINGS");
    }
    if hh.dict_group == 0 {
        hh.dict_group = next.take();
        objects.insert(hh.dict_group, tables::dictionary_new(hh.dict_group, root, &[]));
        add_root(&mut dxf, "ACAD_GROUP", hh.dict_group);
    }
    if hh.dict_mlinestyle == 0 {
        hh.dict_mlinestyle = next.take();
        hh.cmlstyle = next.take();
        objects.insert(
            hh.dict_mlinestyle,
            tables::dictionary_new(hh.dict_mlinestyle, root, &[("Standard", hh.cmlstyle)]),
        );
        objects.insert(hh.cmlstyle, tables::mlinestyle_standard(hh.cmlstyle, hh.dict_mlinestyle, ctx.ltype_bylayer));
        add_root(&mut dxf, "ACAD_MLINESTYLE", hh.dict_mlinestyle);
    }
    // The current multiline style: STANDARD of the drawing.
    if hh.cmlstyle == 0 {
        hh.cmlstyle = dxf
            .objects
            .iter()
            .find(|r| r.kind == "MLINESTYLE" && r.s(2).eq_ignore_ascii_case("STANDARD"))
            .map(Rec::handle)
            .unwrap_or(0);
    }
    // R2004 files name the dictionaries of the materials and of the colours in the
    // header (empty ones are enough).
    // R2007+ ones name the visual styles too.
    if bitw::r2004() {
        let mut dicts = vec![("ACAD_MATERIAL", &mut hh.dict_material), ("ACAD_COLOR", &mut hh.dict_color)];
        if bitw::r2007() {
            dicts.push(("ACAD_VISUALSTYLE", &mut hh.dict_visualstyle));
        }
        for (name, field) in dicts {
            *field = item(&dxf, name);
            if *field == 0 {
                *field = next.take();
                objects.insert(*field, tables::dictionary_new(*field, root, &[]));
                add_root(&mut dxf, name, *field);
            }
        }
    }
    if hh.dict_plotsettings == 0 {
        hh.dict_plotsettings = next.take();
        objects.insert(hh.dict_plotsettings, tables::dictionary_new(hh.dict_plotsettings, root, &[]));
        add_root(&mut dxf, "ACAD_PLOTSETTINGS", hh.dict_plotsettings);
    }
    for r in &dxf.objects {
        let r = &r.without_xdata();
        let class = ctx.classes.get(&r.kind.to_uppercase()).copied();
        let bytes = match (r.kind.as_str(), class) {
            ("DICTIONARY", _) => tables::dictionary(r, 42),
            ("ACDBDICTIONARYWDFLT", Some(c)) => tables::dictionary(r, c),
            // R2004 gives these objects fixed types (80 and 82).
            ("ACDBPLACEHOLDER", _) if bitw::r2004() => tables::placeholder(r, 80),
            ("LAYOUT", _) if bitw::r2004() => tables::layout(r, 82),
            ("ACDBPLACEHOLDER", Some(c)) => tables::placeholder(r, c),
            ("LAYOUT", Some(c)) => tables::layout(r, c),
            ("IMAGEDEF", Some(c)) => tables::imagedef(r, c),
            ("GROUP", _) => tables::group(r),
            ("MLEADERSTYLE", Some(c)) => tables::mleader_style(r, c),
            ("DIMASSOC", Some(c)) => tables::dimassoc(r, c),
            ("BREAKDATA", Some(c)) => tables::breakdata(r, c),
            ("FIELD", Some(c)) => tables::field(r, c),
            ("FIELDLIST", Some(c)) => tables::fieldlist(r, c),
            ("MLINESTYLE", _) => tables::mlinestyle(r, &ctx),
            ("IMAGEDEF_REACTOR", Some(c)) => tables::imagedef_reactor(r, c),
            ("XRECORD", _) if r.get(1) == Some("DWGPROPS COOKIE") => tables::xrecord(r),
            (kind, _) => {
                log::warn!("DWG writer: object {kind} not written");
                continue;
            }
        };
        objects.insert(r.handle(), bytes);
    }

    // Entities.
    let ver = bitw::version();
    let start = || {
        bitw::set_version(ver);
        keep::set_hung(shared.clone());
    };
    let origin: HashMap<u64, u64> = sources.iter().filter(|(_, n)| untouched.contains(n)).map(|(o, n)| (*n, *o)).collect();
    let encoded = parallel(&entity_recs, start, |r| {
        let copy = match (&kept, origin.get(&r.handle())) {
            (Some(k), Some(old)) => k.copy(r, *old, &ctx.classes, &ctx.appids, &ctx.links),
            _ => None,
        };
        copy.or_else(|| enc::entity(r, &ctx, &attribs))
    });
    if let Some(k) = &kept {
        k.write(&ctx.classes, &ctx.appids, &ctx.links, &mut objects);
    }
    for (r, bytes) in entity_recs.iter().zip(encoded) {
        match bytes {
            Some(bytes) => {
                objects.insert(r.handle(), bytes);
            }
            None => log::warn!("DWG writer: entity {} not written", r.kind),
        }
    }

    // ---------------------------------------------------------------- header
    let var = |name: &str, code: i32| dxf.header.get(name).map(|r| r.s(code)).unwrap_or_default();
    hh.handseed = next.0;
    hh.clayer = ctx.layer(&var("$CLAYER", 8));
    hh.textstyle = ctx.style(&var("$TEXTSTYLE", 7));
    let celtype = ctx.ltype(&var("$CELTYPE", 6));
    hh.celtype = if celtype != 0 { celtype } else { ctx.ltype_bylayer };
    hh.dimstyle = ctx.dimstyle(&var("$DIMSTYLE", 2));
    hh.dimtxsty = dxf
        .table("DIMSTYLE")
        .and_then(|t| t.entries.iter().find(|r| r.handle() == hh.dimstyle))
        .map(|r| r.h(340))
        .filter(|h| *h != 0)
        .unwrap_or_else(|| ctx.style("Standard"));
    hh.model = ctx.model;
    hh.paper = ctx.paper;
    hh.ltype_bylayer = ctx.ltype_bylayer;
    hh.ltype_byblock = ctx.ltype_byblock;
    hh.ltype_continuous = ctx.ltype_continuous;
    let metric = dxf.header.get("$MEASUREMENT").map(|r| r.i(70, 1)).unwrap_or(1);
    let vars = hdr::header_vars(&dxf.header, &hh);
    // Number of objects of every class (R2004 class data).
    let mut counts: HashMap<String, i64> = HashMap::new();
    for r in dxf
        .blocks
        .iter()
        .chain(dxf.entities.iter())
        .chain(dxf.objects.iter())
    {
        *counts.entry(r.kind.to_uppercase()).or_default() += 1;
    }
    let mut classes = dxf.classes;
    for c in &mut classes {
        let n = counts.get(&c.s(1).to_uppercase()).copied().unwrap_or(0) + c.i(91, 0);
        c.pairs.retain(|(code, _)| *code != 91);
        c.pairs.push((91, n.to_string()));
    }
    Ok(Parts {
        vars,
        summary,
        classes,
        objects,
        metric: metric as u16,
        handseed: hh.handseed,
    })
}

/// `f` of every item, in order, computed on all the processors (`init` runs first on
/// each thread: the encoding version is thread-local).
pub(crate) fn parallel<T: Sync, U: Send>(items: &[T], init: impl Fn() + Sync, f: impl Fn(&T) -> U + Sync) -> Vec<U> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let chunks: Vec<&[T]> = items.chunks((items.len() / (threads * 16)).max(8)).collect();
    let next = AtomicUsize::new(0);
    let work = || {
        init();
        let mut out = vec![];
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(c) = chunks.get(i) else { return out };
            out.push((i, c.iter().map(&f).collect::<Vec<U>>()));
        }
    };
    let mut parts: Vec<(usize, Vec<U>)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads.min(chunks.len())).map(|_| s.spawn(work)).collect();
        handles.into_iter().flat_map(|h| h.join().expect("DWG writer thread")).collect()
    });
    parts.sort_by_key(|(i, _)| *i);
    parts.into_iter().flat_map(|(_, p)| p).collect()
}

/// The AcDb:SummaryInfo section of the drawing properties of the DXF (its DWGPROPS
/// record), as AutoCAD writes it: texts of 8 bits up to 2004, of 16 from 2007.
fn summary_info(r: &Rec, wide: bool) -> Vec<u8> {
    let mut out = vec![];
    // The texts of the DXF have their characters out of ASCII as \U+XXXX.
    let decode = |v: &str| -> String {
        let mut s = String::new();
        let mut rest = v;
        while let Some(i) = rest.find("\\U+") {
            s.push_str(&rest[..i]);
            match rest.get(i + 3..i + 7).and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32) {
                Some(c) => {
                    s.push(c);
                    rest = &rest[i + 7..];
                }
                None => {
                    s.push_str("\\U+");
                    rest = &rest[i + 3..];
                }
            }
        }
        s.push_str(rest);
        s
    };
    let text = |out: &mut Vec<u8>, v: &str| {
        let v = decode(v);
        if wide {
            let units: Vec<u16> = v.encode_utf16().chain([0]).collect();
            out.extend((units.len() as u16).to_le_bytes());
            units.iter().for_each(|u| out.extend(u.to_le_bytes()));
        } else {
            let bytes: Vec<u8> = v.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).chain([0]).collect();
            out.extend((bytes.len() as u16).to_le_bytes());
            out.extend(bytes);
        }
    };
    let hyperlink = r.all(1).nth(1).unwrap_or_default().to_string();
    for code in [2, 3, 4, 7, 6, 8, 9] {
        text(&mut out, &r.s(code));
    }
    text(&mut out, &hyperlink);
    // Editing time, then creation and update in UTC.
    out.extend([0u8; 8]);
    let (days, ms) = julian_now();
    let created = Some(r.f(41, 0.0)).filter(|j| *j > 0.0).map(draftwork_core::fields::Moment::utc_julian);
    let (cd, cms) = created.map_or((days, ms), |j| (j.floor() as u32, ((j - j.floor()) * 86_400_000.0).round() as u32));
    for v in [cd, cms, days, ms] {
        out.extend(v.to_le_bytes());
    }
    let custom: Vec<(String, String)> = (300..310).filter_map(|c| r.get(c)).filter_map(|v| v.split_once('=')).filter(|(k, _)| !k.is_empty()).map(|(k, v)| (k.to_string(), v.to_string())).collect();
    out.extend((custom.len() as u16).to_le_bytes());
    for (k, v) in &custom {
        text(&mut out, k);
        text(&mut out, v);
    }
    out.extend([0u8; 8]);
    out
}

/// Julian day and milliseconds of the current time.
fn julian_now() -> (u32, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (
        2_440_588 + (secs / 86_400) as u32,
        ((secs % 86_400) * 1000) as u32,
    )
}

/// Lays out an AutoCAD 2004+ file: the sections in the R2004 container (the
/// encoding version is set).
fn assemble_r2004(p: &Parts, ver: Ver, preview: &(Vec<u8>, bool)) -> Vec<u8> {
    let new = ver >= Ver::R2010;
    let framed_section = |begin: &[u8; 16], data: &[u8], tail: usize| {
        let mut out = vec![];
        if ver >= Ver::R2007 {
            framed_2007(&mut out, begin, data, ver >= Ver::R2010);
        } else {
            framed(&mut out, begin, data);
        }
        out.extend(std::iter::repeat_n(0u8, tail));
        out
    };
    // Objects: offsets from the start of the section, after its 0x0DCA marker.
    let mut objects = 0x0DCAu32.to_le_bytes().to_vec();
    let mut locations = Vec::with_capacity(p.objects.len());
    for (h, bytes) in &p.objects {
        locations.push((*h, objects.len() as u32));
        objects.extend_from_slice(bytes);
    }
    let (day, ms) = julian_now();
    let date: Vec<u8> = day
        .to_le_bytes()
        .iter()
        .chain(ms.to_le_bytes().iter())
        .copied()
        .collect();
    // Auxiliary header as AutoCAD writes it, with the dates and the handle seed.
    let seed = (p.handseed.min(0x7FFF_FFFF) as u32).to_le_bytes();
    let (aux, free, template) = if new {
        let (mut aux, at) = if ver >= Ver::R2018 { (AUX_HEADER_2018.to_vec(), 69) } else { (AUX_HEADER_2010.to_vec(), 63) };
        aux[at..at + 8].copy_from_slice(&date);
        aux[at + 8..at + 16].copy_from_slice(&date);
        aux[at + 16..at + 20].copy_from_slice(&seed);
        let mut free = OBJ_FREE_SPACE_2010.to_vec();
        free[8..12].copy_from_slice(&(p.objects.len() as u32).to_le_bytes());
        free[16..24].copy_from_slice(&date);
        // Empty description (one character, the terminating zero), measurement.
        (aux, free, vec![1, 0, 0, 0, p.metric as u8, (p.metric >> 8) as u8])
    } else {
        let mut aux = AUX_HEADER.to_vec();
        aux[63..71].copy_from_slice(&date);
        aux[71..79].copy_from_slice(&date);
        aux[79..83].copy_from_slice(&seed);
        let mut free = OBJ_FREE_SPACE.to_vec();
        free[8..16].copy_from_slice(&date);
        (aux, free, vec![0, 0, p.metric as u8, (p.metric >> 8) as u8])
    };
    use r2004::Section;
    let mut sections = vec![];
    // The preview comes first: its data is then at 0x120, the address its image
    // list refers to.
    if !preview.0.is_empty() {
        sections.push(Section {
            name: "AcDb:Preview",
            id: 10,
            data: preview::section(&preview.0, preview.1, 0x120),
            compressed: false,
        });
    }
    if !p.summary.is_empty() {
        sections.push(Section { name: "AcDb:SummaryInfo", id: 9, data: p.summary.clone(), compressed: false });
    }
    sections.extend([
        Section {
            name: "AcDb:RevHistory",
            id: 8,
            data: REV_HISTORY.to_vec(),
            compressed: true,
        },
        Section {
            name: "AcDb:AcDbObjects",
            id: 7,
            data: objects,
            compressed: true,
        },
        Section {
            name: "AcDb:ObjFreeSpace",
            id: 6,
            data: free,
            compressed: true,
        },
        Section {
            name: "AcDb:Template",
            id: 5,
            data: template,
            compressed: true,
        },
        Section {
            name: "AcDb:Handles",
            id: 4,
            data: object_map(&locations),
            compressed: true,
        },
        Section {
            name: "AcDb:Classes",
            id: 3,
            data: framed_section(&CLASSES_BEGIN, &classes_data_r2004(&p.classes, ver), 8),
            compressed: true,
        },
        Section {
            name: "AcDb:AuxHeader",
            id: 2,
            data: aux,
            compressed: true,
        },
        Section {
            name: "AcDb:Header",
            id: 1,
            data: framed_section(&VARS_BEGIN, &p.vars, 0),
            compressed: true,
        },
    ]);
    let info = match ver {
        Ver::R2010 => r2004::FileInfo { magic: *b"AC1024", maintenance: 226, app_version: 33, app_maintenance: 197, codepage: 30 },
        Ver::R2013 => r2004::FileInfo { magic: *b"AC1027", maintenance: 125, app_version: 33, app_maintenance: 197, codepage: 30 },
        Ver::R2018 => r2004::FileInfo { magic: *b"AC1032", maintenance: 0, app_version: 33, app_maintenance: 0, codepage: 30 },
        _ => r2004::FileInfo { magic: *b"AC1018", maintenance: 104, app_version: 33, app_maintenance: 197, codepage: 30 },
    };
    r2004::container(&info, &sections)
}

/// AcDb:AuxHeader of an AutoCAD 2004 file (dates at 63 and 71, handle seed at 79).
const AUX_HEADER: [u8; 123] = [
    0x00, 0x77, 0x01, 0x21, 0x00, 0xc5, 0x00, 0x05, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x01,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x21, 0x00, 0xc5, 0x00, 0x21, 0x00, 0xc5, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x05, 0x00, 0xbe, 0x8e,
    0x25, 0x00, 0xc0, 0x23, 0xce, 0x02, 0xbe, 0x8e, 0x25, 0x00, 0x48, 0x37, 0xce, 0x02, 0xb6, 0x0f,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// AcDb:ObjFreeSpace of an AutoCAD 2004 file (date at 8).
const OBJ_FREE_SPACE: [u8; 53] = [
    0x00, 0x00, 0xff, 0xff, 0x00, 0x00, 0xff, 0xff, 0xbe, 0x8e, 0x25, 0x00, 0x48, 0x37, 0xce, 0x02,
    0x00, 0x00, 0x00, 0x00, 0x04, 0x32, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x64, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff,
    0xff, 0x00, 0x00, 0x00, 0x00,
];

/// AcDb:AuxHeader of an AutoCAD 2010 and 2013 file (dates at 63 and 71, handle
/// seed at 79).
const AUX_HEADER_2010: [u8; 123] = [
    0x00, 0x77, 0x01, 0x21, 0x00, 0xc5, 0x00, 0x02, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x02,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x17, 0x00, 0x0f, 0x00, 0x17, 0x00, 0x0f, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0xbe,
    0x8e, 0x25, 0x00, 0x30, 0xf6, 0x11, 0x04, 0xbe, 0x8e, 0x25, 0x00, 0xd0, 0x05, 0x12, 0x04, 0x09,
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// AcDb:AuxHeader of an AutoCAD 2018 file (dates at 69 and 77, handle seed at 85).
const AUX_HEADER_2018: [u8; 129] = [
    0x00, 0x77, 0x01, 0x21, 0x00, 0xc5, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff,
    0xff, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x17, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x17,
    0x00, 0x0f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
    0x00, 0x01, 0x00, 0x01, 0x00, 0xbe, 0x8e, 0x25, 0x00, 0xd0, 0x5f, 0x03, 0x04, 0xbe, 0x8e, 0x25,
    0x00, 0xb0, 0x8e, 0x03, 0x04, 0x70, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00,
];

/// AcDb:ObjFreeSpace of an AutoCAD 2010+ file (object count at 8, date at 16).
const OBJ_FREE_SPACE_2010: [u8; 89] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x5f, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xbe, 0x8e, 0x25, 0x00, 0xb0, 0x8e, 0x03, 0x04, 0x04, 0x32, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x64, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// AcDb:RevHistory of an AutoCAD 2004 file.
const REV_HISTORY: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];

/// The application name AutoCAD 2004 files give the WIPEOUT class.
const WIPEOUT_APP: &str = "WipeOut|Product Desc: Object Enabler for WipeOut entity | Company: Autodesk, Inc. | WEB Address: www.autodesk.com";

/// The class section data of an AutoCAD 2004 file: the highest class number, then
/// every class with its R2004 fields.
fn classes_data_r2004(classes: &[Rec], ver: Ver) -> Vec<u8> {
    let mut w = BitW::with_strings();
    w.bs(499 + classes.len() as i16);
    w.rc(0);
    w.rc(0);
    w.b(true);
    for (i, c) in classes.iter().enumerate() {
        // Proxy flags and object version as AutoCAD 2004 files have them (AutoCAD
        // reads the objects of a class with another version as proxies).
        let (flags, version, maintenance) = match c.s(1).to_uppercase().as_str() {
            "ACDBDICTIONARYWDFLT" => (0, 22, 42),
            "WIPEOUT" => (0x87F, 33, 197),
            "IMAGE" => (0x87F, 20, 0),
            "ARC_DIMENSION" | "LARGE_RADIAL_DIMENSION" => (1025, 25, 20),
            "BREAKDATA" => (1024, 26, 0),
            "IMAGEDEF" => (0, 20, 0),
            "IMAGEDEF_REACTOR" => (1, 20, 0),
            "LAYOUT" => (0, 20, 0),
            "ACDBPLACEHOLDER" => (0, 20, 0),
            _ => (c.i(90, 0), c.i(9001, 20) as i16, c.i(9002, 0) as i16),
        };
        w.bs(500 + i as i16);
        w.bs(flags as i16);
        let app = c.s(3);
        w.t(if c.s(1).eq_ignore_ascii_case("WIPEOUT") {
            WIPEOUT_APP
        } else {
            &app
        });
        w.t(&c.s(2));
        w.t(&c.s(1));
        w.b(c.i(280, 0) != 0);
        w.bs(if c.i(281, 0) != 0 { 0x1F2 } else { 0x1F3 });
        w.bl(c.i(91, 0) as i32);
        w.bs(version);
        w.bs(maintenance);
        w.bl(0);
        w.bl(0);
    }
    if ver >= Ver::R2007 {
        return with_bitsize(w, &BitW::new());
    }
    w.align();
    w.buf
}

/// R2007+ section data: the size in bits of the data (with its string stream),
/// counted from this size field, then the data and the handle stream.
pub(crate) fn with_bitsize(mut data: BitW, handles: &BitW) -> Vec<u8> {
    data.close_strings();
    let mut out = BitW::new();
    out.rl(32 + data.pos as u32);
    out.append(&data);
    out.append(handles);
    out.align();
    out.buf
}

/// Every handle used by the DXF.
fn all_handles(dxf: &Dxf) -> impl Iterator<Item = u64> + '_ {
    let tables = dxf.tables.iter().flat_map(|(_, t)| std::iter::once(&t.head).chain(t.entries.iter()));
    tables.chain(dxf.blocks.iter()).chain(dxf.entities.iter()).chain(dxf.objects.iter()).map(Rec::handle)
}

/// The class section data.
fn classes_data(classes: &[Rec]) -> Vec<u8> {
    let mut w = BitW::new();
    for (i, c) in classes.iter().enumerate() {
        w.bs(500 + i as i16);
        w.bs(c.i(90, 0) as i16);
        w.t(&c.s(3));
        w.t(&c.s(2));
        w.t(&c.s(1));
        w.b(c.i(280, 0) != 0);
        w.bs(if c.i(281, 0) != 0 { 0x1F2 } else { 0x1F3 });
    }
    w.align();
    w.buf
}

/// A sentinel-framed section: begin sentinel, RL size, data, CRC, end sentinel.
fn framed(out: &mut Vec<u8>, begin: &[u8; 16], data: &[u8]) {
    out.extend_from_slice(begin);
    let start = out.len();
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    let crc = crc8(0xC0C1, &out[start..]);
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&not(begin));
}

/// R2007+ sentinel-framed section: begin sentinel, RL size, RL high size (R2010+
/// files of the maintenance versions written here), data, CRC, end sentinel.
fn framed_2007(out: &mut Vec<u8>, begin: &[u8; 16], data: &[u8], hi: bool) {
    out.extend_from_slice(begin);
    let start = out.len();
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    if hi {
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    out.extend_from_slice(data);
    let crc = crc8(0xC0C1, &out[start..]);
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&not(begin));
}

/// The object map: pages of (handle delta, offset delta) pairs.
fn object_map(locations: &[(u64, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut page_start = out.len();
    out.extend_from_slice(&[0, 0]);
    let (mut last_h, mut last_off) = (0u64, 0i64);
    let close = |out: &mut Vec<u8>, start: usize| {
        let size = (out.len() - start) as u16;
        out[start..start + 2].copy_from_slice(&size.to_be_bytes());
        let crc = crc8(0xC0C1, &out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    };
    for &(h, off) in locations {
        let mut e = BitW::new();
        e.umc(h - last_h);
        e.mc(off as i64 - last_off);
        if out.len() - page_start + e.buf.len() > 2032 {
            close(&mut out, page_start);
            page_start = out.len();
            out.extend_from_slice(&[0, 0]);
            e = BitW::new();
            e.umc(h);
            e.mc(off as i64);
        }
        out.extend_from_slice(&e.buf);
        last_h = h;
        last_off = off as i64;
    }
    close(&mut out, page_start);
    // Final empty page.
    let start = out.len();
    out.extend_from_slice(&[0, 2]);
    let crc = crc8(0xC0C1, &out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
    out
}

/// Lays out the file.
fn assemble(vars: &[u8], classes: &[Rec], objects: &BTreeMap<u64, Vec<u8>>, count: u32, metric: u16, image: &[u8]) -> Vec<u8> {
    const RECORDS: usize = 5;
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"AC1015");
    out.extend_from_slice(&[0, 0, 0, 0, 0, 0x0F, 1]); // maintenance version 15 (AutoCAD 2000)
    out.extend_from_slice(&0u32.to_le_bytes()); // image seeker, patched below
    out.extend_from_slice(&[0x1F, 0x0F]); // application version / maintenance (AutoCAD 2000)
    out.extend_from_slice(&30u16.to_le_bytes()); // code page ANSI_1252
    out.extend_from_slice(&(RECORDS as u32).to_le_bytes());
    let records_at = out.len();
    out.resize(records_at + RECORDS * 9, 0);
    let crc_at = out.len();
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&HEADER_END);

    let mut rec = [(0u32, 0u32); RECORDS];
    // 0: header variables.
    let a = out.len();
    framed(&mut out, &VARS_BEGIN, vars);
    rec[0] = (a as u32, (out.len() - a) as u32);
    // 1: classes.
    let a = out.len();
    framed(&mut out, &CLASSES_BEGIN, &classes_data(classes));
    rec[1] = (a as u32, (out.len() - a) as u32);
    out.extend_from_slice(&0x0DCAu32.to_le_bytes());
    // Thumbnail: the preview image (none without one).
    let thumb = out.len() as u32;
    if image.is_empty() {
        out.extend_from_slice(&THUMB_BEGIN);
        out.extend_from_slice(&5u32.to_le_bytes());
        out.push(0);
        out.extend_from_slice(&not(&THUMB_BEGIN));
    } else {
        out.extend_from_slice(&preview::section(image, false, thumb));
    }
    out[0x0D..0x11].copy_from_slice(&thumb.to_le_bytes());
    // Objects, by handle.
    let objects_at = out.len() as u32;
    let mut locations = Vec::with_capacity(objects.len());
    for (h, bytes) in objects {
        locations.push((*h, out.len() as u32));
        out.extend_from_slice(bytes);
    }
    let crc = crc8(0xC0C1, &out[objects_at as usize..]);
    out.extend_from_slice(&crc.to_le_bytes());
    // 2: object map.
    let a = out.len();
    out.extend_from_slice(&object_map(&locations));
    rec[2] = (a as u32, (out.len() - a) as u32);
    // 3: object free space.
    let a = out.len();
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    out.extend_from_slice(&(2_440_588 + (secs / 86_400) as u32).to_le_bytes());
    out.extend_from_slice(&(((secs % 86_400) * 1000) as u32).to_le_bytes());
    out.extend_from_slice(&objects_at.to_le_bytes());
    out.push(4);
    for v in [0x32u32, 0, 0x64, 0, 0x200, 0, 0xFFFF_FFFF, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    rec[3] = (a as u32, (out.len() - a) as u32);
    // 4: template (the MEASUREMENT variable).
    let a = out.len();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&metric.to_le_bytes());
    rec[4] = (a as u32, (out.len() - a) as u32);

    for (i, (addr, size)) in rec.iter().enumerate() {
        let p = records_at + i * 9;
        out[p] = i as u8;
        out[p + 1..p + 5].copy_from_slice(&addr.to_le_bytes());
        out[p + 5..p + 9].copy_from_slice(&size.to_le_bytes());
    }
    // CRC with seed 0 XORed with a constant for the number of records, which is the
    // same as the CRC with seed 0xC0C1 that AutoCAD computes.
    let crc = crc8(0, &out[..crc_at])
        ^ match RECORDS {
            3 => 0xA598,
            4 => 0x8101,
            5 => 0x3CC4,
            _ => 0x8461,
        };
    out[crc_at..crc_at + 2].copy_from_slice(&crc.to_le_bytes());
    out
}
