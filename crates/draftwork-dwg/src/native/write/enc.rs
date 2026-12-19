// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Encoding of the objects of a DWG (R2000, with the differences of the later
//! versions) from the DXF records written by Draftwork (ODA specification, chapter
//! 20). Every object keeps the handle of its DXF record.

use super::bitw::{BitW, crc8, r2004, r2007, r2010, r2013, r2018};
use super::dxfin::Rec;
use std::collections::HashMap;

/// Names and links shared by all the objects of the file.
#[derive(Default)]
pub struct Ctx {
    pub layers: HashMap<String, u64>,
    pub ltypes: HashMap<String, u64>,
    pub styles: HashMap<String, u64>,
    pub dimstyles: HashMap<String, u64>,
    pub blocks: HashMap<String, u64>,
    pub ltype_bylayer: u64,
    pub ltype_byblock: u64,
    pub ltype_continuous: u64,
    /// Block records of the model space and of the active paper space.
    pub model: u64,
    pub paper: u64,
    /// Previous and next entity of every entity of a block.
    pub links: HashMap<u64, (u64, u64)>,
    /// Handles of the groups and of the associations of the dimensions.
    pub groups: std::collections::HashSet<u64>,
    /// Class number of the class-based types (LAYOUT, WIPEOUT...).
    pub classes: HashMap<String, u16>,
    /// Plot style placeholder (code 390 of the layers).
    pub placeholder: u64,
    /// Registered applications (extended data).
    pub appids: HashMap<String, u64>,
    /// Vertices of the polylines, by handle.
    pub vertices: draftwork_dxf::PolyVertices,
    /// R2007+: the "Global" material of the layers.
    pub material_global: u64,
}

impl Ctx {
    fn name(map: &HashMap<String, u64>, name: &str) -> u64 {
        map.get(&name.to_uppercase()).copied().unwrap_or(0)
    }
    pub fn layer(&self, name: &str) -> u64 {
        Self::name(&self.layers, if name.is_empty() { "0" } else { name })
    }
    pub fn ltype(&self, name: &str) -> u64 {
        Self::name(&self.ltypes, name)
    }
    pub fn style(&self, name: &str) -> u64 {
        let h = Self::name(&self.styles, name);
        if h != 0 { h } else { Self::name(&self.styles, "Standard") }
    }
    pub fn dimstyle(&self, name: &str) -> u64 {
        let h = Self::name(&self.dimstyles, name);
        if h != 0 { h } else { self.dimstyles.values().copied().min().unwrap_or(0) }
    }
    pub fn block(&self, name: &str) -> u64 {
        Self::name(&self.blocks, name)
    }
}

/// An object being encoded: data stream and handle stream (R2000: both in the same
/// bit stream, the handles after the data).
pub struct Obj {
    pub d: BitW,
    pub h: BitW,
    size_pos: usize,
}

/// Starts an object of DWG type `typ` with handle `handle` (no extended data).
pub fn start(typ: u16, handle: u64) -> Obj {
    start_eed(typ, handle, &[])
}

/// Starts an object with its extended data: (application handle, data bytes).
pub fn start_eed(typ: u16, handle: u64, eed: &[(u64, Vec<u8>)]) -> Obj {
    let mut d = BitW::with_strings();
    d.ot(typ);
    let size_pos = d.pos;
    if !r2010() {
        d.rl(0); // size in bits, patched by `finish` (R2010+: the handle stream size)
    }
    d.h(0, handle);
    super::keep::set_current(handle);
    for (app, data) in eed.iter().chain(&super::keep::eed(handle, eed)) {
        d.bs(data.len() as i16);
        d.h(5, *app);
        d.bytes(data);
    }
    d.bs(0); // end of the extended data
    Obj { d, h: BitW::new(), size_pos }
}

/// Extended data of a DXF record (groups from 1001 on) in DWG form (ODA 2.14):
/// one byte group code - 1000, then the value. Applications that are not
/// registered and groups without a DWG form are left out.
pub fn eed(r: &Rec, ctx: &Ctx) -> Vec<(u64, Vec<u8>)> {
    let mut out: Vec<(u64, Vec<u8>)> = vec![];
    let Some(start) = r.pairs.iter().position(|(c, _)| *c == 1001) else {
        return out;
    };
    let p = &r.pairs[start..];
    let num = |i: usize| p.get(i).and_then(|(_, v)| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
    let mut cur: Option<&mut Vec<u8>> = None;
    let mut i = 0;
    while i < p.len() {
        let (code, v) = (&p[i].0, &p[i].1);
        if *code == 1001 {
            cur = None;
            if let Some(h) = ctx.appids.get(&v.to_uppercase()) {
                out.push((*h, vec![]));
                cur = out.last_mut().map(|x| &mut x.1);
            }
            i += 1;
            continue;
        }
        let Some(buf) = cur.as_deref_mut() else {
            i += 1;
            continue;
        };
        match code {
            1000 if r2007() => {
                // R2007+: length in characters, then UTF-16.
                let units: Vec<u16> = super::bitw::unescape_unicode(v).encode_utf16().take(255).collect();
                buf.push(0);
                buf.extend_from_slice(&(units.len() as u16).to_le_bytes());
                for u in units {
                    buf.extend_from_slice(&u.to_le_bytes());
                }
            }
            1000 => {
                let mut s = super::bitw::encode_ansi(v);
                s.truncate(255);
                buf.push(0);
                buf.push(s.len() as u8);
                buf.extend_from_slice(&30u16.to_be_bytes()); // code page, big-endian
                buf.extend_from_slice(&s);
            }
            1002 => {
                buf.push(2);
                buf.push(if v.trim() == "}" { 1 } else { 0 });
            }
            1003 => {
                buf.push(3);
                buf.extend_from_slice(&ctx.layer(v).to_be_bytes());
            }
            1004 => {
                let bytes: Vec<u8> = (0..v.trim().len() / 2).filter_map(|k| u8::from_str_radix(&v.trim()[2 * k..2 * k + 2], 16).ok()).collect();
                buf.push(4);
                buf.push(bytes.len().min(255) as u8);
                buf.extend_from_slice(&bytes[..bytes.len().min(255)]);
            }
            1005 => {
                buf.push(5);
                buf.extend_from_slice(&u64::from_str_radix(v.trim(), 16).unwrap_or(0).to_be_bytes());
            }
            1010..=1013 => {
                buf.push((code - 1000) as u8);
                let (mut y, mut z) = (0.0, 0.0);
                let x = num(i);
                if p.get(i + 1).is_some_and(|(c, _)| *c == code + 10) {
                    i += 1;
                    y = num(i);
                }
                if p.get(i + 1).is_some_and(|(c, _)| *c == code + 20) {
                    i += 1;
                    z = num(i);
                }
                for c in [x, y, z] {
                    buf.extend_from_slice(&c.to_le_bytes());
                }
            }
            1040..=1042 => {
                buf.push((code - 1000) as u8);
                buf.extend_from_slice(&num(i).to_le_bytes());
            }
            1070 => {
                buf.push(70);
                buf.extend_from_slice(&(num(i) as i16).to_le_bytes());
            }
            1071 => {
                buf.push(71);
                buf.extend_from_slice(&(num(i) as i32).to_le_bytes());
            }
            _ => {}
        }
        i += 1;
    }
    out.retain(|(_, d)| !d.is_empty() && d.len() < 32767);
    out
}

/// Writes `v` as a raw long at bit position `pos`.
fn patch_rl(w: &mut BitW, pos: usize, v: u32) {
    let bytes = v.to_le_bytes();
    for (k, byte) in bytes.iter().enumerate() {
        for i in 0..8 {
            let bit = (byte >> (7 - i)) & 1 == 1;
            let p = pos + k * 8 + i;
            let mask = 0x80 >> (p % 8);
            if bit {
                w.buf[p / 8] |= mask;
            } else {
                w.buf[p / 8] &= !mask;
            }
        }
    }
}

/// Completes an object: string stream (R2007+), size of the data in bits, handles,
/// size (MS), handle stream size (R2010+) and CRC.
pub fn finish(mut o: Obj) -> Vec<u8> {
    o.d.close_strings();
    finish_raw(o.d, &o.h, o.size_pos)
}

/// Ends an object whose strings are already in its data.
pub fn finish_raw(mut d: BitW, h: &BitW, size_pos: usize) -> Vec<u8> {
    let endbit = d.pos;
    if !r2010() {
        patch_rl(&mut d, size_pos, endbit as u32);
    }
    d.append(h);
    d.align();
    let mut out = BitW::new();
    out.ms(d.buf.len() as u32);
    if r2010() {
        out.umc((d.buf.len() * 8 - endbit) as u64);
    }
    out.bytes(&d.buf);
    let crc = crc8(0xC0C1, &out.buf);
    out.rs(crc);
    out.buf
}

/// Common part of non-entity objects: reactors and owner.
pub fn object_common(o: &mut Obj, owner: u64, reactors: &[u64]) {
    let xdic = super::keep::dictionary();
    let mut all = reactors.to_vec();
    all.extend(super::keep::reactors());
    let reactors = all;
    o.d.bl(reactors.len() as i32);
    if r2004() {
        o.d.b(xdic == 0); // no extension dictionary
    }
    if r2013() {
        o.d.b(false); // no binary data storage
    }
    o.h.h(4, owner);
    for r in reactors {
        o.h.h(4, r);
    }
    if !r2004() || xdic != 0 {
        o.h.h(3, xdic);
    }
}

/// Extension dictionary of a DXF object (0 = none).
fn extension_dictionary(r: &Rec) -> u64 {
    let mut inside = false;
    for (c, v) in &r.pairs {
        match *c {
            102 => inside = v.starts_with("{ACAD_XDICTIONARY"),
            360 if inside => return u64::from_str_radix(v.trim(), 16).unwrap_or(0),
            _ => {}
        }
    }
    0
}

/// Reactors of a DXF object (`{ACAD_REACTORS` group).
pub fn reactors(r: &Rec) -> Vec<u64> {
    let mut out = vec![];
    let mut inside = false;
    for (c, v) in &r.pairs {
        match *c {
            102 => inside = v.starts_with("{ACAD_REACTORS"),
            330 if inside => out.push(u64::from_str_radix(v.trim(), 16).unwrap_or(0)),
            _ => {}
        }
    }
    out
}

/// Common table entry fields (name, flags) and handles (owner, xref).
pub fn table_entry(o: &mut Obj, r: &Rec) {
    table_entry_named(o, r, &r.s(2));
}

/// [`table_entry`] with the name to store.
pub fn table_entry_named(o: &mut Obj, r: &Rec, name: &str) {
    object_common(o, r.owner(), &[]);
    o.d.t(name);
    if r2007() {
        o.d.bs(0); // xref flags
    } else {
        o.d.b(true); // referenced (AutoCAD sets it on every entry it writes)
        o.d.bs(0); // xref index + 1
        o.d.b(r.i(70, 0) & 16 != 0);
    }
    o.h.h(5, 0); // xref block
}

/// Lineweight (DXF hundredths of mm) → DWG lineweight index.
pub fn lw_index(lw: i64) -> u8 {
    const LW: [i64; 24] = [0, 5, 9, 13, 15, 18, 20, 25, 30, 35, 40, 50, 53, 60, 70, 80, 90, 100, 106, 120, 140, 158, 200, 211];
    match lw {
        -1 => 29,
        -2 => 30,
        -3 => 31,
        v => LW.iter().position(|x| *x == v).map(|i| i as u8).unwrap_or(29),
    }
}

/// Common entity data and handles. `owner` is the block record the entity belongs to.
pub fn entity_common(o: &mut Obj, r: &Rec, ctx: &Ctx) {
    let owner = r.owner();
    let entmode: u8 = if owner == ctx.model && owner != 0 {
        2
    } else if owner == ctx.paper && owner != 0 {
        1
    } else {
        0
    };
    o.d.b(false); // no graphic
    o.d.bb(entmode);
    let mut groups: Vec<u64> = reactors(r).into_iter().filter(|h| ctx.groups.contains(h)).collect();
    groups.extend(super::keep::reactors());
    let xdic = match extension_dictionary(r) {
        0 => super::keep::dictionary(),
        own => own,
    };
    o.d.bl(groups.len() as i32); // reactors
    if r2004() {
        o.d.b(xdic == 0); // no extension dictionary
        if r2013() {
            o.d.b(false); // no binary data storage
        }
        o.d.enc(r.i(62, 256) as i16, r.has(420).then(|| r.i(420, 0) as u32));
    } else {
        o.d.b(false); // explicit previous / next links
        o.d.cmc(r.i(62, 256) as i16);
    }
    o.d.bd(r.f(48, 1.0));
    let lt = r.s(6);
    let lt_flag: u8 = if lt.is_empty() || lt.eq_ignore_ascii_case("ByLayer") {
        0
    } else if lt.eq_ignore_ascii_case("ByBlock") {
        1
    } else if lt.eq_ignore_ascii_case("Continuous") {
        2
    } else if ctx.ltype(&lt) != 0 {
        3
    } else {
        0
    };
    o.d.bb(lt_flag);
    o.d.bb(0); // plot style by layer
    if r2007() {
        o.d.bb(0); // material by layer
        o.d.rc(0); // shadows: casts and receives
    }
    if r2010() {
        for _ in 0..3 {
            o.d.b(false); // no full / face / edge visual style
        }
    }
    o.d.bs(r.i(60, 0) as i16);
    o.d.rc(lw_index(r.i(370, -1)));
    if entmode == 0 {
        o.h.h(4, owner);
    }
    for g in groups {
        o.h.h(4, g);
    }
    if !r2004() || xdic != 0 {
        o.h.h(3, xdic);
    }
    if !r2004() {
        let (prev, next) = ctx.links.get(&r.handle()).copied().unwrap_or((0, 0));
        o.h.h(4, prev);
        o.h.h(4, next);
    }
    o.h.h(5, ctx.layer(&r.s(8)));
    if lt_flag == 3 {
        o.h.h(5, ctx.ltype(&lt));
    }
}

fn ext(r: &Rec) -> [f64; 3] {
    if r.has(210) || r.has(220) || r.has(230) { r.pt_or(210, [0.0, 0.0, 1.0]) } else { [0.0, 0.0, 1.0] }
}

/// Text data (TEXT, ATTRIB, ATTDEF); `vcode` is the vertical alignment code.
fn text_data(o: &mut Obj, r: &Rec, vcode: i32) {
    let ins = r.pt(10);
    let align = r.has(11).then(|| r.pt(11));
    let oblique = r.f(51, 0.0).to_radians();
    let rot = r.f(50, 0.0).to_radians();
    let width = r.f(41, 1.0);
    let generation = r.i(71, 0);
    let ha = r.i(72, 0);
    let va = r.i(vcode, 0);
    let mut df: u8 = 0;
    if ins[2] == 0.0 {
        df |= 1;
    }
    if align.is_none() {
        df |= 2;
    }
    if oblique == 0.0 {
        df |= 4;
    }
    if rot == 0.0 {
        df |= 8;
    }
    if width == 1.0 {
        df |= 0x10;
    }
    if generation == 0 {
        df |= 0x20;
    }
    if ha == 0 {
        df |= 0x40;
    }
    if va == 0 {
        df |= 0x80;
    }
    o.d.rc(df);
    if df & 1 == 0 {
        o.d.rd(ins[2]);
    }
    o.d.rd2(ins[0], ins[1]);
    if let Some(a) = align {
        o.d.dd(a[0], ins[0]);
        o.d.dd(a[1], ins[1]);
    }
    o.d.be(ext(r));
    o.d.bt(r.f(39, 0.0));
    if df & 4 == 0 {
        o.d.rd(oblique);
    }
    if df & 8 == 0 {
        o.d.rd(rot);
    }
    o.d.rd(r.f(40, 2.5));
    if df & 0x10 == 0 {
        o.d.rd(width);
    }
    o.d.t(&r.s(1));
    if df & 0x20 == 0 {
        o.d.bs(generation as i16);
    }
    if df & 0x40 == 0 {
        o.d.bs(ha as i16);
    }
    if df & 0x80 == 0 {
        o.d.bs(va as i16);
    }
}

/// Encodes an entity record; `None` for types without an encoder.
/// The attributes of the inserts that have some, and their SEQEND.
pub type Attribs = HashMap<u64, (Vec<u64>, u64)>;

pub fn entity(r: &Rec, ctx: &Ctx, attribs: &Attribs) -> Option<Vec<u8>> {
    let extended = eed(r, ctx);
    let r = &r.without_xdata();
    let handle = r.handle();
    let typ: u16 = match r.kind.as_str() {
        "TEXT" => 1,
        "ATTRIB" => 2,
        "ATTDEF" => 3,
        "BLOCK" => 4,
        "ENDBLK" => 5,
        "SEQEND" => 6,
        "INSERT" => {
            if r.i(70, 1) > 1 || r.i(71, 1) > 1 {
                8
            } else {
                7
            }
        }
        "ARC" => 17,
        "CIRCLE" => 18,
        "LINE" => 19,
        "DIMENSION" => match r.i(70, 0) & 7 {
            0 => 21,
            1 => 22,
            2 => 24,
            3 => 26,
            4 => 25,
            5 => 23,
            _ => 20,
        },
        "POINT" => 27,
        "SOLID" => 31,
        "VIEWPORT" => 34,
        "ELLIPSE" => 35,
        "SPLINE" => 36,
        "RAY" => 40,
        "XLINE" => 41,
        "MTEXT" => 44,
        "LEADER" => 45,
        "LWPOLYLINE" => 77,
        // 2D polylines (fitted and splined ones) and their vertices.
        "POLYLINE" => 15,
        "VERTEX" => 10,
        "HATCH" => 78,
        "WIPEOUT" | "IMAGE" | "ARC_DIMENSION" | "LARGE_RADIAL_DIMENSION" => *ctx.classes.get(r.kind.as_str())?,
        "TOLERANCE" => 46,
        "MULTILEADER" => *ctx.classes.get("MULTILEADER")?,
        "MLINE" => 47,
        _ => return None,
    };
    let mut o = start_eed(typ, handle, &extended);
    entity_common(&mut o, r, ctx);
    if r.kind == "MULTILEADER" {
        mleader(&mut o, r);
        return Some(finish(o));
    }
    match r.kind.as_str() {
        "TEXT" => {
            text_data(&mut o, r, 73);
            o.h.h(5, ctx.style(&r.s(7)));
        }
        "ATTRIB" | "ATTDEF" => {
            text_data(&mut o, r, 74);
            if r2010() {
                o.d.rc(0); // class version
            }
            if r2018() {
                o.d.rc(1); // single line
            }
            o.d.t(&r.s(2));
            o.d.bs(r.i(73, 0) as i16);
            o.d.rc(r.i(70, 0) as u8);
            if r2007() {
                o.d.b(false); // lock position
            }
            if r.kind == "ATTDEF" {
                if r2010() {
                    o.d.rc(0); // class version
                }
                o.d.t(&r.s(3));
            }
            o.h.h(5, ctx.style(&r.s(7)));
        }
        "BLOCK" => o.d.t(&r.s(2)),
        "ENDBLK" | "SEQEND" => {}
        "INSERT" => {
            o.d.bd3(r.pt(10));
            let (sx, sy, sz) = (r.f(41, 1.0), r.f(42, 1.0), r.f(43, 1.0));
            if sx == 1.0 && sy == 1.0 && sz == 1.0 {
                o.d.bb(3);
            } else {
                o.d.bb(0);
                o.d.rd(sx);
                o.d.dd(sy, sx);
                o.d.dd(sz, sx);
            }
            o.d.bd(r.f(50, 0.0).to_radians());
            o.d.bd3(ext(r));
            let att = attribs.get(&handle);
            o.d.b(att.is_some());
            if let Some((list, _)) = att.filter(|_| r2004()) {
                o.d.bl(list.len() as i32);
            }
            if typ == 8 {
                o.d.bs(r.i(70, 1) as i16);
                o.d.bs(r.i(71, 1) as i16);
                o.d.bd(r.f(44, 0.0));
                o.d.bd(r.f(45, 0.0));
            }
            o.h.h(5, ctx.block(&r.s(2)));
            if let Some((list, seqend)) = att {
                if r2004() {
                    for a in list {
                        o.h.h(3, *a);
                    }
                } else {
                    o.h.h(4, list.first().copied().unwrap_or(0));
                    o.h.h(4, list.last().copied().unwrap_or(0));
                }
                o.h.h(3, *seqend);
            }
        }
        "POLYLINE" => {
            o.d.bs(r.i(70, 0) as i16);
            o.d.bs(r.i(75, 0) as i16);
            o.d.bd(r.f(40, 0.0));
            o.d.bd(r.f(41, 0.0));
            o.d.bt(r.f(39, 0.0));
            o.d.bd(r.pt(10)[2]);
            o.d.be(ext(r));
            let verts = attribs.get(&handle);
            if r2004() {
                o.d.bl(verts.map_or(0, |(l, _)| l.len()) as i32);
            }
            if let Some((list, seqend)) = verts {
                if r2004() {
                    for v in list {
                        o.h.h(3, *v);
                    }
                } else {
                    o.h.h(4, list.first().copied().unwrap_or(0));
                    o.h.h(4, list.last().copied().unwrap_or(0));
                }
                o.h.h(3, *seqend);
            }
        }
        "VERTEX" => {
            o.d.rc(r.i(70, 0) as u8);
            o.d.bd3(r.pt(10));
            o.d.bd(r.f(40, 0.0));
            o.d.bd(r.f(41, 0.0));
            o.d.bd(r.f(42, 0.0));
            if r2010() {
                o.d.bl(0); // vertex id
            }
            o.d.bd(r.f(50, 0.0)); // tangent direction
        }
        "ARC" | "CIRCLE" => {
            o.d.bd3(r.pt(10));
            o.d.bd(r.f(40, 0.0));
            o.d.bt(r.f(39, 0.0));
            o.d.be(ext(r));
            if r.kind == "ARC" {
                o.d.bd(r.f(50, 0.0).to_radians());
                o.d.bd(r.f(51, 0.0).to_radians());
            }
        }
        "LINE" => {
            let (a, b) = (r.pt(10), r.pt(11));
            let zz = a[2] == 0.0 && b[2] == 0.0;
            o.d.b(zz);
            o.d.rd(a[0]);
            o.d.dd(b[0], a[0]);
            o.d.rd(a[1]);
            o.d.dd(b[1], a[1]);
            if !zz {
                o.d.rd(a[2]);
                o.d.dd(b[2], a[2]);
            }
            o.d.bt(r.f(39, 0.0));
            o.d.be(ext(r));
        }
        "POINT" => {
            o.d.bd3(r.pt(10));
            o.d.bt(r.f(39, 0.0));
            o.d.be(ext(r));
            o.d.bd(r.f(50, 0.0).to_radians());
        }
        "SOLID" => {
            o.d.bt(r.f(39, 0.0));
            o.d.bd(r.f(30, 0.0));
            for code in [10, 11, 12, 13] {
                let p = if code == 13 && !r.has(13) { r.pt(12) } else { r.pt(code) };
                o.d.rd2(p[0], p[1]);
            }
            o.d.be(ext(r));
        }
        "ELLIPSE" => {
            o.d.bd3(r.pt(10));
            o.d.bd3(r.pt(11));
            o.d.bd3(ext(r));
            o.d.bd(r.f(40, 1.0));
            o.d.bd(r.f(41, 0.0));
            o.d.bd(r.f(42, std::f64::consts::TAU));
        }
        "RAY" | "XLINE" => {
            o.d.bd3(r.pt(10));
            o.d.bd3(r.pt(11));
        }
        "SPLINE" => spline(&mut o, r),
        "MTEXT" => {
            o.d.bd3(r.pt(10));
            o.d.bd3(ext(r));
            o.d.bd3(r.pt_or(11, [1.0, 0.0, 0.0]));
            o.d.bd(r.f(41, 0.0));
            if r2007() {
                o.d.bd(r.f(46, 0.0)); // defined height
            }
            o.d.bd(r.f(40, 2.5));
            o.d.bs(r.i(71, 1) as i16);
            o.d.bs(r.i(72, 1) as i16);
            o.d.bd(r.f(42, 0.0));
            o.d.bd(r.f(43, 0.0));
            let mut text: String = r.all(3).collect();
            text.push_str(&r.s(1));
            o.d.t(&text);
            o.d.bs(r.i(73, 1) as i16);
            o.d.bd(r.f(44, 1.0));
            o.d.b(false);
            if r2004() {
                let fill = r.i(90, 0);
                o.d.bl(fill as i32);
                if fill & 1 != 0 {
                    o.d.bd(r.f(45, 1.5));
                    match r.has(421).then(|| r.i(421, 0) as u32) {
                        Some(rgb) => o.d.cmc_rgb(rgb),
                        None => o.d.cmc(r.i(63, 256) as i16),
                    }
                    o.d.bl(0); // opaque
                }
            }
            if r2018() {
                // Not annotative, then the text's own context data as AutoCAD 2018
                // writes it: version 4, default, direction, insertion point, size,
                // extents (the other order), no columns.
                o.d.b(true);
                o.d.bs(4);
                o.d.b(true);
                o.d.bl(1);
                o.d.bd3(r.pt_or(11, [1.0, 0.0, 0.0]));
                o.d.bd3(r.pt(10));
                o.d.bd(r.f(41, 0.0));
                o.d.bd(r.f(46, 0.0));
                o.d.bd(r.f(43, 0.0));
                o.d.bd(r.f(42, 0.0));
                o.d.bs(0);
            }
            o.h.h(5, ctx.style(&r.s(7)));
            if r2018() {
                o.h.h(5, 0); // application of the annotation context
            }
        }
        "LWPOLYLINE" => lwpolyline(&mut o, r, ctx),
        "HATCH" => hatch(&mut o, r),
        "DIMENSION" => dimension(&mut o, r, typ, ctx),
        "ARC_DIMENSION" => dimension(&mut o, r, 0, ctx),
        "LARGE_RADIAL_DIMENSION" => dimension(&mut o, r, 1, ctx),
        "LEADER" => leader(&mut o, r, ctx),
        "VIEWPORT" => viewport(&mut o, r),
        // Image entities: their image definition and its reactor after the common
        // entity handles (null for a wipeout, which has no image).
        "MLINE" => {
            mline(&mut o, r);
            o.h.h(5, r.h(340));
        }
        "TOLERANCE" => {
            o.d.bd3(r.pt(10));
            o.d.bd3(r.pt(11));
            o.d.bd3([0.0, 0.0, 1.0]);
            // DXF caret notation back to the characters.
            let raw = r.s(1);
            let mut text = String::new();
            let mut it = raw.chars().peekable();
            while let Some(c) = it.next() {
                match (c, it.peek()) {
                    ('^', Some(' ')) => {
                        it.next();
                        text.push('^');
                    }
                    ('^', Some(&n)) if n.is_ascii_uppercase() || n == '@' => {
                        it.next();
                        text.push(((n as u8) - b'@') as char);
                    }
                    _ => text.push(c),
                }
            }
            o.d.t(&text);
            o.h.h(5, ctx.dimstyle(&r.s(3)));
        }
        "WIPEOUT" | "IMAGE" => {
            wipeout(&mut o, r);
            o.h.h(5, r.h(340));
            o.h.h(3, r.h(360));
        }
        _ => {}
    }
    Some(finish(o))
}

fn spline(o: &mut Obj, r: &Rec) {
    let flags = r.i(70, 0);
    let knots: Vec<f64> = r.all(40).filter_map(|v| v.parse().ok()).collect();
    let weights: Vec<f64> = r.all(41).filter_map(|v| v.parse().ok()).collect();
    let ctrl = points(r, 10);
    let fit = points(r, 11);
    let scenario = if ctrl.is_empty() && !fit.is_empty() { 2 } else { 1 };
    o.d.bl(scenario);
    if r2013() {
        // Spline flags (method: fit points or control points), knot parameterization.
        if scenario == 2 {
            o.d.bl(1);
            o.d.bl(0);
        } else {
            o.d.bl(0);
            o.d.bl(15);
        }
    }
    o.d.bl(r.i(71, 3) as i32);
    if scenario == 2 {
        o.d.bd(r.f(44, 0.0));
        o.d.bd3(r.pt(12));
        o.d.bd3(r.pt(13));
        o.d.bl(fit.len() as i32);
        for p in &fit {
            o.d.bd3(*p);
        }
        return;
    }
    let rational = !weights.is_empty();
    o.d.b(rational);
    o.d.b(flags & 1 != 0);
    o.d.b(flags & 2 != 0);
    o.d.bd(r.f(42, 1e-10));
    o.d.bd(r.f(43, 1e-10));
    o.d.bl(knots.len() as i32);
    o.d.bl(ctrl.len() as i32);
    o.d.b(rational);
    for k in &knots {
        o.d.bd(*k);
    }
    for (i, p) in ctrl.iter().enumerate() {
        o.d.bd3(*p);
        if rational {
            o.d.bd(weights.get(i).copied().unwrap_or(1.0));
        }
    }
}

/// Points of codes x / x+10 / x+20 in order.
fn points(r: &Rec, x: i32) -> Vec<[f64; 3]> {
    let mut out: Vec<[f64; 3]> = vec![];
    for (c, v) in &r.pairs {
        let f = v.parse().unwrap_or(0.0);
        if *c == x {
            out.push([f, 0.0, 0.0]);
        } else if *c == x + 10 {
            if let Some(p) = out.last_mut() {
                p[1] = f;
            }
        } else if *c == x + 20
            && let Some(p) = out.last_mut()
        {
            p[2] = f;
        }
    }
    out
}

fn lwpolyline(o: &mut Obj, r: &Rec, ctx: &Ctx) {
    // Vertices with their widths and bulges, in order.
    let mut verts: Vec<([f64; 2], f64, f64, f64)> = vec![];
    let apart = ctx.vertices.get(&r.handle());
    let cw = r.f(43, 0.0);
    if let Some(list) = apart {
        // With a constant width the vertices have none of their own.
        let own = !r.has(43);
        verts = list.iter().map(|v| ([v.pos.x, v.pos.y], if own { v.start_width } else { 0.0 }, if own { v.end_width } else { 0.0 }, v.bulge)).collect();
    }
    for (c, v) in r.pairs.iter().filter(|_| apart.is_none()) {
        let f = v.parse().unwrap_or(0.0);
        match *c {
            10 => verts.push(([f, 0.0], 0.0, 0.0, 0.0)),
            20 => {
                if let Some(x) = verts.last_mut() {
                    x.0[1] = f;
                }
            }
            40 => {
                if let Some(x) = verts.last_mut() {
                    x.1 = f;
                }
            }
            41 => {
                if let Some(x) = verts.last_mut() {
                    x.2 = f;
                }
            }
            42 => {
                if let Some(x) = verts.last_mut() {
                    x.3 = f;
                }
            }
            _ => {}
        }
    }
    let elev = r.f(38, 0.0);
    let thick = r.f(39, 0.0);
    let e = ext(r);
    let bulges = verts.iter().any(|v| v.3 != 0.0);
    let widths = verts.iter().any(|v| v.1 != 0.0 || v.2 != 0.0);
    let mut flag: i16 = 0;
    if e != [0.0, 0.0, 1.0] {
        flag |= 1;
    }
    if thick != 0.0 {
        flag |= 2;
    }
    if cw != 0.0 {
        flag |= 4;
    }
    if elev != 0.0 {
        flag |= 8;
    }
    if bulges {
        flag |= 16;
    }
    if widths {
        flag |= 32;
    }
    if r.i(70, 0) & 128 != 0 {
        flag |= 256;
    }
    if r.i(70, 0) & 1 != 0 {
        flag |= 512;
    }
    o.d.bs(flag);
    if flag & 4 != 0 {
        o.d.bd(cw);
    }
    if flag & 8 != 0 {
        o.d.bd(elev);
    }
    if flag & 2 != 0 {
        o.d.bd(thick);
    }
    if flag & 1 != 0 {
        o.d.bd3(e);
    }
    o.d.bl(verts.len() as i32);
    if bulges {
        o.d.bl(verts.len() as i32);
    }
    if widths {
        o.d.bl(verts.len() as i32);
    }
    let mut prev: Option<[f64; 2]> = None;
    for v in &verts {
        match prev {
            None => o.d.rd2(v.0[0], v.0[1]),
            Some(p) => {
                o.d.dd(v.0[0], p[0]);
                o.d.dd(v.0[1], p[1]);
            }
        }
        prev = Some(v.0);
    }
    if bulges {
        for v in &verts {
            o.d.bd(v.3);
        }
    }
    if widths {
        for v in &verts {
            o.d.bd(v.1);
            o.d.bd(v.2);
        }
    }
}

fn hatch(o: &mut Obj, r: &Rec) {
    let p = &r.pairs;
    let num = |v: &str| v.parse::<f64>().unwrap_or(0.0);
    let solid = r.i(70, 0) == 1;
    if r2004() {
        // The gradient: flag, reserved, angle, shift, single colour, tint, colours, name.
        let on = r.i(450, 0) == 1;
        o.d.bl(on as i32);
        o.d.bl(0);
        o.d.bd(if on { r.f(460, 0.0) } else { 0.0 });
        o.d.bd(if on { r.f(461, 0.0) } else { 0.0 });
        o.d.bl(if on { r.i(452, 0) as i32 } else { 0 });
        o.d.bd(if on { r.f(462, 0.0) } else { 0.0 });
        let colors: Vec<i64> = if on { p.iter().filter(|(c, _)| *c == 421).map(|(_, v)| v.trim().parse().unwrap_or(0)).collect() } else { vec![] };
        o.d.bl(colors.len() as i32);
        for (i, c) in colors.iter().enumerate() {
            o.d.bd(i as f64);
            o.d.bs(0);
            o.d.bl((0xC200_0000u32 | (*c as u32 & 0xFF_FFFF)) as i32);
            o.d.rc(0);
        }
        o.d.t(if on { r.s(470) } else { String::new() }.as_str());
    }
    o.d.bd(r.f(30, 0.0));
    o.d.bd3(ext(r));
    o.d.t(&r.s(2));
    o.d.b(solid);
    o.d.b(r.i(71, 0) != 0);
    // Loops: from code 91 to the code 75 that follows them.
    /// Flags, closed, has bulges, vertices with their bulge.
    type Loop = (i64, bool, bool, Vec<([f64; 2], f64)>);
    let start = p.iter().position(|(c, _)| *c == 91).map(|i| i + 1).unwrap_or(p.len());
    let mut i = start;
    let mut loops: Vec<Loop> = vec![];
    while i < p.len() && p[i].0 != 75 {
        if p[i].0 == 92 {
            let flags = num(&p[i].1) as i64;
            let mut has_bulge = false;
            let mut closed = true;
            let mut verts: Vec<([f64; 2], f64)> = vec![];
            i += 1;
            while i < p.len() && !matches!(p[i].0, 92 | 75) {
                match p[i].0 {
                    72 => has_bulge = num(&p[i].1) != 0.0,
                    73 => closed = num(&p[i].1) != 0.0,
                    10 => verts.push(([num(&p[i].1), 0.0], 0.0)),
                    20 => {
                        if let Some(v) = verts.last_mut() {
                            v.0[1] = num(&p[i].1);
                        }
                    }
                    42 => {
                        if let Some(v) = verts.last_mut() {
                            v.1 = num(&p[i].1);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            loops.push((flags | 2, has_bulge, closed, verts));
        } else {
            i += 1;
        }
    }
    o.d.bl(loops.len() as i32);
    for (flags, has_bulge, closed, verts) in &loops {
        o.d.bl(*flags as i32);
        o.d.b(*has_bulge);
        o.d.b(*closed);
        o.d.bl(verts.len() as i32);
        for (pt, bulge) in verts {
            o.d.rd2(pt[0], pt[1]);
            if *has_bulge {
                o.d.bd(*bulge);
            }
        }
        o.d.bl(0); // boundary objects
    }
    let tail = Rec { kind: String::new(), pairs: p[i.min(p.len())..].to_vec() };
    o.d.bs(tail.i(75, 0) as i16);
    o.d.bs(tail.i(76, 1) as i16);
    if !solid {
        o.d.bd(tail.f(52, 0.0).to_radians());
        o.d.bd(tail.f(41, 1.0));
        o.d.b(tail.i(77, 0) != 0);
        let lines_at = tail.pairs.iter().position(|(c, _)| *c == 78).map(|i| i + 1).unwrap_or(tail.pairs.len());
        let mut lines: Vec<(f64, [f64; 4], Vec<f64>)> = vec![];
        for (c, v) in &tail.pairs[lines_at..] {
            let f = num(v);
            match *c {
                53 => lines.push((f.to_radians(), [0.0; 4], vec![])),
                43..=46 => {
                    if let Some(l) = lines.last_mut() {
                        l.1[(*c - 43) as usize] = f;
                    }
                }
                49 => {
                    if let Some(l) = lines.last_mut() {
                        l.2.push(f);
                    }
                }
                98 => break,
                _ => {}
            }
        }
        o.d.bs(lines.len() as i16);
        for (angle, v, dashes) in &lines {
            o.d.bd(*angle);
            o.d.bd2(v[0], v[1]);
            o.d.bd2(v[2], v[3]);
            o.d.bs(dashes.len() as i16);
            for d in dashes {
                o.d.bd(*d);
            }
        }
    }
    o.d.bl(0); // seed points
}

fn dimension(o: &mut Obj, r: &Rec, typ: u16, ctx: &Ctx) {
    // An arc length dimension uses some codes again after the common ones.
    let all = r;
    let cut = r.pairs.iter().position(|(c, v)| *c == 100 && (v == "AcDbArcDimension" || v == "AcDbRadialDimensionLarge")).unwrap_or(r.pairs.len());
    let head = Rec { kind: r.kind.clone(), pairs: r.pairs[..cut].to_vec() };
    let r = &head;
    let flags70 = r.i(70, 0);
    let mid = r.pt(11);
    if r2010() {
        o.d.rc(0); // class version
    }
    o.d.bd3(ext(r));
    o.d.rd2(mid[0], mid[1]);
    o.d.bd(mid[2]);
    let mut f1: u8 = 0;
    if flags70 & 128 == 0 {
        f1 |= 1;
    }
    if flags70 & 32 != 0 {
        f1 |= 2;
    }
    o.d.rc(f1);
    o.d.t(&r.s(1));
    o.d.bd(r.f(53, 0.0).to_radians());
    o.d.bd(r.f(51, 0.0).to_radians());
    o.d.bd3([1.0, 1.0, 1.0]);
    o.d.bd(0.0);
    o.d.bs(r.i(71, 5) as i16);
    o.d.bs(r.i(72, 1) as i16);
    o.d.bd(r.f(41, 1.0));
    o.d.bd(r.f(42, 0.0));
    if r2007() {
        o.d.b(false); // unknown
        o.d.b(false); // first arrow flipped
        o.d.b(false); // second arrow flipped
    }
    let p12 = r.pt(12);
    o.d.rd2(p12[0], p12[1]);
    match typ {
        20 => {
            o.d.bd3(r.pt(10));
            o.d.bd3(r.pt(13));
            o.d.bd3(r.pt(14));
            o.d.rc(if flags70 & 64 != 0 { 1 } else { 0 });
        }
        21 | 22 => {
            o.d.bd3(r.pt(13));
            o.d.bd3(r.pt(14));
            o.d.bd3(r.pt(10));
            o.d.bd(r.f(52, 0.0).to_radians());
            if typ == 21 {
                o.d.bd(r.f(50, 0.0).to_radians());
            }
        }
        23 => {
            o.d.bd3(r.pt(10));
            o.d.bd3(r.pt(13));
            o.d.bd3(r.pt(14));
            o.d.bd3(r.pt(15));
        }
        24 => {
            let p16 = r.pt(16);
            o.d.rd2(p16[0], p16[1]);
            o.d.bd3(r.pt(13));
            o.d.bd3(r.pt(14));
            o.d.bd3(r.pt(15));
            o.d.bd3(r.pt(10));
        }
        25 => {
            o.d.bd3(r.pt(10));
            o.d.bd3(r.pt(15));
            o.d.bd(r.f(40, 0.0));
        }
        // Arc length: its own codes after the common ones.
        0 => {
            o.d.bd3(r.pt(10));
            let a = all.after("AcDbArcDimension");
            for c in [13, 14, 15] {
                o.d.bd3(a.pt(c));
            }
            o.d.b(a.i(70, 0) != 0);
            o.d.bd(a.f(40, 0.0));
            o.d.bd(a.f(41, 0.0));
            o.d.b(a.i(71, 0) != 0);
            o.d.bd3(a.pt(16));
            o.d.bd3(a.pt(17));
        }
        // Jogged radius: center, chord point, leader length, shown center, jog.
        1 => {
            o.d.bd3(r.pt(10));
            let a = all.after("AcDbRadialDimensionLarge");
            o.d.bd3(a.pt(15));
            o.d.bd(a.f(40, 0.0));
            o.d.bd3(a.pt(13));
            o.d.bd3(a.pt(14));
        }
        _ => {
            o.d.bd3(r.pt(15));
            o.d.bd3(r.pt(10));
            o.d.bd(r.f(40, 0.0));
        }
    }
    o.h.h(5, ctx.dimstyle(&r.s(3)));
    o.h.h(5, ctx.block(&r.s(2)));
}

fn leader(o: &mut Obj, r: &Rec, ctx: &Ctx) {
    let pts = points(r, 10);
    o.d.b(false);
    o.d.bs(r.i(73, 3) as i16); // annotation type
    o.d.bs(r.i(72, 0) as i16); // path type
    o.d.bl(pts.len() as i32);
    for p in &pts {
        o.d.bd3(*p);
    }
    o.d.bd3(pts.first().copied().unwrap_or([0.0; 3])); // origin
    o.d.bd3(ext(r));
    o.d.bd3(r.pt_or(211, [1.0, 0.0, 0.0]));
    o.d.bd3(r.pt(212));
    o.d.bd3(r.pt(213)); // end point projection
    if !r2010() {
        o.d.bd(r.f(40, 0.0)); // box height and width (not in R2010+)
        o.d.bd(r.f(41, 0.0));
    }
    o.d.b(r.i(74, 0) != 0);
    o.d.b(r.i(71, 1) != 0);
    o.d.bs(0);
    o.d.b(false);
    o.d.b(false);
    o.h.h(5, r.h(340));
    o.h.h(5, ctx.dimstyle(&r.s(3)));
}

/// MULTILEADER (see the decoder): leaders, context, data of the entity.
fn mleader(o: &mut Obj, r: &Rec) {
    use draftwork_core::mleader::Part;
    let body = r.after("AcDbMLeader");
    let rec = || Rec::default();
    let (mut ctx, mut ent) = (rec(), rec());
    // Every leader and its lines.
    let mut leaders: Vec<(Rec, Vec<Rec>)> = vec![];
    let mut part = Part::Entity;
    for (c, v) in &body.pairs {
        let next = part.next(*c, v);
        let mark = next != part;
        if mark {
            match (part, next) {
                (Part::Context, Part::Leader) => leaders.push((rec(), vec![])),
                (Part::Leader, Part::Line) => {
                    if let Some(l) = leaders.last_mut() {
                        l.1.push(rec());
                    }
                }
                _ => {}
            }
            part = next;
            continue;
        }
        let target = match part {
            Part::Context => &mut ctx,
            Part::Entity => &mut ent,
            Part::Leader => match leaders.last_mut() {
                Some(l) => &mut l.0,
                None => continue,
            },
            Part::Line => match leaders.last_mut().and_then(|l| l.1.last_mut()) {
                Some(l) => l,
                None => continue,
            },
        };
        target.pairs.push((*c, v.clone()));
    }
    let bylayer = -1073741824i64;
    if r2010() {
        o.d.bs(2);
    }
    o.d.bl(leaders.len() as i32);
    for (l, lines) in &leaders {
        let (last, dogleg) = (l.i(290, 0) != 0, l.i(291, 0) != 0);
        o.d.b(last);
        o.d.b(dogleg);
        if last {
            o.d.bd3(l.pt(10));
        }
        if dogleg {
            o.d.bd3(l.pt(11));
        }
        let (a, b) = (points(l, 12), points(l, 13));
        o.d.bl(a.len().min(b.len()) as i32);
        for (p, q) in a.iter().zip(&b) {
            o.d.bd3(*p);
            o.d.bd3(*q);
        }
        o.d.bl(l.i(90, 0) as i32);
        o.d.bd(l.f(40, 0.0));
        o.d.bl(lines.len() as i32);
        for k in lines {
            let pts = points(k, 10);
            o.d.bl(pts.len() as i32);
            for p in &pts {
                o.d.bd3(*p);
            }
            let (a, b) = (points(k, 11), points(k, 12));
            o.d.bl(a.len().min(b.len()) as i32);
            for (p, q) in a.iter().zip(&b) {
                o.d.bd3(*p);
                o.d.bd3(*q);
            }
            o.d.bl(k.i(91, 0) as i32);
            if r2010() {
                o.d.bs(k.i(170, 1) as i16);
                o.d.cmc_raw(k.i(92, -1056964608));
                o.h.h(5, k.h(340));
                o.d.bl(k.i(171, -2) as i32);
                o.d.bd(k.f(40, 0.0));
                o.h.h(5, k.h(341));
                o.d.bl(k.i(93, 0) as i32);
            }
        }
        if r2010() {
            o.d.bs(l.i(271, 0) as i16);
        }
    }
    o.d.bd(ctx.f(40, 1.0));
    o.d.bd3(ctx.pt(10));
    o.d.bd(ctx.f(41, 2.5));
    o.d.bd(ctx.f(140, 0.0));
    o.d.bd(ctx.f(145, 0.0));
    for code in 174..178 {
        o.d.bs(ctx.i(code, 0) as i16);
    }
    let text = ctx.i(290, 0) != 0;
    o.d.b(text);
    if text {
        o.d.t(&ctx.s(304));
        o.d.bd3(ctx.pt(11));
        o.h.h(5, ctx.h(340));
        o.d.bd3(ctx.pt(12));
        o.d.bd3(ctx.pt_or(13, [1.0, 0.0, 0.0]));
        for (code, default) in [(42, 0.0), (43, 0.0), (44, 0.0), (45, 1.0)] {
            o.d.bd(ctx.f(code, default));
        }
        o.d.bs(ctx.i(170, 1) as i16);
        o.d.cmc_raw(ctx.i(90, bylayer));
        o.d.bs(ctx.i(171, 1) as i16);
        o.d.bs(ctx.i(172, 5) as i16);
        o.d.cmc_raw(ctx.i(91, bylayer));
        o.d.bd(ctx.f(141, 0.0));
        o.d.bl(ctx.i(92, 0) as i32);
        o.d.b(ctx.i(291, 0) != 0);
        o.d.b(ctx.i(292, 0) != 0);
        o.d.bs(ctx.i(173, 0) as i16);
        o.d.b(ctx.i(293, 0) != 0);
        o.d.bd(ctx.f(142, 0.0));
        o.d.bd(ctx.f(143, 0.0));
        o.d.b(ctx.i(294, 0) != 0);
        let heights: Vec<f64> = ctx.all(144).filter_map(|v| v.trim().parse().ok()).collect();
        o.d.bl(heights.len() as i32);
        for h in heights {
            o.d.bd(h);
        }
        o.d.b(ctx.i(295, 0) != 0);
        o.d.b(ctx.i(296, 0) != 0);
    } else {
        let block = ctx.i(296, 0) != 0;
        o.d.b(block);
        if block {
            o.h.h(4, ctx.h(341));
            o.d.bd3(ctx.pt_or(14, [0.0, 0.0, 1.0]));
            o.d.bd3(ctx.pt(15));
            o.d.bd3(ctx.pt_or(16, [1.0, 1.0, 1.0]));
            o.d.bd(ctx.f(46, 0.0));
            o.d.cmc_raw(ctx.i(93, bylayer));
            let m: Vec<f64> = ctx.all(47).filter_map(|v| v.trim().parse().ok()).collect();
            for k in 0..16 {
                o.d.bd(m.get(k).copied().unwrap_or(if k % 5 == 0 { 1.0 } else { 0.0 }));
            }
        }
    }
    o.d.bd3(ctx.pt(110));
    o.d.bd3(ctx.pt_or(111, [1.0, 0.0, 0.0]));
    o.d.bd3(ctx.pt_or(112, [0.0, 1.0, 0.0]));
    o.d.b(ctx.i(297, 0) != 0);
    if r2010() {
        o.d.bs(ctx.i(272, 9) as i16);
        o.d.bs(ctx.i(273, 9) as i16);
    }
    for code in [340, 341, 342, 343, 344] {
        o.h.h(5, ent.h(code));
    }
    o.d.bl(ent.i(90, 0) as i32);
    o.d.bs(ent.i(170, 1) as i16);
    o.d.cmc_raw(ent.i(91, bylayer));
    o.d.bl(ent.i(171, -2) as i32);
    o.d.b(ent.i(290, 1) != 0);
    o.d.b(ent.i(291, 1) != 0);
    o.d.bd(ent.f(41, 0.0));
    o.d.bd(ent.f(42, 0.0));
    o.d.bs(ent.i(172, 2) as i16);
    o.d.bs(ent.i(173, 1) as i16);
    o.d.bs(ent.i(95, 1) as i16);
    o.d.bs(ent.i(174, 1) as i16);
    o.d.bs(ent.i(175, 0) as i16);
    o.d.cmc_raw(ent.i(92, bylayer));
    o.d.b(ent.i(292, 0) != 0);
    o.d.cmc_raw(ent.i(93, bylayer));
    o.d.bd3(ent.pt_or(10, [1.0, 1.0, 1.0]));
    o.d.bd(ent.f(43, 0.0));
    o.d.bs(ent.i(176, 0) as i16);
    o.d.b(ent.i(293, 0) != 0);
    if !r2010() {
        let list: Vec<(i64, u64)> = ent.all(94).filter_map(|v| v.trim().parse().ok()).zip(ent.all(345).map(|v| u64::from_str_radix(v.trim(), 16).unwrap_or(0))).collect();
        o.d.bl(list.len() as i32);
        for (b, h) in list {
            o.d.b(b != 0);
            o.h.h(5, h);
        }
    }
    o.d.bl(0); // no block labels
    o.d.b(ent.i(294, 0) != 0);
    o.d.bs(ent.i(178, 0) as i16);
    o.d.bs(ent.i(179, 1) as i16);
    o.d.bd(ent.f(45, 1.0));
    if r2010() {
        o.d.bs(ent.i(271, 0) as i16);
        o.d.bs(ent.i(272, 9) as i16);
        o.d.bs(ent.i(273, 9) as i16);
    }
    if r2013() {
        o.d.b(ent.i(295, 0) != 0);
    }
}

fn viewport(o: &mut Obj, r: &Rec) {
    o.d.bd3(r.pt(10));
    o.d.bd(r.f(40, 0.0));
    o.d.bd(r.f(41, 0.0));
    o.d.bd3(r.pt(17));
    o.d.bd3(r.pt_or(16, [0.0, 0.0, 1.0]));
    o.d.bd(r.f(51, 0.0).to_radians());
    o.d.bd(r.f(45, 1.0));
    o.d.bd(r.f(42, 50.0));
    o.d.bd(r.f(43, 0.0));
    o.d.bd(r.f(44, 0.0));
    o.d.bd(r.f(50, 0.0).to_radians());
    let vc = r.pt(12);
    o.d.rd2(vc[0], vc[1]);
    let sb = r.pt(13);
    o.d.rd2(sb[0], sb[1]);
    let ss = r.pt_or(14, [10.0, 10.0, 0.0]);
    o.d.rd2(ss[0], ss[1]);
    let gs = r.pt_or(15, [10.0, 10.0, 0.0]);
    o.d.rd2(gs[0], gs[1]);
    o.d.bs(r.i(72, 1000) as i16);
    if r2007() {
        o.d.bs(r.i(61, 5) as i16); // major grid lines
    }
    let frozen: Vec<u64> = r.all(331).filter_map(|v| u64::from_str_radix(v.trim(), 16).ok()).collect();
    o.d.bl(frozen.len() as i32);
    o.d.bl(r.i(90, 32864) as i32);
    o.d.t(&r.s(1));
    o.d.rc(r.i(281, 0) as u8);
    o.d.b(true); // UCS at origin
    o.d.b(r.i(71, 1) != 0);
    o.d.bd3(r.pt(110));
    o.d.bd3(r.pt_or(111, [1.0, 0.0, 0.0]));
    o.d.bd3(r.pt_or(112, [0.0, 1.0, 0.0]));
    o.d.bd(r.f(146, 0.0));
    o.d.bs(r.i(79, 0) as i16);
    if r2004() {
        o.d.bs(0); // shade plot mode
    }
    if r2007() {
        lighting(&mut o.d);
    }
    for l in &frozen {
        o.h.h(5, *l);
    }
    o.h.h(4, r.h(340)); // clipping boundary
    if !r2004() {
        o.h.h(5, 0); // viewport entity header
    }
    o.h.h(5, 0); // named UCS
    o.h.h(5, 0); // base UCS
    if r2007() {
        o.h.h(4, 0); // background
        o.h.h(5, 0); // visual style
        o.h.h(4, 0); // shade plot
        o.h.h(3, 0); // sun
    }
}

/// R2007+ lighting of viewports: default lights, one distant light, brightness,
/// contrast and the ambient colour.
pub fn lighting(d: &mut BitW) {
    d.b(true);
    d.rc(1);
    d.bd(0.0);
    d.bd(0.0);
    // Ambient colour: RGB 51, 51, 51.
    d.bs(0);
    d.bl(0xC233_3333u32 as i32);
    d.rc(0);
}

/// MLINE: the vertices with the parameters of their lines, as in the DXF record.
fn mline(o: &mut Obj, r: &Rec) {
    o.d.bd(r.f(40, 1.0));
    o.d.rc(r.i(70, 0) as u8);
    o.d.bd3(r.pt(10));
    o.d.bd3([0.0, 0.0, 1.0]);
    o.d.bs(r.i(71, 1) as i16);
    let lines = r.i(73, 2);
    o.d.rc(lines as u8);
    o.d.bs(r.i(72, 0) as i16);
    let p = &r.pairs;
    let f = |k: usize| p.get(k).and_then(|(_, v)| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
    let Some(mut k) = p.iter().position(|(c, _)| *c == 11) else { return };
    while k < p.len() && p[k].0 == 11 {
        for j in 0..3 {
            o.d.bd3([f(k + 3 * j), f(k + 3 * j + 1), f(k + 3 * j + 2)]);
        }
        k += 9;
        for _ in 0..lines {
            for (count, value) in [(74, 41), (75, 42)] {
                let mut vals = vec![];
                if p.get(k).is_some_and(|(c, _)| *c == count) {
                    let n: usize = p[k].1.trim().parse().unwrap_or(0);
                    k += 1;
                    for _ in 0..n {
                        if p.get(k).is_some_and(|(c, _)| *c == value) {
                            vals.push(f(k));
                            k += 1;
                        }
                    }
                }
                o.d.bs(vals.len() as i16);
                for v in vals {
                    o.d.bd(v);
                }
            }
        }
    }
}

fn wipeout(o: &mut Obj, r: &Rec) {
    o.d.bl(r.i(90, 0) as i32);
    o.d.bd3(r.pt(10));
    o.d.bd3(r.pt(11));
    o.d.bd3(r.pt(12));
    let s = r.pt(13);
    o.d.rd2(s[0], s[1]);
    o.d.bs(r.i(70, 7) as i16);
    o.d.b(r.i(280, 1) != 0);
    o.d.rc(r.i(281, 50) as u8);
    o.d.rc(r.i(282, 50) as u8);
    o.d.rc(r.i(283, 0) as u8);
    if r2010() {
        o.d.b(r.i(290, 0) != 0); // clip outside
    }
    let mut verts: Vec<[f64; 3]> = points(r, 14);
    let typ = r.i(71, 2);
    // A DWG keeps the clipping polygon open (the DXF repeats the first vertex).
    if typ != 1 && verts.len() > 3 && verts.first() == verts.last() {
        verts.pop();
    }
    o.d.bs(typ as i16);
    if typ != 1 {
        o.d.bl(verts.len() as i32);
    }
    for v in &verts {
        o.d.rd2(v[0], v[1]);
    }
}
