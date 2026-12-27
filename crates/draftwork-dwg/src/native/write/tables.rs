// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Table objects (controls and entries), block headers, dictionaries and layouts of
//! a DWG, R2000 and later (ODA specification, chapter 20.4).

use super::bitw::{r2004, r2007, r2010, r2013, r2018};
use super::dxfin::Rec;
use super::enc::{Ctx, finish, lw_index, object_common, reactors, start, table_entry, table_entry_named};

/// A table control object: its entries and the extra handles of some tables.
pub fn control(typ: u16, handle: u64, entries: &[u64], extra: &[u64]) -> Vec<u8> {
    let mut o = start(typ, handle);
    object_common(&mut o, 0, &[]);
    // The entry count is a bit long in some controls and a bit short in others.
    match typ {
        48 | 50 | 52 | 60 | 66 => o.d.bl(entries.len() as i32),
        _ => o.d.bs(entries.len() as i16),
    }
    if typ == 68 {
        o.d.rc(0); // DIMSTYLE_CONTROL: no additional handles
    }
    for e in entries {
        o.h.h(2, *e);
    }
    for e in extra {
        o.h.h(3, *e);
    }
    finish(o)
}

pub fn layer(r: &Rec, ctx: &Ctx) -> Vec<u8> {
    let mut o = start(51, r.handle());
    table_entry(&mut o, r);
    let f70 = r.i(70, 0);
    let color = r.i(62, 7);
    let mut flags: i16 = 0;
    if f70 & 1 != 0 {
        flags |= 1;
    }
    if color < 0 {
        flags |= 2;
    }
    if f70 & 2 != 0 {
        flags |= 4;
    }
    if f70 & 4 != 0 {
        flags |= 8;
    }
    if r.i(290, 1) != 0 {
        flags |= 16;
    }
    flags |= (lw_index(r.i(370, -3)) as i16) << 5;
    o.d.bs(flags);
    // The true colour from R2004 on (R2000 has the nearest index colour only).
    match r.has(420).then(|| r.i(420, 0) as u32).filter(|_| r2004()) {
        Some(rgb) => o.d.cmc_rgb(rgb),
        None => o.d.cmc(color.unsigned_abs().clamp(1, 255) as i16),
    }
    o.h.h(5, ctx.placeholder);
    if r2007() {
        o.h.h(5, ctx.material_global);
    }
    let lt = ctx.ltype(&r.s(6));
    o.h.h(5, if lt != 0 { lt } else { ctx.ltype_continuous });
    if r2013() {
        o.h.h(5, 0); // unknown
    }
    finish(o)
}

pub fn ltype(r: &Rec) -> Vec<u8> {
    let mut o = start(57, r.handle());
    table_entry(&mut o, r);
    let dashes: Vec<f64> = r.all(49).filter_map(|v| v.parse().ok()).collect();
    o.d.t(&r.s(3));
    o.d.bd(r.f(40, dashes.iter().map(|d| d.abs()).sum()));
    o.d.rc(r.i(72, 65) as u8);
    o.d.rc(dashes.len() as u8);
    for d in &dashes {
        o.d.bd(*d);
        o.d.bs(0);
        o.d.rd(0.0);
        o.d.rd(0.0);
        o.d.bd(1.0);
        o.d.bd(0.0);
        o.d.bs(0);
        o.h.h(5, 0); // shape file of the dash
    }
    if !r2007() {
        o.d.bytes(&[0u8; 256]); // text area of complex linetypes
    }
    finish(o)
}

pub fn style(r: &Rec) -> Vec<u8> {
    let mut o = start(53, r.handle());
    table_entry(&mut o, r);
    let f70 = r.i(70, 0);
    o.d.b(f70 & 1 != 0);
    o.d.b(f70 & 4 != 0);
    o.d.bd(r.f(40, 0.0));
    o.d.bd(r.f(41, 1.0));
    o.d.bd(r.f(50, 0.0).to_radians());
    o.d.rc(r.i(71, 0) as u8);
    o.d.bd(r.f(42, 2.5));
    o.d.t(&r.s(3));
    o.d.t(&r.s(4));
    finish(o)
}

pub fn appid(r: &Rec) -> Vec<u8> {
    let mut o = start(67, r.handle());
    table_entry(&mut o, r);
    o.d.rc(0); // unknown (DXF 71, only with ADE_PROJECTION)
    finish(o)
}

/// The xdata of the dimension variables AutoCAD 2000 and 2004 files keep that way.
const DIMSTYLE_XDATA: [&str; 2] = ["ACAD_DSTYLE_DIMARC_LENGTH_SYMBOL", "ACAD_DSTYLE_DIMJOGGED_JOGANGLE_SYMBOL"];

/// A DIMSTYLE: `full` is the record with its xdata.
pub fn dimstyle(r: &Rec, full: &Rec, ctx: &Ctx) -> Vec<u8> {
    // DIMARCSYM and DIMJOGANG: fields since AutoCAD 2007, xdata before.
    let xdata = |app: &str, code: i32, nth: usize| -> Option<String> {
        let at = full.pairs.iter().position(|(c, v)| *c == 1001 && v.eq_ignore_ascii_case(app))?;
        full.pairs[at + 1..].iter().take_while(|(c, _)| *c != 1001).filter(|(c, _)| *c == code).nth(nth).map(|(_, v)| v.trim().to_string())
    };
    let arc_symbol = xdata(DIMSTYLE_XDATA[0], 1070, 1).and_then(|v| v.parse::<i16>().ok()).unwrap_or(0);
    let jog_angle = xdata(DIMSTYLE_XDATA[1], 1040, 0).and_then(|v| v.parse::<f64>().ok()).unwrap_or(std::f64::consts::FRAC_PI_4);
    // The break size is xdata in every version.
    let apps: &[&str] = if r2007() { &[] } else { &DIMSTYLE_XDATA };
    let kept: Vec<u64> = apps.iter().chain(&["ACAD_DSTYLE_DIMBREAK"]).filter_map(|a| ctx.appids.get(&a.to_uppercase()).copied()).collect();
    let eed: Vec<(u64, Vec<u8>)> = super::enc::eed(full, ctx).into_iter().filter(|(h, _)| kept.contains(h)).collect();
    let mut o = super::enc::start_eed(69, r.handle(), &eed);
    table_entry(&mut o, r);
    let d = &mut o.d;
    d.t(&r.s(3));
    d.t(&r.s(4));
    for (code, def) in [(40, 1.0), (41, 0.18), (42, 0.0625), (43, 0.38), (44, 0.18), (45, 0.0), (46, 0.0), (47, 0.0), (48, 0.0)] {
        d.bd(r.f(code, def));
    }
    if r2007() {
        d.bd(1.0); // DIMFXL
        d.bd(jog_angle); // DIMJOGANG
        d.bs(0); // DIMTFILL
        d.cmc(0); // DIMTFILLCLR
    }
    for (code, def) in [(71, 0), (72, 0), (73, 1), (74, 1), (75, 0), (76, 0)] {
        d.b(r.i(code, def) != 0);
    }
    for (code, def) in [(77, 0), (78, 0), (79, 0)] {
        d.bs(r.i(code, def) as i16);
    }
    if r2007() {
        d.bs(arc_symbol); // DIMARCSYM
    }
    for (code, def) in [(140, 0.18), (141, 0.09), (142, 0.0), (143, 25.4), (144, 1.0), (145, 0.0), (146, 1.0), (147, 0.09), (148, 0.0)] {
        d.bd(r.f(code, def));
    }
    d.b(r.i(170, 0) != 0);
    d.bs(r.i(171, 2) as i16);
    for (code, def) in [(172, 0), (173, 0), (174, 0), (175, 0)] {
        d.b(r.i(code, def) != 0);
    }
    for code in [176, 177, 178] {
        d.cmc(r.i(code, 0) as i16);
    }
    for (code, def) in [(179, 0), (271, 4), (272, 4), (273, 2), (274, 2), (275, 0), (276, 0), (277, 2), (278, 46), (279, 0), (280, 0)] {
        d.bs(r.i(code, def) as i16);
    }
    d.b(r.i(281, 0) != 0);
    d.b(r.i(282, 0) != 0);
    for (code, def) in [(283, 1), (284, 0), (285, 0), (286, 0)] {
        d.bs(r.i(code, def) as i16);
    }
    d.b(r.i(288, 0) != 0);
    d.bs(r.i(289, 3) as i16);
    if r2007() {
        d.b(false); // DIMFXLON
    }
    if r2010() {
        d.b(false); // DIMTXTDIRECTION
        d.bd(100.0); // DIMALTMZF
        d.t(""); // DIMALTMZS
        d.bd(100.0); // DIMMZF
        d.t(""); // DIMMZS
    }
    d.bs(r.i(371, -2) as i16);
    d.bs(r.i(372, -2) as i16);
    d.b(false);
    let txsty = if r.has(340) { r.h(340) } else { ctx.style("Standard") };
    o.h.h(5, txsty);
    // Arrowheads: DIMLDRBLK, DIMBLK, DIMBLK1, DIMBLK2 (none: closed filled).
    for code in [341, 342, 343, 344] {
        o.h.h(5, if r.has(code) { r.h(code) } else { 0 });
    }
    if r2007() {
        for _ in 0..3 {
            o.h.h(5, 0); // DIMLTYPE, DIMLTEX1, DIMLTEX2
        }
    }
    finish(o)
}

pub fn vport(r: &Rec) -> Vec<u8> {
    let mut o = start(65, r.handle());
    table_entry(&mut o, r);
    let d = &mut o.d;
    let size = r.f(40, 100.0);
    d.bd(size);
    d.bd(size * r.f(41, 1.5));
    let c = r.pt(12);
    d.rd2(c[0], c[1]);
    d.bd3(r.pt(17));
    d.bd3(r.pt_or(16, [0.0, 0.0, 1.0]));
    d.bd(r.f(51, 0.0).to_radians());
    d.bd(r.f(42, 50.0));
    d.bd(r.f(43, 0.0));
    d.bd(r.f(44, 0.0));
    d.bits(r.i(71, 0) as u64 & 0xF, 4);
    d.rc(r.i(281, 0) as u8);
    if r2007() {
        super::enc::lighting(d);
    }
    let ll = r.pt(10);
    d.rd2(ll[0], ll[1]);
    let ur = r.pt_or(11, [1.0, 1.0, 0.0]);
    d.rd2(ur[0], ur[1]);
    d.b(false); // UCSFOLLOW
    d.bs(r.i(72, 100) as i16);
    d.b(r.i(73, 1) != 0);
    d.bb((r.i(74, 3) & 3) as u8);
    d.b(r.i(76, 0) != 0);
    let g = r.pt_or(15, [10.0, 10.0, 0.0]);
    d.rd2(g[0], g[1]);
    d.b(r.i(75, 0) != 0);
    d.b(r.i(77, 0) != 0);
    d.bs(r.i(78, 0) as i16);
    d.bd(r.f(50, 0.0).to_radians());
    let sb = r.pt(13);
    d.rd2(sb[0], sb[1]);
    let su = r.pt_or(14, [10.0, 10.0, 0.0]);
    d.rd2(su[0], su[1]);
    d.b(false); // UCS at origin
    d.b(r.i(65, 1) != 0);
    d.bd3(r.pt(110));
    d.bd3(r.pt_or(111, [1.0, 0.0, 0.0]));
    d.bd3(r.pt_or(112, [0.0, 1.0, 0.0]));
    d.bd(r.f(146, 0.0));
    d.bs(r.i(79, 0) as i16);
    if r2007() {
        d.bs(r.i(60, 3) as i16); // grid flags
        d.bs(r.i(61, 5) as i16); // major grid lines
        o.h.h(4, 0); // background
        o.h.h(5, 0); // visual style
        o.h.h(3, 0); // sun
    }
    o.h.h(5, 0); // named UCS
    o.h.h(5, 0); // base UCS
    finish(o)
}

/// What a block header needs from the BLOCKS section.
pub struct BlockInfo {
    pub block: u64,
    pub endblk: u64,
    pub first: u64,
    pub last: u64,
    /// Every entity of the block (R2004 lists them).
    pub entities: Vec<u64>,
    pub flags: i64,
    pub base: [f64; 3],
    pub description: String,
    /// Unloaded external reference.
    pub unloaded: bool,
    /// Path of an external reference.
    pub path: String,
}

pub fn block_header(r: &Rec, info: &BlockInfo) -> Vec<u8> {
    let mut o = start(49, r.handle());
    // AutoCAD stores anonymous block names without their number ("*U", "*T",
    // "*Paper_Space") and numbers them again when it loads the file.
    let name = r.s(2);
    let name = if name.starts_with('*') { name.trim_end_matches(|c: char| c.is_ascii_digit()) } else { &name };
    table_entry_named(&mut o, r, name);
    let f = info.flags;
    let xref = f & 4 != 0;
    let overlaid = f & 8 != 0;
    o.d.b(f & 1 != 0);
    o.d.b(f & 2 != 0);
    o.d.b(xref);
    o.d.b(overlaid);
    o.d.b(xref && info.unloaded);
    // External references have no entities of their own.
    let own = !xref && !overlaid;
    if r2004() && own {
        o.d.bl(info.entities.len() as i32);
    }
    o.d.bd3(info.base);
    o.d.t(&info.path);
    o.d.rc(0); // no insert handles
    o.d.t(&info.description);
    o.d.bl(0); // no preview
    if r2007() {
        o.d.bs(0); // insertion units
        o.d.b(true); // explodable
        o.d.rc(0); // any scaling
    }
    o.h.h(3, info.block);
    if r2004() && own {
        for e in &info.entities {
            o.h.h(3, *e);
        }
    } else if own {
        o.h.h(4, info.first);
        o.h.h(4, info.last);
    }
    o.h.h(3, info.endblk);
    o.h.h(5, r.h(340));
    finish(o)
}

pub fn dictionary(r: &Rec, typ: u16) -> Vec<u8> {
    let mut o = start(typ, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    let names: Vec<String> = r.all(3).map(str::to_string).collect();
    let items: Vec<u64> = r.all(350).chain(r.all(360)).map(|v| u64::from_str_radix(v.trim(), 16).unwrap_or(0)).collect();
    let n = names.len().min(items.len());
    o.d.bl(n as i32);
    o.d.bs(r.i(281, 1) as i16);
    o.d.rc(r.i(280, 0) as u8);
    for name in names.iter().take(n) {
        o.d.t(name);
    }
    // An extension dictionary owns its objects.
    let code = if r.i(280, 0) != 0 { 3 } else { 2 };
    for h in items.iter().take(n) {
        o.h.h(code, *h);
    }
    if r.kind == "ACDBDICTIONARYWDFLT" {
        o.h.h(5, r.h(340));
    }
    finish(o)
}

/// What an associative dimension follows.
/// The breaks of a dimension (BREAKDATA), as AutoCAD writes them: each one with the
/// head of an object (no reactors, no dictionary), its kind and points, the object that
/// makes it.
pub fn breakdata(r: &Rec, typ: u16) -> Vec<u8> {
    let mut o = start(typ, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    let body = r.after("AcDbBreakData");
    let mut parts: Vec<Vec<(i32, String)>> = vec![];
    for (c, v) in &body.pairs {
        if *c == 100 && v.trim() == "AcDbBreakPointRef" {
            parts.push(vec![]);
        } else if let Some(p) = parts.last_mut() {
            p.push((*c, v.trim().to_string()));
        }
    }
    o.d.bs(body.i(70, 0) as i16);
    o.d.bl(parts.len() as i32);
    o.h.h(4, body.h(330));
    for p in &parts {
        let get = |code: i32| p.iter().find(|x| x.0 == code).map(|x| x.1.as_str());
        let f = |code: i32| get(code).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let i = |code: i32, def: i32| get(code).and_then(|v| v.parse::<i32>().ok()).unwrap_or(def);
        let objects: Vec<u64> = p.iter().filter(|x| x.0 == 331).map(|x| u64::from_str_radix(&x.1, 16).unwrap_or(0)).collect();
        o.d.bl(0); // reactors
        if r2004() {
            o.d.b(true); // no dictionary
        }
        if r2013() {
            o.d.b(false);
        }
        o.d.bs(i(71, 0) as i16);
        o.d.bs(i(72, 0) as i16);
        o.d.bl(i(91, -1));
        o.d.bd3([f(10), f(20), f(30)]);
        o.d.bd3([f(11), f(21), f(31)]);
        o.d.bl(objects.len() as i32);
        o.h.h(4, 0); // owner
        if !r2004() {
            o.h.h(3, 0); // dictionary
        }
        for h in &objects {
            o.h.h(4, *h);
        }
        if !objects.is_empty() {
            o.d.bs(i(73, 2) as i16);
            o.d.bl(i(92, 0));
            o.d.bs(0);
        }
    }
    finish(o)
}

pub fn dimassoc(r: &Rec, typ: u16) -> Vec<u8> {
    let mut o = start(typ, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    let body = r.after("AcDbDimAssoc");
    o.h.h(4, body.h(330));
    o.d.bl(body.i(90, 0) as i32);
    o.d.b(body.i(70, 0) != 0);
    o.d.rc(body.i(71, 0) as u8);
    let (mut snap, mut sub, mut segment, mut param, mut pt) = (0u8, 2i16, 0i32, 0.0f64, [0.0; 3]);
    // The object and, inside blocks, the inserts it is in before it.
    let mut ids: Vec<u64> = vec![];
    let mut others: Vec<u64> = vec![];
    for (c, v) in &body.pairs {
        let v = v.trim();
        match *c {
            72 => snap = v.parse().unwrap_or(0),
            331 => ids.push(u64::from_str_radix(v, 16).unwrap_or(0)),
            332 => others.push(u64::from_str_radix(v, 16).unwrap_or(0)),
            73 => sub = v.parse().unwrap_or(2),
            91 => segment = v.parse().unwrap_or(0),
            40 => param = v.parse().unwrap_or(0.0),
            10 => pt[0] = v.parse().unwrap_or(0.0),
            20 => pt[1] = v.parse().unwrap_or(0.0),
            30 => pt[2] = v.parse().unwrap_or(0.0),
            // The last value of a point.
            75 => {
                o.d.t("AcDbOsnapPointRef");
                o.d.rc(snap);
                o.d.bl(ids.len() as i32);
                for id in std::mem::take(&mut ids) {
                    o.h.h(4, id);
                }
                o.d.bs(sub);
                o.d.bl(segment);
                o.d.bs(0); // no reference paths
                o.d.bd(param);
                o.d.bd3(pt);
                if snap == 6 || snap == 11 {
                    o.d.bl(others.len() as i32);
                    for id in std::mem::take(&mut others) {
                        o.h.h(4, id);
                    }
                    o.d.bs(2);
                    o.d.bl(0);
                    o.d.bs(0);
                }
                o.d.b(false); // no last point
            }
            _ => {}
        }
    }
    finish(o)
}

/// A multileader style.
pub fn mleader_style(r: &Rec, typ: u16) -> Vec<u8> {
    let mut o = start(typ, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    let b = r.after("AcDbMLeaderStyle");
    if r2010() {
        o.d.bs(2);
    }
    for (code, kind) in crate::native::objects::MLEADER_STYLE {
        match kind {
            'S' => o.d.bs(b.i(*code, 0) as i16),
            'L' => o.d.bl(b.i(*code, 0) as i32),
            'D' => o.d.bd(b.f(*code, 0.0)),
            'B' => o.d.b(b.i(*code, 0) != 0),
            'T' => o.d.t(&b.s(*code)),
            'C' => o.d.cmc_raw(b.i(*code, -1056964608)),
            _ => o.h.h(5, b.h(*code)),
        }
    }
    if r2010() {
        o.d.bs(b.i(271, 0) as i16);
        o.d.bs(b.i(272, 9) as i16);
        o.d.bs(b.i(273, 9) as i16);
    }
    if r2013() {
        o.d.b(b.i(298, 0) != 0);
    }
    finish(o)
}

/// A group (its name is in the dictionary).
pub fn group(r: &Rec) -> Vec<u8> {
    let mut o = start(72, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    let members: Vec<u64> = r.all(340).map(|v| u64::from_str_radix(v.trim(), 16).unwrap_or(0)).collect();
    o.d.t(&r.s(300));
    o.d.bs(r.i(70, 0) as i16);
    o.d.bs(r.i(71, 1) as i16);
    o.d.bl(members.len() as i32);
    for m in members {
        o.h.h(5, m);
    }
    finish(o)
}

/// A multiline style (the DWG flag bits differ from the DXF ones).
pub fn mlinestyle(r: &Rec, ctx: &Ctx) -> Vec<u8> {
    let mut o = start(73, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    o.d.t(&r.s(2));
    o.d.t(&r.s(3));
    let f = r.i(70, 0);
    let swap = |f: i64, a: i64, b: i64| (f & !(a | b)) | if f & a != 0 { b } else { 0 } | if f & b != 0 { a } else { 0 };
    o.d.bs(swap(swap(swap(f, 1, 2), 32, 64), 512, 1024) as i16);
    // The values before the elements, then (49, 62, 6) per element.
    let mut fill = 256;
    let mut elements: Vec<(f64, i64, String)> = vec![];
    for (c, v) in &r.pairs {
        match *c {
            49 => elements.push((v.trim().parse().unwrap_or(0.0), 256, "BYLAYER".into())),
            62 => match elements.last_mut() {
                Some(e) => e.1 = v.trim().parse().unwrap_or(256),
                None => fill = v.trim().parse().unwrap_or(256),
            },
            6 => {
                if let Some(e) = elements.last_mut() {
                    e.2 = v.trim().to_string();
                }
            }
            _ => {}
        }
    }
    o.d.cmc(fill as i16);
    o.d.bd(r.f(51, 90.0).to_radians());
    o.d.bd(r.f(52, 90.0).to_radians());
    o.d.rc(elements.len() as u8);
    for (offset, color, lt) in elements {
        o.d.bd(offset);
        o.d.cmc(color as i16);
        // Linetype index: BYLAYER and BYBLOCK (other linetypes are written BYLAYER);
        // a linetype handle from R2018.
        if r2018() {
            o.h.h(5, if lt.eq_ignore_ascii_case("BYBLOCK") { ctx.ltype_byblock } else { ctx.ltype_bylayer });
        } else {
            o.d.bs(if lt.eq_ignore_ascii_case("BYBLOCK") { 32766 } else { 32767 });
        }
    }
    finish(o)
}

/// The file of raster images (IMAGEDEF).
pub fn imagedef(r: &Rec, typ: u16) -> Vec<u8> {
    let mut o = start(typ, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    o.d.bl(r.i(90, 0) as i32);
    o.d.rd2(r.f(10, 0.0), r.f(20, 0.0));
    o.d.t(&r.s(1));
    o.d.b(r.i(280, 1) != 0);
    o.d.rc(r.i(281, 0) as u8);
    o.d.rd2(r.f(11, 1.0), r.f(21, 1.0));
    finish(o)
}

/// The link of an image to its definition (IMAGEDEF_REACTOR, owned by the image).
pub fn imagedef_reactor(r: &Rec, typ: u16) -> Vec<u8> {
    let mut o = start(typ, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    o.d.bl(r.i(90, 2) as i32);
    finish(o)
}

pub fn placeholder(r: &Rec, typ: u16) -> Vec<u8> {
    let mut o = start(typ, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    finish(o)
}

pub fn layout(r: &Rec, typ: u16) -> Vec<u8> {
    let mut o = start(typ, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    let ps = r.after("AcDbPlotSettings");
    let lay = r.after("AcDbLayout");
    let d = &mut o.d;
    d.t(&ps.s(1));
    d.t(&ps.s(2));
    d.bs(ps.i(70, 688) as i16);
    for code in [40, 41, 42, 43, 44, 45] {
        d.bd(ps.f(code, 0.0));
    }
    d.t(&ps.s(4));
    d.bd2(ps.f(46, 0.0), ps.f(47, 0.0));
    d.bs(ps.i(72, 1) as i16);
    d.bs(ps.i(73, 0) as i16);
    d.bs(ps.i(74, 5) as i16);
    d.bd2(ps.f(48, 0.0), ps.f(49, 0.0));
    d.bd2(ps.f(140, 0.0), ps.f(141, 0.0));
    if !r2004() {
        d.t(&ps.s(6)); // plot view name (a handle from R2004)
    }
    d.bd(ps.f(142, 1.0));
    d.bd(ps.f(143, 1.0));
    d.t(&ps.s(7));
    d.bs(ps.i(75, 0) as i16);
    d.bd(ps.f(147, 1.0));
    d.bd2(ps.f(148, 0.0), ps.f(149, 0.0));
    if r2004() {
        d.bs(0); // shade plot mode
        d.bs(2); // shade plot resolution
        d.bs(300); // shade plot DPI
    }
    d.t(&lay.s(1));
    d.bl(lay.i(71, 0) as i32);
    d.bs(lay.i(70, 1) as i16);
    d.bd3(lay.pt(13));
    let lmin = lay.pt(10);
    d.rd2(lmin[0], lmin[1]);
    let lmax = lay.pt_or(11, [420.0, 297.0, 0.0]);
    d.rd2(lmax[0], lmax[1]);
    d.bd3(lay.pt(12));
    d.bd3(lay.pt_or(16, [1.0, 0.0, 0.0]));
    d.bd3(lay.pt_or(17, [0.0, 1.0, 0.0]));
    d.bd(lay.f(146, 0.0));
    d.bs(lay.i(76, 0) as i16);
    d.bd3(lay.pt(14));
    d.bd3(lay.pt(15));
    if r2004() {
        d.bl(0); // viewports listed: none (AutoCAD finds them); a BL, as AutoCAD writes it
        o.h.h(5, 0); // plot view
    }
    if r2007() {
        o.h.h(4, 0); // visual style
    }
    o.h.h(4, lay.h(330)); // block record of the layout
    o.h.h(4, lay.h(331)); // last active viewport
    o.h.h(5, 0); // base UCS
    o.h.h(5, 0); // named UCS
    finish(o)
}

/// The "Standard" multiline style (AutoCAD expects one in ACAD_MLINESTYLE).
pub fn mlinestyle_standard(handle: u64, owner: u64, bylayer: u64) -> Vec<u8> {
    let mut o = start(73, handle);
    object_common(&mut o, owner, &[owner]);
    o.d.t("Standard");
    o.d.t("");
    o.d.bs(0);
    o.d.cmc(256);
    o.d.bd(std::f64::consts::FRAC_PI_2);
    o.d.bd(std::f64::consts::FRAC_PI_2);
    o.d.rc(2);
    for offset in [0.5, -0.5] {
        o.d.bd(offset);
        o.d.cmc(256);
        if r2018() {
            o.h.h(5, bylayer);
        } else {
            o.d.bs(32767); // linetype BYLAYER
        }
    }
    finish(o)
}

/// A dictionary built here (not from a DXF record).
pub fn dictionary_new(handle: u64, owner: u64, items: &[(&str, u64)]) -> Vec<u8> {
    let mut o = start(42, handle);
    object_common(&mut o, owner, &[]);
    o.d.bl(items.len() as i32);
    o.d.bs(1);
    o.d.rc(0);
    for (name, _) in items {
        o.d.t(name);
    }
    for (_, h) in items {
        o.h.h(2, *h);
    }
    finish(o)
}

/// A value of a field (AcValue) as the DXF writes it: its pairs up to `304`.
#[derive(Default)]
struct AcValue {
    flags: Option<i64>,
    kind: i64,
    long: i64,
    double: f64,
    text: String,
    unit: i64,
    format: String,
    shown: String,
}

impl AcValue {
    fn read(pairs: &mut std::iter::Peekable<std::slice::Iter<'_, (i32, String)>>) -> AcValue {
        let mut v = AcValue::default();
        for (c, s) in pairs.by_ref() {
            let s = s.trim_end_matches(['\r', '\n']);
            match *c {
                93 => v.flags = s.trim().parse().ok(),
                90 => v.kind = s.trim().parse().unwrap_or(0),
                91 => v.long = s.trim().parse().unwrap_or(0),
                140 => v.double = s.trim().parse().unwrap_or(0.0),
                1 => v.text = s.to_string(),
                94 => v.unit = s.trim().parse().unwrap_or(0),
                300 => v.format = s.to_string(),
                302 => v.shown = s.to_string(),
                304 => break,
                _ => {}
            }
        }
        v
    }

    /// As AutoCAD writes it; `child`: a value of the data of a field (`6` key).
    fn write(&self, o: &mut super::enc::Obj, child: bool) {
        let new = r2007();
        // AutoCAD: 3 a value without data, 2 the data of a field, 4 its value.
        let flags = self.flags.unwrap_or(if self.kind == 0 { 3 } else if child { 2 } else { 4 });
        if new {
            o.d.bl(flags as i32);
        }
        o.d.bl(self.kind as i32);
        if !(new && flags & 1 != 0) {
            match self.kind {
                2 => o.d.bd(self.double),
                // Since 2007 the text is in the data: UTF-16 with its zero and size.
                4 if new => {
                    let units: Vec<u16> = super::bitw::unescape_unicode(&self.text).encode_utf16().chain([0]).collect();
                    o.d.bl((units.len() * 2) as i32);
                    for u in units {
                        o.d.rc(u as u8);
                        o.d.rc((u >> 8) as u8);
                    }
                }
                4 => o.d.t(&self.text),
                _ => o.d.bl(self.long as i32),
            }
        }
        if new {
            o.d.bl(self.unit as i32);
            o.d.t(&self.format);
            o.d.t(&self.shown);
        }
    }
}

/// A field of a text (FIELD): its evaluator and code, the fields inside it, the
/// objects it names, its state, its value and the data of its evaluator, in the order
/// of the DWG (the DXF keeps the data before the value).
pub fn field(r: &Rec, typ: u16) -> Vec<u8> {
    let mut o = start(typ, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    let body = r.after("AcDbField");
    let mut it = body.pairs.iter().peekable();
    let (mut evaluator, mut code) = (String::new(), String::new());
    let (mut children, mut objects) = (vec![], vec![]);
    let mut format = String::new();
    let mut state = [0i64; 5];
    let mut error = String::new();
    let mut data: Vec<(String, AcValue)> = vec![];
    let mut value = AcValue::default();
    let (mut shown, mut length) = (String::new(), 0i64);
    let num = |s: &str| s.trim().parse::<i64>().unwrap_or(0);
    let hex = |s: &str| u64::from_str_radix(s.trim(), 16).unwrap_or(0);
    let mut after_state = false;
    while let Some((c, v)) = it.next() {
        let v = v.trim_end_matches(['\r', '\n']);
        match *c {
            1 if evaluator.is_empty() && !after_state => evaluator = v.to_string(),
            2 | 3 if !after_state => code.push_str(v),
            360 => children.push(hex(v)),
            331 => objects.push(hex(v)),
            4 => format = v.to_string(),
            91 => state[0] = num(v),
            92 => state[1] = num(v),
            94 if !after_state => state[2] = num(v),
            95 => state[3] = num(v),
            96 => state[4] = num(v),
            300 if !after_state => {
                error = v.to_string();
                after_state = true;
            }
            6 => data.push((v.to_string(), AcValue::read(&mut it))),
            7 => value = AcValue::read(&mut it),
            301 => shown = v.to_string(),
            98 => length = num(v),
            _ => {}
        }
    }
    o.d.t(&evaluator);
    o.d.t(&code);
    o.d.bl(children.len() as i32);
    o.d.bl(objects.len() as i32);
    if !r2007() {
        o.d.t(&format);
    }
    for s in state {
        o.d.bl(s as i32);
    }
    o.d.t(&error);
    value.write(&mut o, false);
    o.d.t(&shown);
    o.d.bl(length as i32);
    o.d.bl(data.len() as i32);
    for (key, v) in &data {
        o.d.t(key);
        v.write(&mut o, true);
    }
    for c in children {
        o.h.h(3, c);
    }
    for h in objects {
        o.h.h(4, h);
    }
    finish(o)
}

/// The fields of the drawing (FIELDLIST).
pub fn fieldlist(r: &Rec, typ: u16) -> Vec<u8> {
    let mut o = start(typ, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    let body = r.after("AcDbIdSet");
    let fields: Vec<u64> = body.all(330).map(|v| u64::from_str_radix(v.trim(), 16).unwrap_or(0)).collect();
    o.d.bl(fields.len() as i32);
    o.d.b(false);
    for h in fields {
        o.h.h(4, h);
    }
    finish(o)
}

/// A record of data (XRECORD): strings, numbers and points of its pairs (AutoCAD
/// 2000: the drawing properties).
pub fn xrecord(r: &Rec) -> Vec<u8> {
    let mut o = start(79, r.handle());
    object_common(&mut o, r.owner(), &reactors(r));
    let body = r.after("AcDbXrecord");
    let mut data: Vec<u8> = vec![];
    let mut cloning = 1i16;
    for (code, v) in &body.pairs {
        let c = *code;
        match c {
            280 => {
                cloning = v.trim().parse().unwrap_or(1);
                continue;
            }
            1..=9 | 300..=309 => {
                let bytes: Vec<u8> = v.chars().map(|ch| if (ch as u32) < 256 { ch as u8 } else { b'?' }).collect();
                data.extend((c as u16).to_le_bytes());
                data.extend((bytes.len() as u16).to_le_bytes());
                data.push(30); // code page: ANSI 1252
                data.extend(bytes);
            }
            40..=59 => {
                data.extend((c as u16).to_le_bytes());
                data.extend(v.trim().parse::<f64>().unwrap_or(0.0).to_le_bytes());
            }
            90..=99 => {
                data.extend((c as u16).to_le_bytes());
                data.extend(v.trim().parse::<i32>().unwrap_or(0).to_le_bytes());
            }
            _ => {}
        }
    }
    o.d.bl(data.len() as i32);
    for b in data {
        o.d.rc(b);
    }
    o.d.bs(cloning);
    finish(o)
}
