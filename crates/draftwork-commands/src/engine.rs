// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Command engine: registry, context, prompt/input loop.

use crate::coords::{parse_number, parse_point_in};
use crate::prompt::{Input, InputMode, Prompt, Step};
use draftwork_core::{Document, Entity, EntityId};
use draftwork_geom::{BBox, Point2, deg_to_rad};
use std::collections::HashMap;

/// Actions a command asks the application to perform (view, files, windows).
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    ZoomExtents,
    ZoomWindow(BBox),
    ZoomScale(f64),
    ZoomPrevious,
    ZoomCenter(Point2),
    Regen,
    New,
    Open,
    Save,
    SaveAs,
    Close,
    Exit,
    LayerManager,
    Properties,
    OsnapSettings,
    Options,
    /// The window with the version, the license and the links of the program (ABOUT).
    About,
    DimStyleManager,
    /// Open the plot dialog (PLOT).
    PlotDialog,
    /// Plot area picked on the command line (-PLOT, or the dialog's Window< button).
    Plot(PlotArea),
    /// Write the given objects to a DXF file (WBLOCK).
    WriteBlock { ids: Vec<EntityId>, base: Point2 },
    /// Show or hide the blocks palette.
    BlocksPalette,
    /// Open the block insertion dialog.
    InsertDialog,
    /// Open the quick select dialog (QSELECT).
    QuickSelect,
    /// Open the Point Style window (DDPTYPE).
    PointStyle,
    /// Open the Drawing Units window (UNITS).
    Units,
    /// Run a script (.scr): the file typed, or one chosen in a window (SCRIPT).
    RunScript(Option<String>),
    /// Pause the script being run, in milliseconds (DELAY).
    Delay(u64),
    /// Open the attribute editor of a block reference (ATTEDIT).
    AttributeEditor(EntityId),
    /// Attach an external reference (XATTACH) and reload them all (XREF Reload).
    XrefAttach,
    XrefReload,
    /// Choose an image file to attach (IMAGEATTACH).
    ImageAttach,
    /// Edit a text in place (TEXTEDIT).
    TextEditor(EntityId),
    /// Edit the model through a viewport of the active layout (MSPACE).
    ModelSpace,
    /// Back to the paper space of the layout (PSPACE).
    PaperSpace,
    /// Open the block editor on a block, created when missing (BEDIT).
    BlockEditor(String),
    /// Store the block being edited (BSAVE).
    BlockEditorSave,
    /// Leave the block editor, saving the block when true (BCLOSE).
    BlockEditorClose(bool),
    /// Open the Field window (FIELD), with the object picked for it.
    FieldDialog(Option<EntityId>),
}

/// Area chosen in the PLOT command.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlotArea {
    Extents,
    Display,
    Window(BBox),
}

/// Session variables kept between commands.
#[derive(Clone, Debug)]
pub struct Vars {
    pub offset_dist: Option<f64>,
    pub polygon_sides: u32,
    pub polygon_inscribed: bool,
    pub text_rotation: f64,
    pub circle_radius: f64,
    pub pline_width: f64,
    pub chamfer_d1: f64,
    pub chamfer_d2: f64,
    pub array_rows: u32,
    pub array_cols: u32,
    pub array_row_dist: f64,
    pub array_col_dist: f64,
    pub array_count: u32,
    pub hatch_pattern: String,
    /// GRADIENT: the next hatches are gradients, with these colours.
    pub gradient_on: bool,
    pub gradient: draftwork_core::entity::Gradient,
    pub hatch_scale: f64,
    pub hatch_angle: f64,
    /// Last dimension created (for DIMCONTINUE / DIMBASELINE).
    pub last_dim: Option<EntityId>,
    pub last_block: Option<String>,
    /// Block open in the block editor (set by the application).
    pub block_editor: Option<String>,
    pub insert_scale: f64,
    pub insert_rotation: f64,
    pub lengthen_value: f64,
    /// Clipboard shared by all open drawings.
    pub clipboard: Option<crate::clipboard::Clip>,
    /// Set when a command puts objects on the clipboard (the application then marks the
    /// system clipboard, so that Ctrl+V pastes them).
    pub clipboard_new: bool,
    /// Paper space being edited: sheet size and model extents (set by the application;
    /// `None` in the model space).
    pub paper: Option<PaperInfo>,
    /// DONUT inside and outside diameters.
    pub donut: (f64, f64),
    /// REVCLOUD arc length.
    pub revcloud_arc: f64,
    /// TABLE columns and data rows.
    /// Layers turned off by LAYISO.
    pub isolated: Vec<String>,
    /// The UCSs before the last changes (UCS Previous).
    pub ucs_previous: Vec<draftwork_core::Ucs>,
    /// Picking an object selects its groups (PICKSTYLE).
    pub pick_groups: bool,
    /// Reference just defined, that XATTACH places.
    pub placing_xref: Option<String>,
    /// Image file chosen for IMAGEATTACH: path as stored, width and height in pixels.
    pub placing_image: Option<(String, f64, f64)>,
    /// Segment length of SKETCH (0: the pickbox).
    pub sketch_increment: f64,
    pub table_size: (usize, usize),
}

/// Data of the active layout used by MVIEW.
#[derive(Clone, Copy, Debug)]
pub struct PaperInfo {
    pub width: f64,
    pub height: f64,
    pub model_extents: BBox,
}

impl Default for Vars {
    fn default() -> Self {
        Self {
            offset_dist: None,
            polygon_sides: 4,
            polygon_inscribed: true,
            text_rotation: 0.0,
            circle_radius: 10.0,
            pline_width: 0.0,
            chamfer_d1: 0.0,
            chamfer_d2: 0.0,
            array_rows: 3,
            array_cols: 4,
            array_row_dist: 10.0,
            array_col_dist: 10.0,
            array_count: 6,
            hatch_pattern: "ANSI31".into(),
            gradient_on: false,
            // As AutoCAD: blue to yellow, linear.
            gradient: draftwork_core::entity::Gradient {
                name: "LINEAR".into(),
                color1: draftwork_core::color::Rgb(0, 0, 255),
                color2: draftwork_core::color::Rgb(255, 255, 0),
                angle: 0.0,
                shift: 0.0,
                one_color: false,
                tint: 1.0,
            },
            hatch_scale: 1.0,
            hatch_angle: 0.0,
            last_dim: None,
            last_block: None,
            block_editor: None,
            insert_scale: 1.0,
            insert_rotation: 0.0,
            lengthen_value: 10.0,
            clipboard: None,
            clipboard_new: false,
            paper: None,
            donut: (0.5, 1.0),
            revcloud_arc: 15.0,
            isolated: vec![],
            ucs_previous: vec![],
            pick_groups: true,
            placing_xref: None,
            placing_image: None,
            sketch_increment: 0.0,
            table_size: (5, 3),
        }
    }
}

impl Vars {
    /// The objects selected by picking `ids`: whole groups, unless PICKSTYLE is off.
    pub fn expand_groups(&self, doc: &Document, ids: Vec<EntityId>) -> Vec<EntityId> {
        if self.pick_groups { doc.with_groups(ids) } else { ids }
    }
}

/// Context passed to the commands.
pub struct Ctx<'a> {
    pub doc: &'a mut Document,
    /// Current selection set (pre-selection or collected by the command).
    pub selection: &'a mut Vec<EntityId>,
    pub requests: &'a mut Vec<Request>,
    pub vars: &'a mut Vars,
    out: &'a mut Vec<String>,
    /// Picking tolerance in drawing units (pickbox size).
    pub pick_tol: f64,
    /// Last selection window (used by STRETCH).
    pub window: Option<BBox>,
}

impl Ctx<'_> {
    /// Message in the command line history.
    pub fn print(&mut self, msg: impl Into<String>) {
        self.out.push(translate(msg.into()));
    }

    /// Takes the current selection excluding objects on locked layers.
    pub fn take_selection(&mut self) -> Vec<EntityId> {
        let all = std::mem::take(self.selection);
        let (ok, locked): (Vec<_>, Vec<_>) = all.into_iter().partition(|id| !self.doc.is_locked(*id));
        if !locked.is_empty() {
            self.print(draftwork_i18n::tf!("{} objects are on a locked layer.", locked.len()));
        }
        ok.into_iter().filter(|id| self.doc.entity(*id).is_some()).collect()
    }
}

/// An interactive command.
pub trait Command {
    /// Start: returns the first prompt (or `Done` for immediate commands).
    fn start(&mut self, ctx: &mut Ctx) -> Step;
    /// Receives an input and returns the next step.
    fn input(&mut self, ctx: &mut Ctx, input: Input) -> Step;
    /// Dynamic preview depending on the cursor position.
    fn preview(&self, _doc: &Document, _cursor: Point2) -> Vec<Entity> {
        vec![]
    }
    /// Objects to highlight during the command.
    fn highlighted(&self) -> Vec<EntityId> {
        vec![]
    }
    /// Called on ESC: the command may complete its partial work.
    fn cancel(&mut self, _ctx: &mut Ctx) {}
}

/// Translates a message for the command line history.
fn translate(s: String) -> String {
    match draftwork_i18n::tr(&s) {
        t if std::ptr::eq(t, s.as_str()) => s,
        t => t.to_string(),
    }
}

pub type Factory = fn() -> Box<dyn Command>;

/// Description of a registered command.
#[derive(Clone)]
pub struct CommandInfo {
    /// Global (English) name, e.g. "LINE".
    pub name: &'static str,
    /// Local name in the translation table (e.g. the Italian name); equal to `name` if none.
    pub local: &'static str,
    pub aliases: &'static [&'static str],
    pub description: &'static str,
    pub factory: Factory,
}

impl CommandInfo {
    /// Name shown to the user in the current language.
    pub fn display(&self) -> &'static str {
        draftwork_i18n::command_display(self.name)
    }

    /// Description in the current language.
    pub fn desc(&self) -> &'static str {
        draftwork_i18n::tr(self.description)
    }
}

/// Command registry: global names, local names and aliases.
#[derive(Default, Clone)]
pub struct Registry {
    commands: Vec<CommandInfo>,
    lookup: HashMap<String, usize>,
}

impl Registry {
    /// Registers a command; local names and aliases of every translation are added too.
    pub fn register(&mut self, mut info: CommandInfo) {
        let idx = self.commands.len();
        self.lookup.insert(info.name.to_uppercase(), idx);
        for a in info.aliases {
            self.lookup.entry(a.to_uppercase()).or_insert(idx);
        }
        for (name, local, aliases) in draftwork_i18n::command_names() {
            if name == info.name {
                info.local = local;
                self.lookup.entry(local.to_uppercase()).or_insert(idx);
                for a in aliases {
                    self.lookup.entry(a.to_uppercase()).or_insert(idx);
                }
            }
        }
        self.commands.push(info);
    }

    /// Lookup by name, local name or alias. Accepts the `_`, `.`, `-` prefixes.
    pub fn find(&self, name: &str) -> Option<&CommandInfo> {
        // Command line variants such as -PLOT are registered with their dash.
        if let Some(i) = self.lookup.get(&name.trim().trim_start_matches(['_', '.']).to_uppercase()) {
            return Some(&self.commands[*i]);
        }
        let n = name.trim().trim_start_matches(['_', '.', '-', '\'']).to_uppercase();
        self.lookup.get(&n).map(|i| &self.commands[*i])
    }

    /// Adds a user alias pointing to an existing command (acad.pgp style).
    pub fn add_alias(&mut self, alias: &str, target: &str) -> bool {
        let t = target.trim().trim_start_matches(['_', '.']).to_uppercase();
        match self.lookup.get(&t).copied() {
            Some(i) => {
                self.lookup.insert(alias.trim().to_uppercase(), i);
                true
            }
            None => false,
        }
    }

    pub fn all(&self) -> &[CommandInfo] {
        &self.commands
    }

    /// Names starting with the typed prefix (for auto-completion).
    pub fn complete(&self, prefix: &str) -> Vec<&'static str> {
        let p = prefix.trim().to_uppercase();
        if p.is_empty() {
            return vec![];
        }
        let mut v: Vec<&'static str> = self
            .commands
            .iter()
            .flat_map(|c| [c.name, c.local])
            .filter(|n| n.starts_with(&p))
            .collect();
        v.sort();
        v.dedup();
        v
    }
}

/// Command engine state.
pub struct Engine {
    pub registry: Registry,
    active: Option<(CommandInfo, Box<dyn Command>)>,
    prompt: Option<Prompt>,
    last_command: Option<String>,
    pub last_point: Option<Point2>,
    /// Text history (prompts and messages).
    pub history: Vec<String>,
    pub vars: Vars,
    pub requests: Vec<Request>,
    /// Last selection window drawn by the user.
    pub last_window: Option<BBox>,
    /// Number of inputs delivered to commands (used by ribbon macros to wait for the user).
    pub inputs: u64,
    /// Recently used commands, most recent first.
    pub recent: Vec<&'static str>,
}

impl Engine {
    pub fn new(registry: Registry) -> Self {
        Self {
            registry,
            active: None,
            prompt: None,
            last_command: None,
            last_point: None,
            history: vec![],
            vars: Vars::default(),
            requests: vec![],
            last_window: None,
            inputs: 0,
            recent: vec![],
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn active_name(&self) -> Option<&'static str> {
        self.active.as_ref().map(|(i, _)| i.name)
    }

    pub fn prompt(&self) -> Option<&Prompt> {
        self.prompt.as_ref()
    }

    /// Current prompt, or "Command:" when idle.
    pub fn prompt_text(&self) -> String {
        self.prompt.as_ref().map(|p| p.full_text()).unwrap_or_else(|| "Command:".into())
    }

    pub fn last_command(&self) -> Option<&str> {
        self.last_command.as_deref()
    }

    pub fn preview(&self, doc: &Document, cursor: Point2) -> Vec<Entity> {
        self.active.as_ref().map(|(_, c)| c.preview(doc, cursor)).unwrap_or_default()
    }

    pub fn highlighted(&self) -> Vec<EntityId> {
        self.active.as_ref().map(|(_, c)| c.highlighted()).unwrap_or_default()
    }

    pub fn print(&mut self, s: impl Into<String>) {
        self.history.push(translate(s.into()));
    }

    fn ctx<'a>(
        doc: &'a mut Document,
        selection: &'a mut Vec<EntityId>,
        requests: &'a mut Vec<Request>,
        vars: &'a mut Vars,
        out: &'a mut Vec<String>,
        pick_tol: f64,
        window: Option<BBox>,
    ) -> Ctx<'a> {
        Ctx { doc, selection, requests, vars, out, pick_tol, window }
    }

    /// Starts a command by name/alias.
    pub fn run(&mut self, name: &str, doc: &mut Document, selection: &mut Vec<EntityId>, pick_tol: f64) {
        if self.active.is_some() {
            self.cancel(doc, selection, pick_tol);
        }
        let upper = name.trim().trim_start_matches(['_', '.', '-']).to_uppercase();
        // Commands handled directly by the engine.
        let global = draftwork_i18n::global_command(&upper);
        match global.as_str() {
            "U" | "UNDO" => {
                self.history.push(draftwork_i18n::tf!("Command: {}", upper));
                match doc.undo() {
                    Some(n) => self.history.push(draftwork_i18n::tf!("Undo: {}", n)),
                    None => self.print("Nothing to undo."),
                }
                selection.clear();
                self.last_command = Some(upper);
                return;
            }
            "REDO" | "MREDO" => {
                self.history.push(draftwork_i18n::tf!("Command: {}", upper));
                match doc.redo() {
                    Some(n) => self.history.push(draftwork_i18n::tf!("Redo: {}", n)),
                    None => self.print("Nothing to redo."),
                }
                self.last_command = Some(upper);
                return;
            }
            _ => {}
        }
        let Some(info) = self.registry.find(name).cloned() else {
            self.history.push(draftwork_i18n::tf!("Unknown command \"{}\". Press F1 for help.", name.trim()));
            return;
        };
        self.history.push(draftwork_i18n::tf!("Command: {}", info.display()));
        self.last_command = Some(info.name.to_string());
        self.recent.retain(|n| *n != info.name);
        self.recent.insert(0, info.name);
        self.recent.truncate(10);
        let mut cmd = (info.factory)();
        doc.begin(info.name);
        let step = {
            let mut ctx = Self::ctx(doc, selection, &mut self.requests, &mut self.vars, &mut self.history, pick_tol, self.last_window);
            cmd.start(&mut ctx)
        };
        self.active = Some((info, cmd));
        self.apply_step(step, doc);
    }

    /// Repeats the last command (empty Enter/Space).
    pub fn repeat_last(&mut self, doc: &mut Document, selection: &mut Vec<EntityId>, pick_tol: f64) {
        if let Some(name) = self.last_command.clone() {
            self.run(&name, doc, selection, pick_tol);
        }
    }

    fn apply_step(&mut self, step: Step, doc: &mut Document) {
        match step {
            Step::Prompt(p) => self.prompt = Some(p),
            Step::Done => {
                self.active = None;
                self.prompt = None;
                doc.commit();
            }
        }
    }

    fn deliver(&mut self, input: Input, doc: &mut Document, selection: &mut Vec<EntityId>, pick_tol: f64) {
        // A point outside the limits, when they are checked (LIMCHECK): clicked or typed.
        if let Input::Point(p) = &input
            && self.prompt.as_ref().is_some_and(|q| q.mode == InputMode::Point)
            && !doc.header.within_limits(*p)
        {
            self.print("**Outside limits");
            return;
        }
        self.inputs += 1;
        if let Input::Point(p) = &input {
            self.last_point = Some(*p);
        }
        let Some((_, cmd)) = self.active.as_mut() else { return };
        let step = {
            let mut ctx = Self::ctx(doc, selection, &mut self.requests, &mut self.vars, &mut self.history, pick_tol, self.last_window);
            cmd.input(&mut ctx, input)
        };
        self.apply_step(step, doc);
    }

    /// Click in the drawing area (point with snap/ortho already applied).
    pub fn point(&mut self, p: Point2, doc: &mut Document, selection: &mut Vec<EntityId>, pick_tol: f64) {
        let Some(prompt) = self.prompt.clone() else { return };
        match prompt.mode {
            InputMode::Entity => match doc.pick(p, pick_tol) {
                Some(id) => self.deliver(Input::Entity(id, p), doc, selection, pick_tol),
                None => self.print("No objects found."),
            },
            InputMode::Point | InputMode::Value | InputMode::Angle => {
                self.deliver(Input::Point(p), doc, selection, pick_tol)
            }
            // Click selection is handled by the application.
            InputMode::Selection | InputMode::Text | InputMode::Keyword => {}
        }
    }

    /// Empty Enter (or Space / right click).
    pub fn enter(&mut self, doc: &mut Document, selection: &mut Vec<EntityId>, pick_tol: f64) {
        match self.prompt.as_ref().map(|p| p.mode) {
            None => self.repeat_last(doc, selection, pick_tol),
            Some(InputMode::Selection) => self.deliver(Input::SelectionDone, doc, selection, pick_tol),
            Some(_) => self.deliver(Input::Enter, doc, selection, pick_tol),
        }
    }

    /// ESC: cancels the current command.
    pub fn cancel(&mut self, doc: &mut Document, selection: &mut Vec<EntityId>, pick_tol: f64) {
        if let Some((_, mut cmd)) = self.active.take() {
            {
                let mut ctx = Self::ctx(doc, selection, &mut self.requests, &mut self.vars, &mut self.history, pick_tol, self.last_window);
                cmd.cancel(&mut ctx);
            }
            self.print("*Cancel*");
            doc.commit();
        }
        self.prompt = None;
    }

    /// Text typed in the command line and confirmed with Enter.
    /// `cursor` is the current position (for direct distance entry).
    pub fn text(
        &mut self,
        text: &str,
        cursor: Point2,
        doc: &mut Document,
        selection: &mut Vec<EntityId>,
        pick_tol: f64,
    ) {
        let Some(prompt) = self.prompt.clone() else {
            if text.trim().is_empty() {
                self.repeat_last(doc, selection, pick_tol);
            } else {
                self.run(text, doc, selection, pick_tol);
            }
            return;
        };
        self.history.push(format!("{} {}", prompt.full_text(), text));
        if prompt.mode == InputMode::Text {
            if text.is_empty() {
                self.deliver(Input::Enter, doc, selection, pick_tol);
            } else {
                self.deliver(Input::Text(text.to_string()), doc, selection, pick_tol);
            }
            return;
        }
        let t = text.trim();
        if t.is_empty() {
            self.enter(doc, selection, pick_tol);
            return;
        }
        if let Some(k) = prompt.find_keyword(t) {
            let key = k.key.clone();
            self.deliver(Input::Keyword(key), doc, selection, pick_tol);
            return;
        }
        if prompt.accepts_text && parse_point_in(t, self.last_point, &doc.header.ucs).is_none() && parse_number(t).is_none() {
            self.deliver(Input::Text(t.to_string()), doc, selection, pick_tol);
            return;
        }
        match prompt.mode {
            InputMode::Point => {
                if let Some(p) = parse_point_in(t, self.last_point.or(prompt.base), &doc.header.ucs) {
                    self.deliver(Input::Point(p), doc, selection, pick_tol);
                } else if let Some(d) = parse_number(t) {
                    // Direct distance entry along the cursor direction.
                    match prompt.base.or(self.last_point) {
                        Some(base) => {
                            let dir = (cursor - base).normalize();
                            let dir = if dir.length() == 0.0 { Point2::X } else { dir };
                            self.deliver(Input::Point(base + dir * d), doc, selection, pick_tol);
                        }
                        None => self.print("Invalid point."),
                    }
                } else {
                    self.print("Invalid point or option.");
                }
            }
            InputMode::Value => match parse_number(t) {
                Some(v) => self.deliver(Input::Value(v), doc, selection, pick_tol),
                None => match parse_point_in(t, self.last_point, &doc.header.ucs) {
                    Some(p) => self.deliver(Input::Point(p), doc, selection, pick_tol),
                    None => self.print("Requires a numeric value or a point."),
                },
            },
            InputMode::Angle => match parse_number(t) {
                Some(v) => self.deliver(Input::Value(deg_to_rad(v)), doc, selection, pick_tol),
                None => self.print("Requires a valid angle."),
            },
            InputMode::Selection => {
                let u = t.to_uppercase();
                if draftwork_i18n::is_word("ALL", &u) {
                    let ids: Vec<EntityId> =
                        doc.entities().filter(|e| doc.is_visible(e)).map(|e| e.id).collect();
                    self.history.push(draftwork_i18n::tf!("{} found", ids.len()));
                    draftwork_core::change_selection(selection, &ids, false);
                } else if let Some(p) = parse_point_in(t, self.last_point, &doc.header.ucs) {
                    if let Some(id) = doc.pick(p, pick_tol) {
                        let ids = self.vars.expand_groups(doc, vec![id]);
                        draftwork_core::change_selection(selection, &ids, false);
                        self.print(if ids.len() == 1 { "1 found".into() } else { draftwork_i18n::tf!("{} found", ids.len()) });
                    }
                } else {
                    self.print("Invalid option. Specify objects or ALL.");
                }
            }
            InputMode::Entity => match parse_point_in(t, self.last_point, &doc.header.ucs) {
                Some(p) => self.point(p, doc, selection, pick_tol),
                None => self.print("Select an object."),
            },
            InputMode::Keyword => self.print("Invalid option."),
            InputMode::Text => unreachable!(),
        }
    }

    /// Pending requests for the application.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }
}
