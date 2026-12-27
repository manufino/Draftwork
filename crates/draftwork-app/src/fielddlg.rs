// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Field (FIELD): the field names, their formats, the preview and the field expression,
//! as the AutoCAD window. OK gives the code to the FIELD command, which places it.

use crate::app::DraftworkApp;
use draftwork_core::EntityId;
use draftwork_core::fields::{FieldContext, evaluate, object_code, object_properties, variable_code};
use draftwork_i18n::t;

/// The field names of the window and the variable of each (`None`: an object).
const NAMES: [(&str, Option<&str>); 14] = [
    ("Date", Some("Date")),
    ("CreateDate", Some("CreateDate")),
    ("SaveDate", Some("SaveDate")),
    ("Filename", Some("Filename")),
    ("Login", Some("Login")),
    ("CurrentLayout", Some("ctab")),
    ("Title", Some("Title")),
    ("Subject", Some("Subject")),
    ("Author", Some("Author")),
    ("Keywords", Some("Keywords")),
    ("Comments", Some("Comments")),
    ("LastSavedBy", Some("LastSavedBy")),
    ("HyperlinkBase", Some("HyperlinkBase")),
    ("Object", None),
];

/// The date formats offered (Windows pictures; empty: the short date of the system).
const DATE_FORMATS: [&str; 12] =
    ["", "%#x", "dd/MM/yyyy", "d/M/yyyy", "M/d/yyyy", "yyyy-MM-dd", "dddd, MMMM d, yyyy", "d MMMM yyyy", "MMMM d, yyyy", "HH:mm", "h:mm tt", "yyyy-MM-dd HH:mm:ss"];

/// The cases of texts (%tc1 to %tc4).
const CASES: [&str; 5] = ["(none)", "Uppercase", "Lowercase", "First capital", "Title case"];

/// The window while the FIELD command waits for it.
#[derive(Clone, Debug, Default)]
pub struct FieldDialog {
    name: usize,
    date: String,
    /// Filename: 0 the name only, 1 the folder, 2 the path and name.
    path: u8,
    extension: bool,
    case: u32,
    object: Option<EntityId>,
    property: String,
    precision: u8,
    /// Hidden while an object is picked.
    picking: bool,
}

impl FieldDialog {
    pub fn new() -> Self {
        FieldDialog { precision: 2, ..Default::default() }
    }

    /// The field code of the choices.
    fn code(&self) -> Option<String> {
        let tc = if self.case > 0 { format!("%tc{}", self.case) } else { String::new() };
        match NAMES[self.name].1 {
            Some("Date") | Some("CreateDate") | Some("SaveDate") => Some(variable_code(NAMES[self.name].1?, &self.date)),
            Some("Filename") => {
                let fn_code = match (self.path, self.extension) {
                    (0, false) => "%fn2",
                    (0, true) => "%fn6",
                    (1, _) => "%fn1",
                    (_, false) => "%fn3",
                    (_, true) => "",
                };
                Some(variable_code("Filename", &format!("{tc}{fn_code}")))
            }
            Some(v) => Some(variable_code(v, &tc)),
            None => {
                let id = self.object?;
                if self.property.is_empty() {
                    return None;
                }
                let format = if self.property == "Layer" { tc } else { format!("%lu2%pr{}", self.precision) };
                Some(object_code(id, &self.property, &format))
            }
        }
    }
}

/// The window, while it is open.
pub fn show(app: &mut DraftworkApp, ctx: &egui::Context) {
    let Some(mut dlg) = app.field.take() else { return };
    // The command was ended on the command line.
    if app.engine.active_name() != Some("FIELD") {
        return;
    }
    if dlg.picking {
        app.field = Some(dlg);
        return;
    }
    let mut fields = FieldContext::new(app.doc.file_path.as_deref());
    fields.layout = app.active_layout.and_then(|i| app.doc.layouts.get(i)).map_or_else(|| "Model".to_string(), |l| l.name.clone());
    let mut open = true;
    let mut action = None;
    let window = egui::Window::new(t!("Field")).open(&mut open).resizable(false);
    crate::dialogs::centered(window, ctx, "field").show(ctx, |ui| {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.label(t!("Field names:"));
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_width(150.0);
                    for (i, (name, _)) in NAMES.iter().enumerate() {
                        if ui.selectable_label(dlg.name == i, *name).clicked() {
                            dlg.name = i;
                            dlg.case = 0;
                        }
                    }
                });
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.set_min_width(300.0);
                match NAMES[dlg.name].1 {
                    Some("Date") | Some("CreateDate") | Some("SaveDate") => {
                        ui.label(t!("Date format:"));
                        ui.text_edit_singleline(&mut dlg.date);
                        ui.label(t!("Examples:"));
                        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                            for f in DATE_FORMATS {
                                let sample = draftwork_core::fields::date(fields.now, f, fields.system_locale);
                                if ui.selectable_label(dlg.date == f, sample).clicked() {
                                    dlg.date = f.to_string();
                                }
                            }
                        });
                    }
                    Some("Filename") => {
                        ui.radio_value(&mut dlg.path, 0, t!("Filename only"));
                        ui.radio_value(&mut dlg.path, 1, t!("Path only"));
                        ui.radio_value(&mut dlg.path, 2, t!("Path and filename"));
                        ui.add_enabled(dlg.path != 1, egui::Checkbox::new(&mut dlg.extension, t!("Display file extension")));
                        case_combo(ui, &mut dlg.case);
                    }
                    Some(_) => case_combo(ui, &mut dlg.case),
                    None => {
                        ui.horizontal(|ui| {
                            let kind = dlg.object.and_then(|id| app.doc.entity(id)).map(|e| e.type_name());
                            ui.label(t!("Object type:"));
                            ui.strong(kind.map_or_else(|| t!("(none)").to_string(), |k| t!(k).to_string()));
                            if ui.button(t!("Select object")).clicked() {
                                action = Some(Action::Pick);
                            }
                        });
                        let props = dlg.object.map(|id| object_properties(&app.doc, id)).unwrap_or_default();
                        if !props.contains(&dlg.property.as_str()) {
                            dlg.property = props.first().map(|p| p.to_string()).unwrap_or_default();
                        }
                        ui.label(t!("Property:"));
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.set_min_width(200.0);
                            for p in &props {
                                if ui.selectable_label(dlg.property == *p, *p).clicked() {
                                    dlg.property = p.to_string();
                                }
                            }
                        });
                        if dlg.property == "Layer" {
                            case_combo(ui, &mut dlg.case);
                        } else if !props.is_empty() {
                            ui.horizontal(|ui| {
                                ui.label(t!("Precision:"));
                                egui::ComboBox::from_id_salt("field_prec").selected_text(format!("{:.*}", dlg.precision as usize, 0.0)).show_ui(ui, |ui| {
                                    for p in 0..=8u8 {
                                        ui.selectable_value(&mut dlg.precision, p, format!("{:.*}", p as usize, 0.0));
                                    }
                                });
                            });
                        }
                    }
                }
            });
        });
        ui.separator();
        let code = dlg.code();
        let value = code.as_deref().and_then(|c| evaluate(&app.doc, c, &fields, false));
        ui.horizontal(|ui| {
            ui.label(t!("Preview:"));
            ui.strong(value.clone().unwrap_or_else(|| "####".into()));
        });
        ui.label(t!("Field expression:"));
        ui.monospace(code.clone().unwrap_or_default());
        ui.separator();
        ui.horizontal(|ui| {
            if ui.add_enabled(code.is_some(), egui::Button::new(t!("OK"))).clicked() {
                action = Some(Action::Ok);
            }
            if ui.button(t!("Cancel")).clicked() {
                action = Some(Action::Cancel);
            }
        });
    });
    let tol = app.pick_tol();
    let cursor = app.cursor.unwrap_or(app.view.center);
    match action {
        Some(Action::Ok) => {
            if let Some(code) = dlg.code() {
                app.engine.text(&code, cursor, &mut app.doc, &mut app.selection, tol);
            }
        }
        Some(Action::Pick) => {
            // The command waits for an object; the window comes back with it.
            dlg.picking = true;
            app.field = Some(dlg);
        }
        Some(Action::Cancel) => app.engine.cancel(&mut app.doc, &mut app.selection, tol),
        None if !open => app.engine.cancel(&mut app.doc, &mut app.selection, tol),
        None => app.field = Some(dlg),
    }
}

enum Action {
    Ok,
    Pick,
    Cancel,
}

fn case_combo(ui: &mut egui::Ui, case: &mut u32) {
    ui.horizontal(|ui| {
        ui.label(t!("Format:"));
        egui::ComboBox::from_id_salt("field_case").selected_text(t!(CASES[*case as usize])).show_ui(ui, |ui| {
            for (i, c) in CASES.iter().enumerate() {
                ui.selectable_value(case, i as u32, t!(c));
            }
        });
    });
}

/// The FIELD command asks for the window, with the object picked for it.
pub fn request(app: &mut DraftworkApp, object: Option<EntityId>) {
    let mut dlg = app.field.take().unwrap_or_else(FieldDialog::new);
    dlg.picking = false;
    if let Some(id) = object {
        dlg.object = Some(id);
        dlg.name = NAMES.len() - 1;
    }
    app.field = Some(dlg);
}
