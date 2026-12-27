// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Shortcut (right-click) menus of the drawing area, AutoCAD style.

use crate::app::DraftworkApp;
use crate::icons::menu_item;
use egui::Ui;
use draftwork_core::OsnapModes;

/// Icon of an object snap mode.
pub fn osnap_icon(flag: u32) -> &'static str {
    match flag {
        OsnapModes::ENDPOINT => "os_end",
        OsnapModes::MIDPOINT => "os_mid",
        OsnapModes::CENTER => "os_cen",
        OsnapModes::NODE => "os_node",
        OsnapModes::QUADRANT => "os_quad",
        OsnapModes::INTERSECTION => "os_int",
        OsnapModes::INSERTION => "os_ins",
        OsnapModes::PERPENDICULAR => "os_per",
        OsnapModes::TANGENT => "os_tan",
        _ => "os_nea",
    }
}

/// Object snap override list (one-shot snap for the next point).
fn osnap_override_items(app: &mut DraftworkApp, ui: &mut Ui) {
    for (flag, name) in OsnapModes::ALL {
        if menu_item(ui, osnap_icon(flag), name, "").clicked() {
            app.osnap_override = Some(flag);
            app.engine.print(tf!("Temporary snap: {}", t!(name)));
            ui.close();
        }
    }
    ui.separator();
    if menu_item(ui, "cancel", "None", "").clicked() {
        app.osnap_override = Some(0);
        ui.close();
    }
    if menu_item(ui, "st_osnap", "Object Snap Settings...", "").clicked() {
        app.show_osnap = true;
        ui.close();
    }
}

fn cmd_item(app: &mut DraftworkApp, ui: &mut Ui, icon: &str, label: &str, cmd: &str) {
    let sc = app.shortcut_label(cmd);
    if menu_item(ui, icon, label, &sc).clicked() {
        app.run_command(cmd);
        ui.close();
    }
}

/// Icon of a command for menus (falls back to a generic glyph).
pub fn command_icon(name: &str) -> &'static str {
    match name {
        "LINE" => "line",
        "PLINE" => "pline",
        "CIRCLE" => "circle",
        "ARC" => "arc",
        "RECTANG" | "RECTANGCENTER" => "rect",
        "POLYGON" => "polygon",
        "ELLIPSE" => "ellipse",
        "SPLINE" => "spline",
        "MLEADER" => "leader",
        "TABLE" => "table",
        "DONUT" => "donut",
        "REVCLOUD" => "revcloud",
        "MOVE" => "move",
        "COPY" => "copy",
        "DDPTYPE" => "ptype",
        "UNITS" => "units",
        "PASTECLIP" => "paste",
        "PASTEBLOCK" => "paste_block",
        "PASTEORIG" => "paste_orig",
        "COPYCLIP" => "copyclip",
        "COPYBASE" => "copybase",
        "CUTCLIP" => "cut",
        "ROTATE" => "rotate",
        "SCALE" => "scale",
        "MIRROR" => "mirror",
        "OFFSET" => "offset",
        "TRIM" => "trim",
        "EXTEND" => "extend",
        "FILLET" => "fillet",
        "CHAMFER" => "chamfer",
        "ERASE" => "erase",
        "EXPLODE" => "explode",
        "HATCH" => "hatch",
        "STRETCH" => "stretch",
        "ARRAYRECT" => "array",
        "ARRAYPOLAR" => "arraypolar",
        "BREAK" | "BREAKATPOINT" => "break",
        "MTEXT" => "mtext",
        "FIELD" => "field",
        "TEXT" => "text",
        "MATCHPROP" => "matchprop",
        "DIST" => "dist",
        "LIST" => "list",
        "ZOOM" => "zoom",
        "LAYER" => "layers",
        "JOIN" => "join",
        "LENGTHEN" => "lengthen",
        "ALIGN" => "align",
        "ARRAYPATH" => "arraypath",
        "PLOT" => "plot",
        "INSERT" | "INSERTCMD" => "block_insert",
        "BLOCK" => "block_create",
        "DIMLINEAR" => "dim_lin",
        "DIMALIGNED" => "dim_ali",
        "DIMANGULAR" => "dim_ang",
        "DIMRADIUS" => "dim_rad",
        "DIMDIAMETER" => "dim_dia",
        "DIMCONTINUE" => "dim_cont",
        "DIMBASELINE" => "dim_base",
        _ => "repeat",
    }
}

/// Right-click menu of the drawing area.
pub fn canvas_menu(app: &mut DraftworkApp, ui: &mut Ui) {
    ui.set_min_width(240.0);
    if app.context_osnap {
        ui.label(egui::RichText::new(t!("Temporary object snap")).strong());
        ui.separator();
        osnap_override_items(app, ui);
        return;
    }
    if let Some(prompt) = app.engine.prompt().cloned() {
        // Menu during a command: Enter, Cancel, the prompt options, snaps.
        if menu_item(ui, "enter", "Enter", "").clicked() {
            app.enter();
            ui.close();
        }
        if menu_item(ui, "cancel", "Cancel", "Esc").clicked() {
            app.escape();
            ui.close();
        }
        if !prompt.keywords.is_empty() {
            ui.separator();
            for k in &prompt.keywords {
                if menu_item(ui, "", &k.display_label(), &k.display_key()).clicked() {
                    app.input = k.key.clone();
                    app.submit_input();
                    ui.close();
                }
            }
        }
        ui.separator();
        ui.menu_button(t!("Snap Overrides"), |ui| osnap_override_items(app, ui));
        if menu_item(ui, "zoom_ext", "Zoom Extents", "").clicked() {
            app.zoom_extents();
            ui.close();
        }
        return;
    }
    // Menu with no active command.
    if let Some(last) = app.engine.last_command().map(str::to_string) {
        let label = app.engine.registry.find(&last).map(|c| c.display()).unwrap_or(&last).to_string();
        if menu_item(ui, "repeat", &tf!("Repeat {}", label), t!("Space")).clicked() {
            app.run_command(&last);
            ui.close();
        }
    }
    let recent: Vec<&'static str> = app.engine.recent.clone();
    if !recent.is_empty() {
        ui.menu_button(t!("Recent Input"), |ui| {
            for name in recent {
                let label = app.engine.registry.find(name).map(|c| c.display()).unwrap_or(name);
                if menu_item(ui, command_icon(name), label, "").clicked() {
                    app.run_command(name);
                    ui.close();
                }
            }
        });
    }
    ui.separator();
    if !app.selection.is_empty() {
        cmd_item(app, ui, "erase", "Erase", "ERASE");
        cmd_item(app, ui, "move", "Move", "MOVE");
        cmd_item(app, ui, "copy", "Copy Selection", "COPY");
        cmd_item(app, ui, "scale", "Scale", "SCALE");
        cmd_item(app, ui, "rotate", "Rotate", "ROTATE");
        cmd_item(app, ui, "mirror", "Mirror", "MIRROR");
        cmd_item(app, ui, "explode", "Explode", "EXPLODE");
        cmd_item(app, ui, "matchprop", "Match Properties", "MATCHPROP");
        ui.separator();
        if menu_item(ui, "deselect", "Deselect All", "Esc").clicked() {
            app.selection.clear();
            ui.close();
        }
        if menu_item(ui, "properties", "Properties", &app.shortcut_label("@properties")).clicked() {
            app.settings.show_properties = true;
            ui.close();
        }
        ui.separator();
    }
    // As AutoCAD: what goes to and comes from the clipboard.
    let full = app.engine.vars.clipboard.is_some();
    let some = !app.selection.is_empty();
    ui.menu_button(t!("Clipboard"), |ui| {
        for (icon, label, cmd, keys, on) in [
            ("cut", "Cut", "CUTCLIP", "Ctrl+X", some),
            ("copyclip", "Copy", "COPYCLIP", "Ctrl+C", some),
            ("copybase", "Copy with Base Point", "COPYBASE", "", true),
            ("paste", "Paste", "PASTECLIP", "Ctrl+V", full),
            ("paste_block", "Paste as Block", "PASTEBLOCK", "Ctrl+Shift+V", full),
            ("paste_orig", "Paste to Original Coordinates", "PASTEORIG", "", full),
        ] {
            if ui.add_enabled_ui(on, |ui| menu_item(ui, icon, label, keys)).inner.clicked() {
                app.run_command(cmd);
                ui.close();
            }
        }
    });
    ui.separator();
    if menu_item(ui, "undo", "Undo", &app.shortcut_label("U")).clicked() {
        app.run_command("U");
        ui.close();
    }
    if menu_item(ui, "redo", "Redo", &app.shortcut_label("REDO")).clicked() {
        app.run_command("REDO");
        ui.close();
    }
    ui.separator();
    if menu_item(ui, "pan", "Pan", t!("middle button")).clicked() {
        app.engine.print("Pan: drag with the middle mouse button.");
        ui.close();
    }
    if menu_item(ui, "zoom_ext", "Zoom Extents", t!("middle double-click")).clicked() {
        app.zoom_extents();
        ui.close();
    }
    cmd_item(app, ui, "zoom_win", "Zoom Window", "ZOOM");
    ui.separator();
    if menu_item(ui, "select", "Select All", &app.shortcut_label("@selectall")).clicked() {
        app.do_action("@selectall");
        ui.close();
    }
    if menu_item(ui, "select", "Quick Select...", "").clicked() {
        app.run_command("QSELECT");
        ui.close();
    }
    if menu_item(ui, "gear", "Options...", "").clicked() {
        app.show_options = true;
        ui.close();
    }
}
