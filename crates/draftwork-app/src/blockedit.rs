// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Block editor (BEDIT): the entities of a block definition are edited as a drawing
//! of their own, with the block base point at the origin.
//!
//! As for layouts, while the editor is open `app.doc` holds the block contents (see
//! `Document::extract_space`), so every command, selection, snap and undo works on
//! them; the drawing is kept in the editor state and the block is stored back with
//! BSAVE or when closing.

use crate::app::DraftworkApp;
use crate::theme;
use crate::view::View;
use egui::{Frame, Margin, RichText, Ui};
use draftwork_core::Document;
use draftwork_geom::{Affine2, Point2};

/// State of the open block editor.
pub struct BlockEdit {
    pub name: String,
    /// The drawing that contains the block.
    pub outer: Document,
    pub outer_view: View,
    /// The objects of the block as stored, by their places in it.
    pub origin: Vec<draftwork_core::EntityId>,
}

/// Stores the edited contents in block `name` of `outer` (base point at the origin)
/// and updates the attributes of its inserts and the dimensions tied to its objects
/// (`origin`: the objects of the block as it was, by their places).
fn store(outer: &mut Document, name: &str, edited: &Document, origin: &[draftwork_core::EntityId]) {
    outer.merge_space(name, edited);
    let now: Vec<_> = edited.entities().map(|e| e.id).collect();
    let places: Vec<Option<usize>> = origin.iter().map(|o| now.iter().position(|i| i == o)).collect();
    let mut b = outer.block(name).cloned().unwrap_or_else(|| draftwork_core::Block::new(name, Point2::ZERO));
    b.base = Point2::ZERO;
    outer.insert_block(b);
    outer.block_edited(name, &places);
    let updated = outer.synced_inserts(name);
    if !updated.is_empty() {
        outer.begin("ATTSYNC");
        for e in updated {
            outer.replace(e.id, e);
        }
        outer.commit();
    }
}

impl DraftworkApp {
    /// True while the block editor is open.
    pub fn in_block_editor(&self) -> bool {
        self.block_edit.is_some()
    }

    /// The drawing with the block being edited stored back (for saving and plotting).
    pub fn outer_with_block(&self) -> Option<Document> {
        let st = self.block_edit.as_ref()?;
        let mut d = st.outer.clone();
        store(&mut d, &st.name, &self.doc, &st.origin);
        d.file_path = st.outer.file_path.clone();
        d.display_name = st.outer.display_name.clone();
        d.modified = self.doc.modified;
        Some(d)
    }

    /// A block is being edited in place: says so.
    pub fn refedit_open(&mut self) -> bool {
        let open = self.doc.refedit.is_some();
        if open {
            self.engine.print("A block is already being edited in place: REFCLOSE ends it.");
        }
        open
    }

    /// Opens the block editor on `name` (a new empty block is created when missing).
    pub fn open_block_editor(&mut self, name: &str) {
        if self.in_block_editor() || self.refedit_open() {
            return;
        }
        if self.doc.block(name).is_some_and(|b| b.xref.is_some()) {
            self.engine.print("References are edited in their own drawing.");
            return;
        }
        self.leave_layout();
        let tol = self.pick_tol();
        self.engine.cancel(&mut self.doc, &mut self.selection, tol);
        if self.doc.block(name).is_none() {
            self.doc.insert_block(draftwork_core::Block::new(name, Point2::ZERO));
            self.engine.print(tf!("New block \"{}\".", name));
        }
        let base = self.doc.block(name).map(|b| b.base).unwrap_or(Point2::ZERO);
        let mut ed = self.doc.extract_space(name);
        // The base point goes to the origin, as in AutoCAD.
        let ids: Vec<_> = ed.entities().map(|e| e.id).collect();
        ed.transform_entities(&ids, &Affine2::translation(Point2::ZERO - base));
        ed.clear_history();
        // The editor document carries the "modified" state of the whole drawing.
        ed.modified = self.doc.modified;
        ed.display_name = Some(tf!("Block Editor - {}", name).to_string());
        let outer = std::mem::replace(&mut self.doc, ed);
        self.block_edit = Some(BlockEdit { name: name.to_string(), outer, outer_view: self.view, origin: ids });
        self.engine.vars.block_editor = Some(name.to_string());
        self.selection.clear();
        self.grip = None;
        self.cache.invalidate();
        self.zoom_extents();
        self.engine.print(tf!("Block editor: \"{}\". BSAVE saves the block, BCLOSE closes the editor.", name));
    }

    /// Stores the block being edited (BSAVE).
    pub fn save_block_editor(&mut self) {
        let Some(st) = self.block_edit.as_mut() else { return };
        store(&mut st.outer, &st.name, &self.doc, &st.origin);
        st.origin = self.doc.entities().map(|e| e.id).collect();
        st.outer.modified = self.doc.modified;
        self.engine.print(tf!("Block \"{}\" saved.", st.name));
    }

    /// Closes the block editor, storing the block when `save` is true (BCLOSE).
    pub fn close_block_editor(&mut self, save: bool) {
        if save {
            self.save_block_editor();
        }
        let modified = self.doc.modified;
        let Some(mut st) = self.block_edit.take() else { return };
        st.outer.modified = modified;
        let tol = self.pick_tol();
        self.engine.cancel(&mut self.doc, &mut self.selection, tol);
        self.doc = st.outer;
        let rect = self.view.rect;
        self.view = st.outer_view;
        self.view.rect = rect;
        self.engine.vars.block_editor = None;
        self.selection.clear();
        self.grip = None;
        self.cache.invalidate();
    }
}

/// Contextual bar shown while the block editor is open.
pub fn show_bar(app: &mut DraftworkApp, ui: &mut Ui) {
    if let Some(name) = app.doc.refedit.as_ref().map(|r| r.block.clone()) {
        let c = theme::ui(app.settings.theme);
        egui::Panel::top("refedit_bar")
            .resizable(false)
            .frame(Frame::NONE.fill(theme::ACCENT.gamma_multiply(0.35)).inner_margin(Margin::symmetric(10, 4)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tf!("Editing in place: {}", name)).strong().color(c.text));
                    ui.separator();
                    if ui.button(t!("Save Block")).on_hover_text("REFCLOSE").clicked() {
                        app.run_macro(&["REFCLOSE", "S"]);
                    }
                    if ui.button(t!("Discard changes")).on_hover_text("REFCLOSE").clicked() {
                        app.run_macro(&["REFCLOSE", "D"]);
                    }
                });
            });
    }
    let Some(name) = app.block_edit.as_ref().map(|s| s.name.clone()) else { return };
    let c = theme::ui(app.settings.theme);
    egui::Panel::top("block_editor_bar")
        .resizable(false)
        .frame(Frame::NONE.fill(theme::ACCENT.gamma_multiply(0.35)).inner_margin(Margin::symmetric(10, 4)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tf!("Block Editor: {}", name)).strong().color(c.text));
                ui.separator();
                if ui.button(t!("Define Attribute")).on_hover_text("ATTDEF").clicked() {
                    app.run_command("ATTDEF");
                }
                if ui.button(t!("Save Block")).on_hover_text("BSAVE").clicked() {
                    app.save_block_editor();
                }
                if ui.button(t!("Close Block Editor")).on_hover_text("BCLOSE").clicked() {
                    app.run_command("BCLOSE");
                }
            });
        });
}
