// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! What a DXF file has that is not read (3D solids, regions, OLE objects, other
//! programs' objects and data...): collected when the file is read, and put back, with
//! its handles renumbered, in the DXF written from the drawing.

use crate::codes::Pair;
use crate::encoding::encode_text;
use draftwork_core::preserve::{Anchor, DxfKept, DxfRecord};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;

/// Dictionaries of the named object dictionary that are written from the drawing.
const OWN_ROOT: [&str; 8] = ["ACAD_GROUP", "ACAD_LAYOUT", "ACAD_PLOTSTYLENAME", "ACAD_IMAGE_DICT", "ACAD_MLEADERSTYLE", "ACAD_MLINESTYLE", "ACAD_FIELDLIST", "DWGPROPS"];

/// Objects that are written from the drawing, and those of the AutoCAD tables (the
/// tables are converted, and their objects have no AutoCAD 2000 form).
const OWN_OBJECTS: [&str; 18] = [
    "LAYOUT", "GROUP", "DIMASSOC", "BREAKDATA", "IMAGEDEF", "IMAGEDEF_REACTOR", "MLEADERSTYLE", "MLINESTYLE", "ACDBPLACEHOLDER", "SORTENTSTABLE", "FIELD", "FIELDLIST",
    "TABLESTYLE", "CELLSTYLEMAP", "TABLECONTENT", "TABLEGEOMETRY", "DATATABLE", "DATALINK",
];

/// Proxies of AutoCAD 2004 and later: their form is not that of an AutoCAD 2000 DXF.
const PROXIES: [&str; 2] = ["ACAD_PROXY_ENTITY", "ACAD_PROXY_OBJECT"];

/// Sections that are read.
const READ_SECTIONS: [&str; 7] = ["HEADER", "CLASSES", "TABLES", "BLOCKS", "ENTITIES", "OBJECTS", "THUMBNAILIMAGE"];

/// Entities whose shape is an ACIS solid: from AutoCAD 2013 on it is in the ACDSDATA
/// section, in a binary form an AutoCAD 2000 DXF cannot hold.
const ACIS: [&str; 10] = ["3DSOLID", "REGION", "BODY", "SURFACE", "EXTRUDEDSURFACE", "LOFTEDSURFACE", "REVOLVEDSURFACE", "SWEPTSURFACE", "PLANESURFACE", "NURBSURFACE"];

fn hex(v: &str) -> u64 {
    u64::from_str_radix(v.trim(), 16).unwrap_or(0)
}

/// Group codes whose value is a handle.
fn is_handle(code: i32) -> bool {
    matches!(code, 5 | 105 | 320..=369 | 390..=399 | 480 | 481 | 1005)
}

/// The sections of a file and their records.
fn sections(pairs: &[Pair]) -> Vec<(String, Vec<DxfRecord>)> {
    let mut out: Vec<(String, Vec<DxfRecord>)> = vec![];
    let mut i = 0;
    while i < pairs.len() {
        if pairs[i].is(0, "SECTION") && pairs.get(i + 1).is_some_and(|p| p.code == 2) {
            let name = pairs[i + 1].value.trim().to_uppercase();
            let mut records = vec![];
            i += 2;
            while i < pairs.len() && !pairs[i].is(0, "ENDSEC") && !pairs[i].is(0, "EOF") {
                if pairs[i].code == 0 {
                    let kind = pairs[i].value.trim().to_uppercase();
                    let mut r = DxfRecord { kind, pairs: vec![] };
                    i += 1;
                    while i < pairs.len() && pairs[i].code != 0 {
                        r.pairs.push((pairs[i].code, pairs[i].value.clone()));
                        i += 1;
                    }
                    records.push(r);
                } else {
                    i += 1;
                }
            }
            out.push((name, records));
        }
        i += 1;
    }
    out
}

/// Handles of a `102` group of a record (`{ACAD_REACTORS`, `{ACAD_XDICTIONARY`).
fn group(r: &DxfRecord, name: &str) -> Vec<u64> {
    let mut inside = false;
    let mut out = vec![];
    for (c, v) in &r.pairs {
        match c {
            102 if v.trim().eq_ignore_ascii_case(name) => inside = true,
            102 => inside = false,
            330 | 360 if inside => out.push(hex(v)),
            _ => {}
        }
    }
    out
}

/// The owner of a record: the first 330 out of the `102` groups.
fn owner(r: &DxfRecord) -> u64 {
    let mut inside = false;
    for (c, v) in &r.pairs {
        match c {
            102 => inside = v.trim().starts_with('{'),
            330 if !inside => return hex(v),
            _ => {}
        }
    }
    0
}

/// The extended data of a record: from its first 1001.
fn xdata(r: &DxfRecord) -> Vec<(i32, String)> {
    r.pairs.iter().skip_while(|p| p.0 != 1001).cloned().collect()
}

/// The entries of a dictionary: name and handle.
fn entries(r: &DxfRecord) -> Vec<(String, u64)> {
    let mut out = vec![];
    let mut name = None;
    for (c, v) in &r.pairs {
        match c {
            3 => name = Some(v.clone()),
            350 | 360 => out.extend(name.take().map(|n| (n, hex(v)))),
            _ => {}
        }
    }
    out
}

/// Takes out of a solid the link to its history (AutoCAD 2007 and later): an AutoCAD
/// 2000 DXF does not have it, and AutoCAD rejects the file.
fn without_history(r: &mut DxfRecord) {
    let mut inside = false;
    r.pairs.retain(|(c, v)| {
        if *c == 100 || *c == 1001 {
            inside = *c == 100 && v.trim().eq_ignore_ascii_case("AcDb3dSolid");
        }
        !inside
    });
}

fn is_dictionary(kind: &str) -> bool {
    kind == "DICTIONARY" || kind == "ACDBDICTIONARYWDFLT"
}

/// Collects what is to be kept of a file; `unread` are the handles of the entities that
/// were not read.
pub fn collect(pairs: &[Pair], unread: &HashSet<u64>, version: &str) -> DxfKept {
    let mut out = DxfKept { version: version.to_string(), ..Default::default() };
    let secs = sections(pairs);
    let binary_acis = version.trim() >= "AC1027";
    let new_proxies = version.trim() > "AC1015";
    let empty = vec![];
    let sec = |n: &str| secs.iter().find(|s| s.0 == n).map_or(&empty, |s| &s.1);
    // Tables and their entries.
    let mut table = String::new();
    for r in sec("TABLES") {
        let h = r.handle();
        let name = r.get(2).unwrap_or_default().to_string();
        if r.kind == "TABLE" {
            table = name.to_uppercase();
            out.names.insert(h, ("TABLE".into(), name));
        } else if r.kind != "ENDTAB" {
            if r.kind == "APPID" && table == "APPID" {
                out.apps.push(name.clone());
            }
            out.names.insert(h, (r.kind.clone(), name));
        } else {
            continue;
        }
        // What hangs from the tables and their entries (not from the blocks: their
        // dynamic parts are not kept).
        if let Some(d) = group(r, "{ACAD_XDICTIONARY").first().filter(|d| **d != 0 && r.kind != "BLOCK_RECORD") {
            out.dictionaries.insert(h, *d);
        }
        let x = xdata(r);
        if !x.is_empty() {
            out.xdata.insert(h, x);
        }
        let re = group(r, "{ACAD_REACTORS");
        if !re.is_empty() {
            out.reactors.insert(h, re);
        }
    }
    // Entities: those not read are kept, the others keep what hangs from them.
    let all: Vec<&DxfRecord> = sec("BLOCKS").iter().chain(sec("ENTITIES")).collect();
    for (i, r) in all.iter().enumerate() {
        let h = r.handle();
        if matches!(r.kind.as_str(), "BLOCK" | "ENDBLK" | "SEQEND" | "VERTEX" | "ATTRIB") || h == 0 {
            continue;
        }
        if unread.contains(&h) {
            if (binary_acis && ACIS.contains(&r.kind.as_str())) || (new_proxies && PROXIES.contains(&r.kind.as_str())) {
                continue;
            }
            let mut r = (*r).clone();
            if ACIS.contains(&r.kind.as_str()) {
                without_history(&mut r);
            }
            // Its vertices or attributes, up to their end.
            let more: Vec<DxfRecord> = match r.kind.as_str() {
                "POLYLINE" | "INSERT" => {
                    let n = all[i + 1..].iter().take_while(|x| matches!(x.kind.as_str(), "VERTEX" | "ATTRIB")).count();
                    let end = all.get(i + 1 + n).filter(|x| x.kind == "SEQEND").map_or(0, |_| 1);
                    all[i + 1..i + 1 + n + end].iter().map(|x| (*x).clone()).collect()
                }
                _ => vec![],
            };
            if !more.is_empty() {
                out.followers.insert(h, more);
            }
            out.entities.push(r.clone());
            out.kept.insert(r.kind.clone());
            continue;
        }
        if let Some(d) = group(r, "{ACAD_XDICTIONARY").first().filter(|d| **d != 0) {
            out.dictionaries.insert(h, *d);
        }
        let x = xdata(r);
        if !x.is_empty() {
            out.xdata.insert(h, x);
        }
        let re = group(r, "{ACAD_REACTORS");
        if !re.is_empty() {
            out.reactors.insert(h, re);
        }
    }
    // Objects: what hangs from the named object dictionary, from the objects that are read
    // and from the entities kept.
    let objects = sec("OBJECTS");
    let by_handle: HashMap<u64, usize> = objects.iter().enumerate().map(|(i, r)| (r.handle(), i)).collect();
    let mut queue: VecDeque<(Anchor, u64)> = VecDeque::new();
    if let Some(root) = objects.iter().find(|r| is_dictionary(&r.kind) && owner(r) == 0) {
        out.root_handle = root.handle();
        for (n, h) in entries(root) {
            if !OWN_ROOT.contains(&n.to_uppercase().as_str()) && by_handle.contains_key(&h) {
                out.root.push((n, h));
                queue.push_back((Anchor::Root, h));
            }
        }
    }
    for (h, d) in &out.dictionaries {
        queue.push_back((Anchor::Read(*h), *d));
    }
    let kept_entities: HashSet<u64> = out.entities.iter().map(DxfRecord::handle).collect();
    for e in &out.entities {
        for d in group(e, "{ACAD_XDICTIONARY") {
            queue.push_back((Anchor::Kept(e.handle()), d));
        }
    }
    for r in objects {
        let o = owner(r);
        if kept_entities.contains(&o) {
            queue.push_back((Anchor::Kept(o), r.handle()));
        }
    }
    let mut anchors: HashMap<u64, Anchor> = HashMap::new();
    while let Some((a, h)) = queue.pop_front() {
        let Some(r) = by_handle.get(&h).map(|i| &objects[*i]) else { continue };
        if anchors.contains_key(&h) || OWN_OBJECTS.contains(&r.kind.as_str()) || (new_proxies && PROXIES.contains(&r.kind.as_str())) || h == out.root_handle {
            continue;
        }
        anchors.insert(h, a);
        if is_dictionary(&r.kind) {
            // The fields of a text are written from the drawing.
            queue.extend(entries(r).into_iter().filter(|(n, _)| !n.trim().eq_ignore_ascii_case("ACAD_FIELD")).map(|(_, d)| (a, d)));
        } else {
            for (c, v) in &r.pairs {
                if *c == 360 {
                    queue.push_back((a, hex(v)));
                }
            }
        }
    }
    out.objects = objects.iter().filter_map(|r| Some((*anchors.get(&r.handle())?, r.clone()))).collect();
    // The classes of what is kept.
    let kinds: HashSet<&str> = out.entities.iter().map(|r| r.kind.as_str()).chain(out.objects.iter().map(|o| o.1.kind.as_str())).collect();
    out.classes = sec("CLASSES").iter().filter(|r| r.get(1).is_some_and(|n| kinds.contains(n.trim().to_uppercase().as_str()))).cloned().collect();
    // The data of the solids goes with them; AutoCAD 2000 files have no class counts.
    out.sections = secs.iter().filter(|s| !READ_SECTIONS.contains(&s.0.as_str()) && !(binary_acis && s.0 == "ACDSDATA")).cloned().collect();
    for c in &mut out.classes {
        c.pairs.retain(|p| p.0 != 91);
    }
    out
}

/// A record of the file being written: where it starts and ends in the pairs.
struct Span {
    start: usize,
    end: usize,
}

/// Puts back in `out`, a DXF written from the drawing, what `kept` has. `sources` gives
/// the handles written of what was read, `untouched` the objects nothing changed and
/// `next` the last handle given (updated).
pub fn splice(out: &str, kept: &DxfKept, sources: &HashMap<u64, u64>, untouched: &HashSet<u64>, next: &mut u64) -> String {
    // The pairs written.
    let lines: Vec<&str> = out.split('\n').collect();
    let pairs: Vec<(i32, &str)> = lines.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0].trim().parse().unwrap_or(-1), c[1])).collect();
    let mut spans = vec![];
    let mut i = 0;
    while i < pairs.len() {
        let start = i;
        i += 1;
        while i < pairs.len() && pairs[i].0 != 0 {
            i += 1;
        }
        spans.push(Span { start, end: i });
    }
    let kind = |s: &Span| pairs[s.start].1.trim().to_uppercase();
    let get = |s: &Span, code: i32| pairs[s.start + 1..s.end].iter().find(|p| p.0 == code).map(|p| p.1);
    let own_handle = |s: &Span| get(s, if kind(s) == "DIMSTYLE" { 105 } else { 5 }).map_or(0, hex);

    // What is written: table entries by kind and name, block records, the root.
    let mut section = String::new();
    let mut names: HashMap<(String, String), u64> = HashMap::new();
    let mut records: HashMap<u64, String> = HashMap::new();
    let mut root = 0;
    let mut classes: HashSet<String> = HashSet::new();
    let mut handles: HashSet<u64> = HashSet::new();
    for s in &spans {
        let k = kind(s);
        if k == "SECTION" {
            section = get(s, 2).unwrap_or_default().trim().to_uppercase();
            continue;
        }
        let h = own_handle(s);
        handles.insert(h);
        match section.as_str() {
            "CLASSES" => classes.extend(get(s, 1).map(|n| n.trim().to_uppercase())),
            "TABLES" if k != "ENDTAB" => {
                let name = get(s, 2).unwrap_or_default().trim().to_uppercase();
                if k == "BLOCK_RECORD" {
                    records.insert(h, name.clone());
                }
                names.insert((k, name), h);
            }
            "OBJECTS" if root == 0 && is_dictionary(&k) => root = h,
            _ => {}
        }
    }

    // What is written of what is kept: the entities whose block is there, and the
    // objects that hang from what is written.
    let by_name = |old: u64| -> Option<u64> {
        let (k, n) = kept.names.get(&old)?;
        names.get(&(k.clone(), n.trim().to_uppercase())).copied()
    };
    let read_new = |old: u64| sources.get(&old).copied().filter(|h| handles.contains(h)).or_else(|| by_name(old));
    let mut map: HashMap<u64, u64> = HashMap::new();
    let mut entities: Vec<(&DxfRecord, u64)> = vec![];
    for e in &kept.entities {
        let old = owner(e);
        let anonymous = kept.names.get(&old).is_some_and(|(_, n)| {
            let n = n.to_uppercase();
            n.starts_with("*D") || n.starts_with("*T")
        });
        if let Some(rec) = read_new(old).filter(|h| records.contains_key(h) && !anonymous) {
            entities.push((e, rec));
        }
    }
    let written: HashSet<u64> = entities.iter().map(|(e, _)| e.handle()).collect();
    // Read objects that get back their extension dictionary (not when the program
    // gives them one of its own).
    let mut attached: HashMap<u64, u64> = HashMap::new();
    let has_dictionary: HashSet<u64> = spans
        .iter()
        .filter(|s| pairs[s.start + 1..s.end].iter().any(|p| p.0 == 102 && p.1.trim().eq_ignore_ascii_case("{ACAD_XDICTIONARY")))
        .map(own_handle)
        .collect();
    for (old, d) in &kept.dictionaries {
        if let Some(new) = read_new(*old).filter(|h| !has_dictionary.contains(h)) {
            attached.insert(new, *d);
        }
    }
    let attached_old: HashSet<u64> = kept.dictionaries.keys().filter(|o| read_new(**o).is_some_and(|n| attached.contains_key(&n))).copied().collect();
    let alive = |a: &Anchor| match a {
        Anchor::Root => true,
        Anchor::Read(h) => attached_old.contains(h),
        Anchor::Kept(h) => written.contains(h),
    };
    let objects: Vec<&DxfRecord> = kept.objects.iter().filter(|(a, _)| alive(a)).map(|(_, r)| r).collect();
    let followers = |e: &DxfRecord| kept.followers.get(&e.handle()).map(Vec::as_slice).unwrap_or_default();
    for r in entities.iter().flat_map(|e| std::iter::once(e.0).chain(followers(e.0))).chain(objects.iter().copied()) {
        *next += 1;
        map.insert(r.handle(), *next);
    }
    let apps: Vec<&String> = kept.apps.iter().filter(|a| !names.contains_key(&("APPID".into(), a.trim().to_uppercase()))).collect();
    let resolve = |old: u64| -> u64 {
        if old == 0 {
            return 0;
        }
        if old == kept.root_handle {
            return root;
        }
        map.get(&old).copied().or_else(|| read_new(old)).unwrap_or(0)
    };

    // The kept records with their handles renumbered; references to what is not
    // written are taken out of reactors and dictionaries.
    let text = |r: &DxfRecord| -> String {
        let mut s = String::new();
        let _ = write!(s, "  0\n{}\n", r.kind);
        let mut inside = false;
        let mut name: Option<&str> = None;
        for (c, v) in &r.pairs {
            if *c == 102 {
                inside = v.trim().starts_with('{');
            }
            if *c == 3 && is_dictionary(&r.kind) {
                name = Some(v);
                continue;
            }
            if is_handle(*c) {
                let h = resolve(hex(v));
                if let Some(n) = name.take() {
                    if h != 0 {
                        let _ = write!(s, "{:>3}\n{}\n{c:>3}\n{h:X}\n", 3, encode_text(n));
                    }
                    continue;
                }
                if h == 0 && inside {
                    continue;
                }
                let _ = write!(s, "{c:>3}\n{h:X}\n");
            } else {
                let _ = write!(s, "{c:>3}\n{}\n", encode_text(v));
            }
        }
        s
    };
    let xdata_text = |list: &[(i32, String)]| -> String {
        let mut s = String::new();
        for (c, v) in list {
            if is_handle(*c) {
                let _ = write!(s, "{c:>3}\n{:X}\n", resolve(hex(v)));
            } else {
                let _ = write!(s, "{c:>3}\n{}\n", encode_text(v));
            }
        }
        s
    };

    // The handle in the file read of what is written.
    let mut old_by_new: HashMap<u64, u64> = sources.iter().map(|(o, n)| (*n, *o)).collect();
    for (old, (k, n)) in &kept.names {
        if let Some(h) = names.get(&(k.clone(), n.trim().to_uppercase())) {
            old_by_new.entry(*h).or_insert(*old);
        }
    }

    // The file again, with what is kept in its place.
    let mut res = String::with_capacity(out.len() + (1 << 16));
    let mut section = String::new();
    let mut table = String::new();
    let emit = |res: &mut String, from: usize, to: usize| {
        for p in &pairs[from..to] {
            let _ = write!(res, "{:>3}\n{}\n", p.0, p.1);
        }
    };
    let mut entities_left: Vec<(&DxfRecord, u64)> = entities.clone();
    for s in &spans {
        let k = kind(s);
        match k.as_str() {
            "SECTION" => section = get(s, 2).unwrap_or_default().trim().to_uppercase(),
            "TABLE" => table = get(s, 2).unwrap_or_default().trim().to_uppercase(),
            "ENDSEC" => {
                match section.as_str() {
                    "CLASSES" => {
                        for c in kept.classes.iter().filter(|c| c.get(1).is_some_and(|n| !classes.contains(&n.trim().to_uppercase()))) {
                            res.push_str(&text(c));
                        }
                    }
                    "ENTITIES" => {
                        // Model space and the paper space of the layout that is current.
                        let (here, rest): (Vec<_>, Vec<_>) = entities_left.into_iter().partition(|(_, rec)| records.get(rec).is_some_and(|n| n == "*MODEL_SPACE" || n == "*PAPER_SPACE"));
                        entities_left = rest;
                        for (e, _) in here {
                            res.push_str(&text(e));
                            for f in followers(e) {
                                res.push_str(&text(f));
                            }
                        }
                    }
                    "OBJECTS" => {
                        for o in &objects {
                            res.push_str(&text(o));
                        }
                    }
                    _ => {}
                }
            }
            "ENDTAB" if table == "APPID" => {
                let table_handle = names.get(&("TABLE".into(), "APPID".into())).copied().unwrap_or(9);
                for a in &apps {
                    *next += 1;
                    let _ = write!(res, "  0\nAPPID\n  5\n{:X}\n330\n{table_handle:X}\n100\nAcDbSymbolTableRecord\n100\nAcDbRegAppTableRecord\n  2\n{}\n 70\n0\n", *next, encode_text(a));
                }
            }
            "ENDBLK" if section == "BLOCKS" => {
                let rec = get(s, 330).map_or(0, hex);
                let n = records.get(&rec).map(String::as_str).unwrap_or_default();
                if n != "*MODEL_SPACE" && n != "*PAPER_SPACE" {
                    let (here, rest): (Vec<_>, Vec<_>) = entities_left.into_iter().partition(|(_, r)| *r == rec);
                    entities_left = rest;
                    for (e, _) in here {
                        res.push_str(&text(e));
                        for f in followers(e) {
                            res.push_str(&text(f));
                        }
                    }
                }
            }
            "EOF" => {
                for (name, list) in &kept.sections {
                    // Records about what is no longer there are left out.
                    let _ = write!(res, "  0\nSECTION\n  2\n{name}\n");
                    for r in list {
                        if r.pairs.iter().any(|(c, v)| *c == 320 && resolve(hex(v)) == 0) {
                            continue;
                        }
                        res.push_str(&text(r));
                    }
                    res.push_str("  0\nENDSEC\n");
                }
            }
            _ => {}
        }
        let h = own_handle(s);
        let old = if h != 0 && matches!(section.as_str(), "TABLES" | "BLOCKS" | "ENTITIES") { old_by_new.get(&h).copied() } else { None };
        if h == root && section == "OBJECTS" && !kept.root.is_empty() {
            emit(&mut res, s.start, s.end);
            for (n, o) in &kept.root {
                let n2 = resolve(*o);
                if n2 != 0 {
                    let _ = write!(res, "  3\n{}\n350\n{n2:X}\n", encode_text(n));
                }
            }
            continue;
        }
        let Some(old) = old else {
            emit(&mut res, s.start, s.end);
            continue;
        };
        // An object that is read: its reactors, extension dictionary and extended data.
        let reactors: Vec<u64> = kept.reactors.get(&old).map(|l| l.iter().filter_map(|r| map.get(r).copied()).collect()).unwrap_or_default();
        let dictionary = attached.get(&h).and_then(|d| map.get(d).copied());
        // After the handle and the 102 groups.
        let mut at = s.start + 1;
        while at < s.end && pairs[at].0 != 5 && pairs[at].0 != 105 {
            at += 1;
        }
        at = (at + 1).min(s.end);
        let mut reactors_end = None;
        while at < s.end && pairs[at].0 == 102 {
            let open = pairs[at].1.trim().to_uppercase();
            at += 1;
            while at < s.end && pairs[at].0 != 102 {
                at += 1;
            }
            if open == "{ACAD_REACTORS" {
                reactors_end = Some(at);
            }
            at = (at + 1).min(s.end);
        }
        let apps_here: HashSet<String> = pairs[s.start..s.end].iter().filter(|p| p.0 == 1001).map(|p| p.1.trim().to_uppercase()).collect();
        let mut extra = String::new();
        if let Some(list) = kept.xdata.get(&old) {
            let mut keep = false;
            let mut chunk: Vec<(i32, String)> = vec![];
            let mut flush = |chunk: &mut Vec<(i32, String)>, keep: bool| {
                if keep {
                    extra.push_str(&xdata_text(chunk));
                }
                chunk.clear();
            };
            for (c, v) in list {
                if *c == 1001 {
                    flush(&mut chunk, keep);
                    let app = v.trim().to_uppercase();
                    // The program writes its own; AutoCAD's only for what is untouched.
                    keep = !apps_here.contains(&app) && app != "DRAFTWORK" && app != "SMARTCAD" && (app != "ACAD" || untouched.contains(&h));
                }
                chunk.push((*c, v.clone()));
            }
            flush(&mut chunk, keep);
        }
        match reactors_end {
            Some(end) => {
                emit(&mut res, s.start, end);
                for r in &reactors {
                    let _ = write!(res, "330\n{r:X}\n");
                }
                emit(&mut res, end, at);
            }
            None => {
                emit(&mut res, s.start, at);
                if !reactors.is_empty() {
                    res.push_str("102\n{ACAD_REACTORS\n");
                    for r in &reactors {
                        let _ = write!(res, "330\n{r:X}\n");
                    }
                    res.push_str("102\n}\n");
                }
            }
        }
        if let Some(d) = dictionary {
            let _ = write!(res, "102\n{{ACAD_XDICTIONARY\n360\n{d:X}\n102\n}}\n");
        }
        emit(&mut res, at, s.end);
        res.push_str(&extra);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line with extended data and an extension dictionary, a 3D solid (not read), an
    /// entry of the named object dictionary.
    const SAMPLE: &str = "0\nSECTION\n2\nCLASSES\n0\nCLASS\n1\nMYOBJECT\n2\nMyObject\n3\nMyApp\n90\n0\n91\n1\n280\n0\n281\n0\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n\
0\nTABLE\n2\nAPPID\n5\n9\n330\n0\n100\nAcDbSymbolTable\n70\n2\n\
0\nAPPID\n5\n12\n330\n9\n100\nAcDbSymbolTableRecord\n100\nAcDbRegAppTableRecord\n2\nACAD\n70\n0\n\
0\nAPPID\n5\n13\n330\n9\n100\nAcDbSymbolTableRecord\n100\nAcDbRegAppTableRecord\n2\nMYAPP\n70\n0\n0\nENDTAB\n\
0\nTABLE\n2\nBLOCK_RECORD\n5\n1\n330\n0\n100\nAcDbSymbolTable\n70\n1\n\
0\nBLOCK_RECORD\n5\n1F\n330\n1\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n*Model_Space\n0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n\
0\nLINE\n5\n30\n102\n{ACAD_XDICTIONARY\n360\n40\n102\n}\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n0\n20\n0\n30\n0\n11\n10\n21\n0\n31\n0\n1001\nMYAPP\n1000\nhello\n1005\n31\n\
0\n3DSOLID\n5\n31\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbModelerGeometry\n70\n1\n1\nabc\n\
0\nPOLYLINE\n5\n32\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbPolyFaceMesh\n66\n1\n70\n64\n71\n3\n72\n1\n\
0\nVERTEX\n5\n33\n330\n32\n100\nAcDbEntity\n8\n0\n100\nAcDbVertex\n100\nAcDbPolyFaceMeshVertex\n10\n0\n20\n0\n30\n0\n70\n192\n\
0\nVERTEX\n5\n34\n330\n32\n100\nAcDbEntity\n8\n0\n100\nAcDbVertex\n100\nAcDbPolyFaceMeshVertex\n10\n1\n20\n0\n30\n0\n70\n192\n\
0\nVERTEX\n5\n35\n330\n32\n100\nAcDbEntity\n8\n0\n100\nAcDbVertex\n100\nAcDbPolyFaceMeshVertex\n10\n0\n20\n1\n30\n0\n70\n192\n\
0\nVERTEX\n5\n36\n330\n32\n100\nAcDbEntity\n8\n0\n100\nAcDbFaceRecord\n10\n0\n20\n0\n30\n0\n70\n128\n71\n1\n72\n2\n73\n3\n\
0\nSEQEND\n5\n37\n330\n32\n100\nAcDbEntity\n8\n0\n\
0\nENDSEC\n\
0\nSECTION\n2\nOBJECTS\n\
0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n281\n1\n3\nACAD_GROUP\n350\nD\n3\nMYAPP_DICT\n350\n50\n\
0\nDICTIONARY\n5\nD\n102\n{ACAD_REACTORS\n330\nC\n102\n}\n330\nC\n100\nAcDbDictionary\n281\n1\n\
0\nMYOBJECT\n5\n50\n102\n{ACAD_REACTORS\n330\nC\n102\n}\n330\nC\n100\nAcDbMyObject\n1\nroot record\n\
0\nDICTIONARY\n5\n40\n330\n30\n100\nAcDbDictionary\n281\n1\n3\nMYKEY\n360\n41\n\
0\nXRECORD\n5\n41\n330\n40\n100\nAcDbXrecord\n1\nline data\n340\n30\n\
0\nENDSEC\n0\nEOF\n";

    fn records(text: &str) -> Vec<(String, Vec<DxfRecord>)> {
        sections(&crate::codes::tokenize(text.as_bytes()).unwrap())
    }

    fn find<'a>(secs: &'a [(String, Vec<DxfRecord>)], kind: &str) -> Option<&'a DxfRecord> {
        secs.iter().flat_map(|s| s.1.iter()).find(|r| r.kind == kind)
    }

    #[test]
    fn what_is_not_read_comes_back() {
        let (doc, _) = crate::read_bytes(SAMPLE.as_bytes()).unwrap();
        let kept = doc.dxf_kept.as_ref().expect("kept");
        assert!(kept.kept.contains("3DSOLID") && kept.kept.contains("POLYLINE"));
        let out = crate::write_string(&doc);
        let secs = records(&out);
        let line = find(&secs, "LINE").unwrap();
        let solid = find(&secs, "3DSOLID").unwrap();
        let class = secs.iter().find(|s| s.0 == "CLASSES").unwrap().1.iter().find(|c| c.get(1) == Some("MYOBJECT")).unwrap();
        // AutoCAD 2000 files have no class counts.
        assert!(class.get(91).is_none());
        assert_eq!(owner(solid), owner(line));
        // The line: its own data (pointing at the solid), its dictionary and the record in it.
        let (lh, sh) = (line.handle(), solid.handle());
        assert_eq!(xdata(line), vec![(1001, "MYAPP".to_string()), (1000, "hello".into()), (1005, format!("{sh:X}"))]);
        let dict = group(line, "{ACAD_XDICTIONARY")[0];
        let objects = &secs.iter().find(|s| s.0 == "OBJECTS").unwrap().1;
        let d = objects.iter().find(|r| r.handle() == dict).unwrap();
        assert_eq!(owner(d), lh);
        let x = objects.iter().find(|r| r.kind == "XRECORD" && r.get(1) != Some("DWGPROPS COOKIE")).unwrap();
        assert_eq!((owner(x), x.get(340).map(hex)), (dict, Some(lh)));
        assert_eq!(entries(d), vec![("MYKEY".to_string(), x.handle())]);
        // The entry of the named object dictionary.
        let root = objects.iter().find(|r| r.kind == "DICTIONARY" && owner(r) == 0).unwrap();
        let mine = objects.iter().find(|r| r.kind == "MYOBJECT").unwrap();
        assert!(entries(root).contains(&("MYAPP_DICT".to_string(), mine.handle())));
        assert_eq!(group(mine, "{ACAD_REACTORS"), vec![root.handle()]);
        assert!(secs.iter().find(|s| s.0 == "TABLES").unwrap().1.iter().any(|r| r.kind == "APPID" && r.get(2) == Some("MYAPP")));
        // The mesh with its vertices, which name it as their owner, and their end.
        let ents = &secs.iter().find(|s| s.0 == "ENTITIES").unwrap().1;
        let at = ents.iter().position(|r| r.kind == "POLYLINE").unwrap();
        let kinds: Vec<&str> = ents[at..].iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(kinds, ["POLYLINE", "VERTEX", "VERTEX", "VERTEX", "VERTEX", "SEQEND"]);
        assert!(ents[at + 1..].iter().all(|v| owner(v) == ents[at].handle()));
        // No handle twice.
        let mut all: Vec<u64> = secs.iter().flat_map(|s| s.1.iter()).map(DxfRecord::handle).filter(|h| *h != 0).collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), n);
        let seed = out.split("$HANDSEED\n  5\n").nth(1).and_then(|s| s.lines().next()).map(hex).unwrap();
        assert!(seed > *all.last().unwrap());

        // Read again, written again: the same.
        let (again, _) = crate::read_bytes(out.as_bytes()).unwrap();
        let secs2 = records(&crate::write_string(&again));
        // (Records of data other than that of the drawing properties.)
        let record = |secs: &[(String, Vec<DxfRecord>)]| secs.iter().flat_map(|s| s.1.iter()).any(|r| r.kind == "XRECORD" && r.get(1) != Some("DWGPROPS COOKIE"));
        for kind in ["3DSOLID", "MYOBJECT"] {
            assert!(find(&secs2, kind).is_some(), "{kind}");
        }
        assert!(record(&secs2));
        assert_eq!(xdata(find(&secs2, "LINE").unwrap()).len(), 3);

        // The line erased: what hangs from it goes with it.
        let mut doc = doc;
        let id = doc.entities().next().unwrap().id;
        doc.erase(id);
        let secs = records(&crate::write_string(&doc));
        assert!(find(&secs, "LINE").is_none() && !record(&secs));
        assert!(find(&secs, "3DSOLID").is_some() && find(&secs, "MYOBJECT").is_some());
    }
}
