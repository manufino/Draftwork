// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Writing back what was kept of the file the drawing comes from: objects copied bit by
//! bit with their handles renumbered, extension dictionaries and extended data.

use super::super::Ver;
use super::super::bits::Bits;
use super::super::preserve::proxy_class;
use super::bitw::{BitW, r2004, r2007, r2010};
use super::dxfin::{Dxf, Rec};
use super::{Handles, enc, table_map};
use draftwork_core::preserve::{Opaque, Preserved, TableKind};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// What hangs from the objects being written, by their new handle.
#[derive(Default)]
pub struct Hung {
    dictionaries: HashMap<u64, u64>,
    reactors: HashMap<u64, Vec<u64>>,
    eed: HashMap<u64, Vec<(u64, Vec<u8>)>>,
}

thread_local! {
    static HUNG: RefCell<Option<Arc<Hung>>> = const { RefCell::new(None) };
    /// The object being written.
    static CURRENT: Cell<u64> = const { Cell::new(0) };
}

pub fn set_hung(h: Option<Arc<Hung>>) {
    HUNG.with(|x| *x.borrow_mut() = h);
}

pub fn set_current(handle: u64) {
    CURRENT.with(|c| c.set(handle));
}

/// Extension dictionary of the object being written (0 = none).
pub fn dictionary() -> u64 {
    HUNG.with(|x| x.borrow().as_ref().and_then(|h| h.dictionaries.get(&CURRENT.with(Cell::get)).copied()).unwrap_or(0))
}

/// Kept objects that react to the object being written.
pub fn reactors() -> Vec<u64> {
    HUNG.with(|x| x.borrow().as_ref().and_then(|h| h.reactors.get(&CURRENT.with(Cell::get)).cloned()).unwrap_or_default())
}

/// Extended data of an object, of the applications not in `have`.
pub fn eed(handle: u64, have: &[(u64, Vec<u8>)]) -> Vec<(u64, Vec<u8>)> {
    HUNG.with(|x| {
        let x = x.borrow();
        let Some(list) = x.as_ref().and_then(|h| h.eed.get(&handle)) else { return vec![] };
        list.iter().filter(|(a, _)| !have.iter().any(|(b, _)| a == b)).cloned().collect()
    })
}

/// Extended data with its handles renumbered (`None` if it cannot be followed).
fn renumber(d: &[u8], to: &dyn Fn(u64) -> u64) -> Option<Vec<u8>> {
    let mut out = d.to_vec();
    let mut i = 0;
    while i < d.len() {
        let code = d[i];
        i += 1;
        let n = match code {
            0 if r2007() => 2 + 2 * u16::from_le_bytes([*d.get(i)?, *d.get(i + 1)?]) as usize,
            0 => 3 + *d.get(i)? as usize,
            1 => 2,
            2 => 1,
            3 | 5 => {
                let h = u64::from_be_bytes(d.get(i..i + 8)?.try_into().ok()?);
                out[i..i + 8].copy_from_slice(&to(h).to_be_bytes());
                8
            }
            4 => 1 + *d.get(i)? as usize,
            10..=15 => 24,
            40..=42 => 8,
            70 => 2,
            71 => 4,
            _ => return None,
        };
        i += n;
    }
    (i == d.len()).then_some(out)
}

/// Owner of an object kept (of entities, only those that name it).
fn owner_of(o: &Opaque) -> Option<u64> {
    let mode = o.data.first().copied().unwrap_or(0) >> 5 & 3;
    // An entity starts with its graphics bit and its mode: without graphics, the mode
    // is in the next two bits.
    if o.entity && (o.data.first().is_some_and(|b| b & 0x80 != 0) || mode != 0) {
        return None;
    }
    o.handles.first().map(|h| h.1).filter(|h| *h != 0)
}

/// An AutoCAD 2000 entity made ready to be linked: its "no links" bit cleared and the
/// links it had taken out of its handles; with the place where the new ones go.
fn linked(o: &Opaque) -> Option<(Opaque, usize)> {
    let mut r = Bits::new(&o.data, Ver::R2000);
    if r.b().ok()? {
        let n = r.rl().ok()? as usize;
        r.pos += n * 8;
    }
    let mode = r.bb().ok()?;
    let reactors = r.bl().ok()?.max(0) as usize;
    let bit = r.pos;
    let nolinks = r.b().ok()?;
    // Owner, reactors and extension dictionary come first.
    let at = usize::from(mode == 0) + reactors + 1;
    let mut o = o.clone();
    o.data[bit / 8] &= !(1 << (7 - bit % 8));
    if !nolinks {
        if o.handles.len() < at + 2 {
            return None;
        }
        o.handles.drain(at..at + 2);
    } else if o.handles.len() < at {
        return None;
    }
    Some((o, at))
}

/// The objects to write back and their new handles.
pub struct Keep<'a> {
    p: &'a Preserved,
    /// Old handle → new handle, of the objects written and of those kept.
    map: HashMap<u64, u64>,
    kept: Vec<u64>,
    pub hung: Hung,
    /// Entries for the named object dictionary.
    pub root: Vec<(String, u64)>,
}

/// Table entries, blocks and entities: old handle → new one.
fn known(p: &Preserved, dxf: &Dxf, sources: &HashMap<u64, u64>) -> HashMap<u64, u64> {
    let mut map: HashMap<u64, u64> = HashMap::new();
    let tables: Vec<(TableKind, HashMap<String, u64>)> = [
        (TableKind::Layer, "LAYER"),
        (TableKind::Linetype, "LTYPE"),
        (TableKind::TextStyle, "STYLE"),
        (TableKind::DimStyle, "DIMSTYLE"),
        (TableKind::Block, "BLOCK_RECORD"),
    ]
    .into_iter()
    .map(|(k, n)| (k, table_map(dxf, n)))
    .collect();
    for (h, (kind, name)) in &p.tables {
        if *kind == TableKind::Layer && name.is_empty() {
            map.extend(dxf.table("LAYER").map(|t| (*h, t.head.handle())));
            continue;
        }
        // Anonymous blocks are numbered again when a file is read.
        if *kind == TableKind::Block && name.starts_with('*') && name.len() <= 3 {
            continue;
        }
        if let Some(n) = tables.iter().find(|t| t.0 == *kind).and_then(|t| t.1.get(&name.to_uppercase())) {
            map.insert(*h, *n);
        }
    }
    map.extend(sources.iter().map(|(a, b)| (*a, *b)));
    map
}

impl<'a> Keep<'a> {
    /// Chooses the objects to keep: what hangs from the objects written and from the named
    /// dictionary, the entities of the blocks, and what all of them own.
    pub(super) fn new(p: &'a Preserved, dxf: &Dxf, sources: &HashMap<u64, u64>, taken: &dyn Fn(u64) -> bool, next: &mut Handles) -> Self {
        let mut map = known(p, dxf, sources);
        if let Some(r) = dxf.objects.iter().find(|r| r.kind == "DICTIONARY") {
            map.insert(p.root_handle, r.handle());
        }
        let present: HashMap<u64, u64> = map.clone();
        let mut stack: Vec<u64> = vec![];
        // Who owns whom: the references say it only when they are not relative.
        let mut owned: HashMap<u64, Vec<u64>> = HashMap::new();
        for (h, o) in &p.objects {
            if let Some(owner) = owner_of(o) {
                owned.entry(owner).or_default().push(*h);
            }
        }
        owned.values_mut().for_each(|v| v.sort());
        let follow = |stack: &mut Vec<u64>, h: u64, o: &Opaque| {
            // Owned objects (soft and hard) come along.
            stack.extend(o.handles.iter().filter(|(c, v)| (*c == 2 || *c == 3) && p.objects.contains_key(v)).map(|x| x.1));
            stack.extend(owned.get(&h).into_iter().flatten());
        };
        // Constraints go when the objects they tie are no more.
        let lost = |h: &u64| p.reactors.contains_key(h) && !present.contains_key(h);
        let broken = |dict: u64| {
            let (mut stack, mut seen) = (vec![dict], std::collections::HashSet::new());
            while let Some(h) = stack.pop() {
                let Some(o) = p.objects.get(&h).filter(|_| !present.contains_key(&h) && seen.insert(h)) else { continue };
                let class = p.classes.get(&o.typ).map(|c| c.dxf.as_str()).unwrap_or_default();
                if class.starts_with("ACDBASSOC") && o.handles.iter().any(|(_, v)| lost(v)) {
                    return true;
                }
                follow(&mut stack, h, o);
            }
            false
        };
        let mut dictionaries = vec![];
        for (old, dict) in &p.dictionaries {
            if let Some(new) = present.get(old).filter(|n| !taken(**n))
                && p.objects.contains_key(dict)
                && !broken(*dict)
            {
                dictionaries.push((*new, *dict));
                stack.push(*dict);
            }
        }
        let root: Vec<(String, u64)> = p.root.iter().filter(|r| p.objects.contains_key(&r.1)).cloned().collect();
        stack.extend(root.iter().map(|r| r.1));
        for (block, list) in &p.entities {
            if present.contains_key(block) {
                stack.extend(list.iter().copied());
            }
        }
        let mut chosen = std::collections::BTreeSet::new();
        while let Some(h) = stack.pop() {
            let Some(o) = p.objects.get(&h).filter(|_| !map.contains_key(&h)) else { continue };
            if !chosen.insert(h) {
                continue;
            }
            follow(&mut stack, h, o);
        }
        // In their order: the objects of a constraint are listed by handle.
        let kept: Vec<u64> = chosen.into_iter().collect();
        for h in &kept {
            map.insert(*h, next.take());
        }
        let mut k = Self { p, map, kept, hung: Hung::default(), root: vec![] };
        k.hung.dictionaries = dictionaries.into_iter().filter_map(|(n, d)| Some((n, *k.map.get(&d)?))).collect();
        for (old, list) in &p.reactors {
            // Only what is kept or copied (an associative hatch): the others are written
            // with the drawing.
            let copied = |r: &u64| p.read.get(r).is_some_and(|o| o.typ == 78);
            let list: Vec<u64> = list.iter().filter(|r| p.objects.contains_key(r) || copied(r)).filter_map(|r| k.map.get(r).copied()).collect();
            if let Some(new) = present.get(old).filter(|_| !list.is_empty()) {
                k.hung.reactors.insert(*new, list);
            }
        }
        k.root = root.into_iter().filter_map(|(n, h)| Some((n, *k.map.get(&h)?))).collect();
        k
    }

    /// Classes of the kept objects the drawing does not define yet.
    pub fn classes(&self, dxf: &mut Dxf) {
        // The classes proxies stand for (AutoCAD 2000).
        let proxied = |n: u16| self.kept.iter().filter(|h| proxy_class(&self.p.objects[*h].data, self.p.objects[*h].typ).is_some_and(|x| x.2 == u32::from(n))).count();
        for (number, c) in &self.p.classes {
            if dxf.classes.iter().any(|r| r.s(1).eq_ignore_ascii_case(&c.dxf)) {
                continue;
            }
            let of = |o: &Opaque| self.p.classes.get(&o.typ).is_some_and(|d| d.dxf == c.dxf);
            let n = self.kept.iter().filter(|h| of(&self.p.objects[*h])).count() + self.p.read.values().filter(|o| of(o)).count() + proxied(*number);
            if n == 0 {
                continue;
            }
            let pairs = vec![
                (1, c.dxf.clone()),
                (2, c.cpp.clone()),
                (3, c.app.clone()),
                (90, c.flags.to_string()),
                (91, n.to_string()),
                (280, (c.zombie as i32).to_string()),
                (281, (c.entity as i32).to_string()),
                (9001, c.version.to_string()),
                (9002, c.maintenance.to_string()),
            ];
            dxf.classes.push(Rec { kind: "CLASS".into(), pairs });
        }
    }

    /// The extended data of the objects that are written from the drawing.
    pub fn hang_eed(&mut self, appids: &HashMap<String, u64>) {
        for (old, list) in &self.p.eed {
            let Some(new) = self.map.get(old).copied() else { continue };
            let list = self.eed_of(list, appids);
            if !list.is_empty() {
                self.hung.eed.insert(new, list);
            }
        }
    }

    fn eed_of(&self, list: &[(String, Vec<u8>)], appids: &HashMap<String, u64>) -> Vec<(u64, Vec<u8>)> {
        let to = |h: u64| self.map.get(&h).copied().unwrap_or(0);
        list.iter().filter_map(|(a, d)| Some((*appids.get(&a.to_uppercase())?, renumber(d, &to)?))).collect()
    }

    /// New handles of the entities kept in a block (by its new handle).
    pub fn entities_of(&self, record: u64) -> Vec<u64> {
        let mut out = vec![];
        for (block, list) in &self.p.entities {
            if self.map.get(block) == Some(&record) {
                out.extend(list.iter().filter_map(|h| self.map.get(h)));
            }
        }
        out
    }

    /// Writes the objects kept. `links`: previous and next entity of the entities of the
    /// blocks, by new handle (AutoCAD 2000).
    pub fn write(&self, classes: &HashMap<String, u16>, appids: &HashMap<String, u64>, links: &HashMap<u64, (u64, u64)>, objects: &mut BTreeMap<u64, Vec<u8>>) {
        let chained = !r2004();
        let top: HashSet<u64> = self.p.entities.values().flatten().filter_map(|h| self.map.get(h)).copied().collect();
        // Entities owned by another one (the vertices of a mesh) are linked to each other.
        let mut siblings: HashMap<u64, Vec<u64>> = HashMap::new();
        for h in self.kept.iter().filter(|_| chained) {
            let o = &self.p.objects[h];
            if o.entity && o.typ != 6 && !top.contains(&self.map[h])
                && let Some(owner) = owner_of(o)
            {
                siblings.entry(owner).or_default().push(self.map[h]);
            }
        }
        for h in &self.kept {
            let o = &self.p.objects[h];
            let Some(typ) = self.typ(o, classes) else { continue };
            let new = self.map[h];
            let eed = self.eed_of(&o.eed, appids);
            let renumbered;
            let o = match (chained, proxy_class(&o.data, o.typ)) {
                (true, Some((from, to, id))) => {
                    // The number of the class it stands for, in the file written.
                    let Some(n) = self.p.classes.get(&(id as u16)).and_then(|c| classes.get(&c.dxf.to_uppercase())) else { continue };
                    let mut d = BitW::new();
                    let part = |d: &mut BitW, a: usize, b: usize| (a..b).for_each(|i| d.b(o.data[i / 8] >> (7 - i % 8) & 1 == 1));
                    part(&mut d, 0, from);
                    d.bl(i32::from(*n));
                    part(&mut d, to, o.bits);
                    let mut copy = o.clone();
                    (copy.bits, copy.data) = (d.pos, d.buf);
                    renumbered = copy;
                    &renumbered
                }
                _ => o,
            };
            if chained && o.entity {
                let (prev, next) = if top.contains(&new) {
                    links.get(&new).copied().unwrap_or((0, 0))
                } else {
                    let list = owner_of(o).and_then(|w| siblings.get(&w)).map(Vec::as_slice).unwrap_or_default();
                    match list.iter().position(|x| *x == new) {
                        Some(i) => (if i > 0 { list[i - 1] } else { 0 }, list.get(i + 1).copied().unwrap_or(0)),
                        None => (0, 0),
                    }
                };
                let Some((o, at)) = linked(o) else { continue };
                objects.insert(new, self.encode_with(&o, *h, typ, new, &eed, Some((at, prev, next))));
                continue;
            }
            objects.insert(new, self.encode(o, *h, typ, new, &eed));
        }
    }

    /// A copy of an entity of the file that nothing touched, if everything it names is
    /// written too. `r` is what would be written otherwise.
    /// `links`: previous and next entity by new handle (AutoCAD 2000).
    pub fn copy(&self, r: &Rec, old: u64, classes: &HashMap<String, u16>, appids: &HashMap<String, u64>, links: &HashMap<u64, (u64, u64)>) -> Option<Vec<u8>> {
        let read = self.p.read.get(&old)?;
        // AutoCAD 2000: linked again to the entities around it as they are written now.
        let (linked_copy, at) = if r2004() { (None, None) } else { linked(read).map(|(o, at)| (Some(o), Some(at)))? };
        let o = linked_copy.as_ref().unwrap_or(read);
        let links = at.map(|at| {
            let (prev, next) = links.get(&r.handle()).copied().unwrap_or((0, 0));
            (at, prev, next)
        });
        let class = self.p.classes.get(&o.typ).map(|c| c.dxf.as_str()).unwrap_or_default();
        // It is still the object it was read as.
        let same = match (r.kind.as_str(), o.typ) {
            ("DIMENSION", 20..=26) | ("MTEXT", 44) | ("HATCH", 78) | ("LEADER", 45) | ("SPLINE", 36) | ("ELLIPSE", 35) | ("TOLERANCE", 46) | ("ATTDEF", 3) => true,
            ("INSERT", 7) => r.i(66, 0) == 0,
            ("TEXT", 1) | ("ARC", 17) | ("CIRCLE", 18) | ("LINE", 19) | ("POINT", 27) | ("SOLID", 28 | 31) | ("RAY", 40) | ("XLINE", 41) | ("LWPOLYLINE", 77) => true,
            // A 3D face is read as a closed polyline: the face itself comes back, with its Z.
            ("LWPOLYLINE", 28) => true,
            ("INSERT", _) if class == "ACAD_TABLE" => o.place.is_some(),
            ("MULTILEADER", _) => class == "MULTILEADER",
            ("ARC_DIMENSION", _) => class == "ARC_DIMENSION",
            ("LARGE_RADIAL_DIMENSION", _) => class == "LARGE_RADIAL_DIMENSION",
            ("INSERT", _) => class == "MULTILEADER",
            _ => false,
        };
        if !same {
            return None;
        }
        // Only what reacts to it, and an extension dictionary, may be missing.
        let hang = |h: u64| self.p.reactors.get(&old).is_some_and(|l| l.contains(&h)) || self.p.dictionaries.get(&old) == Some(&h);
        if o.handles.iter().any(|(_, h)| *h != 0 && !self.map.contains_key(h) && !hang(*h)) {
            return None;
        }
        let typ = self.typ(o, classes)?;
        let eed = self.eed_of(&o.eed, appids);
        if let (Some((a, b)), "ACAD_TABLE") = (o.place, class) {
            // Moved, perhaps.
            let mut moved = o.clone();
            let mut d = BitW::new();
            let part = |d: &mut BitW, from: usize, to: usize| (from..to).for_each(|i| d.b(o.data[i / 8] >> (7 - i % 8) & 1 == 1));
            part(&mut d, 0, a);
            [10, 20, 30].into_iter().for_each(|c| d.bd(r.f(c, 0.0)));
            part(&mut d, b, o.bits);
            (moved.bits, moved.data) = (d.pos, d.buf);
            return Some(self.encode_with(&moved, old, typ, r.handle(), &eed, links));
        }
        Some(self.encode_with(o, old, typ, r.handle(), &eed, links))
    }

    fn typ(&self, o: &Opaque, classes: &HashMap<String, u16>) -> Option<u16> {
        if o.typ < 500 {
            return Some(o.typ);
        }
        classes.get(&self.p.classes.get(&o.typ)?.dxf.to_uppercase()).copied()
    }

    fn encode(&self, o: &Opaque, source: u64, typ: u16, handle: u64, eed: &[(u64, Vec<u8>)]) -> Vec<u8> {
        self.encode_with(o, source, typ, handle, eed, None)
    }

    /// `links`: where the previous and next entity go among the handles, and their new
    /// handles.
    fn encode_with(&self, o: &Opaque, source: u64, typ: u16, handle: u64, eed: &[(u64, Vec<u8>)], links: Option<(usize, u64, u64)>) -> Vec<u8> {
        let mut d = BitW::new();
        d.ot(typ);
        let size_pos = d.pos;
        if !r2010() {
            d.rl(0);
        }
        d.h(0, handle);
        for (app, data) in eed {
            d.bs(data.len() as i16);
            d.h(5, *app);
            d.bytes(data);
        }
        d.bs(0);
        let mut body = BitW::new();
        body.buf = o.data.clone();
        body.pos = o.bits;
        d.append(&body);
        let mut list: Vec<(u8, u64)> = o
            .handles
            .iter()
            .map(|(code, old)| {
                // Relative references have no kind of their own.
                let code = match *code {
                    c if c <= 5 => c,
                    _ if self.p.objects.get(old).and_then(owner_of) == Some(source) => if o.typ == 42 { 2 } else { 3 },
                    _ => 4,
                };
                (code, if *old == 0 { 0 } else { self.map.get(old).copied().unwrap_or(0) })
            })
            .collect();
        if let Some((at, prev, next)) = links {
            list.splice(at..at, [(4, prev), (4, next)]);
        }
        let mut h = BitW::new();
        for (code, v) in list {
            h.h(code, v);
        }
        enc::finish_raw(d, &h, size_pos)
    }
}
