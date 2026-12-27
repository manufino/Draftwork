// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! DXF reading → `Document`.

use crate::codes::{Pair, tokenize};
use crate::encoding::decode_unicode_escapes;
use crate::Result;
use draftwork_core::entity::*;
use draftwork_core::{Block, Color, Document, Layer, LineWeight, Linetype, Rgb, TextStyle};
use draftwork_geom::{Point2, Vec2, bulge_to_arc, ccw_sweep, deg_to_rad, normalize_angle};
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::{PI, TAU};

/// Import summary.
#[derive(Clone, Debug, Default)]
pub struct ImportReport {
    pub version: String,
    pub entities: usize,
    pub blocks: usize,
    pub layers: usize,
    /// Unsupported entities (type → count).
    pub unsupported: BTreeMap<String, usize>,
    /// Objects read that will be written in a simpler form (type → count).
    pub converted: BTreeMap<String, usize>,
    /// Ignored paper space entities.
    pub paper_space_skipped: usize,
    /// Anonymous blocks generated while reading (MULTILEADER geometry).
    pub generated_blocks: Vec<draftwork_core::Block>,
    /// Image definitions of the OBJECTS section (handle → file and size in pixels),
    /// read before the entities that refer to them.
    pub image_defs: HashMap<String, (String, f64, f64)>,
    /// Multiline styles of the OBJECTS section by handle.
    pub mline_styles: HashMap<String, MLineStyle>,
    /// Layer names by handle (layers frozen in a viewport, code 331).
    pub layer_handles: HashMap<String, String>,
    /// Handles of the objects in groups, of the associative dimensions and of what they
    /// follow, and the objects read from them.
    pub group_members: HashMap<String, Option<draftwork_core::EntityId>>,
    /// Names of the table entries and of the multileader styles, by handle.
    pub names: HashMap<String, String>,
    /// Vertices of LWPOLYLINEs given apart from the text, by handle.
    pub vertices: HashMap<String, Vec<PolyVertex>>,
    /// Handles of the entities that are not read.
    pub unread: std::collections::HashSet<u64>,
}

impl ImportReport {
    pub fn summary(&self) -> String {
        let mut s = draftwork_i18n::tf!(
            "DXF {}: {} objects, {} blocks, {} layers",
            self.version, self.entities, self.blocks, self.layers
        );
        if self.paper_space_skipped > 0 {
            s.push_str(&draftwork_i18n::tf!(", {} objects in paper space", self.paper_space_skipped));
        }
        if !self.unsupported.is_empty() {
            let list: Vec<String> =
                self.unsupported.iter().map(|(k, v)| format!("{k}×{v}")).collect();
            s.push_str(&draftwork_i18n::tf!(". Not supported: {}", list.join(", ")));
        }
        if !self.converted.is_empty() {
            let list: Vec<String> = self.converted.iter().map(|(k, v)| format!("{k}×{v}")).collect();
            s.push_str(&draftwork_i18n::tf!(". Simplified when saved: {}", list.join(", ")));
        }
        s
    }

    /// What saving over the file loses: objects not kept, and those kept in a simpler form.
    pub fn losses(&self) -> BTreeMap<String, usize> {
        let mut all = self.unsupported.clone();
        for (k, v) in &self.converted {
            *all.entry(draftwork_i18n::tf!("{} (simplified)", draftwork_i18n::tr(k)).to_string()).or_default() += v;
        }
        all
    }

    pub fn add_converted(&mut self, what: &str, count: usize) {
        if count > 0 {
            *self.converted.entry(what.to_string()).or_default() += count;
        }
    }
}

/// Reads a DXF from memory.
pub fn read_bytes(bytes: &[u8]) -> Result<(Document, ImportReport)> {
    read_bytes_with(bytes, HashMap::new())
}

/// Reads a DXF whose LWPOLYLINEs have their vertices apart, by handle (the native DWG
/// reader does not turn them into text).
pub fn read_bytes_with(bytes: &[u8], vertices: HashMap<String, Vec<PolyVertex>>) -> Result<(Document, ImportReport)> {
    let pairs = tokenize(bytes)?;
    let mut doc = Document::new();
    let mut report = ImportReport { vertices, ..Default::default() };
    // BLOCK_RECORD handle → block name, paper space entities and LAYOUT objects.
    let mut records: HashMap<String, String> = HashMap::new();
    let mut paper_entities: Vec<Entity> = vec![];
    let mut layouts: Vec<(Layout, String)> = vec![];
    report.image_defs = image_defs(&pairs);
    report.mline_styles = mline_styles(&pairs);
    report.layer_handles = split_records(&pairs)
        .iter()
        .filter(|r| r.kind == "LAYER")
        .filter_map(|r| Some((r.s(5)?.trim().to_uppercase(), decode_unicode_escapes(&r.s(2)?))))
        .collect();
    let mleader_styles = mleader_styles(&pairs, &mut report);
    // The names of what the overrides of the dimensions refer to by handle.
    if pairs.iter().any(|p| p.code == 1005) {
        for r in split_records(&pairs).iter().filter(|r| matches!(r.kind.as_str(), "STYLE" | "BLOCK_RECORD" | "LTYPE")) {
            if let (Some(h), Some(n)) = (r.s(5), r.s(2)) {
                report.names.entry(h.trim().to_uppercase()).or_insert_with(|| decode_unicode_escapes(&n));
            }
        }
    }
    let groups = read_groups(&pairs);
    let assocs = read_associations(&pairs);
    let breaks = read_breaks(&pairs);
    report.group_members = groups
        .iter()
        .flat_map(|(_, m)| m.iter())
        .chain(assocs.iter().map(|(d, ..)| d))
        .chain(assocs.iter().flat_map(|(_, _, r)| r.iter().flat_map(|r| r.0.iter().take(2).chain(r.1.iter().flat_map(|o| o.iter().take(2))))))
        .chain(breaks.iter().flat_map(|(d, b)| std::iter::once(d).chain(b.iter().filter_map(|b| match b {
            BreakRef::Object(h) => Some(h),
            BreakRef::Manual(..) => None,
        }))))
        .map(|h| (h.clone(), None))
        .collect();
    let mut i = 0;
    while i < pairs.len() {
        if pairs[i].is(0, "SECTION") && i + 1 < pairs.len() && pairs[i + 1].code == 2 {
            let name = pairs[i + 1].value.trim().to_uppercase();
            let start = i + 2;
            let mut end = start;
            while end < pairs.len() && !pairs[end].is(0, "ENDSEC") && !pairs[end].is(0, "EOF") {
                end += 1;
            }
            let body = &pairs[start..end];
            match name.as_str() {
                "HEADER" => read_header(body, &mut doc, &mut report),
                "TABLES" => read_tables(body, &mut doc, &mut records),
                "BLOCKS" => read_blocks(body, &mut doc, &mut report),
                "ENTITIES" => {
                    let (model, paper) = read_entity_list(body, &mut report, false);
                    // The numbers given while reading become those of the drawing.
                    let mut ids: HashMap<draftwork_core::EntityId, draftwork_core::EntityId> = HashMap::new();
                    for e in model {
                        let old = e.id;
                        let id = doc.add_keeping(e);
                        if !report.group_members.is_empty() {
                            ids.insert(old, id);
                        }
                    }
                    for m in report.group_members.values_mut() {
                        *m = m.and_then(|old| ids.get(&old).copied());
                    }
                    paper_entities = paper;
                }
                "OBJECTS" => layouts = read_layouts(body),
                _ => {}
            }
            i = end + 1;
        } else {
            i += 1;
        }
    }
    for b in std::mem::take(&mut report.generated_blocks) {
        doc.insert_block(b);
    }
    assign_layouts(&mut doc, layouts, &records, paper_entities);
    let tables = pairs.iter().filter(|p| p.code == 0 && p.value.trim() == "ACAD_TABLE").count();
    report.add_converted("tables", tables);
    // A dynamic block has an evaluation graph in its definition.
    // (Not the graphs of the history of 3D solids.)
    let mut blocks_graphs = std::collections::HashSet::new();
    for w in pairs.windows(2) {
        if w[0].is(3, "ACAD_ENHANCEDBLOCK") && matches!(w[1].code, 350 | 360) {
            blocks_graphs.insert(w[1].value.trim().to_uppercase());
        }
    }
    let graphs = split_records(&pairs).iter().filter(|r| r.kind == "ACAD_EVALUATION_GRAPH" && r.s(5).is_some_and(|h| blocks_graphs.contains(&h.trim().to_uppercase()))).count();
    report.add_converted("dynamic blocks", graphs);
    leader_sizes(&mut doc);
    doc.mleader_styles = mleader_styles;
    let mut kept = vec![];
    // The objects of the layouts: layout block and place, by handle.
    let mut in_layouts: HashMap<u64, (String, usize)> = HashMap::new();
    if groups.iter().any(|(_, m)| !m.is_empty()) || !assocs.is_empty() || !breaks.is_empty() {
        for l in &doc.layouts {
            for (i, e) in doc.block(&l.block).into_iter().flat_map(|b| b.entities.iter()).enumerate() {
                if e.source != 0 {
                    in_layouts.insert(e.source, (l.block.clone(), i));
                }
            }
        }
    }
    let mut layout_groups = vec![];
    for (mut g, members) in groups {
        g.members = members.iter().filter_map(|h| report.group_members.get(h).copied().flatten()).collect();
        if g.members.is_empty() {
            // Objects of one layout.
            let places: Vec<&(String, usize)> = members.iter().filter_map(|h| in_layouts.get(&u64::from_str_radix(h.trim(), 16).ok()?)).collect();
            if !places.is_empty() && places.iter().all(|p| p.0 == places[0].0) {
                if places.len() < members.len() {
                    *report.unsupported.entry("GROUP".into()).or_default() += 1;
                }
                let block = places[0].0.clone();
                layout_groups.push(draftwork_core::LayoutGroup { block, members: places.iter().map(|p| p.1).collect(), group: g });
                continue;
            }
        }
        // Groups of objects of several spaces are not kept.
        if g.members.len() < members.len() {
            *report.unsupported.entry("GROUP".into()).or_default() += 1;
        }
        if !g.members.is_empty() {
            kept.push(g);
        }
    }
    doc.edit_groups(|list| *list = kept);
    doc.set_layout_groups(layout_groups);
    // Dimensions of the layouts: tied to objects of their layout, named by their places
    // in its block; checked in the layout, then stored by places.
    let place_of = |h: &str| u64::from_str_radix(h.trim(), 16).ok().and_then(|h| in_layouts.get(&h)).cloned();
    let mut in_paper: HashMap<String, Vec<(usize, usize, Vec<draftwork_core::DimRef>, Option<Vec<draftwork_core::DimBreak>>)>> = HashMap::new();
    for (dim, count, refs) in assocs {
        let of = |h: &str| report.group_members.get(h).copied().flatten();
        // The object of a reference: by id in the model, by place in a layout.
        let paper = if of(&dim).is_none() { place_of(&dim) } else { None };
        let object = |h: &str| match &paper {
            Some((block, _)) => place_of(h).filter(|p| p.0 == *block).map(|p| draftwork_core::EntityId(p.1 as u64)),
            None => of(h),
        };
        let kind_of = |id: draftwork_core::EntityId| match &paper {
            Some((block, _)) => doc.block(block).and_then(|b| b.entities.get(id.0 as usize)).map(|e| &e.kind),
            None => doc.entity(id).map(|e| &e.kind),
        };
        let found: Vec<draftwork_core::DimRef> = refs
            .into_iter()
            .filter_map(|(path, o, r)| {
                // The object, inside the blocks of an insert: its place in each block.
                // In a layout, through a viewport: an object of the model.
                let resolve = |path: &[String]| -> Option<(draftwork_core::EntityId, Option<draftwork_core::BlockPath>, Option<draftwork_core::EntityId>)> {
                    let first = object(path.first()?)?;
                    let through = paper.is_some() && path.len() > 1 && matches!(kind_of(first), Some(draftwork_core::EntityKind::Viewport(_)));
                    let (id, viewport, rest) = if through { (of(&path[1])?, Some(first), &path[2..]) } else { (first, None, &path[1..]) };
                    let mut indices = vec![];
                    let mut kind = if through { &doc.entity(id)?.kind } else { kind_of(id)? };
                    for h in rest {
                        let draftwork_core::EntityKind::Insert(ins) = kind else { return None };
                        let source = u64::from_str_radix(h, 16).ok()?;
                        let (i, e) = doc.block(&ins.block)?.entities.iter().enumerate().find(|(_, e)| e.source == source)?;
                        indices.push(i as u32);
                        kind = &e.kind;
                    }
                    let inner = if indices.is_empty() { None } else { Some(draftwork_core::BlockPath::new(&indices)?) };
                    Some((id, inner, viewport))
                };
                let (id, inner, viewport) = resolve(&path)?;
                let (other, other_inner) = match o {
                    Some(o) => {
                        let (o, inner, v) = resolve(&o)?;
                        // Both in the same space.
                        if v != viewport && v.is_some() {
                            return None;
                        }
                        (Some(o), inner)
                    }
                    None => (None, None),
                };
                Some(draftwork_core::DimRef { id, other, inner, other_inner, viewport, ..r })
            })
            .collect();
        if let Some((block, at)) = paper {
            in_paper.entry(block).or_default().push((at, count, found, None));
            continue;
        }
        let refs = of(&dim).map(|id| doc.checked_references(id, found)).unwrap_or_default();
        if refs.len() < count {
            *report.unsupported.entry("DIMASSOC".into()).or_default() += 1;
        }
        if let Some(id) = of(&dim).filter(|_| !refs.is_empty()) {
            doc.set_references(id, refs);
        }
    }
    for (dim, refs) in breaks {
        let of = |h: &str| report.group_members.get(h).copied().flatten();
        let is_dim = |id: draftwork_core::EntityId| matches!(doc.entity(id).map(|e| &e.kind), Some(EntityKind::Dimension(_)));
        let paper = if of(&dim).is_none() { place_of(&dim) } else { None };
        let object = |h: &str| match &paper {
            Some((block, _)) => place_of(h).filter(|p| p.0 == *block).map(|p| draftwork_core::EntityId(p.1 as u64)),
            None => of(h),
        };
        let found: Vec<draftwork_core::DimBreak> = refs
            .iter()
            .filter_map(|b| match b {
                BreakRef::Object(h) => object(h).map(draftwork_core::DimBreak::Object),
                BreakRef::Manual(p, q) => Some(draftwork_core::DimBreak::Manual(*p, *q)),
            })
            .collect();
        if found.len() < refs.len() {
            *report.unsupported.entry("BREAKDATA".into()).or_default() += 1;
        }
        if let Some((block, at)) = paper {
            let list = in_paper.entry(block).or_default();
            match list.iter_mut().find(|x| x.0 == at) {
                Some(x) => x.3 = Some(found),
                None => list.push((at, 0, vec![], Some(found))),
            }
            continue;
        }
        let Some(id) = of(&dim).filter(|id| is_dim(*id)) else {
            *report.unsupported.entry("BREAKDATA".into()).or_default() += 1;
            continue;
        };
        if !found.is_empty() {
            doc.set_breaks(id, found);
        }
    }
    for (block, dims) in in_paper {
        let paper = doc.extract_space(&block);
        let ids: Vec<draftwork_core::EntityId> = paper.entities().map(|e| e.id).collect();
        let Some(mut b) = doc.block(&block).cloned() else { continue };
        for (at, count, found, breaks) in dims {
            let (Some(&dim), Some(EntityKind::Dimension(d))) = (ids.get(at), b.entities.get_mut(at).map(|e| &mut e.kind)) else {
                *report.unsupported.entry("DIMASSOC".into()).or_default() += 1;
                continue;
            };
            // Those through a viewport are of the model: kept.
            let (model, found): (Vec<_>, Vec<_>) = found.into_iter().partition(|r| r.viewport.is_some());
            let mut probe = d.clone();
            probe.assoc = found;
            probe.map_objects(|p| ids.get(p.0 as usize).copied());
            let mut refs = paper.checked_references(dim, probe.assoc);
            if refs.len() + model.len() < count {
                *report.unsupported.entry("DIMASSOC".into()).or_default() += 1;
            }
            // Back to places.
            refs.iter_mut().for_each(|r| {
                r.id = draftwork_core::EntityId(ids.iter().position(|i| *i == r.id).unwrap_or(0) as u64);
                r.other = r.other.and_then(|o| ids.iter().position(|i| *i == o)).map(|i| draftwork_core::EntityId(i as u64));
            });
            refs.extend(model);
            refs.sort_by_key(|r| r.slot);
            d.assoc = refs;
            d.breaks = breaks.unwrap_or_default();
        }
        doc.insert_block(b);
    }
    read_dwgprops(&pairs, &mut doc);
    report.entities = doc.entity_count();
    report.blocks = doc.blocks().filter(|b| !b.name.starts_with('*')).count();
    report.layers = doc.layers.len();
    // Fields of the texts, their objects named by id.
    let fields = read_fields(&pairs);
    if !fields.is_empty() {
        let ids: HashMap<String, draftwork_core::EntityId> = doc.entities().filter(|e| e.source != 0).map(|e| (format!("{:X}", e.source), e.id)).collect();
        let resolve = |code: &str| -> String {
            let mut out = String::new();
            let mut rest = code;
            const TAG: &str = "%<\\_ObjHandle ";
            while let Some(i) = rest.find(TAG) {
                out.push_str(&rest[..i]);
                let tail = &rest[i + TAG.len()..];
                let end = tail.find(">%").unwrap_or(tail.len());
                let id = ids.get(tail[..end].trim()).map_or(0, |id| id.0);
                out.push_str(&format!("%<\\_ObjId {id}>%"));
                rest = &tail[(end + 2).min(tail.len())..];
            }
            out.push_str(rest);
            out
        };
        let set = |e: &mut draftwork_core::Entity| {
            let code = fields.get(&e.source).map(|c| resolve(c));
            match &mut e.kind {
                EntityKind::Text(t) => t.field = code,
                EntityKind::MText(m) => m.field = code,
                EntityKind::AttDef(a) => a.text.field = code,
                EntityKind::Insert(i) => {
                    for a in &mut i.attributes {
                        a.text.field = fields.get(&a.source).map(|c| resolve(c));
                    }
                }
                _ => {}
            }
        };
        // Texts, attribute definitions and inserts with attributes that have fields.
        let has = |e: &draftwork_core::Entity| {
            fields.contains_key(&e.source) || matches!(&e.kind, EntityKind::Insert(i) if i.attributes.iter().any(|a| fields.contains_key(&a.source)))
        };
        let texts: Vec<_> = doc.entities().filter(|e| has(e)).map(|e| e.id).collect();
        for id in texts {
            doc.modify(id, set);
        }
        doc.retain_block_entities(|e| {
            if has(e) {
                set(e);
            }
            true
        });
    }
    // Layers referenced by entities but not defined are already created by `add`.
    doc.clear_history();
    doc.dropped = report.losses();
    // What is not read comes back when the drawing is saved in DXF.
    let kept = crate::keep::collect(&pairs, &report.unread, &report.version);
    if !kept.entities.is_empty() || !kept.objects.is_empty() || !kept.xdata.is_empty() || !kept.sections.is_empty() {
        doc.dxf_kept = Some(std::sync::Arc::new(kept));
    }
    Ok((doc, report))
}

/// The fields of the texts (FIELD objects in their ACAD_FIELD dictionaries): the
/// handle of each text and its text with the field codes, the objects named by
/// `%<\_ObjHandle HANDLE>%`.
fn read_fields(pairs: &[Pair]) -> HashMap<u64, String> {
    let Some(start) = pairs.windows(2).position(|w| w[0].is(0, "SECTION") && w[1].code == 2 && w[1].value.trim().eq_ignore_ascii_case("OBJECTS")) else {
        return HashMap::new();
    };
    let records = split_records(&pairs[start + 2..]);
    let handle = |v: &str| u64::from_str_radix(v.trim(), 16).ok();
    let by_handle: HashMap<u64, &Rec> = records.iter().filter_map(|r| Some((handle(&r.get(5)?.value)?, r))).collect();
    // The entry of a dictionary.
    let entry = |r: &Rec, name: &str| -> Option<u64> {
        let i = r.pairs.iter().position(|p| p.code == 3 && p.value.trim() == name)?;
        r.pairs.get(i + 1).filter(|p| matches!(p.code, 350 | 360)).and_then(|p| handle(&p.value))
    };
    fn build(h: u64, by_handle: &HashMap<u64, &Rec>, depth: usize) -> Option<String> {
        let r = by_handle.get(&h).filter(|r| r.kind == "FIELD" && depth < 16)?;
        let body = &r.pairs[r.pairs.iter().position(|p| p.is(100, "AcDbField"))? + 1..];
        let mut code = String::new();
        let (mut children, mut objects) = (vec![], vec![]);
        for p in body {
            match p.code {
                2 | 3 if children.is_empty() && objects.is_empty() => code.push_str(&decode_unicode_escapes(&p.value)),
                360 => children.push(u64::from_str_radix(p.value.trim(), 16).ok()?),
                331 => objects.push(p.value.trim().to_uppercase()),
                _ => {}
            }
        }
        for (i, c) in children.iter().enumerate() {
            code = code.replace(&format!("%<\\_FldIdx {i}>%"), &format!("%<{}>%", build(*c, by_handle, depth + 1)?));
        }
        for (i, o) in objects.iter().enumerate() {
            code = code.replace(&format!("%<\\_ObjIdx {i}>%"), &format!("%<\\_ObjHandle {o}>%"));
        }
        Some(code)
    }
    let mut out = HashMap::new();
    for r in records.iter().filter(|r| r.kind == "DICTIONARY") {
        let Some(fields) = entry(r, "ACAD_FIELD").and_then(|h| by_handle.get(&h)) else { continue };
        let Some(owner) = r.get(330).and_then(|p| handle(&p.value)) else { continue };
        if let Some(code) = entry(fields, "TEXT").and_then(|h| build(h, &by_handle, 0)) {
            out.insert(owner, code);
        }
    }
    out
}

/// A break of a dimension as read: the handle of the object that makes it, or its points.
enum BreakRef {
    Object(String),
    Manual(Point2, Point2),
}

/// The BREAKDATA objects: the handle of the dimension and its breaks.
fn read_breaks(pairs: &[Pair]) -> Vec<(String, Vec<BreakRef>)> {
    let Some(start) = pairs.windows(2).position(|w| w[0].is(0, "SECTION") && w[1].code == 2 && w[1].value.trim().eq_ignore_ascii_case("OBJECTS")) else {
        return vec![];
    };
    split_records(&pairs[start + 2..])
        .iter()
        .filter(|r| r.kind == "BREAKDATA")
        .filter_map(|r| {
            let body = r.pairs.iter().position(|p| p.is(100, "AcDbBreakData")).map(|i| &r.pairs[i + 1..])?;
            let dim = body.iter().find(|p| p.code == 330)?.value.trim().to_uppercase();
            let refs = body
                .split(|p| p.is(100, "AcDbBreakPointRef"))
                .skip(1)
                .filter_map(|part| {
                    let get = |c: i32| part.iter().find(|p| p.code == c);
                    let pt = |c: i32| Point2::new(get(c).map_or(0.0, |p| p.f()), get(c + 10).map_or(0.0, |p| p.f()));
                    match get(71).map_or(0, |p| p.i()) {
                        2 => Some(BreakRef::Manual(pt(10), pt(11))),
                        _ => get(331).map(|h| BreakRef::Object(h.value.trim().to_uppercase())),
                    }
                })
                .collect();
            Some((dim, refs))
        })
        .collect()
}

/// Handle of a dimension, its tied points, and the handles of the objects (and of the
/// second one of an intersection) it follows.
type Association = (String, usize, Vec<(Vec<String>, Option<Vec<String>>, draftwork_core::DimRef)>);

/// The DIMASSOC objects: the handle of the dimension, how many of its points are tied,
/// and the handle of every object it follows.
fn read_associations(pairs: &[Pair]) -> Vec<Association> {
    let Some(start) = pairs.windows(2).position(|w| w[0].is(0, "SECTION") && w[1].code == 2 && w[1].value.trim().eq_ignore_ascii_case("OBJECTS")) else {
        return vec![];
    };
    // The vertices of the polylines of the old kind (POLYLINE): AutoCAD names a segment
    // with the polyline and its first vertex.
    let mut vertices: HashMap<String, (String, u32)> = HashMap::new();
    let mut owner: Option<(String, u32)> = None;
    for r in split_records(pairs) {
        match r.kind.as_str() {
            "POLYLINE" => owner = r.s(5).map(|h| (h.trim().to_uppercase(), 0)),
            "VERTEX" => {
                if let (Some((poly, n)), Some(h)) = (owner.as_mut(), r.s(5))
                    && r.i(70).unwrap_or(0) & 16 == 0
                {
                    vertices.insert(h.trim().to_uppercase(), (poly.clone(), *n));
                    *n += 1;
                }
            }
            _ => owner = None,
        }
    }
    split_records(&pairs[start + 2..])
        .iter()
        .filter(|r| r.kind == "DIMASSOC")
        .filter_map(|r| {
            // After the subclass mark: the dimension, the points present, one by one.
            let body = r.pairs.iter().position(|p| p.code == 100 && p.value.trim() == "AcDbDimAssoc").map(|i| &r.pairs[i + 1..])?;
            let dim = body.iter().find(|p| p.code == 330)?.value.trim().to_uppercase();
            let flags = body.iter().find(|p| p.code == 90).map(|p| p.i()).unwrap_or(0);
            let mut slots = (0..4u8).filter(|s| flags >> s & 1 != 0);
            let mut out = vec![];
            let mut count = (flags & 15).count_ones() as usize;
            // After a 75 = 1 comes the point a perpendicular or tangent was drawn from, as
            // a reference that is no point of the dimension.
            let mut nested = false;
            for part in body.split(|p| p.code == 1 && p.value.trim() == "AcDbOsnapPointRef").skip(1) {
                let inner = std::mem::replace(&mut nested, part.iter().any(|p| p.code == 75 && p.i() != 0));
                if inner {
                    continue;
                }
                let Some(slot) = slots.next() else { break };
                // A point that follows nothing.
                if !part.iter().any(|p| p.code == 331) {
                    count -= 1;
                    continue;
                }
                let get = |c: i32| part.iter().find(|p| p.code == c);
                let kind = get(72).and_then(|p| draftwork_core::PointRef::from_code(p.i()));
                // Objects inside blocks are named after the inserts they are in.
                let named: Vec<String> = part.iter().filter(|p| p.code == 331).map(|p| p.value.trim().to_uppercase()).collect();
                // A segment of a POLYLINE: the polyline and the vertex it starts from.
                let vertex = match named.as_slice() {
                    [poly, v] => vertices.get(v).filter(|x| x.0 == *poly).map(|x| x.1 + 1),
                    _ => None,
                };
                let path = if vertex.is_some() { named[..1].to_vec() } else { named };
                let others: Vec<String> = part.iter().filter(|p| p.code == 332).map(|p| p.value.trim().to_uppercase()).collect();
                let crossing = matches!(kind, Some(draftwork_core::PointRef::Intersection | draftwork_core::PointRef::Apparent));
                let named = |p: &[String]| !p.is_empty() && p.len() <= 1 + draftwork_core::BlockPath::MAX;
                let fits = named(&path) && if crossing { named(&others) } else { others.is_empty() };
                if let (Some(kind), true) = (kind, fits) {
                    let segment = vertex.unwrap_or_else(|| get(91).map_or(0, |p| p.i().max(0) as u32));
                    let r = draftwork_core::DimRef { slot, id: Default::default(), other: None, kind, segment, param: get(40).map_or(0.0, |p| p.f()), inner: None, other_inner: None, viewport: None };
                    out.push((path, crossing.then_some(others), r));
                }
            }
            Some((dim, count, out))
        })
        .collect()
}

/// The multileader styles; the names of the table entries and of the styles go to the
/// report (the multileaders refer to them by handle).
fn mleader_styles(pairs: &[Pair], report: &mut ImportReport) -> Vec<draftwork_core::mleader::MLeaderStyle> {
    use draftwork_core::mleader::{MLeaderStyle, Refers, style_refers};
    let recs = split_records(pairs);
    if !recs.iter().any(|r| r.kind == "MLEADERSTYLE" || r.kind == "MULTILEADER") {
        return vec![];
    }
    for r in &recs {
        if matches!(r.kind.as_str(), "STYLE" | "LTYPE" | "BLOCK_RECORD")
            && let (Some(h), Some(n)) = (r.s(5), r.s(2))
        {
            report.names.insert(h.trim().to_uppercase(), decode_unicode_escapes(&n));
        }
        if r.kind == "DICTIONARY" {
            let mut name = None;
            for p in r.pairs {
                match p.code {
                    3 => name = Some(decode_unicode_escapes(&p.value)),
                    350 | 360 => {
                        if let Some(n) = name.take() {
                            report.names.entry(p.value.trim().to_uppercase()).or_insert(n);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let mut out = vec![];
    for r in recs.iter().filter(|r| r.kind == "MLEADERSTYLE") {
        let Some(name) = r.s(5).and_then(|h| report.names.get(&h.trim().to_uppercase()).cloned()) else { continue };
        let Some(start) = r.pairs.iter().position(|p| p.code == 100 && p.value.trim() == "AcDbMLeaderStyle") else { continue };
        let groups = r.pairs[start + 1..]
            .iter()
            .take_while(|p| p.code != 1001)
            .map(|p| match style_refers(p.code) {
                Some(Refers::Linetype | Refers::Block | Refers::TextStyle | Refers::MLeaderStyle) => {
                    (p.code, report.names.get(&p.value.trim().to_uppercase()).cloned().unwrap_or_default())
                }
                None => (p.code, decode_unicode_escapes(&p.value)),
            })
            .collect();
        out.push(MLeaderStyle { name, groups });
    }
    out
}

/// The groups of a multileader, to write it back; `None` for those with block labels
/// (they name entities of a block, which have no names).
fn mleader_data(rec: &Rec, report: &ImportReport) -> Option<draftwork_core::mleader::MLeaderData> {
    use draftwork_core::mleader::{MLeaderData, Part};
    let start = rec.pairs.iter().position(|p| p.code == 100 && p.value.trim() == "AcDbMLeader")?;
    let mut part = Part::Entity;
    let mut groups = vec![];
    for p in rec.pairs[start + 1..].iter().take_while(|p| p.code != 1001) {
        part = part.next(p.code, &p.value);
        let value = match part.refers(p.code) {
            Some(_) => report.names.get(&p.value.trim().to_uppercase()).cloned().unwrap_or_default(),
            None => decode_unicode_escapes(&p.value),
        };
        if part == Part::Entity && p.code == 330 {
            return None;
        }
        groups.push((p.code, value));
    }
    // A complete one: the data of the entity follow the context.
    groups.iter().any(|g| g.0 == 172).then_some(MLeaderData { groups, moved: draftwork_geom::Affine2::IDENTITY })
}

/// The GROUP objects and the handles of their members; their names are in the
/// dictionaries that own them.
fn read_groups(pairs: &[Pair]) -> Vec<(draftwork_core::Group, Vec<String>)> {
    let Some(start) = pairs.windows(2).position(|w| w[0].is(0, "SECTION") && w[1].code == 2 && w[1].value.trim().eq_ignore_ascii_case("OBJECTS")) else {
        return vec![];
    };
    let recs = split_records(&pairs[start + 2..]);
    if !recs.iter().any(|r| r.kind == "GROUP") {
        return vec![];
    }
    let mut names: HashMap<String, String> = HashMap::new();
    for r in recs.iter().filter(|r| r.kind == "DICTIONARY") {
        let mut name = None;
        for p in r.pairs {
            match p.code {
                3 => name = Some(decode_unicode_escapes(&p.value)),
                350 | 360 => {
                    if let Some(n) = name.take() {
                        names.insert(p.value.trim().to_uppercase(), n);
                    }
                }
                _ => {}
            }
        }
    }
    recs.iter()
        .filter(|r| r.kind == "GROUP")
        .filter_map(|r| {
            let name = names.get(&r.s(5)?.trim().to_uppercase())?.clone();
            let members = r.pairs.iter().filter(|p| p.code == 340).map(|p| p.value.trim().to_uppercase()).collect();
            let g = draftwork_core::Group {
                name,
                description: decode_unicode_escapes(&r.s(300).unwrap_or_default()),
                selectable: r.i(71).unwrap_or(1) != 0,
                members: vec![],
            };
            Some((g, members))
        })
        .collect()
}

/// Leaders without overrides have the arrowhead of their dimension style.
fn leader_sizes(doc: &mut Document) {
    let styles: HashMap<String, f64> = doc.dim_styles.iter().map(|s| (s.name.to_uppercase(), s.arrow_size * if s.scale > 0.0 { s.scale } else { 1.0 })).collect();
    let fix = |e: &mut Entity| {
        if let EntityKind::Leader(l) = &mut e.kind
            && l.arrow_size < 0.0
        {
            l.arrow_size = styles.get(&l.style.to_uppercase()).copied().unwrap_or(2.5);
        }
    };
    let ids: Vec<_> = doc.entities().filter(|e| matches!(&e.kind, EntityKind::Leader(_))).map(|e| e.id).collect();
    for id in ids {
        doc.modify(id, fix);
    }
    doc.retain_block_entities(|e| {
        fix(e);
        true
    });
}

// ------------------------------------------------------------------ record

/// Record of an entity/object: type and following pairs.
struct Rec<'a> {
    kind: String,
    pairs: &'a [Pair],
}

impl<'a> Rec<'a> {
    fn get(&self, code: i32) -> Option<&'a Pair> {
        self.pairs.iter().find(|p| p.code == code)
    }
    fn f(&self, code: i32) -> Option<f64> {
        self.get(code).map(|p| p.f())
    }
    fn fd(&self, code: i32, default: f64) -> f64 {
        self.f(code).unwrap_or(default)
    }
    fn i(&self, code: i32) -> Option<i64> {
        self.get(code).map(|p| p.i())
    }
    fn s(&self, code: i32) -> Option<String> {
        self.get(code).map(|p| decode_unicode_escapes(&p.value))
    }
    fn pt(&self, xcode: i32) -> Option<Point2> {
        let x = self.f(xcode)?;
        let y = self.fd(xcode + 10, 0.0);
        Some(Point2::new(x, y))
    }
    fn pt0(&self, xcode: i32) -> Point2 {
        self.pt(xcode).unwrap_or(Point2::ZERO)
    }
    /// True if the extrusion has a negative Z (OCS mirrored with respect to WCS).
    fn mirrored_ocs(&self) -> bool {
        self.f(230).is_some_and(|z| z < 0.0)
    }
}

/// Splits a list of pairs into records starting with code 0.
fn split_records(pairs: &[Pair]) -> Vec<Rec<'_>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < pairs.len() {
        if pairs[i].code == 0 {
            let start = i + 1;
            let mut end = start;
            while end < pairs.len() && pairs[end].code != 0 {
                end += 1;
            }
            out.push(Rec { kind: pairs[i].value.trim().to_uppercase(), pairs: &pairs[start..end] });
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

// ------------------------------------------------------------------ header

/// The drawing properties of a DXF 2000 file: the DWGPROPS record (the creation date
/// too, when the header has none).
fn read_dwgprops(pairs: &[Pair], doc: &mut Document) {
    let Some(r) = split_records(pairs).into_iter().find(|r| r.kind == "XRECORD" && r.s(1).is_some_and(|c| c == "DWGPROPS COOKIE")) else { return };
    let p = &mut doc.header.properties;
    if !p.is_empty() {
        return;
    }
    let mut ones = 0;
    for x in r.pairs {
        let v = decode_unicode_escapes(&x.value);
        match x.code {
            1 => {
                ones += 1;
                if ones == 2 {
                    p.hyperlink_base = v;
                }
            }
            2 => p.title = v,
            3 => p.subject = v,
            4 => p.author = v,
            6 => p.comments = v,
            7 => p.keywords = v,
            8 => p.last_saved_by = v,
            9 => p.revision = v,
            300..=309 => {
                if let Some((k, val)) = v.split_once('=')
                    && !k.is_empty()
                {
                    p.custom.push((k.to_string(), val.to_string()));
                }
            }
            41 if doc.header.created.is_none() => doc.header.created = Some(x.f()).filter(|j| *j > 0.0),
            _ => {}
        }
    }
}

fn read_header(pairs: &[Pair], doc: &mut Document, report: &mut ImportReport) {
    let mut i = 0;
    // UCSORG, UCSXDIR, UCSYDIR as they are read.
    let mut ucs = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    while i < pairs.len() {
        if pairs[i].code == 9 {
            let name = pairs[i].value.trim().to_uppercase();
            let start = i + 1;
            let mut end = start;
            while end < pairs.len() && pairs[end].code != 9 {
                end += 1;
            }
            let vals = Rec { kind: name.clone(), pairs: &pairs[start..end] };
            let h = &mut doc.header;
            match name.as_str() {
                "$ACADVER" => {
                    h.version = vals.s(1).unwrap_or_default();
                    report.version = h.version.clone();
                }
                "$LTSCALE" => h.ltscale = vals.fd(40, 1.0),
                "$TDCREATE" => h.created = vals.f(40).filter(|j| *j > 0.0),
                "$TDUCREATE" if h.created.is_none() => h.created = vals.f(40).filter(|j| *j > 0.0).map(draftwork_core::fields::Moment::local_julian),
                // Drawing properties (DXF 2004 and later).
                "$TITLE" => h.properties.title = vals.s(1).unwrap_or_default(),
                "$SUBJECT" => h.properties.subject = vals.s(1).unwrap_or_default(),
                "$AUTHOR" => h.properties.author = vals.s(1).unwrap_or_default(),
                "$KEYWORDS" => h.properties.keywords = vals.s(1).unwrap_or_default(),
                "$COMMENTS" => h.properties.comments = vals.s(1).unwrap_or_default(),
                "$LASTSAVEDBY" => h.properties.last_saved_by = vals.s(1).unwrap_or_default(),
                "$REVISIONNUMBER" => h.properties.revision = vals.s(1).unwrap_or_default(),
                "$HYPERLINKBASE" => h.properties.hyperlink_base = vals.s(1).unwrap_or_default(),
                "$CUSTOMPROPERTYTAG" => h.properties.custom.push((vals.s(1).unwrap_or_default(), String::new())),
                "$CUSTOMPROPERTY" => {
                    if let Some(last) = h.properties.custom.last_mut() {
                        last.1 = vals.s(1).unwrap_or_default();
                    }
                }
                "$PDMODE" => h.pdmode = vals.i(70).unwrap_or(0) as i32,
                "$PDSIZE" => h.pdsize = vals.fd(40, 0.0),
                "$TEXTSIZE" => h.text_size = vals.fd(40, 2.5),
                "$CLAYER" => h.current_layer = vals.s(8).unwrap_or_else(|| "0".into()),
                "$INSUNITS" => h.insunits = vals.i(70).unwrap_or(4) as i16,
                "$MEASUREMENT" => h.measurement = vals.i(70).unwrap_or(1) as i16,
                "$DIMSCALE" => h.dimscale = vals.fd(40, 1.0),
                "$CANNOSCALE" => {
                    if let Some(s) = vals.s(2).and_then(|n| parse_scale_name(&n)) {
                        h.annotation_scale = s;
                    }
                }
                "$FILLETRAD" => h.fillet_radius = vals.fd(40, 0.0),
                "$INSBASE" => h.insbase = vals.pt0(10),
                "$LUNITS" => h.lunits = vals.i(70).unwrap_or(2).clamp(1, 5) as i16,
                "$LUPREC" => h.luprec = vals.i(70).unwrap_or(4).clamp(0, 8) as i16,
                "$AUNITS" => h.aunits = vals.i(70).unwrap_or(0).clamp(0, 4) as i16,
                "$AUPREC" => h.auprec = vals.i(70).unwrap_or(0).clamp(0, 8) as i16,
                "$ANGDIR" => h.angdir = vals.i(70).unwrap_or(0) == 1,
                "$LIMMIN" => h.limmin = vals.pt0(10),
                "$LIMMAX" => h.limmax = vals.pt0(10),
                "$LIMCHECK" => h.limcheck = vals.i(70).unwrap_or(0) == 1,
                "$UCSORG" | "$UCSXDIR" | "$UCSYDIR" => {
                    let v = [vals.fd(10, 0.0), vals.fd(20, 0.0), vals.fd(30, 0.0)];
                    match name.as_str() {
                        "$UCSORG" => ucs.0 = v,
                        "$UCSXDIR" => ucs.1 = v,
                        _ => ucs.2 = v,
                    }
                    h.ucs = draftwork_core::Ucs::from_axes(ucs.0, ucs.1, ucs.2);
                }
                "$TEXTSTYLE" => h.current_text_style = vals.s(7).unwrap_or_else(|| "Standard".into()),
                "$DIMSTYLE" => h.current_dim_style = vals.s(2).unwrap_or_else(|| "ISO-25".into()),
                _ => {}
            }
            i = end;
        } else {
            i += 1;
        }
    }
    if doc.header.ltscale <= 0.0 {
        doc.header.ltscale = 1.0;
    }
}

// ------------------------------------------------------------------ tables

fn read_color(rec: &Rec, code_aci: i32) -> Color {
    if let Some(tc) = rec.i(420) {
        return Color::True(Rgb::from_u32(tc as u32));
    }
    match rec.i(code_aci) {
        None | Some(256) => Color::ByLayer,
        Some(0) => Color::ByBlock,
        Some(v) => {
            let a = v.unsigned_abs().min(255) as u8;
            Color::Aci(a.max(1))
        }
    }
}

fn read_tables(pairs: &[Pair], doc: &mut Document, records: &mut HashMap<String, String>) {
    // Text style handle -> name (DIMSTYLE code 340 refers to the text style).
    let mut style_handles: HashMap<String, String> = HashMap::new();
    // Block record handle -> name (the arrowheads of the DIMSTYLEs, listed after them).
    let block_names: HashMap<String, String> = split_records(pairs)
        .iter()
        .filter(|r| r.kind == "BLOCK_RECORD")
        .filter_map(|r| Some((r.s(5)?.trim().to_uppercase(), decode_unicode_escapes(&r.s(2)?))))
        .collect();
    for rec in split_records(pairs) {
        match rec.kind.as_str() {
            "BLOCK_RECORD" => {
                // Code 340 points to the LAYOUT object of a paper space block.
                if let (Some(h), Some(n)) = (rec.s(340), rec.s(2)) {
                    records.insert(h.trim().to_uppercase(), n);
                }
            }
            "LAYER" => {
                let Some(name) = rec.s(2) else { continue };
                let mut l = Layer::new(&name);
                let aci = rec.i(62).unwrap_or(7);
                l.on = aci >= 0;
                l.color = match read_color(&rec, 62) {
                    Color::ByLayer | Color::ByBlock => Color::WHITE,
                    c => c,
                };
                let flags = rec.i(70).unwrap_or(0);
                l.frozen = flags & 1 != 0;
                l.locked = flags & 4 != 0;
                l.linetype = rec.s(6).unwrap_or_else(|| "Continuous".into());
                l.lineweight = rec.i(370).map(|v| LineWeight::from_dxf(v as i16)).unwrap_or(LineWeight::Default);
                l.plot = rec.i(290).unwrap_or(1) != 0;
                doc.layers.insert(l);
            }
            "LTYPE" => {
                let Some(name) = rec.s(2) else { continue };
                let pattern: Vec<f64> = rec.pairs.iter().filter(|p| p.code == 49).map(|p| p.f()).collect();
                let desc = rec.s(3).unwrap_or_default();
                doc.linetypes.insert(Linetype { name, description: desc, pattern });
            }
            "DIMSTYLE" => {
                let Some(name) = rec.s(2) else { continue };
                let mut d = draftwork_core::DimStyle::iso25(&name);
                d.text_height = rec.fd(140, d.text_height);
                d.arrow_size = rec.fd(41, d.arrow_size);
                d.ext_offset = rec.fd(42, d.ext_offset);
                d.ext_extend = rec.fd(44, d.ext_extend);
                d.baseline_spacing = rec.fd(43, d.baseline_spacing);
                d.text_gap = rec.fd(147, d.text_gap);
                d.scale = rec.fd(40, d.scale);
                d.decimals = rec.i(271).unwrap_or(d.decimals as i64).clamp(0, 8) as usize;
                if let Some(c) = rec.i(278).and_then(|c| char::from_u32(c as u32)) {
                    d.decimal_separator = c;
                }
                // AutoCAD marks annotative styles with this xdata (second value 1 = annotative).
                d.text_above = rec.i(77).unwrap_or(0) != 0;
                d.text_just = rec.i(280).unwrap_or(0).clamp(0, 4) as u8;
                d.fit = rec.i(289).unwrap_or(3).clamp(0, 3) as u8;
                d.inside_horizontal = rec.i(73).unwrap_or(0) != 0;
                d.text_move = rec.i(279).unwrap_or(0).clamp(0, 2) as u8;
                d.outside_horizontal = rec.i(74).unwrap_or(0) != 0;
                d.text_inside = rec.i(174).unwrap_or(0) != 0;
                d.suppress_outside_arrows = rec.i(175).unwrap_or(0) != 0;
                d.force_line = rec.i(172).unwrap_or(0) != 0;
                d.suppress_ext1 = rec.i(75).unwrap_or(0) != 0;
                d.suppress_ext2 = rec.i(76).unwrap_or(0) != 0;
                d.tolerance = rec.i(71).unwrap_or(0) != 0;
                d.tol_plus = rec.fd(47, 0.0);
                d.tol_minus = rec.fd(48, 0.0);
                // Units, limits, alternate units, prefix and suffix.
                d.limits = rec.i(72).unwrap_or(0) != 0;
                d.tol_decimals = rec.i(272).unwrap_or(d.tol_decimals as i64).clamp(0, 8) as usize;
                d.tol_height = rec.fd(146, d.tol_height);
                d.unit = draftwork_core::LinearUnit::from_code(rec.i(277).unwrap_or(2));
                d.fraction_format = rec.i(276).unwrap_or(0);
                d.zero_suppression = rec.i(78).unwrap_or(d.zero_suppression as i64).clamp(0, 15) as u8;
                d.linear_factor = rec.fd(144, 1.0);
                d.round_off = rec.fd(45, 0.0);
                d.angle_unit = draftwork_core::AngleUnit::from_code(rec.i(275).unwrap_or(0));
                d.angle_decimals = rec.i(179).filter(|v| *v >= 0).map(|v| v.min(8) as usize);
                d.alt_units = rec.i(170).unwrap_or(0) != 0;
                d.alt_factor = rec.fd(143, d.alt_factor);
                d.alt_decimals = rec.i(171).unwrap_or(d.alt_decimals as i64).clamp(0, 8) as usize;
                d.alt_unit = draftwork_core::LinearUnit::from_code(rec.i(273).unwrap_or(2));
                d.alt_zero_suppression = rec.i(285).unwrap_or(0).clamp(0, 15) as u8;
                d.alt_round_off = rec.fd(148, 0.0);
                // Arrowheads: blocks by handle (by name before AutoCAD 2000), and colors.
                let arrow = |handle: i32, name: i32| {
                    let n = rec.s(handle).and_then(|h| block_names.get(&h.trim().to_uppercase()).cloned()).or_else(|| rec.s(name).map(|n| decode_unicode_escapes(&n)));
                    n.map(|n| draftwork_core::arrow_name(&n)).unwrap_or_default()
                };
                if rec.i(173).unwrap_or(0) != 0 {
                    d.arrow1 = arrow(343, 6);
                    d.arrow2 = arrow(344, 7);
                } else {
                    d.arrow1 = arrow(342, 5);
                    d.arrow2 = d.arrow1.clone();
                }
                d.leader_arrow = arrow(341, -1);
                let color = |c: i32| match rec.i(c).unwrap_or(0) {
                    0 => Color::ByBlock,
                    256 => Color::ByLayer,
                    n => Color::Aci(n.clamp(1, 255) as u8),
                };
                d.line_color = color(176);
                d.ext_color = color(177);
                d.text_color = color(178);
                d.suffix = decode_unicode_escapes(&rec.s(3).unwrap_or_default());
                d.alt_suffix = decode_unicode_escapes(&rec.s(4).unwrap_or_default());
                if let Some(name) = rec.s(340).and_then(|h| style_handles.get(&h.trim().to_uppercase()).cloned()) {
                    d.text_style = name;
                }
                d.annotative = xdata_list(&rec, "AcadAnnotative", "AnnotativeData")
                    .is_some_and(|l| l.iter().filter(|p| p.code == 1070).nth(1).is_some_and(|p| p.i() == 1));
                if d.annotative && d.scale <= 0.0 {
                    d.scale = 1.0;
                }
                // The arc symbol and the jog angle: codes of DXF 2007 and later, xdata
                // of the older files.
                let xdata = |app: &str, code: i32, nth: usize| {
                    let at = rec.pairs.iter().position(|p| p.is(1001, app))?;
                    rec.pairs[at + 1..].iter().take_while(|p| p.code != 1001).filter(|p| p.code == code).nth(nth).cloned()
                };
                if let Some(v) = rec.i(90).or_else(|| xdata("ACAD_DSTYLE_DIMARC_LENGTH_SYMBOL", 1070, 1).map(|p| p.i())) {
                    d.arc_symbol = v.clamp(0, 2) as u8;
                }
                if let Some(v) = rec.f(50).map(deg_to_rad).or_else(|| xdata("ACAD_DSTYLE_DIMJOGGED_JOGANGLE_SYMBOL", 1040, 0).map(|p| p.f())) {
                    d.jog_angle = v;
                }
                // The break size: xdata, only when it is not that of the units.
                d.break_size = xdata("ACAD_DSTYLE_DIMBREAK", 1040, 0)
                    .map(|p| p.f())
                    .filter(|v| *v > 0.0)
                    .unwrap_or_else(|| draftwork_core::DimStyle::default_break_size(doc.header.measurement != 0));
                // Files without $CANNOSCALE (R2000, as written by Draftwork) keep the
                // annotation scale in the DIMSCALE of the annotative styles.
                if d.annotative && doc.header.annotation_scale == 1.0 {
                    doc.header.annotation_scale = d.scale;
                }
                doc.dim_styles.insert(d);
            }
            "STYLE" => {
                let Some(name) = rec.s(2) else { continue };
                if let Some(h) = rec.s(5) {
                    style_handles.insert(h.trim().to_uppercase(), name.clone());
                }
                if name.is_empty() {
                    continue; // unnamed shape styles
                }
                doc.text_styles.insert(TextStyle {
                    name,
                    font: rec.s(3).unwrap_or_default(),
                    height: rec.fd(40, 0.0),
                    width_factor: rec.fd(41, 1.0),
                    oblique: deg_to_rad(rec.fd(50, 0.0)),
                });
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ blocks

fn read_blocks(pairs: &[Pair], doc: &mut Document, report: &mut ImportReport) {
    let mut i = 0;
    while i < pairs.len() {
        if pairs[i].is(0, "BLOCK") {
            let head_start = i + 1;
            let mut j = head_start;
            while j < pairs.len() && pairs[j].code != 0 {
                j += 1;
            }
            let head = Rec { kind: "BLOCK".into(), pairs: &pairs[head_start..j] };
            let body_start = j;
            let mut end = body_start;
            while end < pairs.len() && !pairs[end].is(0, "ENDBLK") {
                end += 1;
            }
            let name = head.s(2).or_else(|| head.s(3)).unwrap_or_default();
            let flags = head.i(70).unwrap_or(0);
            if !name.is_empty() && flags & 4 != 0 {
                // External reference: what it contains is in the other drawing.
                let mut block = Block::new(&name, head.pt0(10));
                let path = decode_unicode_escapes(&head.s(1).unwrap_or_default());
                block.xref = Some(draftwork_core::xref::Xref { path, overlay: flags & 8 != 0, unloaded: head.i(71).unwrap_or(0) != 0, loaded: false });
                doc.insert_block(block);
            } else if !name.is_empty() {
                let mut block = Block::new(&name, head.pt0(10));
                block.source = head.s(5).and_then(|h| u64::from_str_radix(h.trim(), 16).ok()).unwrap_or(0);
                block.entities = read_entity_list(&pairs[body_start..end], report, true).0;
                doc.insert_block(block);
            }
            i = end + 1;
        } else {
            i += 1;
        }
    }
}

// ------------------------------------------------------------------ entities

/// Reads a list of entities; returns (model space, paper space) entities.
fn read_entity_list(pairs: &[Pair], report: &mut ImportReport, in_block: bool) -> (Vec<Entity>, Vec<Entity>) {
    let recs = split_records(pairs);
    let mut out = Vec::with_capacity(recs.len());
    let mut paper_out = Vec::new();
    // (handle, annotation handle) of every entity read, to join LEADERs and their MTEXT.
    let mut links: Vec<(Option<String>, Option<String>)> = Vec::new();
    let mut paper_links: Vec<(Option<String>, Option<String>)> = Vec::new();
    // Clipping boundary handles of the viewports (code 340 with the clip flag).
    let mut clips: Vec<Option<String>> = Vec::new();
    let mut paper_clips: Vec<Option<String>> = Vec::new();
    let mut i = 0;
    while i < recs.len() {
        let rec = &recs[i];
        i += 1;
        let paper = !in_block && rec.i(67).unwrap_or(0) == 1;
        let kind = match rec.kind.as_str() {
            "POLYLINE" => {
                let mut verts = Vec::new();
                while i < recs.len() && recs[i].kind == "VERTEX" {
                    verts.push(&recs[i]);
                    i += 1;
                }
                if i < recs.len() && recs[i].kind == "SEQEND" {
                    i += 1;
                }
                read_polyline(rec, &verts)
            }
            "INSERT" => {
                let mut attribs = Vec::new();
                if rec.i(66).unwrap_or(0) == 1 {
                    while i < recs.len() && recs[i].kind == "ATTRIB" {
                        attribs.push(&recs[i]);
                        i += 1;
                    }
                    if i < recs.len() && recs[i].kind == "SEQEND" {
                        i += 1;
                    }
                }
                // A Draftwork table is stored as an INSERT with the table data in xdata.
                read_table(rec).or_else(|| read_insert(rec, &attribs))
            }
            "VERTEX" | "SEQEND" | "ATTRIB" => continue,
            "MULTILEADER" | "MLEADER" => {
                let data = mleader_data(rec, report);
                if data.is_none() {
                    report.add_converted("multileaders", 1);
                }
                let mut kind = read_mleader(rec, report);
                if let Some(EntityKind::Insert(i)) = &mut kind {
                    i.mleader = data.map(std::sync::Arc::new);
                }
                kind
            }
            "ATTDEF" => Some(read_attdef(rec)),
            "LWPOLYLINE" => Some(read_lwpolyline(rec, rec.s(5).and_then(|h| report.vertices.remove(h.trim())))),
            "IMAGE" => read_image(rec, report),
            "MLINE" => read_mline(rec, report),
            "TOLERANCE" => read_tolerance(rec),
            _ => read_entity(rec),
        };
        match kind {
            Some(mut k) => {
                // Overrides that name a text style, a block or a linetype by handle: by
                // name, or dropped when the handle is not in the file.
                if let EntityKind::Dimension(d) = &mut k {
                    use draftwork_core::entity::DimValue;
                    d.overrides.other.retain_mut(|(_, v)| match v {
                        DimValue::Handle(h) => match report.names.get(h.as_str()) {
                            Some(n) => {
                                *v = DimValue::Text(n.clone());
                                true
                            }
                            None => false,
                        },
                        _ => true,
                    });
                }
                let link = (rec.s(5).map(|h| h.trim().to_uppercase()), rec.s(340).filter(|_| rec.kind == "LEADER").map(|h| h.trim().to_uppercase()));
                let mut clip = None;
                if let EntityKind::Viewport(v) = &mut k {
                    clip = rec.s(340).filter(|_| rec.i(90).unwrap_or(0) & 0x10000 != 0).map(|h| h.trim().to_uppercase());
                    v.frozen_layers = rec
                        .pairs
                        .iter()
                        .filter(|p| p.code == 331)
                        .filter_map(|p| report.layer_handles.get(&p.value.trim().to_uppercase()).cloned())
                        .collect();
                }
                let mut e = common_props(rec, k);
                if is_3d(rec) {
                    report.add_converted("3D objects (made flat)", 1);
                }
                if !in_block
                    && !paper
                    && let Some(m) = link.0.as_ref().and_then(|h| report.group_members.get_mut(h))
                {
                    // Any number, until the drawing gives its own.
                    e.id = draftwork_core::EntityId(out.len() as u64 + 1);
                    *m = Some(e.id);
                }
                if paper {
                    report.paper_space_skipped += 1;
                    paper_out.push(e);
                    paper_links.push(link);
                    paper_clips.push(clip);
                } else {
                    out.push(e);
                    links.push(link);
                    clips.push(clip);
                }
            }
            None => {
                *report.unsupported.entry(rec.kind.clone()).or_default() += 1;
                if let Some(h) = rec.s(5).and_then(|h| u64::from_str_radix(h.trim(), 16).ok()) {
                    report.unread.insert(h);
                }
            }
        }
    }
    join_viewport_clips(&mut out, &mut links, &clips);
    join_viewport_clips(&mut paper_out, &mut paper_links, &paper_clips);
    join_leader_texts(&mut out, &links);
    join_leader_texts(&mut paper_out, &paper_links);
    (out, paper_out)
}

/// Moves the clipping boundary of each clipped viewport into the viewport (as its
/// polygon); the boundary entity is dropped, the viewport is drawn as it.
fn join_viewport_clips(list: &mut Vec<Entity>, links: &mut Vec<(Option<String>, Option<String>)>, clips: &[Option<String>]) {
    let index: HashMap<String, usize> = links.iter().enumerate().filter_map(|(i, (h, _))| h.clone().map(|h| (h, i))).collect();
    let mut taken = vec![false; list.len()];
    for (i, clip) in clips.iter().enumerate() {
        let Some(j) = clip.as_ref().and_then(|h| index.get(h)).copied() else { continue };
        let Some(poly) = draftwork_core::geometry::closed_outline(&list[j].kind, 0.01) else { continue };
        if let EntityKind::Viewport(v) = &mut list[i].kind {
            v.clip = Some(poly);
            taken[j] = true;
        }
    }
    let mut k = 0;
    list.retain(|_| {
        k += 1;
        !taken[k - 1]
    });
    let mut k = 0;
    links.retain(|_| {
        k += 1;
        !taken[k - 1]
    });
}

/// Table written by Draftwork: INSERT with `DRAFTWORK` / `TABLE` xdata (`SMARTCAD`, the
/// name the program had before, in the files it wrote then).
fn read_table(rec: &Rec) -> Option<EntityKind> {
    let pairs = rec.pairs;
    let start = pairs.iter().position(|p| p.is(1001, "DRAFTWORK") || p.is(1001, "SMARTCAD"))?;
    let data = &pairs[start + 1..];
    if !data.first()?.is(1000, "TABLE") {
        return None;
    }
    let ints: Vec<i64> = data.iter().filter(|p| p.code == 1070).map(|p| p.i()).collect();
    let (rows, cols, title) = (*ints.first()? as usize, *ints.get(1)? as usize, *ints.get(2)? != 0);
    let x = data.iter().find(|p| p.code == 1010)?.f();
    let y = data.iter().find(|p| p.code == 1020)?.f();
    let reals: Vec<f64> = data.iter().filter(|p| p.code == 1040).map(|p| p.f()).collect();
    let texts: Vec<String> = data.iter().skip(1).filter(|p| p.code == 1000).map(|p| decode_unicode_escapes(&p.value)).collect();
    if rows == 0 || cols == 0 || reals.len() < 2 + rows + cols || texts.len() < rows * cols {
        return None;
    }
    let mut t = Table::new(Point2::new(x, y), rows, cols, 1.0, 1.0, reals[1]);
    t.rotation = reals[0];
    t.row_heights = reals[2..2 + rows].to_vec();
    t.col_widths = reals[2 + rows..2 + rows + cols].to_vec();
    t.cells = texts[..rows * cols].to_vec();
    t.title = title;
    Some(EntityKind::Table(t))
}

/// Moves the MTEXT annotation of each LEADER (code 340) into the leader.
fn join_leader_texts(list: &mut Vec<Entity>, links: &[(Option<String>, Option<String>)]) {
    let index: HashMap<&str, usize> = links.iter().enumerate().filter_map(|(i, (h, _))| h.as_deref().map(|h| (h, i))).collect();
    let mut taken = vec![false; list.len()];
    for (i, (_, annot)) in links.iter().enumerate() {
        let Some(j) = annot.as_deref().and_then(|a| index.get(a)).copied() else { continue };
        if let EntityKind::MText(m) = &list[j].kind {
            let m = m.clone();
            let props = Props::of(&list[j]);
            if let EntityKind::Leader(l) = &mut list[i].kind {
                l.text = Some(m);
                l.text_props = Some(props);
                taken[j] = true;
            }
        }
    }
    let mut k = 0;
    list.retain(|_| {
        k += 1;
        !taken[k - 1]
    });
}

/// Kinds written with their Z.
pub(crate) fn keeps_elevation(k: &EntityKind) -> bool {
    use EntityKind::*;
    matches!(k, Line(_) | Circle(_) | Arc(_) | Ellipse(_) | Polyline(_) | Point(_) | Text(_) | MText(_) | AttDef(_) | Insert(_))
}

/// Objects that are not flat (or not parallel to the drawing plane): they become flat.
fn is_3d(rec: &Rec) -> bool {
    let (nx, ny) = (rec.fd(210, 0.0), rec.fd(220, 0.0));
    let tilted = nx.abs() > 1e-6 || ny.abs() > 1e-6;
    let z = |c: i32| rec.fd(c, 0.0);
    let sloped = match rec.kind.as_str() {
        "LINE" => (z(30) - z(31)).abs() > 1e-9 * (1.0 + z(30).abs()),
        "3DFACE" => [30, 31, 32, 33].iter().any(|c| z(*c) != 0.0),
        _ => false,
    };
    tilted || sloped
}

fn common_props(rec: &Rec, kind: EntityKind) -> Entity {
    let mut e = Entity::new(kind);
    e.layer = rec.s(8).filter(|s| !s.is_empty()).unwrap_or_else(|| "0".into());
    e.color = read_color(rec, 62);
    e.linetype = rec.s(6).unwrap_or_else(|| "ByLayer".into());
    e.linetype_scale = rec.fd(48, 1.0);
    e.lineweight = rec.i(370).map(|v| LineWeight::from_dxf(v as i16)).unwrap_or(LineWeight::ByLayer);
    e.source = rec.s(5).and_then(|h| u64::from_str_radix(h.trim(), 16).ok()).unwrap_or(0);
    e.invisible = rec.i(60).unwrap_or(0) == 1 && rec.kind != "VIEWPORT";
    e.plinegen = rec.kind == "LWPOLYLINE" && rec.i(70).unwrap_or(0) & 128 != 0;
    if keeps_elevation(&e.kind) {
        let z = rec.fd(if rec.kind == "LWPOLYLINE" { 38 } else { 30 }, 0.0);
        e.elevation = if rec.mirrored_ocs() && rec.kind != "LINE" { -z } else { z };
    }
    e
}

/// Converts an OCS point to WCS for extrusion (0,0,-1).
fn ocs(p: Point2, mirrored: bool) -> Point2 {
    if mirrored { Point2::new(-p.x, p.y) } else { p }
}

fn ocs_angle(a: f64, mirrored: bool) -> f64 {
    if mirrored { normalize_angle(PI - a) } else { a }
}

fn read_entity(rec: &Rec) -> Option<EntityKind> {
    let m = rec.mirrored_ocs();
    Some(match rec.kind.as_str() {
        "LINE" | "3DLINE" => EntityKind::Line(Line::new(rec.pt0(10), rec.pt0(11))),
        "POINT" => EntityKind::Point(PointEnt { pos: rec.pt0(10) }),
        "CIRCLE" => EntityKind::Circle(Circle { center: ocs(rec.pt0(10), m), radius: rec.fd(40, 0.0) }),
        "ARC" => {
            let s = deg_to_rad(rec.fd(50, 0.0));
            let e = deg_to_rad(rec.fd(51, 360.0));
            let (s, e) = if m { (ocs_angle(e, true), ocs_angle(s, true)) } else { (s, e) };
            EntityKind::Arc(Arc {
                center: ocs(rec.pt0(10), m),
                radius: rec.fd(40, 0.0),
                start_angle: normalize_angle(s),
                end_angle: normalize_angle(e),
            })
        }
        "ELLIPSE" => {
            let mut s = rec.fd(41, 0.0);
            let mut e = rec.fd(42, TAU);
            if m {
                let (a, b) = (normalize_angle(-e), normalize_angle(-s));
                s = a;
                e = b;
            }
            EntityKind::Ellipse(Ellipse {
                center: rec.pt0(10),
                major_axis: rec.pt0(11),
                ratio: rec.fd(40, 1.0),
                start_param: s,
                end_param: e,
            })
        }
        "LWPOLYLINE" => read_lwpolyline(rec, None),
        "TEXT" => return read_text(rec),
        "MTEXT" => read_mtext(rec),
        "SPLINE" => read_spline(rec),
        "HATCH" => read_hatch(rec),
        "SOLID" | "TRACE" | "3DFACE" => {
            let p = [
                ocs(rec.pt0(10), m),
                ocs(rec.pt0(11), m),
                ocs(rec.pt0(12), m),
                ocs(rec.pt(13).unwrap_or(rec.pt0(12)), m),
            ];
            if rec.kind == "3DFACE" {
                EntityKind::Polyline(Polyline::from_points(&[p[0], p[1], p[2], p[3]], true))
            } else {
                EntityKind::Solid(Solid { points: p })
            }
        }
        "DIMENSION" => read_dimension(rec),
        "VIEWPORT" => EntityKind::Viewport(Viewport {
            center: rec.pt0(10),
            width: rec.fd(40, 0.0),
            height: rec.fd(41, 0.0),
            view_center: rec.pt0(12),
            view_height: rec.fd(45, 1.0),
            id: rec.i(69).unwrap_or(2) as i32,
            ..Default::default()
        }),
        "XLINE" | "RAY" => EntityKind::XLine(XLine {
            base: rec.pt0(10),
            direction: rec.pt(11).unwrap_or(Vec2::X).normalize(),
            ray: rec.kind == "RAY",
        }),
        "LEADER" => {
            let pts: Vec<Point2> = points_seq(rec, 10);
            if pts.len() < 2 {
                return None;
            }
            // Arrow size: DSTYLE override (DIMASZ x DIMSCALE), 2.5 otherwise.
            let (mut size, mut scale): (Option<f64>, Option<f64>) = (None, None);
            if let Some(list) = xdata_list(rec, "ACAD", "DSTYLE") {
                for pair in list.chunks(2) {
                    if let [c, v] = pair {
                        match (c.code, c.i()) {
                            (1070, 41) => size = Some(v.f()),
                            (1070, 40) if v.f() > 0.0 => scale = Some(v.f()),
                            _ => {}
                        }
                    }
                }
            }
            // No override: the size of the style (see `leader_sizes`).
            let arrow_size = match (size, scale) {
                (None, None) => -1.0,
                (s, k) => s.unwrap_or(2.5) * k.unwrap_or(1.0),
            };
            EntityKind::Leader(Leader {
                vertices: pts,
                arrow: rec.i(71).unwrap_or(1) != 0,
                arrow_size,
                style: rec.s(3).unwrap_or_else(|| "Standard".into()),
                spline: rec.i(72).unwrap_or(0) == 1,
                text: None,
                text_props: None,
            })
        }
        "ARC_DIMENSION" | "LARGE_RADIAL_DIMENSION" => read_dimension(rec),
        "MULTILEADER" | "MLEADER" => return None,
        "WIPEOUT" => return read_wipeout(rec),
        "ACAD_TABLE" => {
            let block = rec.s(2)?;
            let mut ins = Insert::new(&block, rec.pt0(10));
            if let Some(d) = rec.pt(11) {
                ins.rotation = d.angle();
            }
            EntityKind::Insert(ins)
        }
        _ => return None,
    })
}

/// Consecutive points with codes (x, x+10) in order of appearance.
fn points_seq(rec: &Rec, xcode: i32) -> Vec<Point2> {
    let mut pts = Vec::new();
    for p in rec.pairs {
        if p.code == xcode {
            pts.push(Point2::new(p.f(), 0.0));
        } else if p.code == xcode + 10 {
            if let Some(last) = pts.last_mut() {
                last.y = p.f();
            }
        }
    }
    pts
}

fn read_lwpolyline(rec: &Rec, given: Option<Vec<PolyVertex>>) -> EntityKind {
    let m = rec.mirrored_ocs();
    let cw = rec.fd(43, 0.0);
    let apart = given.is_some();
    let mut verts: Vec<PolyVertex> = given.unwrap_or_default();
    for p in rec.pairs.iter().filter(|_| !apart) {
        match p.code {
            10 => verts.push(PolyVertex {
                pos: Point2::new(p.f(), 0.0),
                bulge: 0.0,
                start_width: cw,
                end_width: cw,
            }),
            20 => {
                if let Some(v) = verts.last_mut() {
                    v.pos.y = p.f();
                }
            }
            40 => {
                if let Some(v) = verts.last_mut() {
                    v.start_width = p.f();
                }
            }
            41 => {
                if let Some(v) = verts.last_mut() {
                    v.end_width = p.f();
                }
            }
            42 => {
                if let Some(v) = verts.last_mut() {
                    v.bulge = p.f();
                }
            }
            _ => {}
        }
    }
    if m {
        for v in &mut verts {
            v.pos = ocs(v.pos, true);
            v.bulge = -v.bulge;
        }
    }
    let closed = rec.i(70).unwrap_or(0) & 1 != 0;
    EntityKind::Polyline(Polyline { vertices: verts, closed, frame: None })
}

fn read_polyline(rec: &Rec, verts: &[&Rec]) -> Option<EntityKind> {
    let flags = rec.i(70).unwrap_or(0);
    // Polygon meshes and polyface meshes: not supported in 2D.
    if flags & (16 | 64) != 0 {
        return None;
    }
    let is3d = flags & 8 != 0;
    let m = !is3d && rec.mirrored_ocs();
    let dsw = rec.fd(40, 0.0);
    let dew = rec.fd(41, 0.0);
    let vertex = |v: &&Rec| {
        let bulge = v.fd(42, 0.0);
        PolyVertex {
            pos: ocs(v.pt0(10), m),
            bulge: if m { -bulge } else { bulge },
            start_width: v.fd(40, dsw),
            end_width: v.fd(41, dew),
        }
    };
    let flag = |v: &&&Rec| v.i(70).unwrap_or(0);
    // The control points of spline-fit polylines (flag 16) are their frame.
    let vertices: Vec<PolyVertex> = verts.iter().filter(|v| flag(v) & 16 == 0).map(vertex).collect();
    if vertices.is_empty() {
        return None;
    }
    let mut p = Polyline { vertices, closed: flags & 1 != 0, frame: None };
    // Spline-fit: the frame is the control points; curve-fit: the vertices that are not
    // made by the fitting (flag 1).
    let frame: Vec<PolyVertex> = if flags & 4 != 0 {
        verts.iter().filter(|v| flag(v) & 16 != 0).map(vertex).map(|v| PolyVertex { bulge: 0.0, ..v }).collect()
    } else if flags & 2 != 0 {
        verts.iter().filter(|v| flag(v) & 1 == 0).map(vertex).map(|v| PolyVertex { bulge: 0.0, ..v }).collect()
    } else {
        vec![]
    };
    if frame.len() >= 2 {
        p.set_frame(flags & 4 != 0, frame);
    }
    Some(EntityKind::Polyline(p))
}

fn h_align(v: i64) -> HAlign {
    match v {
        1 => HAlign::Center,
        2 => HAlign::Right,
        3 => HAlign::Aligned,
        4 => HAlign::Middle,
        5 => HAlign::Fit,
        _ => HAlign::Left,
    }
}

fn v_align(v: i64) -> VAlign {
    match v {
        1 => VAlign::Bottom,
        2 => VAlign::Middle,
        3 => VAlign::Top,
        _ => VAlign::Baseline,
    }
}

fn text_from_rec(rec: &Rec, vcode: i32) -> Text {
    let m = rec.mirrored_ocs();
    let mut t = Text::new(ocs(rec.pt0(10), m), rec.fd(40, 2.5), &rec.s(1).unwrap_or_default());
    t.rotation = ocs_angle(deg_to_rad(rec.fd(50, 0.0)), m);
    t.width_factor = rec.fd(41, 1.0);
    t.oblique = deg_to_rad(rec.fd(51, 0.0));
    t.style = rec.s(7).unwrap_or_else(|| "Standard".into());
    t.h_align = h_align(rec.i(72).unwrap_or(0));
    t.v_align = v_align(rec.i(vcode).unwrap_or(0));
    t.align_point = rec.pt(11).map(|p| ocs(p, m));
    t
}

fn read_text(rec: &Rec) -> Option<EntityKind> {
    Some(EntityKind::Text(text_from_rec(rec, 73)))
}

/// ATTDEF: code 1 default value, 2 tag, 3 prompt, 70 flags; the vertical alignment
/// is in code 74.
fn read_attdef(rec: &Rec) -> EntityKind {
    let text = text_from_rec(rec, 74);
    let default = text.value.clone();
    let tag = rec.s(2).unwrap_or_default();
    let mut a = AttDef::new(text.insert, text.height, &tag, &rec.s(3).unwrap_or_default(), &default);
    // As it is: the attributes are matched by it.
    a.tag = tag;
    a.text = Text { value: a.tag.clone(), ..text };
    a.set_flags(rec.i(70).unwrap_or(0));
    EntityKind::AttDef(a)
}

fn read_mtext(rec: &Rec) -> EntityKind {
    let mut value = String::new();
    for p in rec.pairs {
        if p.code == 101 {
            break; // embedded object (R2018)
        }
        if p.code == 3 || p.code == 1 {
            value.push_str(&p.value);
        }
    }
    let value = decode_unicode_escapes(&value);
    let mut m = MText::new(rec.pt0(10), rec.fd(40, 2.5), &value);
    m.width = rec.fd(41, 0.0);
    m.attachment = rec.i(71).unwrap_or(1).clamp(1, 9) as u8;
    m.style = rec.s(7).unwrap_or_else(|| "Standard".into());
    m.line_spacing = rec.fd(44, 1.0);
    m.spacing_style = rec.i(73).unwrap_or(1).clamp(1, 2) as u8;
    m.direction = rec.i(72).unwrap_or(1).clamp(1, 5) as u8;
    let fill = rec.pairs.iter().take_while(|p| p.code != 101).find(|p| p.code == 90).map_or(0, |p| p.i());
    if fill & 3 != 0 {
        let color = if fill & 2 != 0 {
            None
        } else {
            Some(match rec.i(421) {
                Some(rgb) => Color::True(Rgb::from_u32(rgb as u32)),
                None => Color::Aci(rec.i(63).unwrap_or(7).clamp(1, 255) as u8),
            })
        };
        m.background = Some(TextBackground { color, scale: rec.fd(45, 1.5) });
    }
    m.rotation = match rec.pt(11) {
        Some(d) if d.length() > 0.0 => normalize_angle(d.angle()),
        _ => deg_to_rad(rec.fd(50, 0.0)),
    };
    EntityKind::MText(m)
}

fn read_spline(rec: &Rec) -> EntityKind {
    use draftwork_geom::spline::{FitKnots, fit_nurbs};
    let flags = rec.i(70).unwrap_or(0);
    let fit = points_seq(rec, 11);
    let closed = flags & 1 != 0;
    // Only the points it goes through: the curve is computed as AutoCAD does.
    if rec.pt(10).is_none() {
        let kind = match flags {
            f if f & 64 != 0 => FitKnots::SquareRoot,
            f if f & 128 != 0 => FitKnots::Uniform,
            _ => FitKnots::Chord,
        };
        if let Some((control_points, knots)) = fit_nurbs(&fit, rec.pt(12), rec.pt(13), kind, closed) {
            return EntityKind::Spline(Spline { degree: 3, control_points, weights: vec![], knots, fit_points: fit, closed });
        }
    }
    let mut s = Spline {
        degree: rec.i(71).unwrap_or(3).max(1) as usize,
        control_points: points_seq(rec, 10),
        weights: rec.pairs.iter().filter(|p| p.code == 41).map(|p| p.f()).collect(),
        knots: rec.pairs.iter().filter(|p| p.code == 40).map(|p| p.f()).collect(),
        fit_points: fit,
        closed,
    };
    unwrap_periodic(&mut s);
    EntityKind::Spline(s)
}

/// A periodic spline as AutoCAD keeps it (one period: as many knots as control points
/// and one more) with its first control points again at the end and the knots of the
/// periods around, as drawn.
fn unwrap_periodic(s: &mut Spline) {
    let (n, d) = (s.control_points.len(), s.degree);
    if !s.closed || n <= d || s.knots.len() != n + 1 {
        return;
    }
    let period = s.knots[n] - s.knots[0];
    if period <= 0.0 {
        return;
    }
    s.control_points.extend_from_within(0..d);
    if s.weights.len() == n {
        s.weights.extend_from_within(0..d);
    }
    let one: Vec<f64> = s.knots[..n].to_vec();
    s.knots = (0..n + 2 * d + 1).map(|i| one[i % n] + (i / n) as f64 * period).collect();
}

fn read_insert(rec: &Rec, attribs: &[&Rec]) -> Option<EntityKind> {
    let m = rec.mirrored_ocs();
    let name = rec.s(2)?;
    let mut ins = Insert::new(&name, ocs(rec.pt0(10), m));
    let sx = rec.fd(41, 1.0);
    let sy = rec.fd(42, sx);
    let rot = deg_to_rad(rec.fd(50, 0.0));
    if m {
        ins.rotation = normalize_angle(PI - rot);
        ins.scale = Vec2::new(sx, -sy);
    } else {
        ins.rotation = rot;
        ins.scale = Vec2::new(sx, sy);
    }
    ins.columns = rec.i(70).unwrap_or(1).max(1) as u16;
    ins.rows = rec.i(71).unwrap_or(1).max(1) as u16;
    ins.column_spacing = rec.fd(44, 0.0);
    ins.row_spacing = rec.fd(45, 0.0);
    ins.attributes = attribs
        .iter()
        .map(|a| Attribute {
            hidden: a.i(60).unwrap_or(0) == 1,
            tag: a.s(2).unwrap_or_default(),
            text: text_from_rec(a, 74),
            invisible: a.i(70).unwrap_or(0) & 1 != 0,
            source: a.s(5).and_then(|h| u64::from_str_radix(h.trim(), 16).ok()).unwrap_or(0),
            props: Some(Props::of(&common_props(a, EntityKind::Text(Text::new(Point2::ZERO, 1.0, ""))))),
        })
        .collect();
    Some(EntityKind::Insert(ins))
}

fn read_dimension(rec: &Rec) -> EntityKind {
    let t = rec.i(70).unwrap_or(0) & 7;
    let dim_type = match t {
        1 => DimensionType::Aligned,
        2 => DimensionType::Angular,
        3 => DimensionType::Diameter,
        4 => DimensionType::Radius,
        5 => DimensionType::Angular3Point,
        6 => DimensionType::Ordinate,
        _ => DimensionType::Linear,
    };
    // Arc length: its own codes come after the common ones (some are the same).
    let arc = (rec.kind == "ARC_DIMENSION").then(|| {
        let at = rec.pairs.iter().rposition(|p| p.is(100, "AcDbArcDimension")).unwrap_or(0);
        Rec { kind: rec.kind.clone(), pairs: &rec.pairs[at..] }
    });
    let dim_type = if arc.is_some() { DimensionType::ArcLength } else { dim_type };
    // Jogged radius: its own codes after the common ones too.
    let jog = (rec.kind == "LARGE_RADIAL_DIMENSION").then(|| {
        let at = rec.pairs.iter().rposition(|p| p.is(100, "AcDbRadialDimensionLarge")).unwrap_or(0);
        Rec { kind: rec.kind.clone(), pairs: &rec.pairs[at..] }
    });
    let dim_type = if jog.is_some() { DimensionType::JoggedRadius } else { dim_type };
    let (p2, p3) = match (dim_type, &arc) {
        (DimensionType::JoggedRadius, _) => jog.as_ref().map(|j| (j.pt0(15), j.pt0(13))).unwrap_or_default(),
        (DimensionType::Radius | DimensionType::Diameter, _) => (rec.pt0(15), rec.pt0(15)),
        // The ends at the angles measured, counter-clockwise (AutoCAD keeps a part of a
        // clockwise segment of a polyline clockwise: the measurement tells).
        (_, Some(a)) => {
            let c = a.pt0(15);
            let r = c.distance(a.pt0(13));
            let (t1, t2) = (a.fd(40, 0.0), a.fd(41, 0.0));
            let off = |from: f64, to: f64| (r * normalize_angle(to - from) - rec.fd(42, 0.0)).abs();
            let (t1, t2) = if off(t2, t1) < off(t1, t2) * 0.5 { (t2, t1) } else { (t1, t2) };
            (c.polar(t1, r), c.polar(t2, r))
        }
        _ => (rec.pt0(13), rec.pt0(14)),
    };
    EntityKind::Dimension(Dimension {
        dim_type,
        block: rec.s(2).unwrap_or_default(),
        style: rec.s(3).unwrap_or_else(|| "Standard".into()),
        definition_point: rec.pt0(10),
        text_mid_point: rec.pt0(11),
        def_point2: p2,
        def_point3: p3,
        def_point4: jog.as_ref().map(|j| j.pt0(14)).unwrap_or_else(|| rec.pt0(15)),
        def_point5: rec.pt0(16),
        assoc: vec![],
        ordinate_x: rec.i(70).unwrap_or(0) & 64 != 0,
        oblique: deg_to_rad(rec.fd(52, 0.0)),
        text_moved: rec.i(70).unwrap_or(0) & 128 != 0,
        text_rotation: deg_to_rad(rec.fd(53, 0.0)),
        text: rec.s(1).unwrap_or_default(),
        measurement: rec.fd(42, 0.0),
        rotation: deg_to_rad(rec.fd(50, 0.0)),
        block_transform: draftwork_geom::Affine2::IDENTITY,
        overrides: dim_overrides(rec),
        arc_partial: arc.as_ref().is_some_and(|a| a.i(70) == Some(1)),
        arc_leader: arc.as_ref().is_some_and(|a| a.i(71) == Some(1)),
        breaks: vec![],
    })
}

/// Items of an xdata list `{ ... }` named `name` of the application `app`.
fn xdata_list<'a>(rec: &Rec<'a>, app: &str, name: &str) -> Option<&'a [Pair]> {
    let pairs = rec.pairs;
    let start = pairs.iter().position(|p| p.is(1001, app))?;
    let rest = &pairs[start + 1..];
    let n = rest.iter().take_while(|p| p.code != 1001).position(|p| p.is(1000, name))?;
    let rest = &rest[n + 1..];
    let open = rest.iter().position(|p| p.code == 1002 && p.value.trim() == "{")?;
    let rest = &rest[open + 1..];
    let close = rest.iter().position(|p| p.code == 1002 && p.value.trim() == "}").unwrap_or(rest.len());
    Some(&rest[..close])
}

/// Dimension style overrides stored by AutoCAD as `ACAD` xdata (`DSTYLE` list of
/// 1070 group code / value pairs).
fn dim_overrides(rec: &Rec) -> draftwork_core::entity::DimOverrides {
    let mut o = draftwork_core::entity::DimOverrides::default();
    let Some(list) = xdata_list(rec, "ACAD", "DSTYLE") else { return o };
    for pair in list.chunks(2) {
        let [code, value] = pair else { continue };
        if code.code != 1070 {
            continue;
        }
        match code.i() {
            40 => o.scale = Some(value.f()),
            41 => o.arrow_size = Some(value.f()),
            140 => o.text_height = Some(value.f()),
            280 => o.text_just = Some(value.i().clamp(0, 4) as u8),
            c => {
                use draftwork_core::entity::DimValue;
                let v = match value.code {
                    1070 | 1071 => DimValue::Int(value.i()),
                    1040 => DimValue::Real(value.f()),
                    1005 => DimValue::Handle(value.value.trim().to_uppercase()),
                    _ => DimValue::Text(decode_unicode_escapes(&value.value)),
                };
                o.set(c as i16, Some(v));
            }
        }
    }
    o
}

/// Annotation scale of a `$CANNOSCALE` name such as "1:50" (drawing units per paper unit).
fn parse_scale_name(s: &str) -> Option<f64> {
    let (a, b) = s.trim().split_once(':')?;
    let (a, b): (f64, f64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    (a > 0.0 && b > 0.0).then(|| b / a)
}

// ------------------------------------------------------------------ HATCH

struct Cursor<'a> {
    pairs: &'a [Pair],
    i: usize,
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<&'a Pair> {
        self.pairs.get(self.i)
    }
    fn next(&mut self) -> Option<&'a Pair> {
        let p = self.pairs.get(self.i);
        self.i += 1;
        p
    }
    /// Advances to the given code and returns its value.
    fn seek(&mut self, code: i32) -> Option<&'a Pair> {
        while let Some(p) = self.next() {
            if p.code == code {
                return Some(p);
            }
        }
        None
    }
    fn read_f(&mut self, code: i32) -> f64 {
        match self.peek() {
            Some(p) if p.code == code => {
                self.i += 1;
                p.f()
            }
            _ => self.seek(code).map(|p| p.f()).unwrap_or(0.0),
        }
    }
    fn read_pt(&mut self, xcode: i32) -> Point2 {
        let x = self.read_f(xcode);
        let y = self.read_f(xcode + 10);
        Point2::new(x, y)
    }
    fn opt(&mut self, code: i32) -> Option<&'a Pair> {
        match self.peek() {
            Some(p) if p.code == code => {
                self.i += 1;
                Some(p)
            }
            _ => None,
        }
    }
}

fn read_hatch(rec: &Rec) -> EntityKind {
    let m = rec.mirrored_ocs();
    let mut c = Cursor { pairs: rec.pairs, i: 0 };
    let pattern = rec.s(2).unwrap_or_else(|| "SOLID".into());
    let solid = rec.i(70).unwrap_or(0) == 1;
    let mut loops = Vec::new();
    let n_loops = c.seek(91).map(|p| p.i()).unwrap_or(0).max(0) as usize;
    for _ in 0..n_loops {
        let Some(flags) = c.seek(92).map(|p| p.i()) else { break };
        let mut verts: Vec<PolyVertex> = Vec::new();
        if flags & 2 != 0 {
            let has_bulge = c.read_f(72) != 0.0;
            let _closed = c.opt(73);
            let n = c.seek(93).map(|p| p.i()).unwrap_or(0).max(0) as usize;
            for _ in 0..n {
                let pos = c.read_pt(10);
                let bulge = if has_bulge { c.opt(42).map(|p| p.f()).unwrap_or(0.0) } else { 0.0 };
                verts.push(PolyVertex::with_bulge(pos, bulge));
            }
        } else {
            let n_edges = c.seek(93).map(|p| p.i()).unwrap_or(0).max(0) as usize;
            for _ in 0..n_edges {
                let et = c.seek(72).map(|p| p.i()).unwrap_or(1);
                read_hatch_edge(&mut c, et, &mut verts);
            }
        }
        // Associative source objects.
        if let Some(p) = c.opt(97) {
            for _ in 0..p.i().max(0) {
                c.opt(330);
            }
        }
        if m {
            for v in &mut verts {
                v.pos = ocs(v.pos, true);
                v.bulge = -v.bulge;
            }
        }
        if verts.len() >= 2 {
            loops.push(HatchLoop { vertices: verts });
        }
    }
    let angle = deg_to_rad(rec.fd(52, 0.0));
    let scale = rec.fd(41, 1.0);
    let mut pattern_lines = Vec::new();
    if !solid {
        if let Some(n) = c.seek(78).map(|p| p.i()) {
            for _ in 0..n.max(0) {
                let a = deg_to_rad(c.read_f(53));
                let base = Point2::new(c.read_f(43), c.read_f(44));
                let offset = Vec2::new(c.read_f(45), c.read_f(46));
                let nd = c.read_f(79) as usize;
                let dashes = (0..nd).map(|_| c.read_f(49)).collect();
                let (base, offset, a) = if m {
                    (ocs(base, true), Vec2::new(-offset.x, offset.y), ocs_angle(a, true))
                } else {
                    (base, offset, a)
                };
                pattern_lines.push(PatternLine { angle: a, base, offset, dashes });
            }
        }
    }
    let after = |code: i32, default: u8| rec.pairs.iter().rev().find(|p| p.code == code).map_or(default, |p| p.i().clamp(0, 255) as u8);
    let flags = HatchFlags { style: after(75, 0), kind: after(76, 1), double: after(77, 0) != 0 };
    EntityKind::Hatch(Hatch { pattern, solid, angle, scale, loops, pattern_lines, flags, gradient: read_gradient(rec) })
}

/// The gradient of a hatch (codes 450 to 470).
fn read_gradient(rec: &Rec) -> Option<Box<draftwork_core::entity::Gradient>> {
    if rec.i(450).unwrap_or(0) != 1 {
        return None;
    }
    let rgb = |v: i64| draftwork_core::color::Rgb((v >> 16 & 255) as u8, (v >> 8 & 255) as u8, (v & 255) as u8);
    // Each colour: 463, then 63 (index) and 421 (true colour).
    let mut colors = vec![];
    for (k, p) in rec.pairs.iter().enumerate().filter(|(_, p)| p.code == 463) {
        let rest = &rec.pairs[k + 1..];
        let end = rest.iter().position(|q| q.code == 463 || q.code == 460 || q.code == 470).unwrap_or(rest.len());
        let _ = p;
        let c = match (rest[..end].iter().find(|q| q.code == 421), rest[..end].iter().find(|q| q.code == 63)) {
            (Some(t), _) => rgb(t.i()),
            (None, Some(i)) => draftwork_core::color::aci_to_rgb(i.i().clamp(1, 255) as u8),
            _ => continue,
        };
        colors.push(c);
    }
    let first = *colors.first()?;
    Some(Box::new(draftwork_core::entity::Gradient {
        name: rec.s(470).unwrap_or_else(|| "LINEAR".into()).to_ascii_uppercase(),
        color1: first,
        color2: colors.get(1).copied().unwrap_or(first),
        angle: rec.fd(460, 0.0),
        shift: rec.fd(461, 0.0),
        one_color: rec.i(452).unwrap_or(0) == 1,
        tint: rec.fd(462, 1.0),
    }))
}

fn read_hatch_edge(c: &mut Cursor, edge_type: i64, verts: &mut Vec<PolyVertex>) {
    match edge_type {
        1 => {
            let a = c.read_pt(10);
            let _b = c.read_pt(11);
            verts.push(PolyVertex::new(a));
        }
        2 => {
            let center = c.read_pt(10);
            let r = c.read_f(40);
            let s = deg_to_rad(c.read_f(50));
            let e = deg_to_rad(c.read_f(51));
            let ccw = c.read_f(73) != 0.0;
            let (start, sweep) = if ccw {
                (s, ccw_sweep(s, e))
            } else {
                // Clockwise arcs are stored with mirrored angles.
                (-s, -ccw_sweep(-e, -s))
            };
            if (sweep.abs() - TAU).abs() < 1e-9 {
                // Full circle: two half circles.
                verts.push(PolyVertex::with_bulge(center.polar(start, r), sweep.signum()));
                verts.push(PolyVertex::with_bulge(center.polar(start + PI, r), sweep.signum()));
            } else {
                verts.push(PolyVertex::with_bulge(center.polar(start, r), (sweep / 4.0).tan()));
            }
        }
        3 => {
            let center = c.read_pt(10);
            let major = c.read_pt(11);
            let ratio = c.read_f(40);
            let s = deg_to_rad(c.read_f(50));
            let e = deg_to_rad(c.read_f(51));
            let ccw = c.read_f(73) != 0.0;
            let el = Ellipse { center, major_axis: major, ratio, start_param: 0.0, end_param: TAU };
            let (start, sweep) = if ccw { (s, ccw_sweep(s, e)) } else { (-s, -ccw_sweep(-e, -s)) };
            let n = 32;
            for k in 0..n {
                // Ellipse angles in hatches are geometric angles: convert them to parameters.
                let ang = start + sweep * k as f64 / n as f64;
                let u = (ang.sin() / ratio.max(1e-12)).atan2(ang.cos());
                verts.push(PolyVertex::new(el.point_at(u)));
            }
        }
        4 => {
            let degree = c.read_f(94) as usize;
            let _rational = c.opt(73);
            let _periodic = c.opt(74);
            let nk = c.read_f(95) as usize;
            let nc = c.read_f(96) as usize;
            let knots: Vec<f64> = (0..nk).map(|_| c.read_f(40)).collect();
            let mut ctrl = Vec::with_capacity(nc);
            let mut weights = Vec::new();
            for _ in 0..nc {
                ctrl.push(c.read_pt(10));
                if let Some(w) = c.opt(42) {
                    weights.push(w.f());
                }
            }
            let mut fit = Vec::new();
            if let Some(nf) = c.opt(97) {
                for _ in 0..nf.i().max(0) {
                    fit.push(c.read_pt(11));
                }
                c.opt(12);
                c.opt(22);
                c.opt(13);
                c.opt(23);
            }
            let sp = Spline { degree: degree.max(1), control_points: ctrl, weights, knots, fit_points: fit, closed: false };
            let pts = draftwork_core::geometry::spline_points(&sp);
            for p in pts.iter().take(pts.len().saturating_sub(1)) {
                verts.push(PolyVertex::new(*p));
            }
        }
        _ => {}
    }
}

/// Used by tests: checks that the bulges of a boundary are consistent.
#[allow(dead_code)]
pub(crate) fn loop_is_consistent(l: &HatchLoop) -> bool {
    let n = l.vertices.len();
    (0..n).all(|i| {
        let a = l.vertices[i];
        let b = l.vertices[(i + 1) % n];
        a.bulge == 0.0 || bulge_to_arc(a.pos, b.pos, a.bulge).is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dxf(body: &str) -> Vec<u8> {
        let mut s = String::from("0\nSECTION\n2\nENTITIES\n");
        s.push_str(body);
        s.push_str("0\nENDSEC\n0\nEOF\n");
        s.into_bytes()
    }

    #[test]
    fn reads_basic_entities() {
        let (doc, rep) = read_bytes(&dxf(
            "0\nLINE\n8\nWALLS\n62\n1\n10\n0\n20\n0\n11\n10\n21\n5\n\
             0\nCIRCLE\n8\n0\n10\n5\n20\n5\n40\n2.5\n\
             0\nARC\n10\n0\n20\n0\n40\n1\n50\n0\n51\n90\n",
        ))
        .unwrap();
        assert_eq!(rep.entities, 3);
        let e: Vec<_> = doc.entities().collect();
        assert_eq!(e[0].layer, "WALLS");
        assert_eq!(e[0].color, Color::RED);
        assert!(doc.layers.contains("WALLS"));
        match &e[2].kind {
            EntityKind::Arc(a) => assert!((a.end_angle - PI / 2.0).abs() < 1e-12),
            _ => panic!(),
        }
    }

    /// A periodic spline as AutoCAD keeps it (one period of knots): drawn as the closed
    /// curve of its control points, not as their polygon.
    #[test]
    fn periodic_spline_of_one_period() {
        let pts = [(0.0, 0.0), (10.0, 0.0), (12.0, 8.0), (5.0, 12.0), (-3.0, 6.0)];
        let mut body = String::from("0\nSPLINE\n70\n11\n71\n3\n72\n6\n73\n5\n");
        (0..6).for_each(|k| body.push_str(&format!("40\n{k}\n")));
        pts.iter().for_each(|(x, y)| body.push_str(&format!("10\n{x}\n20\n{y}\n30\n0\n")));
        let (doc, _) = read_bytes(&dxf(&body)).unwrap();
        let EntityKind::Spline(s) = &doc.entities().next().unwrap().kind else { panic!() };
        assert_eq!(s.control_points.len(), 8);
        assert_eq!(s.knots, (0..12).map(f64::from).collect::<Vec<_>>());
        let t = draftwork_core::geometry::spline_points(s);
        assert!(t.len() > 20 && t[0].approx_eq(t[t.len() - 1], 1e-9));
        // Inside the polygon: a smooth curve.
        assert!(t.iter().all(|p| p.x > -3.0 && p.x < 12.0 && p.y > 0.0 && p.y < 12.0));
    }

    #[test]
    fn mirrored_ocs_circle_and_arc() {
        let (doc, _) = read_bytes(&dxf(
            "0\nARC\n10\n5\n20\n0\n40\n1\n50\n0\n51\n90\n210\n0\n220\n0\n230\n-1\n",
        ))
        .unwrap();
        match &doc.entities().next().unwrap().kind {
            EntityKind::Arc(a) => {
                assert!(a.center.approx_eq(Point2::new(-5.0, 0.0), 1e-12));
                // OCS 0..90° becomes WCS 90..180°.
                assert!((a.start_angle - PI / 2.0).abs() < 1e-9);
                assert!((a.end_angle - PI).abs() < 1e-9);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn lwpolyline_with_bulge() {
        let (doc, _) = read_bytes(&dxf(
            "0\nLWPOLYLINE\n90\n2\n70\n1\n10\n0\n20\n0\n42\n1\n10\n2\n20\n0\n",
        ))
        .unwrap();
        match &doc.entities().next().unwrap().kind {
            EntityKind::Polyline(p) => {
                assert!(p.closed);
                assert_eq!(p.vertices.len(), 2);
                assert_eq!(p.vertices[0].bulge, 1.0);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn polyline_with_vertices_and_insert_attribs() {
        let (doc, _) = read_bytes(&dxf(
            "0\nPOLYLINE\n66\n1\n70\n1\n0\nVERTEX\n10\n0\n20\n0\n0\nVERTEX\n10\n1\n20\n0\n0\nVERTEX\n10\n1\n20\n1\n0\nSEQEND\n\
             0\nINSERT\n66\n1\n2\nBLK\n10\n1\n20\n2\n0\nATTRIB\n10\n1\n20\n2\n40\n2.5\n1\nVAL\n2\nTAG\n0\nSEQEND\n\
             0\nLINE\n10\n0\n20\n0\n11\n1\n21\n1\n",
        ))
        .unwrap();
        let e: Vec<_> = doc.entities().collect();
        assert_eq!(e.len(), 3);
        match &e[0].kind {
            EntityKind::Polyline(p) => assert_eq!(p.vertices.len(), 3),
            _ => panic!(),
        }
        match &e[1].kind {
            EntityKind::Insert(i) => {
                assert_eq!(i.attributes.len(), 1);
                assert_eq!(i.attributes[0].text.value, "VAL");
            }
            _ => panic!(),
        }
    }

    #[test]
    fn hatch_polyline_and_edges() {
        let body = "0\nHATCH\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\nANSI31\n70\n0\n71\n0\n91\n2\n\
            92\n2\n72\n0\n73\n1\n93\n4\n10\n0\n20\n0\n10\n10\n20\n0\n10\n10\n20\n10\n10\n0\n20\n10\n97\n0\n\
            92\n1\n93\n2\n72\n1\n10\n2\n20\n2\n11\n4\n21\n2\n72\n2\n10\n3\n20\n2\n40\n1\n50\n0\n51\n180\n73\n1\n97\n0\n\
            75\n0\n76\n1\n52\n0\n41\n1\n77\n0\n78\n1\n53\n45\n43\n0\n44\n0\n45\n-2.245\n46\n2.245\n79\n0\n98\n0\n";
        let (doc, _) = read_bytes(&dxf(body)).unwrap();
        match &doc.entities().next().unwrap().kind {
            EntityKind::Hatch(h) => {
                assert_eq!(h.loops.len(), 2);
                assert_eq!(h.loops[0].vertices.len(), 4);
                assert_eq!(h.loops[1].vertices.len(), 2);
                assert!((h.loops[1].vertices[1].bulge - 1.0).abs() < 1e-9);
                assert!(loop_is_consistent(&h.loops[1]));
                assert_eq!(h.pattern_lines.len(), 1);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn paper_space_is_skipped() {
        let (doc, rep) = read_bytes(&dxf("0\nLINE\n67\n1\n10\n0\n20\n0\n11\n1\n21\n1\n")).unwrap();
        assert_eq!(doc.entity_count(), 0);
        assert_eq!(rep.paper_space_skipped, 1);
    }
}

// ------------------------------------------------------------------ layouts

/// LAYOUT objects: layout data and the handle of their paper space block record.
fn read_layouts(pairs: &[Pair]) -> Vec<(Layout, String)> {
    let mut out = vec![];
    for rec in split_records(pairs) {
        if rec.kind != "LAYOUT" {
            continue;
        }
        // The layout name is the code 1 after the AcDbLayout marker (the first one is the page setup).
        let name = rec
            .pairs
            .iter()
            .skip_while(|p| !(p.code == 100 && p.value.trim() == "AcDbLayout"))
            .find(|p| p.code == 1)
            .map(|p| decode_unicode_escapes(&p.value))
            .unwrap_or_default();
        if name.eq_ignore_ascii_case("Model") || name.is_empty() {
            continue;
        }
        // The layout handle is matched with the block record pointing to it.
        let record = rec.s(5).unwrap_or_default().trim().to_uppercase();
        let (mut w, mut h) = (rec.fd(44, 0.0), rec.fd(45, 0.0));
        if rec.i(72).unwrap_or(1) == 0 {
            w *= 25.4;
            h *= 25.4;
        }
        if rec.i(73).unwrap_or(0) % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        if w <= 0.0 || h <= 0.0 {
            (w, h) = (420.0, 297.0);
        }
        // Paper as defined by the device, rotated by the plot rotation (code 73).
        let layout = Layout {
            name,
            block: String::new(),
            paper_width: w,
            paper_height: h,
            tab_order: rec.i(71).unwrap_or(1) as i32,
        };
        out.push((layout, record));
    }
    out
}

/// Resolves the layout blocks and moves the active paper space entities into "*Paper_Space".
fn assign_layouts(doc: &mut Document, layouts: Vec<(Layout, String)>, records: &HashMap<String, String>, paper: Vec<Entity>) {
    if !paper.is_empty() {
        let mut block = doc.block("*Paper_Space").cloned().unwrap_or_else(|| Block::new("*Paper_Space", Point2::ZERO));
        block.entities.extend(paper);
        doc.insert_block(block);
    }
    let mut list: Vec<Layout> = layouts
        .into_iter()
        .filter_map(|(mut l, h)| {
            l.block = records.get(&h).cloned()?;
            doc.block(&l.block)?;
            Some(l)
        })
        .collect();
    if list.is_empty() && doc.block("*Paper_Space").is_some_and(|b| !b.entities.is_empty()) {
        list.push(Layout { name: "Layout1".into(), block: "*Paper_Space".into(), paper_width: 420.0, paper_height: 297.0, tab_order: 1 });
    }
    list.sort_by_key(|l| l.tab_order);
    doc.layouts = list;
}

// ------------------------------------------------------------------ MULTILEADER / WIPEOUT

/// MULTILEADER: converted to an anonymous block (leader lines, arrowheads, landing, text)
/// referenced by an INSERT, so it stays a single selectable object.
fn read_mleader(rec: &Rec, report: &mut ImportReport) -> Option<EntityKind> {
    let mut text = String::new();
    let mut text_pos: Option<Point2> = None;
    let mut text_height = 2.5;
    let mut arrow = 0.0;
    let mut leaders: Vec<(Option<Point2>, Vec2, f64, Vec<Vec<Point2>>)> = vec![];
    let mut in_context = false;
    let mut in_leader = false;
    let mut in_line = false;
    let mut pending_x: Option<f64> = None;
    for p in rec.pairs {
        match (p.code, p.value.trim()) {
            (300, "CONTEXT_DATA{") => in_context = true,
            (302, "LEADER{") => {
                in_leader = true;
                leaders.push((None, Vec2::X, 0.0, vec![]));
            }
            (304, "LEADER_LINE{") => {
                in_line = true;
                if let Some(l) = leaders.last_mut() {
                    l.3.push(vec![]);
                }
            }
            (305, "}") => in_line = false,
            (303, "}") => in_leader = false,
            (301, "}") => in_context = false,
            (304, v) if in_context && !in_leader => text = v.to_string(),
            (41, _) if in_context && !in_leader => text_height = p.f(),
            (140, _) if in_context => arrow = p.f(),
            (12, _) if in_context && !in_leader => pending_x = Some(p.f()),
            (22, _) if pending_x.is_some() && !in_leader => text_pos = Some(Point2::new(pending_x.take().unwrap(), p.f())),
            (10, _) if in_line => pending_x = Some(p.f()),
            (20, _) if in_line => {
                if let (Some(x), Some(l)) = (pending_x.take(), leaders.last_mut()) {
                    if let Some(line) = l.3.last_mut() {
                        line.push(Point2::new(x, p.f()));
                    }
                }
            }
            (10, _) if in_leader && !in_line => pending_x = Some(p.f()),
            (20, _) if in_leader && !in_line => {
                if let (Some(x), Some(l)) = (pending_x.take(), leaders.last_mut()) {
                    l.0 = Some(Point2::new(x, p.f()));
                }
            }
            (11, _) if in_leader && !in_line => pending_x = Some(p.f()),
            (21, _) if in_leader && !in_line => {
                if let (Some(x), Some(l)) = (pending_x.take(), leaders.last_mut()) {
                    l.1 = Vec2::new(x, p.f());
                }
            }
            (40, _) if in_leader && !in_line => {
                if let Some(l) = leaders.last_mut() {
                    l.2 = p.f();
                }
            }
            _ => {}
        }
    }
    // Arrow sizes stored relative to the style are tiny compared to the text: use a readable size.
    if arrow < text_height * 0.05 {
        arrow = text_height * 0.5;
    }
    let mut ents: Vec<Entity> = vec![];
    for (conn, dir, dogleg, lines) in &leaders {
        for line in lines {
            let mut pts = line.clone();
            if let Some(c) = conn {
                pts.push(*c);
            }
            if pts.len() >= 2 {
                // Arrowhead at the first vertex, pointing at the object.
                let (tip, next) = (pts[0], pts[1]);
                let d = (tip - next).normalize();
                let base = tip - d * arrow;
                let n = d.perp() * (arrow / 6.0);
                ents.push(Entity::new(Solid { points: [tip, base + n, base - n, base - n] }).with_color(draftwork_core::Color::ByBlock));
                ents.push(Entity::new(Polyline::from_points(&pts, false)).with_color(draftwork_core::Color::ByBlock));
            }
        }
        if let Some(c) = conn {
            if *dogleg > 0.0 {
                ents.push(Entity::new(Line::new(*c, *c + dir.normalize() * *dogleg)).with_color(draftwork_core::Color::ByBlock));
            }
        }
    }
    if !text.is_empty() {
        let pos = text_pos.or_else(|| leaders.first().and_then(|l| l.0)).unwrap_or(Point2::ZERO);
        let mut m = MText::new(pos, text_height, &decode_unicode_escapes(&text));
        m.attachment = 1;
        ents.push(Entity::new(m).with_color(draftwork_core::Color::ByBlock));
    }
    if ents.is_empty() {
        return None;
    }
    let name = format!("*U{}", 90000 + report.generated_blocks.len());
    let mut block = Block::new(&name, Point2::ZERO);
    block.entities = ents;
    report.generated_blocks.push(block);
    Some(EntityKind::Insert(Insert::new(&name, Point2::ZERO)))
}

/// The records of the OBJECTS section.
fn object_records(pairs: &[Pair]) -> Vec<Rec<'_>> {
    let Some(start) = pairs.windows(2).position(|w| w[0].is(0, "SECTION") && w[1].code == 2 && w[1].value.trim().eq_ignore_ascii_case("OBJECTS")) else {
        return vec![];
    };
    let body = &pairs[start + 2..];
    let end = body.iter().position(|p| p.is(0, "ENDSEC")).unwrap_or(body.len());
    split_records(&body[..end])
}

/// The MLINESTYLE objects by handle.
fn mline_styles(pairs: &[Pair]) -> HashMap<String, MLineStyle> {
    let mut out = HashMap::new();
    for r in object_records(pairs).iter().filter(|r| r.kind == "MLINESTYLE") {
        let Some(h) = r.s(5) else { continue };
        let mut st = MLineStyle { elements: vec![], ..MLineStyle::standard() };
        // The values before the elements, then one (49, 62, 6) group per element.
        let mut el: Option<MLineElement> = None;
        let mut fill_seen = false;
        for p in r.pairs {
            match p.code {
                2 => st.name = decode_unicode_escapes(&p.value).trim().to_string(),
                3 => st.description = decode_unicode_escapes(&p.value),
                70 => st.flags = p.i() as i32,
                51 => st.start_angle = p.f().to_radians(),
                52 => st.end_angle = p.f().to_radians(),
                49 => {
                    if let Some(e) = el.take() {
                        st.elements.push(e);
                    }
                    el = Some(MLineElement { offset: p.f(), color: Color::ByLayer, linetype: "BYLAYER".into() });
                }
                62 => {
                    let c = match p.i() {
                        256 => Color::ByLayer,
                        0 => Color::ByBlock,
                        v => Color::Aci(v.unsigned_abs().clamp(1, 255) as u8),
                    };
                    match el.as_mut() {
                        Some(e) => e.color = c,
                        None if !fill_seen => {
                            st.fill = c;
                            fill_seen = true;
                        }
                        None => {}
                    }
                }
                6 => {
                    if let Some(e) = el.as_mut() {
                        e.linetype = p.value.trim().to_string();
                    }
                }
                _ => {}
            }
        }
        if let Some(e) = el {
            st.elements.push(e);
        }
        out.insert(h.trim().to_uppercase(), st);
    }
    out
}

/// TOLERANCE: insertion, direction, text (DXF caret notation: "^J" is a line
/// break, "^ " a caret) and dimension style.
fn read_tolerance(rec: &Rec) -> Option<EntityKind> {
    let raw = decode_unicode_escapes(&rec.s(1)?);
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
    let direction = rec.pt(11).filter(|d| d.length() > 1e-12).unwrap_or(Vec2::X).normalize();
    Some(EntityKind::Tolerance(Tolerance { insert: rec.pt0(10), direction, text, style: rec.s(3).map(|s| s.trim().to_string()).unwrap_or_else(|| "Standard".into()) }))
}

/// MLINE: style (from its MLINESTYLE), then the vertices with their element parameters.
fn read_mline(rec: &Rec, report: &ImportReport) -> Option<EntityKind> {
    let style = rec
        .s(340)
        .and_then(|h| report.mline_styles.get(&h.trim().to_uppercase()))
        .cloned()
        .unwrap_or_else(|| MLineStyle { name: rec.s(2).map(|s| s.trim().to_string()).unwrap_or_else(|| "STANDARD".into()), ..MLineStyle::standard() });
    let flags = rec.i(71).unwrap_or(1);
    let count = rec.i(73).unwrap_or(style.elements.len() as i64).max(0) as usize;
    let mut vertices: Vec<MLineVertex> = vec![];
    let ps = rec.pairs;
    let mut k = ps.iter().position(|p| p.code == 11)?;
    let f = |k: usize| ps.get(k).map(|p| p.f()).unwrap_or(0.0);
    while k < ps.len() && ps[k].code == 11 {
        // 11/21/31 vertex, 12/22/32 direction, 13/23/33 miter.
        let pos = Point2::new(f(k), f(k + 1));
        let dir = Vec2::new(f(k + 3), f(k + 4));
        let miter = Vec2::new(f(k + 6), f(k + 7));
        k += 9;
        let mut params = vec![];
        let mut fills = vec![];
        for _ in 0..count {
            let take = |code_n: i32, code_v: i32, k: &mut usize| -> Vec<f64> {
                let mut v = vec![];
                if ps.get(*k).is_some_and(|p| p.code == code_n) {
                    let n = ps[*k].i().max(0) as usize;
                    *k += 1;
                    for _ in 0..n {
                        if ps.get(*k).is_some_and(|p| p.code == code_v) {
                            v.push(ps[*k].f());
                            *k += 1;
                        }
                    }
                }
                v
            };
            params.push(take(74, 41, &mut k));
            fills.push(take(75, 42, &mut k));
        }
        vertices.push(MLineVertex { pos, dir, miter, params, fills });
    }
    if vertices.len() < 2 {
        return None;
    }
    Some(EntityKind::MLine(MLine {
        style,
        scale: rec.f(40).unwrap_or(1.0),
        justification: rec.i(70).unwrap_or(0) as i32,
        closed: flags & 2 != 0,
        suppress_start: flags & 4 != 0,
        suppress_end: flags & 8 != 0,
        vertices,
    }))
}

/// The IMAGEDEF objects (file of the images) by handle.
fn image_defs(pairs: &[Pair]) -> HashMap<String, (String, f64, f64)> {
    object_records(pairs)
        .iter()
        .filter(|r| r.kind == "IMAGEDEF")
        .filter_map(|r| Some((r.s(5)?.trim().to_uppercase(), (decode_unicode_escapes(&r.s(1).unwrap_or_default()), r.fd(10, 0.0), r.fd(20, 0.0)))))
        .collect()
}

/// IMAGE: a raster image; its file comes from the IMAGEDEF object it refers to.
fn read_image(rec: &Rec, report: &ImportReport) -> Option<EntityKind> {
    let def = rec.s(340).and_then(|h| report.image_defs.get(&h.trim().to_uppercase()));
    let (path, dw, dh) = def.cloned().unwrap_or_default();
    let (width, height) = (rec.f(13).unwrap_or(dw), rec.f(23).unwrap_or(dh));
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let raw = points_seq(rec, 14);
    let mut clip: Vec<Point2> = if rec.i(71).unwrap_or(1) == 1 && raw.len() == 2 {
        let (a, b) = (raw[0], raw[1]);
        vec![a, Point2::new(b.x, a.y), b, Point2::new(a.x, b.y)]
    } else {
        raw
    };
    if clip.len() > 3 && clip.first().zip(clip.last()).is_some_and(|(f, l)| f.approx_eq(*l, 1e-9)) {
        clip.pop();
    }
    Some(EntityKind::Image(Image {
        insert: rec.pt0(10),
        u: rec.pt(11).unwrap_or(Vec2::X),
        v: rec.pt(12).unwrap_or(Vec2::Y),
        width,
        height,
        path,
        clip,
        clipping: rec.i(280).unwrap_or(0) != 0,
        display: rec.i(70).unwrap_or(7) as i32,
        brightness: rec.i(281).unwrap_or(50).clamp(0, 100) as u8,
        contrast: rec.i(282).unwrap_or(50).clamp(0, 100) as u8,
        fade: rec.i(283).unwrap_or(0).clamp(0, 100) as u8,
    }))
}

/// WIPEOUT: a mask polygon, stored as a special solid hatch drawn with the background color.
fn read_wipeout(rec: &Rec) -> Option<EntityKind> {
    let ins = rec.pt0(10);
    let u = rec.pt(11).unwrap_or(Vec2::X);
    let v = rec.pt(12).unwrap_or(Vec2::Y);
    let raw = points_seq(rec, 14);
    let pts: Vec<Point2> = if rec.i(71).unwrap_or(2) == 1 && raw.len() == 2 {
        let (a, b) = (raw[0], raw[1]);
        vec![a, Point2::new(b.x, a.y), b, Point2::new(a.x, b.y)]
    } else {
        raw
    };
    // The polygon is written closed (first vertex repeated): keep it once.
    let mut pts = pts;
    if pts.len() > 3 && pts.first().zip(pts.last()).is_some_and(|(f, l)| f.approx_eq(*l, 1e-9)) {
        pts.pop();
    }
    let world: Vec<PolyVertex> = pts
        .iter()
        .map(|p| PolyVertex::new(ins + u * (p.x + 0.5) + v * (0.5 - p.y)))
        .collect();
    if world.len() < 3 {
        return None;
    }
    Some(EntityKind::Hatch(Hatch {
        pattern: draftwork_core::render::WIPEOUT_PATTERN.into(),
        solid: true,
        angle: 0.0,
        scale: 1.0,
        loops: vec![HatchLoop { vertices: world }],
        pattern_lines: vec![],
        flags: Default::default(), gradient: None,
    }))
}
