// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! The objects of a file that are not read, kept to be written back (see
//! `draftwork_core::preserve`).

use super::Ver;
use super::bits::{Bits, Eof, R};
use super::objects::{Decoder, Obj};
use draftwork_core::preserve::{Opaque, Preserved, TableKind};
use std::collections::HashMap;

/// Dictionaries of the named object dictionary that are written from the drawing.
const OWN_ROOT: [&str; 12] = [
    // The data section of the newest versions, taken apart: it goes with the section itself.
    "ACDSDECOMPOSEDATA",
    "ACAD_GROUP",
    "ACAD_LAYOUT",
    "ACAD_MLINESTYLE",
    "ACAD_PLOTSTYLENAME",
    "ACAD_IMAGE_DICT",
    "ACAD_IMAGE_VARS",
    "ACAD_MLEADERSTYLE",
    "ACAD_MATERIAL",
    "ACAD_COLOR",
    "ACAD_VISUALSTYLE",
    // The drawing properties (AutoCAD 2000 files): written from the drawing.
    "DWGPROPS",
];

/// Classes whose objects are written from the drawing.
const OWN_CLASSES: [&str; 15] = [
    "SORTENTSTABLE",
    "LAYOUT", "IMAGE", "IMAGEDEF", "IMAGEDEF_REACTOR", "WIPEOUT", "WIPEOUTVARIABLES", "DIMASSOC", "BREAKDATA", "MLEADERSTYLE", "MULTILEADER", "ACAD_TABLE", "ARC_DIMENSION", "LARGE_RADIAL_DIMENSION",
    "LWPOLYLINE",
];

/// Entities worth copying when they are not touched: those with more than what is read
/// of them. (The others, numerous, are written as well from what is read.)
fn copied(typ: u16, class: Option<&str>, all: bool) -> bool {
    // In the drawings that are not huge, every one: nothing is as good as a copy.
    if all && matches!(typ, 1 | 17..=19 | 27 | 31 | 40 | 41 | 77) {
        return true;
    }
    matches!(typ, 3 | 7 | 20..=26 | 28 | 35 | 36 | 44 | 45 | 46 | 78) || class.is_some_and(|c| matches!(c, "MULTILEADER" | "ACAD_TABLE" | "ARC_DIMENSION" | "LARGE_RADIAL_DIMENSION"))
}

/// The prefix of an object: what is needed whatever its type is.
struct Prefix {
    typ: u16,
    handle: u64,
    eed: Vec<(u64, Vec<u8>)>,
    data: (usize, usize),
    /// Place of the reactors among the handles.
    reactors: (usize, usize),
    /// Number of handles before the extension dictionary, if it has one.
    dictionary: Option<usize>,
    handles: Vec<(u8, u64)>,
    entity: bool,
    /// Entities: 0 owner handle, 1 paper space, 2 model space.
    mode: u8,
}

fn read_prefix(dec: &Decoder, offset: usize) -> R<(Prefix, Vec<u8>)> {
    let ver = dec.ver;
    let mut r = Bits::new(dec.data.get(offset..).ok_or(Eof)?, ver);
    let size = r.ms()? as usize;
    let hsize = if ver >= Ver::R2010 { r.umc()? as usize } else { 0 };
    let start = offset + r.pos / 8;
    let body = dec.data.get(start..start + size).ok_or(Eof)?;
    let mut d = Bits::new(body, ver);
    let typ = d.ot()?;
    let end = if ver >= Ver::R2010 { (size * 8).checked_sub(hsize).ok_or(Eof)? } else { d.rl()? as usize };
    if end > size * 8 {
        return Err(Eof);
    }
    let handle = d.h()?.value;
    let mut eed = vec![];
    loop {
        let n = d.bs()?;
        if n <= 0 {
            break;
        }
        let app = d.h()?.value;
        let mut data = Vec::with_capacity(n as usize);
        for _ in 0..n {
            data.push(d.rc()?);
        }
        eed.push((app, data));
    }
    let from = d.pos;
    let entity = match typ {
        1..=47 | 77 | 78 => typ != 42,
        74 => true,
        498 => true,
        t if t >= 500 => dec.classes.get(&t).is_some_and(|c| c.is_entity),
        _ => false,
    };
    let mut mode = 0;
    if entity {
        if d.b()? {
            let n = if ver >= Ver::R2010 { d.bll()? as usize } else { d.rl()? as usize };
            d.pos += n * 8;
        }
        mode = d.bb()?;
    }
    let reactors = d.bl()?.max(0) as usize;
    let xdic = if ver >= Ver::R2004 { !d.b()? } else { true };
    let before = reactors + usize::from(!entity || mode == 0);
    let mut h = Bits::at(body, ver, end, size * 8);
    let mut handles = vec![];
    while h.pos + 8 <= size * 8 {
        match h.h() {
            Ok(x) => handles.push((x.code, x.absolute(handle))),
            Err(_) => break,
        }
    }
    let p = Prefix { typ, handle, eed, data: (from, end), reactors: (before - reactors, before), dictionary: xdic.then_some(before), handles, entity, mode };
    Ok((p, body.to_vec()))
}

/// The data of an AutoCAD 2000 proxy (498 entity, 499 object), left aligned: where the
/// number of the class it stands for is (from, to, in bits) and the number (500 and up).
/// After the common data comes the class (ODA 20.4.90 and 91; LibreDWG `dwg.spec`).
pub(crate) fn proxy_class(data: &[u8], typ: u16) -> Option<(usize, usize, u32)> {
    if !matches!(typ, 498 | 499) {
        return None;
    }
    let mut r = Bits::new(data, Ver::R2000);
    if typ == 498 {
        if r.b().ok()? {
            let n = r.rl().ok()? as usize;
            r.pos += n * 8;
        }
        r.bb().ok()?; // mode
        r.bl().ok()?; // reactors
        r.b().ok()?; // no links
        r.bs().ok()?; // color
        r.bd().ok()?; // linetype scale
        r.bb().ok()?; // linetype
        r.bb().ok()?; // plot style
        r.bs().ok()?; // invisible
        r.rc().ok()?; // lineweight
    } else {
        r.bl().ok()?; // reactors
    }
    let from = r.pos;
    let id = u32::try_from(r.bl().ok()?).ok().filter(|n| *n >= 500)?;
    Some((from, r.pos, id))
}

fn body_bits(body: &[u8], from: usize, to: usize) -> Vec<u8> {
    cut(body, from, to)
}

/// The bits `from..to` of `body`, left aligned.
fn cut(body: &[u8], from: usize, to: usize) -> Vec<u8> {
    let n = to - from;
    let mut out = vec![0u8; n.div_ceil(8)];
    for i in 0..n {
        let p = from + i;
        if body[p / 8] >> (7 - p % 8) & 1 == 1 {
            out[i / 8] |= 1 << (7 - i % 8);
        }
    }
    out
}

/// A draw order table: the block and, for its entities, the handle of their place. The
/// place is in the data, the entities among the handles.
fn draw_order(dec: &Decoder, p: &Prefix, body: &[u8]) -> R<(u64, HashMap<u64, u64>)> {
    let mut d = Bits::at(body, dec.ver, p.data.0, p.data.1);
    d.bl()?; // reactors
    if dec.ver >= Ver::R2004 {
        d.b()?; // no extension dictionary
    }
    if dec.ver >= Ver::R2013 {
        d.b()?;
    }
    let n = d.bl()?;
    if !(0..1 << 24).contains(&n) {
        return Err(Eof);
    }
    let mut places = vec![];
    for _ in 0..n {
        places.push(d.h()?.value);
    }
    // The handles end with the block and its entities.
    let n = n as usize;
    let tail = p.handles.len().checked_sub(n + 1).ok_or(Eof)?;
    let block = p.handles[tail].1;
    Ok((block, p.handles[tail + 1..].iter().map(|h| h.1).zip(places).collect()))
}

/// The parameter with the visibility states of a block.
fn visibility(dec: &Decoder, p: &Prefix, body: &[u8]) -> R<draftwork_core::dynamic::Visibility> {
    let ver = dec.ver;
    let (from, end) = p.data;
    let mut d = Bits::at(body, ver, from, end);
    let mut s = super::objects::string_stream(body, ver, end);
    let mut text = |d: &mut Bits| if ver >= Ver::R2007 { s.tu() } else { d.t8() };
    d.bl()?; // reactors
    if ver >= Ver::R2004 {
        d.b()?;
    }
    if ver >= Ver::R2013 {
        d.b()?;
    }
    // The expression: parent, version, value, node.
    d.bl()?;
    d.bl()?;
    d.bl()?;
    match d.bs()? {
        40 => drop(d.bd()?),
        10 | 11 => {
            d.rd()?;
            d.rd()?;
        }
        1 => drop(text(&mut d)?),
        90 => drop(d.bl()?),
        70 => drop(d.bs()?),
        _ => {}
    }
    let mut out = draftwork_core::dynamic::Visibility { node: d.bl()? as i32, ..Default::default() };
    // The element and the parameter.
    text(&mut d)?;
    d.bl()?;
    d.bl()?;
    d.bl()?;
    d.b()?;
    d.b()?;
    out.point = d.bd3()?;
    for _ in 0..2 {
        for _ in 0..d.bl()?.clamp(0, 1000) {
            d.bl()?;
            text(&mut d)?;
        }
    }
    d.bl()?; // its grip
    d.b()?;
    out.name = text(&mut d)?;
    text(&mut d)?;
    d.b()?;
    let mut list = p.handles.iter().skip(p.reactors.1 + usize::from(p.dictionary.is_some())).map(|h| h.1);
    let mut next = |n: i64| -> R<Vec<u64>> {
        let n = n.clamp(0, 1 << 20) as usize;
        let v: Vec<u64> = list.by_ref().take(n).collect();
        if v.len() == n { Ok(v) } else { Err(Eof) }
    };
    out.all = next(d.bl()? as i64)?;
    for _ in 0..d.bl()?.clamp(0, 10000) {
        let name = text(&mut d)?;
        let shown = next(d.bl()? as i64)?;
        next(d.bl()? as i64)?;
        out.states.push((name, shown));
    }
    // Everything there is has been read.
    if next(1).is_ok() { Err(Eof) } else { Ok(out) }
}

/// What the dictionaries of a reference to a dynamic block say.
fn representation(kinds: &HashMap<u64, &Obj>, dict: u64) -> draftwork_core::dynamic::Representation {
    let entries = |h: u64| -> Vec<(String, u64)> {
        let mut name = None;
        let mut out = vec![];
        for (c, v) in kinds.get(&h).map(|o| o.codes.as_slice()).unwrap_or_default() {
            match (c, v) {
                (3, super::objects::V::S(s)) => name = Some(s.clone()),
                (350, super::objects::V::H(h)) => out.extend(name.take().map(|n| (n, *h))),
                _ => {}
            }
        }
        out
    };
    let of = |l: &[(String, u64)], n: &str| l.iter().find(|x| x.0.eq_ignore_ascii_case(n)).map(|x| entries(x.1)).unwrap_or_default();
    let extension = entries(dict);
    let cache = of(&of(&extension, "AcDbBlockRepresentation"), "AppDataCache");
    let values = of(&cache, "ACAD_ENHANCEDBLOCKDATA");
    draftwork_core::dynamic::Representation { extension, values, ..Default::default() }
}

/// The points and the flags of an extension record.
fn record(ver: Ver, o: &Opaque) -> Option<(Vec<draftwork_core::geom::Point2>, Vec<i16>)> {
    let mut d = Bits::at(&o.data, ver, 0, o.bits);
    d.bl().ok()?;
    if ver >= Ver::R2004 {
        d.b().ok()?;
    }
    if ver >= Ver::R2013 {
        d.b().ok()?;
    }
    let n = d.bl().ok()?.clamp(0, 1 << 16) as usize;
    let end = d.pos + n * 8;
    let (mut points, mut flags) = (vec![], vec![]);
    while d.pos < end {
        match d.rs().ok()? as i16 {
            10..=18 => {
                let (x, y) = (d.rd().ok()?, d.rd().ok()?);
                d.rd().ok()?;
                points.push(draftwork_core::geom::Point2::new(x, y));
            }
            40..=59 => drop(d.rd().ok()?),
            60..=79 => flags.push(d.rs().ok()? as i16),
            90..=99 | 1071 => drop(d.rl().ok()?),
            1 | 300..=309 => {
                let n = d.rs().ok()? as usize;
                let bytes = if ver >= Ver::R2007 { n * 2 } else { n + 1 };
                for _ in 0..bytes {
                    d.rc().ok()?;
                }
            }
            _ => return None,
        }
    }
    // What comes first says which class wrote it.
    Some((points, flags))
}

/// Collects what is to be kept of a file. `objs` is what was read of it.
pub fn collect(dec: &Decoder, version: &str, offsets: &[usize], objs: &[Obj]) -> Preserved {
    let mut out = Preserved { version: version.to_string(), ..Default::default() };
    let kinds: HashMap<u64, &Obj> = objs.iter().map(|o| (o.handle, o)).collect();
    let apps: HashMap<u64, String> = objs.iter().filter(|o| o.kind == "APPID").map(|o| (o.handle, o.name.clone())).collect();
    let mut records = (0, 0);
    for o in objs {
        let kind = match o.kind.as_str() {
            "LAYER" => TableKind::Layer,
            "LTYPE" => TableKind::Linetype,
            "STYLE" => TableKind::TextStyle,
            "DIMSTYLE" => TableKind::DimStyle,
            "BLOCK_HEADER" => TableKind::Block,
            _ => continue,
        };
        if kind == TableKind::Block && o.name.eq_ignore_ascii_case("*Model_Space") {
            records.0 = o.handle;
        }
        if kind == TableKind::Block && o.name.eq_ignore_ascii_case("*Paper_Space") && records.1 == 0 {
            records.1 = o.handle;
        }
        out.tables.insert(o.handle, (kind, o.name.clone()));
    }
    let named = |eed: Vec<(u64, Vec<u8>)>| -> Vec<(String, Vec<u8>)> { eed.into_iter().filter_map(|(a, d)| Some((apps.get(&a)?.clone(), d))).collect() };
    let mut parameters = vec![];
    let mut graphs: HashMap<u64, draftwork_core::dynamic::Graph> = HashMap::new();
    let mut root = None;
    let all = dec.data.len() < 24 << 20;
    for off in offsets {
        let Ok((p, body)) = read_prefix(dec, *off) else { continue };
        let class = dec.classes.get(&p.typ);
        // Proxies of AutoCAD 2000 files name the class they stand for by its number:
        // the class is kept with them, and the number is written anew.
        if dec.ver < Ver::R2004
            && let Some((_, _, id)) = proxy_class(&body_bits(&body, p.data.0, p.data.1), p.typ)
            && let Some(c) = dec.classes.get(&(id as u16))
        {
            out.classes.insert(id as u16, c.definition());
        }
        let own_class = class.is_some_and(|c| OWN_CLASSES.contains(&c.dxf_name.to_uppercase().as_str()));
        if class.is_some_and(|c| c.dxf_name.eq_ignore_ascii_case("SORTENTSTABLE")) {
            if let Ok((block, order)) = draw_order(dec, &p, &body) {
                out.order.insert(block, order);
            }
            continue;
        }
        // Read (or rebuilt) objects: only what hangs from them.
        // (Records of data are read for the drawing properties only: kept as they are.)
        let read = kinds.get(&p.handle).is_some_and(|o| o.kind != "DICTIONARY" && o.kind != "XRECORD");
        // (The vertices of polygon meshes, which are not read, are kept with them.)
        let structural = matches!(p.typ, 4 | 5 | 10 | 11 | 48..=71 | 73 | 82);
        if p.typ == 50 {
            // The table of the layers itself: the layer states and filters hang from it.
            out.tables.insert(p.handle, (TableKind::Layer, String::new()));
        }
        if read || own_class || structural {
            if let Some(d) = p.dictionary.and_then(|i| p.handles.get(i)).filter(|h| h.1 != 0) {
                out.dictionaries.insert(p.handle, d.1);
            }
            let reactors: Vec<u64> = p.handles.get(p.reactors.0..p.reactors.1).unwrap_or_default().iter().map(|h| h.1).filter(|h| *h != 0).collect();
            if !reactors.is_empty() {
                out.reactors.insert(p.handle, reactors);
            }
            let mut eed = named(p.eed);
            // Anonymous blocks are numbered again: the number they had does not hold.
            eed.retain(|(a, _)| !a.eq_ignore_ascii_case("AcDbDynamicBlockTrueName2"));
            // (AutoCAD 2000 entities are linked again to those around them when written.)
            if p.entity && copied(p.typ, class.map(|c| c.dxf_name.as_str()), all) {
                let (from, end) = p.data;
                let place = kinds.get(&p.handle).and_then(|o| o.place).filter(|(a, b)| from < *a && *b < end).map(|(a, b)| (a - from, b - from));
                out.read.insert(p.handle, Opaque { typ: p.typ, entity: true, eed: eed.clone(), data: cut(&body, from, end), bits: end - from, place, handles: p.handles });
            }
            if !eed.is_empty() {
                out.eed.insert(p.handle, eed);
            }
            continue;
        }
        if p.typ == 42 && root.is_none() && p.handles.first().is_some_and(|h| h.1 == 0) {
            // The named object dictionary: the only one without an owner.
            if let Some(o) = kinds.get(&p.handle) {
                let mut name = None;
                for (c, v) in &o.codes {
                    match (c, v) {
                        (3, super::objects::V::S(s)) => name = Some(s.clone()),
                        (350, super::objects::V::H(h)) => {
                            if let Some(n) = name.take()
                                && !OWN_ROOT.contains(&n.to_uppercase().as_str())
                            {
                                out.root.push((n, *h));
                            }
                        }
                        _ => {}
                    }
                }
            }
            root = Some(p.handle);
            out.root_handle = p.handle;
            continue;
        }
        if class.is_some_and(|c| c.dxf_name.eq_ignore_ascii_case("BLOCKVISIBILITYPARAMETER"))
            && let Ok(v) = visibility(dec, &p, &body)
            && let Some(graph) = p.handles.first()
        {
            parameters.push((graph.1, v));
        }
        if let Some(c) = class.map(|c| c.dxf_name.to_uppercase()).filter(|c| c.starts_with("BLOCK") && (c.ends_with("PARAMETER") || c.ends_with("ACTION")))
            && let Some(graph) = p.handles.first()
        {
            let after = p.handles.iter().skip(p.reactors.1 + usize::from(p.dictionary.is_some())).map(|h| h.1).collect();
            match super::dynamic::read(dec.ver, &c, &body, p.data.0, p.data.1, after) {
                Some(super::dynamic::Node::Param(mut q)) => {
                    q.handle = p.handle;
                    if c.contains("CONSTRAINT") || c.starts_with("BLOCKUSER") {
                        q.kind = draftwork_core::dynamic::Kind::Constraint;
                    }
                    graphs.entry(graph.1).or_default().params.push(q);
                }
                Some(super::dynamic::Node::Action(a)) => graphs.entry(graph.1).or_default().actions.push(a),
                None => {}
            }
        }
        // Entities of a block (in AutoCAD 2000 files they are linked to each other: the
        // links are made again when they are written).
        if p.entity && !matches!(p.typ, 6 | 12..=14) {
            let block = match p.mode {
                2 => records.0,
                1 => records.1,
                _ => p.handles.first().map_or(0, |h| h.1),
            };
            out.entities.entry(block).or_default().push(p.handle);
        }
        let (from, end) = p.data;
        out.objects.insert(
            p.handle,
            Opaque { typ: p.typ, entity: p.entity, eed: named(p.eed), data: cut(&body, from, end), bits: end - from, place: None, handles: p.handles },
        );
    }
    // The graph is in the extension dictionary of the block.
    for (graph, v) in parameters {
        let dict = out.objects.get(&graph).and_then(|o| o.handles.first()).map(|h| h.1);
        if let Some((block, _)) = out.dictionaries.iter().find(|(b, d)| Some(**d) == dict && out.tables.contains_key(b)) {
            out.visibility.insert(*block, v);
        }
    }
    for (graph, g) in graphs {
        let dict = out.objects.get(&graph).and_then(|o| o.handles.first()).map(|h| h.1);
        if let Some((block, _)) = out.dictionaries.iter().find(|(b, d)| Some(**d) == dict && out.tables.contains_key(b)) {
            out.graphs.insert(*block, g);
        }
    }
    if !out.graphs.is_empty() || !out.visibility.is_empty() {
        for (h, d) in &out.dictionaries {
            if kinds.get(h).is_some_and(|o| o.kind == "INSERT") {
                let mut r = representation(&kinds, *d);
                for (n, x) in &r.values {
                    if let (Ok(n), Some(v)) = (n.parse(), out.objects.get(x).and_then(|o| record(dec.ver, o))) {
                        r.points.insert(n, v);
                    }
                }
                out.representations.insert(*h, r);
            }
        }
    }
    let used: std::collections::HashSet<u16> = out.objects.values().map(|o| o.typ).filter(|t| *t >= 500).collect();
    for (n, c) in &dec.classes {
        if used.contains(n) || out.read.values().any(|o| o.typ == *n) {
            out.classes.insert(*n, c.definition());
        }
    }
    out
}
