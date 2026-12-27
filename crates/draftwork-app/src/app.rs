// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Application state and main loop.

use crate::files::{self, Job, JobResult};
use crate::raster::RenderCache;
use crate::settings::DraftSettings;
use crate::view::View;
use crate::{canvas, cmdline, dialogs, plotdlg, ribbon, statusbar, theme};
use egui::{Event, Key};
use draftwork_commands::{Engine, InputMode, Request, default_registry};
use draftwork_core::{Document, EntityId, SnapHit};
use draftwork_geom::Point2;
use std::path::PathBuf;

/// Action postponed while waiting for the "save changes?" answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    New,
    /// Close the active drawing tab.
    Close,
    Open(Option<PathBuf>),
    Exit,
}

/// Grip drag: entity, grip index, original position.
#[derive(Clone, Copy, Debug)]
pub struct GripDrag {
    pub id: EntityId,
    pub index: usize,
    pub origin: Point2,
}

/// Text placed on the system clipboard when drawing objects are copied.
const CLIP_MARKER: &str = "Draftwork: objects on the clipboard";

pub struct DraftworkApp {
    pub doc: Document,
    pub engine: Engine,
    pub view: View,
    pub view_history: Vec<(Point2, f64)>,
    pub selection: Vec<EntityId>,
    pub settings: DraftSettings,
    pub cache: RenderCache,
    /// Text typed in the command line.
    pub input: String,
    pub input_history: Vec<String>,
    history_pos: Option<usize>,
    pub ribbon_tab: usize,
    pub show_layers: bool,
    /// The layer manager has the keyboard (Delete, Ctrl+A, arrows, F2): it was the last place clicked.
    pub layer_keys: bool,
    pub show_osnap: bool,
    pub show_text_window: bool,
    pub show_help: bool,
    pub show_options: bool,
    /// The About window.
    pub show_about: bool,
    pub show_dimstyle: bool,
    /// The Point Style window (DDPTYPE).
    pub show_point_style: bool,
    /// The Drawing Units window (UNITS).
    pub show_units: bool,
    /// The Field window of the FIELD command.
    pub field: Option<crate::fielddlg::FieldDialog>,
    pub show_insert: bool,
    pub block_palette: crate::blockpal::BlockPalette,
    /// Quick select dialog (open) and the last settings used.
    pub quick_select: Option<crate::qselect::QuickSelect>,
    /// Table being edited in the table editor.
    pub table_edit: Option<draftwork_core::EntityId>,
    /// Open attribute editor (ATTEDIT).
    pub att_edit: Option<crate::attedit::AttEdit>,
    pub text_edit: Option<crate::textedit::TextEdit>,
    /// Open block editor (BEDIT).
    pub block_edit: Option<crate::blockedit::BlockEdit>,
    pub last_quick_select: Option<crate::qselect::QuickSelect>,
    pub plot: Option<crate::plotdlg::PlotDialog>,
    /// Settings of the last plot ("<Previous plot>" page setup).
    pub last_plot: Option<crate::plotdlg::PlotDialog>,
    /// Plot dialog hidden while the user picks the plot window.
    pub plot_window_pick: Option<crate::plotdlg::PlotDialog>,
    /// Open drawings; the slot at `active_tab` is a placeholder for the live document.
    pub tabs: Vec<crate::tabs::DocSlot>,
    /// Active paper space layout (None = model space) and its view.
    pub active_layout: Option<usize>,
    pub paper_view: View,
    /// While a layout is active `doc` holds its paper space and the drawing with the
    /// model space is kept here (see `enter_layout`).
    pub model_doc: Option<Document>,
    /// Model edited through a layout viewport (MSPACE).
    pub mspace: Option<crate::mspace::MSpace>,
    /// The active viewport was deleted: back to paper space.
    pub mspace_lost: bool,
    /// Model view and render cache while a layout is active.
    pub model_view: View,
    pub model_cache: RenderCache,
    /// TrueType fonts of the text styles already looked for.
    pub fonts_tried: std::collections::HashSet<String>,
    /// The language the interface fonts were chosen for.
    pub fonts_lang: draftwork_i18n::Lang,
    pub active_tab: usize,
    pub untitled_counter: usize,
    pub autosaved_rev: u64,
    pub last_autosave: f64,
    /// Autosave files of previous sessions to offer for recovery.
    pub recovery: Vec<(PathBuf, std::time::SystemTime)>,
    applied_theme: (crate::settings::UiTheme, f32),
    /// Cursor in world coordinates (after snap/ortho) and raw cursor.
    pub cursor: Option<Point2>,
    pub raw_cursor: Option<Point2>,
    pub snap_hit: Option<SnapHit>,
    pub polar_track: Option<(Point2, f64)>,
    pub hover: Option<EntityId>,
    pub window_start: Option<Point2>,
    /// Screen position of a left button press on the drawing waiting for its
    /// release (selection: click or window drag).
    pub primary_press: Option<egui::Pos2>,
    pub profile: Option<Profile>,
    /// The drawing is drawn on the GPU (wgpu renderer).
    pub gpu: bool,
    pub scene: Option<std::sync::Arc<crate::gpu::Scene>>,
    /// Key of the base scene: epoch of the cache and the drawing style.
    pub scene_key: Option<crate::gpu::SceneKey>,
    /// Cache generation and full generation the base scene was built from.
    pub scene_gen: (u64, u64),
    /// Base scene being built in a background thread.
    pub scene_pending: Option<crate::gpu::PendingScene>,
    /// GPU scene of the entities edited since the base scene was built, and the
    /// parts of the base scene they hide.
    pub delta: Option<std::sync::Arc<crate::gpu::Scene>>,
    pub delta_generation: u64,
    pub hidden: std::sync::Arc<Vec<crate::gpu::Parts>>,
    pub hidden_ids: std::collections::HashSet<draftwork_core::EntityId>,
    /// GPU scene of the model seen through the layout viewports.
    pub model_scene: Option<std::sync::Arc<crate::gpu::Scene>>,
    pub model_scene_key: Option<crate::gpu::SceneKey>,
    /// GPU scene of the model space plot preview (light background).
    pub plot_scene: Option<std::sync::Arc<crate::gpu::Scene>>,
    pub plot_scene_key: Option<crate::gpu::SceneKey>,
    pub grip: Option<GripDrag>,
    /// The list of the visibility states, opened by the grip of a dynamic block (its
    /// reference and where on the screen).
    pub visibility_menu: Option<(EntityId, egui::Pos2)>,
    pub pending: Option<Pending>,
    /// Action to run once saving has finished.
    pub after_save: Option<Pending>,
    /// "Objects will be lost" dialog shown before saving over a file with objects
    /// Draftwork does not keep, and the answer that allows it.
    pub lossy_prompt: bool,
    pub lossy_ok: bool,
    /// The lists already accepted, by file: not asked again while they do not grow.
    pub lossy_accepted: Vec<(PathBuf, Vec<String>)>,
    /// What the save in progress leaves out.
    pub lost: Vec<String>,
    pub job: Option<Job>,
    pub zoom_extents_pending: bool,
    pub keymap: crate::keys::KeyMap,
    /// Index of the shortcut being re-assigned in the Options window.
    pub capturing_key: Option<usize>,
    pub macro_queue: std::collections::VecDeque<String>,
    /// Script (.scr) being run, and the end of its pause (DELAY).
    pub script: Option<draftwork_commands::script::Script>,
    script_pause: Option<std::time::Instant>,
    /// Folder of the last script run (relative names in it are looked for there).
    script_dir: Option<PathBuf>,
    macro_wait: Option<u64>,
    /// Saved (ribbon, properties) visibility while "clean screen" is active.
    clean_screen: Option<(bool, bool)>,
    /// One-shot object snap override chosen from the Shift+right-click menu.
    pub osnap_override: Option<u32>,
    /// Object snap tracking: acquired points, current alignment lines, hover timer.
    pub track_points: Vec<Point2>,
    pub track_lines: Vec<(Point2, f64)>,
    pub track_hover: Option<(Point2, f64, bool)>,
    /// Time of the current frame (seconds).
    pub now: f64,
    /// The open shortcut menu is the object snap menu (Shift+right click).
    pub context_osnap: bool,
    /// Selected tab of the Options window.
    pub options_tab: usize,
    /// Settings and keys when the options window opened (or at the last Apply), for Cancel.
    pub options_snapshot: Option<(crate::settings::DraftSettings, crate::keys::KeyMap)>,
    allow_close: bool,
    /// System title bar active in this session.
    native_titlebar: bool,
    last_title: String,
    /// A picture of the window for the documentation (see `shot.rs`).
    pub shot: Option<crate::shot::Shot>,
    /// New releases (see `update.rs`).
    pub updater: crate::update::Updater,
    /// The program to start once this one has closed: the version just installed.
    pub restart_into: Option<PathBuf>,
}

impl DraftworkApp {
    /// Works out the fields of the texts again (`saving`: their save date is now).
    pub fn update_fields(&mut self, file: Option<&std::path::Path>, saving: bool) {
        let mut ctx = draftwork_core::fields::FieldContext::new(file.or(self.doc.file_path.as_deref()));
        if saving {
            ctx.saved = Some(ctx.now);
        }
        ctx.layout = self.active_layout.and_then(|i| self.doc.layouts.get(i)).map_or_else(|| "Model".to_string(), |l| l.name.clone());
        if self.doc.update_fields(&ctx) > 0 {
            self.cache.invalidate();
        }
    }

    pub fn new(cc: &eframe::CreationContext<'_>, file: Option<PathBuf>) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let settings = DraftSettings::load();
        theme::apply(&cc.egui_ctx, settings.theme, settings.ui_scale);
        let applied = (settings.theme, settings.ui_scale);
        let settings_native = settings.native_titlebar;
        let keymap = crate::keys::KeyMap::load();
        let mut registry = default_registry();
        for (alias, cmd) in &keymap.aliases {
            registry.add_alias(alias, cmd);
        }
        let mut app = Self {
            doc: Document::new(),
            engine: Engine::new(registry),
            view: View::default(),
            view_history: vec![],
            selection: vec![],
            settings,
            cache: RenderCache::default(),
            input: String::new(),
            input_history: vec![],
            history_pos: None,
            ribbon_tab: 0,
            show_layers: false,
            layer_keys: false,
            show_osnap: false,
            show_text_window: false,
            show_help: false,
            show_options: false,
            show_about: false,
            show_dimstyle: false,
            show_point_style: false,
            show_units: false,
            field: None,
            show_insert: false,
            block_palette: Default::default(),
            quick_select: None,
            table_edit: None,
            att_edit: None,
            text_edit: None,
            block_edit: None,
            last_quick_select: None,
            plot: None,
            last_plot: None,
            plot_window_pick: None,
            tabs: vec![crate::tabs::DocSlot::default()],
            active_layout: None,
            paper_view: View::default(),
            model_doc: None,
            mspace: None,
            mspace_lost: false,
            model_view: View::default(),
            model_cache: RenderCache::default(),
            fonts_tried: Default::default(),
            fonts_lang: draftwork_i18n::lang(),
            active_tab: 0,
            untitled_counter: 1,
            autosaved_rev: 0,
            last_autosave: 0.0,
            // Pictures for the documentation show none of the user's own copies.
            recovery: if std::env::var_os("DRAFTWORK_SCREENSHOT").is_some() { vec![] } else { crate::tabs::orphan_autosaves() },
            applied_theme: applied,
            cursor: None,
            raw_cursor: None,
            snap_hit: None,
            polar_track: None,
            hover: None,
            window_start: None,
            primary_press: None,
            profile: Profile::from_env(),
            gpu: crate::gpu::init(cc) && std::env::var_os("DRAFTWORK_NO_GPU").is_none(),
            scene: None,
            scene_key: None,
            scene_gen: (0, 0),
            scene_pending: None,
            delta: None,
            delta_generation: 0,
            hidden: Default::default(),
            hidden_ids: Default::default(),
            model_scene: None,
            model_scene_key: None,
            plot_scene: None,
            plot_scene_key: None,
            grip: None,
            visibility_menu: None,
            pending: None,
            after_save: None,
            lossy_prompt: false,
            lossy_ok: false,
            lossy_accepted: vec![],
            lost: vec![],
            job: None,
            zoom_extents_pending: false,
            keymap,
            capturing_key: None,
            macro_queue: Default::default(),
            script: None,
            script_pause: None,
            script_dir: None,
            macro_wait: None,
            clean_screen: None,
            osnap_override: None,
            track_points: vec![],
            track_lines: vec![],
            track_hover: None,
            now: 0.0,
            context_osnap: false,
            options_tab: 0,
            options_snapshot: None,
            allow_close: false,
            native_titlebar: settings_native,
            last_title: String::new(),
            shot: crate::shot::Shot::from_env(),
            updater: Default::default(),
            restart_into: None,
        };
        crate::update::clean_up();
        // A picture in another language says everything in it, from the start.
        if let Some(l) = app.shot.as_ref().and_then(|s| s.language()) {
            app.settings.language = l;
            app.settings.apply_language();
        }
        app.doc.display_name = Some(t!("Drawing1.dxf").into());
        if let Some(f) = file {
            app.job = Some(files::open_async(f));
        }
        app
    }

    pub fn settings_native_titlebar(&self) -> bool {
        self.native_titlebar
    }

    /// Picking tolerance (half pickbox) in drawing units.
    pub fn pick_tol(&self) -> f64 {
        self.view.px(self.settings.pickbox as f64 / 2.0 + 1.0)
    }

    pub fn run_command(&mut self, name: &str) {
        self.grip = None;
        self.window_start = None;
        let tol = self.pick_tol();
        self.engine.run(name, &mut self.doc, &mut self.selection, tol);
        self.input.clear();
    }

    /// Confirms the command line text.
    pub fn submit_input(&mut self) {
        let text = std::mem::take(&mut self.input);
        if !text.trim().is_empty() && !self.engine.is_active() {
            self.input_history.push(text.trim().to_string());
        }
        self.history_pos = None;
        let cursor = self.cursor.unwrap_or(self.view.center);
        let tol = self.pick_tol();
        if self.grip.is_some() && !self.engine.is_active() {
            // Coordinates typed while editing with a grip.
            if let Some(p) = draftwork_commands::coords::parse_point_in(&text, self.grip.map(|g| g.origin), &self.doc.header.ucs) {
                self.finish_grip(p);
            }
            return;
        }
        self.engine.text(&text, cursor, &mut self.doc, &mut self.selection, tol);
    }

    pub fn escape(&mut self) {
        if let Some(s) = self.script.take() {
            self.engine.print(tf!("Script \"{}\" stopped.", s.name));
        }
        let tol = self.pick_tol();
        if !self.input.is_empty() {
            self.input.clear();
        } else if self.engine.is_active() {
            self.engine.cancel(&mut self.doc, &mut self.selection, tol);
            self.selection.clear();
        } else if self.grip.is_some() || self.window_start.is_some() {
            self.grip = None;
            self.window_start = None;
        } else {
            self.selection.clear();
            self.engine.print("Command: *Cancel*");
        }
    }

    pub fn enter(&mut self) {
        if !self.input.is_empty() {
            self.submit_input();
            return;
        }
        let tol = self.pick_tol();
        self.engine.enter(&mut self.doc, &mut self.selection, tol);
    }

    pub fn finish_grip(&mut self, to: Point2) {
        // A grip of a parameter of a dynamic block.
        if let Some(g) = self.grip.filter(|g| g.index >= crate::grips::DYNAMIC) {
            self.grip = None;
            let Some(e) = self.doc.entity(g.id).cloned() else { return };
            let grips = self.doc.dynamic_grips(&e);
            if let Some(d) = grips.get(g.index - crate::grips::DYNAMIC)
                && let Some(v) = self.doc.grip_value(&e, d.node, to)
            {
                self.doc.begin("GRIP_STRETCH");
                let done = self.doc.set_parameter(g.id, d.node, v);
                self.doc.commit();
                if !done {
                    self.engine.print(t!("The block cannot have that value here: its actions are not all supported yet."));
                }
            }
            return;
        }
        if let Some(g) = self.grip.take() {
            if let Some(e) = self.doc.entity(g.id).cloned() {
                if let Some(k) = crate::grips::apply_grip(&e.kind, g.index, to) {
                    self.doc.begin("GRIP_STRETCH");
                    let is_dim = matches!(k, draftwork_core::EntityKind::Dimension(_));
                    self.doc.modify(g.id, |x| x.kind = k);
                    if is_dim {
                        self.doc.regenerate_dimension(g.id);
                        // A dragged definition point follows what it was dropped on.
                        if let Some(draftwork_core::EntityKind::Dimension(d)) = self.doc.entity(g.id).map(|e| e.kind.clone()) {
                            let before = match &e.kind {
                                draftwork_core::EntityKind::Dimension(b) => Some((b.def_point2, b.def_point3)),
                                _ => None,
                            };
                            let linear = !matches!(d.dim_type, draftwork_core::DimensionType::Radius | draftwork_core::DimensionType::Diameter);
                            if linear && before != Some((d.def_point2, d.def_point3)) && (!d.assoc.is_empty() || self.doc.header.dim_assoc) {
                                let refs = self.doc.find_references(&d);
                                self.doc.set_references(g.id, refs);
                            }
                        }
                    }
                    self.doc.commit();
                }
            }
        }
    }

    pub fn zoom_extents(&mut self) {
        if self.zoom_mspace_extents() {
            return;
        }
        self.push_view();
        let ext = self.doc.extents();
        if ext.is_empty() {
            self.view.center = Point2::new(210.0, 148.5);
        } else {
            self.view.fit(&ext);
        }
    }

    pub fn push_view(&mut self) {
        self.view_history.push((self.view.center, self.view.scale));
        if self.view_history.len() > 50 {
            self.view_history.remove(0);
        }
    }

    pub fn text_mode(&self) -> bool {
        self.engine.prompt().is_some_and(|p| p.spaces_in_text())
    }

    /// Loads a script: the file given (relative to the script being run or to the
    /// drawing), or one chosen in a window.
    fn start_script(&mut self, path: Option<String>) {
        let path = match path {
            Some(p) => {
                let mut p = PathBuf::from(p);
                if p.extension().is_none() {
                    p.set_extension("scr");
                }
                let base = self.script_dir.clone().or_else(|| self.doc.file_path.as_ref().and_then(|f| f.parent().map(|d| d.to_path_buf())));
                match base {
                    Some(dir) if p.is_relative() && !p.exists() => dir.join(p),
                    _ => p,
                }
            }
            None => {
                let mut d = rfd::FileDialog::new().set_title(t!("Select Script File")).add_filter(t!("Script"), &["scr", "txt"]);
                if let Some(dir) = self.doc.file_path.as_ref().and_then(|f| f.parent()) {
                    d = d.set_directory(dir);
                }
                let Some(p) = d.pick_file() else { return };
                p
            }
        };
        match std::fs::read(&path) {
            Ok(bytes) => {
                // UTF-8, or the Windows code page of older scripts.
                let text = String::from_utf8(bytes.clone()).unwrap_or_else(|_| bytes.iter().map(|b| *b as char).collect());
                let text = text.trim_start_matches('\u{feff}');
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.engine.print(tf!("Running script \"{}\" (Esc stops it).", name));
                self.script_dir = path.parent().map(|d| d.to_path_buf());
                self.script = Some(draftwork_commands::script::Script::new(&name, text));
                self.script_pause = None;
            }
            Err(e) => self.engine.print(tf!("Cannot read \"{}\": {}", path.display(), e)),
        }
    }

    /// Runs the script: its inputs as if typed, until a command asks the application for
    /// something (a zoom, a file, a pause), which is done before going on.
    fn step_script(&mut self, ctx: &egui::Context) {
        if self.script.is_none() {
            return;
        }
        if let Some(t) = self.script_pause {
            let now = std::time::Instant::now();
            if now < t {
                ctx.request_repaint_after(t - now);
                return;
            }
            self.script_pause = None;
        }
        if self.job.is_some() || self.pending.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
        for _ in 0..500 {
            let text = self.text_mode();
            let Some(tok) = self.script.as_mut().and_then(|s| s.next(text)) else {
                if let Some(s) = self.script.take() {
                    self.engine.print(tf!("Script \"{}\" finished.", s.name));
                }
                return;
            };
            let running = self.script.as_ref().map(|s| s.name.clone());
            self.input = tok;
            self.submit_input();
            // A script started by this one replaces it.
            if !self.engine.requests.is_empty() || self.script.as_ref().map(|s| s.name.clone()) != running {
                break;
            }
        }
        ctx.request_repaint();
    }

    /// Sets a new document (after opening or creating one).
    pub fn set_document(&mut self, doc: Document) {
        self.mspace = None;
        self.block_edit = None;
        self.engine.vars.block_editor = None;
        self.model_doc = None;
        self.doc = doc;
        self.active_layout = None;
        self.selection.clear();
        self.grip = None;
        self.window_start = None;
        self.view_history.clear();
        self.cache.invalidate();
        self.zoom_extents_pending = true;
        let tol = self.pick_tol();
        self.engine.cancel(&mut self.doc, &mut self.selection, tol);
    }

    fn handle_requests(&mut self, ctx: &egui::Context) {
        for r in self.engine.take_requests() {
            match r {
                Request::ZoomExtents => self.zoom_extents(),
                Request::ZoomWindow(b) => {
                    self.push_view();
                    self.view.fit(&b);
                }
                Request::ZoomScale(f) => {
                    self.push_view();
                    let c = self.view.rect.center();
                    self.view.zoom_at(c, f);
                }
                Request::ZoomCenter(p) => {
                    self.push_view();
                    self.view.center = p;
                }
                Request::ZoomPrevious => {
                    if let Some((c, s)) = self.view_history.pop() {
                        self.view.center = c;
                        self.view.scale = s;
                    }
                }
                Request::Regen => {
                    self.update_fields(None, false);
                    self.cache.invalidate();
                }
                Request::New => self.request_pending(Pending::New),
                Request::Open => self.request_pending(Pending::Open(None)),
                Request::Save => files::save(self, false),
                Request::SaveAs => files::save(self, true),
                Request::Close => self.request_pending(Pending::Close),
                Request::Exit => {
                    self.request_pending(Pending::Exit);
                    ctx.request_repaint();
                }
                Request::LayerManager => self.show_layers = true,
                Request::Properties => self.settings.show_properties = !self.settings.show_properties,
                Request::OsnapSettings => self.show_osnap = true,
                Request::Options => self.show_options = true,
                Request::About => self.show_about = true,
                Request::DimStyleManager => self.show_dimstyle = true,
                Request::WriteBlock { ids, base } => crate::blockdlg::write_block(self, &ids, base),
                Request::BlocksPalette => self.settings.show_blocks = !self.settings.show_blocks,
                Request::InsertDialog => self.show_insert = true,
                Request::ModelSpace => {
                    if !self.in_layout() {
                        self.engine.print("MSPACE works in a layout.");
                    } else if !self.in_mspace() && !self.enter_mspace(None) {
                        self.engine.print("No viewport in this layout: create one with MVIEW.");
                    }
                }
                Request::PaperSpace => self.exit_mspace(),
                Request::BlockEditor(name) => self.open_block_editor(&name),
                Request::BlockEditorSave => self.save_block_editor(),
                Request::BlockEditorClose(save) => self.close_block_editor(save),
                Request::XrefAttach => files::attach_xref(self),
                Request::ImageAttach => files::attach_image(self),
                Request::XrefReload => files::reload_xrefs(self),
                Request::TextEditor(id) => self.text_edit = crate::textedit::TextEdit::open(self, id),
                Request::AttributeEditor(id) => self.att_edit = crate::attedit::AttEdit::open(self, id),
                Request::PointStyle => self.show_point_style = true,
                Request::Units => self.show_units = true,
                Request::FieldDialog(object) => crate::fielddlg::request(self, object),
                Request::RunScript(path) => self.start_script(path),
                Request::Delay(ms) => self.script_pause = Some(std::time::Instant::now() + std::time::Duration::from_millis(ms)),
                Request::QuickSelect => self.quick_select = Some(self.last_quick_select.clone().unwrap_or_default()),
                Request::PlotDialog => self.plot = Some(crate::plotdlg::PlotDialog::open(self)),
                Request::Plot(area) => {
                    let dlg = match self.plot_window_pick.take() {
                        // Back from "Window<": keep the dialog settings, use the picked window.
                        Some(mut d) => {
                            if let draftwork_commands::PlotArea::Window(b) = area {
                                d.what = crate::plotdlg::WhatToPlot::Window;
                                d.window = Some(b);
                            }
                            d
                        }
                        None => crate::plotdlg::PlotDialog::with_area(self, area),
                    };
                    self.plot = Some(dlg);
                }
            }
        }
    }

    /// Runs an action that could lose unsaved changes.
    pub fn request_pending(&mut self, p: Pending) {
        let dirty = self.doc.modified && self.doc.entity_count() > 0;
        match p {
            // New and Open use a new tab: nothing is lost.
            Pending::New | Pending::Open(_) => self.do_pending(p),
            Pending::Close if dirty => self.pending = Some(p),
            Pending::Exit if dirty => self.pending = Some(p),
            Pending::Exit => match self.other_modified_tab() {
                Some(i) => {
                    self.switch_tab(i);
                    self.pending = Some(Pending::Exit);
                }
                None => self.do_pending(p),
            },
            _ => self.do_pending(p),
        }
    }

    pub fn do_pending(&mut self, p: Pending) {
        match p {
            Pending::New => {
                self.open_in_tab(Document::new());
                self.engine.print(tf!("New drawing: {}", self.doc.title()));
            }
            Pending::Close => self.close_active_tab(),
            Pending::Open(path) => {
                let path = path.or_else(files::pick_open);
                if let Some(path) = path {
                    self.job = Some(files::open_async(path));
                }
            }
            Pending::Exit => {
                // The current drawing has been handled: continue with the next modified one.
                self.doc.modified = false;
                match self.other_modified_tab() {
                    Some(i) => {
                        self.switch_tab(i);
                        self.pending = Some(Pending::Exit);
                    }
                    None => self.allow_close = true,
                }
            }
        }
    }

    /// Shortcut text for an action, e.g. "Ctrl+S" (empty if unbound).
    pub fn shortcut_label(&self, action: &str) -> String {
        self.keymap.bindings.iter().find(|(_, a)| a.eq_ignore_ascii_case(action)).map(|(c, _)| c.label()).unwrap_or_default()
    }

    /// Runs an action bound to a key or chosen from a menu (`@action` or command name).
    pub fn do_action(&mut self, action: &str) {
        match action {
            "@help" => self.show_help = !self.show_help,
            "@textwindow" => self.show_text_window = !self.show_text_window,
            "@toggle_osnap" => toggle(&mut self.settings.osnap, "Osnap", &mut self.engine),
            "@toggle_grid" => toggle(&mut self.settings.grid, "Grid", &mut self.engine),
            "@toggle_snap" => toggle(&mut self.settings.snap, "Snap", &mut self.engine),
            "@toggle_ortho" => {
                toggle(&mut self.settings.ortho, "Ortho", &mut self.engine);
                if self.settings.ortho {
                    self.settings.polar = false;
                }
            }
            "@toggle_polar" => {
                toggle(&mut self.settings.polar, "Polar", &mut self.engine);
                if self.settings.polar {
                    self.settings.ortho = false;
                }
            }
            "@toggle_dyn" => toggle(&mut self.settings.dynamic_input, "Input dinamico", &mut self.engine),
            "@toggle_otrack" => toggle(&mut self.settings.otrack, "Object tracking", &mut self.engine),
            "@toggle_lwt" => toggle(&mut self.settings.lineweight, "Lineweights", &mut self.engine),
            "@toggle_cmdline" => self.settings.show_cmdline = !self.settings.show_cmdline,
            "@toggle_ribbon" => self.settings.show_ribbon = !self.settings.show_ribbon,
            "@properties" => self.settings.show_properties = !self.settings.show_properties,
            "@options" => self.show_options = true,
            "@zoom_extents" => self.zoom_extents(),
            "@cleanscreen" => self.toggle_clean_screen(),
            "@selectall" => {
                if !self.engine.is_active() || self.engine.prompt().is_some_and(|p| p.mode == InputMode::Selection) {
                    self.selection = self.doc.entities().filter(|e| self.doc.is_visible(e)).map(|e| e.id).collect();
                }
            }
            "QSAVE" | "SAVE" => files::save(self, false),
            "SAVEAS" => files::save(self, true),
            "ERASE" => {
                // As in AutoCAD, Delete erases only the current selection.
                if !self.engine.is_active() && !self.selection.is_empty() {
                    self.run_command("ERASE");
                }
            }
            cmd => self.run_command(cmd),
        }
    }

    /// "Clean screen" (Ctrl+0): hides ribbon and palettes, a second press restores them.
    pub fn toggle_clean_screen(&mut self) {
        match self.clean_screen.take() {
            Some((ribbon, props)) => {
                self.settings.show_ribbon = ribbon;
                self.settings.show_properties = props;
            }
            None => {
                self.clean_screen = Some((self.settings.show_ribbon, self.settings.show_properties));
                self.settings.show_ribbon = false;
                self.settings.show_properties = false;
            }
        }
    }

    /// Starts a ribbon macro: tokens are typed in sequence, `\` waits for one user input.
    pub fn run_macro(&mut self, tokens: &[&str]) {
        self.macro_queue = tokens.iter().map(|s| s.to_string()).collect();
        self.macro_wait = None;
        self.step_macro();
    }

    /// Feeds pending macro tokens to the command engine.
    pub fn step_macro(&mut self) {
        let mut guard = 0;
        while let Some(tok) = self.macro_queue.front().cloned() {
            guard += 1;
            if guard > 32 {
                break;
            }
            if tok == "\\" {
                match self.macro_wait {
                    None => {
                        self.macro_wait = Some(self.engine.inputs);
                        return;
                    }
                    Some(n) if self.engine.inputs > n => {
                        self.macro_wait = None;
                        self.macro_queue.pop_front();
                        continue;
                    }
                    Some(_) => return,
                }
            }
            self.macro_queue.pop_front();
            if self.engine.is_active() {
                self.input = tok;
                self.submit_input();
            } else {
                self.run_command(&tok);
            }
            if !self.engine.is_active() {
                self.macro_queue.clear();
                return;
            }
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        // Modal dialogs handle their own keys.
        if self.pending.is_some() {
            return;
        }
        // Objects put on the clipboard by a command: Ctrl+V pastes them.
        if std::mem::take(&mut self.engine.vars.clipboard_new) {
            ctx.copy_text(CLIP_MARKER.to_string());
        }
        let events = ctx.input(|i| i.events.clone());
        let typing_elsewhere = ctx.egui_wants_keyboard_input();
        for ev in events {
            match ev {
                Event::Key { key, pressed: true, modifiers, .. } => {
                    // Capture of a new shortcut from the Options window.
                    if let Some(idx) = self.capturing_key {
                        if !matches!(key, Key::Escape) {
                            if let Some(b) = self.keymap.bindings.get_mut(idx) {
                                b.0 = crate::keys::Combo { ctrl: modifiers.command, shift: modifiers.shift, alt: modifiers.alt, key };
                            }
                        }
                        self.capturing_key = None;
                        continue;
                    }
                    // Keys of the layer list, while it is the last place clicked.
                    if self.show_layers && self.layer_keys && (matches!(key, Key::Delete | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::F2) || (key == Key::A && modifiers.command)) {
                        continue;
                    }
                    let has_mod = modifiers.command || modifiers.alt;
                    if typing_elsewhere && !has_mod && !matches!(key, Key::F1 | Key::F2 | Key::F3 | Key::F4 | Key::F5 | Key::F6 | Key::F7 | Key::F8 | Key::F9 | Key::F10 | Key::F11 | Key::F12) {
                        continue;
                    }
                    if let Some(action) = self.keymap.action_for(key, &modifiers).map(str::to_string) {
                        self.do_action(&action);
                        continue;
                    }
                    if typing_elsewhere || has_mod {
                        continue;
                    }
                    match key {
                        Key::Enter => self.enter(),
                        Key::Escape => self.escape(),
                        Key::Backspace => {
                            self.input.pop();
                        }
                        Key::ArrowUp | Key::ArrowDown => {
                            if self.input_history.is_empty() {
                                continue;
                            }
                            let n = self.input_history.len();
                            let pos = match (self.history_pos, key) {
                                (None, Key::ArrowUp) => n - 1,
                                (Some(p), Key::ArrowUp) => p.saturating_sub(1),
                                (Some(p), _) => (p + 1).min(n - 1),
                                (None, _) => continue,
                            };
                            self.history_pos = Some(pos);
                            self.input = self.input_history[pos].clone();
                        }
                        _ => {}
                    }
                }
                _ if typing_elsewhere || self.capturing_key.is_some() => {}
                Event::Text(t) => {
                    for ch in t.chars() {
                        // Space acts as Enter (and repeats the last command), except in text input.
                        if ch == ' ' && !self.text_mode() && self.settings.space_is_enter {
                            self.enter();
                        } else {
                            self.input.push(ch);
                        }
                    }
                }
                Event::Paste(t) => {
                    // Our own clipboard marker: paste the copied drawing objects.
                    if t == CLIP_MARKER && self.engine.vars.clipboard.is_some() {
                        // Ctrl+Shift+V: as a block.
                        let block = ctx.input(|i| i.modifiers.shift);
                        self.run_command(if block { "PASTEBLOCK" } else { "PASTECLIP" });
                    } else {
                        self.input.push_str(t.trim_end_matches(['\r', '\n']));
                    }
                }
                Event::Copy | Event::Cut => {
                    let cut = matches!(ev, Event::Cut);
                    if !self.engine.is_active() && !self.selection.is_empty() {
                        self.run_command(if cut { "CUTCLIP" } else { "COPYCLIP" });
                        ctx.copy_text(CLIP_MARKER.to_string());
                    }
                }
                _ => {}
            }
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let t = format!("Draftwork — {}{}", self.doc.title(), if self.doc.modified { " *" } else { "" });
        if t != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone()));
            self.last_title = t;
        }
    }

    fn poll_job(&mut self) {
        let Some(job) = &self.job else { return };
        let Some(result) = job.try_take() else { return };
        self.job = None;
        match result {
            JobResult::Opened(doc, summary) => {
                self.open_in_tab(*doc);
                self.engine.print(summary);
            }
            JobResult::Saved(path, how) => {
                draftwork_dwg::rebase_xrefs(&mut self.doc, &path);
                self.doc.file_path = Some(path);
                self.doc.modified = false;
                self.engine.print(how);
                crate::files::report_dropped(self);
                if let Some(p) = self.after_save.take() {
                    self.do_pending(p);
                }
            }
            JobResult::Message(m) => self.engine.print(m),
            JobResult::Error(e) => self.engine.print(tf!("Error: {}", e)),
        }
    }
}

fn toggle(v: &mut bool, name: &str, engine: &mut Engine) {
    *v = !*v;
    engine.print(format!("<{} {}>", t!(name), if *v { t!("on") } else { t!("off") }));
}

impl eframe::App for DraftworkApp {
    fn on_exit(&mut self) {
        if self.shot.is_some() {
            return;
        }
        self.settings.save();
        self.clear_autosaves();
        if let Some(exe) = self.restart_into.take() {
            let _ = std::process::Command::new(exe).spawn();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.settings.apply_language();
        if self.fonts_lang != draftwork_i18n::lang() {
            // Another script first; the fonts of the drawing are loaded again.
            self.fonts_lang = draftwork_i18n::lang();
            crate::theme::install_fonts(&ctx);
            self.fonts_tried.clear();
        }
        crate::theme::load_document_fonts(&ctx, &self.doc, &mut self.fonts_tried);
        self.poll_job();
        // "Window<" of the plot dialog cancelled: show the dialog again.
        if self.plot_window_pick.is_some() && !self.engine.is_active() {
            self.plot = self.plot_window_pick.take();
        }

        // Window closing: ask to save if needed.
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            self.request_pending(Pending::Exit);
            if !self.allow_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
        if self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        if self.applied_theme != (self.settings.theme, self.settings.ui_scale) {
            self.applied_theme = (self.settings.theme, self.settings.ui_scale);
            theme::apply(&ctx, self.settings.theme, self.settings.ui_scale);
        }
        self.now = ctx.input(|i| i.time);
        if !self.engine.is_active() && self.grip.is_none() {
            self.track_points.clear();
        }
        self.handle_keys(&ctx);
        if !self.macro_queue.is_empty() {
            self.step_macro();
        }
        self.step_script(&ctx);

        let t0 = std::time::Instant::now();
        crate::appbar::show(self, ui);
        ribbon::show(self, ui);
        crate::blockedit::show_bar(self, ui);
        if self.settings.show_statusbar {
            statusbar::show(self, ui);
        }
        if self.settings.show_cmdline {
            cmdline::show(self, ui);
        }
        if self.settings.show_properties {
            dialogs::properties_panel(self, ui);
        }
        crate::blockpal::show(self, ui);
        let t1 = std::time::Instant::now();
        canvas::show(self, ui);
        let t2 = std::time::Instant::now();
        dialogs::windows(self, &ctx);
        plotdlg::show(self, &ctx);
        crate::blockdlg::show(self, &ctx);
        crate::qselect::show(self, &ctx);
        crate::tabledlg::show(self, &ctx);
        crate::pointstyle::show(self, &ctx);
        crate::unitsdlg::show(self, &ctx);
        crate::fielddlg::show(self, &ctx);
        crate::attedit::show(self, &ctx);
        crate::textedit::show(self, &ctx);
        crate::tabs::show_recovery(self, &ctx);
        if self.shot.is_none() {
            self.autosave_tick();
        }
        crate::shot::tick(self, &ctx);
        crate::update::tick(self, &ctx);
        crate::update::window(self, &ctx);
        if !self.native_titlebar {
            ribbon::resize_borders(&ctx);
        }

        self.handle_requests(&ctx);
        self.update_title(&ctx);
        if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        // DRAFTWORK_PROFILE_LAYOUT: the first layout (model through the viewports).
        if self.profile.is_some() && !self.in_layout() && !self.doc.layouts.is_empty() && self.doc.entity_count() > 0 && std::env::var_os("DRAFTWORK_PROFILE_LAYOUT").is_some() {
            self.enter_layout(0);
        }
        if let Some(p) = self.profile.as_mut() {
            // DRAFTWORK_PROFILE_EDIT: the largest entity moved by half its size, back and
            // forth every frame (edit cost; a still frame shows it at one place only).
            if std::env::var_os("DRAFTWORK_PROFILE_EDIT").is_some() && p.edit.is_none_or(|(id, _)| self.doc.entity(id).is_none()) {
                p.edit = self.doc.entities().map(|e| (e.id, self.doc.bbox_of(e.id).width())).filter(|(_, w)| w.is_finite()).max_by(|a, b| a.1.total_cmp(&b.1));
            }
            if std::env::var_os("DRAFTWORK_PROFILE_EDIT").is_some()
                && let Some((id, w)) = p.edit
            {
                let dx = if p.frames % 2 == 0 { w / 2.0 } else { -w / 2.0 };
                self.doc.transform_entities(&[id], &draftwork_geom::Affine2::translation(draftwork_geom::Vec2::new(dx, 0.0)));
            }
            // DRAFTWORK_PROFILE_VIEW="x,y,scale": a fixed view (center, pixels per unit).
            if let Some(v) = std::env::var("DRAFTWORK_PROFILE_VIEW").ok().filter(|_| self.doc.entity_count() > 0) {
                let n: Vec<f64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if let [x, y, k] = n[..] {
                    self.view.center = draftwork_geom::Point2::new(x, y);
                    self.view.scale = k;
                }
            }
            // DRAFTWORK_PROFILE_SELECT: the whole drawing selected (highlight cost).
            if self.selection.is_empty() && std::env::var_os("DRAFTWORK_PROFILE_SELECT").is_some() {
                self.selection = self.doc.entities().map(|e| e.id).collect();
            }
            // Every report, zoom in by 2 at the center (6 levels, then back).
            // DRAFTWORK_PROFILE_NOZOOM: the view stays still.
            if p.frame(t1 - t0, t2 - t1, t2.elapsed(), self.doc.entity_count()) && std::env::var_os("DRAFTWORK_PROFILE_NOZOOM").is_none() {
                let c = self.view.rect.center();
                if p.reports % 6 == 0 {
                    self.zoom_extents();
                } else {
                    self.view.zoom_at(c, 2.0);
                }
            }
            ctx.request_repaint();
        }
    }
}

/// Appends a line to the profile file.
pub fn profile_note(line: &str) {
    let path = std::env::temp_dir().join("draftwork_profile.txt");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        use std::io::Write;
        let _ = writeln!(f, "{line}");
    }
}

/// Frame timing written to `%TEMP%/draftwork_profile.txt` when the environment
/// variable DRAFTWORK_PROFILE is set (the drawing is repainted continuously).
#[derive(Default)]
pub struct Profile {
    frames: u32,
    panels: f64,
    canvas: f64,
    rest: f64,
    last: Option<std::time::Instant>,
    interval: f64,
    worst: f64,
    reports: u32,
    /// Entity moved by DRAFTWORK_PROFILE_EDIT and its width (chosen once).
    edit: Option<(draftwork_core::EntityId, f64)>,
}

impl Profile {
    pub fn from_env() -> Option<Self> {
        std::env::var_os("DRAFTWORK_PROFILE").map(|_| Self::default())
    }

    /// Adds a frame; true when a report was written.
    fn frame(&mut self, panels: std::time::Duration, canvas: std::time::Duration, rest: std::time::Duration, entities: usize) -> bool {
        let now = std::time::Instant::now();
        if let Some(l) = self.last {
            let dt = (now - l).as_secs_f64() * 1000.0;
            self.interval += dt;
            self.worst = self.worst.max(dt);
        }
        self.last = Some(now);
        self.frames += 1;
        self.panels += panels.as_secs_f64() * 1000.0;
        self.canvas += canvas.as_secs_f64() * 1000.0;
        self.rest += rest.as_secs_f64() * 1000.0;
        if self.frames == 120 {
            let n = self.frames as f64;
            let line = format!(
                "[{entities} ent, zoom step {}] frame {:.2} ms (worst {:.2}) | panels {:.2} | canvas {:.2} | windows {:.2}\n",
                self.reports % 6,
                self.interval / (n - 1.0),
                self.worst,
                self.panels / n,
                self.canvas / n,
                self.rest / n
            );
            let path = std::env::temp_dir().join("draftwork_profile.txt");
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                use std::io::Write;
                let _ = f.write_all(line.as_bytes());
            }
            *self = Self { last: self.last, reports: self.reports + 1, edit: self.edit, ..Default::default() };
            return true;
        }
        false
    }
}
