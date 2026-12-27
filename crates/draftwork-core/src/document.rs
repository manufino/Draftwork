// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! CAD document: tables, blocks, model space entities and history.

use crate::color::Color;
use crate::entity::{Entity, EntityId, EntityKind};
use crate::history::{Change, History, Transaction};
use crate::style::{Layer, LineWeight, Linetype, Table, TextStyle};
use indexmap::IndexMap;
use draftwork_geom::{Affine2, BBox, Curve, Point2};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// System variables stored in the drawing (subset of the DXF HEADER).
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub version: String,
    pub ltscale: f64,
    pub pdmode: i32,
    pub pdsize: f64,
    pub text_size: f64,
    pub current_layer: String,
    pub current_color: Color,
    pub current_linetype: String,
    pub current_lineweight: LineWeight,
    pub current_text_style: String,
    /// Current dimension style (DIMSTYLE).
    pub current_dim_style: String,
    /// Insertion units (4 = millimeters).
    pub insunits: i16,
    /// 0 = imperial, 1 = metric.
    pub measurement: i16,
    pub dimscale: f64,
    /// Annotation scale as drawing units per paper unit (CANNOSCALE; 50 = 1:50).
    /// Annotative dimension styles are drawn at this scale.
    pub annotation_scale: f64,
    pub fillet_radius: f64,
    /// New dimensions follow the objects they measure (DIMASSOC 2; 1 = false).
    pub dim_assoc: bool,
    pub insbase: Point2,
    /// Lengths: LUNITS (1 scientific, 2 decimal, 3 engineering, 4 architectural,
    /// 5 fractional) and LUPREC (decimals, or 1/2^n for fractions).
    pub lunits: i16,
    pub luprec: i16,
    /// Angles: AUNITS (0 degrees, 1 degrees minutes seconds, 2 gradians, 3 radians) and
    /// AUPREC; ANGDIR: angles measured clockwise.
    pub aunits: i16,
    pub auprec: i16,
    pub angdir: bool,
    /// Drawing limits (LIMITS) and whether points outside them are refused (LIMCHECK).
    pub limmin: Point2,
    pub limmax: Point2,
    pub limcheck: bool,
    /// Current user coordinate system of the model space (UCSORG, UCSXDIR, UCSYDIR).
    pub ucs: crate::units::Ucs,
    /// When the drawing was created (TDCREATE): local time, as a Julian day and its
    /// fraction from midnight. `None`: not known (it is now, when saved).
    pub created: Option<f64>,
    /// Drawing properties (DWGPROPS).
    pub properties: DrawingProperties,
}

/// The properties of a drawing (DWGPROPS), as the fields show them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawingProperties {
    pub title: String,
    pub subject: String,
    pub author: String,
    pub keywords: String,
    pub comments: String,
    pub last_saved_by: String,
    pub revision: String,
    pub hyperlink_base: String,
    /// Custom properties: name and value.
    pub custom: Vec<(String, String)>,
}

impl DrawingProperties {
    pub fn is_empty(&self) -> bool {
        *self == DrawingProperties::default()
    }
}

impl Default for Header {
    fn default() -> Self {
        Self {
            version: "AC1027".into(),
            ltscale: 1.0,
            pdmode: 0,
            pdsize: 0.0,
            text_size: 2.5,
            current_layer: "0".into(),
            current_color: Color::ByLayer,
            current_linetype: "ByLayer".into(),
            current_lineweight: LineWeight::ByLayer,
            current_text_style: "Standard".into(),
            current_dim_style: "ISO-25".into(),
            insunits: 4,
            measurement: 1,
            dimscale: 1.0,
            annotation_scale: 1.0,
            fillet_radius: 0.0,
            dim_assoc: true,
            insbase: Point2::ZERO,
            lunits: 2,
            luprec: 4,
            aunits: 0,
            auprec: 0,
            angdir: false,
            limmin: Point2::ZERO,
            limmax: Point2::new(420.0, 297.0),
            limcheck: false,
            ucs: crate::units::Ucs::WORLD,
            created: None,
            properties: DrawingProperties::default(),
        }
    }
}

/// Block definition.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub name: String,
    pub base: Point2,
    pub entities: Vec<Entity>,
    pub description: String,
    /// An external reference (see `xref.rs`).
    pub xref: Option<crate::xref::Xref>,
    /// Handle of its record in the file it was read from (0: none).
    pub source: u64,
    /// The dynamic block (its `source`) a block made here is a state of (0: none).
    pub dynamic: u64,
}

impl Block {
    pub fn new(name: &str, base: Point2) -> Self {
        Self { name: name.into(), base, entities: vec![], description: String::new(), xref: None, source: 0, dynamic: 0 }
    }

    /// Attribute definitions whose value is asked for each insert (not constant).
    pub fn attdefs(&self) -> impl Iterator<Item = &crate::entity::AttDef> {
        self.entities.iter().filter_map(|e| match &e.kind {
            crate::entity::EntityKind::AttDef(a) if !a.constant => Some(a),
            _ => None,
        })
    }

    /// Attributes of an insert of this block: `values` by tag (case-insensitive);
    /// missing tags take the default value.
    pub fn attributes_for(&self, ins: &crate::entity::Insert, values: &[(String, String)]) -> Vec<crate::entity::Attribute> {
        let xf = ins.transform(self.base, 0, 0);
        self.entities
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::AttDef(a) if !a.constant => Some((e, a)),
                _ => None,
            })
            .map(|(e, a)| {
                let v = values.iter().find(|(t, _)| t.eq_ignore_ascii_case(&a.tag)).map(|(_, v)| v.as_str()).unwrap_or(&a.default);
                crate::entity::Attribute { props: Some(crate::entity::Props::of(e)), ..a.attribute(v, &xf) }
            })
            .collect()
    }

    /// Anonymous blocks (*D dimensions, *U, *X hatches...) and layout spaces.
    pub fn is_anonymous(&self) -> bool {
        self.name.starts_with('*')
    }
}

/// The lazily built spatial index, behind a lock so that a document can be read
/// from several threads (the renderer builds its display list in parallel).
#[derive(Debug, Default)]
struct IndexCell(std::sync::Mutex<Option<crate::spatial::SpatialIndex>>);

impl Clone for IndexCell {
    fn clone(&self) -> Self {
        Self(std::sync::Mutex::new(self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()))
    }
}

/// Identity of a document instance: a clone is another document (its revisions
/// go their own way), so it gets a new identity.
#[derive(Debug)]
struct DocUid(u64);

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl DocUid {
    fn new() -> Self {
        Self(NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl Clone for DocUid {
    fn clone(&self) -> Self {
        Self::new()
    }
}

/// Model space entities changed at each revision (`None`: anything may have
/// changed, e.g. a layer or a block), so that the renderer updates only them.
#[derive(Clone, Debug, Default)]
struct ChangeLog {
    entries: Vec<(u64, Option<EntityId>)>,
    /// Revisions up to this one are no longer in the log.
    floor: u64,
}

const MAX_CHANGE_LOG: usize = 1 << 16;

#[derive(Clone, Debug)]
pub struct Document {
    pub header: Header,
    pub layers: Table<Layer>,
    pub linetypes: Table<Linetype>,
    pub text_styles: Table<TextStyle>,
    pub dim_styles: Table<crate::dimension::DimStyle>,
    pub mleader_styles: Vec<crate::mleader::MLeaderStyle>,
    /// Paper space layouts (tabs), in tab order.
    pub layouts: Vec<crate::entity::Layout>,
    /// Blocks and entities are shared: a copy of the document for a background
    /// thread copies one pointer each, an edit copies only what it changes.
    pub(crate) blocks: IndexMap<String, Arc<Block>>,
    pub(crate) groups: Vec<crate::group::Group>,
    /// The groups of the objects of the layouts (see [`crate::group::LayoutGroup`]).
    pub(crate) layout_groups: Vec<crate::group::LayoutGroup>,
    /// A block being edited in place (REFEDIT).
    pub refedit: Option<crate::refedit::RefEdit>,
    entities: IndexMap<EntityId, Arc<Entity>>,
    bboxes: HashMap<EntityId, BBox>,
    next_id: u64,
    pub(crate) history: History,
    pub(crate) tx: Option<Transaction>,
    /// Incremented on every change: used by the renderer caches.
    revision: u64,
    /// Lazily rebuilt spatial index (see `spatial.rs`).
    index: IndexCell,
    uid: DocUid,
    changes: ChangeLog,
    pub file_path: Option<PathBuf>,
    /// Name shown for drawings never saved (e.g. "Drawing2.dxf").
    pub display_name: Option<String>,
    pub modified: bool,
    /// What the file has that is not read, to be written back.
    pub preserved: Option<Arc<crate::preserve::Preserved>>,
    /// What the DXF file has that is not read, to be written back in DXF.
    pub dxf_kept: Option<Arc<crate::preserve::DxfKept>>,
    /// Objects of the opened file that Draftwork does not keep (type → count):
    /// saving over the file removes them from it.
    pub dropped: std::collections::BTreeMap<String, usize>,
    /// A layout or a block as a document of its own (see [`Document::extract_space`]):
    /// the objects of the model are not in it.
    pub(crate) extracted: bool,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        let mut layers = Table::default();
        layers.insert(Layer::new("0"));
        let mut linetypes = Table::default();
        for lt in Linetype::standard_set() {
            linetypes.insert(lt);
        }
        let mut text_styles = Table::default();
        text_styles.insert(TextStyle::standard());
        let mut dim_styles = Table::default();
        dim_styles.insert(crate::dimension::DimStyle::iso25("ISO-25"));
        dim_styles.insert(crate::dimension::DimStyle::iso25("Standard"));
        Self {
            header: Header::default(),
            layers,
            linetypes,
            text_styles,
            dim_styles,
            mleader_styles: vec![],
            layouts: vec![],
            blocks: IndexMap::new(),
            groups: vec![],
            layout_groups: vec![],
            refedit: None,
            entities: IndexMap::new(),
            bboxes: HashMap::new(),
            next_id: 1,
            history: History::default(),
            tx: None,
            revision: 0,
            index: Default::default(),
            uid: DocUid::new(),
            changes: ChangeLog::default(),
            file_path: None,
            display_name: None,
            modified: false,
            preserved: None,
            dxf_kept: None,
            dropped: Default::default(),
            extracted: false,
        }
    }

    pub(crate) fn set_refedit(&mut self, r: Option<crate::refedit::RefEdit>) {
        self.refedit = r;
        // Everything looks different.
        self.touch();
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn touch(&mut self) {
        self.touch_changes(&[None]);
    }

    /// A new revision changing the given entities (`None`: anything).
    fn touch_changes(&mut self, changed: &[Option<EntityId>]) {
        self.revision += 1;
        self.modified = true;
        let log = &mut self.changes;
        log.entries.extend(changed.iter().map(|c| (self.revision, *c)));
        if log.entries.len() > MAX_CHANGE_LOG {
            let cut = log.entries.len() / 2;
            log.floor = log.entries[cut - 1].0;
            log.entries.drain(..cut);
        }
    }

    /// Identity of this document instance (a clone has another one).
    pub fn uid(&self) -> u64 {
        self.uid.0
    }

    /// Model space entities changed after revision `since` (added, removed or
    /// modified; they may repeat); `None` when the change is not limited to some
    /// entities (layers, blocks, styles...) or is too old to be known.
    pub fn changes_since(&self, since: u64) -> Option<Vec<EntityId>> {
        if since == self.revision {
            return Some(vec![]);
        }
        if since < self.changes.floor || since > self.revision {
            return None;
        }
        let start = self.changes.entries.partition_point(|(r, _)| *r <= since);
        self.changes.entries[start..].iter().map(|(_, c)| *c).collect()
    }

    /// A copy for drawing in another thread: everything but the undo history.
    pub fn render_snapshot(&self) -> Document {
        Document {
            header: self.header.clone(),
            layers: self.layers.clone(),
            linetypes: self.linetypes.clone(),
            text_styles: self.text_styles.clone(),
            dim_styles: self.dim_styles.clone(),
            mleader_styles: vec![],
            layouts: self.layouts.clone(),
            blocks: self.blocks.clone(),
            groups: vec![],
            layout_groups: vec![],
            refedit: self.refedit.clone(),
            entities: self.entities.clone(),
            bboxes: self.bboxes.clone(),
            next_id: self.next_id,
            history: History::default(),
            tx: None,
            revision: self.revision,
            index: IndexCell::default(),
            uid: DocUid(self.uid.0),
            changes: ChangeLog::default(),
            // Kept: image files are found relative to the drawing.
            file_path: self.file_path.clone(),
            display_name: None,
            modified: self.modified,
            preserved: None,
            dxf_kept: None,
            dropped: Default::default(),
            extracted: self.extracted,
        }
    }

    /// Display name (file name or "Drawing1").
    pub fn title(&self) -> String {
        self.file_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .or_else(|| self.display_name.clone())
            .unwrap_or_else(|| draftwork_i18n::tr("Drawing1.dxf").into())
    }

    // ---------------------------------------------------------------- layers

    /// Layer by name, falling back to layer "0".
    pub fn layer_or_default(&self, name: &str) -> &Layer {
        self.layers.get(name).or_else(|| self.layers.get("0")).expect("layer 0 is always present")
    }

    /// Creates the layer if it does not exist.
    pub fn ensure_layer(&mut self, name: &str) {
        if !self.layers.contains(name) {
            self.layers.insert(Layer::new(name));
        }
    }

    fn tables(&self) -> std::sync::Arc<crate::history::Tables> {
        let h = &self.header;
        Arc::new(crate::history::Tables {
            layers: self.layers.clone(),
            linetypes: self.linetypes.clone(),
            text_styles: self.text_styles.clone(),
            dim_styles: self.dim_styles.clone(),
            blocks: self.blocks.clone(),
            current: [h.current_layer.clone(), h.current_linetype.clone(), h.current_text_style.clone(), h.current_dim_style.clone()],
        })
    }

    /// Changes tables and blocks as one change of the history (entities of the model
    /// space must not be touched by `f`).
    pub fn edit_tables<R>(&mut self, f: impl FnOnce(&mut Document) -> R) -> R {
        let before = self.tables();
        // What `f` records on its own is part of this change.
        let tx = self.tx.take();
        let r = f(self);
        self.tx = tx;
        let after = self.tables();
        self.record(Change::Tables { before, after });
        self.recompute_bboxes();
        self.touch();
        r
    }

    /// Changes the entities of every block (layouts included), copying only the
    /// blocks `f` changes; `f` returns false to remove an entity.
    pub fn retain_block_entities(&mut self, mut f: impl FnMut(&mut Entity) -> bool) {
        for b in self.blocks.values_mut() {
            let mut list = b.entities.clone();
            list.retain_mut(|e| {
                let before = e.clone();
                let keep = f(e);
                e.touched |= *e != before;
                keep
            });
            if list != b.entities {
                Arc::make_mut(b).entities = list;
            }
        }
    }

    /// Renames a block definition keeping its place (not its references).
    pub fn rename_block(&mut self, name: &str, new: &str) -> bool {
        let Some(i) = self.blocks.get_index_of(&name.to_uppercase()) else { return false };
        if self.blocks.get_index_of(&new.to_uppercase()).is_some_and(|j| j != i) {
            return false;
        }
        if let Some((_, mut b)) = self.blocks.shift_remove_index(i) {
            Arc::make_mut(&mut b).name = new.into();
            self.blocks.shift_insert(i, new.to_uppercase(), b);
        }
        true
    }

    /// Replaces/creates a layer, recording the change for Undo.
    pub fn set_layer(&mut self, layer: Layer) {
        let before = self.layers.insert(layer.clone());
        self.record(Change::Layer { name: layer.name.clone(), before, after: Some(layer) });
        self.touch();
    }

    /// Deletes a layer (only if unused and not "0" / the current layer).
    pub fn delete_layer(&mut self, name: &str) -> Result<(), String> {
        if name == "0" || name.eq_ignore_ascii_case(&self.header.current_layer) {
            return Err("Cannot delete layer 0 or the current layer".into());
        }
        if self.entities.values().any(|e| e.uses_layer(name)) || self.blocks.values().any(|b| b.entities.iter().any(|e| e.uses_layer(name)))
        {
            return Err(draftwork_i18n::tf!("Layer \"{}\" contains objects", name));
        }
        if let Some(before) = self.layers.remove(name) {
            self.record(Change::Layer { name: name.into(), before: Some(before), after: None });
            self.touch();
        }
        Ok(())
    }

    // ---------------------------------------------------------------- blocks

    pub fn block(&self, name: &str) -> Option<&Block> {
        self.blocks.get(&name.to_uppercase()).map(|b| &**b)
    }

    pub fn blocks(&self) -> impl Iterator<Item = &Block> {
        self.blocks.values().map(|b| &**b)
    }

    /// Removes a block definition.
    pub fn remove_block(&mut self, name: &str) -> Option<Block> {
        let b = self.blocks.shift_remove(&name.to_uppercase()).map(Arc::unwrap_or_clone);
        if b.is_some() {
            self.touch();
        }
        b
    }

    /// Names of the blocks referenced by model space entities (recursively).
    pub fn used_blocks(&self) -> std::collections::HashSet<String> {
        fn visit(doc: &Document, e: &Entity, used: &mut std::collections::HashSet<String>) {
            let name = match &e.kind {
                EntityKind::Insert(i) => i.block.to_uppercase(),
                EntityKind::Dimension(d) => d.block.to_uppercase(),
                _ => return,
            };
            if used.insert(name.clone()) {
                if let Some(b) = doc.block(&name) {
                    for be in &b.entities {
                        visit(doc, be, used);
                    }
                }
            }
        }
        let mut used = std::collections::HashSet::new();
        for e in self.entities.values() {
            visit(self, e, &mut used);
        }
        // Blocks referenced by the paper space of the layouts are in use too.
        for l in &self.layouts {
            if let Some(b) = self.block(&l.block) {
                for e in &b.entities {
                    visit(self, e, &mut used);
                }
            }
        }
        used
    }

    /// The paper space of a layout as a document of its own: the entities of the
    /// layout block with all the tables, blocks and layouts of this drawing. Used to
    /// edit a layout with the normal commands; see [`Document::merge_space`].
    pub fn extract_space(&self, block: &str) -> Document {
        let mut d = Document::new();
        d.extracted = true;
        d.header = self.header.clone();
        d.layers = self.layers.clone();
        d.linetypes = self.linetypes.clone();
        d.text_styles = self.text_styles.clone();
        d.dim_styles = self.dim_styles.clone();
        d.layouts = self.layouts.clone();
        d.blocks = self.blocks.iter().filter(|(k, _)| **k != block.to_uppercase()).map(|(k, b)| (k.clone(), b.clone())).collect();
        d.file_path = self.file_path.clone();
        d.display_name = self.display_name.clone();
        if let Some(b) = self.block(block) {
            let ids: Vec<EntityId> = b.entities.iter().map(|e| d.add_keeping(e.clone())).collect();
            // The objects its dimensions are tied to, named by their places in the block.
            for (e, id) in b.entities.iter().zip(&ids) {
                if let EntityKind::Dimension(dim) = &e.kind
                    && dim.names_objects()
                    && let Some(x) = d.entities.get_mut(id)
                    && let EntityKind::Dimension(n) = &mut Arc::make_mut(x).kind
                {
                    (n.assoc, n.breaks) = (dim.assoc.clone(), dim.breaks.clone());
                    n.map_objects(|p| ids.get(p.0 as usize).copied());
                }
            }
            // The groups of the layout, as groups of this document.
            d.groups = self
                .layout_groups
                .iter()
                .filter(|g| g.block.eq_ignore_ascii_case(block))
                .map(|g| crate::group::Group { members: g.members.iter().filter_map(|i| ids.get(*i).copied()).collect(), ..g.group.clone() })
                .collect();
        }
        // A new document: the extents of everything.
        d.bboxes = d.entities.values().map(|e| (e.id, d.compute_bbox(e))).collect();
        d.clear_history();
        d
    }

    /// Stores an edited paper space (see [`Document::extract_space`]) back into the
    /// layout block, with the tables and blocks it may have created or changed.
    pub fn merge_space(&mut self, block: &str, paper: &Document) {
        self.header = paper.header.clone();
        self.layers = paper.layers.clone();
        self.linetypes = paper.linetypes.clone();
        self.text_styles = paper.text_styles.clone();
        self.dim_styles = paper.dim_styles.clone();
        self.layouts = paper.layouts.clone();
        for (k, b) in &paper.blocks {
            if *k != block.to_uppercase() {
                self.blocks.insert(k.clone(), b.clone());
            }
        }
        let mut b = self.block(block).cloned().unwrap_or_else(|| Block::new(block, Point2::ZERO));
        // Its groups and the objects its dimensions are tied to, by their places in the
        // block.
        let place: HashMap<EntityId, usize> = paper.entities.keys().enumerate().map(|(i, id)| (*id, i)).collect();
        b.entities = paper
            .entities
            .values()
            .map(|e| {
                let mut e = (**e).clone();
                if let EntityKind::Dimension(d) = &mut e.kind {
                    d.map_objects(|id| place.get(&id).map(|i| EntityId(*i as u64)));
                }
                e
            })
            .collect();
        self.layout_groups.retain(|g| !g.block.eq_ignore_ascii_case(block));
        for g in &paper.groups {
            let members: Vec<usize> = g.members.iter().filter_map(|m| place.get(m).copied()).collect();
            if !members.is_empty() {
                self.layout_groups.push(crate::group::LayoutGroup { block: block.to_string(), group: crate::group::Group { members: vec![], ..g.clone() }, members });
            }
        }
        self.blocks.insert(block.to_uppercase(), Arc::new(b));
        // Its dimensions tied to the model follow its viewports.
        self.follow_in_layouts(&|_| true);
        self.recompute_bboxes();
        let modified = self.modified;
        self.touch();
        self.modified = modified;
        if paper.modified {
            self.modified = true;
        }
    }

    /// Inserts of `block` whose attributes no longer match the attribute definitions
    /// (ATTSYNC): returned with the attributes rebuilt, keeping the values by tag and
    /// using the default for new tags. Positions and sizes follow the definitions.
    pub fn synced_inserts(&self, block: &str) -> Vec<Entity> {
        let Some(b) = self.block(block) else { return vec![] };
        self.entities
            .values()
            .filter_map(|e| {
                let EntityKind::Insert(ins) = &e.kind else { return None };
                if !ins.block.eq_ignore_ascii_case(block) {
                    return None;
                }
                let values: Vec<(String, String)> = ins.attributes.iter().map(|a| (a.tag.clone(), a.text.value.clone())).collect();
                let mut attrs = b.attributes_for(ins, &values);
                // The fields of the attributes stay.
                for a in &mut attrs {
                    if let Some(f) = ins.attributes.iter().find(|o| o.tag.eq_ignore_ascii_case(&a.tag)).and_then(|o| o.text.field.clone()) {
                        a.text.field = Some(f);
                    }
                }
                if attrs == ins.attributes {
                    return None;
                }
                let mut ne = (**e).clone();
                if let EntityKind::Insert(i) = &mut ne.kind {
                    i.attributes = attrs;
                }
                Some(ne)
            })
            .collect()
    }

    /// Removes unused blocks and layers (PURGE). Returns (blocks, layers) removed.
    pub fn purge(&mut self) -> (usize, usize) {
        let used = self.used_blocks();
        let unused: Vec<String> = self
            .blocks
            .values()
            .filter(|b| !used.contains(&b.name.to_uppercase()) && !b.name.to_uppercase().starts_with("*MODEL_SPACE") && !b.name.to_uppercase().starts_with("*PAPER_SPACE"))
            .map(|b| b.name.clone())
            .collect();
        for n in &unused {
            self.blocks.shift_remove(&n.to_uppercase());
        }
        let layers: Vec<String> = self.layers.iter().map(|l| l.name.clone()).collect();
        let mut removed_layers = 0;
        for l in layers {
            if self.delete_layer(&l).is_ok() {
                removed_layers += 1;
            }
        }
        self.touch();
        (unused.len(), removed_layers)
    }

    pub fn insert_block(&mut self, block: Block) {
        self.insert_blocks([block]);
    }

    /// Adds or replaces several blocks at once.
    pub fn insert_blocks(&mut self, blocks: impl IntoIterator<Item = Block>) {
        self.blocks.extend(blocks.into_iter().map(|b| (b.name.to_uppercase(), Arc::new(b))));
        // Existing INSERTs may change their extents.
        self.recompute_bboxes();
        self.touch();
    }

    // ---------------------------------------------------------------- entities

    pub fn entity(&self, id: EntityId) -> Option<&Entity> {
        self.entities.get(&id).map(|e| &**e)
    }

    /// Model space entities in draw order.
    pub fn entities(&self) -> impl Iterator<Item = &Entity> {
        self.entities.values().map(|e| &**e)
    }

    /// Position of an entity in the drawing order.
    pub fn entity_position(&self, id: EntityId) -> Option<usize> {
        self.entities.get_index_of(&id)
    }

    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }

    pub fn bbox_of(&self, id: EntityId) -> BBox {
        self.bboxes.get(&id).copied().unwrap_or(BBox::EMPTY)
    }

    /// Adds an entity to the model space and returns its new id.
    pub fn add(&mut self, mut e: Entity) -> EntityId {
        // A copy is not the object of the file.
        e.source = 0;
        self.add_keeping(e)
    }

    /// [`Document::add`] of an object that stays the one of the file.
    pub fn add_keeping(&mut self, mut e: Entity) -> EntityId {
        let id = EntityId(self.next_id);
        self.next_id += 1;
        e.id = id;
        // The references are of the drawing (or of the object) it comes from.
        if let EntityKind::Dimension(d) = &mut e.kind {
            d.assoc.clear();
        }
        self.ensure_layer(&e.layer.clone());
        self.bboxes.insert(id, self.compute_bbox(&e));
        let index = self.entities.len();
        self.record(Change::Added { entity: e.clone(), index });
        self.entities.insert(id, Arc::new(e));
        self.touch_changes(&[Some(id)]);
        id
    }

    /// Removes an entity.
    pub fn erase(&mut self, id: EntityId) -> Option<Entity> {
        let index = self.entities.get_index_of(&id)?;
        let e = Arc::unwrap_or_clone(self.entities.shift_remove(&id)?);
        self.bboxes.remove(&id);
        self.record(Change::Removed { entity: e.clone(), index });
        self.touch_changes(&[Some(id)]);
        Some(e)
    }

    /// Replaces an entity keeping its id and draw order position. A text written
    /// anew loses its fields (as in AutoCAD).
    pub fn replace(&mut self, id: EntityId, new: Entity) -> bool {
        self.replace_with(id, new, false)
    }

    /// Replaces an entity; `fields`: its text is what its fields give.
    pub(crate) fn replace_with(&mut self, id: EntityId, mut new: Entity, fields: bool) -> bool {
        new.id = id;
        let Some(old) = self.entities.get(&id).map(|e| (**e).clone()) else { return false };
        if old == new {
            return true;
        }
        if !fields {
            match (&old.kind, &mut new.kind) {
                (EntityKind::Text(a), EntityKind::Text(b)) if a.value != b.value && a.field == b.field => b.field = None,
                (EntityKind::MText(a), EntityKind::MText(b)) if a.value != b.value && a.field == b.field => b.field = None,
                (EntityKind::AttDef(a), EntityKind::AttDef(b)) if a.default != b.default && a.text.field == b.text.field => b.text.field = None,
                (EntityKind::Insert(a), EntityKind::Insert(b)) => {
                    for x in &mut b.attributes {
                        if let Some(o) = a.attributes.iter().find(|o| o.tag == x.tag) {
                            if o.text.value != x.text.value && o.text.field == x.text.field {
                                x.text.field = None;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        new.touched = true;
        self.ensure_layer(&new.layer.clone());
        self.bboxes.insert(id, self.compute_bbox(&new));
        self.entities.insert(id, Arc::new(new.clone()));
        self.record(Change::Modified { before: old, after: new });
        self.touch_changes(&[Some(id)]);
        true
    }

    /// Moves entities to the end (`front`) or to the start of the drawing order,
    /// keeping their relative order.
    pub fn reorder(&mut self, ids: &[EntityId], front: bool) {
        let mut ids: Vec<EntityId> = ids.iter().copied().filter(|id| self.entities.contains_key(id)).collect();
        ids.sort_by_key(|id| self.entities.get_index_of(id));
        ids.dedup();
        if !front {
            ids.reverse();
        }
        for id in ids {
            let Some((from, _, e)) = self.entities.shift_remove_full(&id) else { continue };
            let to = if front { self.entities.len() } else { 0 };
            self.record(Change::Removed { entity: (*e).clone(), index: from });
            self.record(Change::Added { entity: (*e).clone(), index: to });
            self.entities.shift_insert(to, id, e);
        }
        self.touch_changes(&[None]);
    }

    /// Moves entities right after the last (`above`) or right before the first of the
    /// `reference` ones in the drawing order.
    pub fn reorder_near(&mut self, ids: &[EntityId], reference: &[EntityId], above: bool) {
        let mut ids: Vec<EntityId> = ids.iter().copied().filter(|id| self.entities.contains_key(id) && !reference.contains(id)).collect();
        ids.sort_by_key(|id| self.entities.get_index_of(id));
        ids.dedup();
        let places = reference.iter().filter_map(|r| self.entities.get_index_of(r));
        let Some(target) = (if above { places.max() } else { places.min() }) else { return };
        let Some(target) = self.entities.get_index(target).map(|(id, _)| *id) else { return };
        if above {
            ids.reverse();
        }
        for id in ids {
            let Some((from, _, e)) = self.entities.shift_remove_full(&id) else { continue };
            let to = self.entities.get_index_of(&target).map_or(0, |i| i + above as usize);
            self.record(Change::Removed { entity: (*e).clone(), index: from });
            self.record(Change::Added { entity: (*e).clone(), index: to });
            self.entities.shift_insert(to, id, e);
        }
        self.touch_changes(&[None]);
    }

    /// After reading: whatever the reader did to the objects, they are those of the file.
    pub fn clear_touched(&mut self) {
        for e in self.entities.values_mut().filter(|e| e.touched) {
            Arc::make_mut(e).touched = false;
        }
        for b in self.blocks.values_mut().filter(|b| b.entities.iter().any(|e| e.touched)) {
            Arc::make_mut(b).entities.iter_mut().for_each(|e| e.touched = false);
        }
    }

    /// Puts the objects just read in the order of the draw order tables of the file.
    pub fn apply_draw_order(&mut self, p: &crate::preserve::Preserved) {
        for (record, order) in &p.order {
            let place = |e: &Entity| order.get(&e.source).copied().unwrap_or(e.source);
            let name = p.tables.get(record).map(|t| t.1.clone()).unwrap_or_default();
            if name.eq_ignore_ascii_case("*Model_Space") {
                self.entities.sort_by(|_, a, _, b| place(a).cmp(&place(b)));
            } else if let Some(b) = self.blocks.values_mut().find(|b| b.source == *record) {
                Arc::make_mut(b).entities.sort_by_key(place);
            }
        }
        if !p.order.is_empty() {
            let modified = self.modified;
            self.touch();
            self.modified = modified;
        }
    }

    /// The table an AutoCAD table can be edited as: they are kept as inserts of their
    /// anonymous "*T" block, which draws them. The result is in world coordinates;
    /// `None` for other inserts or blocks without a grid.
    pub fn table_of(&self, e: &Entity) -> Option<crate::entity::Table> {
        let EntityKind::Insert(ins) = &e.kind else { return None };
        let s = ins.scale;
        if !ins.block.to_uppercase().starts_with("*T") || ins.columns > 1 || ins.rows > 1 || (s.x - s.y).abs() > 1e-9 || s.x <= 0.0 {
            return None;
        }
        let block = self.block(&ins.block)?;
        let mut lines = vec![];
        let mut texts = vec![];
        for x in &block.entities {
            match &x.kind {
                EntityKind::Line(l) => lines.push([l.start, l.end]),
                EntityKind::MText(m) => texts.push((m.insert, m.value.clone(), m.height, m.rotation)),
                EntityKind::Text(t) => texts.push((t.align_point.unwrap_or(t.insert), t.value.clone(), t.height, t.rotation)),
                _ => {}
            }
        }
        let mut t = crate::entity::Table::from_grid(&lines, &texts)?;
        let k = s.x;
        t.insert = ins.insert + ((t.insert - block.base) * k).rotate(ins.rotation);
        t.rotation += ins.rotation;
        t.text_height *= k;
        t.row_heights.iter_mut().chain(t.col_widths.iter_mut()).for_each(|v| *v *= k);
        Some(t)
    }

    /// Modifies an entity through a closure.
    pub fn modify(&mut self, id: EntityId, f: impl FnOnce(&mut Entity)) -> bool {
        let Some(mut e) = self.entities.get(&id).map(|e| (**e).clone()) else { return false };
        f(&mut e);
        self.replace(id, e)
    }

    /// Transforms a set of entities.
    pub fn transform_entities(&mut self, ids: &[EntityId], t: &Affine2) {
        for id in ids {
            self.modify(*id, |e| e.kind.transform(t));
            if matches!(self.entity(*id).map(|e| &e.kind), Some(EntityKind::Dimension(_))) {
                self.refresh_dimension(*id, t);
            }
        }
    }

    /// Entity with the current properties (layer, color, linetype, lineweight).
    pub fn new_entity(&self, kind: impl Into<EntityKind>) -> Entity {
        let mut e = Entity::new(kind);
        e.layer = self.header.current_layer.clone();
        e.color = self.header.current_color;
        e.linetype = self.header.current_linetype.clone();
        e.lineweight = self.header.current_lineweight;
        e
    }

    /// True if the entity lies on a locked layer.
    pub fn is_locked(&self, id: EntityId) -> bool {
        self.outside_refedit(id) || self.entity(id).map(|e| self.layer_or_default(&e.layer).locked).unwrap_or(false)
    }

    /// True if the entity is visible (layer on and thawed).
    pub fn is_visible(&self, e: &Entity) -> bool {
        self.layer_or_default(&e.layer).is_visible() && !e.invisible && !self.hidden_by_refedit(e.id)
    }

    // ---------------------------------------------------------------- geometry

    /// Bounding box of an entity that may not belong to the model space (e.g. paper space).
    pub fn compute_bbox(&self, e: &Entity) -> BBox {
        let mut bb = BBox::EMPTY;
        self.visit_world_kinds(e, &Affine2::IDENTITY, 0, &mut |k| bb = bb.union(&self.kind_bbox(k)));
        bb
    }

    /// Frame of a TEXT; with an SHX style its width is measured on the glyphs.
    pub fn text_frame(&self, t: &crate::entity::Text) -> crate::geometry::TextFrame {
        let natural = self.shx_of(&t.style).map(|f| crate::shx::advance(&f, &crate::text::decode_percent_codes(&t.value), t.height, t.width_factor.max(0.01)));
        crate::geometry::text_frame_sized(t, natural)
    }

    /// Frame of an MTEXT; with an SHX style the lines are measured on the glyphs.
    pub fn mtext_frame(&self, m: &crate::entity::MText) -> crate::geometry::TextFrame {
        if let Some(l) = self.mtext_layout(m) {
            return l.frame;
        }
        let longest = self.shx_of(&m.style).map(|f| m.plain_lines().iter().map(|l| crate::shx::advance(&f, l, m.height, 1.0)).fold(0.0, f64::max));
        crate::geometry::mtext_frame_sized(m, longest)
    }

    /// Bounding box of a leaf geometry (texts measured with their font).
    pub fn kind_bbox(&self, k: &EntityKind) -> BBox {
        match k {
            EntityKind::Text(t) | EntityKind::AttDef(crate::entity::AttDef { text: t, .. }) => BBox::from_points(self.text_frame(t).corners()),
            EntityKind::MText(m) => BBox::from_points(self.mtext_frame(m).corners()),
            EntityKind::Leader(_) | EntityKind::Tolerance(_) => self.kind_pick_curves(k).iter().fold(BBox::EMPTY, |b, c| b.union(&c.bbox())),
            _ => k.local_bbox(),
        }
    }

    /// Curves used for picking a leaf geometry (texts measured with their font).
    pub fn kind_pick_curves(&self, k: &EntityKind) -> Vec<Curve> {
        let frame = |c: [Point2; 4]| crate::geometry::points_to_segments(&[c[0], c[1], c[2], c[3], c[0]]);
        match k {
            EntityKind::Text(t) | EntityKind::AttDef(crate::entity::AttDef { text: t, .. }) => frame(self.text_frame(t).corners()),
            EntityKind::MText(m) => frame(self.mtext_frame(m).corners()),
            EntityKind::Leader(l) => {
                let mut v = crate::geometry::points_to_segments(&l.vertices);
                if let Some(m) = &l.text {
                    v.extend(frame(self.mtext_frame(m).corners()));
                }
                v
            }
            EntityKind::Tolerance(t) => self.tolerance_layout(t).lines.iter().map(|l| Curve::Segment { a: l[0], b: l[1] }).collect(),
            _ => k.pick_curves(),
        }
    }

    /// After a change of blocks or tables: the extents of the entities that depend on
    /// them (plain geometry does not, and may have millions of vertices).
    pub(crate) fn recompute_bboxes(&mut self) {
        let plain = |k: &EntityKind| {
            use EntityKind::*;
            matches!(k, Line(_) | Circle(_) | Arc(_) | Ellipse(_) | Polyline(_) | Point(_) | Spline(_) | Hatch(_) | Solid(_) | XLine(_) | Viewport(_))
        };
        let boxes: Vec<(EntityId, BBox)> =
            self.entities.values().filter(|e| !plain(&e.kind)).map(|e| (e.id, self.compute_bbox(e))).collect();
        self.bboxes.extend(boxes);
    }

    /// Visits the "leaf" geometries of an entity in world coordinates,
    /// recursively expanding blocks and dimensions.
    pub fn visit_world_kinds(
        &self,
        e: &Entity,
        xf: &Affine2,
        depth: u32,
        f: &mut dyn FnMut(&EntityKind),
    ) {
        if depth > 16 {
            return;
        }
        if e.invisible {
            return;
        }
        // Inside inserts, attribute definitions are replaced by the insert attributes.
        if depth > 0 && matches!(&e.kind, EntityKind::AttDef(a) if !a.constant) {
            return;
        }
        match &e.kind {
            EntityKind::Insert(ins) => {
                if let Some(block) = self.block(&ins.block) {
                    for r in 0..ins.rows.max(1) {
                        for c in 0..ins.columns.max(1) {
                            let local = ins.transform(block.base, c, r).then(xf);
                            for be in &block.entities {
                                self.visit_world_kinds(be, &local, depth + 1, f);
                            }
                        }
                    }
                } else {
                    let mut k = e.kind.clone();
                    k.transform(xf);
                    f(&k);
                }
                for a in &ins.attributes {
                    let mut k = EntityKind::Text(a.text.clone());
                    k.transform(xf);
                    f(&k);
                }
            }
            EntityKind::Dimension(d) => {
                if let Some(block) = self.block(&d.block) {
                    let local = d.block_transform.then(xf);
                    for be in &block.entities {
                        self.visit_world_kinds(be, &local, depth + 1, f);
                    }
                } else {
                    let mut k = e.kind.clone();
                    k.transform(xf);
                    f(&k);
                }
            }
            _ => {
                if *xf == Affine2::IDENTITY {
                    f(&e.kind);
                } else {
                    let mut k = e.kind.clone();
                    k.transform(xf);
                    f(&k);
                }
            }
        }
    }

    /// Geometric curves in world coordinates (blocks expanded).
    pub fn world_curves(&self, e: &Entity) -> Vec<Curve> {
        let mut out = Vec::new();
        self.visit_world_kinds(e, &Affine2::IDENTITY, 0, &mut |k| out.extend(k.curves()));
        out
    }

    /// Picking curves in world coordinates.
    pub fn pick_curves(&self, e: &Entity) -> Vec<Curve> {
        let mut out = Vec::new();
        self.visit_world_kinds(e, &Affine2::IDENTITY, 0, &mut |k| out.extend(self.kind_pick_curves(k)));
        out
    }

    /// Extents of the whole drawing (visible entities).
    pub fn extents(&self) -> BBox {
        self.entities
            .values()
            .filter(|e| self.is_visible(e))
            .fold(BBox::EMPTY, |acc, e| {
                let b = self.bbox_of(e.id);
                // XLINEs do not contribute to the extents.
                if matches!(e.kind, EntityKind::XLine(_)) { acc } else { acc.union(&b) }
            })
    }

    /// Visible entities whose extents intersect `area`.
    pub fn query(&self, area: &BBox) -> Vec<EntityId> {
        let mut index = self.index.0.lock().unwrap_or_else(|e| e.into_inner());
        // Stale index: updated with the changed entities when the log knows them.
        let fresh = match index.as_mut() {
            Some(i) if i.revision() == self.revision => true,
            Some(i) => self.changes_since(i.revision()).is_some_and(|ids| i.update(self, &ids)),
            None => false,
        };
        if !fresh {
            *index = Some(crate::spatial::SpatialIndex::build(self));
        }
        index.as_ref().map(|i| i.query(area)).unwrap_or_default()
    }

    /// Entity closest to the point within the tolerance (topmost objects win).
    pub fn pick(&self, p: Point2, tol: f64) -> Option<EntityId> {
        let area = BBox::new(p, p).inflate(tol);
        let mut best: Option<(f64, EntityId)> = None;
        for id in self.query(&area).into_iter().rev() {
            let e = &self.entities[&id];
            let d = self.distance_within(e, p, tol);
            if d <= tol && best.is_none_or(|(bd, _)| d < bd - 1e-12) {
                best = Some((d, id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// Distance of a point from an entity (0 if inside a text or a filled area).
    pub fn distance_to(&self, e: &Entity, p: Point2) -> f64 {
        self.distance_within(e, p, f64::INFINITY)
    }

    /// [`Document::distance_to`] when only distances up to `limit` matter (a larger one
    /// may come back as infinite).
    fn distance_within(&self, e: &Entity, p: Point2, limit: f64) -> f64 {
        let mut best = f64::INFINITY;
        self.visit_world_kinds(e, &Affine2::IDENTITY, 0, &mut |k| {
            match k {
                EntityKind::Text(_) | EntityKind::MText(_) => {
                    if self.kind_bbox(k).contains_point(p) {
                        // Approximation: for rotated texts use the real frame.
                        let curves = self.kind_pick_curves(k);
                        let pts: Vec<Point2> = curves.iter().filter_map(|c| c.start_point()).collect();
                        if point_in_polygon(p, &pts) {
                            best = 0.0;
                        }
                    }
                }
                EntityKind::Solid(s) => {
                    let q = [s.points[0], s.points[1], s.points[3], s.points[2]];
                    if point_in_polygon(p, &q) {
                        best = 0.0;
                    }
                }
                // Without building the curves: a contour line may have thousands.
                EntityKind::Polyline(pl) if !pl.vertices.iter().any(|v| v.bulge != 0.0) && pl.vertices.len() > 1 => {
                    for i in 0..pl.segment_count() {
                        let (a, b) = pl.segment(i);
                        let (a, b) = (a.pos, b.pos);
                        // Far segments: both ends on the same side, beyond the limit.
                        let (ax, bx, ay, by) = (a.x - p.x, b.x - p.x, a.y - p.y, b.y - p.y);
                        if (ax > limit && bx > limit) || (ax < -limit && bx < -limit) || (ay > limit && by > limit) || (ay < -limit && by < -limit) {
                            continue;
                        }
                        best = best.min(Curve::Segment { a, b }.distance_to(p));
                    }
                    return;
                }
                _ => {}
            }
            for c in self.kind_pick_curves(k) {
                best = best.min(c.distance_to(p));
            }
        });
        best
    }

    /// Window selection (entities fully inside).
    pub fn select_window(&self, area: &BBox) -> Vec<EntityId> {
        self.entities
            .values()
            .filter(|e| self.is_visible(e))
            .filter(|e| area.contains_box(&self.bbox_of(e.id)))
            .map(|e| e.id)
            .collect()
    }

    /// Crossing selection (entities touching or inside the rectangle).
    pub fn select_crossing(&self, area: &BBox) -> Vec<EntityId> {
        let c = area.corners();
        let edges = [
            Curve::Segment { a: c[0], b: c[1] },
            Curve::Segment { a: c[1], b: c[2] },
            Curve::Segment { a: c[2], b: c[3] },
            Curve::Segment { a: c[3], b: c[0] },
        ];
        self.query(area)
            .into_iter()
            .filter(|id| {
                let e = &self.entities[id];
                let bb = self.bbox_of(*id);
                if area.contains_box(&bb) {
                    return true;
                }
                // Without building the curves: a contour line may have thousands.
                if let EntityKind::Polyline(pl) = &e.kind
                    && pl.vertices.len() > 1
                    && pl.vertices.iter().all(|v| v.bulge == 0.0)
                {
                    return (0..pl.segment_count()).any(|i| {
                        let (a, b) = pl.segment(i);
                        segment_meets(area, a.pos, b.pos)
                    });
                }
                let curves = self.pick_curves(e);
                curves.iter().any(|cv| {
                    cv.start_point().is_some_and(|p| area.contains_point(p))
                        || edges.iter().any(|ed| !draftwork_geom::intersect::intersect(cv, ed, 1e-9).is_empty())
                }) || (curves.is_empty() && bb.intersects(area))
            })
            .collect()
    }

    // ---------------------------------------------------------------- history

    /// Opens a transaction (group of changes undone in a single step).
    pub fn begin(&mut self, name: &str) {
        if self.tx.is_none() {
            self.tx = Some(Transaction::new(name));
        }
    }

    pub fn in_transaction(&self) -> bool {
        self.tx.is_some()
    }

    /// Closes the current transaction storing it in the history.
    pub fn commit(&mut self) {
        self.update_associations();
        if let Some(tx) = self.tx.take() {
            if !tx.changes.is_empty() {
                self.history.push(tx);
            }
        }
    }

    /// Reverts the changes of the open transaction.
    pub fn rollback(&mut self) {
        if let Some(tx) = self.tx.take() {
            let changed: Vec<Option<EntityId>> = tx.changes.into_iter().rev().filter_map(|ch| self.apply_change(ch.inverse())).collect();
            self.touch_changes(&changed);
        }
    }

    pub(crate) fn record_groups(&mut self, before: Vec<crate::group::Group>) {
        if before != self.groups {
            let after = self.groups.clone();
            self.record(Change::Groups { before, after });
            // Nothing is drawn differently.
            self.touch_changes(&[]);
        }
    }

    fn record(&mut self, ch: Change) {
        if let Some(tx) = self.tx.as_mut() {
            tx.changes.push(ch);
        }
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Undoes the last transaction; returns its name.
    pub fn undo(&mut self) -> Option<String> {
        self.commit();
        let tx = self.history.undo()?.clone();
        let changed: Vec<Option<EntityId>> = tx.changes.iter().rev().filter_map(|ch| self.apply_change(ch.clone().inverse())).collect();
        self.refresh_after(&tx);
        self.touch_changes(&changed);
        Some(tx.name.clone())
    }

    /// Redoes the last undone transaction.
    pub fn redo(&mut self) -> Option<String> {
        self.commit();
        let tx = self.history.redo()?.clone();
        let changed: Vec<Option<EntityId>> = tx.changes.iter().filter_map(|ch| self.apply_change(ch.clone())).collect();
        self.refresh_after(&tx);
        self.touch_changes(&changed);
        Some(tx.name.clone())
    }

    /// After an undo or redo: the extents of the changed entities are already up to
    /// date, the others depend on tables and blocks only.
    fn refresh_after(&mut self, tx: &Transaction) {
        if tx.changes.iter().any(|c| matches!(c, Change::Tables { .. })) {
            self.recompute_bboxes();
        }
    }

    /// Applies a change; returns what it changed, as in the change log (`Some(None)` for
    /// a layer, `None` when nothing is drawn differently).
    fn apply_change(&mut self, ch: Change) -> Option<Option<EntityId>> {
        Some(match ch {
            Change::Groups { after, .. } => {
                self.groups = after;
                return None;
            }
            Change::Added { entity, index } => {
                let id = entity.id;
                self.bboxes.insert(id, self.compute_bbox(&entity));
                let idx = index.min(self.entities.len());
                self.entities.shift_insert(idx, id, Arc::new(entity));
                Some(id)
            }
            Change::Removed { entity, .. } => {
                self.entities.shift_remove(&entity.id);
                self.bboxes.remove(&entity.id);
                Some(entity.id)
            }
            Change::Modified { after, .. } => {
                let id = after.id;
                self.bboxes.insert(id, self.compute_bbox(&after));
                self.entities.insert(id, Arc::new(after));
                Some(id)
            }
            Change::Tables { after, .. } => {
                let t = (*after).clone();
                self.layers = t.layers;
                self.linetypes = t.linetypes;
                self.text_styles = t.text_styles;
                self.dim_styles = t.dim_styles;
                self.blocks = t.blocks;
                let h = &mut self.header;
                [h.current_layer, h.current_linetype, h.current_text_style, h.current_dim_style] = t.current;
                None
            }
            Change::Layer { name, after, .. } => {
                match after {
                    Some(l) => {
                        self.layers.insert(l);
                    }
                    None => {
                        self.layers.remove(&name);
                    }
                }
                None
            }
        })
    }

    /// Clears the history (e.g. after opening a file).
    pub fn clear_history(&mut self) {
        self.tx = None;
        self.history = History::default();
        self.modified = false;
    }
}

/// True if the segment touches the rectangle (separating axes).
fn segment_meets(r: &BBox, a: Point2, b: Point2) -> bool {
    if a.x.max(b.x) < r.min.x || a.x.min(b.x) > r.max.x || a.y.max(b.y) < r.min.y || a.y.min(b.y) > r.max.y {
        return false;
    }
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let side = |x: f64, y: f64| dx * (y - a.y) - dy * (x - a.x);
    let s = [side(r.min.x, r.min.y), side(r.max.x, r.min.y), side(r.max.x, r.max.y), side(r.min.x, r.max.y)];
    !(s.iter().all(|v| *v > 0.0) || s.iter().all(|v| *v < 0.0))
}

/// Point in polygon test (even-odd rule).
pub fn point_in_polygon(p: Point2, poly: &[Point2]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::{Circle, Line};

    fn line(a: (f64, f64), b: (f64, f64)) -> Entity {
        Entity::new(Line::new(Point2::new(a.0, a.1), Point2::new(b.0, b.1)))
    }

    #[test]
    fn undo_redo_add_erase() {
        let mut d = Document::new();
        d.begin("LINE");
        let id = d.add(line((0.0, 0.0), (10.0, 0.0)));
        d.commit();
        d.begin("ERASE");
        d.erase(id);
        d.commit();
        assert_eq!(d.entity_count(), 0);
        assert_eq!(d.undo().as_deref(), Some("ERASE"));
        assert_eq!(d.entity_count(), 1);
        assert_eq!(d.undo().as_deref(), Some("LINE"));
        assert_eq!(d.entity_count(), 0);
        d.redo();
        assert!(d.entity(id).is_some());
    }

    #[test]
    fn undo_preserves_draw_order() {
        let mut d = Document::new();
        let a = d.add(line((0.0, 0.0), (1.0, 0.0)));
        let b = d.add(line((0.0, 1.0), (1.0, 1.0)));
        let c = d.add(line((0.0, 2.0), (1.0, 2.0)));
        d.begin("ERASE");
        d.erase(b);
        d.commit();
        d.undo();
        let ids: Vec<_> = d.entities().map(|e| e.id).collect();
        assert_eq!(ids, vec![a, b, c]);
    }

    #[test]
    fn modify_and_undo() {
        let mut d = Document::new();
        let id = d.add(line((0.0, 0.0), (1.0, 0.0)));
        d.begin("MOVE");
        d.transform_entities(&[id], &Affine2::translation(Point2::new(5.0, 0.0)));
        d.commit();
        assert!((d.bbox_of(id).min.x - 5.0).abs() < 1e-12);
        d.undo();
        assert!(d.bbox_of(id).min.x.abs() < 1e-12);
    }

    #[test]
    fn window_vs_crossing() {
        let mut d = Document::new();
        let a = d.add(line((0.0, 0.0), (10.0, 0.0)));
        let b = d.add(Entity::new(Circle { center: Point2::new(20.0, 0.0), radius: 1.0 }));
        let area = BBox::new(Point2::new(5.0, -2.0), Point2::new(22.0, 2.0));
        assert_eq!(d.select_window(&area), vec![b]);
        let mut cross = d.select_crossing(&area);
        cross.sort();
        assert_eq!(cross, vec![a, b]);
    }

    #[test]
    fn pick_nearest() {
        let mut d = Document::new();
        let a = d.add(line((0.0, 0.0), (10.0, 0.0)));
        assert_eq!(d.pick(Point2::new(5.0, 0.05), 0.1), Some(a));
        assert_eq!(d.pick(Point2::new(5.0, 1.0), 0.1), None);
    }

    #[test]
    fn paper_space_extract_and_merge() {
        let mut d = Document::new();
        d.add(line((0.0, 0.0), (10.0, 0.0)));
        let mut b = Block::new("*Paper_Space", Point2::ZERO);
        b.entities.push(line((0.0, 0.0), (5.0, 5.0)));
        d.insert_block(b);
        d.layouts.push(crate::entity::Layout { name: "Layout1".into(), block: "*Paper_Space".into(), paper_width: 420.0, paper_height: 297.0, tab_order: 1 });
        let mut p = d.extract_space("*Paper_Space");
        assert_eq!(p.entity_count(), 1);
        assert!(p.block("*Paper_Space").is_none());
        p.begin("LINE");
        p.add(line((1.0, 1.0), (2.0, 2.0)));
        p.set_layer(crate::style::Layer::new("SHEET"));
        p.commit();
        d.merge_space("*Paper_Space", &p);
        assert_eq!(d.entity_count(), 1, "the model space is unchanged");
        assert_eq!(d.block("*Paper_Space").unwrap().entities.len(), 2);
        assert!(d.layers.get("SHEET").is_some());
        assert!(d.modified);
    }

    #[test]
    fn block_insert_bbox() {
        use crate::entity::Insert;
        let mut d = Document::new();
        let mut b = Block::new("SQUARE", Point2::ZERO);
        b.entities.push(line((0.0, 0.0), (1.0, 1.0)));
        d.insert_block(b);
        let mut ins = Insert::new("square", Point2::new(10.0, 10.0));
        ins.scale = Point2::new(2.0, 2.0);
        let id = d.add(Entity::new(ins));
        let bb = d.bbox_of(id);
        assert!(bb.min.approx_eq(Point2::new(10.0, 10.0), 1e-9));
        assert!(bb.max.approx_eq(Point2::new(12.0, 12.0), 1e-9));
    }
}

#[cfg(test)]
mod space_tests {
    use super::*;

    #[test]
    fn extracted_space_has_the_extents_of_plain_geometry() {
        let mut d = Document::new();
        let mut b = Block::new("*Paper_Space", Point2::ZERO);
        b.entities.push(Entity::new(crate::entity::Line::new(Point2::ZERO, Point2::new(7.0, 3.0))));
        d.insert_block(b);
        let s = d.extract_space("*Paper_Space");
        assert!(s.extents().max.approx_eq(Point2::new(7.0, 3.0), 1e-9));
        assert!(s.pick(Point2::new(7.0, 3.0), 0.1).is_some());
    }
}
