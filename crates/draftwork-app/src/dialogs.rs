// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Windows and panels: Properties, Layer manager, Options, OSNAP, commands, save prompt.

use crate::app::{Pending, DraftworkApp};
use crate::settings::{DraftSettings, UiTheme};
use crate::{files, theme};
use egui::{Color32, ComboBox, Context, DragValue, Id, RichText, Sense, Ui, vec2};
use draftwork_core::entity::*;
use draftwork_core::{Color, Document, Entity, EntityId, Layer, LineWeight, OsnapModes};
use draftwork_geom::{deg_to_rad, rad_to_deg};

// ------------------------------------------------------------------ helpers

fn swatch(ui: &mut Ui, c: Color) {
    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
    let rgb = c.rgb();
    let col = match c {
        Color::ByLayer | Color::ByBlock => Color32::TRANSPARENT,
        _ => Color32::from_rgb(rgb.0, rgb.1, rgb.2),
    };
    ui.painter().rect_filled(rect, 1.0, col);
    ui.painter().rect_stroke(rect, 1.0, egui::Stroke::new(1.0, Color32::GRAY), egui::StrokeKind::Inside);
}

/// Color picker with the ACI palette. Returns true if changed.
pub fn color_picker(ui: &mut Ui, color: &mut Color, allow_by: bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        swatch(ui, *color);
        ui.menu_button(color.display_name(), |ui| {
            if allow_by {
                for c in [Color::ByLayer, Color::ByBlock] {
                    if ui.button(c.display_name()).clicked() {
                        *color = c;
                        changed = true;
                        ui.close();
                    }
                }
                ui.separator();
            }
            for i in 1..=9u8 {
                let c = Color::Aci(i);
                ui.horizontal(|ui| {
                    swatch(ui, c);
                    if ui.button(c.display_name()).clicked() {
                        *color = c;
                        changed = true;
                        ui.close();
                    }
                });
            }
            ui.separator();
            ui.label(t!("AutoCAD Color Index (ACI)"));
            egui::Grid::new("aci_grid").spacing(vec2(1.0, 1.0)).show(ui, |ui| {
                for row in 0..10u8 {
                    for col in 0..24u8 {
                        let idx = 10 + col * 10 + row;
                        let rgb = draftwork_core::color::aci_to_rgb(idx);
                        let (rect, resp) = ui.allocate_exact_size(vec2(11.0, 11.0), Sense::click());
                        ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(rgb.0, rgb.1, rgb.2));
                        if resp.on_hover_text(tf!("Color {}", idx)).clicked() {
                            *color = Color::Aci(idx);
                            changed = true;
                            ui.close();
                        }
                    }
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                for idx in 250..=255u8 {
                    let rgb = draftwork_core::color::aci_to_rgb(idx);
                    let (rect, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
                    ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(rgb.0, rgb.1, rgb.2));
                    if resp.on_hover_text(tf!("Color {}", idx)).clicked() {
                        *color = Color::Aci(idx);
                        changed = true;
                        ui.close();
                    }
                }
            });
        });
    });
    changed
}

fn linetype_combo(ui: &mut Ui, id: &str, doc: &Document, value: &mut String, allow_by: bool) -> bool {
    let mut changed = false;
    // ByLayer / ByBlock / Continuous are shown translated; the stored names stay English.
    let shown = |n: &str| -> String {
        if ["ByLayer", "ByBlock", "Continuous"].iter().any(|k| k.eq_ignore_ascii_case(n)) { t!(n).to_string() } else { n.to_string() }
    };
    ComboBox::from_id_salt(id).selected_text(shown(value)).width(140.0).show_ui(ui, |ui| {
        for lt in doc.linetypes.iter() {
            let by = lt.name.eq_ignore_ascii_case("ByLayer") || lt.name.eq_ignore_ascii_case("ByBlock");
            if by && !allow_by {
                continue;
            }
            if ui.selectable_label(value.eq_ignore_ascii_case(&lt.name), shown(&lt.name)).on_hover_text(&lt.description).clicked() {
                *value = lt.name.clone();
                changed = true;
            }
        }
    });
    changed
}

fn lineweight_combo(ui: &mut Ui, id: &str, value: &mut LineWeight, allow_by: bool) -> bool {
    let mut changed = false;
    ComboBox::from_id_salt(id).selected_text(value.display_name()).width(110.0).show_ui(ui, |ui| {
        let mut opts = vec![];
        if allow_by {
            opts.push(LineWeight::ByLayer);
            opts.push(LineWeight::ByBlock);
        }
        opts.push(LineWeight::Default);
        opts.extend(LineWeight::STANDARD.iter().map(|v| LineWeight::Value(*v)));
        for o in opts {
            if ui.selectable_label(*value == o, o.display_name()).clicked() {
                *value = o;
                changed = true;
            }
        }
    });
    changed
}

/// Value shared by the whole selection (None if different).
fn common<T: PartialEq + Clone>(doc: &Document, ids: &[EntityId], f: impl Fn(&Entity) -> T) -> Option<T> {
    let mut it = ids.iter().filter_map(|id| doc.entity(*id));
    let first = f(it.next()?);
    it.all(|e| f(e) == first).then_some(first)
}

fn apply_to_selection(app: &mut DraftworkApp, name: &str, f: impl Fn(&mut Entity)) {
    app.doc.begin(name);
    for id in app.selection.clone() {
        if !app.doc.is_locked(id) {
            app.doc.modify(id, |e| f(e));
        }
    }
    app.doc.commit();
}

// ------------------------------------------------------------------ ribbon: layers and properties

/// Drop-down list of the current layer (or of the selection layer).
pub fn layer_combo(app: &mut DraftworkApp, ui: &mut Ui) {
    let sel_layer = if app.selection.is_empty() {
        Some(app.doc.header.current_layer.clone())
    } else {
        common(&app.doc, &app.selection, |e| e.layer.clone())
    };
    let shown = sel_layer.clone().unwrap_or_else(|| "*VARI*".into());
    let mut chosen = None;
    let layers: Vec<Layer> = app.doc.layers.iter().cloned().collect();
    ui.horizontal(|ui| {
        if let Some(l) = app.doc.layers.get(&shown) {
            swatch(ui, l.color);
        }
        ComboBox::from_id_salt("layer_combo").selected_text(&shown).width(170.0).height(400.0).show_ui(ui, |ui| {
            for l in &layers {
                ui.horizontal(|ui| {
                    ui.label(if l.on { "💡" } else { "⚫" });
                    ui.label(if l.frozen { "❄" } else { "☀" });
                    ui.label(if l.locked { "🔒" } else { "🔓" });
                    swatch(ui, l.color);
                    if ui.selectable_label(sel_layer.as_deref() == Some(&l.name), &l.name).clicked() {
                        chosen = Some(l.name.clone());
                    }
                });
            }
        });
    });
    if let Some(name) = chosen {
        if app.selection.is_empty() {
            app.doc.header.current_layer = name;
        } else {
            apply_to_selection(app, "LAYER", |e| e.layer = name.clone());
        }
    }
}

/// Ribbon Properties panel: color, linetype, lineweight.
pub fn current_props(app: &mut DraftworkApp, ui: &mut Ui) {
    let sel = !app.selection.is_empty();
    let mut color = if sel {
        common(&app.doc, &app.selection, |e| e.color).unwrap_or(Color::ByLayer)
    } else {
        app.doc.header.current_color
    };
    if color_picker(ui, &mut color, true) {
        if sel {
            apply_to_selection(app, "COLOR", |e| e.color = color);
        } else {
            app.doc.header.current_color = color;
        }
    }
    let mut lt = if sel {
        common(&app.doc, &app.selection, |e| e.linetype.clone()).unwrap_or_else(|| "*VARI*".into())
    } else {
        app.doc.header.current_linetype.clone()
    };
    if linetype_combo(ui, "rb_lt", &app.doc, &mut lt, true) {
        if sel {
            apply_to_selection(app, "LINETYPE", |e| e.linetype = lt.clone());
        } else {
            app.doc.header.current_linetype = lt;
        }
    }
    let mut lw = if sel {
        common(&app.doc, &app.selection, |e| e.lineweight).unwrap_or(LineWeight::ByLayer)
    } else {
        app.doc.header.current_lineweight
    };
    if lineweight_combo(ui, "rb_lw", &mut lw, true) {
        if sel {
            apply_to_selection(app, "LINEWEIGHT", |e| e.lineweight = lw);
        } else {
            app.doc.header.current_lineweight = lw;
        }
    }
}

// ------------------------------------------------------------------ Properties palette

/// Where the Properties palette is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PaletteDock {
    Left,
    Right,
    Float,
}

impl PaletteDock {
    fn of(app: &DraftworkApp) -> Self {
        match app.settings.props_dock.as_str() {
            "right" => PaletteDock::Right,
            "float" => PaletteDock::Float,
            _ => PaletteDock::Left,
        }
    }

    fn code(self) -> &'static str {
        match self {
            PaletteDock::Left => "left",
            PaletteDock::Right => "right",
            PaletteDock::Float => "float",
        }
    }
}

/// Opens a window at the center of the screen every time it appears (it can then be
/// moved), as the AutoCAD dialogs.
pub fn centered<'a>(w: egui::Window<'a>, ctx: &Context, key: &str) -> egui::Window<'a> {
    let id = Id::NULL.with(("window_shown", key));
    let pass = ctx.cumulative_pass_nr();
    let last: Option<u64> = ctx.data(|d| d.get_temp(id));
    ctx.data_mut(|d| d.insert_temp(id, pass));
    let center = ctx.content_rect().center();
    let w = w.pivot(egui::Align2::CENTER_CENTER);
    if last.is_none_or(|l| l + 1 < pass) { w.current_pos(center) } else { w.default_pos(center) }
}

/// Properties palette, as in AutoCAD: docked on the left or on the right, floating
/// (movable and resizable anywhere) or collapsed to a thin strip (auto-hide).
pub fn properties_panel(app: &mut DraftworkApp, ui: &mut Ui) {
    let dock = PaletteDock::of(app);
    let ctx = ui.ctx().clone();
    if app.settings.props_collapsed && dock != PaletteDock::Float {
        let panel = if dock == PaletteDock::Right { egui::Panel::right("properties_strip") } else { egui::Panel::left("properties_strip") };
        panel.resizable(false).exact_size(28.0).show(ui, |ui| collapsed_strip(app, ui));
        return;
    }
    match dock {
        PaletteDock::Float => {
            let screen = ctx.content_rect();
            let mut open = true;
            egui::Window::new(t!("Properties"))
                .id(Id::NULL.with("properties_window"))
                .open(&mut open)
                .title_bar(false)
                .resizable(true)
                .default_size([290.0, screen.height() * 0.6])
                .default_pos(screen.left_top() + vec2(screen.width() * 0.18, screen.height() * 0.18))
                .show(&ctx, |ui| {
                    palette_header(app, ui, dock);
                    properties_body(app, ui);
                });
            if !open {
                app.settings.show_properties = false;
            }
        }
        _ => {
            let panel = if dock == PaletteDock::Right { egui::Panel::right("properties") } else { egui::Panel::left("properties") };
            panel.resizable(true).default_size(270.0).show(ui, |ui| {
                palette_header(app, ui, dock);
                properties_body(app, ui);
            });
        }
    }
}

/// Title bar of the palette with the docking, auto-hide and close buttons.
fn palette_header(app: &mut DraftworkApp, ui: &mut Ui, dock: PaletteDock) {
    // Title band as the AutoCAD palettes: icon and title on the left, flat vector
    // buttons on the right (options menu, auto-hide, close). In the floating palette
    // the band is also the handle to drag the window.
    let c = theme::ui(app.settings.theme);
    let width = ui.available_width();
    let (band, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(band, egui::CornerRadius::same(3), c.title);
    let icon = egui::Rect::from_min_size(band.left_top() + vec2(6.0, 5.0), vec2(16.0, 16.0));
    crate::icons::paint(&painter, icon, "properties", c.dark);
    painter.text(band.left_center() + vec2(28.0, 0.0), egui::Align2::LEFT_CENTER, t!("Properties"), egui::FontId::proportional(13.0), c.text);
    let mut x = band.right() - 4.0;
    let mut button = |ui: &mut Ui, kind: PaletteButton, tip: &str| -> egui::Response {
        x -= 22.0;
        let r = egui::Rect::from_min_size(egui::pos2(x, band.top() + 2.0), vec2(22.0, 22.0));
        let resp = ui.interact(r, Id::NULL.with(("palette_btn", kind as u8)), Sense::click()).on_hover_text(t!(tip));
        let hot = resp.hovered() || resp.is_pointer_button_down_on();
        if hot {
            let bg = if kind == PaletteButton::Close { Color32::from_rgb(196, 43, 28) } else { c.hover };
            painter.rect_filled(r.shrink(1.0), egui::CornerRadius::same(3), bg);
        }
        let col = if hot { if kind == PaletteButton::Close { Color32::WHITE } else { c.text } } else { c.text_dim };
        paint_palette_button(&painter, r.shrink(6.0), kind, dock, egui::Stroke::new(1.3, col));
        resp
    };
    if button(ui, PaletteButton::Close, "Close (Ctrl+1)").clicked() {
        app.settings.show_properties = false;
    }
    if dock != PaletteDock::Float && button(ui, PaletteButton::AutoHide, "Collapse (auto-hide)").clicked() {
        app.settings.props_collapsed = true;
    }
    let menu = button(ui, PaletteButton::Menu, "Palette options");
    egui::Popup::menu(&menu).show(|ui| {
        ui.set_min_width(220.0);
        for (d, label) in [(PaletteDock::Left, "Dock on the left"), (PaletteDock::Right, "Dock on the right"), (PaletteDock::Float, "Floating palette (move it anywhere)")] {
            if ui.selectable_label(dock == d, t!(label)).clicked() {
                app.settings.props_dock = d.code().into();
                ui.close();
            }
        }
        ui.separator();
        if ui.add_enabled(dock != PaletteDock::Float, egui::Button::new(t!("Collapse (auto-hide)")).frame(false)).clicked() {
            app.settings.props_collapsed = true;
            ui.close();
        }
        if ui.add(egui::Button::new(t!("Close (Ctrl+1)")).frame(false)).clicked() {
            app.settings.show_properties = false;
            ui.close();
        }
    });
    ui.add_space(4.0);
}

/// Buttons of the palette title band.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PaletteButton {
    Close,
    AutoHide,
    Menu,
}

/// Flat monochrome vector icons of the palette buttons.
fn paint_palette_button(p: &egui::Painter, r: egui::Rect, kind: PaletteButton, dock: PaletteDock, st: egui::Stroke) {
    match kind {
        PaletteButton::Close => {
            p.line_segment([r.left_top(), r.right_bottom()], st);
            p.line_segment([r.right_top(), r.left_bottom()], st);
        }
        PaletteButton::AutoHide => {
            // Double chevron pointing to the docking side.
            let dir = if dock == PaletteDock::Right { 1.0 } else { -1.0 };
            for k in [0.0, 4.5] {
                let tip_x = if dir < 0.0 { r.left() + k } else { r.right() - k };
                let back_x = tip_x - dir * 4.0;
                p.line_segment([egui::pos2(back_x, r.top() + 1.0), egui::pos2(tip_x, r.center().y)], st);
                p.line_segment([egui::pos2(tip_x, r.center().y), egui::pos2(back_x, r.bottom() - 1.0)], st);
            }
        }
        PaletteButton::Menu => {
            for k in 0..3 {
                let y = r.top() + 1.5 + k as f32 * (r.height() - 3.0) / 2.0;
                p.line_segment([egui::pos2(r.left(), y), egui::pos2(r.right(), y)], st);
            }
        }
    }
}

/// Collapsed palette: a thin strip with the vertical title; a click expands it.
fn collapsed_strip(app: &mut DraftworkApp, ui: &mut Ui) {
    let rect = ui.max_rect();
    let resp = ui.interact(rect, Id::NULL.with("properties_strip_click"), Sense::click());
    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(rect, 0.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let icon = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 16.0), vec2(18.0, 18.0));
    crate::icons::paint(painter, icon, "properties", ui.visuals().dark_mode);
    // Vertical title, read from bottom to top as in AutoCAD.
    let galley = painter.layout_no_wrap(t!("Properties").to_string(), egui::FontId::proportional(13.0), ui.visuals().text_color());
    let pos = egui::pos2(rect.center().x - galley.size().y / 2.0, rect.top() + 36.0 + galley.size().x);
    painter.add(egui::epaint::TextShape::new(pos, galley, ui.visuals().text_color()).with_angle(-std::f32::consts::FRAC_PI_2));
    if resp.on_hover_text(t!("Show the Properties palette")).clicked() {
        app.settings.props_collapsed = false;
    }
}

fn properties_body(app: &mut DraftworkApp, ui: &mut Ui) {
    {
        egui::ScrollArea::vertical().show(ui, |ui| {
            if app.selection.is_empty() {
                ui.label(RichText::new(t!("No selection")).strong());
                ui.add_space(6.0);
                ui.label(t!("Current properties for new objects:"));
                egui::Grid::new("cur_props").num_columns(2).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
                    ui.label(t!("Layer"));
                    ui.label(&app.doc.header.current_layer);
                    ui.end_row();
                    ui.label(t!("Color"));
                    let mut c = app.doc.header.current_color;
                    if color_picker(ui, &mut c, true) {
                        app.doc.header.current_color = c;
                    }
                    ui.end_row();
                    ui.label(t!("Linetype"));
                    let mut lt = app.doc.header.current_linetype.clone();
                    if linetype_combo(ui, "cur_lt", &app.doc, &mut lt, true) {
                        app.doc.header.current_linetype = lt;
                    }
                    ui.end_row();
                    ui.label(t!("Lineweight"));
                    let mut lw = app.doc.header.current_lineweight;
                    if lineweight_combo(ui, "cur_lw", &mut lw, true) {
                        app.doc.header.current_lineweight = lw;
                    }
                    ui.end_row();
                    ui.label(t!("Text height"));
                    ui.add(DragValue::new(&mut app.doc.header.text_size).speed(0.1).range(0.001..=1e6));
                    ui.end_row();
                    ui.label(t!("Global linetype scale"));
                    if ui.add(DragValue::new(&mut app.doc.header.ltscale).speed(0.05).range(0.0001..=1e6)).changed() {
                        app.cache.invalidate();
                    }
                    ui.end_row();
                });
                return;
            }
            let n = app.selection.len();
            let kind_name = common(&app.doc, &app.selection, |e| e.type_name()).unwrap_or("All");
            ui.label(RichText::new(format!("{} ({n})", t!(kind_name))).strong());
            ui.add_space(4.0);
            egui::CollapsingHeader::new(t!("General")).default_open(true).show(ui, |ui| {
                egui::Grid::new("gen_props").num_columns(2).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
                    ui.label(t!("Color"));
                    let mut c = common(&app.doc, &app.selection, |e| e.color).unwrap_or(Color::ByLayer);
                    if color_picker(ui, &mut c, true) {
                        apply_to_selection(app, "PROPERTIES", |e| e.color = c);
                    }
                    ui.end_row();
                    ui.label(t!("Layer"));
                    let cur = common(&app.doc, &app.selection, |e| e.layer.clone()).unwrap_or_else(|| "*VARI*".into());
                    let mut chosen = None;
                    ComboBox::from_id_salt("prop_layer").selected_text(&cur).width(140.0).show_ui(ui, |ui| {
                        for l in app.doc.layers.iter() {
                            if ui.selectable_label(l.name == cur, &l.name).clicked() {
                                chosen = Some(l.name.clone());
                            }
                        }
                    });
                    if let Some(name) = chosen {
                        apply_to_selection(app, "PROPERTIES", |e| e.layer = name.clone());
                    }
                    ui.end_row();
                    ui.label(t!("Linetype"));
                    let mut lt = common(&app.doc, &app.selection, |e| e.linetype.clone()).unwrap_or_else(|| "*VARI*".into());
                    if linetype_combo(ui, "prop_lt", &app.doc, &mut lt, true) {
                        apply_to_selection(app, "PROPERTIES", |e| e.linetype = lt.clone());
                    }
                    ui.end_row();
                    ui.label(t!("Linetype scale"));
                    let mut s = common(&app.doc, &app.selection, |e| e.linetype_scale).unwrap_or(1.0);
                    if ui.add(DragValue::new(&mut s).speed(0.05).range(0.0001..=1e6)).changed() {
                        apply_to_selection(app, "PROPERTIES", |e| e.linetype_scale = s);
                    }
                    ui.end_row();
                    ui.label(t!("Lineweight"));
                    let mut lw = common(&app.doc, &app.selection, |e| e.lineweight).unwrap_or(LineWeight::ByLayer);
                    if lineweight_combo(ui, "prop_lw", &mut lw, true) {
                        apply_to_selection(app, "PROPERTIES", |e| e.lineweight = lw);
                    }
                    ui.end_row();
                });
            });
            if n == 1 {
                let id = app.selection[0];
                if let Some(mut e) = app.doc.entity(id).cloned() {
                    let mut changed = false;
                    if let EntityKind::Dimension(d) = &mut e.kind {
                        // Style, scale, text and arrow sizes (overrides), as the AutoCAD palette.
                        let styles: Vec<String> = app.doc.dim_styles.iter().map(|s| s.name.clone()).collect();
                        let mut base = d.clone();
                        base.overrides = Default::default();
                        let base = app.doc.effective_dim_style(&base);
                        egui::CollapsingHeader::new(t!("Dimension")).default_open(true).show(ui, |ui| {
                            changed = dimension_editor(ui, d, &styles, &base);
                        });
                    }
                    egui::CollapsingHeader::new(t!("Geometry")).default_open(true).show(ui, |ui| {
                        changed |= geometry_editor(ui, &mut e.kind);
                    });
                    if let Some((name, states, now)) = app.doc.visibility(&e) {
                        egui::CollapsingHeader::new(t!("Dynamic block")).default_open(true).show(ui, |ui| {
                            ui.label(name);
                            let shown = now.map(|i| states[i].clone()).unwrap_or_default();
                            let mut chosen = None;
                            egui::ComboBox::from_id_salt("visibility_state").selected_text(&shown).width(180.0).show_ui(ui, |ui| {
                                for (i, s) in states.iter().enumerate() {
                                    if ui.selectable_label(now == Some(i), s).clicked() && now != Some(i) {
                                        chosen = Some(s.clone());
                                    }
                                }
                            });
                            if let Some(s) = chosen
                                && !app.doc.is_locked(id)
                            {
                                app.doc.begin("PROPERTIES");
                                app.doc.set_visibility(id, &s);
                                app.doc.commit();
                            }
                        });
                    }
                    let params = app.doc.parameters(&e);
                    if !params.is_empty() {
                        let mut change = None;
                        egui::CollapsingHeader::new(t!("Dynamic block parameters")).default_open(true).show(ui, |ui| {
                            egui::Grid::new("dynamic_parameters").num_columns(2).show(ui, |ui| {
                                for q in &params {
                                    ui.label(&q.name);
                                    if let Some(v) = dynamic_parameter(ui, q) {
                                        change = Some((q.node, v));
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                        if let Some((node, v)) = change
                            && !app.doc.is_locked(id)
                        {
                            app.doc.begin("PROPERTIES");
                            let done = app.doc.set_parameter(id, node, v);
                            app.doc.commit();
                            if !done {
                                app.engine.print(t!("The block cannot have that value here: its actions are not all supported yet."));
                            }
                        }
                    }
                    if app.doc.table_of(&e).is_some() && ui.button(t!("Edit cells...")).clicked() {
                        crate::tabledlg::request_edit(ui);
                    }
                    if crate::tabledlg::take_request(ui.ctx()) {
                        app.table_edit = Some(id);
                    }
                    {
                        if changed && !app.doc.is_locked(id) {
                            let is_dim = matches!(e.kind, EntityKind::Dimension(_));
                            app.doc.begin("PROPERTIES");
                            app.doc.replace(id, e);
                            if is_dim {
                                app.doc.regenerate_dimension(id);
                            }
                            app.doc.commit();
                        }
                    }
                }
            }
        });
    }
}

/// Dimension properties: style and size overrides (overall scale, text height,
/// arrow size). An overridden value is shown highlighted with a reset button.
fn dimension_editor(ui: &mut Ui, d: &mut draftwork_core::Dimension, styles: &[String], base: &draftwork_core::DimStyle) -> bool {
    let mut ch = false;
    egui::Grid::new("dim_props").num_columns(2).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
        ui.label(t!("Dim style"));
        ComboBox::from_id_salt("prop_dimstyle").selected_text(&d.style).width(140.0).show_ui(ui, |ui| {
            for s in styles {
                ch |= ui.selectable_value(&mut d.style, s.clone(), s).changed();
            }
        });
        ui.end_row();
        if base.annotative {
            ui.label(t!("Annotative"));
            ui.label(RichText::new(t!("Yes")).color(theme::ACCENT));
            ui.end_row();
        }
        let mut row = |ui: &mut Ui, label: &str, value: &mut Option<f64>, style_value: f64| {
            ui.label(t!(label));
            ui.horizontal(|ui| {
                let mut v = value.unwrap_or(style_value);
                let mut dv = DragValue::new(&mut v).speed(0.05).max_decimals(4).range(1e-6..=1e9);
                if value.is_some() {
                    dv = dv.prefix("● ");
                }
                if ui.add(dv).on_hover_text(t!("● = override of the dimension style")).changed() {
                    *value = Some(v);
                    ch = true;
                }
                if value.is_some() && ui.small_button("↺").on_hover_text(t!("Use the style value")).clicked() {
                    *value = None;
                    ch = true;
                }
            });
            ui.end_row();
        };
        row(ui, "Overall scale", &mut d.overrides.scale, base.scale);
        row(ui, "Text height", &mut d.overrides.text_height, base.text_height);
        row(ui, "Arrow size", &mut d.overrides.arrow_size, base.arrow_size);
        // Units (DIMDEC, DIMPOST, DIMLFAC, DIMRND), as AutoCAD keeps them.
        use draftwork_core::entity::DimValue;
        ch |= override_row(ui, "Precision", &mut d.overrides, 271, DimValue::Int(base.decimals as i64));
        ch |= override_row(ui, "Measurement scale factor", &mut d.overrides, 144, DimValue::Real(base.linear_factor));
        ch |= override_row(ui, "Round distances to", &mut d.overrides, 45, DimValue::Real(base.round_off));
        ch |= override_row(ui, "Suffix", &mut d.overrides, 3, DimValue::Text(base.suffix.clone()));
    });
    ch
}

/// A row of a dimension variable that can be overridden (by its DXF code): the style
/// value, or the override highlighted with a reset button.
fn override_row(ui: &mut Ui, label: &str, o: &mut draftwork_core::entity::DimOverrides, code: i16, style: draftwork_core::entity::DimValue) -> bool {
    use draftwork_core::entity::DimValue;
    let mut ch = false;
    ui.label(t!(label));
    ui.horizontal(|ui| {
        let set = o.get(code).is_some();
        let mut v = o.get(code).cloned().unwrap_or(style.clone());
        let changed = match &mut v {
            DimValue::Int(n) => {
                let dv = DragValue::new(n).speed(0.1).range(0..=8);
                ui.add(if set { dv.prefix("● ") } else { dv }).on_hover_text(t!("● = override of the dimension style")).changed()
            }
            DimValue::Real(f) => {
                let dv = DragValue::new(f).speed(0.05).max_decimals(6).range(0.0..=1e9);
                ui.add(if set { dv.prefix("● ") } else { dv }).on_hover_text(t!("● = override of the dimension style")).changed()
            }
            DimValue::Text(s) => {
                if set {
                    ui.label("●");
                }
                ui.add(egui::TextEdit::singleline(s).desired_width(110.0)).on_hover_text(t!("● = override of the dimension style")).changed()
            }
            DimValue::Handle(_) => false,
        };
        if changed {
            o.set(code, Some(v));
            ch = true;
        }
        if set && ui.small_button("↺").on_hover_text(t!("Use the style value")).clicked() {
            o.set(code, None);
            ch = true;
        }
    });
    ui.end_row();
    ch
}

fn xy(ui: &mut Ui, label: &str, p: &mut draftwork_geom::Point2) -> bool {
    let label = t!(label);
    let mut ch = false;
    ui.label(format!("{label} X"));
    ch |= ui.add(DragValue::new(&mut p.x).speed(0.1).max_decimals(6)).changed();
    ui.end_row();
    ui.label(format!("{label} Y"));
    ch |= ui.add(DragValue::new(&mut p.y).speed(0.1).max_decimals(6)).changed();
    ui.end_row();
    ch
}

fn num(ui: &mut Ui, label: &str, v: &mut f64, min: f64) -> bool {
    ui.label(t!(label));
    let r = ui.add(DragValue::new(v).speed(0.1).max_decimals(6).range(min..=f64::MAX)).changed();
    ui.end_row();
    r
}

fn angle(ui: &mut Ui, label: &str, a: &mut f64) -> bool {
    ui.label(t!(label));
    let mut d = rad_to_deg(*a);
    let r = ui.add(DragValue::new(&mut d).speed(0.5).max_decimals(4).suffix("°")).changed();
    if r {
        *a = draftwork_geom::normalize_angle(deg_to_rad(d));
    }
    ui.end_row();
    r
}

fn info(ui: &mut Ui, label: &str, v: f64) {
    ui.label(t!(label));
    ui.label(RichText::new(format!("{v:.4}")).color(Color32::GRAY));
    ui.end_row();
}

/// Editor of the geometric values. Returns true if modified.
fn geometry_editor(ui: &mut Ui, k: &mut EntityKind) -> bool {
    let mut ch = false;
    egui::Grid::new("geom_props").num_columns(2).spacing(vec2(8.0, 6.0)).show(ui, |ui| match k {
        EntityKind::Hatch(h) if h.gradient.is_some() => {
            let Some(g) = h.gradient.as_deref_mut() else { return };
            ui.label(t!("Gradient"));
            ComboBox::from_id_salt("gradient_type").selected_text(g.name.clone()).show_ui(ui, |ui| {
                for n in draftwork_core::entity::Gradient::NAMES {
                    if ui.selectable_label(g.name == n, n).clicked() && g.name != n {
                        g.name = n.to_string();
                        ch = true;
                    }
                }
            });
            ui.end_row();
            let rgb = |ui: &mut Ui, label: &str, c: &mut draftwork_core::color::Rgb| {
                ui.label(t!(label));
                let mut v = [c.0, c.1, c.2];
                let changed = ui.color_edit_button_srgb(&mut v).changed();
                if changed {
                    *c = draftwork_core::color::Rgb(v[0], v[1], v[2]);
                }
                ui.end_row();
                changed
            };
            ch |= rgb(ui, "Color 1", &mut g.color1);
            ui.label(t!("One color"));
            ch |= ui.checkbox(&mut g.one_color, "").changed();
            ui.end_row();
            if g.one_color {
                ui.label(t!("Shade / tint"));
                ch |= ui.add(egui::Slider::new(&mut g.tint, 0.0..=1.0)).changed();
                ui.end_row();
            } else {
                ch |= rgb(ui, "Color 2", &mut g.color2);
            }
            ch |= angle(ui, "Angle", &mut g.angle);
            ui.label(t!("Centered"));
            let mut centered = g.shift == 0.0;
            if ui.checkbox(&mut centered, "").changed() {
                g.shift = if centered { 0.0 } else { 0.25 };
                ch = true;
            }
            ui.end_row();
        }
        EntityKind::Line(l) => {
            ch |= xy(ui, "Start", &mut l.start);
            ch |= xy(ui, "End", &mut l.end);
            info(ui, "Length", l.start.distance(l.end));
            info(ui, "Angle", rad_to_deg(draftwork_geom::normalize_angle(l.start.angle_to(l.end))));
        }
        EntityKind::Circle(c) => {
            ch |= xy(ui, "Center", &mut c.center);
            ch |= num(ui, "Radius", &mut c.radius, 1e-9);
            info(ui, "Diameter", c.radius * 2.0);
            info(ui, "Circumference", c.radius * std::f64::consts::TAU);
            info(ui, "Area", c.radius * c.radius * std::f64::consts::PI);
        }
        EntityKind::Arc(a) => {
            ch |= xy(ui, "Center", &mut a.center);
            ch |= num(ui, "Radius", &mut a.radius, 1e-9);
            ch |= angle(ui, "Start angle", &mut a.start_angle);
            ch |= angle(ui, "End angle", &mut a.end_angle);
            info(ui, "Arc length", a.radius * draftwork_geom::ccw_sweep(a.start_angle, a.end_angle));
        }
        EntityKind::Polyline(pl) => {
            ui.label(t!("Closed"));
            ch |= ui.checkbox(&mut pl.closed, "").changed();
            ui.end_row();
            info(ui, "Vertices", pl.vertices.len() as f64);
            let len: f64 = draftwork_core::geometry::polyline_curves(pl).iter().map(|c| c.length()).sum();
            info(ui, "Length", len);
            let mut w = pl.vertices.first().map(|v| v.start_width).unwrap_or(0.0);
            if num(ui, "Global width", &mut w, 0.0) {
                for v in &mut pl.vertices {
                    v.start_width = w;
                    v.end_width = w;
                }
                ch = true;
            }
        }
        EntityKind::Text(t) => {
            ui.label(t!("Contents"));
            ch |= ui.text_edit_singleline(&mut t.value).changed();
            ui.end_row();
            ch |= xy(ui, "Position", &mut t.insert);
            ch |= num(ui, "Height", &mut t.height, 1e-9);
            ch |= angle(ui, "Rotation", &mut t.rotation);
            ch |= num(ui, "Width factor", &mut t.width_factor, 0.01);
        }
        EntityKind::AttDef(a) => {
            ui.label(t!("Tag"));
            let mut tag = a.tag.clone();
            if ui.text_edit_singleline(&mut tag).changed() && !tag.trim().is_empty() {
                a.set_tag(&tag);
                ch = true;
            }
            ui.end_row();
            ui.label(t!("Prompt"));
            ch |= ui.text_edit_singleline(&mut a.prompt).changed();
            ui.end_row();
            ui.label(t!("Default"));
            ch |= ui.text_edit_singleline(&mut a.default).changed();
            ui.end_row();
            for (label, flag) in [("Invisible", &mut a.invisible), ("Constant", &mut a.constant), ("Preset", &mut a.preset)] {
                ui.label(t!(label));
                ch |= ui.checkbox(flag, "").changed();
                ui.end_row();
            }
            ch |= xy(ui, "Position", &mut a.text.insert);
            ch |= num(ui, "Height", &mut a.text.height, 1e-9);
            ch |= angle(ui, "Rotation", &mut a.text.rotation);
        }
        EntityKind::MText(m) => {
            ui.label(t!("Contents"));
            ch |= ui.text_edit_multiline(&mut m.value).changed();
            ui.end_row();
            ch |= xy(ui, "Position", &mut m.insert);
            ch |= num(ui, "Height", &mut m.height, 1e-9);
            ch |= angle(ui, "Rotation", &mut m.rotation);
            ch |= num(ui, "Width", &mut m.width, 0.0);
        }
        EntityKind::Insert(i) => {
            ui.label(t!("Name"));
            ui.label(&i.block);
            ui.end_row();
            for a in &mut i.attributes {
                ui.label(RichText::new(tf!("Attribute {}", a.tag)).color(theme::ACCENT));
                ch |= ui.text_edit_singleline(&mut a.text.value).changed();
                ui.end_row();
            }
            ch |= xy(ui, "Position", &mut i.insert);
            ch |= num(ui, "Scale X", &mut i.scale.x, f64::MIN);
            ch |= num(ui, "Scale Y", &mut i.scale.y, f64::MIN);
            ch |= angle(ui, "Rotation", &mut i.rotation);
        }
        EntityKind::Ellipse(e) => {
            ch |= xy(ui, "Center", &mut e.center);
            info(ui, "Major radius", e.major_axis.length());
            ch |= num(ui, "Radius ratio", &mut e.ratio, 1e-6);
        }
        EntityKind::Point(p) => {
            ch |= xy(ui, "Position", &mut p.pos);
        }
        EntityKind::Table(tb) => {
            ch |= xy(ui, "Position", &mut tb.insert);
            ch |= angle(ui, "Rotation", &mut tb.rotation);
            ui.label(t!("Rows / columns"));
            ui.label(format!("{} × {}", tb.rows(), tb.cols()));
            ui.end_row();
            ch |= num(ui, "Text height", &mut tb.text_height, 1e-9);
            ui.label(t!("Title row (merged)"));
            ch |= ui.checkbox(&mut tb.title, "").changed();
            ui.end_row();
            ui.label("");
            if ui.button(t!("Edit cells...")).clicked() {
                crate::tabledlg::request_edit(ui);
            }
            ui.end_row();
        }
        EntityKind::Leader(l) => {
            ui.label(t!("Arrowhead"));
            ch |= ui.checkbox(&mut l.arrow, "").changed();
            ui.end_row();
            ch |= num(ui, "Arrow size", &mut l.arrow_size, 0.0);
            if let Some(m) = &mut l.text {
                ui.label(t!("Contents"));
                // \P (MTEXT new line) is edited as a real line break.
                let mut txt = m.value.replace("\\P", "\n");
                if ui.add(egui::TextEdit::multiline(&mut txt).desired_rows(2).desired_width(150.0)).changed() {
                    m.value = txt.replace('\n', "\\P");
                    ch = true;
                }
                ui.end_row();
                ch |= num(ui, "Text height", &mut m.height, 1e-9);
            }
        }
        EntityKind::Viewport(v) if v.id > 1 => {
            ch |= xy(ui, "Center", &mut v.center);
            ch |= num(ui, "Width", &mut v.width, 1e-6);
            ch |= num(ui, "Height", &mut v.height, 1e-6);
            // Scale: paper units per model unit (1:50 = 0.02), as the AutoCAD viewport scale.
            let k = v.scale();
            let label = draftwork_commands::utility::annotation_scale_label(1.0 / k.max(1e-12));
            ui.label(t!("Standard scale"));
            let mut chosen = None;
            ComboBox::from_id_salt("vp_scale").selected_text(label).width(110.0).height(360.0).show_ui(ui, |ui| {
                for (p, u, l) in draftwork_plot::STANDARD_SCALES {
                    if ui.selectable_label(((p / u) - k).abs() < 1e-9, l).clicked() {
                        chosen = Some(p / u);
                    }
                }
            });
            ui.end_row();
            let mut custom = k;
            ui.label(t!("Custom scale"));
            if ui.add(DragValue::new(&mut custom).speed(0.001).range(1e-9..=1e6).max_decimals(6)).changed() {
                chosen = Some(custom);
            }
            ui.end_row();
            if let Some(s) = chosen {
                v.view_height = v.height / s;
                ch = true;
            }
            ch |= xy(ui, "View center", &mut v.view_center);
        }
        EntityKind::Dimension(d) => {
            ui.label(t!("Type"));
            ui.label(format!("{:?}", d.dim_type));
            ui.end_row();
            info(ui, "Measurement", d.measurement);
            ui.label(t!("Style"));
            ui.label(&d.style);
            ui.end_row();
            ui.label(t!("Text override"));
            ch |= ui.add(egui::TextEdit::singleline(&mut d.text).hint_text(t!("<> = measurement"))).changed();
            ui.end_row();
        }
        _ => {
            ui.label(t!("No editable geometric properties."));
            ui.end_row();
        }
    });
    ch
}

// ------------------------------------------------------------------ windows

pub fn windows(app: &mut DraftworkApp, ctx: &Context) {
    if app.show_layers {
        let mut open = true;
        centered(egui::Window::new(t!("🗂 Layer Properties Manager")).open(&mut open).default_size([900.0, 420.0]), ctx, "layers").show(ctx, |ui| layer_manager(app, ui));
        app.show_layers = open;
        app.layer_keys &= open;
    }
    if app.show_osnap {
        let mut open = true;
        centered(egui::Window::new(t!("🎯 Drafting Settings — Object Snap")).open(&mut open).resizable(false), ctx, "osnap").show(ctx, |ui| {
            osnap_settings(&mut app.settings, ui);
        });
        app.show_osnap = open;
    }
    crate::options::show(app, ctx);
    if app.show_help {
        let mut open = true;
        centered(egui::Window::new(t!("❓ Command List (F1)")).open(&mut open).default_size([560.0, 460.0]), ctx, "help").show(ctx, |ui| help(app, ui));
        app.show_help = open;
    }
    if app.show_about {
        about(app, ctx);
    }
    if app.show_dimstyle {
        let mut open = true;
        centered(egui::Window::new(t!("📐 Dimension Style Manager")).open(&mut open).default_size([960.0, 430.0]).max_height(ctx.content_rect().height() * 0.9).vscroll(true), ctx, "dimstyle").show(ctx, |ui| dimstyle_manager(app, ui));
        app.show_dimstyle = open;
    }
    if let Some(p) = app.pending.clone() {
        save_prompt(app, ctx, p);
    }
    if app.lossy_prompt {
        lossy_prompt(app, ctx);
    }
}

/// The About window: icon, name, version, license, author and links.
fn about(app: &mut DraftworkApp, ctx: &Context) {
    const REPO: &str = "https://github.com/manufino/Draftwork";
    let mut open = true;
    let mut close = false;
    let c = theme::ui(app.settings.theme);
    centered(egui::Window::new(t!("About Draftwork")).open(&mut open).resizable(false).collapsible(false), ctx, "about").show(ctx, |ui| {
        ui.set_width(440.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(88.0, 88.0), Sense::hover());
            crate::icons::paint_app_icon(ui.painter(), r);
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new("Draftwork").size(24.0).strong());
                ui.label(RichText::new(tf!("Version {}", env!("CARGO_PKG_VERSION"))).size(13.5).color(theme::ACCENT));            });
        });
        ui.add_space(10.0);
        ui.label(t!("A fast 2D CAD written in pure Rust, with the commands and the workflow of AutoCAD. Opens and saves DWG and DXF natively, with no external tools and no Autodesk code."));
        ui.add_space(8.0);
        ui.label(RichText::new("© 2026 Manuel Finessi").strong());
        ui.label(t!("License: Apache 2.0 with the Commons Clause (free to use, not to sell)."));
        ui.label(RichText::new(t!("AutoCAD and DWG are trademarks of Autodesk, Inc. Draftwork is not affiliated with Autodesk.")).size(11.5).color(c.text_dim));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.hyperlink_to(t!("Project page"), REPO);
            ui.label("·");
            ui.hyperlink_to(t!("Releases"), format!("{REPO}/releases"));
            ui.label("·");
            ui.hyperlink_to(t!("License"), format!("{REPO}/blob/main/LICENSE"));
            ui.label("·");
            ui.hyperlink_to(t!("Third-party components"), format!("{REPO}/blob/main/docs/THIRD_PARTY.md"));
        });
        ui.add_space(6.0);
        let system = format!("{} {} · {}", std::env::consts::OS, std::env::consts::ARCH, if cfg!(debug_assertions) { "debug" } else { "release" });
        ui.label(RichText::new(system).size(11.0).color(c.text_dim));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if crate::update::enabled() && ui.button(t!("Check for updates")).clicked() {
                app.updater.check_now(true);
                app.updater.window = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(t!("Close")).clicked() {
                    close = true;
                }
            });
        });
    });
    if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        open = false;
    }
    app.show_about = open;
}

/// Asked before saving over a file with objects Draftwork does not keep.
fn lossy_prompt(app: &mut DraftworkApp, ctx: &Context) {
    let mut choice: Option<u8> = None;
    ctx.input(|i| {
        if i.key_pressed(egui::Key::Enter) {
            choice = Some(0);
        } else if i.key_pressed(egui::Key::Escape) {
            choice = Some(2);
        }
    });
    let frame = egui::Frame::window(&ctx.global_style()).inner_margin(egui::Margin::same(0)).corner_radius(8.0);
    egui::Modal::new(Id::NULL.with("lossy_prompt")).frame(frame).show(ctx, |ui| {
        ui.set_width(480.0);
        let c = theme::ui(app.settings.theme);
        egui::Frame::NONE.fill(c.title).corner_radius(egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                crate::icons::paint(ui.painter(), r, "app", c.dark);
                ui.label(RichText::new(t!("Draftwork")).strong().size(14.0));
            });
        });
        egui::Frame::NONE.inner_margin(egui::Margin { left: 18, right: 18, top: 16, bottom: 8 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 20.0, Color32::from_rgb(230, 160, 40));
                ui.painter().text(r.center() + vec2(0.0, 1.0), egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(26.0), Color32::WHITE);
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(app.doc.title()).size(14.5).strong().color(theme::ACCENT));
                    ui.label(RichText::new(t!("The drawing has objects that Draftwork does not keep, or that are saved in a simpler form:")).size(13.0));
                    ui.label(RichText::new(crate::files::dropped_list(app)).size(13.0).strong());
                    ui.add_space(4.0);
                    ui.label(RichText::new(t!("Saving over the file loses them. Save with another name to keep the original.")).size(12.5).color(c.text_dim));
                });
            });
        });
        ui.add_space(6.0);
        egui::Frame::NONE.fill(c.panel.gamma_multiply(0.92)).corner_radius(egui::CornerRadius { nw: 0, ne: 0, sw: 8, se: 8 }).inner_margin(egui::Margin::symmetric(14, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if dialog_button(ui, "Cancel", false).clicked() {
                    choice = Some(2);
                }
                if dialog_button(ui, "Overwrite", false).clicked() {
                    choice = Some(1);
                }
                if dialog_button(ui, "Save As...", true).clicked() {
                    choice = Some(0);
                }
            });
        });
    });
    match choice {
        Some(0) => {
            app.lossy_prompt = false;
            files::save(app, true);
        }
        Some(1) => {
            app.lossy_prompt = false;
            app.lossy_ok = true;
            files::save(app, false);
        }
        Some(_) => {
            app.lossy_prompt = false;
            app.after_save = None;
        }
        None => {}
    }
}

/// Styled dialog button; `primary` uses the accent color.
pub fn dialog_button(ui: &mut Ui, label: &str, primary: bool) -> egui::Response {
    let label = t!(label);
    // At least 96 points, wider for long labels.
    let text_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), egui::FontId::proportional(13.5), Color32::WHITE).size().x);
    let (rect, resp) = ui.allocate_exact_size(vec2((text_w + 28.0).max(96.0), 30.0), Sense::click());
    let v = ui.visuals();
    let (fill, text) = if primary {
        let base = theme::ACCENT;
        (if resp.hovered() { base.gamma_multiply(1.2) } else { base }, Color32::WHITE)
    } else {
        (if resp.hovered() { v.widgets.hovered.weak_bg_fill } else { v.widgets.inactive.weak_bg_fill }, v.text_color())
    };
    ui.painter().rect_filled(rect, 5.0, fill);
    if !primary {
        ui.painter().rect_stroke(rect, 5.0, egui::Stroke::new(1.0, v.widgets.inactive.bg_stroke.color), egui::StrokeKind::Inside);
    }
    if resp.has_focus() || resp.hovered() {
        ui.painter().rect_stroke(rect.expand(1.5), 6.0, egui::Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.6)), egui::StrokeKind::Outside);
    }
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(13.5), text);
    resp
}

/// "Save changes?" dialog shown before closing, opening or creating a drawing.
fn save_prompt(app: &mut DraftworkApp, ctx: &Context, p: Pending) {
    let mut choice: Option<u8> = None;
    // Keyboard: Enter = Yes, N = No, Esc = Cancel.
    ctx.input(|i| {
        if i.key_pressed(egui::Key::Enter) {
            choice = Some(0);
        } else if i.key_pressed(egui::Key::N) {
            choice = Some(1);
        } else if i.key_pressed(egui::Key::Escape) {
            choice = Some(2);
        }
    });
    let frame = egui::Frame::window(&ctx.global_style()).inner_margin(egui::Margin::same(0)).corner_radius(8.0);
    egui::Modal::new(Id::NULL.with("save_prompt")).frame(frame).show(ctx, |ui| {
        ui.set_width(440.0);
        let c = theme::ui(app.settings.theme);
        // Header strip with the application icon.
        egui::Frame::NONE.fill(c.title).corner_radius(egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                crate::icons::paint(ui.painter(), r, "app", c.dark);
                ui.label(RichText::new(t!("Draftwork")).strong().size(14.0));
            });
        });
        egui::Frame::NONE.inner_margin(egui::Margin { left: 18, right: 18, top: 16, bottom: 8 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                // Question icon in a blue disc.
                let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 20.0, theme::ACCENT);
                ui.painter().text(r.center() + vec2(0.0, 1.0), egui::Align2::CENTER_CENTER, "?", egui::FontId::proportional(26.0), Color32::WHITE);
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(t!("Save changes to")).size(14.5));
                    ui.label(RichText::new(app.doc.title()).size(14.5).strong().color(theme::ACCENT));
                    ui.add_space(4.0);
                    ui.label(RichText::new(t!("If you don't save, your changes will be lost.")).size(12.5).color(c.text_dim));
                });
            });
        });
        ui.add_space(6.0);
        egui::Frame::NONE.fill(c.panel.gamma_multiply(0.92)).corner_radius(egui::CornerRadius { nw: 0, ne: 0, sw: 8, se: 8 }).inner_margin(egui::Margin::symmetric(14, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if dialog_button(ui, "Cancel", false).clicked() {
                    choice = Some(2);
                }
                if dialog_button(ui, "No", false).clicked() {
                    choice = Some(1);
                }
                if dialog_button(ui, "Yes", true).clicked() {
                    choice = Some(0);
                }
            });
        });
    });
    match choice {
        Some(0) => {
            app.pending = None;
            app.after_save = Some(p);
            files::save(app, false);
        }
        Some(1) => {
            app.pending = None;
            app.do_pending(p);
        }
        Some(_) => app.pending = None,
        None => {}
    }
}

pub(crate) fn osnap_settings(s: &mut DraftSettings, ui: &mut Ui) {
    ui.checkbox(&mut s.osnap, t!("Object Snap On (F3)"));
    ui.separator();
    egui::Grid::new("osnap_grid").num_columns(2).spacing(vec2(24.0, 6.0)).show(ui, |ui| {
        for (i, (flag, name)) in OsnapModes::ALL.iter().enumerate() {
            let mut on = s.osnap_modes.has(*flag);
            if ui.checkbox(&mut on, t!(*name)).changed() {
                s.osnap_modes.toggle(*flag);
            }
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button(t!("Select All")).clicked() {
            s.osnap_modes = OsnapModes(OsnapModes::ALL.iter().map(|(f, _)| f).sum());
        }
        if ui.button(t!("Clear All")).clicked() {
            s.osnap_modes = OsnapModes(0);
        }
    });
}


pub use crate::options::PAGE_SHORTCUTS;

/// Section title with icon.
fn section(ui: &mut Ui, icon: &str, title: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
        crate::icons::paint(ui.painter(), r, icon, ui.visuals().dark_mode);
        ui.label(RichText::new(t!(title)).strong().size(14.0));
    });
    ui.add_space(2.0);
}

/// Human readable name of a bound action (command local name or internal action).
fn binding_label(app: &DraftworkApp, action: &str) -> String {
    if action.starts_with('@') {
        crate::keys::action_label(action)
    } else {
        app.engine.registry.find(action).map(|c| format!("{} ({})", c.display(), c.desc())).unwrap_or_else(|| action.to_string())
    }
}

pub(crate) fn shortcuts_editor(app: &mut DraftworkApp, ui: &mut Ui) {
    section(ui, "keyboard", "Shortcut keys");
    ui.label(t!("Click a combination and press the new keys (Esc cancels). Combinations in red are duplicates."));
    ui.add_space(4.0);
    let mut remove = None;
    let n = app.keymap.bindings.len();
    egui::Grid::new("keys_grid").striped(true).num_columns(3).spacing(vec2(12.0, 4.0)).show(ui, |ui| {
        ui.label(RichText::new(t!("Action")).strong());
        ui.label(RichText::new(t!("Combination")).strong());
        ui.label("");
        ui.end_row();
        for i in 0..n {
            let (combo, action) = app.keymap.bindings[i].clone();
            ui.label(binding_label(app, &action));
            let dup = app.keymap.bindings.iter().enumerate().any(|(j, (c, _))| j != i && *c == combo);
            let capturing = app.capturing_key == Some(i);
            let text = if capturing { t!("Press the keys...").to_string() } else { combo.label() };
            let mut rt = RichText::new(text).monospace();
            if dup {
                rt = rt.color(Color32::from_rgb(240, 90, 80));
            }
            if ui.add(egui::Button::new(rt).selected(capturing).min_size(vec2(150.0, 0.0))).clicked() {
                app.capturing_key = Some(i);
            }
            if ui.small_button(t!("✖")).on_hover_text(t!("Remove")).clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        app.keymap.bindings.remove(i);
        app.capturing_key = None;
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(t!("Add shortcut for:"));
        let id = Id::NULL.with("new_binding_action");
        let mut chosen: String = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| "@toggle_osnap".into());
        ComboBox::from_id_salt("new_binding").selected_text(binding_label(app, &chosen)).width(260.0).height(400.0).show_ui(ui, |ui| {
            for (a, l) in crate::keys::ACTIONS {
                ui.selectable_value(&mut chosen, a.to_string(), t!(*l));
            }
            ui.separator();
            for c in app.engine.registry.all() {
                ui.selectable_value(&mut chosen, c.name.to_string(), format!("{} — {}", c.display(), c.desc()));
            }
        });
        if ui.button(t!("➕ Add")).clicked() {
            app.keymap.bindings.push((crate::keys::Combo::new(false, false, egui::Key::F4), chosen.clone()));
            app.capturing_key = Some(app.keymap.bindings.len() - 1);
        }
        ui.data_mut(|d| d.insert_temp(id, chosen));
    });
}

/// Rebuilds the command registry with the user aliases.
pub(crate) fn rebuild_registry(app: &mut DraftworkApp) {
    let mut r = draftwork_commands::default_registry();
    for (alias, cmd) in &app.keymap.aliases {
        r.add_alias(alias, cmd);
    }
    app.engine.registry = r;
}

pub(crate) fn aliases_editor(app: &mut DraftworkApp, ui: &mut Ui) {
    section(ui, "list", "Command aliases (like acad.pgp)");
    ui.label(t!("Personal aliases are added to the default ones (F1 shows the full list)."));
    ui.add_space(4.0);
    let mut remove = None;
    let mut changed = false;
    egui::Grid::new("alias_grid").striped(true).num_columns(4).spacing(vec2(12.0, 4.0)).show(ui, |ui| {
        ui.label(RichText::new(t!("Alias")).strong());
        ui.label(RichText::new(t!("Command")).strong());
        ui.label("");
        ui.label("");
        ui.end_row();
        for i in 0..app.keymap.aliases.len() {
            let (a, c) = &mut app.keymap.aliases[i];
            changed |= ui.add(egui::TextEdit::singleline(a).desired_width(80.0)).changed();
            changed |= ui.add(egui::TextEdit::singleline(c).desired_width(140.0)).changed();
            let ok = app.engine.registry.find(c).is_some() || draftwork_commands::default_registry().find(c).is_some();
            ui.label(if ok { RichText::new(t!("✔")).color(Color32::from_rgb(110, 200, 110)) } else { RichText::new(t!("unknown command")).color(Color32::from_rgb(240, 90, 80)) });
            if ui.small_button(t!("✖")).clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        app.keymap.aliases.remove(i);
        changed = true;
    }
    if ui.button(t!("➕ New alias")).clicked() {
        app.keymap.aliases.push(("NEW".into(), "LINE".into()));
        changed = true;
    }
    if changed {
        for (a, c) in &mut app.keymap.aliases {
            *a = a.to_uppercase();
            *c = c.to_uppercase();
        }
        rebuild_registry(app);
    }
}

fn help(app: &mut DraftworkApp, ui: &mut Ui) {
    let id = Id::NULL.with("help_filter");
    let mut filter: String = ui.data_mut(|d| d.get_temp_mut_or_default::<String>(id).clone());
    ui.horizontal(|ui| {
        ui.label(t!("Search:"));
        ui.text_edit_singleline(&mut filter);
    });
    ui.data_mut(|d| d.insert_temp(id, filter.clone()));
    let f = filter.to_uppercase();
    let mut run = None;
    egui::ScrollArea::vertical().show(ui, |ui| {
        egui::Grid::new("help_grid").striped(true).num_columns(4).spacing(vec2(12.0, 4.0)).show(ui, |ui| {
            ui.label(RichText::new(t!("Command")).strong());
            ui.label(RichText::new(t!("English")).strong());
            ui.label(RichText::new(t!("Alias")).strong());
            ui.label(RichText::new(t!("Description")).strong());
            ui.end_row();
            for c in app.engine.registry.all() {
                let matches = f.is_empty()
                    || c.name.contains(&f)
                    || c.display().contains(&f)
                    || c.aliases.iter().any(|a| a.contains(&f))
                    || c.desc().to_uppercase().contains(&f);
                if !matches {
                    continue;
                }
                if ui.link(c.display()).clicked() {
                    run = Some(c.name);
                }
                ui.label(c.name);
                ui.label(c.aliases.join(", "));
                ui.label(c.desc());
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        ui.label(t!("Keys: Enter/Space repeats the last command · ESC cancels · F2 history · F3 OSNAP · F7 grid · F8 ortho · F9 snap · F10 polar · F11 command line · F12 dynamic input"));
        ui.label(t!("Coordinates: x,y absolute · @dx,dy relative · @dist<angle polar · number = direct distance"));
    });
    if let Some(n) = run {
        app.show_help = false;
        app.run_command(n);
    }
}

// ------------------------------------------------------------------ layer manager

fn rename_layer(app: &mut DraftworkApp, old: &str, new: &str) {
    let new = new.trim();
    if old == "0" || !draftwork_commands::everyday2::valid_name(new) {
        app.engine.print("Invalid or already existing layer name.");
        return;
    }
    // Everything that names it follows: objects, blocks, viewports, the current layer.
    app.doc.begin("RENAME");
    if !draftwork_commands::everyday2::rename(&mut app.doc, "L", old, new) {
        app.engine.print("Invalid or already existing layer name.");
    }
    app.doc.commit();
    app.cache.invalidate();
}

/// The same change on every selected layer: what differs between `before` and `after`
/// of the row that was edited, applied to `other`.
fn same_change(before: &Layer, after: &Layer, other: &mut Layer, current: bool) {
    if after.on != before.on {
        other.on = after.on;
    }
    // The current layer is never frozen.
    if after.frozen != before.frozen && !current {
        other.frozen = after.frozen;
    }
    if after.locked != before.locked {
        other.locked = after.locked;
    }
    if after.color != before.color {
        other.color = after.color;
    }
    if after.linetype != before.linetype {
        other.linetype = after.linetype.clone();
    }
    if after.lineweight != before.lineweight {
        other.lineweight = after.lineweight;
    }
    if after.plot != before.plot {
        other.plot = after.plot;
    }
}

/// Columns of the layer list: header and width.
const LAYER_COLS: [(&str, f32); 9] =
    [("Status", 48.0), ("Name", 180.0), ("On", 40.0), ("Freeze", 52.0), ("Lock", 44.0), ("Color", 128.0), ("Linetype", 158.0), ("Lineweight", 128.0), ("Plot", 40.0)];

/// The selection after a click on a row, as in the lists of Windows and AutoCAD: a click
/// selects that row alone, Ctrl+click adds or removes it, Shift+click selects the block
/// from the last row clicked to this one (Ctrl+Shift adds the block to the selection).
fn click_select(sel: &mut Vec<String>, anchor: &mut String, names: &[String], clicked: &str, ctrl: bool, shift: bool) {
    let a = names.iter().position(|n| n == anchor);
    let b = names.iter().position(|n| n == clicked);
    match (shift, a, b) {
        (true, Some(a), Some(b)) => {
            if !ctrl {
                sel.clear();
            }
            for n in &names[a.min(b)..=a.max(b)] {
                if !sel.contains(n) {
                    sel.push(n.clone());
                }
            }
        }
        _ if ctrl => {
            if let Some(k) = sel.iter().position(|n| n == clicked) {
                sel.remove(k);
            } else {
                sel.push(clicked.to_string());
            }
            *anchor = clicked.to_string();
        }
        _ => {
            *sel = vec![clicked.to_string()];
            *anchor = clicked.to_string();
        }
    }
}

fn layer_manager(app: &mut DraftworkApp, ui: &mut Ui) {
    let sel_id = Id::NULL.with("layer_sel");
    let anchor_id = Id::NULL.with("layer_anchor");
    // The layer being renamed and the name typed so far.
    let edit_id = Id::NULL.with("layer_edit");
    let mut sel: Vec<String> = ui.data_mut(|d| d.get_temp_mut_or_default::<Vec<String>>(sel_id).clone());
    let mut anchor: String = ui.data_mut(|d| d.get_temp_mut_or_default::<String>(anchor_id).clone());
    let mut editing: Option<(String, String)> = ui.data_mut(|d| d.get_temp::<(String, String)>(edit_id));
    sel.retain(|n| app.doc.layers.contains(n));
    let names: Vec<String> = app.doc.layers.iter().map(|l| l.name.clone()).collect();
    let dark = app.settings.theme == UiTheme::Dark;
    let mut new_layer = false;
    let mut delete = false;
    let mut set_current: Option<String> = None;
    let mut start_rename: Option<String> = None;

    // The list has the keyboard once clicked, until a click elsewhere.
    if ui.input(|i| i.pointer.any_pressed()) {
        app.layer_keys = ui.ui_contains_pointer();
    }
    if app.layer_keys && editing.is_none() && !ui.ctx().egui_wants_keyboard_input() {
        let (m, del, all, up, down, home, end, f2) = ui.input(|i| {
            (i.modifiers, i.key_pressed(egui::Key::Delete), i.key_pressed(egui::Key::A) && i.modifiers.command, i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::Home), i.key_pressed(egui::Key::End), i.key_pressed(egui::Key::F2))
        });
        delete |= del;
        if all {
            sel = names.clone();
        }
        // Arrows move the selection; with Shift they stretch the block.
        let last = names.iter().position(|n| sel.last() == Some(n));
        let to = match (up, down, home, end) {
            (true, ..) => Some(last.map_or(0, |k| k.saturating_sub(1))),
            (_, true, ..) => Some(last.map_or(0, |k| (k + 1).min(names.len().saturating_sub(1)))),
            (_, _, true, _) => Some(0),
            (.., true) => Some(names.len().saturating_sub(1)),
            _ => None,
        };
        if let Some(n) = to.and_then(|k| names.get(k)) {
            if m.shift {
                click_select(&mut sel, &mut anchor, &names, n, false, true);
                // The moving end stays last, so the next arrow goes on from it.
                sel.retain(|x| x != n);
                sel.push(n.clone());
            } else {
                click_select(&mut sel, &mut anchor, &names, n, false, false);
            }
        }
        if f2 && sel.len() == 1 {
            start_rename = Some(sel[0].clone());
        }
    }

    ui.horizontal(|ui| {
        new_layer |= crate::icons::icon_button(ui, "layers", "New layer").clicked();
        delete |= crate::icons::icon_button(ui, "erase", "Delete").clicked();
        if crate::icons::icon_button(ui, "check", "Set current").clicked() && sel.len() == 1 {
            set_current = Some(sel[0].clone());
        }
        ui.label(RichText::new(tf!("Current layer: {}", app.doc.header.current_layer)).strong());
        ui.label(RichText::new(tf!("{} of {} layers selected", sel.len(), names.len())).color(theme::ACCENT));
    });
    ui.label(
        RichText::new(t!("Click a row to select it, Ctrl+click for several, Shift+click for a block. A change on a selected row is made on all of them. Double-click the name to rename, the status to set current."))
            .small()
            .weak(),
    );
    ui.separator();

    let layers: Vec<Layer> = app.doc.layers.iter().cloned().collect();
    let mut changed: Vec<Layer> = vec![];
    // A change made on a selected row: for all of them.
    let mut for_all: Option<(Layer, Layer)> = None;
    let mut rename: Option<(String, String)> = None;
    let width: f32 = LAYER_COLS.iter().map(|c| c.1).sum();
    let row_h = 26.0;
    let visuals = ui.visuals().clone();
    // Header.
    let (head, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
    let mut x = head.left();
    for (h, w) in LAYER_COLS {
        ui.painter().text(egui::pos2(x + 6.0, head.center().y), egui::Align2::LEFT_CENTER, t!(h), egui::FontId::proportional(13.0), visuals.strong_text_color());
        x += w;
    }
    ui.painter().hline(head.x_range(), head.bottom(), visuals.widgets.noninteractive.bg_stroke);
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (row, l) in layers.into_iter().enumerate() {
            let current = app.doc.header.current_layer.eq_ignore_ascii_case(&l.name);
            let selected = sel.iter().any(|n| *n == l.name);
            let (rect, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
            let fill = if selected {
                visuals.selection.bg_fill
            } else if resp.hovered() {
                visuals.widgets.hovered.weak_bg_fill
            } else if row % 2 == 1 {
                visuals.faint_bg_color
            } else {
                Color32::TRANSPARENT
            };
            ui.painter().rect_filled(rect, 2.0, fill);
            let text_color = if selected { visuals.selection.stroke.color } else { visuals.text_color() };
            let cell = |k: usize| {
                let x0 = rect.left() + LAYER_COLS[..k].iter().map(|c| c.1).sum::<f32>();
                egui::Rect::from_min_max(egui::pos2(x0 + 4.0, rect.top() + 1.0), egui::pos2(x0 + LAYER_COLS[k].1 - 4.0, rect.bottom() - 1.0))
            };
            let mut nl = l.clone();
            let mut touched = false;
            let put = |ui: &mut Ui, k: usize, add: &mut dyn FnMut(&mut Ui)| {
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(cell(k)).id_salt((row, k)).layout(egui::Layout::left_to_right(egui::Align::Center)));
                add(&mut child);
            };
            // Status and name: painted, so a click on them is a click on the row.
            if current {
                ui.painter().text(cell(0).left_center() + vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, "✔", egui::FontId::proportional(14.0), Color32::from_rgb(70, 180, 90));
            }
            let renaming = editing.as_ref().is_some_and(|(n, _)| *n == l.name);
            if renaming {
                let (_, buf) = editing.as_mut().expect("renaming");
                let mut done = None;
                put(ui, 1, &mut |ui| {
                    let r = ui.add(egui::TextEdit::singleline(buf).desired_width(ui.available_width()));
                    if !r.has_focus() && !r.lost_focus() {
                        r.request_focus();
                    }
                    if r.lost_focus() {
                        done = Some(!ui.input(|i| i.key_pressed(egui::Key::Escape)));
                    }
                });
                if let Some(ok) = done {
                    let (old, new) = editing.take().expect("renaming");
                    if ok && new != old {
                        rename = Some((old, new));
                    }
                }
            } else {
                let galley = ui.painter().layout_no_wrap(l.name.clone(), egui::FontId::proportional(14.0), text_color);
                let c = cell(1);
                ui.painter().with_clip_rect(c).galley(egui::pos2(c.left() + 2.0, c.center().y - galley.size().y / 2.0), galley, text_color);
            }
            put(ui, 2, &mut |ui| {
                if crate::ribbon::tool_icon(ui, if l.on { "bulb_on" } else { "bulb_off" }, 20.0, dark).on_hover_text(t!("On/off")).clicked() {
                    nl.on = !nl.on;
                }
            });
            put(ui, 3, &mut |ui| {
                let r = crate::ribbon::tool_icon(ui, if l.frozen { "snow" } else { "sun" }, 20.0, dark);
                if r.on_hover_text(t!(if current { "The current layer cannot be frozen" } else { "Freeze/thaw" })).clicked() && !current {
                    nl.frozen = !nl.frozen;
                }
            });
            put(ui, 4, &mut |ui| {
                if crate::ribbon::tool_icon(ui, if l.locked { "lock" } else { "lock_open" }, 20.0, dark).on_hover_text(t!("Lock/unlock")).clicked() {
                    nl.locked = !nl.locked;
                }
            });
            put(ui, 5, &mut |ui| {
                ui.push_id(format!("c_{}", l.name), |ui| {
                    touched |= color_picker(ui, &mut nl.color, false);
                });
            });
            put(ui, 6, &mut |ui| {
                touched |= linetype_combo(ui, &format!("lt_{}", l.name), &app.doc, &mut nl.linetype, false);
            });
            put(ui, 7, &mut |ui| {
                touched |= lineweight_combo(ui, &format!("lw_{}", l.name), &mut nl.lineweight, false);
            });
            put(ui, 8, &mut |ui| {
                ui.checkbox(&mut nl.plot, "");
            });
            let _ = touched;
            // A click on the row (outside its buttons) selects it.
            let m = ui.input(|i| i.modifiers);
            if resp.clicked() && !renaming {
                click_select(&mut sel, &mut anchor, &names, &l.name, m.command, m.shift);
                editing = None;
            }
            if resp.secondary_clicked() && !selected {
                click_select(&mut sel, &mut anchor, &names, &l.name, false, false);
            }
            if resp.double_clicked() {
                let p = resp.interact_pointer_pos().unwrap_or(rect.center());
                if cell(0).contains(p) {
                    set_current = Some(l.name.clone());
                } else if cell(1).contains(p) {
                    start_rename = Some(l.name.clone());
                }
            }
            resp.context_menu(|ui| {
                if sel.len() == 1 && ui.button(t!("Set current")).clicked() {
                    set_current = Some(l.name.clone());
                    ui.close();
                }
                if sel.len() == 1 && ui.button(t!("Rename")).clicked() {
                    start_rename = Some(l.name.clone());
                    ui.close();
                }
                if ui.button(t!("New layer")).clicked() {
                    new_layer = true;
                    ui.close();
                }
                if ui.button(t!("Delete")).clicked() {
                    delete = true;
                    ui.close();
                }
                ui.separator();
                if ui.button(t!("Select all")).clicked() {
                    sel = names.clone();
                    ui.close();
                }
                if ui.button(t!("Invert selection")).clicked() {
                    sel = names.iter().filter(|n| !sel.contains(n)).cloned().collect();
                    ui.close();
                }
            });
            if nl != l {
                if selected && sel.len() > 1 {
                    for_all = Some((l.clone(), nl));
                } else {
                    // A change on a row not selected: that row alone, which becomes the selection.
                    if !selected {
                        click_select(&mut sel, &mut anchor, &names, &l.name, false, false);
                    }
                    changed.push(nl);
                }
            }
        }
    });

    if let Some((before, after)) = for_all {
        for name in &sel {
            if let Some(mut other) = app.doc.layers.get(name).cloned() {
                let current = app.doc.header.current_layer.eq_ignore_ascii_case(name);
                same_change(&before, &after, &mut other, current);
                changed.push(other);
            }
        }
    }
    if !changed.is_empty() {
        app.doc.begin("LAYER");
        for l in changed {
            app.doc.set_layer(l);
        }
        app.doc.commit();
        app.cache.invalidate();
    }
    if let Some(name) = set_current {
        if app.doc.layers.get(&name).is_some_and(|l| l.frozen) {
            app.engine.print(tf!("Layer \"{}\" is frozen: thaw it before making it current.", name));
        } else {
            app.doc.header.current_layer = name;
        }
    }
    if new_layer {
        let mut i = 1;
        while app.doc.layers.contains(&format!("Layer{i}")) {
            i += 1;
        }
        let name = format!("Layer{i}");
        // The new layer takes the properties of the selected one, as in AutoCAD.
        let mut l = sel.last().and_then(|n| app.doc.layers.get(n)).cloned().unwrap_or_else(|| Layer::new(&name));
        l.name = name.clone();
        app.doc.begin("LAYER");
        app.doc.set_layer(l);
        app.doc.commit();
        anchor = name.clone();
        sel = vec![name.clone()];
        start_rename = Some(name);
    }
    if delete && !sel.is_empty() {
        app.doc.begin("LAYER");
        for name in std::mem::take(&mut sel) {
            if let Err(e) = app.doc.delete_layer(&name) {
                app.engine.print(e);
                // Layers that cannot be deleted stay selected.
                sel.push(name);
            }
        }
        app.doc.commit();
        app.cache.invalidate();
    }
    if let Some(name) = start_rename.filter(|n| n != "0") {
        sel = vec![name.clone()];
        anchor = name.clone();
        editing = Some((name.clone(), name));
    }
    if let Some((old, new)) = rename {
        rename_layer(app, &old, &new);
        if app.doc.layers.contains(&new) {
            anchor = new.clone();
            sel = vec![new];
        }
    }
    ui.data_mut(|d| {
        d.insert_temp(sel_id, sel);
        d.insert_temp(anchor_id, anchor);
        match editing {
            Some(e) => {
                d.insert_temp(edit_id, e);
            }
            None => d.remove::<(String, String)>(edit_id),
        }
    });
}

#[allow(dead_code)]
fn pending_label(p: &Pending) -> &'static str {
    match p {
        Pending::New => "new drawing",
        Pending::Close => "closing",
        Pending::Open(_) => "opening",
        Pending::Exit => "exit",
    }
}

// ------------------------------------------------------------------ dimension styles

/// Combo of the linear unit formats (a grid row).
fn unit_combo(ui: &mut Ui, id: &str, unit: &mut draftwork_core::LinearUnit) {
    ui.label(t!("Unit format"));
    ComboBox::from_id_salt(id).selected_text(unit.label()).show_ui(ui, |ui| {
        for u in draftwork_core::LinearUnit::ALL {
            ui.selectable_value(unit, u, u.label());
        }
    });
    ui.end_row();
}

/// Precision row: decimals, or the smallest fraction (1/2^n) of the fractional formats.
fn precision_row(ui: &mut Ui, unit: draftwork_core::LinearUnit, decimals: &mut usize) {
    ui.label(t!("Precision"));
    if unit.uses_fractions() {
        ComboBox::from_id_salt(("dim_frac", unit.code())).selected_text(format!("1/{}", 1u32 << (*decimals).min(8))).show_ui(ui, |ui| {
            for n in 0..=8usize {
                ui.selectable_value(decimals, n, format!("1/{}", 1u32 << n));
            }
        });
    } else {
        ui.add(DragValue::new(decimals).range(0..=8));
    }
    ui.end_row();
}

/// Zero suppression row (DIMZIN): leading and trailing zeros, or zero feet and
/// inches for the feet-and-inches formats.
fn zeros_row(ui: &mut Ui, unit: draftwork_core::LinearUnit, zin: &mut u8) {
    ui.label(t!("Zero suppression"));
    ui.horizontal(|ui| {
        if matches!(unit, draftwork_core::LinearUnit::Architectural | draftwork_core::LinearUnit::Engineering) {
            // Bits 0-1: 0 suppress both, 1 show both, 2 show feet, 3 show inches.
            let (mut feet, mut inches) = (matches!(*zin & 3, 1 | 2), matches!(*zin & 3, 1 | 3));
            ui.checkbox(&mut feet, t!("0 feet"));
            ui.checkbox(&mut inches, t!("0 inches"));
            let mode = match (feet, inches) {
                (false, false) => 0,
                (true, true) => 1,
                (true, false) => 2,
                (false, true) => 3,
            };
            *zin = (*zin & !3) | mode;
        } else {
            let (mut lead, mut trail) = (*zin & 4 != 0, *zin & 8 != 0);
            ui.checkbox(&mut lead, t!("Leading"));
            ui.checkbox(&mut trail, t!("Trailing"));
            *zin = (*zin & 3) | if lead { 4 } else { 0 } | if trail { 8 } else { 0 };
        }
    });
    ui.end_row();
}

/// Dimension style manager: list of styles on the left, properties on the right.
/// Sample part with linear, aligned and diameter dimensions drawn with `st`
/// (sizes multiplied by the overall scale, as they would appear in the drawing).
fn dim_style_preview(ui: &mut Ui, doc: &Document, st: &draftwork_core::DimStyle) {
    use draftwork_core::DimGeom;
    use draftwork_geom::Point2;
    let (rect, _) = ui.allocate_exact_size(vec2(300.0, 240.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, Color32::from_rgb(33, 40, 48));
    let k = st.scale.max(1e-6) * if st.annotative { doc.header.annotation_scale.max(1e-6) } else { 1.0 };
    let mut st = st.clone();
    if st.annotative {
        st.scale = k;
    }
    let p = |x: f64, y: f64| Point2::new(x * k, y * k);
    // Part: a plate with a slanted corner and a hole.
    let outline = [p(0.0, 0.0), p(40.0, 0.0), p(40.0, 18.0), p(28.0, 28.0), p(0.0, 28.0), p(0.0, 0.0)];
    let mut ents: Vec<Entity> = outline.windows(2).map(|w| Entity::new(Line::new(w[0], w[1]))).collect();
    ents.push(Entity::new(Circle { center: p(13.0, 14.0), radius: 6.0 * k }));
    let dims = [
        DimGeom::Linear { p1: p(0.0, 0.0), p2: p(40.0, 0.0), line_point: p(0.0, -9.0), angle: 0.0, aligned: false },
        DimGeom::Linear { p1: p(0.0, 0.0), p2: p(0.0, 28.0), line_point: p(-9.0, 0.0), angle: std::f64::consts::FRAC_PI_2, aligned: false },
        DimGeom::Linear { p1: p(40.0, 18.0), p2: p(28.0, 28.0), line_point: p(40.0, 30.0), angle: (p(28.0, 28.0) - p(40.0, 18.0)).angle(), aligned: true },
        DimGeom::Diameter { center: p(13.0, 14.0), radius: 6.0 * k, text_point: p(24.0, 22.0), chord: None },
    ];
    for g in &dims {
        let mut built = draftwork_core::dimension::build(&st, g, None).entities;
        doc.user_arrows(&mut built);
        ents.extend(built);
    }
    let mut bb = draftwork_geom::BBox::EMPTY;
    for e in &ents {
        bb = bb.union(&doc.compute_bbox(e));
    }
    let mut view = crate::view::View { center: bb.center(), scale: 1.0, rect };
    view.fit(&bb);
    let style = crate::raster::Style { lineweight: false, pdmode: 0, pdsize: 0.0, light_bg: false, mask: Color32::from_rgb(33, 40, 48) };
    crate::raster::Raster::new(&painter, &view, style).draw_entities(doc, &ents, None);
}

fn dimstyle_manager(app: &mut DraftworkApp, ui: &mut Ui) {
    let sel_id = Id::NULL.with("dimstyle_sel");
    let mut sel: String = ui.data_mut(|d| d.get_temp::<String>(sel_id)).unwrap_or_else(|| app.doc.header.current_dim_style.clone());
    if app.doc.dim_styles.get(&sel).is_none() {
        sel = app.doc.dim_styles.iter().next().map(|s| s.name.clone()).unwrap_or_default();
    }
    let mut changed: Option<draftwork_core::DimStyle> = None;
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(170.0);
            ui.label(RichText::new(t!("Styles")).strong());
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_height(260.0);
                ui.set_width(160.0);
                for s in app.doc.dim_styles.iter() {
                    let current = s.name.eq_ignore_ascii_case(&app.doc.header.current_dim_style);
                    let label = if current { format!("▶ {}", s.name) } else { s.name.clone() };
                    if ui.selectable_label(sel == s.name, label).clicked() {
                        sel = s.name.clone();
                    }
                }
            });
            ui.add_space(6.0);
            if crate::icons::icon_button(ui, "check", "Set current").clicked() {
                app.doc.header.current_dim_style = sel.clone();
            }
            if crate::icons::icon_button(ui, "copy", "New (copy)").clicked() {
                if let Some(mut s) = app.doc.dim_styles.get(&sel).cloned() {
                    let mut i = 1;
                    while app.doc.dim_styles.contains(&format!("{}-{i}", s.name)) {
                        i += 1;
                    }
                    s.name = format!("{}-{i}", s.name);
                    sel = s.name.clone();
                    app.doc.dim_styles.insert(s);
                }
            }
        });
        // No vertical separator here: inside a horizontal layout it grows the window every frame.
        ui.add_space(14.0);
        ui.vertical(|ui| {
            let Some(mut st) = app.doc.dim_styles.get(&sel).cloned() else { return };
            let text_styles: Vec<String> = app.doc.text_styles.iter().map(|t| t.name.clone()).collect();
            // The blocks of the drawing that can be arrowheads (user arrows).
            let mut user_arrows: Vec<String> = app
                .doc
                .blocks()
                .filter(|b| !b.name.starts_with('*') && b.xref.is_none() && !draftwork_core::ARROWS.iter().any(|a| a.0.eq_ignore_ascii_case(&b.name)))
                .map(|b| b.name.clone())
                .collect();
            user_arrows.sort_by_key(|n| n.to_lowercase());
            let before = st.clone();
            ui.label(RichText::new(tf!("Properties of \"{}\"", st.name)).strong());
            ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
            // Fixed width: separators and grids would otherwise grow the window.
            ui.set_width(430.0);
            // Tabs as in the AutoCAD "Modify Dimension Style" dialog.
            let tab_id = Id::NULL.with("dimstyle_tab");
            let mut tab: usize = ui.data_mut(|d| d.get_temp(tab_id)).unwrap_or(0);
            ui.horizontal(|ui| {
                for (i, name) in ["Lines and arrows", "Text", "Fit", "Units", "Alternate units", "Tolerances"].iter().enumerate() {
                    if ui.selectable_label(tab == i, t!(name)).clicked() {
                        tab = i;
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(tab_id, tab));
            ui.separator();
            egui::Grid::new(("dimstyle_grid", tab)).num_columns(2).spacing(vec2(12.0, 7.0)).min_col_width(200.0).show(ui, |ui| {
                let num = |ui: &mut Ui, label: &str, v: &mut f64| {
                    ui.label(t!(label));
                    ui.add(DragValue::new(v).speed(0.05).range(0.0..=1e6).max_decimals(4));
                    ui.end_row();
                };
                match tab {
                    0 => {
                        ui.label(t!("Line color"));
                        color_picker(ui, &mut st.line_color, true);
                        ui.end_row();
                        num(ui, "Baseline spacing", &mut st.baseline_spacing);
                        num(ui, "Extend beyond dimension line", &mut st.ext_extend);
                        num(ui, "Offset from origin (extension)", &mut st.ext_offset);
                        // Extension lines (DIMSE1, DIMSE2).
                        ui.label(t!("Suppress extension lines"));
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut st.suppress_ext1, t!("1st"));
                            ui.checkbox(&mut st.suppress_ext2, t!("2nd"));
                        });
                        ui.end_row();
                        ui.label(t!("Extension line color"));
                        ui.push_id("dimextcol", |ui| color_picker(ui, &mut st.ext_color, true));
                        ui.end_row();
                        // Arrowheads (DIMBLK1, DIMBLK2, DIMLDRBLK): the second follows the
                        // first while they are the same, as in AutoCAD.
                        let arrow_combo = |ui: &mut Ui, id: &str, label: &str, v: &mut String| -> bool {
                            ui.label(t!(label));
                            let mut ch = false;
                            ComboBox::from_id_salt(id).selected_text(draftwork_core::arrow_label(v)).width(180.0).show_ui(ui, |ui| {
                                for (name, _) in draftwork_core::ARROWS {
                                    ch |= ui.selectable_value(v, name.to_string(), draftwork_core::arrow_label(name)).changed();
                                }
                                if !user_arrows.is_empty() {
                                    ui.separator();
                                    for name in &user_arrows {
                                        ch |= ui.selectable_value(v, name.clone(), name.as_str()).changed();
                                    }
                                }
                            });
                            ui.end_row();
                            ch
                        };
                        let same = st.arrow1 == st.arrow2;
                        if arrow_combo(ui, "dim_arrow1", "First arrowhead", &mut st.arrow1) && same {
                            st.arrow2 = st.arrow1.clone();
                        }
                        arrow_combo(ui, "dim_arrow2", "Second arrowhead", &mut st.arrow2);
                        arrow_combo(ui, "dim_arrowl", "Leader arrowhead", &mut st.leader_arrow);
                        num(ui, "Arrow size", &mut st.arrow_size);
                        // Arc length symbol (DIMARCSYM) and jog angle (DIMJOGANG).
                        ui.label(t!("Arc length symbol"));
                        let symbols = ["Preceding dimension text", "Above dimension text", "None"];
                        ComboBox::from_id_salt("dim_arcsym").selected_text(t!(symbols[st.arc_symbol.min(2) as usize])).show_ui(ui, |ui| {
                            for (i, n) in symbols.iter().enumerate() {
                                ui.selectable_value(&mut st.arc_symbol, i as u8, t!(n));
                            }
                        });
                        ui.end_row();
                        ui.label(t!("Jog angle of radius dimensions"));
                        let mut deg = st.jog_angle.to_degrees();
                        if ui.add(DragValue::new(&mut deg).speed(1.0).range(5.0..=90.0).suffix("°").max_decimals(2)).changed() {
                            st.jog_angle = deg.to_radians();
                        }
                        ui.end_row();
                        // Width of the breaks made by objects (DIMBREAK).
                        num(ui, "Break size", &mut st.break_size);
                    }
                    1 => {
                        // Text: style, color, height and placement (DIMTXSTY, DIMTAD).
                        ui.label(t!("Text style"));
                        ComboBox::from_id_salt("dim_txsty").selected_text(st.text_style.clone()).show_ui(ui, |ui| {
                            for n in &text_styles {
                                ui.selectable_value(&mut st.text_style, n.clone(), n);
                            }
                        });
                        ui.end_row();
                        ui.label(t!("Text color"));
                        ui.push_id("dimtxtcol", |ui| color_picker(ui, &mut st.text_color, true));
                        ui.end_row();
                        num(ui, "Text height", &mut st.text_height);
                        ui.label(t!("Text placement"));
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut st.text_above, true, t!("Above the line"));
                            ui.radio_value(&mut st.text_above, false, t!("Centered"));
                        });
                        ui.end_row();
                        ui.label(t!("Horizontal placement"));
                        let names = ["Centered", "At ext line 1", "At ext line 2", "Over ext line 1", "Over ext line 2"];
                        ComboBox::from_id_salt("dim_just").selected_text(t!(names[st.text_just.min(4) as usize])).show_ui(ui, |ui| {
                            for (i, n) in names.iter().enumerate() {
                                ui.selectable_value(&mut st.text_just, i as u8, t!(n));
                            }
                        });
                        ui.end_row();
                        // DIMTIH, DIMTOH: horizontal, aligned, or ISO (aligned inside,
                        // horizontal outside).
                        ui.label(t!("Text alignment"));
                        let kinds = [((true, true), "Horizontal"), ((false, false), "Aligned with dimension line"), ((false, true), "ISO standard")];
                        let now = (st.inside_horizontal, st.outside_horizontal);
                        let shown = kinds.iter().find(|k| k.0 == now).map_or("Horizontal", |k| k.1);
                        ComboBox::from_id_salt("dim_tih").selected_text(t!(shown)).show_ui(ui, |ui| {
                            for (v, n) in kinds {
                                if ui.selectable_label(now == v, t!(n)).clicked() {
                                    (st.inside_horizontal, st.outside_horizontal) = v;
                                }
                            }
                        });
                        ui.end_row();
                        num(ui, "Text offset from dimension line", &mut st.text_gap);
                    }
                    2 => {
                        // Fit: annotative (follows the annotation scale) or a fixed overall scale.
                        ui.label(t!("Annotative"));
                        ui.checkbox(&mut st.annotative, "").on_hover_text(t!("Sizes are on paper: the drawing annotation scale (CANNOSCALE) sets the overall scale"));
                        ui.end_row();
                        ui.add_enabled_ui(!st.annotative, |ui| ui.label(t!("Overall scale (DIMSCALE)")));
                        ui.add_enabled(!st.annotative, DragValue::new(&mut st.scale).speed(0.05).range(0.0..=1e6).max_decimals(4));
                        ui.end_row();
                        // What leaves the extension lines first (DIMATFIT), the text kept
                        // between them (DIMTIX), the arrows outside (DIMSOXD), the line
                        // between them (DIMTOFL).
                        ui.label(t!("Move outside first"));
                        let fits = [(3u8, "Either text or arrows (best fit)"), (1, "Arrows"), (2, "Text"), (0, "Both text and arrows")];
                        let current = fits.iter().find(|f| f.0 == st.fit).map_or(fits[0].1, |f| f.1);
                        ComboBox::from_id_salt("dim_fit").selected_text(t!(current)).width(220.0).show_ui(ui, |ui| {
                            for (v, n) in fits {
                                ui.selectable_value(&mut st.fit, v, t!(n));
                            }
                        });
                        ui.end_row();
                        ui.label(t!("Always keep text between ext lines"));
                        ui.checkbox(&mut st.text_inside, "");
                        ui.end_row();
                        ui.label(t!("Suppress arrows if they don't fit inside extension lines"));
                        ui.checkbox(&mut st.suppress_outside_arrows, "");
                        ui.end_row();
                        ui.label(t!("Draw dim line between ext lines"));
                        ui.checkbox(&mut st.force_line, "");
                        ui.end_row();
                        // A text moved by hand (DIMTMOVE).
                        ui.label(t!("Text placement when moved"));
                        let moves = ["Beside the dimension line", "Over dimension line, with leader", "Over dimension line, without leader"];
                        ComboBox::from_id_salt("dim_tmove").selected_text(t!(moves[st.text_move.min(2) as usize])).width(220.0).show_ui(ui, |ui| {
                            for (i, n) in moves.iter().enumerate() {
                                ui.selectable_value(&mut st.text_move, i as u8, t!(n));
                            }
                        });
                        ui.end_row();
                    }
                    3 => {
                        // Primary units: format, precision, zeros, scale, rounding,
                        // prefix/suffix (DIMLUNIT, DIMDEC, DIMZIN, DIMLFAC, DIMRND, DIMPOST).
                        unit_combo(ui, "dim_lunit", &mut st.unit);
                        precision_row(ui, st.unit, &mut st.decimals);
                        // Fractions (DIMFRAC) and their height (DIMTFAC, also of the tolerances).
                        let fractions = st.unit.uses_fractions();
                        ui.add_enabled_ui(fractions, |ui| ui.label(t!("Fraction format")));
                        let kinds = ["Horizontal", "Diagonal", "Not stacked"];
                        ui.add_enabled_ui(fractions, |ui| {
                            ComboBox::from_id_salt("dim_frac").selected_text(t!(kinds[st.fraction_format.clamp(0, 2) as usize])).show_ui(ui, |ui| {
                                for (i, k) in kinds.iter().enumerate() {
                                    ui.selectable_value(&mut st.fraction_format, i as i64, t!(k));
                                }
                            });
                        });
                        ui.end_row();
                        ui.add_enabled_ui(fractions, |ui| ui.label(t!("Fraction height scale")));
                        ui.add_enabled(fractions, DragValue::new(&mut st.tol_height).speed(0.01).range(0.1..=4.0).max_decimals(2));
                        ui.end_row();
                        ui.label(t!("Decimal separator"));
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut st.decimal_separator, ',', t!("Comma"));
                            ui.radio_value(&mut st.decimal_separator, '.', t!("Period"));
                        });
                        ui.end_row();
                        zeros_row(ui, st.unit, &mut st.zero_suppression);
                        num(ui, "Measurement scale factor", &mut st.linear_factor);
                        num(ui, "Round off", &mut st.round_off);
                        ui.label(t!("Prefix / suffix (<> = measurement)"));
                        ui.add(egui::TextEdit::singleline(&mut st.suffix).desired_width(120.0));
                        ui.end_row();
                        ui.label(t!("Angles"));
                        ComboBox::from_id_salt("dim_aunit").selected_text(st.angle_unit.label()).show_ui(ui, |ui| {
                            for u in draftwork_core::AngleUnit::ALL {
                                ui.selectable_value(&mut st.angle_unit, u, u.label());
                            }
                        });
                        ui.end_row();
                        ui.label(t!("Angle precision"));
                        let mut adec = st.angle_decimals.unwrap_or(st.decimals);
                        if ui.add(DragValue::new(&mut adec).range(0..=8)).changed() {
                            st.angle_decimals = Some(adec);
                        }
                        ui.end_row();
                    }
                    4 => {
                        // Alternate units (DIMALT, DIMALTF, DIMALTU, DIMALTD, DIMALTZ, DIMALTRND, DIMAPOST).
                        ui.label(t!("Display alternate units"));
                        ui.checkbox(&mut st.alt_units, "");
                        ui.end_row();
                        ui.add_enabled_ui(st.alt_units, |ui| {
                            ui.label(t!("Multiplier for alternate units"));
                        });
                        ui.add_enabled(st.alt_units, DragValue::new(&mut st.alt_factor).speed(0.01).range(0.0..=1e6).max_decimals(6));
                        ui.end_row();
                        if st.alt_units {
                            unit_combo(ui, "dim_altu", &mut st.alt_unit);
                            precision_row(ui, st.alt_unit, &mut st.alt_decimals);
                            zeros_row(ui, st.alt_unit, &mut st.alt_zero_suppression);
                            num(ui, "Round off", &mut st.alt_round_off);
                            ui.label(t!("Suffix ([] = alternate measurement)"));
                            ui.add(egui::TextEdit::singleline(&mut st.alt_suffix).desired_width(120.0));
                            ui.end_row();
                        }
                    }
                    _ => {
                        // Tolerances: none, symmetric/deviation (DIMTOL) or limits (DIMLIM).
                        ui.label(t!("Method"));
                        let mut method = if st.limits { 2 } else if st.tolerance { 1 } else { 0 };
                        ComboBox::from_id_salt("dim_tolm")
                            .selected_text(t!(["None", "Symmetric / deviation", "Limits"][method]))
                            .show_ui(ui, |ui| {
                                for (i, n) in ["None", "Symmetric / deviation", "Limits"].iter().enumerate() {
                                    ui.selectable_value(&mut method, i, t!(n));
                                }
                            });
                        st.tolerance = method == 1;
                        st.limits = method == 2;
                        ui.end_row();
                        let on = method != 0;
                        ui.add_enabled_ui(on, |ui| ui.label(t!("Upper value")));
                        ui.add_enabled(on, DragValue::new(&mut st.tol_plus).speed(0.01).range(0.0..=1e6).max_decimals(4));
                        ui.end_row();
                        ui.add_enabled_ui(on, |ui| ui.label(t!("Lower value")));
                        ui.add_enabled(on, DragValue::new(&mut st.tol_minus).speed(0.01).range(0.0..=1e6).max_decimals(4));
                        ui.end_row();
                        ui.add_enabled_ui(on, |ui| ui.label(t!("Precision")));
                        ui.add_enabled(on, DragValue::new(&mut st.tol_decimals).range(0..=8));
                        ui.end_row();
                        ui.add_enabled_ui(on, |ui| ui.label(t!("Scaling for height")));
                        ui.add_enabled(on, DragValue::new(&mut st.tol_height).speed(0.01).range(0.1..=4.0).max_decimals(2));
                        ui.end_row();
                    }
                }
            });
            });
            ui.add_space(14.0);
            // Live preview of the style being edited, as in the AutoCAD dialog.
            ui.vertical(|ui| {
                ui.label(RichText::new(t!("Preview")).strong());
                dim_style_preview(ui, &app.doc, &st);
            });
            });
            ui.add_space(6.0);
            ui.label(RichText::new(tf!("Example: {}", st.format(1234.5678))).color(theme::ACCENT));
            if st != before {
                changed = Some(st);
            }
        });
    });
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new(t!("Existing dimensions with this style are updated automatically.")).size(12.0));
    });
    if let Some(st) = changed {
        let name = st.name.clone();
        app.doc.dim_styles.insert(st);
        // Regenerate the dimensions using the edited style.
        let ids: Vec<EntityId> = app
            .doc
            .entities()
            .filter(|e| matches!(&e.kind, EntityKind::Dimension(d) if d.style.eq_ignore_ascii_case(&name)))
            .map(|e| e.id)
            .collect();
        if !ids.is_empty() {
            app.doc.begin("DIMSTYLE");
            for id in ids {
                app.doc.regenerate_dimension(id);
            }
            app.doc.commit();
        }
    }
    ui.data_mut(|d| d.insert_temp(sel_id, sel));
}

/// The value of a parameter of a dynamic block, when it is changed. Numbers are taken
/// when the editing ends: every change is a block of its own.
fn dynamic_parameter(ui: &mut egui::Ui, q: &draftwork_core::dynamic::Property) -> Option<f64> {
    use draftwork_core::dynamic::Kind;
    let id = egui::Id::NULL.with("dynamic_parameter").with(q.node);
    match q.kind {
        Kind::Flip => {
            let now = usize::from(q.value != 0.0);
            let mut chosen = None;
            egui::ComboBox::from_id_salt(id).selected_text(&q.states[now]).show_ui(ui, |ui| {
                for (i, s) in q.states.iter().enumerate() {
                    if ui.selectable_label(i == now, s).clicked() && i != now {
                        chosen = Some(i as f64);
                    }
                }
            });
            chosen
        }
        Kind::Linear if !q.list.is_empty() => {
            let show = |v: f64| format!("{}", (v * 1e6).round() / 1e6);
            let mut chosen = None;
            egui::ComboBox::from_id_salt(id).selected_text(show(q.value)).show_ui(ui, |ui| {
                for v in &q.list {
                    if ui.selectable_label((v - q.value).abs() < 1e-9, show(*v)).clicked() && (v - q.value).abs() > 1e-9 {
                        chosen = Some(*v);
                    }
                }
            });
            chosen
        }
        _ => {
            let angle = q.kind == Kind::Rotation;
            let shown = if angle { q.value.to_degrees() } else { q.value };
            let mut v = ui.data(|d| d.get_temp(id)).unwrap_or(shown);
            let r = ui.add(egui::DragValue::new(&mut v).speed(if angle { 1.0 } else { shown.abs().max(1.0) / 100.0 }).suffix(if angle { "°" } else { "" }).max_decimals(4));
            if r.has_focus() || r.dragged() {
                ui.data_mut(|d| d.insert_temp(id, v));
                return None;
            }
            let was: Option<f64> = ui.data_mut(|d| d.remove_temp(id));
            let v = if r.changed() { v } else { was? };
            ((v - shown).abs() > 1e-9).then_some(if angle { v.to_radians() } else { v })
        }
    }
}

#[cfg(test)]
mod layer_tests {
    use super::*;

    #[test]
    fn a_change_on_one_selected_layer_is_made_on_the_others() {
        let before = Layer::new("A");
        let mut after = before.clone();
        (after.on, after.frozen, after.color) = (false, true, draftwork_core::Color::Aci(1));
        let mut other = Layer::new("B");
        other.linetype = "DASHED".into();
        same_change(&before, &after, &mut other, false);
        assert!(!other.on && other.frozen && other.color == draftwork_core::Color::Aci(1));
        // What was not changed stays as it was.
        assert_eq!(other.linetype, "DASHED");
        // The current layer is turned off, but never frozen.
        let mut current = Layer::new("C");
        same_change(&before, &after, &mut current, true);
        assert!(!current.on && !current.frozen);
    }
}
