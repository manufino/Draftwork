// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! DXF R2000 (AC1015) writing.

use crate::encoding::encode_text;
use draftwork_core::entity::*;
use draftwork_core::{Block, Color, DimRef, Document, LineWeight};
use draftwork_geom::{Point2, ccw_sweep, rad_to_deg};
use std::fmt::Write as _;

/// The extension dictionary of a dimension, with its DIMASSOC and its BREAKDATA.
struct DimDict {
    dim: EntityId,
    dict: u64,
    assoc: Option<(u64, Vec<DimRef>)>,
    breaks: Option<(u64, Vec<DimBreak>)>,
}

struct W {
    /// Handles in the file the drawing comes from → handles written.
    sources: std::collections::HashMap<u64, u64>,
    /// Handles written of the objects nothing touched.
    untouched: std::collections::HashSet<u64>,
    preserved: Option<std::sync::Arc<draftwork_core::preserve::Preserved>>,
    /// Multileader styles and their handles; handles of the table entries by name.
    mleader_styles: Vec<(draftwork_core::mleader::MLeaderStyle, u64)>,
    style_handles: std::collections::HashMap<String, u64>,
    ltype_handles: std::collections::HashMap<String, u64>,
    block_handles: std::collections::HashMap<String, u64>,
    /// Z of the object being written, also for its second point.
    z: f64,
    z11: bool,
    out: String,
    handle: u64,
    /// Entities are written to the paper space (group code 67).
    paper: bool,
    /// Tables and the anonymous block holding their graphics.
    tables: Vec<(Table, String)>,
    /// Image definitions (one per file): path, size in pixels, handle, reactors.
    image_defs: Vec<ImageDefOut>,
    /// Reactors of the images: (reactor handle, image handle).
    image_reactors: Vec<(u64, u64)>,
    /// Multiline styles (STANDARD first) and their handles.
    mline_styles: Vec<(MLineStyle, u64)>,
    /// Layer handles by upper-case name (layers frozen in viewports).
    layer_handles: std::collections::HashMap<String, u64>,
    /// Reactors of the model space objects still to write, by object: their groups and
    /// the associations of the dimensions that follow them.
    group_of: std::collections::HashMap<EntityId, Vec<u64>>,
    /// Extension dictionaries of the associative dimensions still to write.
    dim_dicts: std::collections::HashMap<EntityId, u64>,
    /// Partial arc lengths of clockwise arc segments of polylines: AutoCAD measures
    /// them from their first point to the second along the segment, so they are
    /// written clockwise.
    clockwise: std::collections::HashSet<EntityId>,
    /// Handles of the objects named in `group_of`.
    member_handles: std::collections::HashMap<EntityId, u64>,
    /// The objects of the layouts, by the ids they are given here (see `plan_layouts`).
    paper_entities: std::collections::HashMap<EntityId, Entity>,
    /// Groups of the objects of the layouts, by layout (place in `LayoutsOut::paper`)
    /// and place of the object in its layout block.
    layout_members: std::collections::HashMap<(usize, usize), Vec<u64>>,
    /// The layout being written, and the place in its block of each object written.
    layout_places: Option<(usize, Vec<Option<usize>>)>,
    /// The groups of the next object written, and where it is.
    pending_member: Option<((usize, usize), Vec<u64>)>,
    /// Handles of the objects of the layouts in groups.
    layout_member_handles: std::collections::HashMap<(usize, usize), u64>,
    /// The object of a block being written: (block, place in it).
    block_member: Option<(String, usize)>,
    /// Handles of the objects of the blocks, by block and place.
    block_member_handles: std::collections::HashMap<(String, usize), u64>,
    /// Texts with fields written: their extension dictionary, their handle and their
    /// text with the field codes.
    fields_out: Vec<(u64, u64, String)>,
    /// The objects the fields name.
    field_ids: std::collections::HashSet<EntityId>,
    /// `Some`: the vertices of the polylines go here, by handle, instead of the text.
    vertices: Option<PolyVertices>,
    /// What the DXF file read has that is not read, put back (DXF files only).
    dxf_kept: Option<std::sync::Arc<draftwork_core::preserve::DxfKept>>,
}

struct ImageDefOut {
    path: String,
    width: f64,
    height: f64,
    handle: u64,
    reactors: Vec<u64>,
}

impl W {
    /// Before writing the object `i` of the layout being written: its groups.
    fn mark_member(&mut self, i: usize) {
        self.pending_member = None;
        let Some((p, places)) = &self.layout_places else { return };
        if let Some(at) = places.get(i).copied().flatten().map(|m| (*p, m))
            && let Some(groups) = self.layout_members.get(&at)
        {
            self.pending_member = Some((at, groups.clone()));
        }
    }

    fn new() -> Self {
        Self { sources: Default::default(), untouched: Default::default(), preserved: None, mleader_styles: vec![], style_handles: Default::default(), ltype_handles: Default::default(), block_handles: Default::default(), z: 0.0, z11: false, out: String::with_capacity(1 << 20), handle: 0x20, paper: false, tables: vec![], image_defs: vec![], image_reactors: vec![], mline_styles: vec![], layer_handles: Default::default(), group_of: Default::default(), dim_dicts: Default::default(), clockwise: Default::default(), member_handles: Default::default(), paper_entities: Default::default(), layout_members: Default::default(), layout_places: None, pending_member: None, layout_member_handles: Default::default(), block_member: None, block_member_handles: Default::default(), fields_out: vec![], field_ids: Default::default(), vertices: None, dxf_kept: None }
    }

    fn next_handle(&mut self) -> u64 {
        self.handle += 1;
        self.handle
    }

    fn pair(&mut self, code: i32, value: impl std::fmt::Display) {
        let _ = write!(self.out, "{code:>3}\n{value}\n");
    }

    fn s(&mut self, code: i32, value: &str) {
        let v = encode_text(value);
        self.pair(code, v);
    }

    fn f(&mut self, code: i32, v: f64) {
        let v = if v.is_finite() { v } else { 0.0 };
        // Enough precision and no exponential notation.
        let s = format!("{v:.12}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        let s = if s.is_empty() || s == "-" || s == "-0" { "0" } else { s };
        self.pair(code, s);
    }

    fn h(&mut self, code: i32, handle: u64) {
        self.pair(code, format!("{handle:X}"));
    }

    fn pt(&mut self, xcode: i32, p: Point2) {
        self.f(xcode, p.x);
        self.f(xcode + 10, p.y);
        // Positions are at the height of their object; directions and the points of
        // objects without one are not.
        let z = if xcode == 10 || (xcode == 11 && self.z11) { self.z } else { 0.0 };
        self.f(xcode + 20, z);
    }
}

/// Fixed handles of the tables and main objects.
mod hd {
    pub const VPORT_TABLE: u64 = 0x8;
    pub const LTYPE_TABLE: u64 = 0x5;
    pub const LAYER_TABLE: u64 = 0x2;
    pub const STYLE_TABLE: u64 = 0x3;
    pub const VIEW_TABLE: u64 = 0x6;
    pub const UCS_TABLE: u64 = 0x7;
    pub const APPID_TABLE: u64 = 0x9;
    pub const DIMSTYLE_TABLE: u64 = 0xA;
    pub const BLOCK_RECORD_TABLE: u64 = 0x1;
    pub const ROOT_DICT: u64 = 0xC;
    pub const GROUP_DICT: u64 = 0xD;
    pub const MODEL_RECORD: u64 = 0x1F;
    pub const PAPER_RECORD: u64 = 0x1B;
    pub const PLOTSTYLE_DICT: u64 = 0xE;
    pub const PLOTSTYLE_NORMAL: u64 = 0xF;
    pub const LAYOUT_DICT: u64 = 0x10;
}

/// A paper space layout as written to the file.
struct PaperOut {
    layout: Layout,
    /// Block name in the file: "*Paper_Space" for the active layout, "*Paper_SpaceN" otherwise.
    block: String,
    record: u64,
    handle: u64,
    active: bool,
    entities: Vec<Entity>,
    /// Place of each entity in the layout block (none for the overall viewport added).
    places: Vec<Option<usize>>,
}

struct LayoutsOut {
    model_handle: u64,
    paper: Vec<PaperOut>,
}

/// Associative dimensions: their extension dictionary holds a DIMASSOC that names the
/// objects (and is their reactor). Their breaks (DIMBREAK) are a BREAKDATA in the same
/// dictionary, a reactor of the objects that make them.
fn plan_dims<'a>(w: &mut W, doc: &Document, entities: impl Iterator<Item = &'a Entity>) -> Vec<DimDict> {
    let mut assocs: Vec<DimDict> = vec![];
    for e in entities {
        if let EntityKind::Dimension(d) = &e.kind {
            let refs: Vec<DimRef> = d.assoc.iter().copied().filter(|r| entity_of(w, doc, r.id).is_some() && r.other.is_none_or(|o| entity_of(w, doc, o).is_some())).collect();
            let breaks: Vec<DimBreak> = d.breaks.iter().copied().filter(|b| !matches!(b, DimBreak::Object(o) if entity_of(w, doc, *o).is_none())).collect();
            if refs.is_empty() && breaks.is_empty() {
                continue;
            }
            let dict = w.next_handle();
            w.dim_dicts.insert(e.id, dict);
            let breakdata = (!breaks.is_empty()).then(|| w.next_handle());
            if let Some(h) = breakdata {
                for b in &breaks {
                    if let DimBreak::Object(o) = b {
                        let list = w.group_of.entry(*o).or_default();
                        if !list.contains(&h) {
                            list.push(h);
                        }
                    }
                }
            }
            let assoc = (!refs.is_empty()).then(|| w.next_handle());
            if let Some(assoc) = assoc {
                let mut ids: Vec<EntityId> = refs.iter().flat_map(|r| [Some(r.id), r.other, r.viewport]).flatten().chain([e.id]).collect();
                ids.sort();
                ids.dedup();
                for id in ids {
                    w.group_of.entry(id).or_default().push(assoc);
                }
            }
            let clockwise = refs.iter().find(|r| r.segment > 0).and_then(|r| match &*referenced_of(w, doc, r.id, r.inner)? {
                EntityKind::Polyline(p) => p.vertices.get(r.segment as usize - 1).map(|v| v.bulge < 0.0),
                _ => None,
            });
            let refs = if d.dim_type == DimensionType::ArcLength && d.arc_partial && clockwise == Some(true) {
                w.clockwise.insert(e.id);
                refs.into_iter().map(|r| DimRef { slot: if r.slot < 2 { 1 - r.slot } else { r.slot }, ..r }).collect()
            } else {
                refs
            };
            assocs.push(DimDict { dim: e.id, dict, assoc: assoc.map(|h| (h, refs)), breaks: breakdata.map(|h| (h, breaks)) });
        }
    }
    assocs
}

/// The first id given to the objects of the layouts when written.
const PAPER_IDS: u64 = 1 << 60;

/// An object of the model or of a layout being written.
fn entity_of<'a>(w: &'a W, doc: &'a Document, id: EntityId) -> Option<&'a Entity> {
    if id.0 >= PAPER_IDS { w.paper_entities.get(&id) } else { doc.entity(id) }
}

/// The object a reference names, inside the blocks of an insert where it is there.
fn referenced_of<'a>(w: &'a W, doc: &'a Document, id: EntityId, inner: Option<draftwork_core::BlockPath>) -> Option<std::borrow::Cow<'a, EntityKind>> {
    if id.0 < PAPER_IDS {
        return doc.referenced(id, inner);
    }
    let mut kind = &w.paper_entities.get(&id)?.kind;
    let Some(path) = inner else { return Some(std::borrow::Cow::Borrowed(kind)) };
    let mut t = draftwork_geom::Affine2::IDENTITY;
    for &i in path.indices() {
        let EntityKind::Insert(ins) = kind else { return None };
        let b = doc.block(&ins.block)?;
        t = ins.transform(b.base, 0, 0).then(&t);
        kind = &b.entities.get(i as usize)?.kind;
    }
    let mut k = kind.clone();
    k.transform(&t);
    Some(std::borrow::Cow::Owned(k))
}

/// Assigns block names and handles to the layouts. A drawing without layouts gets
/// an empty "Layout1", as AutoCAD expects at least one paper space layout.
fn plan_layouts(w: &mut W, doc: &Document) -> LayoutsOut {
    let mut list: Vec<Layout> = doc.layouts.clone();
    if list.is_empty() {
        list.push(Layout { name: "Layout1".into(), block: "*Paper_Space".into(), paper_width: 420.0, paper_height: 297.0, tab_order: 1 });
    }
    list.sort_by_key(|l| l.tab_order);
    let active = list.iter().position(|l| l.block.eq_ignore_ascii_case("*Paper_Space")).unwrap_or(0);
    let model_handle = w.next_handle();
    let mut n = 0;
    let paper = list
        .into_iter()
        .enumerate()
        .map(|(i, layout)| {
            let is_active = i == active;
            let block = if is_active {
                "*Paper_Space".to_string()
            } else {
                n += 1;
                format!("*Paper_Space{}", n - 1)
            };
            let record = if is_active { hd::PAPER_RECORD } else { w.next_handle() };
            let mut entities = doc.block(&layout.block).map(|b| b.entities.clone()).unwrap_or_default();
            let mut places: Vec<Option<usize>> = (0..entities.len()).map(Some).collect();
            // Every layout has its overall paper space viewport (id 1), as written by AutoCAD.
            // It is the first object, whatever the draw order of the others.
            let overall = |e: &Entity| matches!(&e.kind, EntityKind::Viewport(v) if v.id <= 1);
            if let Some(i) = entities.iter().position(overall) {
                entities[..=i].rotate_right(1);
                places[..=i].rotate_right(1);
            } else {
                let (pw, ph) = (layout.paper_width, layout.paper_height);
                let c = Point2::new(pw / 2.0, ph / 2.0);
                let overall = Viewport { center: c, width: pw, height: ph, view_center: c, view_height: ph, id: 1, ..Default::default() };
                entities.insert(0, Entity::new(overall));
                places.insert(0, None);
            }
            // Ids of their own for the objects, and the dimensions tied to them name them
            // so (in the layout block they are named by their places).
            let ids: Vec<EntityId> = (0..entities.len()).map(|k| EntityId(PAPER_IDS + ((i as u64) << 32) + k as u64)).collect();
            let id_of = |place: EntityId| places.iter().position(|p| *p == Some(place.0 as usize)).map(|k| ids[k]);
            for (e, id) in entities.iter_mut().zip(&ids) {
                e.id = *id;
                if let EntityKind::Dimension(d) = &mut e.kind
                    && d.names_objects()
                {
                    d.map_objects(id_of);
                }
                w.paper_entities.insert(*id, e.clone());
            }
            PaperOut { layout, block, record, handle: w.next_handle(), active: is_active, entities, places }
        })
        .collect();
    LayoutsOut { model_handle, paper }
}

/// The drawing properties, as AutoCAD writes them in a DXF 2000 file: a record of the
/// named object dictionary (custom properties as "name=value", ten at most).
fn write_dwgprops(w: &mut W, doc: &Document, h: u64) {
    let p = &doc.header.properties;
    w.pair(0, "XRECORD");
    w.h(5, h);
    reactors(w, hd::ROOT_DICT);
    w.h(330, hd::ROOT_DICT);
    w.pair(100, "AcDbXrecord");
    w.pair(280, 1);
    w.pair(1, "DWGPROPS COOKIE");
    for (code, v) in [(2, &p.title), (3, &p.subject), (4, &p.author), (6, &p.comments), (7, &p.keywords), (8, &p.last_saved_by), (9, &p.revision)] {
        w.s(code, v);
    }
    for i in 0..10 {
        let v = p.custom.get(i).map_or("=".to_string(), |(k, v)| format!("{k}={v}"));
        w.s(300 + i as i32, &v);
    }
    let now = draftwork_core::fields::Moment::now().julian();
    w.f(40, 0.0);
    w.f(41, doc.header.created.unwrap_or(now));
    w.f(42, now);
    w.s(1, &p.hyperlink_base);
    w.pair(90, p.custom.len().min(10));
}

/// ACAD_LAYOUT dictionary and the LAYOUT objects (plot settings and layout data).
fn write_layout_objects(w: &mut W, doc: &Document, layouts: &LayoutsOut) {
    w.pair(0, "DICTIONARY");
    w.h(5, hd::LAYOUT_DICT);
    reactors(w, hd::ROOT_DICT);
    w.h(330, hd::ROOT_DICT);
    w.pair(100, "AcDbDictionary");
    w.pair(281, 1);
    w.pair(3, "Model");
    w.h(350, layouts.model_handle);
    for l in &layouts.paper {
        w.s(3, &l.layout.name);
        w.h(350, l.handle);
    }
    let ext = doc.extents();
    let model = Layout { name: "Model".into(), block: "*Model_Space".into(), paper_width: 279.4, paper_height: 215.9, tab_order: 0 };
    write_layout(w, &model, layouts.model_handle, hd::MODEL_RECORD, true, ext);
    for l in &layouts.paper {
        let mut bb = draftwork_geom::BBox::EMPTY;
        for e in &l.entities {
            bb = bb.union(&doc.compute_bbox(e));
        }
        write_layout(w, &l.layout, l.handle, l.record, false, bb);
    }
}

fn write_layout(w: &mut W, l: &Layout, handle: u64, record: u64, model: bool, ext: draftwork_geom::BBox) {
    let (pw, ph) = (l.paper_width.max(1.0), l.paper_height.max(1.0));
    w.pair(0, "LAYOUT");
    w.h(5, handle);
    reactors(w, hd::LAYOUT_DICT);
    w.h(330, hd::LAYOUT_DICT);
    // Plot settings: Draftwork stores the sheet as seen on screen (no plot rotation).
    w.pair(100, "AcDbPlotSettings");
    w.pair(1, "");
    w.pair(2, "none_device");
    w.s(4, &format!("Custom_({pw:.2}_x_{ph:.2}_MM)"));
    w.pair(6, "");
    for code in [40, 41, 42, 43] {
        w.f(code, 0.0);
    }
    w.f(44, pw);
    w.f(45, ph);
    for code in [46, 47, 48, 49, 140, 141] {
        w.f(code, 0.0);
    }
    w.f(142, 1.0);
    w.f(143, 1.0);
    // Flags: plot viewport borders off, use standard scale, print lineweights, draw paper.
    w.pair(70, if model { 1712 } else { 688 });
    w.pair(72, 1);
    w.pair(73, 0);
    w.pair(74, if model { 0 } else { 5 });
    w.pair(7, "");
    w.pair(75, if model { 0 } else { 16 });
    w.f(147, 1.0);
    w.f(148, 0.0);
    w.f(149, 0.0);
    w.pair(100, "AcDbLayout");
    w.s(1, &l.name);
    w.pair(70, 1);
    w.pair(71, if model { 0 } else { l.tab_order.max(1) });
    // Limits are 2D; the other points are 3D (pt writes the Z code).
    w.f(10, 0.0);
    w.f(20, 0.0);
    w.f(11, pw);
    w.f(21, ph);
    w.pt(12, Point2::ZERO);
    let (emin, emax) = if ext.is_empty() { (Point2::ZERO, Point2::ZERO) } else { (ext.min, ext.max) };
    w.pt(14, emin);
    w.pt(15, emax);
    w.f(146, 0.0);
    w.pt(13, Point2::ZERO);
    w.pt(16, Point2::new(1.0, 0.0));
    w.pt(17, Point2::new(0.0, 1.0));
    w.pair(76, 0);
    w.h(330, record);
}

/// The text with field codes of a text that has fields.
fn text_field(e: &Entity) -> Option<&str> {
    match &e.kind {
        EntityKind::Text(t) => t.field.as_deref(),
        EntityKind::MText(m) => m.field.as_deref(),
        EntityKind::AttDef(a) => a.text.field.as_deref(),
        _ => None,
    }
}

/// The fields of the texts, as AutoCAD writes them: in the extension dictionary of
/// each text an ACAD_FIELD dictionary with its TEXT field, whose code names the
/// fields inside it (`%<\_FldIdx 0>%`), and their objects (`%<\_ObjIdx 0>%`);
/// every field in the field list of the drawing.
fn write_fields(w: &mut W, doc: &Document, list: u64) {
    let ctx = draftwork_core::fields::FieldContext::new(doc.file_path.as_deref());
    let mut all = vec![];
    for (dict, text, code) in std::mem::take(&mut w.fields_out) {
        let fields = w.next_handle();
        let top = w.next_handle();
        w.pair(0, "DICTIONARY");
        w.h(5, dict);
        w.h(330, text);
        w.pair(100, "AcDbDictionary");
        w.pair(280, 1);
        w.pair(281, 1);
        w.pair(3, "ACAD_FIELD");
        w.h(360, fields);
        w.pair(0, "DICTIONARY");
        w.h(5, fields);
        reactors(w, dict);
        w.h(330, dict);
        w.pair(100, "AcDbDictionary");
        w.pair(280, 1);
        w.pair(281, 1);
        w.pair(3, "TEXT");
        w.h(360, top);
        write_field(w, doc, &ctx, top, fields, "_text", &code, true, &mut all);
    }
    w.pair(0, "FIELDLIST");
    w.h(5, list);
    reactors(w, hd::ROOT_DICT);
    w.h(330, hd::ROOT_DICT);
    w.pair(100, "AcDbIdSet");
    w.pair(90, all.len());
    for h in &all {
        w.h(330, *h);
    }
    w.pair(100, "AcDbFieldList");
}

/// A FIELD and the fields inside it.
#[allow(clippy::too_many_arguments)]
fn write_field(w: &mut W, doc: &Document, ctx: &draftwork_core::fields::FieldContext, h: u64, owner: u64, evaluator: &str, code: &str, top: bool, all: &mut Vec<u64>) {
    all.push(h);
    let (own, inner, objects) = draftwork_core::fields::split(code);
    let children: Vec<u64> = inner.iter().map(|_| w.next_handle()).collect();
    // What the field gives (a text field: what its fields give, in its text).
    let value = if top { String::new() } else { draftwork_core::fields::evaluate(doc, &format!("%<{code}>%"), ctx, false).unwrap_or_default() };
    w.pair(0, "FIELD");
    w.h(5, h);
    if top {
        reactors(w, owner);
    }
    w.h(330, owner);
    w.pair(100, "AcDbField");
    w.s(1, evaluator);
    // Long codes go on in 3 (250 characters each).
    let chars: Vec<char> = own.chars().collect();
    let chunks: Vec<String> = chars.chunks(250).map(|c| c.iter().collect()).collect();
    w.s(2, chunks.first().map_or("", |c| c.as_str()));
    for c in chunks.iter().skip(1) {
        w.s(3, c);
    }
    w.pair(90, children.len());
    for c in &children {
        w.h(360, *c);
    }
    w.pair(97, objects.len());
    for o in &objects {
        w.h(331, w.member_handles.get(o).copied().unwrap_or(0));
    }
    // The format, where files before AutoCAD 2007 keep it (its own, not that of the
    // fields inside it).
    let format = own.split_once("\\f \"").map_or("", |(_, f)| f.trim_end().trim_end_matches('"'));
    if !top && !format.is_empty() {
        w.s(4, format);
    }
    // A variable: its name; the current date is worked out only on demand.
    let variable = (evaluator == "AcVar").then(|| code.split_whitespace().nth(1).unwrap_or("")).filter(|v| !v.is_empty());
    let date = variable.is_some_and(|v| v.eq_ignore_ascii_case("Date"));
    w.pair(91, if date { 32 } else { 63 });
    w.pair(92, 0);
    w.pair(94, if top { 13 } else { 59 });
    w.pair(95, 2);
    w.pair(96, 0);
    w.s(300, "");
    match variable {
        Some(v) => {
            w.pair(93, 1);
            w.pair(6, "Variable");
            w.pair(90, 4);
            w.s(1, v);
            w.pair(94, 0);
            w.s(300, "");
            w.s(302, "");
            w.pair(304, "ACVALUE_END");
        }
        None => w.pair(93, 0),
    }
    // The value as text (AutoCAD works it out again, with the format of the field;
    // the current date only on demand). Values in files before AutoCAD 2007 have no
    // flags (93).
    w.pair(7, "ACFD_FIELD_VALUE");
    if value.is_empty() {
        w.pair(90, 0);
    } else {
        w.pair(90, 4);
        w.s(1, &value);
    }
    w.pair(94, 0);
    w.s(300, if top { "" } else { format });
    w.s(302, &value);
    w.pair(304, "ACVALUE_END");
    w.s(301, &value);
    w.pair(98, value.chars().count());
    for (c, f) in children.iter().zip(&inner) {
        write_field(w, doc, ctx, *c, h, &draftwork_core::fields::evaluator(f), f, false, all);
    }
}

fn reactors(w: &mut W, owner: u64) {
    w.pair(102, "{ACAD_REACTORS");
    w.h(330, owner);
    w.pair(102, "}");
}

/// Serializes the document into an R2000 DXF string.
pub fn write_string(doc: &Document) -> String {
    let mut w = W::new();
    w.dxf_kept = doc.dxf_kept.clone();
    write(doc, w).out
}

/// Vertices of the polylines of a drawing, by handle.
pub type PolyVertices = std::collections::HashMap<u64, Vec<PolyVertex>>;

/// [`write_string`] with the vertices of the polylines apart, by handle: the native DWG
/// writer does not turn them into text.
pub fn write_string_apart(doc: &Document) -> Written {
    let mut w = W::new();
    w.vertices = Some(PolyVertices::new());
    let w = write(doc, w);
    Written { text: w.out, vertices: w.vertices.unwrap_or_default(), sources: w.sources, untouched: w.untouched }
}

/// What [`write_string_apart`] returns.
pub struct Written {
    pub text: String,
    pub vertices: PolyVertices,
    /// Handles of the file the drawing was read from → handles written.
    pub sources: std::collections::HashMap<u64, u64>,
    /// Handles written of the objects nothing touched since they were read.
    pub untouched: std::collections::HashSet<u64>,
}

fn write(doc: &Document, mut w: W) -> W {
    // The blocks of the arrowheads the dimension styles use, as AutoCAD adds them.
    let missing = doc.missing_arrow_blocks();
    let with_arrows;
    let doc = if missing.is_empty() {
        doc
    } else {
        let mut d = doc.clone();
        d.insert_blocks(missing);
        with_arrows = d;
        &with_arrows
    };
    w.preserved = doc.preserved.clone();
    let doc = &*doc.without_xref_contents();
    let doc = &*doc.with_baked_dimensions();

    // Blocks to write: user blocks + dimensions (with transforms applied).
    let mut blocks: Vec<Block> = doc.blocks().cloned().collect();
    // Tables: graphics in an anonymous block (AutoCAD shows them as a block), the
    // data in DRAFTWORK xdata of the INSERT. Table blocks of a previous save that are
    // no longer used are dropped.
    // So are the blocks of dimensions that were drawn again or erased.
    let used: std::collections::HashSet<String> = doc
        .entities()
        .chain(doc.blocks().flat_map(|b| b.entities.iter()))
        .filter_map(|e| match &e.kind {
            // A multileader is not written as an insert.
            EntityKind::Insert(i) if i.mleader.is_none() => Some(i.block.to_uppercase()),
            EntityKind::Dimension(d) => Some(d.block.to_uppercase()),
            _ => None,
        })
        .collect();
    let leaders: std::collections::HashSet<String> = doc
        .entities()
        .chain(doc.blocks().flat_map(|b| b.entities.iter()))
        .filter_map(|e| match &e.kind {
            EntityKind::Insert(i) if i.mleader.is_some() => Some(i.block.to_uppercase()),
            _ => None,
        })
        .collect();
    blocks.retain(|b| {
        let n = b.name.to_uppercase();
        !(n.starts_with("*T") || n.starts_with("*D") || leaders.contains(&n)) || used.contains(&n)
    });
    let all_tables = doc.entities().chain(doc.blocks().flat_map(|b| b.entities.iter())).filter_map(|e| match &e.kind {
        EntityKind::Table(t) => Some(t.clone()),
        _ => None,
    });
    let mut n_table = 0;
    for t in all_tables {
        if w.tables.iter().any(|(x, _)| *x == t) {
            continue;
        }
        let name = loop {
            n_table += 1;
            let n = format!("*T{}", 9000 + n_table);
            if !blocks.iter().any(|b| b.name.eq_ignore_ascii_case(&n)) {
                break n;
            }
        };
        let mut nb = Block::new(&name, Point2::ZERO);
        nb.entities = table_graphics(&t);
        blocks.push(nb);
        w.tables.push((t, name));
    }
    let block_records: Vec<(String, u64)> = blocks
        .iter()
        .filter(|b| !is_layout_block(&b.name))
        .map(|b| (b.name.clone(), w.next_handle()))
        .collect();
    let layouts = plan_layouts(&mut w, doc);
    // Groups of the objects of the layouts: the members name them as reactors.
    let mut layout_groups: Vec<(draftwork_core::Group, u64, usize, Vec<usize>)> = vec![];
    for g in doc.layout_groups() {
        let Some(p) = layouts.paper.iter().position(|l| l.layout.block.eq_ignore_ascii_case(&g.block)) else { continue };
        let n = layouts.paper[p].places.iter().flatten().count();
        let members: Vec<usize> = g.members.iter().copied().filter(|m| *m < n).collect();
        if members.is_empty() {
            continue;
        }
        let h = w.next_handle();
        for m in &members {
            w.layout_members.entry((p, *m)).or_default().push(h);
        }
        layout_groups.push((g.group.clone(), h, p, members));
    }
    for (name, h) in &block_records {
        if let Some(b) = blocks.iter().find(|b| b.name == *name).filter(|b| b.source != 0) {
            w.sources.entry(b.source).or_insert(*h);
        }
    }
    for l in &layouts.paper {
        if let Some(b) = doc.block(&l.layout.block).filter(|b| b.source != 0) {
            w.sources.entry(b.source).or_insert(l.record);
        }
    }

    write_header(&mut w, doc);
    w.pair(0, "SECTION");
    w.pair(2, "CLASSES");
    // R2000 needs class entries for these objects (AutoCAD rejects the LAYOUT objects otherwise).
    for (name, cpp) in [("ACDBDICTIONARYWDFLT", "AcDbDictionaryWithDefault"), ("ACDBPLACEHOLDER", "AcDbPlaceHolder"), ("LAYOUT", "AcDbLayout")] {
        w.pair(0, "CLASS");
        w.pair(1, name);
        w.pair(2, cpp);
        w.pair(3, "ObjectDBX Classes");
        w.pair(90, 0);
        w.pair(280, 0);
        w.pair(281, 0);
    }
    if !leaders.is_empty() || !doc.mleader_styles.is_empty() {
        for (name, cpp, app, flags, entity) in
            [("MULTILEADER", "AcDbMLeader", "ACDB_MLEADER_CLASS", 1025, 1), ("MLEADERSTYLE", "AcDbMLeaderStyle", "ACDB_MLEADERSTYLE_CLASS", 4095, 0)]
        {
            w.pair(0, "CLASS");
            w.pair(1, name);
            w.pair(2, cpp);
            w.pair(3, app);
            w.pair(90, flags);
            w.pair(280, 0);
            w.pair(281, entity);
        }
        let mut styles = doc.mleader_styles.clone();
        if !styles.iter().any(|s| s.name.eq_ignore_ascii_case("Standard")) {
            styles.push(draftwork_core::mleader::MLeaderStyle::standard());
        }
        w.mleader_styles = styles.into_iter().map(|s| (s, w.next_handle())).collect();
    }
    // Associative dimensions (as written by AutoCAD).
    w.pair(0, "CLASS");
    w.pair(1, "DIMASSOC");
    w.pair(2, "AcDbDimAssoc");
    w.pair(3, "AcDbDimAssoc|Product Desc:     AcDim ARX App For Dimension|Company:          Autodesk, Inc.|WEB Address:      www.autodesk.com");
    w.pair(90, 0);
    w.pair(280, 0);
    w.pair(281, 0);
    // Fields of the texts (as written by AutoCAD).
    fn attribute_fields(e: &Entity) -> Vec<&str> {
        match &e.kind {
            EntityKind::Insert(i) => i.attributes.iter().filter_map(|a| a.text.field.as_deref()).collect(),
            _ => vec![],
        }
    }
    let texts_with_fields = doc
        .entities()
        .chain(doc.blocks().flat_map(|b| b.entities.iter()))
        .flat_map(|e| text_field(e).into_iter().chain(attribute_fields(e)))
        .collect::<Vec<_>>();
    if !texts_with_fields.is_empty() {
        for (name, cpp, flags) in [("FIELD", "AcDbField", 1152), ("FIELDLIST", "AcDbFieldList", 1152)] {
            w.pair(0, "CLASS");
            w.pair(1, name);
            w.pair(2, cpp);
            w.pair(3, "ObjectDBX Classes");
            w.pair(90, flags);
            w.pair(280, 0);
            w.pair(281, 0);
        }
        w.field_ids = texts_with_fields.iter().flat_map(|f| draftwork_core::fields::objects(f)).collect();
    }
    // Breaks of dimensions (as written by AutoCAD).
    if doc.entities().any(|e| matches!(&e.kind, EntityKind::Dimension(d) if !d.breaks.is_empty())) {
        w.pair(0, "CLASS");
        w.pair(1, "BREAKDATA");
        w.pair(2, "AcDbBreakData");
        w.pair(3, "ObjectDBX Classes");
        w.pair(90, 1024);
        w.pair(280, 0);
        w.pair(281, 0);
    }
    // WIPEOUT entity class (as written by AutoCAD).
    w.pair(0, "CLASS");
    w.pair(1, "WIPEOUT");
    w.pair(2, "AcDbWipeout");
    w.pair(3, "WipeOut|AutoCAD Express Tool|expresstools@autodesk.com");
    w.pair(90, 127);
    w.pair(280, 0);
    w.pair(281, 1);
    // Arc length and jogged radius dimensions (as written by AutoCAD).
    for (t, name, cpp) in [(DimensionType::ArcLength, "ARC_DIMENSION", "AcDbArcDimension"), (DimensionType::JoggedRadius, "LARGE_RADIAL_DIMENSION", "AcDbRadialDimensionLarge")] {
        let of = |e: &Entity| matches!(&e.kind, EntityKind::Dimension(d) if d.dim_type == t);
        if doc.entities().chain(doc.blocks().flat_map(|b| b.entities.iter())).any(of) {
            w.pair(0, "CLASS");
            w.pair(1, name);
            w.pair(2, cpp);
            w.pair(3, "ObjectDBX Classes");
            w.pair(90, 1025);
            w.pair(280, 0);
            w.pair(281, 1);
        }
    }
    // Raster images (as written by AutoCAD).
    for (name, cpp, flags, entity) in [("IMAGE", "AcDbRasterImage", 127, 1), ("IMAGEDEF", "AcDbRasterImageDef", 0, 0), ("IMAGEDEF_REACTOR", "AcDbRasterImageDefReactor", 1, 0)] {
        w.pair(0, "CLASS");
        w.pair(1, name);
        w.pair(2, cpp);
        w.pair(3, "ISM");
        w.pair(90, flags);
        w.pair(280, 0);
        w.pair(281, entity);
    }
    w.pair(0, "ENDSEC");
    write_tables(&mut w, doc, &block_records, &layouts);

    // The dimensions of the layouts tied to their objects (the layouts not active are
    // written in the blocks).
    let paper_ents: Vec<Entity> = layouts.paper.iter().flat_map(|l| l.entities.iter().cloned()).collect();
    let mut assocs = plan_dims(&mut w, doc, paper_ents.iter());

    // BLOCKS: model space, every paper space (only the active one is empty here:
    // its entities go to the ENTITIES section), then the user blocks.
    w.pair(0, "SECTION");
    w.pair(2, "BLOCKS");
    write_block_def(&mut w, "*Model_Space", Point2::ZERO, hd::MODEL_RECORD, &[], doc);
    for (p, l) in layouts.paper.iter().enumerate() {
        w.paper = true;
        let ents: &[Entity] = if l.active { &[] } else { &l.entities };
        w.layout_places = Some((p, l.places.clone()));
        write_block_def(&mut w, &l.block, Point2::ZERO, l.record, ents, doc);
        w.layout_places = None;
        w.paper = false;
    }
    for (name, rec_h) in &block_records {
        let b = blocks.iter().find(|b| &b.name == name).unwrap();
        write_block_def(&mut w, &b.name, b.base, *rec_h, &b.entities, doc);
    }
    w.pair(0, "ENDSEC");

    // ENTITIES
    w.pair(0, "SECTION");
    w.pair(2, "ENTITIES");
    // Groups: the members name them as reactors.
    let mut groups: Vec<(&draftwork_core::Group, u64)> = vec![];
    for g in doc.groups() {
        let members: Vec<EntityId> = g.members.iter().copied().filter(|m| doc.entity(*m).is_some()).collect();
        if !members.is_empty() {
            let h = w.next_handle();
            for m in members {
                w.group_of.entry(m).or_default().push(h);
            }
            groups.push((g, h));
        }
    }
    assocs.extend(plan_dims(&mut w, doc, doc.entities()));
    for e in doc.entities() {
        write_entity(&mut w, e, hd::MODEL_RECORD);
    }
    // Paper space of the active layout.
    if let Some((p, l)) = layouts.paper.iter().enumerate().find(|(_, l)| l.active) {
        w.paper = true;
        w.layout_places = Some((p, l.places.clone()));
        for (i, e) in l.entities.iter().enumerate() {
            w.mark_member(i);
            write_entity(&mut w, e, hd::PAPER_RECORD);
        }
        w.layout_places = None;
        w.paper = false;
    }
    w.group_of.clear();
    w.dim_dicts.clear();
    w.clockwise.clear();
    w.pair(0, "ENDSEC");

    // OBJECTS
    w.pair(0, "SECTION");
    w.pair(2, "OBJECTS");
    w.pair(0, "DICTIONARY");
    w.h(5, hd::ROOT_DICT);
    w.h(330, 0);
    w.pair(100, "AcDbDictionary");
    w.pair(281, 1);
    w.pair(3, "ACAD_GROUP");
    w.h(350, hd::GROUP_DICT);
    w.pair(3, "ACAD_LAYOUT");
    w.h(350, hd::LAYOUT_DICT);
    w.pair(3, "ACAD_PLOTSTYLENAME");
    w.h(350, hd::PLOTSTYLE_DICT);
    let image_dict = (!w.image_defs.is_empty()).then(|| w.next_handle());
    if let Some(d) = image_dict {
        w.pair(3, "ACAD_IMAGE_DICT");
        w.h(350, d);
    }
    let mleader_dict = (!w.mleader_styles.is_empty()).then(|| w.next_handle());
    if let Some(d) = mleader_dict {
        w.pair(3, "ACAD_MLEADERSTYLE");
        w.h(350, d);
    }
    let mline_dict = w.next_handle();
    w.pair(3, "ACAD_MLINESTYLE");
    w.h(350, mline_dict);
    let field_list = (!w.fields_out.is_empty()).then(|| w.next_handle());
    if let Some(h) = field_list {
        w.pair(3, "ACAD_FIELDLIST");
        w.h(350, h);
    }
    let props = w.next_handle();
    w.pair(3, "DWGPROPS");
    w.h(350, props);
    write_layout_objects(&mut w, doc, &layouts);
    write_dwgprops(&mut w, doc, props);
    if let Some(d) = image_dict {
        write_image_objects(&mut w, d);
    }
    write_mline_styles(&mut w, mline_dict);
    if let Some(d) = mleader_dict {
        write_mleader_styles(&mut w, d);
    }
    w.pair(0, "DICTIONARY");
    w.h(5, hd::GROUP_DICT);
    reactors(&mut w, hd::ROOT_DICT);
    w.h(330, hd::ROOT_DICT);
    w.pair(100, "AcDbDictionary");
    w.pair(281, 1);
    // The groups of the layouts too; the names are made unique (they were given in
    // separate spaces).
    let mut all: Vec<(draftwork_core::Group, u64, Vec<u64>)> =
        groups.iter().map(|(g, h)| ((*g).clone(), *h, g.members.iter().filter_map(|m| w.member_handles.get(m).copied()).collect())).collect();
    for (g, h, p, members) in &layout_groups {
        all.push((g.clone(), *h, members.iter().filter_map(|m| w.layout_member_handles.get(&(*p, *m)).copied()).collect()));
    }
    let mut taken = std::collections::HashSet::new();
    for (g, ..) in &mut all {
        if !taken.insert(g.name.to_uppercase()) {
            let (base, start) = if g.is_unnamed() { ("*A".to_string(), 1) } else { (g.name.clone(), 2) };
            g.name = (start..).map(|i| format!("{base}{i}")).find(|n| !taken.contains(&n.to_uppercase())).unwrap_or_default();
            taken.insert(g.name.to_uppercase());
        }
    }
    for (g, h, _) in &all {
        w.s(3, &g.name);
        w.h(350, *h);
    }
    for (g, h, members) in &all {
        w.pair(0, "GROUP");
        w.h(5, *h);
        reactors(&mut w, hd::GROUP_DICT);
        w.h(330, hd::GROUP_DICT);
        w.pair(100, "AcDbGroup");
        w.s(300, &g.description);
        w.pair(70, g.is_unnamed() as i32);
        w.pair(71, g.selectable as i32);
        for m in members {
            w.h(340, *m);
        }
    }
    for a in &assocs {
        let Some(dim) = w.member_handles.get(&a.dim).copied() else { continue };
        w.pair(0, "DICTIONARY");
        w.h(5, a.dict);
        w.h(330, dim);
        w.pair(100, "AcDbDictionary");
        w.pair(280, 1);
        w.pair(281, 1);
        if let Some((h, _)) = &a.breaks {
            w.pair(3, "ACAD_BREAKDATA");
            w.h(360, *h);
        }
        if let Some((h, _)) = &a.assoc {
            w.pair(3, "ACAD_DIMASSOC");
            w.h(360, *h);
        }
        if let Some((h, breaks)) = &a.breaks {
            w.pair(0, "BREAKDATA");
            w.h(5, *h);
            reactors(&mut w, a.dict);
            w.h(330, a.dict);
            w.pair(100, "AcDbBreakData");
            w.pair(70, 0);
            w.h(330, dim);
            let breaks: Vec<(DimBreak, Option<u64>)> = breaks
                .iter()
                .filter_map(|b| match b {
                    DimBreak::Object(o) => w.member_handles.get(o).map(|h| (*b, Some(*h))),
                    DimBreak::Manual(..) => Some((*b, None)),
                })
                .collect();
            w.pair(90, breaks.len());
            for (b, object) in breaks {
                w.pair(100, "AcDbBreakPointRef");
                let (p, q) = match b {
                    DimBreak::Manual(p, q) => (p, q),
                    DimBreak::Object(_) => (Point2::ZERO, Point2::ZERO),
                };
                w.pair(71, if object.is_some() { 0 } else { 2 });
                w.pair(72, 0);
                w.pair(91, if object.is_some() { -1 } else { 3 });
                w.f(10, p.x);
                w.f(20, p.y);
                w.f(30, 0.0);
                w.f(11, q.x);
                w.f(21, q.y);
                w.f(31, 0.0);
                if let Some(o) = object {
                    w.h(331, o);
                    w.pair(73, 2);
                    w.pair(92, 0);
                }
            }
        }
        let Some((assoc, refs)) = &a.assoc else { continue };
        w.pair(0, "DIMASSOC");
        w.h(5, *assoc);
        reactors(&mut w, a.dict);
        w.h(330, a.dict);
        w.pair(100, "AcDbDimAssoc");
        w.h(330, dim);
        let refs: Vec<DimRef> = (0..4u8).filter_map(|s| refs.iter().find(|r| r.slot == s).copied()).filter(|r| !object_path(&w, doc, r).is_empty() && other_path(&w, doc, r).is_none_or(|p| !p.is_empty())).collect();
        w.pair(90, refs.iter().fold(0, |f, r| f | 1 << r.slot));
        // Tied to the model from a layout.
        w.pair(70, refs.iter().any(|r| r.viewport.is_some()) as i32);
        w.pair(71, 0);
        for r in refs {
            w.pair(1, "AcDbOsnapPointRef");
            w.pair(72, r.kind.code());
            for h in object_path(&w, doc, &r) {
                w.h(331, h);
            }
            w.pair(73, 2);
            w.pair(91, r.segment);
            w.f(40, r.param);
            w.f(10, 0.0);
            w.f(20, 0.0);
            w.f(30, 0.0);
            if let Some(path) = other_path(&w, doc, &r) {
                for h in path {
                    w.h(332, h);
                }
                w.pair(74, 2);
                w.pair(92, 0);
            }
            w.pair(75, 0);
        }
    }
    // Plot styles by name: "Normal" is the placeholder referenced by the layers.
    w.pair(0, "ACDBDICTIONARYWDFLT");
    w.h(5, hd::PLOTSTYLE_DICT);
    reactors(&mut w, hd::ROOT_DICT);
    w.h(330, hd::ROOT_DICT);
    w.pair(100, "AcDbDictionary");
    w.pair(281, 1);
    w.pair(3, "Normal");
    w.h(350, hd::PLOTSTYLE_NORMAL);
    w.pair(100, "AcDbDictionaryWithDefault");
    w.h(340, hd::PLOTSTYLE_NORMAL);
    w.pair(0, "ACDBPLACEHOLDER");
    w.h(5, hd::PLOTSTYLE_NORMAL);
    reactors(&mut w, hd::PLOTSTYLE_DICT);
    w.h(330, hd::PLOTSTYLE_DICT);
    if let Some(list) = field_list {
        write_fields(&mut w, doc, list);
    }
    w.pair(0, "ENDSEC");
    w.pair(0, "EOF");

    if let Some(k) = w.dxf_kept.take() {
        w.out = crate::keep::splice(&w.out, &k, &w.sources, &w.untouched, &mut w.handle);
    }
    // Update $HANDSEED now that the count is known.
    let seed = format!("{:X}", w.handle + 1);
    w.out = w.out.replacen("__HANDSEED__", &seed, 1);
    w
}

fn is_layout_block(name: &str) -> bool {
    let u = name.to_uppercase();
    u.starts_with("*MODEL_SPACE") || u.starts_with("*PAPER_SPACE")
}

fn write_header(w: &mut W, doc: &Document) {
    let h = &doc.header;
    let ext = doc.extents();
    let (emin, emax) = if ext.is_empty() { (Point2::ZERO, Point2::ZERO) } else { (ext.min, ext.max) };
    w.pair(0, "SECTION");
    w.pair(2, "HEADER");
    w.pair(9, "$ACADVER");
    w.pair(1, "AC1015");
    w.pair(9, "$DWGCODEPAGE");
    w.pair(3, "ANSI_1252");
    w.pair(9, "$HANDSEED");
    w.pair(5, "__HANDSEED__");
    // Created (as read, or now) and saved now.
    let now = draftwork_core::fields::Moment::now().julian();
    w.pair(9, "$TDCREATE");
    w.f(40, h.created.unwrap_or(now));
    w.pair(9, "$TDUPDATE");
    w.f(40, now);
    w.pair(9, "$INSBASE");
    w.pt(10, h.insbase);
    w.pair(9, "$EXTMIN");
    w.pt(10, emin);
    w.pair(9, "$EXTMAX");
    w.pt(10, emax);
    w.pair(9, "$LTSCALE");
    w.f(40, h.ltscale);
    w.pair(9, "$DIMSTYLE");
    w.s(2, &h.current_dim_style);
    w.pair(9, "$TEXTSIZE");
    w.f(40, h.text_size);
    w.pair(9, "$CLAYER");
    w.s(8, &h.current_layer);
    w.pair(9, "$PDMODE");
    w.pair(70, h.pdmode);
    w.pair(9, "$PDSIZE");
    w.f(40, h.pdsize);
    w.pair(9, "$DIMSCALE");
    w.f(40, h.dimscale);
    w.pair(9, "$FILLETRAD");
    w.f(40, h.fillet_radius);
    w.pair(9, "$INSUNITS");
    w.pair(70, h.insunits);
    for (name, v) in [("$LUNITS", h.lunits), ("$LUPREC", h.luprec), ("$AUNITS", h.aunits), ("$AUPREC", h.auprec), ("$ANGDIR", h.angdir as i16), ("$LIMCHECK", h.limcheck as i16)] {
        w.pair(9, name);
        w.pair(70, v);
    }
    // The limits are 2D points: AutoCAD rejects the file if they have a Z.
    w.pair(9, "$LIMMIN");
    w.f(10, h.limmin.x);
    w.f(20, h.limmin.y);
    w.pair(9, "$LIMMAX");
    w.f(10, h.limmax.x);
    w.f(20, h.limmax.y);
    let (ux, uy) = h.ucs.axes();
    for (name, p) in [("$UCSORG", h.ucs.origin), ("$UCSXDIR", Point2::new(ux.x, ux.y)), ("$UCSYDIR", Point2::new(uy.x, uy.y))] {
        w.pair(9, name);
        w.f(10, p.x);
        w.f(20, p.y);
        w.f(30, 0.0);
    }
    w.pair(9, "$MEASUREMENT");
    w.pair(70, h.measurement);
    w.pair(0, "ENDSEC");
}

fn table_start(w: &mut W, name: &str, handle: u64, count: usize) {
    w.pair(0, "TABLE");
    w.pair(2, name);
    w.h(5, handle);
    w.h(330, 0);
    w.pair(100, "AcDbSymbolTable");
    w.pair(70, count);
}

fn record_start(w: &mut W, kind: &str, table: u64, subclass: &str) -> u64 {
    let h = w.next_handle();
    w.pair(0, kind);
    w.h(5, h);
    w.h(330, table);
    w.pair(100, "AcDbSymbolTableRecord");
    w.pair(100, subclass);
    h
}

fn write_tables(w: &mut W, doc: &Document, block_records: &[(String, u64)], layouts: &LayoutsOut) {
    w.pair(0, "SECTION");
    w.pair(2, "TABLES");

    // VPORT looking at the drawing extents.
    table_start(w, "VPORT", hd::VPORT_TABLE, 1);
    record_start(w, "VPORT", hd::VPORT_TABLE, "AcDbViewportTableRecord");
    let ext = doc.extents();
    let (c, height) = if ext.is_empty() {
        (Point2::new(0.0, 0.0), 100.0)
    } else {
        (ext.center(), ext.height().max(ext.width() / 1.6).max(1.0) * 1.1)
    };
    w.pair(2, "*Active");
    w.pair(70, 0);
    w.f(10, 0.0);
    w.f(20, 0.0);
    w.f(11, 1.0);
    w.f(21, 1.0);
    w.f(12, c.x);
    w.f(22, c.y);
    w.f(13, 0.0);
    w.f(23, 0.0);
    w.f(14, 10.0);
    w.f(24, 10.0);
    w.f(15, 10.0);
    w.f(25, 10.0);
    w.f(16, 0.0);
    w.f(26, 0.0);
    w.f(36, 1.0);
    w.f(17, 0.0);
    w.f(27, 0.0);
    w.f(37, 0.0);
    w.f(40, height);
    w.f(41, 1.6);
    w.f(42, 50.0);
    w.f(43, 0.0);
    w.f(44, 0.0);
    w.f(50, 0.0);
    w.f(51, 0.0);
    w.pair(71, 0);
    w.pair(72, 100);
    w.pair(73, 1);
    w.pair(74, 3);
    w.pair(75, 0);
    w.pair(76, 0);
    w.pair(77, 0);
    w.pair(78, 0);
    w.pair(0, "ENDTAB");

    // LTYPE
    let lts: Vec<_> = doc.linetypes.iter().collect();
    table_start(w, "LTYPE", hd::LTYPE_TABLE, lts.len());
    for lt in lts {
        let lh = record_start(w, "LTYPE", hd::LTYPE_TABLE, "AcDbLinetypeTableRecord");
        w.ltype_handles.insert(lt.name.to_uppercase(), lh);
        w.s(2, &lt.name);
        w.pair(70, 0);
        w.s(3, &lt.description);
        w.pair(72, 65);
        w.pair(73, lt.pattern.len());
        w.f(40, lt.pattern_length());
        for d in &lt.pattern {
            w.f(49, *d);
            w.pair(74, 0);
        }
    }
    w.pair(0, "ENDTAB");

    // LAYER
    let layers: Vec<_> = doc.layers.iter().collect();
    table_start(w, "LAYER", hd::LAYER_TABLE, layers.len());
    for l in layers {
        let lh = record_start(w, "LAYER", hd::LAYER_TABLE, "AcDbLayerTableRecord");
        w.layer_handles.insert(l.name.to_uppercase(), lh);
        w.s(2, &l.name);
        let flags = (l.frozen as i32) | ((l.locked as i32) << 2);
        w.pair(70, flags);
        let (aci, tc) = match l.color {
            Color::Aci(a) => (a as i32, None),
            Color::True(rgb) => (draftwork_core::color::rgb_to_nearest_aci(rgb) as i32, Some(rgb)),
            _ => (7, None),
        };
        w.pair(62, if l.on { aci } else { -aci });
        if let Some(rgb) = tc {
            w.pair(420, rgb.to_u32());
        }
        let lt = if doc.linetypes.contains(&l.linetype) { l.linetype.as_str() } else { "Continuous" };
        w.s(6, lt);
        w.pair(290, l.plot as i32);
        w.pair(370, l.lineweight.to_dxf());
        w.h(390, hd::PLOTSTYLE_NORMAL);
    }
    w.pair(0, "ENDTAB");

    // STYLE
    let styles: Vec<_> = doc.text_styles.iter().collect();
    table_start(w, "STYLE", hd::STYLE_TABLE, styles.len());
    w.block_handles = block_records.iter().map(|(n, h)| (n.to_uppercase(), *h)).collect();
    let mut style_handles: Vec<(String, u64)> = vec![];
    for s in styles {
        let sh = record_start(w, "STYLE", hd::STYLE_TABLE, "AcDbTextStyleTableRecord");
        style_handles.push((s.name.to_uppercase(), sh));
        w.style_handles.insert(s.name.to_uppercase(), sh);
        w.s(2, &s.name);
        w.pair(70, 0);
        w.f(40, s.height);
        w.f(41, s.width_factor);
        w.f(50, rad_to_deg(s.oblique));
        w.pair(71, 0);
        w.f(42, 2.5);
        w.s(3, if s.font.is_empty() { "txt" } else { &s.font });
        w.pair(4, "");
    }
    w.pair(0, "ENDTAB");

    table_start(w, "VIEW", hd::VIEW_TABLE, 0);
    w.pair(0, "ENDTAB");
    table_start(w, "UCS", hd::UCS_TABLE, 0);
    w.pair(0, "ENDTAB");

    let mut apps: Vec<String> = ["ACAD", "AcadAnnotative", "DRAFTWORK"].map(String::from).to_vec();
    // The arc symbol and the jog angle of the dimension styles (xdata in AutoCAD 2000).
    if doc.dim_styles.iter().any(|d| d.arc_symbol != 0) {
        apps.push("ACAD_DSTYLE_DIMARC_LENGTH_SYMBOL".into());
    }
    if doc.dim_styles.iter().any(|d| (d.jog_angle - std::f64::consts::FRAC_PI_4).abs() > 1e-12) {
        apps.push("ACAD_DSTYLE_DIMJOGGED_JOGANGLE_SYMBOL".into());
    }
    let break_size = draftwork_core::DimStyle::default_break_size(doc.header.measurement != 0);
    if doc.dim_styles.iter().any(|d| (d.break_size - break_size).abs() > 1e-12) {
        apps.push("ACAD_DSTYLE_DIMBREAK".into());
    }
    if let Some(p) = &doc.preserved {
        let lists = p.eed.values().chain(p.objects.values().map(|o| &o.eed));
        let mut more: Vec<String> = lists.flatten().map(|x| x.0.clone()).collect();
        more.sort();
        more.dedup();
        for a in more {
            if !apps.iter().any(|x| x.eq_ignore_ascii_case(&a)) {
                apps.push(a);
            }
        }
    }
    table_start(w, "APPID", hd::APPID_TABLE, apps.len());
    for app in &apps {
        record_start(w, "APPID", hd::APPID_TABLE, "AcDbRegAppTableRecord");
        w.pair(2, app);
        w.pair(70, 0);
    }
    w.pair(0, "ENDTAB");

    // DIMSTYLE (uses code 105 as handle).
    w.pair(0, "TABLE");
    w.pair(2, "DIMSTYLE");
    w.h(5, hd::DIMSTYLE_TABLE);
    w.h(330, 0);
    w.pair(100, "AcDbSymbolTable");
    // All dimension styles in use (model space and blocks).
    let mut dim_styles: Vec<String> = doc.dim_styles.iter().map(|d| d.name.clone()).collect();
    let all = doc.entities().chain(doc.blocks().flat_map(|b| b.entities.iter()));
    for e in all {
        if let EntityKind::Dimension(d) = &e.kind {
            if !d.style.is_empty() && !dim_styles.iter().any(|s| s.eq_ignore_ascii_case(&d.style)) {
                dim_styles.push(d.style.clone());
            }
        }
    }
    w.pair(70, dim_styles.len());
    w.pair(100, "AcDbDimStyleTable");
    w.pair(71, 0);
    for name in &dim_styles {
        let h = w.next_handle();
        w.pair(0, "DIMSTYLE");
        w.h(105, h);
        w.h(330, hd::DIMSTYLE_TABLE);
        w.pair(100, "AcDbSymbolTableRecord");
        w.pair(100, "AcDbDimStyleTableRecord");
        w.s(2, name);
        w.pair(70, 0);
        if let Some(d) = doc.dim_styles.get(name) {
            // Annotative styles: R2000 has no annotation scale, the current one is the DIMSCALE.
            w.f(40, if d.annotative { doc.header.annotation_scale } else { d.scale });
            w.f(41, d.arrow_size);
            w.f(42, d.ext_offset);
            w.f(43, d.baseline_spacing);
            w.f(44, d.ext_extend);
            w.f(140, d.text_height);
            w.f(147, d.text_gap);
            w.pair(271, d.decimals);
            w.pair(278, d.decimal_separator as u32);
            // Text placement, extension line suppression and tolerances.
            w.pair(77, if d.text_above { 1 } else { 0 });
            w.pair(280, d.text_just);
            w.pair(289, d.fit);
            w.pair(73, u8::from(d.inside_horizontal));
            w.pair(279, d.text_move);
            w.pair(74, u8::from(d.outside_horizontal));
            w.pair(174, u8::from(d.text_inside));
            w.pair(175, u8::from(d.suppress_outside_arrows));
            w.pair(172, u8::from(d.force_line));
            w.pair(75, if d.suppress_ext1 { 1 } else { 0 });
            w.pair(76, if d.suppress_ext2 { 1 } else { 0 });
            w.pair(71, if d.tolerance { 1 } else { 0 });
            w.f(47, d.tol_plus);
            w.f(48, d.tol_minus);
            w.pair(72, if d.limits { 1 } else { 0 });
            w.pair(272, d.tol_decimals);
            w.f(146, d.tol_height);
            w.pair(277, d.unit.code());
            w.pair(276, d.fraction_format);
            w.pair(78, d.zero_suppression);
            w.f(144, d.linear_factor);
            w.f(45, d.round_off);
            w.pair(275, d.angle_unit.code());
            w.pair(179, d.angle_decimals.unwrap_or(d.decimals));
            w.pair(170, if d.alt_units { 1 } else { 0 });
            w.f(143, d.alt_factor);
            w.pair(171, d.alt_decimals);
            w.pair(273, d.alt_unit.code());
            w.pair(285, d.alt_zero_suppression);
            w.f(148, d.alt_round_off);
            if !d.suffix.is_empty() {
                w.s(3, &d.suffix);
            }
            if !d.alt_suffix.is_empty() {
                w.s(4, &d.alt_suffix);
            }
            if let Some((_, sh)) = style_handles.iter().find(|(n, _)| *n == d.text_style.to_uppercase()) {
                w.h(340, *sh);
            }
            // Arrowheads (blocks; none for the closed filled one) and colors.
            let block = |n: &str| (!n.is_empty()).then(|| w.block_handles.get(&n.to_uppercase()).copied()).flatten();
            let (b1, b2, bl) = (block(&d.arrow1), block(&d.arrow2), block(&d.leader_arrow));
            let separate = d.arrow1 != d.arrow2;
            w.pair(173, if separate { 1 } else { 0 });
            if let Some(h) = bl {
                w.h(341, h);
            }
            if let Some(h) = b1 {
                w.h(342, h);
            }
            if separate {
                if let Some(h) = b1 {
                    w.h(343, h);
                }
                if let Some(h) = b2 {
                    w.h(344, h);
                }
            }
            let aci = |c: Color| match c {
                Color::ByBlock => 0,
                Color::ByLayer => 256,
                Color::Aci(a) => a as i32,
                Color::True(rgb) => draftwork_core::color::rgb_to_nearest_aci(rgb) as i32,
            };
            w.pair(176, aci(d.line_color));
            w.pair(177, aci(d.ext_color));
            w.pair(178, aci(d.text_color));
            if d.annotative {
                // Same xdata AutoCAD uses for annotative styles.
                w.pair(1001, "AcadAnnotative");
                w.pair(1000, "AnnotativeData");
                w.pair(1002, "{");
                w.pair(1070, 1);
                w.pair(1070, 1);
                w.pair(1002, "}");
            }
            // As AutoCAD writes them in AutoCAD 2000 files.
            if d.arc_symbol != 0 {
                w.pair(1001, "ACAD_DSTYLE_DIMARC_LENGTH_SYMBOL");
                w.pair(1070, 379);
                w.pair(1070, d.arc_symbol);
            }
            if (d.jog_angle - std::f64::consts::FRAC_PI_4).abs() > 1e-12 {
                w.pair(1001, "ACAD_DSTYLE_DIMJOGGED_JOGANGLE_SYMBOL");
                w.pair(1070, 384);
                w.f(1040, d.jog_angle);
            }
            if (d.break_size - break_size).abs() > 1e-12 {
                w.pair(1001, "ACAD_DSTYLE_DIMBREAK");
                w.pair(1070, 391);
                w.f(1040, d.break_size);
            }
        }
    }
    w.pair(0, "ENDTAB");

    // BLOCK_RECORD
    // Layout block records point to their LAYOUT object (code 340).
    let layout_records = std::iter::once(("*Model_Space".to_string(), hd::MODEL_RECORD, Some(layouts.model_handle)))
        .chain(layouts.paper.iter().map(|l| (l.block.clone(), l.record, Some(l.handle))));
    let all: Vec<(String, u64, Option<u64>)> =
        layout_records.chain(block_records.iter().map(|(n, h)| (n.clone(), *h, None))).collect();
    table_start(w, "BLOCK_RECORD", hd::BLOCK_RECORD_TABLE, all.len());
    for (name, h, layout) in all {
        w.pair(0, "BLOCK_RECORD");
        w.h(5, h);
        w.h(330, hd::BLOCK_RECORD_TABLE);
        w.pair(100, "AcDbSymbolTableRecord");
        w.pair(100, "AcDbBlockTableRecord");
        w.s(2, &name);
        if let Some(lh) = layout {
            w.h(340, lh);
        }
    }
    w.pair(0, "ENDTAB");

    w.pair(0, "ENDSEC");
}

/// The handles of the object a reference names: the insert and, for an object inside
/// its blocks, the nested inserts and the object (none if one was not written).
fn object_path(w: &W, doc: &Document, r: &DimRef) -> Vec<u64> {
    let Some(&first) = w.member_handles.get(&r.id) else { return vec![] };
    // An object of the model seen through a viewport of a layout: the viewport first.
    let mut out = match r.viewport {
        Some(v) => match w.member_handles.get(&v) {
            Some(h) => vec![*h, first],
            None => return vec![],
        },
        None => vec![first],
    };
    let Some(path) = r.inner else { return out };
    let Some(mut kind) = entity_of(w, doc, r.id).map(|e| &e.kind) else { return vec![] };
    for &i in path.indices() {
        let EntityKind::Insert(ins) = kind else { return vec![] };
        let (Some(b), Some(h)) = (doc.block(&ins.block), w.block_member_handles.get(&(ins.block.clone(), i as usize))) else { return vec![] };
        let Some(e) = b.entities.get(i as usize) else { return vec![] };
        out.push(*h);
        kind = &e.kind;
    }
    out
}

/// The handles of the second object of an intersection, as [`object_path`].
fn other_path(w: &W, doc: &Document, r: &DimRef) -> Option<Vec<u64>> {
    r.other.map(|o| object_path(w, doc, &DimRef { id: o, inner: r.other_inner, ..*r }))
}

fn write_block_def(
    w: &mut W,
    name: &str,
    base: Point2,
    record: u64,
    entities: &[Entity],
    doc: &Document,
) {
    let xref = doc.block(name).and_then(|b| b.xref.as_ref());
    let h = w.next_handle();
    w.pair(0, "BLOCK");
    w.h(5, h);
    w.h(330, record);
    w.pair(100, "AcDbEntity");
    w.pair(8, "0");
    w.pair(100, "AcDbBlockBegin");
    w.s(2, name);
    w.pair(70, match xref {
        Some(x) if x.overlay => 12,
        Some(_) => 4,
        None if name.starts_with('*') && !is_layout_block(name) => 1,
        None => 0,
    });
    if xref.is_some_and(|x| x.unloaded) {
        w.pair(71, 1);
    }
    w.pt(10, base);
    w.s(3, name);
    w.s(1, xref.map_or("", |x| x.path.as_str()));
    let user = w.layout_places.is_none() && doc.block(name).is_some();
    for (i, e) in entities.iter().enumerate() {
        w.mark_member(i);
        w.block_member = user.then(|| (name.to_string(), i));
        write_entity(w, e, record);
    }
    w.block_member = None;
    let h = w.next_handle();
    w.pair(0, "ENDBLK");
    w.h(5, h);
    w.h(330, record);
    w.pair(100, "AcDbEntity");
    w.pair(8, "0");
    w.pair(100, "AcDbBlockEnd");
}

impl W {
    /// A table that was moved and nothing else.
    fn only_moved(&self, e: &Entity) -> bool {
        let Some(old) = self.preserved.as_ref().and_then(|p| p.tables_read.get(&e.source)) else { return false };
        let mut back = e.clone();
        (back.id, back.touched) = (old.id, old.touched);
        if let (EntityKind::Insert(i), EntityKind::Insert(o)) = (&mut back.kind, &old.kind) {
            i.insert = o.insert;
        }
        back == *old
    }
}

fn entity_head(w: &mut W, kind: &str, e: &Entity, owner: u64) -> u64 {
    let h = w.next_handle();
    w.pair(0, kind);
    w.h(5, h);
    // An object of a layout in groups: the first record written for it.
    let layout_member = w.pending_member.take();
    // The objects of the blocks are named by their places, not by their ids.
    let in_block = w.block_member.is_some();
    // An object of the model named by a field.
    if !w.paper && w.block_member.is_none() && w.field_ids.contains(&e.id) {
        w.member_handles.insert(e.id, h);
    }
    if let Some(at) = w.block_member.take() {
        w.block_member_handles.insert(at, h);
    }
    let field = text_field(e);
    // Attributes with fields: written anew with their dictionaries.
    let attribute_fields = matches!(&e.kind, EntityKind::Insert(i) if i.attributes.iter().any(|a| a.text.field.is_some()));
    if e.source != 0 {
        let first = *w.sources.entry(e.source).or_insert(h) == h;
        // In a group or tied to objects: what names them is written anew.
        if first && (!e.touched || w.only_moved(e)) && (in_block || !w.group_of.contains_key(&e.id) && !w.dim_dicts.contains_key(&e.id)) && layout_member.is_none() && field.is_none() && !attribute_fields {
            w.untouched.insert(h);
        }
    }
    if let Some(dict) = if in_block { None } else { w.dim_dicts.remove(&e.id) } {
        w.member_handles.insert(e.id, h);
        w.pair(102, "{ACAD_XDICTIONARY");
        w.h(360, dict);
        w.pair(102, "}");
    }
    // A text with fields: they are in its extension dictionary.
    if let Some(code) = field {
        let dict = w.next_handle();
        w.pair(102, "{ACAD_XDICTIONARY");
        w.h(360, dict);
        w.pair(102, "}");
        w.fields_out.push((dict, h, code.to_string()));
    }
    // The first record of the entity is the member (attributes and texts follow).
    let mut reacting = vec![];
    if let Some(groups) = if in_block { None } else { w.group_of.remove(&e.id) } {
        w.member_handles.insert(e.id, h);
        reacting.extend(groups);
    }
    if let Some((at, groups)) = layout_member {
        w.layout_member_handles.insert(at, h);
        reacting.extend(groups);
    }
    if !reacting.is_empty() {
        w.pair(102, "{ACAD_REACTORS");
        for g in reacting {
            w.h(330, g);
        }
        w.pair(102, "}");
    }
    w.h(330, owner);
    w.pair(100, "AcDbEntity");
    if w.paper {
        w.pair(67, 1);
    }
    w.s(8, &e.layer);
    if !e.linetype.eq_ignore_ascii_case("ByLayer") {
        w.s(6, &e.linetype);
    }
    match e.color {
        Color::ByLayer => {}
        Color::ByBlock => w.pair(62, 0),
        Color::Aci(a) => w.pair(62, a),
        Color::True(rgb) => {
            w.pair(62, draftwork_core::color::rgb_to_nearest_aci(rgb));
            w.pair(420, rgb.to_u32());
        }
    }
    if e.lineweight != LineWeight::ByLayer {
        w.pair(370, e.lineweight.to_dxf());
    }
    if e.invisible {
        w.pair(60, 1);
    }
    if (e.linetype_scale - 1.0).abs() > 1e-12 {
        w.f(48, e.linetype_scale);
    }
    h
}

fn h_code(a: HAlign) -> i32 {
    match a {
        HAlign::Left => 0,
        HAlign::Center => 1,
        HAlign::Right => 2,
        HAlign::Aligned => 3,
        HAlign::Middle => 4,
        HAlign::Fit => 5,
    }
}

fn v_code(a: VAlign) -> i32 {
    match a {
        VAlign::Baseline => 0,
        VAlign::Bottom => 1,
        VAlign::Middle => 2,
        VAlign::Top => 3,
    }
}

fn text_body(w: &mut W, t: &Text) {
    w.pt(10, t.insert);
    w.f(40, t.height);
    w.s(1, &t.value);
    w.f(50, rad_to_deg(t.rotation));
    w.f(41, t.width_factor);
    w.f(51, rad_to_deg(t.oblique));
    w.s(7, &t.style);
    w.pair(72, h_code(t.h_align));
    if t.h_align != HAlign::Left || t.v_align != VAlign::Baseline {
        w.pt(11, t.align_point.unwrap_or(t.insert));
    }
}

fn write_entity(w: &mut W, e: &Entity, owner: u64) {
    w.z = if crate::reader::keeps_elevation(&e.kind) { e.elevation } else { 0.0 };
    w.z11 = matches!(&e.kind, EntityKind::Line(_) | EntityKind::Text(_) | EntityKind::AttDef(_) | EntityKind::Insert(_));
    write_entity_at(w, e, owner);
    w.z = 0.0;
    w.z11 = false;
}

fn write_entity_at(w: &mut W, e: &Entity, owner: u64) {
    match &e.kind {
        EntityKind::Line(l) => {
            entity_head(w, "LINE", e, owner);
            w.pair(100, "AcDbLine");
            w.pt(10, l.start);
            w.pt(11, l.end);
        }
        EntityKind::Circle(c) => {
            entity_head(w, "CIRCLE", e, owner);
            w.pair(100, "AcDbCircle");
            w.pt(10, c.center);
            w.f(40, c.radius);
        }
        EntityKind::Arc(a) => {
            entity_head(w, "ARC", e, owner);
            w.pair(100, "AcDbCircle");
            w.pt(10, a.center);
            w.f(40, a.radius);
            w.pair(100, "AcDbArc");
            w.f(50, rad_to_deg(a.start_angle));
            w.f(51, rad_to_deg(a.end_angle));
        }
        EntityKind::Ellipse(el) => {
            entity_head(w, "ELLIPSE", e, owner);
            w.pair(100, "AcDbEllipse");
            w.pt(10, el.center);
            w.pt(11, el.major_axis);
            w.f(40, el.ratio);
            let (s, en) = if el.is_full() {
                (0.0, std::f64::consts::TAU)
            } else {
                (el.start_param, el.start_param + ccw_sweep(el.start_param, el.end_param))
            };
            w.f(41, s);
            w.f(42, en);
        }
        EntityKind::Polyline(pl) if pl.frame().is_some() => write_fitted_polyline(w, e, pl, owner),
        EntityKind::Polyline(pl) => {
            let h = entity_head(w, "LWPOLYLINE", e, owner);
            w.pair(100, "AcDbPolyline");
            w.pair(90, pl.vertices.len());
            w.pair(70, if pl.closed { 1 } else { 0 } | if e.plinegen { 128 } else { 0 });
            let first = pl.vertices.first().map(|v| v.start_width).unwrap_or(0.0);
            let constant = pl.vertices.iter().all(|v| v.start_width == first && v.end_width == first);
            if constant {
                w.f(43, first);
            }
            if e.elevation != 0.0 {
                w.f(38, e.elevation);
            }
            if let Some(apart) = &mut w.vertices {
                apart.insert(h, pl.vertices.clone());
                return;
            }
            for v in &pl.vertices {
                w.f(10, v.pos.x);
                w.f(20, v.pos.y);
                if !constant {
                    w.f(40, v.start_width);
                    w.f(41, v.end_width);
                }
                if v.bulge != 0.0 {
                    w.f(42, v.bulge);
                }
            }
        }
        EntityKind::Point(p) => {
            entity_head(w, "POINT", e, owner);
            w.pair(100, "AcDbPoint");
            w.pt(10, p.pos);
        }
        EntityKind::Text(t) => {
            entity_head(w, "TEXT", e, owner);
            w.pair(100, "AcDbText");
            text_body(w, t);
            w.pair(100, "AcDbText");
            w.pair(73, v_code(t.v_align));
        }
        EntityKind::AttDef(a) => {
            entity_head(w, "ATTDEF", e, owner);
            w.pair(100, "AcDbText");
            // Code 1 is the default value; the tag goes in code 2.
            text_body(w, &Text { value: a.default.clone(), ..a.text.clone() });
            w.pair(100, "AcDbAttributeDefinition");
            w.s(3, &a.prompt);
            w.s(2, &a.tag);
            w.pair(70, a.flags());
            w.pair(74, v_code(a.text.v_align));
        }
        EntityKind::MText(m) => {
            entity_head(w, "MTEXT", e, owner);
            w.pair(100, "AcDbMText");
            w.pt(10, m.insert);
            w.f(40, m.height);
            w.f(41, m.width);
            w.pair(71, m.attachment);
            w.pair(72, m.direction);
            // Long text: 250-character chunks with code 3, the last one with code 1.
            let enc = encode_text(&m.value);
            let chars: Vec<char> = enc.chars().collect();
            let chunks: Vec<String> = chars.chunks(250).map(|c| c.iter().collect()).collect();
            if chunks.is_empty() {
                w.pair(1, "");
            }
            for (i, c) in chunks.iter().enumerate() {
                w.pair(if i + 1 == chunks.len() { 1 } else { 3 }, c);
            }
            w.s(7, &m.style);
            w.pt(11, Point2::from_angle(m.rotation));
            w.pair(73, m.spacing_style);
            w.f(44, m.line_spacing);
            if let Some(bg) = &m.background {
                w.pair(90, if bg.color.is_some() { 1 } else { 3 });
                match bg.color {
                    Some(Color::Aci(a)) => w.pair(63, a),
                    Some(Color::True(rgb)) => {
                        w.pair(63, draftwork_core::color::rgb_to_nearest_aci(rgb));
                        w.pair(421, rgb.to_u32());
                    }
                    _ => w.pair(63, 256),
                }
                w.f(45, bg.scale);
                w.pair(441, 0);
            }
        }
        EntityKind::Leader(l) => write_leader(w, e, l, owner),
        EntityKind::Image(im) => write_image(w, e, im, owner),
        EntityKind::MLine(ml) => write_mline(w, e, ml, owner),
        EntityKind::Tolerance(t) => {
            entity_head(w, "TOLERANCE", e, owner);
            w.pair(100, "AcDbFcf");
            w.s(3, &t.style);
            w.pt(10, t.insert);
            // DXF caret notation for the control characters (line breaks).
            let text: String = t.text.chars().flat_map(|c| match c {
                '^' => vec!['^', ' '],
                c if (c as u32) < 32 => vec!['^', (c as u8 + b'@') as char],
                c => vec![c],
            }).collect();
            w.s(1, &text);
            w.f(11, t.direction.x);
            w.f(21, t.direction.y);
            w.f(31, 0.0);
        }
        EntityKind::Table(t) => write_table(w, e, t, owner),
        EntityKind::Spline(s) => write_spline(w, e, s, owner),
        EntityKind::Insert(Insert { mleader: Some(m), .. }) => write_mleader(w, e, m, owner),
        EntityKind::Insert(ins) => {
            let h = entity_head(w, "INSERT", e, owner);
            w.pair(100, "AcDbBlockReference");
            if !ins.attributes.is_empty() {
                w.pair(66, 1);
            }
            w.s(2, &ins.block);
            w.pt(10, ins.insert);
            w.f(41, ins.scale.x);
            w.f(42, ins.scale.y);
            w.f(43, 1.0);
            w.f(50, rad_to_deg(ins.rotation));
            if ins.columns > 1 || ins.rows > 1 {
                w.pair(70, ins.columns);
                w.pair(71, ins.rows);
                w.f(44, ins.column_spacing);
                w.f(45, ins.row_spacing);
            }
            if !ins.attributes.is_empty() {
                for a in &ins.attributes {
                    let mut ae = match &a.props {
                        Some(p) => p.entity(EntityKind::Text(a.text.clone())),
                        None => Entity::new(EntityKind::Text(a.text.clone())).with_props_of(e),
                    };
                    // A copy of the insert is not that of the file, nor are its attributes.
                    ae.source = if e.source != 0 { a.source } else { 0 };
                    ae.invisible = a.hidden;
                    entity_head(w, "ATTRIB", &ae, h);
                    w.pair(100, "AcDbText");
                    text_body(w, &a.text);
                    w.pair(100, "AcDbAttribute");
                    w.s(2, &a.tag);
                    w.pair(70, if a.invisible { 1 } else { 0 });
                    w.pair(74, v_code(a.text.v_align));
                }
                let se = Entity::new(EntityKind::Point(PointEnt { pos: Point2::ZERO })).with_props_of(e);
                entity_head(w, "SEQEND", &se, h);
            }
        }
        EntityKind::Hatch(hh) => {
            if hh.pattern == draftwork_core::render::WIPEOUT_PATTERN {
                write_wipeout(w, e, hh, owner)
            } else {
                write_hatch(w, e, hh, owner)
            }
        }
        EntityKind::Solid(s) => {
            entity_head(w, "SOLID", e, owner);
            w.pair(100, "AcDbTrace");
            w.pt(10, s.points[0]);
            w.pt(11, s.points[1]);
            w.pt(12, s.points[2]);
            w.pt(13, s.points[3]);
        }
        EntityKind::Dimension(d) => {
            let block = d.block.clone();
            let kind = match d.dim_type {
                DimensionType::ArcLength => "ARC_DIMENSION",
                DimensionType::JoggedRadius => "LARGE_RADIAL_DIMENSION",
                _ => "DIMENSION",
            };
            entity_head(w, kind, e, owner);
            w.pair(100, "AcDbDimension");
            w.s(2, &block);
            w.pt(10, d.definition_point);
            w.pt(11, d.text_mid_point);
            let t = match d.dim_type {
                DimensionType::Linear => 0,
                DimensionType::Aligned => 1,
                DimensionType::Angular => 2,
                DimensionType::Diameter => 3,
                DimensionType::Radius => 4,
                DimensionType::Angular3Point | DimensionType::ArcLength => 5,
                DimensionType::Ordinate => 6,
                DimensionType::JoggedRadius => 9,
            };
            let ordinate_x = d.dim_type == DimensionType::Ordinate && d.ordinate_x;
            w.pair(70, t | 32 | if ordinate_x { 64 } else { 0 } | if d.text_moved { 128 } else { 0 });
            w.s(1, &d.text);
            w.s(3, &d.style);
            w.f(42, d.measurement);
            if d.text_rotation != 0.0 {
                w.f(53, rad_to_deg(d.text_rotation));
            }
            match d.dim_type {
                DimensionType::Linear | DimensionType::Aligned => {
                    w.pair(100, "AcDbAlignedDimension");
                    w.pt(13, d.def_point2);
                    w.pt(14, d.def_point3);
                    if d.oblique != 0.0 {
                        w.f(52, rad_to_deg(d.oblique));
                    }
                    if d.dim_type == DimensionType::Linear {
                        w.f(50, rad_to_deg(d.rotation));
                        w.pair(100, "AcDbRotatedDimension");
                    }
                }
                DimensionType::Radius => {
                    w.pair(100, "AcDbRadialDimension");
                    w.pt(15, d.def_point2);
                    w.f(40, 0.0);
                }
                DimensionType::Diameter => {
                    w.pair(100, "AcDbDiametricDimension");
                    w.pt(15, d.def_point2);
                    w.f(40, 0.0);
                }
                DimensionType::Angular3Point => {
                    w.pair(100, "AcDb3PointAngularDimension");
                    w.pt(13, d.def_point2);
                    w.pt(14, d.def_point3);
                    w.pt(15, d.def_point4);
                }
                DimensionType::Angular => {
                    w.pair(100, "AcDb2LineAngularDimension");
                    w.pt(13, d.def_point2);
                    w.pt(14, d.def_point3);
                    w.pt(15, d.def_point4);
                    w.pt(16, d.def_point5);
                }
                DimensionType::Ordinate => {
                    w.pair(100, "AcDbOrdinateDimension");
                    w.pt(13, d.def_point2);
                    w.pt(14, d.def_point3);
                }
                DimensionType::ArcLength => {
                    let c = d.def_point4;
                    let (p1, p2) = if w.clockwise.contains(&e.id) { (d.def_point3, d.def_point2) } else { (d.def_point2, d.def_point3) };
                    w.pair(100, "AcDbArcDimension");
                    w.pt(13, p1);
                    w.pt(14, p2);
                    w.pt(15, c);
                    w.pair(70, d.arc_partial as i32);
                    w.f(40, draftwork_geom::normalize_angle((p1 - c).angle()));
                    w.f(41, draftwork_geom::normalize_angle((p2 - c).angle()));
                    w.pair(71, d.arc_leader as i32);
                    w.pt(16, p1);
                    w.pt(17, p2);
                }
                DimensionType::JoggedRadius => {
                    w.pair(100, "AcDbRadialDimensionLarge");
                    w.pt(13, d.def_point3);
                    w.pt(14, d.def_point4);
                    w.pt(15, d.def_point2);
                    w.pt(16, Point2::ZERO);
                    w.f(40, 0.0);
                }
            }
            // Dimension style overrides, as AutoCAD writes them (ACAD xdata, DSTYLE list).
            if !d.overrides.is_empty() {
                w.pair(1001, "ACAD");
                w.pair(1000, "DSTYLE");
                w.pair(1002, "{");
                use draftwork_core::entity::DimValue;
                let o = &d.overrides;
                let mut list: Vec<(i16, DimValue)> = o.other.clone();
                for (code, v) in [(40, o.scale), (41, o.arrow_size), (140, o.text_height)] {
                    if let Some(v) = v {
                        list.push((code, DimValue::Real(v)));
                    }
                }
                if let Some(v) = o.text_just {
                    list.push((280, DimValue::Int(v as i64)));
                }
                // In the order of their codes, as AutoCAD writes them.
                list.sort_by_key(|x| x.0);
                for (code, v) in list {
                    let by_name = match code {
                        340 => Some(&w.style_handles),
                        341..=344 => Some(&w.block_handles),
                        345..=347 => Some(&w.ltype_handles),
                        _ => None,
                    };
                    match (v, by_name) {
                        (DimValue::Text(n), Some(map)) => {
                            // What it names is gone: the style value.
                            if let Some(h) = map.get(&n.to_uppercase()).copied() {
                                w.pair(1070, code);
                                w.h(1005, h);
                            }
                        }
                        (DimValue::Int(v), _) => {
                            w.pair(1070, code);
                            w.pair(1070, v);
                        }
                        (DimValue::Real(v), _) => {
                            w.pair(1070, code);
                            w.f(1040, v);
                        }
                        (DimValue::Text(t), None) => {
                            w.pair(1070, code);
                            w.s(1000, &t);
                        }
                        (DimValue::Handle(_), _) => {}
                    }
                }
                w.pair(1002, "}");
            }
        }
        EntityKind::Viewport(v) => {
            // A clipped viewport: its boundary is a closed polyline it refers to.
            let clip = v.clip.as_ref().filter(|c| c.len() >= 3).map(|c| {
                let h = entity_head(w, "LWPOLYLINE", e, owner);
                w.pair(100, "AcDbPolyline");
                w.pair(90, c.len());
                w.pair(70, 1);
                w.f(43, 0.0);
                for p in c {
                    w.f(10, p.x);
                    w.f(20, p.y);
                }
                h
            });
            entity_head(w, "VIEWPORT", e, owner);
            w.pair(100, "AcDbViewport");
            w.pt(10, v.center);
            w.f(40, v.width);
            w.f(41, v.height);
            w.pair(68, 1);
            w.pair(69, v.id.max(1));
            w.f(12, v.view_center.x);
            w.f(22, v.view_center.y);
            w.f(13, 0.0);
            w.f(23, 0.0);
            w.f(14, 10.0);
            w.f(24, 10.0);
            w.f(15, 10.0);
            w.f(25, 10.0);
            w.f(16, 0.0);
            w.f(26, 0.0);
            w.f(36, 1.0);
            w.f(17, 0.0);
            w.f(27, 0.0);
            w.f(37, 0.0);
            w.f(42, 50.0);
            w.f(43, 0.0);
            w.f(44, 0.0);
            w.f(45, v.view_height);
            w.f(50, 0.0);
            w.f(51, 0.0);
            w.pair(72, 1000);
            for l in &v.frozen_layers {
                if let Some(h) = w.layer_handles.get(&l.to_uppercase()).copied() {
                    w.h(331, h);
                }
            }
            w.pair(90, 32864 | if clip.is_some() { 0x10000 } else { 0 });
            if let Some(h) = clip {
                w.h(340, h);
            }
            w.pair(1, "");
            w.pair(281, 0);
            w.pair(71, 1);
            w.pair(74, 0);
            w.pt(110, Point2::ZERO);
            w.pt(111, Point2::new(1.0, 0.0));
            w.pt(112, Point2::new(0.0, 1.0));
            w.pair(79, 0);
            w.f(146, 0.0);
        }
        EntityKind::XLine(x) => {
            let (kind, sub) = if x.ray { ("RAY", "AcDbRay") } else { ("XLINE", "AcDbXline") };
            entity_head(w, kind, e, owner);
            w.pair(100, sub);
            w.pt(10, x.base);
            w.pt(11, x.direction);
        }
    }
}

fn write_spline(w: &mut W, e: &Entity, s: &Spline, owner: u64) {
    // Splines with fit points only are written as NURBS on the points themselves.
    let (ctrl, knots, degree) = if s.control_points.len() > s.degree && !s.knots.is_empty() {
        (s.control_points.clone(), s.knots.clone(), s.degree)
    } else {
        let pts = if s.fit_points.len() >= 2 { s.fit_points.clone() } else { s.control_points.clone() };
        let deg = s.degree.min(pts.len().saturating_sub(1)).max(1);
        let k = draftwork_geom::spline::clamped_uniform_knots(pts.len(), deg);
        (pts, k, deg)
    };
    let rational = s.weights.len() == ctrl.len() && s.weights.iter().any(|w| (*w - 1.0).abs() > 1e-12);
    entity_head(w, "SPLINE", e, owner);
    w.pair(100, "AcDbSpline");
    w.f(210, 0.0);
    w.f(220, 0.0);
    w.f(230, 1.0);
    w.pair(70, 8 | (s.closed as i32) | if rational { 4 } else { 0 });
    w.pair(71, degree);
    w.pair(72, knots.len());
    w.pair(73, ctrl.len());
    w.pair(74, 0);
    w.f(42, 1e-10);
    w.f(43, 1e-10);
    w.f(44, 1e-10);
    for k in &knots {
        w.f(40, *k);
    }
    if rational {
        for wt in &s.weights {
            w.f(41, *wt);
        }
    }
    for p in &ctrl {
        w.pt(10, *p);
    }
}

/// Lines and texts of a table (layer 0, color ByBlock: they take the INSERT props).
fn table_graphics(t: &Table) -> Vec<Entity> {
    let mut v: Vec<Entity> = t.grid_lines().into_iter().map(|[a, b]| Entity::new(Line::new(a, b)).with_color(Color::ByBlock)).collect();
    for (c, s) in t.cell_texts() {
        let mut tx = Text::new(c, t.text_height, &s);
        tx.rotation = t.rotation;
        tx.h_align = HAlign::Middle;
        tx.align_point = Some(c);
        v.push(Entity::new(tx).with_color(Color::ByBlock));
    }
    v
}

/// Table: INSERT of its block with the table data in DRAFTWORK xdata.
fn write_table(w: &mut W, e: &Entity, t: &Table, owner: u64) {
    let Some(name) = w.tables.iter().find(|(x, _)| x == t).map(|(_, n)| n.clone()) else { return };
    entity_head(w, "INSERT", e, owner);
    w.pair(100, "AcDbBlockReference");
    w.s(2, &name);
    w.pt(10, Point2::ZERO);
    w.pair(1001, "DRAFTWORK");
    w.pair(1000, "TABLE");
    w.pair(1070, t.rows());
    w.pair(1070, t.cols());
    w.pair(1070, if t.title { 1 } else { 0 });
    w.pt(1010, t.insert);
    w.f(1040, t.rotation);
    w.f(1040, t.text_height);
    for v in t.row_heights.iter().chain(t.col_widths.iter()) {
        w.f(1040, *v);
    }
    for c in &t.cells {
        // Xdata strings are limited to 255 characters.
        let enc: String = encode_text(c).chars().take(250).collect();
        w.pair(1000, enc);
    }
}

/// LEADER followed by its MTEXT annotation (linked by handle, as AutoCAD writes them
/// in R2000); the arrow size is stored as a DSTYLE override.
fn write_leader(w: &mut W, e: &Entity, l: &Leader, owner: u64) {
    if l.vertices.len() < 2 {
        return;
    }
    // The MTEXT is written right after the LEADER: its handle is the next one.
    let mtext_handle = w.handle + 2;
    entity_head(w, "LEADER", e, owner);
    w.pair(100, "AcDbLeader");
    w.s(3, if l.style.is_empty() { "Standard" } else { &l.style });
    w.pair(71, if l.arrow { 1 } else { 0 });
    w.pair(72, l.spline as i32);
    w.pair(73, if l.text.is_some() { 0 } else { 3 });
    w.pair(74, 0);
    w.pair(75, 0);
    w.f(40, l.text.as_ref().map_or(0.0, |m| m.height));
    w.f(41, l.text.as_ref().map_or(0.0, |m| m.width));
    w.pair(76, l.vertices.len());
    for p in &l.vertices {
        w.pt(10, *p);
    }
    if l.text.is_some() {
        w.h(340, mtext_handle);
    }
    w.pair(1001, "ACAD");
    w.pair(1000, "DSTYLE");
    w.pair(1002, "{");
    w.pair(1070, 40);
    w.f(1040, 1.0);
    w.pair(1070, 41);
    w.f(1040, l.arrow_size);
    w.pair(1002, "}");
    if let Some(m) = &l.text {
        let te = match &l.text_props {
            Some(p) => p.entity(EntityKind::MText(m.clone())),
            None => Entity { kind: EntityKind::MText(m.clone()), ..e.clone() },
        };
        write_entity(w, &te, owner);
    }
}

/// WIPEOUT mask (stored as a `_WIPEOUT` hatch): AutoCAD writes it as a raster image
/// with a square image space whose clip polygon is given in -0.5..0.5 coordinates.
/// A fitted or splined polyline with its frame, as AutoCAD keeps them: a POLYLINE
/// (curve-fit or spline-fit) whose vertices are those of the curve, with those added
/// by the fitting marked (flag 1), or the control points (flag 16) and those of the
/// spline (flag 8).
fn write_fitted_polyline(w: &mut W, e: &Entity, pl: &Polyline, owner: u64) {
    let Some(frame) = pl.frame() else { return };
    let h = entity_head(w, "POLYLINE", e, owner);
    w.pair(100, "AcDb2dPolyline");
    w.pair(66, 1);
    w.f(10, 0.0);
    w.f(20, 0.0);
    w.f(30, e.elevation);
    let kind = if frame.spline { 4 } else { 2 };
    w.pair(70, i32::from(pl.closed) | kind | if e.plinegen { 128 } else { 0 });
    if frame.spline {
        // Cubic B-spline.
        w.pair(75, 6);
    }
    let props = Entity::new(EntityKind::Point(PointEnt { pos: Point2::ZERO })).with_props_of(e);
    let vertex = |w: &mut W, v: &PolyVertex, flags: i32| {
        entity_head(w, "VERTEX", &props, h);
        w.pair(100, "AcDbVertex");
        w.pair(100, "AcDb2dVertex");
        w.f(10, v.pos.x);
        w.f(20, v.pos.y);
        w.f(30, 0.0);
        if v.start_width != 0.0 || v.end_width != 0.0 {
            w.f(40, v.start_width);
            w.f(41, v.end_width);
        }
        if v.bulge != 0.0 {
            w.f(42, v.bulge);
        }
        w.pair(70, flags);
    };
    if frame.spline {
        // As AutoCAD: the first control point, the spline, the other control points.
        frame.vertices.iter().take(1).for_each(|v| vertex(w, v, 16));
        pl.vertices.iter().for_each(|v| vertex(w, v, 8));
        frame.vertices.iter().skip(1).for_each(|v| vertex(w, v, 16));
    } else {
        // The vertices of the frame are, in order, among those of the curve.
        let mut next = frame.vertices.iter().peekable();
        for v in &pl.vertices {
            let own = next.peek().is_some_and(|f| f.pos.approx_eq(v.pos, 1e-9));
            if own {
                next.next();
            }
            vertex(w, v, if own { 0 } else { 1 });
        }
    }
    entity_head(w, "SEQEND", &props, h);
}

fn write_wipeout(w: &mut W, e: &Entity, h: &Hatch, owner: u64) {
    let Some(lp) = h.loops.first().filter(|l| l.vertices.len() >= 3) else { return };
    let mut pts: Vec<Point2> = lp.vertices.iter().map(|v| v.pos).collect();
    if pts.len() > 3 && pts[0].approx_eq(pts[pts.len() - 1], 1e-9) {
        pts.pop();
    }
    let bb = draftwork_geom::BBox::from_points(pts.iter().copied());
    let side = bb.width().max(bb.height());
    if side <= 0.0 {
        return;
    }
    entity_head(w, "WIPEOUT", e, owner);
    w.pair(100, "AcDbWipeout");
    w.pair(90, 0);
    w.pt(10, bb.min);
    w.f(11, side);
    w.f(21, 0.0);
    w.f(31, 0.0);
    w.f(12, 0.0);
    w.f(22, side);
    w.f(32, 0.0);
    w.f(13, 1.0);
    w.f(23, 1.0);
    w.h(340, 0);
    w.pair(70, 7);
    w.pair(280, 1);
    w.pair(281, 50);
    w.pair(282, 50);
    w.pair(283, 0);
    w.h(360, 0);
    w.pair(71, 2);
    w.pair(91, pts.len() + 1);
    for p in pts.iter().chain(std::iter::once(&pts[0])) {
        w.f(14, (p.x - bb.min.x) / side - 0.5);
        w.f(24, 0.5 - (p.y - bb.min.y) / side);
    }
}

/// Handle of a multiline style (written with the objects).
fn mline_style_handle(w: &mut W, st: &MLineStyle) -> u64 {
    if w.mline_styles.is_empty() {
        let h = w.next_handle();
        w.mline_styles.push((MLineStyle::standard(), h));
    }
    if let Some((_, h)) = w.mline_styles.iter().find(|(s, _)| s.name.eq_ignore_ascii_case(&st.name)) {
        return *h;
    }
    let h = w.next_handle();
    w.mline_styles.push((st.clone(), h));
    h
}

/// MLINE entity (its style is written with the objects).
fn write_mline(w: &mut W, e: &Entity, ml: &MLine, owner: u64) {
    entity_head(w, "MLINE", e, owner);
    let style = mline_style_handle(w, &ml.style);
    w.pair(100, "AcDbMline");
    w.s(2, &ml.style.name);
    w.h(340, style);
    w.f(40, ml.scale);
    w.pair(70, ml.justification);
    w.pair(71, 1 | if ml.closed { 2 } else { 0 } | if ml.suppress_start { 4 } else { 0 } | if ml.suppress_end { 8 } else { 0 });
    w.pair(72, ml.vertices.len());
    let count = ml.vertices.first().map_or(0, |v| v.params.len());
    w.pair(73, count);
    w.pt(10, ml.vertices.first().map_or(Point2::ZERO, |v| v.pos));
    w.f(210, 0.0);
    w.f(220, 0.0);
    w.f(230, 1.0);
    for v in &ml.vertices {
        w.pt(11, v.pos);
        for (code, d) in [(12, v.dir), (13, v.miter)] {
            w.f(code, d.x);
            w.f(code + 10, d.y);
            w.f(code + 20, 0.0);
        }
        for e in 0..count {
            let p = v.params.get(e).map_or(&[][..], |p| p.as_slice());
            w.pair(74, p.len());
            for x in p {
                w.f(41, *x);
            }
            let f = v.fills.get(e).map_or(&[][..], |p| p.as_slice());
            w.pair(75, f.len());
            for x in f {
                w.f(42, *x);
            }
        }
    }
}

/// The handle a multileader (or its style) writes for a name.
fn mleader_handle(w: &W, kind: draftwork_core::mleader::Refers, name: &str) -> u64 {
    use draftwork_core::mleader::Refers;
    let n = name.to_uppercase();
    match kind {
        Refers::TextStyle => w.style_handles.get(&n).or_else(|| w.style_handles.get("STANDARD")).copied().unwrap_or(0),
        Refers::Linetype => w.ltype_handles.get(&n).or_else(|| w.ltype_handles.get("BYLAYER")).copied().unwrap_or(0),
        Refers::Block => w.block_handles.get(&n).copied().unwrap_or(0),
        Refers::MLeaderStyle => {
            let find = |n: &str| w.mleader_styles.iter().find(|s| s.0.name.eq_ignore_ascii_case(n)).map(|s| s.1);
            find(name).or_else(|| find("Standard")).unwrap_or(0)
        }
    }
}

fn write_mleader(w: &mut W, e: &Entity, m: &draftwork_core::mleader::MLeaderData, owner: u64) {
    use draftwork_core::mleader::Part;
    entity_head(w, "MULTILEADER", e, owner);
    w.pair(100, "AcDbMLeader");
    let mut part = Part::Entity;
    for (code, value) in m.placed() {
        part = part.next(code, &value);
        match part.refers(code) {
            Some(kind) => {
                let h = mleader_handle(w, kind, &value);
                w.h(code, h);
            }
            None => w.s(code, &value),
        }
    }
}

fn write_mleader_styles(w: &mut W, dict: u64) {
    let styles = std::mem::take(&mut w.mleader_styles);
    w.pair(0, "DICTIONARY");
    w.h(5, dict);
    reactors(w, hd::ROOT_DICT);
    w.h(330, hd::ROOT_DICT);
    w.pair(100, "AcDbDictionary");
    w.pair(281, 1);
    for (s, h) in &styles {
        w.s(3, &s.name);
        w.h(350, *h);
    }
    for (s, h) in &styles {
        w.pair(0, "MLEADERSTYLE");
        w.h(5, *h);
        reactors(w, dict);
        w.h(330, dict);
        w.pair(100, "AcDbMLeaderStyle");
        for (code, value) in &s.groups {
            match draftwork_core::mleader::style_refers(*code) {
                Some(kind) => {
                    let id = mleader_handle(w, kind, value);
                    w.h(*code, id);
                }
                None => w.s(*code, value),
            }
        }
    }
}

/// The multiline style dictionary (STANDARD always) and the styles used.
fn write_mline_styles(w: &mut W, dict: u64) {
    if w.mline_styles.is_empty() {
        let h = w.next_handle();
        w.mline_styles.push((MLineStyle::standard(), h));
    }
    let styles = std::mem::take(&mut w.mline_styles);
    w.pair(0, "DICTIONARY");
    w.h(5, dict);
    reactors(w, hd::ROOT_DICT);
    w.h(330, hd::ROOT_DICT);
    w.pair(100, "AcDbDictionary");
    w.pair(281, 1);
    for (s, h) in &styles {
        w.s(3, &s.name);
        w.h(350, *h);
    }
    let color = |w: &mut W, c: &Color| match c {
        Color::ByLayer => w.pair(62, 256),
        Color::ByBlock => w.pair(62, 0),
        Color::Aci(a) => w.pair(62, a),
        Color::True(rgb) => w.pair(62, draftwork_core::color::rgb_to_nearest_aci(*rgb)),
    };
    for (s, h) in &styles {
        w.pair(0, "MLINESTYLE");
        w.h(5, *h);
        reactors(w, dict);
        w.h(330, dict);
        w.pair(100, "AcDbMlineStyle");
        w.s(2, &s.name);
        w.pair(70, s.flags);
        w.s(3, &s.description);
        color(w, &s.fill);
        w.f(51, s.start_angle.to_degrees());
        w.f(52, s.end_angle.to_degrees());
        w.pair(71, s.elements.len());
        for el in &s.elements {
            w.f(49, el.offset);
            color(w, &el.color);
            w.s(6, &el.linetype);
        }
    }
}

/// IMAGE entity; its IMAGEDEF (shared by the images of the same file) and its
/// reactor are written with the objects.
fn write_image(w: &mut W, e: &Entity, im: &Image, owner: u64) {
    let h = entity_head(w, "IMAGE", e, owner);
    let reactor = w.next_handle();
    let def = match w.image_defs.iter().position(|d| d.path == im.path) {
        Some(i) => i,
        None => {
            let handle = w.next_handle();
            w.image_defs.push(ImageDefOut { path: im.path.clone(), width: im.width, height: im.height, handle, reactors: vec![] });
            w.image_defs.len() - 1
        }
    };
    w.image_defs[def].reactors.push(reactor);
    let def = w.image_defs[def].handle;
    w.image_reactors.push((reactor, h));
    w.pair(100, "AcDbRasterImage");
    w.pair(90, 0);
    w.pt(10, im.insert);
    for (code, v) in [(11, im.u), (12, im.v)] {
        w.f(code, v.x);
        w.f(code + 10, v.y);
        w.f(code + 20, 0.0);
    }
    w.f(13, im.width);
    w.f(23, im.height);
    w.h(340, def);
    w.pair(70, im.display);
    w.pair(280, im.clipping as i32);
    w.pair(281, im.brightness);
    w.pair(282, im.contrast);
    w.pair(283, im.fade);
    w.h(360, reactor);
    let whole = [Point2::new(-0.5, -0.5), Point2::new(im.width - 0.5, im.height - 0.5)];
    if im.clip.len() >= 3 {
        w.pair(71, 2);
        w.pair(91, im.clip.len() + 1);
        for p in im.clip.iter().chain(std::iter::once(&im.clip[0])) {
            w.f(14, p.x);
            w.f(24, p.y);
        }
    } else {
        w.pair(71, 1);
        w.pair(91, 2);
        for p in whole {
            w.f(14, p.x);
            w.f(24, p.y);
        }
    }
}

/// The image dictionary, the image definitions and the reactors of the images.
fn write_image_objects(w: &mut W, dict: u64) {
    w.pair(0, "DICTIONARY");
    w.h(5, dict);
    reactors(w, hd::ROOT_DICT);
    w.h(330, hd::ROOT_DICT);
    w.pair(100, "AcDbDictionary");
    w.pair(281, 1);
    let defs = std::mem::take(&mut w.image_defs);
    let mut names: Vec<String> = vec![];
    for d in &defs {
        // Entry name: the file name without extension, made unique.
        let stem = d.path.rsplit(['\\', '/']).next().unwrap_or(&d.path);
        let stem = stem.rsplit_once('.').map_or(stem, |(a, _)| a);
        let base = if stem.is_empty() { "image".to_string() } else { stem.to_string() };
        let mut name = base.clone();
        let mut n = 1;
        while names.iter().any(|x| x.eq_ignore_ascii_case(&name)) {
            n += 1;
            name = format!("{base}{n}");
        }
        w.s(3, &name);
        w.h(350, d.handle);
        names.push(name);
    }
    for d in &defs {
        w.pair(0, "IMAGEDEF");
        w.h(5, d.handle);
        w.pair(102, "{ACAD_REACTORS");
        w.h(330, dict);
        for r in &d.reactors {
            w.h(330, *r);
        }
        w.pair(102, "}");
        w.h(330, dict);
        w.pair(100, "AcDbRasterImageDef");
        w.pair(90, 0);
        w.s(1, &d.path);
        w.f(10, d.width);
        w.f(20, d.height);
        w.f(11, 1.0);
        w.f(21, 1.0);
        w.pair(280, 1);
        w.pair(281, 0);
    }
    for (r, image) in std::mem::take(&mut w.image_reactors) {
        w.pair(0, "IMAGEDEF_REACTOR");
        w.h(5, r);
        w.h(330, image);
        w.pair(100, "AcDbRasterImageDefReactor");
        w.pair(90, 2);
        w.h(330, image);
    }
}

fn write_hatch(w: &mut W, e: &Entity, h: &Hatch, owner: u64) {
    entity_head(w, "HATCH", e, owner);
    w.pair(100, "AcDbHatch");
    w.pt(10, Point2::ZERO);
    w.f(210, 0.0);
    w.f(220, 0.0);
    w.f(230, 1.0);
    w.s(2, if h.solid { "SOLID" } else { &h.pattern });
    w.pair(70, h.solid as i32);
    w.pair(71, 0);
    w.pair(91, h.loops.len());
    for lp in &h.loops {
        let has_bulge = lp.vertices.iter().any(|v| v.bulge != 0.0);
        w.pair(92, 2 | 1);
        w.pair(72, has_bulge as i32);
        w.pair(73, 1);
        w.pair(93, lp.vertices.len());
        for v in &lp.vertices {
            w.f(10, v.pos.x);
            w.f(20, v.pos.y);
            if has_bulge {
                w.f(42, v.bulge);
            }
        }
        w.pair(97, 0);
    }
    w.pair(75, h.flags.style);
    w.pair(76, h.flags.kind);
    if !h.solid {
        w.f(52, rad_to_deg(h.angle));
        w.f(41, h.scale);
        w.pair(77, h.flags.double as i32);
        let lines = h.effective_pattern();
        w.pair(78, lines.len());
        for l in &lines {
            w.f(53, rad_to_deg(l.angle));
            w.f(43, l.base.x);
            w.f(44, l.base.y);
            w.f(45, l.offset.x);
            w.f(46, l.offset.y);
            w.pair(79, l.dashes.len());
            for d in &l.dashes {
                w.f(49, *d);
            }
        }
    }
    w.pair(98, 0);
    if let Some(g) = &h.gradient {
        let true_color = |c: draftwork_core::color::Rgb| (c.0 as i64) << 16 | (c.1 as i64) << 8 | c.2 as i64;
        w.pair(450, 1);
        w.pair(451, 0);
        w.pair(452, g.one_color as i32);
        w.pair(453, 2);
        for (i, c) in [g.color1, g.color2].into_iter().enumerate() {
            w.f(463, i as f64);
            w.pair(63, 5);
            w.pair(421, true_color(c));
        }
        w.f(460, g.angle);
        w.f(461, g.shift);
        w.f(462, g.tint);
        w.s(470, &g.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_bytes;
    use draftwork_geom::Vec2;

    fn sample() -> Document {
        let mut d = Document::new();
        d.set_layer(draftwork_core::Layer::new("WALLS").with_color(Color::RED));
        d.add(Entity::new(Line::new(Point2::new(0.0, 0.0), Point2::new(100.0, 50.0))).on_layer("WALLS"));
        d.add(Entity::new(Circle { center: Point2::new(10.0, 10.0), radius: 5.0 }).with_color(Color::Aci(3)));
        d.add(Entity::new(Arc { center: Point2::ZERO, radius: 3.0, start_angle: 0.0, end_angle: 1.0 }));
        d.add(Entity::new(Polyline {
            vertices: vec![
                PolyVertex::with_bulge(Point2::new(0.0, 0.0), 0.5),
                PolyVertex::new(Point2::new(10.0, 0.0)),
                PolyVertex::new(Point2::new(10.0, 10.0)),
            ],
            closed: true,
            frame: None,
        }));
        d.add(Entity::new(Text::new(Point2::new(1.0, 2.0), 2.5, "Dimension Ø50 €°")));
        d.add(Entity::new(MText::new(Point2::new(5.0, 5.0), 3.0, "Line 1\\PLine 2")));
        d.add(Entity::new(Ellipse {
            center: Point2::ZERO,
            major_axis: Vec2::new(10.0, 0.0),
            ratio: 0.5,
            start_param: 0.0,
            end_param: std::f64::consts::TAU,
        }));
        d.add(Entity::new(Hatch {
            pattern: "ANSI31".into(),
            solid: false,
            angle: 0.0,
            scale: 1.0,
            loops: vec![HatchLoop {
                vertices: vec![
                    PolyVertex::new(Point2::new(0.0, 0.0)),
                    PolyVertex::new(Point2::new(5.0, 0.0)),
                    PolyVertex::new(Point2::new(5.0, 5.0)),
                ],
            }],
            pattern_lines: vec![],
            flags: Default::default(), gradient: None,
        }));
        let mut b = Block::new("SCREW", Point2::ZERO);
        b.entities.push(Entity::new(Circle { center: Point2::ZERO, radius: 1.0 }));
        d.insert_block(b);
        let mut ins = Insert::new("SCREW", Point2::new(50.0, 50.0));
        ins.attributes.push(Attribute {
            hidden: false,
            tag: "N".into(),
            text: Text::new(Point2::new(50.0, 52.0), 1.0, "M6"),
            invisible: false,
            props: None,
            source: 0,
        });
        d.add(Entity::new(ins));
        d
    }

    #[test]
    fn roundtrip_preserves_entities() {
        let d = sample();
        let s = write_string(&d);
        let (d2, rep) = read_bytes(s.as_bytes()).unwrap();
        assert!(rep.unsupported.is_empty(), "{:?}", rep.unsupported);
        assert_eq!(d2.entity_count(), d.entity_count());
        for (a, b) in d.entities().zip(d2.entities()) {
            assert_eq!(a.type_name(), b.type_name());
            assert_eq!(a.layer, b.layer);
            assert_eq!(a.color, b.color);
        }
        let t: Vec<_> = d2.entities().filter_map(|e| match &e.kind {
            EntityKind::Text(t) => Some(t.value.clone()),
            _ => None,
        }).collect();
        assert_eq!(t, vec!["Dimension Ø50 €°".to_string()]);
        assert!(d2.block("SCREW").is_some());
        assert_eq!(d2.layers.get("WALLS").unwrap().color, Color::RED);
    }

    #[test]
    fn roundtrip_preserves_tables() {
        let mut d = Document::new();
        let mut t = Table::new(Point2::new(10.0, 100.0), 3, 2, 8.0, 40.0, 3.5);
        *t.cell_mut(0, 0).unwrap() = "Parts list".into();
        *t.cell_mut(1, 0).unwrap() = "Item".into();
        *t.cell_mut(1, 1).unwrap() = "Qty".into();
        *t.cell_mut(2, 0).unwrap() = "Screw M6".into();
        *t.cell_mut(2, 1).unwrap() = "4".into();
        t.col_widths[1] = 20.0;
        d.add(Entity::new(t.clone()));
        let s = write_string(&d);
        let (d2, _) = read_bytes(s.as_bytes()).unwrap();
        assert_eq!(d2.entity_count(), 1);
        let EntityKind::Table(t2) = &d2.entities().next().unwrap().kind else { panic!() };
        assert_eq!(*t2, t);
        // Saving again does not accumulate table blocks.
        let s2 = write_string(&d2);
        assert_eq!(s2.matches("
BLOCK
").count(), s.matches("
BLOCK
").count());
    }

    #[test]
    fn roundtrip_preserves_leaders_with_text() {
        let mut d = Document::new();
        let mut m = MText::new(Point2::new(32.0, 20.0), 3.5, "Weld\\Pboth sides");
        m.attachment = 4;
        d.add(Entity::new(Leader {
            vertices: vec![Point2::ZERO, Point2::new(20.0, 20.0), Point2::new(30.0, 20.0)],
            arrow: true,
            arrow_size: 3.0,
            text: Some(m),
            style: "Standard".into(),
            spline: false,
            text_props: None,
        }));
        let s = write_string(&d);
        assert!(s.contains("
LEADER
") && s.contains("
MTEXT
"));
        let (d2, _) = read_bytes(s.as_bytes()).unwrap();
        assert_eq!(d2.entity_count(), 1, "the MTEXT is joined to its leader");
        let EntityKind::Leader(l) = &d2.entities().next().unwrap().kind else { panic!() };
        assert_eq!(l.vertices.len(), 3);
        assert!(l.arrow && (l.arrow_size - 3.0).abs() < 1e-9);
        let t = l.text.as_ref().unwrap();
        assert_eq!((t.value.as_str(), t.attachment), ("Weld\\Pboth sides", 4));
    }

    #[test]
    fn roundtrip_preserves_attribute_definitions() {
        let mut d = Document::new();
        let mut b = Block::new("PART", Point2::ZERO);
        let mut a = AttDef::new(Point2::new(1.0, 2.0), 2.5, "CODE", "Part code", "A1");
        a.invisible = true;
        b.entities.push(Entity::new(a.clone()));
        let mut ins = Insert::new("PART", Point2::new(10.0, 0.0));
        ins.attributes = b.attributes_for(&ins, &[("CODE".into(), "B7".into())]);
        d.insert_block(b);
        d.add(Entity::new(ins));
        let (d2, _) = read_bytes(write_string(&d).as_bytes()).unwrap();
        let blk = d2.block("PART").unwrap();
        let EntityKind::AttDef(a2) = &blk.entities[0].kind else { panic!("{:?}", blk.entities) };
        assert_eq!((&a2.tag, &a2.prompt, &a2.default, &a2.text.value, a2.invisible), (&a.tag, &a.prompt, &a.default, &a.tag, true));
        let EntityKind::Insert(i2) = &d2.entities().next().unwrap().kind else { panic!() };
        assert_eq!((i2.attributes[0].tag.as_str(), i2.attributes[0].text.value.as_str()), ("CODE", "B7"));
    }

    #[test]
    fn roundtrip_preserves_wipeouts() {
        let mut d = Document::new();
        let poly = [Point2::new(10.0, 10.0), Point2::new(50.0, 10.0), Point2::new(50.0, 40.0), Point2::new(10.0, 40.0)];
        d.add(Entity::new(Hatch {
            pattern: draftwork_core::render::WIPEOUT_PATTERN.into(),
            solid: true,
            angle: 0.0,
            scale: 1.0,
            loops: vec![HatchLoop { vertices: poly.iter().map(|p| PolyVertex::new(*p)).collect() }],
            pattern_lines: vec![],
            flags: Default::default(),
            gradient: None,
        }));
        let s = write_string(&d);
        assert!(s.contains("
WIPEOUT
"));
        // Twice, to check that the polygon does not grow.
        let (d2, _) = read_bytes(s.as_bytes()).unwrap();
        let (d3, _) = read_bytes(write_string(&d2).as_bytes()).unwrap();
        let EntityKind::Hatch(h) = &d3.entities().next().unwrap().kind else { panic!() };
        assert_eq!(h.pattern, draftwork_core::render::WIPEOUT_PATTERN);
        let got: Vec<Point2> = h.loops[0].vertices.iter().map(|v| v.pos).collect();
        assert_eq!(got.len(), 4);
        for (a, b) in got.iter().zip(poly.iter()) {
            assert!(a.approx_eq(*b, 1e-9), "{a:?} {b:?}");
        }
    }

    #[test]
    fn roundtrip_preserves_dimension_sizes() {
        use draftwork_core::{DimGeom, DimStyle};
        let mut d = Document::new();
        let mut st = DimStyle::iso25("Annotative");
        st.annotative = true;
        d.dim_styles.insert(st);
        d.header.current_dim_style = "Annotative".into();
        d.header.annotation_scale = 50.0;
        let g = DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(1000.0, 0.0), line_point: Point2::new(0.0, 300.0), angle: 0.0, aligned: false };
        let id = d.create_dimension(g);
        d.modify(id, |e| {
            if let EntityKind::Dimension(x) = &mut e.kind {
                x.overrides.text_height = Some(3.5);
                x.overrides.arrow_size = Some(1.8);
                x.overrides.text_just = Some(2);
            }
        });
        {
            let mut st = d.dim_styles.get("Annotative").unwrap().clone();
            st.text_above = false;
            st.suppress_ext2 = true;
            st.text_just = 3;
            st.tolerance = true;
            st.tol_plus = 0.2;
            st.tol_minus = 0.1;
            st.text_style = "Standard".into();
            d.dim_styles.insert(st);
        }
        let (d2, _) = read_bytes(write_string(&d).as_bytes()).unwrap();
        let st2 = d2.dim_styles.get("Annotative").unwrap();
        assert!(!st2.text_above && !st2.suppress_ext1 && st2.suppress_ext2 && st2.tolerance && st2.text_just == 3);
        assert_eq!((st2.tol_plus, st2.tol_minus, st2.text_style.as_str()), (0.2, 0.1, "Standard"));
        assert!(d2.dim_styles.get("Annotative").unwrap().annotative);
        assert_eq!(d2.header.annotation_scale, 50.0);
        let dim = d2.entities().find_map(|e| match &e.kind {
            EntityKind::Dimension(x) => Some(x.clone()),
            _ => None,
        });
        let o = dim.unwrap().overrides;
        assert_eq!((o.text_height, o.arrow_size, o.scale, o.text_just), (Some(3.5), Some(1.8), None, Some(2)));
    }

    #[test]
    fn roundtrip_preserves_all_layouts() {
        let mut d = sample();
        let mut paper = |block: &str, text: &str| {
            let mut b = Block::new(block, Point2::ZERO);
            b.entities.push(Entity::new(Viewport { center: Point2::new(100.0, 80.0), width: 150.0, height: 100.0, view_center: Point2::new(5.0, 5.0), view_height: 50.0, id: 2, ..Default::default() }));
            b.entities.push(Entity::new(Text::new(Point2::new(10.0, 10.0), 3.5, text)));
            d.insert_block(b);
        };
        paper("*Paper_Space", "First");
        paper("*Paper_Space7", "Second");
        d.layouts = vec![
            Layout { name: "Sheet A".into(), block: "*Paper_Space".into(), paper_width: 420.0, paper_height: 297.0, tab_order: 1 },
            Layout { name: "Sheet B".into(), block: "*Paper_Space7".into(), paper_width: 210.0, paper_height: 297.0, tab_order: 2 },
        ];
        let (d2, _) = read_bytes(write_string(&d).as_bytes()).unwrap();
        assert_eq!(d2.layouts.len(), 2);
        assert_eq!(d2.entity_count(), d.entity_count());
        for (l, text, size) in [(&d2.layouts[0], "First", (420.0, 297.0)), (&d2.layouts[1], "Second", (210.0, 297.0))] {
            assert_eq!((l.paper_width, l.paper_height), size, "{}", l.name);
            let b = d2.block(&l.block).unwrap();
            // Viewport, text and the overall paper space viewport added on writing.
            assert_eq!(b.entities.len(), 3, "{}", l.name);
            assert!(b.entities.iter().any(|e| matches!(&e.kind, EntityKind::Text(t) if t.value == text)));
            assert!(b.entities.iter().any(|e| matches!(&e.kind, EntityKind::Viewport(v) if (v.view_height - 50.0).abs() < 1e-9)));
        }
        assert_eq!(d2.layouts[0].name, "Sheet A");
        assert_eq!(d2.layouts[1].name, "Sheet B");
    }

    #[test]
    fn images_round_trip() {
        let mut d = Document::new();
        let mut im = Image::new("logo.png", Point2::new(5.0, 2.0), 64.0, 32.0, 0.25);
        im.clip = vec![Point2::new(-0.5, -0.5), Point2::new(40.0, -0.5), Point2::new(20.0, 31.5)];
        im.clipping = true;
        im.fade = 30;
        d.add(Entity::new(im.clone()));
        // A second image of the same file shares its definition.
        d.add(Entity::new(Image::new("logo.png", Point2::new(30.0, 2.0), 64.0, 32.0, 0.5)));
        let s = write_string(&d);
        assert_eq!(s.matches("  0\nIMAGEDEF\n").count(), 1);
        assert_eq!(s.matches("  0\nIMAGEDEF_REACTOR\n").count(), 2);
        let (d2, _) = crate::read_bytes(s.as_bytes()).unwrap();
        let ims: Vec<&Image> = d2.entities().filter_map(|e| if let EntityKind::Image(i) = &e.kind { Some(i) } else { None }).collect();
        assert_eq!(ims.len(), 2);
        assert_eq!(*ims[0], im);
        assert_eq!(ims[1].path, "logo.png");
    }

    #[test]
    fn output_is_valid_for_independent_parser() {
        let s = write_string(&sample());
        let mut cur = std::io::Cursor::new(s.as_bytes());
        let drawing = dxf::Drawing::load(&mut cur).expect("the dxf parser must accept the file");
        // The `dxf` crate does not support HATCH: it sees 8 entities out of 9.
        let types: Vec<String> = drawing.entities().map(|e| format!("{:?}", e.specific).split('(').next().unwrap().to_string()).collect();
        assert_eq!(drawing.entities().count(), 8, "{types:?}");
        assert!(drawing.layers().any(|l| l.name == "WALLS"));
    }

    #[test]
    fn roundtrip_preserves_groups() {
        let mut d = Document::new();
        let line = |y: f64| Entity::new(Line::new(Point2::new(0.0, y), Point2::new(5.0, y)));
        let ids: Vec<EntityId> = (0..4).map(|i| d.add(line(i as f64))).collect();
        d.erase(ids[0]);
        d.edit_groups(|g| {
            g.push(draftwork_core::Group { name: "Port\u{e0} 1".into(), description: "x".into(), selectable: true, members: vec![ids[3], ids[1], ids[0]] });
            g.push(draftwork_core::Group { name: "*A1".into(), description: String::new(), selectable: false, members: vec![ids[2], ids[3]] });
            g.push(draftwork_core::Group { name: "GONE".into(), description: String::new(), selectable: true, members: vec![ids[0]] });
        });
        let (r, _) = crate::read_bytes(write_string(&d).as_bytes()).unwrap();
        let y = |id: &EntityId| r.bbox_of(*id).min.y;
        let g: Vec<_> = r.groups().iter().map(|g| (g.name.as_str(), g.description.as_str(), g.selectable, g.members.iter().map(y).collect::<Vec<_>>())).collect();
        assert_eq!(g, [("Port\u{e0} 1", "x", true, vec![3.0, 1.0]), ("*A1", "", false, vec![2.0, 3.0])]);
        assert!(r.dropped.is_empty() && !r.can_undo());
    }

    /// Groups of the objects of the layouts, the active one and another: by place in
    /// their layout, with unique names.
    #[test]
    fn roundtrip_preserves_layout_groups() {
        use draftwork_core::{Group, LayoutGroup};
        let line = |y: f64| Entity::new(Line::new(Point2::new(0.0, y), Point2::new(5.0, y)));
        let group = |selectable| Group { name: "*A1".into(), description: "d".into(), selectable, members: vec![] };
        let mut d = Document::new();
        let id = d.add(line(0.0));
        d.edit_groups(|g| g.push(Group { members: vec![id], ..group(true) }));
        for (name, block, tab) in [("Uno", "*Paper_Space", 1), ("Due", "*Paper_Space7", 2)] {
            d.layouts.push(Layout { name: name.into(), block: block.into(), paper_width: 420.0, paper_height: 297.0, tab_order: tab });
            let mut b = Block::new(block, Point2::ZERO);
            b.entities = (0..3).map(|i| line(10.0 * tab as f64 + i as f64)).collect();
            d.insert_block(b);
        }
        d.set_layout_groups(vec![
            LayoutGroup { block: "*Paper_Space".into(), group: group(true), members: vec![0, 2] },
            LayoutGroup { block: "*Paper_Space7".into(), group: group(false), members: vec![1] },
        ]);
        let (r, _) = crate::read_bytes(write_string(&d).as_bytes()).unwrap();
        let mut got: Vec<(String, String, bool, Vec<f64>)> = r
            .layout_groups()
            .iter()
            .map(|g| {
                let layout = r.layouts.iter().find(|l| l.block.eq_ignore_ascii_case(&g.block)).unwrap().name.clone();
                let ents = &r.block(&g.block).unwrap().entities;
                let ys = g.members.iter().map(|m| match &ents[*m].kind {
                    EntityKind::Line(l) => l.start.y,
                    _ => -1.0,
                });
                (layout, g.group.name.clone(), g.group.selectable, ys.collect())
            })
            .collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(got, [("Due".to_string(), "*A3".to_string(), false, vec![21.0]), ("Uno".to_string(), "*A2".to_string(), true, vec![10.0, 12.0])]);
        assert_eq!(r.groups().len(), 1);
        assert_eq!(r.groups()[0].name, "*A1");
        // Edited as a document of its own and stored back.
        let mut paper = r.extract_space("*Paper_Space");
        assert_eq!(paper.groups().len(), 1);
        let members = paper.groups()[0].members.clone();
        paper.erase(members[0]);
        let mut back = r.clone();
        back.merge_space("*Paper_Space", &paper);
        let g = back.layout_groups().iter().find(|g| g.block.eq_ignore_ascii_case("*Paper_Space")).unwrap();
        assert_eq!(g.members.len(), 1);
    }

    #[test]
    fn roundtrip_preserves_dimension_points() {
        use draftwork_core::DimGeom;
        let mut d = Document::new();
        let base = DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(10.0, 0.0), line_point: Point2::new(0.0, 5.0), angle: 0.0, aligned: false };
        for t in [DimensionType::Linear, DimensionType::Angular, DimensionType::Ordinate, DimensionType::Angular3Point] {
            let id = d.create_dimension(base);
            d.modify(id, |e| {
                if let EntityKind::Dimension(x) = &mut e.kind {
                    x.dim_type = t;
                    x.def_point4 = Point2::new(1.0, 2.0);
                    x.def_point5 = Point2::new(3.0, 4.0);
                    x.ordinate_x = t == DimensionType::Ordinate;
                    x.text_moved = true;
                    x.text_rotation = 0.5;
                    x.oblique = if t == DimensionType::Linear { 1.0 } else { 0.0 };
                }
            });
        }
        let (r, _) = read_bytes(write_string(&d).as_bytes()).unwrap();
        let key = |d: &Document| -> Vec<_> {
            d.entities()
                .filter_map(|e| match &e.kind {
                    EntityKind::Dimension(x) => {
                        let four = matches!(x.dim_type, DimensionType::Angular | DimensionType::Angular3Point);
                        let five = x.dim_type == DimensionType::Angular;
                        let p = |p: Point2, on: bool| if on { (p.x, p.y) } else { (0.0, 0.0) };
                        let r = |v: f64| (v * 1e9).round();
                        Some((x.dim_type, p(x.def_point2, true), p(x.def_point3, true), p(x.definition_point, true), p(x.def_point4, four), p(x.def_point5, five), (x.ordinate_x, x.text_moved, r(x.oblique), r(x.text_rotation))))
                    }
                    _ => None,
                })
                .collect()
        };
        assert_eq!(key(&r), key(&d));
    }

    #[test]
    fn moved_dimensions_in_layouts_keep_their_own_graphics() {
        use draftwork_core::DimGeom;
        let g = |y: f64| DimGeom::Linear { p1: Point2::new(0.0, y), p2: Point2::new(10.0, y), line_point: Point2::new(0.0, y + 5.0), angle: 0.0, aligned: false };
        let mut d = Document::new();
        let id = d.create_dimension(g(0.0));
        d.transform_entities(&[id], &draftwork_geom::Affine2::translation(Point2::new(0.0, 1000.0)));
        // A block with a moved dimension (its ids are its own), not inserted anywhere.
        let mut other = Document::new();
        let o = other.create_dimension(g(0.0));
        other.transform_entities(&[o], &draftwork_geom::Affine2::translation(Point2::new(500.0, 0.0)));
        let mut e = other.entity(o).unwrap().clone();
        let mut graphics = other.blocks().next().unwrap().clone();
        graphics.name = "*D77".into();
        if let EntityKind::Dimension(x) = &mut e.kind {
            x.block = "*D77".into();
        }
        d.insert_block(graphics);
        let mut b = Block::new("B", Point2::ZERO);
        b.entities.push(e);
        d.insert_block(b);
        let (r, _) = read_bytes(write_string(&d).as_bytes()).unwrap();
        let x = |e: &Entity| r.compute_bbox(e);
        assert!(x(r.entities().next().unwrap()).min.y > 990.0);
        let e = &r.block("B").unwrap().entities[0];
        assert!(x(e).min.x > 490.0 && x(e).max.y < 100.0, "{:?}", x(e));
        // The blocks nobody uses any more are not written.
        assert_eq!(r.blocks().filter(|b| b.name.starts_with("*D")).count(), 2);
    }

    /// Fields of texts (in the model and in a block) written as AutoCAD writes them,
    /// read back with the objects they name; a text written anew loses them.
    #[test]
    fn fields_round_trip() {
        let mut d = Document::new();
        let c = d.add(Entity::new(Circle { center: Point2::new(100.0, 0.0), radius: 10.0 }));
        let mut m = MText::new(Point2::ZERO, 2.5, "A=314.16");
        m.field = Some(format!(r#"A=%<\AcObjProp Object(%<\_ObjId {}>%).Area \f "%lu2%pr2">%"#, c.0));
        let m = d.add(Entity::new(m));
        let mut t = Text::new(Point2::new(0.0, -10.0), 2.5, "g");
        t.field = Some(r#"%<\AcVar Filename \f "%fn2">%"#.into());
        let t = d.add(Entity::new(t));
        let mut b = Block::new("TITLE", Point2::ZERO);
        let mut bt = Text::new(Point2::ZERO, 2.5, "25/12/2026");
        bt.field = Some(r#"%<\AcVar Date \f "dd/MM/yyyy">%"#.into());
        b.entities.push(Entity::new(bt));
        d.insert_block(b);
        d.add(Entity::new(Insert::new("TITLE", Point2::new(0.0, -50.0))));
        let out = write_string(&d);
        // ACAD_FIELD dictionaries, their TEXT fields, the fields inside, the list.
        assert_eq!(out.matches("ACAD_FIELD\n").count(), 3);
        assert_eq!(out.matches("\n_text\n").count(), 3);
        assert!(out.contains("\\AcObjProp Object(%<\\_ObjIdx 0>%).Area \\f \"%lu2%pr2\""));
        assert!(out.contains("ACAD_FIELDLIST") && out.contains("\nFIELDLIST\n"));
        let (r, _) = read_bytes(out.as_bytes()).unwrap();
        let field = |id: EntityId| match &r.entity(id).unwrap().kind {
            EntityKind::Text(t) => t.field.clone(),
            EntityKind::MText(m) => m.field.clone(),
            _ => None,
        };
        let circle = r.entities().find(|e| matches!(e.kind, EntityKind::Circle(_))).unwrap().id;
        let texts: Vec<EntityId> = r.entities().filter(|e| matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_))).map(|e| e.id).collect();
        assert_eq!(field(texts[0]).unwrap(), format!(r#"A=%<\AcObjProp Object(%<\_ObjId {}>%).Area \f "%lu2%pr2">%"#, circle.0));
        assert_eq!(field(texts[1]).unwrap(), r#"%<\AcVar Filename \f "%fn2">%"#);
        let in_block = r.block("TITLE").unwrap().entities.iter().find_map(|e| match &e.kind {
            EntityKind::Text(t) => t.field.clone(),
            _ => None,
        });
        assert_eq!(in_block.unwrap(), r#"%<\AcVar Date \f "dd/MM/yyyy">%"#);
        // Written anew: no field in the file any more.
        let mut r = r;
        r.modify(texts[1], |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.value = "plain".into();
            }
        });
        let (again, _) = read_bytes(write_string(&r).as_bytes()).unwrap();
        let fields = again.entities().filter(|e| matches!(&e.kind, EntityKind::Text(t) if t.field.is_some()) || matches!(&e.kind, EntityKind::MText(m) if m.field.is_some())).count();
        assert_eq!(fields, 1);
        let _ = (m, t);
    }

    /// Fields of attribute definitions and of attributes, as AutoCAD writes them: an
    /// attribute with the default value keeps its fields, one given a value has none.
    #[test]
    fn attribute_fields_round_trip() {
        let mut d = Document::new();
        let mut b = Block::new("BK", Point2::ZERO);
        let mut a = AttDef::new(Point2::ZERO, 2.5, "TAG1", "Prompt1", "Def g");
        a.text.field = Some(r#"Def %<\AcVar Filename \f "%fn2">%"#.into());
        b.entities.push(Entity::new(a));
        b.entities.push(Entity::new(AttDef::new(Point2::new(0.0, -5.0), 2.5, "TAG2", "Prompt2", "plain")));
        d.insert_block(b.clone());
        let mut ins = Insert::new("BK", Point2::new(10.0, 10.0));
        ins.attributes = b.attributes_for(&ins, &[("TAG2".into(), "Ins x".into())]);
        ins.attributes[1].text.field = Some(r#"Ins %<\AcVar Login>%"#.into());
        d.add(Entity::new(ins.clone()));
        ins.attributes = b.attributes_for(&ins, &[("TAG1".into(), "mine".into())]);
        d.add(Entity::new(ins));
        let out = write_string(&d);
        assert_eq!(out.matches("ACAD_FIELD\n").count(), 3);
        let (mut r, _) = read_bytes(out.as_bytes()).unwrap();
        let fields = |r: &Document| -> Vec<Option<String>> {
            r.entities().flat_map(|e| match &e.kind {
                EntityKind::Insert(i) => i.attributes.iter().map(|a| a.text.field.clone()).collect(),
                _ => vec![],
            }).collect()
        };
        let def = Some(r#"Def %<\AcVar Filename \f "%fn2">%"#.to_string());
        assert_eq!(fields(&r), [def.clone(), Some(r#"Ins %<\AcVar Login>%"#.into()), None, None]);
        let in_block = r.block("BK").unwrap().entities.iter().find_map(|e| match &e.kind {
            EntityKind::AttDef(a) => a.text.field.clone(),
            _ => None,
        });
        assert_eq!(in_block, def);
        // Worked out again for the file, and lost when the value is written anew.
        let ctx = draftwork_core::fields::FieldContext::new(Some(std::path::Path::new("C:/a/plan.dxf")));
        assert_eq!(r.update_fields(&ctx), 2);
        let first = r.entities().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().clone();
        let EntityKind::Insert(i) = &first.kind else { unreachable!() };
        assert_eq!(i.attributes[0].text.value, "Def plan");
        let mut edited = first.clone();
        if let EntityKind::Insert(i) = &mut edited.kind {
            i.attributes[0].text.value = "by hand".into();
        }
        r.replace(first.id, edited);
        assert_eq!(fields(&r)[0], None);
    }
}
