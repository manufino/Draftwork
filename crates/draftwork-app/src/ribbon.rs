// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Ribbon: a card with the tab row (pill tabs and the command search) and one row of
//! command groups. Design and fitting after SolidCraft's ribbon (`crates/ui-kit`,
//! MIT OR Apache-2.0, see docs/THIRD_PARTY.md):
//! - every command is a button of the same height, the icon over a label of up to two
//!   lines; a split button's lower half opens its variants;
//! - under each group its name with ▾ opens a menu with all its commands;
//! - when the window is narrow, [`fit`] narrows the buttons, then moves the last buttons
//!   of the groups into their menus, collapses groups into one button and finally moves
//!   the last groups into the » menu.
//!
//! The tabs are described as data ([`Group`], [`Item`]); a few controls that are not
//! commands (layer list, current properties...) are fixed-width [`Item::Widget`]s.

use crate::app::DraftworkApp;
use crate::{dialogs, files, icons, theme};
use egui::{Align2, Color32, FontId, Frame, Id, Margin, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

const TABS: [&str; 6] = ["Home", "Insert", "Annotate", "View", "Manage", "Output"];

pub const TAB_ROW_HEIGHT: f32 = 30.0;
pub const GROUP_HEIGHT: f32 = 86.0;
pub const BUTTON_HEIGHT: f32 = 60.0;
pub const BUTTON_GAP: f32 = 3.0;
pub const BUTTON_MIN_WIDTH: f32 = 54.0;
pub const BUTTON_MAX_WIDTH: f32 = 76.0;
pub const BUTTON_LABEL_PADDING: f32 = 10.0;
/// Where a button's label starts below the button's top edge, under its icon.
pub const BUTTON_LABEL_TOP: f32 = 32.0;
pub const COLLAPSED_WIDTH: f32 = 72.0;
/// The gap after each group (its separator).
pub const PANEL_GAP: f32 = 1.0;
/// The » button's room, kept only while some group is in it.
pub const MORE_ROOM: f32 = 40.0;
const LABEL_SIZE: f32 = 12.0;
const SEARCH_WIDTH: f32 = 200.0;

// ------------------------------------------------------------------ fitting
// `fit` and its helpers are adapted from SolidCraft's ribbon (MIT OR Apache-2.0).

/// How a group is drawn on a ribbon that may be too narrow for every button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Its first buttons (all of them, or the ones that fit); its menu lists every command.
    Buttons,
    /// One button that opens the group's menu.
    Collapsed,
    /// In the » menu at the end of the ribbon.
    More,
}

/// A button's preferred and minimum widths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonSize {
    pub width: f32,
    pub min_width: f32,
}

/// One group as [`fit`] sees it, in button order.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelSize {
    pub buttons: Vec<ButtonSize>,
}

/// Where [`fit`] put a group: its first buttons and their fitted widths.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub fit: Fit,
    pub shown: usize,
    pub widths: Vec<f32>,
}

impl Plan {
    pub fn full(panel: &PanelSize) -> Self {
        Self { fit: Fit::Buttons, shown: panel.buttons.len(), widths: panel.buttons.iter().map(|b| b.width).collect() }
    }

    fn more() -> Self {
        Self { fit: Fit::More, shown: 0, widths: Vec::new() }
    }

    /// The group's width on the ribbon (0 in the » menu).
    pub fn width(&self) -> f32 {
        match self.fit {
            Fit::More => 0.0,
            Fit::Collapsed => COLLAPSED_WIDTH,
            Fit::Buttons => panel_width(self.widths.get(..self.shown).unwrap_or_default()),
        }
    }
}

/// A group's width with these button widths.
pub fn panel_width(buttons: &[f32]) -> f32 {
    (buttons.iter().sum::<f32>() + buttons.len().saturating_sub(1) as f32 * BUTTON_GAP + 8.0).max(COLLAPSED_WIDTH)
}

/// Fits groups into `room`, giving up as little as it takes, one small step at a time:
/// 1. buttons narrow from their measured label widths to their minimum;
/// 2. groups hand their last buttons to their menu one at a time, the group showing the
///    most buttons first (the rightmost of equals), down to one button (collapsed);
/// 3. the last groups go into the » menu.
///
/// The result depends only on `room`, so it never flickers. Nothing is dropped.
pub fn fit(panels: &[PanelSize], room: f32) -> Vec<Plan> {
    let room = if room.is_finite() { room } else { 0.0 };
    if let Some(plans) = shrink(panels, room) {
        return plans;
    }
    for kept in (0..panels.len()).rev() {
        if let Some(mut plans) = shrink(panels.get(..kept).unwrap_or_default(), room - MORE_ROOM) {
            plans.extend(panels.iter().skip(kept).map(|_| Plan::more()));
            return plans;
        }
    }
    panels.iter().map(|_| Plan::more()).collect()
}

fn used(plans: &[Plan]) -> f32 {
    plans.iter().filter(|p| p.fit != Fit::More).map(|p| p.width() + PANEL_GAP).sum()
}

fn shrink(panels: &[PanelSize], room: f32) -> Option<Vec<Plan>> {
    let mut plans: Vec<Plan> = panels.iter().map(Plan::full).collect();
    if used(&plans) <= room {
        return Some(plans);
    }
    for reduction in 1..=((BUTTON_MAX_WIDTH - BUTTON_MIN_WIDTH) as usize) {
        for (plan, panel) in plans.iter_mut().zip(panels) {
            for (width, button) in plan.widths.iter_mut().zip(&panel.buttons) {
                *width = (button.width - reduction as f32).max(button.min_width);
            }
        }
        if used(&plans) <= room {
            return Some(plans);
        }
    }
    while used(&plans) > room {
        let pick = plans
            .iter()
            .enumerate()
            .filter(|(_, p)| p.fit == Fit::Buttons && (p.shown > 1 || p.width() > COLLAPSED_WIDTH))
            .max_by(|(i, a), (j, b)| a.shown.cmp(&b.shown).then(i.cmp(j)));
        let (i, _) = pick?;
        if let Some(p) = plans.get_mut(i) {
            p.shown = p.shown.saturating_sub(1).max(1);
            if p.shown == 1 {
                p.fit = Fit::Collapsed;
            }
        }
    }
    Some(plans)
}

// ------------------------------------------------------------------ labels

fn label_width(painter: &egui::Painter, text: &str) -> f32 {
    painter.layout_no_wrap(text.to_string(), FontId::proportional(LABEL_SIZE), Color32::WHITE).size().x
}

/// At most two lines, broken at spaces (an explicit `\n` wins).
fn label_lines(painter: &egui::Painter, label: &str, width: f32) -> Vec<String> {
    if let Some((a, b)) = label.split_once('\n') {
        return vec![a.trim().to_string(), b.trim().to_string()];
    }
    let words: Vec<&str> = label.split_whitespace().collect();
    if words.len() < 2 || label_width(painter, label) <= width {
        return vec![label.to_string()];
    }
    // The longest first line that fits.
    let mut cut = 1;
    for k in 1..words.len() {
        if label_width(painter, &words[..k].join(" ")) <= width {
            cut = k;
        }
    }
    vec![words[..cut].join(" "), words[cut..].join(" ")]
}

/// Lines truncated with "…" to `width`.
fn button_lines(painter: &egui::Painter, label: &str, width: f32) -> Vec<String> {
    let mut lines = label_lines(painter, label, width);
    for line in &mut lines {
        if label_width(painter, line) > width {
            while !line.is_empty() && label_width(painter, &format!("{}…", line.trim_end())) > width {
                line.pop();
            }
            *line = format!("{}…", line.trim_end());
        }
    }
    lines
}

fn button_width(painter: &egui::Painter, label: &str) -> f32 {
    let widest = label_lines(painter, label, BUTTON_MAX_WIDTH - BUTTON_LABEL_PADDING).iter().map(|l| label_width(painter, l)).fold(0.0_f32, f32::max);
    (widest + BUTTON_LABEL_PADDING).clamp(BUTTON_MIN_WIDTH, BUTTON_MAX_WIDTH)
}

fn paint_lines(ui: &Ui, top: Pos2, lines: &[String], color: Color32) {
    for (i, line) in lines.iter().enumerate() {
        ui.painter().text(top + vec2(0.0, i as f32 * (LABEL_SIZE + 2.0)), Align2::CENTER_TOP, line, FontId::proportional(LABEL_SIZE), color);
    }
}

// ------------------------------------------------------------------ data

/// What a button does.
#[derive(Clone, Copy)]
pub enum Act {
    Command(&'static str),
    Macro(&'static [&'static str]),
    App(fn(&mut DraftworkApp)),
}

impl Act {
    fn run(self, app: &mut DraftworkApp) {
        match self {
            Act::Command(c) => app.run_command(c),
            Act::Macro(m) => app.run_macro(m),
            Act::App(f) => f(app),
        }
    }
}

/// A ribbon variant: icon, label, macro tokens (`\` waits for one user input).
type Variant = (&'static str, &'static str, &'static [&'static str]);

pub struct Button {
    pub icon: &'static str,
    pub label: &'static str,
    pub tip: &'static str,
    pub act: Act,
    /// Split button: the lower half opens these (the first is the button's own command).
    pub variants: &'static [Variant],
}

pub enum Item {
    Button(Button),
    /// A control that is not a command, `width` wide.
    Widget { key: &'static str, width: f32, draw: fn(&mut DraftworkApp, &mut Ui) },
}

pub struct Group {
    pub label: &'static str,
    pub icon: &'static str,
    pub items: Vec<Item>,
}

fn b(icon: &'static str, label: &'static str, cmd: &'static str, tip: &'static str) -> Item {
    Item::Button(Button { icon, label, tip, act: Act::Command(cmd), variants: &[] })
}

fn app_b(icon: &'static str, label: &'static str, f: fn(&mut DraftworkApp), tip: &'static str) -> Item {
    Item::Button(Button { icon, label, tip, act: Act::App(f), variants: &[] })
}

fn split(label: &'static str, tip: &'static str, variants: &'static [Variant]) -> Item {
    Item::Button(Button { icon: variants[0].0, label, tip, act: Act::Macro(variants[0].2), variants })
}

fn widget(key: &'static str, width: f32, draw: fn(&mut DraftworkApp, &mut Ui)) -> Item {
    Item::Widget { key, width, draw }
}

const CIRCLE_V: &[Variant] = &[
    ("circle", "Center, Radius", &["CIRCLE"]),
    ("circle_cd", "Center, Diameter", &["CIRCLE", "\\", "D"]),
    ("circle_2p", "2-Point", &["CIRCLE", "2P"]),
    ("circle_3p", "3-Point", &["CIRCLE", "3P"]),
];
const ARC_V: &[Variant] = &[
    ("arc", "3-Point", &["ARC"]),
    ("arc_cse", "Center, Start, End", &["ARC", "C"]),
    ("arc_cse", "Start, Center, End", &["ARC", "\\", "C"]),
];
const RECT_V: &[Variant] = &[
    ("rect", "Rectangle (two corners)", &["RECTANG"]),
    ("rect_center", "Rectangle from center", &["RECTANG", "C"]),
    ("rect_dims", "Rectangle with dimensions", &["RECTANG", "\\", "D"]),
    ("polygon", "Polygon", &["POLYGON"]),
];
const ELLIPSE_V: &[Variant] = &[("ellipse", "Axis, End", &["ELLIPSE"]), ("ellipse_c", "Center", &["ELLIPSE", "C"])];
const TRIM_V: &[Variant] = &[("trim", "Trim", &["TRIM"]), ("extend", "Extend", &["EXTEND"])];
const FILLET_V: &[Variant] = &[("fillet", "Fillet", &["FILLET"]), ("chamfer", "Chamfer", &["CHAMFER"])];
const ARRAY_V: &[Variant] = &[("array", "Rectangular Array", &["ARRAYRECT"]), ("arraypolar", "Polar Array", &["ARRAYPOLAR"]), ("arraypath", "Path Array", &["ARRAYPATH"])];
const BREAK_V: &[Variant] = &[("break", "Break", &["BREAK"]), ("break", "Break at Point", &["BREAKATPOINT"])];
const TEXT_V: &[Variant] = &[("mtext", "Multiline Text", &["MTEXT"]), ("text", "Single Line Text", &["TEXT"])];
const PASTE_V: &[Variant] = &[
    ("paste", "Paste", &["PASTECLIP"]),
    ("paste_block", "Paste as Block", &["PASTEBLOCK"]),
    ("paste_orig", "Paste to Original Coordinates", &["PASTEORIG"]),
];
const HATCH_V: &[Variant] = &[("hatch", "Hatch", &["HATCH"]), ("gradient", "Gradient", &["GRADIENT"]), ("boundary", "Boundary", &["BOUNDARY"])];
const POINT_V: &[Variant] = &[("point", "Multiple Points", &["POINT"]), ("divide", "Divide", &["DIVIDE"]), ("measure", "Measure", &["MEASURE"])];
const EDIT_V: &[Variant] = &[("pedit", "Edit Polyline", &["PEDIT"]), ("splinedit", "Edit Spline", &["SPLINEDIT"]), ("hatchedit", "Edit Hatch", &["HATCHEDIT"])];
const MEASURE_V: &[Variant] = &[("dist", "Distance", &["DIST"]), ("radius", "Radius", &["MEASUREGEOM", "R"]), ("angle", "Angle", &["MEASUREGEOM", "A"]), ("area", "Area", &["AREA"])];
const ISO_V: &[Variant] = &[("layiso", "Isolate", &["LAYISO"]), ("layuniso", "Unisolate", &["LAYUNISO"])];
const MERGE_V: &[Variant] = &[("laymrg", "Merge", &["LAYMRG"]), ("laydel", "Delete", &["LAYDEL"])];
const SELECT_V: &[Variant] = &[("qselect", "Quick Select", &["QSELECT"]), ("selectsimilar", "Select Similar", &["SELECTSIMILAR"])];
const CENTER_V: &[Variant] = &[("centermark", "Center Mark", &["CENTERMARK"]), ("centerline", "Centerline", &["CENTERLINE"])];
const ASSOC_V: &[Variant] = &[("dimreassoc", "Reassociate", &["DIMREASSOCIATE"]), ("dimdisassoc", "Disassociate", &["DIMDISASSOCIATE"])];
const DIMEDIT_V: &[Variant] = &[("dimedit", "Oblique", &["DIMEDIT", "O"]), ("dimtedit", "Text Angle", &["DIMTEDIT"])];
const COPYCLIP_V: &[Variant] = &[("copyclip", "Copy Clip", &["COPYCLIP"]), ("copybase", "Copy with Base Point", &["COPYBASE"])];
const DIM_V: &[Variant] = &[
    ("dim_lin", "Linear", &["DIMLINEAR"]),
    ("dim_ali", "Aligned", &["DIMALIGNED"]),
    ("dim_ang", "Angular", &["DIMANGULAR"]),
    ("dim_arc", "Arc Length", &["DIMARC"]),
    ("dim_rad", "Radius", &["DIMRADIUS"]),
    ("dim_jog", "Jogged", &["DIMJOGGED"]),
    ("dim_dia", "Diameter", &["DIMDIAMETER"]),
    ("dim_cont", "Continue", &["DIMCONTINUE"]),
    ("dim_base", "Baseline", &["DIMBASELINE"]),
    ("dim_ord", "Ordinate", &["DIMORDINATE"]),
];

fn tab_groups(tab: usize) -> Vec<Group> {
    match tab {
        0 => vec![
            Group {
                label: "Draw",
                icon: "line",
                items: vec![
                    b("line", "Line", "LINE", "LINE (L): creates line segments"),
                    b("pline", "Polyline", "PLINE", "PLINE (PL): creates a polyline"),
                    split("Circle", "CIRCLE (C)", CIRCLE_V),
                    split("Arc", "ARC (A)", ARC_V),
                    split("Rectangle", "RECTANG (REC)", RECT_V),
                    split("Ellipse", "ELLIPSE (EL)", ELLIPSE_V),
                    split("Hatch", "HATCH (H) / GRADIENT (GD) / BOUNDARY (BO)", HATCH_V),
                    b("spline", "Spline", "SPLINE", "SPLINE (SPL): spline through fit points or control vertices"),
                    split("Point", "POINT (PO): multiple points / DIVIDE (DIV) / MEASURE (ME)", POINT_V),
                    b("xline", "Xline", "XLINE", "XLINE (XL): construction line"),
                    b("xline", "Ray", "RAY", "RAY: semi-infinite line"),
                    b("donut", "Donut", "DONUT", "DONUT (DO): filled rings"),
                    b("revcloud", "Rev. Cloud", "REVCLOUD", "REVCLOUD: revision cloud (rectangular, polygonal, object)"),
                ],
            },
            Group {
                label: "Modify",
                icon: "move",
                items: vec![
                    b("move", "Move", "MOVE", "MOVE (M)"),
                    b("copy", "Copy", "COPY", "COPY (CO)"),
                    b("rotate", "Rotate", "ROTATE", "ROTATE (RO)"),
                    b("mirror", "Mirror", "MIRROR", "MIRROR (MI)"),
                    b("scale", "Scale", "SCALE", "SCALE (SC)"),
                    b("stretch", "Stretch", "STRETCH", "STRETCH (S): select with a window from right to left"),
                    split("Trim", "TRIM (TR) / EXTEND (EX)", TRIM_V),
                    split("Fillet", "FILLET (F) / CHAMFER (CHA)", FILLET_V),
                    b("offset", "Offset", "OFFSET", "OFFSET (O)"),
                    split("Array", "ARRAY (AR)", ARRAY_V),
                    b("erase", "Erase", "ERASE", "ERASE (E / Del)"),
                    b("explode", "Explode", "EXPLODE", "EXPLODE (X)"),
                    split("Break", "BREAK (BR)", BREAK_V),
                    b("join", "Join", "JOIN", "JOIN (J): joins contiguous objects"),
                    b("lengthen", "Lengthen", "LENGTHEN", "LENGTHEN (LEN)"),
                    b("align", "Align", "ALIGN", "ALIGN (AL)"),
                    b("matchprop", "Match Prop.", "MATCHPROP", "MATCHPROP (MA)"),
                    b("draworder", "Draw\nOrder", "DRAWORDER", "DRAWORDER (DR): front, back, above or under other objects"),
                    split("Edit", "PEDIT (PE) / SPLINEDIT (SPE) / HATCHEDIT (HE)", EDIT_V),
                    b("overkill", "Delete\nDuplicates", "OVERKILL", "OVERKILL: deletes duplicate and overlapping objects"),
                ],
            },
            Group {
                label: "Annotation",
                icon: "mtext",
                items: vec![
                    split("Text", "MTEXT (T) / TEXT (DT)", TEXT_V),
                    split("Dimension", "DIMLINEAR (DLI) and other dimensions", DIM_V),
                    b("leader", "Leader", "MLEADER", "MLEADER (MLD): leader with text"),
                    b("table", "Table", "TABLE", "TABLE (TB): table with editable cells"),
                ],
            },
            Group {
                label: "Layer",
                icon: "layers",
                items: vec![
                    app_b("layers", "Layer\nProperties", |a| a.show_layers = true, "LAYER (LA): layer properties manager"),
                    widget("layer_tools", 210.0, layer_tools),
                    split("Isolate", "LAYISO / LAYUNISO: isolates the layers of the selected objects", ISO_V),
                    split("Merge", "LAYMRG / LAYDEL: merges layers, deletes a layer with its objects", MERGE_V),
                ],
            },
            Group { label: "Properties", icon: "matchprop", items: vec![widget("current_props", 150.0, current_props)] },
            Group {
                label: "Groups",
                icon: "group",
                items: vec![
                    b("group", "Group", "GROUP", "GROUP (G): makes a group of the selected objects"),
                    b("ungroup", "Ungroup", "UNGROUP", "UNGROUP: removes groups"),
                    b("groupedit", "Group\nEdit", "GROUPEDIT", "GROUPEDIT: adds and removes objects, renames"),
                    b("pickstyle", "Group\nSelection", "PICKSTYLE", "PICKSTYLE: picking an object selects its whole group, or not"),
                ],
            },
            Group {
                label: "Utilities",
                icon: "dist",
                items: vec![
                    split("Measure", "MEASUREGEOM (MEA): distance, radius, angle, area", MEASURE_V),
                    split("Quick Select", "QSELECT / SELECTSIMILAR", SELECT_V),
                    b("calc", "Calculator", "CAL", "CAL: calculator on the command line"),
                    app_b("selectall", "Select\nAll", |a| a.do_action("@selectall"), "Select All (Ctrl+A)"),
                    b("ptype", "Point\nStyle", "DDPTYPE", "DDPTYPE (PTYPE): symbol and size of the points"),
                    b("units", "Units", "UNITS", "UNITS (UN): lengths, angles and insertion units of the drawing"),
                    b("id", "ID Point", "ID", "ID: coordinates of a point"),
                    b("list", "List", "LIST", "LIST (LI)"),
                ],
            },
            Group {
                label: "Clipboard",
                icon: "paste",
                items: vec![
                    split("Paste", "PASTECLIP (Ctrl+V): pastes the objects of the clipboard", PASTE_V),
                    split("Copy Clip", "COPYCLIP (Ctrl+C): copies the selected objects to the clipboard", COPYCLIP_V),
                    b("cut", "Cut", "CUTCLIP", "CUTCLIP (Ctrl+X): moves the selected objects to the clipboard"),
                ],
            },
        ],
        1 => vec![
            Group {
                label: "Block",
                icon: "block_insert",
                items: vec![
                    app_b("block_insert", "Insert", |a| a.show_insert = true, "INSERT (I): inserts a block"),
                    b("block_insert", "Blocks\nPalette", "BLOCKSPALETTE", "BLOCKSPALETTE: blocks of the drawing and of libraries"),
                    b("block_create", "Create", "BLOCK", "BLOCK (B): creates a block from the selected objects"),
                    b("block_edit", "Block\nEditor", "BEDIT", "BEDIT (BE): edits a block definition"),
                    b("block_edit", "Edit\nin Place", "REFEDIT", "REFEDIT: edits a block in place (REFCLOSE ends)"),
                    b("refclose", "Close\nReference", "REFCLOSE", "REFCLOSE: ends the editing in place, saving or discarding the changes"),
                    b("block_write", "Write Block", "WBLOCK", "WBLOCK (W): saves objects to a DXF file"),
                    b("explode", "Explode", "EXPLODE", "EXPLODE (X)"),
                    b("purge", "Purge", "PURGE", "PURGE (PU): removes unused blocks and layers"),
                ],
            },
            Group {
                label: "Attributes",
                icon: "attedit",
                items: vec![
                    b("attdef", "Define\nAttributes", "ATTDEF", "ATTDEF (ATT): attribute definition for blocks"),
                    b("attedit", "Edit\nAttributes", "ATTEDIT", "ATTEDIT (ATE): edits the attribute values of a block"),
                    b("repeat", "Sync\nAttributes", "ATTSYNC", "ATTSYNC: updates the attributes of the block references to the definitions"),
                ],
            },
            Group {
                label: "Reference",
                icon: "xattach",
                items: vec![
                    b("xattach", "Attach", "XATTACH", "XATTACH (XA): attaches a drawing as an external reference"),
                    b("imageattach", "Image", "IMAGEATTACH", "IMAGEATTACH (IAT): attaches a raster image"),
                    b("xref", "External\nReferences", "XREF", "XREF (XR): external references of the drawing"),
                ],
            },
        ],
        2 => vec![
            Group {
                label: "Text",
                icon: "mtext",
                items: vec![
                    b("mtext", "Multiline\nText", "MTEXT", "MTEXT (T)"),
                    b("text", "Single\nLine", "TEXT", "TEXT (DT)"),
                    b("textedit", "Edit\nText", "TEXTEDIT", "TEXTEDIT (ED): edits a text in place"),
                    b("field", "Field", "FIELD", "FIELD: a text with a field (date, file name, property of an object...)"),
                    b("find", "Find", "FIND", "FIND: finds and replaces text"),
                    b("scaletext", "Scale\nText", "SCALETEXT", "SCALETEXT: new height for the selected texts"),
                ],
            },
            Group { label: "Hatch", icon: "hatch", items: vec![b("hatch", "Hatch", "HATCH", "HATCH (H)"), widget("hatch_pattern", 140.0, hatch_pattern)] },
            Group {
                label: "Dimensions",
                icon: "dim_lin",
                items: vec![
                    split("Dimension", "DIMLINEAR (DLI) and other dimensions", DIM_V),
                    b("dim_cont", "Continue", "DIMCONTINUE", "DIMCONTINUE (DCO)"),
                    b("dim_base", "Baseline", "DIMBASELINE", "DIMBASELINE (DBA)"),
                    b("qdim", "Quick\nDimension", "QDIM", "QDIM: dimensions the selected objects at once"),
                    b("dimspace", "Adjust\nSpace", "DIMSPACE", "DIMSPACE: equal spacing of parallel dimensions"),
                    b("dimbreak", "Dimension\nBreak", "DIMBREAK", "DIMBREAK: breaks dimension lines where objects cross them"),
                    split("Oblique", "DIMEDIT (DED) / DIMTEDIT (DIMTED)", DIMEDIT_V),
                    split("Reassociate", "DIMREASSOCIATE / DIMDISASSOCIATE", ASSOC_V),
                    b("dimstyle", "Dim Styles", "DIMSTYLE", "DIMSTYLE (D)"),
                    widget("dim_style", 150.0, dim_style),
                ],
            },
            Group {
                label: "Leaders and tables",
                icon: "leader",
                items: vec![b("leader", "Leader", "MLEADER", "MLEADER (MLD): leader with text"), b("table", "Table", "TABLE", "TABLE (TB): table with editable cells")],
            },
            Group { label: "Centerlines", icon: "centermark", items: vec![split("Center Mark", "CENTERMARK / CENTERLINE", CENTER_V)] },
        ],
        3 => vec![
            Group {
                label: "Navigate",
                icon: "zoom_ext",
                items: vec![
                    app_b("zoom_ext", "Extents", |a| a.zoom_extents(), "ZOOM Extents (double-click the wheel)"),
                    b("zoom_win", "Window", "ZOOM", "ZOOM Window"),
                    Item::Button(Button { icon: "zoom_prev", label: "Previous", tip: "ZOOM Previous", act: Act::Macro(&["ZOOM", "P"]), variants: &[] }),
                ],
            },
            Group {
                label: "Coordinates",
                icon: "ucs",
                items: vec![
                    b("ucs", "UCS", "UCS", "UCS: new origin and X axis of the user coordinate system"),
                    Item::Button(Button { icon: "ucs_world", label: "World", tip: "UCS World: back to the world coordinate system", act: Act::Macro(&["UCS", "W"]), variants: &[] }),
                    Item::Button(Button { icon: "ucs_z", label: "Z", tip: "UCS Z: turns the UCS about the Z axis", act: Act::Macro(&["UCS", "Z"]), variants: &[] }),
                    Item::Button(Button { icon: "ucs_object", label: "Object", tip: "UCS Object: aligns the UCS to an object", act: Act::Macro(&["UCS", "OB"]), variants: &[] }),
                    Item::Button(Button { icon: "ucs_prev", label: "Previous", tip: "UCS Previous: the UCS before the last change", act: Act::Macro(&["UCS", "P"]), variants: &[] }),
                    app_b("ucs_icon", "UCS\nIcon", |a| a.settings.show_ucs_icon = !a.settings.show_ucs_icon, "UCSICON: shows or hides the UCS icon"),
                ],
            },
            Group {
                label: "Layouts",
                icon: "zoom_win",
                items: vec![
                    app_b("layers", "New\nLayout", |a| a.new_layout(), "New layout (A3): draw in paper space, add viewports with MVIEW"),
                    b("zoom_win", "Viewport", "MVIEW", "MVIEW (MV): creates a viewport in the active layout"),
                    b("vpclip", "Clip", "VPCLIP", "VPCLIP: clips a viewport by an object or a polygon"),
                    b("vplayer", "Viewport\nLayers", "VPLAYER", "VPLAYER: layers frozen in a viewport"),
                    b("mspace", "Model\nSpace", "MSPACE", "MSPACE (MS): edits the model through a viewport"),
                    b("pspace", "Paper\nSpace", "PSPACE", "PSPACE (PS): back to the paper space"),
                ],
            },
            Group {
                label: "Interface",
                icon: "st_clean",
                items: vec![widget("interface", 330.0, interface), app_b("st_clean", "Clean\nScreen", |a| a.do_action("@cleanscreen"), "Clean screen (Ctrl+0)")],
            },
            Group { label: "Theme", icon: "gear", items: vec![widget("theme", 100.0, theme_choice)] },
        ],
        4 => vec![
            Group {
                label: "Customization",
                icon: "gear",
                items: vec![
                    app_b("gear", "Options", |a| a.show_options = true, "OPTIONS (OP)"),
                    app_b(
                        "keyboard",
                        "Shortcut\nKeys",
                        |a| {
                            a.show_options = true;
                            a.options_tab = dialogs::PAGE_SHORTCUTS;
                        },
                        "Customize shortcut keys and command aliases",
                    ),
                    app_b("help", "Command\nList", |a| a.show_help = true, "List of commands and aliases (F1)"),
                ],
            },
            Group {
                label: "Cleanup",
                icon: "purge",
                items: vec![
                    b("purge", "Purge", "PURGE", "PURGE (PU): removes unused blocks and layers"),
                    b("overkill", "Delete\nDuplicates", "OVERKILL", "OVERKILL: deletes duplicate and overlapping objects"),
                    b("rename", "Rename", "RENAME", "RENAME (REN): renames layers, blocks, styles"),
                ],
            },
            Group {
                label: "Application",
                icon: "repeat",
                items: vec![
                    b("script", "Run\nScript", "SCRIPT", "SCRIPT (SCR): runs a script file (.scr) of commands"),
                    b("repeat", "Regen", "REGEN", "REGEN (RE)"),
                ],
            },
        ],
        _ => vec![Group {
            label: "Export",
            icon: "plot",
            items: vec![app_b("saveas", "Save\nAs", |a| files::save(a, true), "Save as DXF or DWG"), b("plot", "Plot", "PLOT", "PLOT (Ctrl+P): plots to PDF")],
        }],
    }
}

// ------------------------------------------------------------------ widgets

fn layer_tools(app: &mut DraftworkApp, ui: &mut Ui) {
    dialogs::layer_combo(app, ui);
    ui.horizontal(|ui| {
        let dark = app.settings.theme == crate::settings::UiTheme::Dark;
        for (icon, cmd, tip) in [
            ("layoff", "LAYOFF", "Turn off the object's layer (LAYOFF)"),
            ("layfrz", "LAYFRZ", "Freeze the object's layer (LAYFRZ)"),
            ("laylck", "LAYLCK", "Lock the object's layer (LAYLCK)"),
            ("layulk", "LAYULK", "Unlock the object's layer (LAYULK)"),
            ("laymcur", "LAYMCUR", "Make the object's layer current (LAYMCUR)"),
            ("layon", "LAYON", "Turn all layers on (LAYON)"),
            ("laythw", "LAYTHW", "Thaw all layers (LAYTHW)"),
        ] {
            if tool_icon(ui, icon, 22.0, dark).on_hover_text(t!(tip)).clicked() {
                fired(ui);
                app.run_command(cmd);
            }
        }
    });
}

fn current_props(app: &mut DraftworkApp, ui: &mut Ui) {
    dialogs::current_props(app, ui);
}

fn hatch_pattern(app: &mut DraftworkApp, ui: &mut Ui) {
    ui.label(t!("Pattern:"));
    let current = app.engine.vars.hatch_pattern.clone();
    egui::ComboBox::from_id_salt("hatch_pat").selected_text(current.as_str()).width(120.0).show_ui(ui, |ui| {
        for n in draftwork_core::entity::pattern_names() {
            ui.selectable_value(&mut app.engine.vars.hatch_pattern, n.to_string(), n);
        }
    });
    ui.horizontal(|ui| {
        ui.label(t!("Scale"));
        ui.add(egui::DragValue::new(&mut app.engine.vars.hatch_scale).speed(0.05).range(0.001..=1e6));
    });
}

fn dim_style(app: &mut DraftworkApp, ui: &mut Ui) {
    let cur = app.doc.header.current_dim_style.clone();
    let names: Vec<String> = app.doc.dim_styles.iter().map(|s| s.name.clone()).collect();
    egui::ComboBox::from_id_salt("cur_dimstyle")
        .selected_text(cur.as_str())
        .width(130.0)
        .show_ui(ui, |ui| {
            for n in names {
                ui.selectable_value(&mut app.doc.header.current_dim_style, n.clone(), n);
            }
        })
        .response
        .on_hover_text(t!("Current style:"));
    // Sizes of the current style (DIMTXT / DIMASZ): existing dimensions follow.
    let mut st = app.doc.current_dim_style();
    let before = st.clone();
    for (label, v, tip) in [("Text", &mut st.text_height, "DIMTXT: dimension text height"), ("Arrows", &mut st.arrow_size, "DIMASZ: arrow size")] {
        ui.horizontal(|ui| {
            ui.add_sized([44.0, 18.0], egui::Label::new(egui::RichText::new(t!(label)).size(11.5)));
            ui.add(egui::DragValue::new(v).speed(0.05).range(0.01..=1e6).max_decimals(3)).on_hover_text(t!(tip));
        });
    }
    if st != before {
        let name = st.name.clone();
        app.doc.dim_styles.insert(st);
        app.doc.begin("DIMSTYLE");
        app.doc.regenerate_dimensions(|d| d.style == name);
        app.doc.commit();
    }
}

fn interface(app: &mut DraftworkApp, ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.checkbox(&mut app.settings.show_properties, t!("Properties (Ctrl+1)"));
            ui.checkbox(&mut app.settings.show_cmdline, t!("Command line (Ctrl+9)"));
            ui.checkbox(&mut app.settings.show_statusbar, t!("Status bar"));
        });
        ui.vertical(|ui| {
            ui.checkbox(&mut app.settings.show_ucs_icon, t!("UCS icon"));
            ui.checkbox(&mut app.settings.lineweight, t!("Lineweights"));
            ui.checkbox(&mut app.settings.grid, t!("Grid (F7)"));
        });
    });
}

fn theme_choice(app: &mut DraftworkApp, ui: &mut Ui) {
    ui.radio_value(&mut app.settings.theme, crate::settings::UiTheme::Dark, t!("Dark"));
    ui.radio_value(&mut app.settings.theme, crate::settings::UiTheme::Light, t!("Light"));
    if ui.button(t!("Options...")).clicked() {
        app.show_options = true;
    }
}

// ------------------------------------------------------------------ drawing

/// Marks that a ribbon command ran (closes the group menu it came from).
fn fired(ui: &Ui) {
    ui.data_mut(|d| d.insert_temp(Id::NULL.with("ribbon_fired"), true));
}

pub fn show(app: &mut DraftworkApp, ui: &mut Ui) {
    if !app.settings.show_ribbon {
        return;
    }
    let c = theme::ui(app.settings.theme);
    egui::Panel::top("ribbon")
        .resizable(false)
        .frame(Frame::NONE.fill(c.panel).inner_margin(Margin { left: 8, right: 8, top: 6, bottom: 4 }))
        .show(ui, |ui| {
            let height = TAB_ROW_HEIGHT + 1.0 + GROUP_HEIGHT;
            let (card, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            ui.painter().rect(card, 8.0, c.ribbon, Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
            let tab_row = Rect::from_min_size(card.min, vec2(card.width(), TAB_ROW_HEIGHT));
            tabs_row(app, ui, tab_row, &c);
            ui.painter().line_segment([pos2(card.left() + 1.0, tab_row.bottom()), pos2(card.right() - 1.0, tab_row.bottom())], Stroke::new(1.0, c.border));
            let groups_rect = Rect::from_min_max(pos2(card.left() + 4.0, tab_row.bottom() + 1.0), pos2(card.right() - 4.0, card.bottom()));
            let groups = tab_groups(app.ribbon_tab);
            draw_groups(app, ui, &groups, groups_rect, &c);
        });
}

fn tabs_row(app: &mut DraftworkApp, ui: &mut Ui, row: Rect, c: &theme::Ui) {
    let mut x = row.left() + 6.0;
    for (i, name) in TABS.iter().enumerate() {
        let label = t!(name);
        let active = app.ribbon_tab == i;
        let font = if active { FontId::new(13.0, theme::semibold()) } else { FontId::proportional(13.0) };
        let w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), c.text).size().x + 22.0;
        let rect = Rect::from_min_size(pos2(x, row.top() + 4.0), vec2(w, row.height() - 8.0));
        let resp = ui.interact(rect, Id::NULL.with(("ribbon_tab", i)), Sense::click());
        if active {
            ui.painter().rect_filled(rect, 6.0, c.active);
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, 6.0, c.hover);
        }
        let col = if active {
            c.selected_ink
        } else if resp.hovered() {
            c.text
        } else {
            c.text_dim
        };
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, font, col);
        if resp.clicked() {
            app.ribbon_tab = i;
        }
        x += w + 2.0;
    }
    let search = Rect::from_min_max(pos2(row.right() - SEARCH_WIDTH - 6.0, row.top() + 4.0), pos2(row.right() - 6.0, row.bottom() - 4.0));
    if search.left() > x + 10.0 {
        command_search(app, ui, search, c);
    }
}

/// "Search commands": finds commands by name, alias or description and runs them.
fn command_search(app: &mut DraftworkApp, ui: &mut Ui, rect: Rect, c: &theme::Ui) {
    let key = Id::NULL.with("ribbon_search");
    let mut query: String = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    let edit = egui::TextEdit::singleline(&mut query).hint_text(format!("🔍 {}", t!("Search commands"))).desired_width(rect.width()).margin(vec2(6.0, 3.0));
    let resp = child.add(edit);
    let q = query.trim().to_lowercase();
    let mut run: Option<&'static str> = None;
    if !q.is_empty() && (resp.has_focus() || resp.lost_focus()) {
        let found: Vec<(&'static str, &'static str, &'static str)> = app
            .engine
            .registry
            .all()
            .iter()
            .filter(|ci| {
                ci.name.to_lowercase().contains(&q)
                    || ci.display().to_lowercase().contains(&q)
                    || ci.aliases.iter().any(|a| a.to_lowercase() == q)
                    || ci.desc().to_lowercase().contains(&q)
            })
            .take(12)
            .map(|ci| (ci.name, ci.display(), ci.desc()))
            .collect();
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            run = found.first().map(|f| f.0);
        }
        egui::Area::new(key.with("results")).order(egui::Order::Foreground).fixed_pos(pos2(rect.right() - 340.0, rect.bottom() + 4.0)).show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(330.0);
                if found.is_empty() {
                    ui.label(egui::RichText::new(t!("No command found.")).color(c.text_dim));
                }
                for (name, display, desc) in &found {
                    let r = ui.add(egui::Button::new(egui::RichText::new(format!("{display}  —  {desc}"))).frame(false).min_size(vec2(320.0, 22.0)));
                    if r.clicked() {
                        run = Some(name);
                    }
                }
            });
        });
    }
    if let Some(name) = run {
        query.clear();
        app.run_command(name);
    }
    ui.data_mut(|d| d.insert_temp(key, query));
}

fn item_size(painter: &egui::Painter, item: &Item) -> ButtonSize {
    match item {
        Item::Button(b) => ButtonSize { width: button_width(painter, t!(b.label)), min_width: BUTTON_MIN_WIDTH },
        Item::Widget { width, .. } => ButtonSize { width: *width, min_width: *width },
    }
}

fn draw_groups(app: &mut DraftworkApp, ui: &mut Ui, groups: &[Group], rect: Rect, c: &theme::Ui) {
    let painter = ui.painter().clone();
    let sizes: Vec<PanelSize> = groups.iter().map(|g| PanelSize { buttons: g.items.iter().map(|i| item_size(&painter, i)).collect() }).collect();
    let plans = fit(&sizes, rect.width());
    let top = rect.top() + 3.0;
    let mut px = rect.left();
    let mut overflow = vec![];
    for (gi, (group, plan)) in groups.iter().zip(&plans).enumerate() {
        if plan.fit == Fit::More {
            overflow.push(gi);
            continue;
        }
        let width = plan.width();
        let label_rect = Rect::from_min_size(pos2(px + 4.0, top + BUTTON_HEIGHT + 3.0), vec2(width - 8.0, 18.0));
        if plan.fit == Fit::Collapsed {
            let br = Rect::from_min_size(pos2(px + 4.0, top), vec2(width - 8.0, BUTTON_HEIGHT + 18.0));
            let resp = ui.interact(br, Id::NULL.with(("ribbon_collapsed", group.label)), Sense::click());
            let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            if resp.hovered() || open {
                painter.rect_filled(br, 6.0, c.hover);
            }
            icons::paint(&painter, Rect::from_center_size(pos2(br.center().x, top + 18.0), vec2(28.0, 28.0)), group.icon, c.dark);
            let lines = button_lines(&painter, t!(group.label), br.width() - 6.0);
            paint_lines(ui, pos2(br.center().x, top + BUTTON_LABEL_TOP + 4.0), &lines, c.text);
            dropdown_arrow(&painter, pos2(br.center().x, br.bottom() - 6.0), c.text_dim);
            group_menu(app, &resp.on_hover_text(t!(group.label)), group);
        } else {
            // Buttons narrower than the group (a one-button group) are centred.
            let shown = plan.shown.min(group.items.len());
            let buttons_width: f32 = plan.widths.iter().take(shown).sum::<f32>() + shown.saturating_sub(1) as f32 * BUTTON_GAP;
            let mut x = px + 4.0 + ((width - 8.0 - buttons_width) / 2.0).max(0.0).floor();
            for (ii, item) in group.items.iter().take(shown).enumerate() {
                let w = plan.widths[ii];
                let slot = Rect::from_min_size(pos2(x, top), vec2(w, BUTTON_HEIGHT));
                match item {
                    Item::Button(btn) => draw_button(app, ui, slot, btn, c),
                    Item::Widget { key, draw, .. } => {
                        let builder = egui::UiBuilder::new().id_salt(("ribbon_widget", *key)).max_rect(slot.shrink2(vec2(2.0, 1.0))).layout(egui::Layout::top_down(egui::Align::Min));
                        let mut child = ui.new_child(builder);
                        child.spacing_mut().item_spacing.y = 3.0;
                        draw(app, &mut child);
                    }
                }
                x += w + BUTTON_GAP;
            }
            // The group's name; with ▾ it opens the menu with every command.
            let resp = ui.interact(label_rect, Id::NULL.with(("ribbon_group", group.label)), Sense::click());
            let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            if resp.hovered() || open {
                painter.rect_filled(label_rect, 5.0, c.hover);
            }
            let name = t!(group.label);
            let tw = painter.layout_no_wrap(name.to_string(), FontId::proportional(11.5), c.text_dim).size().x;
            painter.text(label_rect.center() - vec2(6.0, 0.0), Align2::CENTER_CENTER, name, FontId::proportional(11.5), c.text_dim);
            dropdown_arrow(&painter, pos2(label_rect.center().x + tw / 2.0, label_rect.center().y), c.text_dim);
            group_menu(app, &resp.on_hover_text(t!("All the commands of the group")), group);
        }
        px += width;
        painter.line_segment([pos2(px, top + 4.0), pos2(px, rect.bottom() - 6.0)], Stroke::new(1.0, c.border));
        px += PANEL_GAP;
    }
    if !overflow.is_empty() {
        let br = Rect::from_min_size(pos2(rect.right() - MORE_ROOM + 4.0, top), vec2(MORE_ROOM - 8.0, BUTTON_HEIGHT + 18.0));
        let resp = ui.interact(br, Id::NULL.with("ribbon_more"), Sense::click());
        if resp.hovered() {
            painter.rect_filled(br, 6.0, c.hover);
        }
        painter.text(br.center(), Align2::CENTER_CENTER, "»", FontId::proportional(20.0), c.text);
        let resp = resp.on_hover_text(t!("More commands"));
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_min_width(220.0);
            for gi in overflow {
                let g = &groups[gi];
                ui.menu_button(t!(g.label), |ui| group_menu_body(app, ui, g));
            }
        });
    }
}

/// The chevron of every ribbon menu.
fn dropdown_arrow(painter: &egui::Painter, at: Pos2, ink: Color32) {
    let s = Stroke::new(1.2, ink);
    painter.line_segment([at + vec2(-3.5, -1.5), at + vec2(0.0, 2.0)], s);
    painter.line_segment([at + vec2(0.0, 2.0), at + vec2(3.5, -1.5)], s);
}

fn draw_button(app: &mut DraftworkApp, ui: &mut Ui, slot: Rect, btn: &Button, c: &theme::Ui) {
    let label = t!(btn.label);
    let painter = ui.painter().clone();
    let is_split = !btn.variants.is_empty();
    // A split button runs its first variant from the icon half; the lower half opens the list.
    let main_rect = if is_split { Rect::from_min_max(slot.min, pos2(slot.right(), slot.top() + 31.0)) } else { slot };
    let lower = Rect::from_min_max(pos2(slot.left(), slot.top() + 31.0), slot.max);
    let id = Id::NULL.with(("ribbon_button", btn.label, btn.icon));
    let main = ui.interact(main_rect, id, Sense::click());
    let more = is_split.then(|| ui.interact(lower, id.with("more"), Sense::click()));
    // A picture for the documentation with this menu open.
    if let (Some(m), Some(open)) = (&more, app.shot.as_ref().and_then(|s| s.open.as_deref()))
        && open == btn.label
    {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(m));
    }
    let more_open = more.as_ref().is_some_and(|m| egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(m)));
    let hovered = main.hovered() || more.as_ref().is_some_and(|m| m.hovered()) || more_open;
    if hovered {
        painter.rect_filled(slot, 6.0, if is_split { c.hover.gamma_multiply(0.6) } else { c.hover });
        if is_split {
            painter.rect_filled(if main.hovered() { main_rect } else { lower }, 6.0, c.hover);
        }
    }
    icons::paint(&painter, Rect::from_center_size(pos2(slot.center().x, slot.top() + 16.0), vec2(26.0, 26.0)), btn.icon, c.dark);
    let lines = button_lines(&painter, label, slot.width() - 6.0);
    paint_lines(ui, pos2(slot.center().x, slot.top() + BUTTON_LABEL_TOP), &lines, c.text);
    if is_split {
        dropdown_arrow(&painter, pos2(slot.center().x, slot.bottom() - 3.0), c.text_dim);
    }
    if rich_tip(main, btn.icon, label, t!(btn.tip), c.dark).clicked() {
        fired(ui);
        btn.act.run(app);
    }
    if let Some(m) = more {
        egui::Popup::menu(&m).show(|ui| {
            ui.set_min_width(220.0);
            for (icon, vlabel, tokens) in btn.variants {
                if icons::menu_item(ui, icon, vlabel, "").clicked() {
                    app.run_macro(tokens);
                    ui.close();
                }
            }
        });
    }
}

/// The menu of a group (from its name, or its collapsed button).
fn group_menu(app: &mut DraftworkApp, resp: &egui::Response, group: &Group) {
    let has_widgets = group.items.iter().any(|i| matches!(i, Item::Widget { .. }));
    let behavior = if has_widgets { egui::PopupCloseBehavior::CloseOnClickOutside } else { egui::PopupCloseBehavior::CloseOnClick };
    egui::Popup::menu(resp).close_behavior(behavior).show(|ui| {
        ui.data_mut(|d| d.remove_temp::<bool>(Id::NULL.with("ribbon_fired")));
        group_menu_body(app, ui, group);
        if ui.data_mut(|d| d.remove_temp::<bool>(Id::NULL.with("ribbon_fired"))).unwrap_or(false) {
            ui.close();
        }
    });
}

fn group_menu_body(app: &mut DraftworkApp, ui: &mut Ui, group: &Group) {
    ui.set_min_width(240.0);
    for item in &group.items {
        match item {
            Item::Button(btn) => {
                if icons::menu_item(ui, btn.icon, &btn.label.replace('\n', " "), "").clicked() {
                    fired(ui);
                    btn.act.run(app);
                    ui.close();
                }
                for (icon, vlabel, tokens) in btn.variants.iter().skip(1) {
                    ui.horizontal(|ui| {
                        ui.add_space(18.0);
                        if icons::menu_item(ui, icon, vlabel, "").clicked() {
                            fired(ui);
                            app.run_macro(tokens);
                            ui.close();
                        }
                    });
                }
            }
            Item::Widget { draw, .. } => {
                ui.separator();
                draw(app, ui);
            }
        }
    }
}

// ------------------------------------------------------------------ shared helpers

/// Resizing from the edges when the window has no system decorations.
pub fn resize_borders(ctx: &egui::Context) {
    use egui::{CursorIcon, ResizeDirection as D};
    let (max, rect, pos, pressed) = ctx.input(|i| (i.viewport().maximized.unwrap_or(false), i.viewport_rect(), i.pointer.hover_pos(), i.pointer.primary_pressed()));
    if max {
        return;
    }
    let Some(p) = pos else { return };
    let m = 5.0;
    let (l, r, t, b) = (p.x - rect.left() < m, rect.right() - p.x < m, p.y - rect.top() < m, rect.bottom() - p.y < m);
    let dir = match (l, r, t, b) {
        (true, _, true, _) => Some((D::NorthWest, CursorIcon::ResizeNorthWest)),
        (_, true, true, _) => Some((D::NorthEast, CursorIcon::ResizeNorthEast)),
        (true, _, _, true) => Some((D::SouthWest, CursorIcon::ResizeSouthWest)),
        (_, true, _, true) => Some((D::SouthEast, CursorIcon::ResizeSouthEast)),
        (true, ..) => Some((D::West, CursorIcon::ResizeWest)),
        (_, true, ..) => Some((D::East, CursorIcon::ResizeEast)),
        (_, _, true, _) => Some((D::North, CursorIcon::ResizeNorth)),
        (_, _, _, true) => Some((D::South, CursorIcon::ResizeSouth)),
        _ => None,
    };
    if let Some((d, icon)) = dir {
        ctx.set_cursor_icon(icon);
        if pressed {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
        }
    }
}

/// Icon-only button.
pub fn tool_icon(ui: &mut Ui, icon: &str, size: f32, dark: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    icons::paint(ui.painter(), rect.shrink(2.0), icon, dark);
    resp
}

/// Rich tooltip: large icon, command name and description.
fn rich_tip(resp: egui::Response, icon: &str, label: &str, tip: &str, dark: bool) -> egui::Response {
    let label = label.replace('\n', " ");
    resp.on_hover_ui(|ui| {
        ui.set_max_width(320.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
            icons::paint(ui.painter(), r, icon, dark);
            ui.vertical(|ui| {
                ui.label(egui::RichText::new(&label).family(theme::semibold()).size(14.0));
                // "NAME (alias): description" → name line + description.
                match tip.split_once(':') {
                    Some((cmd, desc)) => {
                        ui.label(egui::RichText::new(desc.trim()).size(12.5));
                        ui.label(egui::RichText::new(tf!("Command: {}", cmd.trim())).size(11.5).color(theme::ACCENT));
                    }
                    None => {
                        ui.label(egui::RichText::new(tf!("Command: {}", tip)).size(11.5).color(theme::ACCENT));
                    }
                }
            });
        });
        ui.separator();
        ui.label(egui::RichText::new(t!("Press F1 for the full list of commands")).size(11.0).italics());
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panels(n: usize, buttons: usize) -> Vec<PanelSize> {
        (0..n).map(|_| PanelSize { buttons: vec![ButtonSize { width: 70.0, min_width: BUTTON_MIN_WIDTH }; buttons] }).collect()
    }

    #[test]
    fn fit_steps_down_without_dropping_anything() {
        let p = panels(3, 4);
        let full: f32 = p.iter().map(|g| Plan::full(g).width() + PANEL_GAP).sum();
        // Room for everything: nothing changes.
        assert!(fit(&p, full).iter().all(|pl| pl.fit == Fit::Buttons && pl.shown == 4));
        // A little less: buttons narrow, still all shown.
        let narrowed = fit(&p, full - 20.0);
        assert!(narrowed.iter().all(|pl| pl.shown == 4) && narrowed.iter().any(|pl| pl.widths.iter().any(|w| *w < 70.0)));
        // Much less: groups collapse.
        let tight = fit(&p, 3.0 * (COLLAPSED_WIDTH + PANEL_GAP));
        assert!(tight.iter().all(|pl| pl.fit == Fit::Collapsed));
        // Less than one collapsed button each: the last group goes into the » menu.
        let tiny = fit(&p, 2.0 * (COLLAPSED_WIDTH + PANEL_GAP) + MORE_ROOM);
        assert_eq!(tiny.iter().filter(|pl| pl.fit == Fit::More).count(), 1);
        assert_eq!(tiny.last().unwrap().fit, Fit::More);
    }

    #[test]
    fn every_tab_has_groups() {
        for t in 0..TABS.len() {
            assert!(!tab_groups(t).is_empty());
        }
    }
}
