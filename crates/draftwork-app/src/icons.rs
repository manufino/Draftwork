// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Vector icons drawn on the fly (CAD style, no external resources).

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};
use std::f32::consts::{PI, TAU};

const FG_DARK: Color32 = Color32::from_rgb(222, 228, 236);
const FG_LIGHT: Color32 = Color32::from_rgb(45, 50, 60);
const BLUE: Color32 = Color32::from_rgb(86, 180, 255);
const YEL: Color32 = Color32::from_rgb(255, 214, 64);
const RED: Color32 = Color32::from_rgb(240, 80, 70);
const GRN: Color32 = Color32::from_rgb(110, 210, 110);
const DIM: Color32 = Color32::from_rgb(150, 160, 175);
const SNAPC: Color32 = Color32::from_rgb(170, 200, 0);

struct P<'a> {
    p: &'a Painter,
    r: Rect,
}

impl P<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        pos2(self.r.left() + x * self.r.width(), self.r.top() + y * self.r.height())
    }
    fn s(&self) -> f32 {
        self.r.width().min(self.r.height())
    }
    fn w(&self) -> f32 {
        (self.s() / 16.0).max(1.2)
    }
    fn line(&self, a: (f32, f32), b: (f32, f32), c: Color32) {
        self.p.line_segment([self.at(a.0, a.1), self.at(b.0, b.1)], Stroke::new(self.w(), c));
    }
    fn poly(&self, pts: &[(f32, f32)], closed: bool, c: Color32) {
        let mut v: Vec<Pos2> = pts.iter().map(|q| self.at(q.0, q.1)).collect();
        if closed {
            v.push(v[0]);
        }
        self.p.add(Shape::line(v, Stroke::new(self.w(), c)));
    }
    fn dashed(&self, a: (f32, f32), b: (f32, f32), c: Color32) {
        let pts = [self.at(a.0, a.1), self.at(b.0, b.1)];
        self.p.extend(Shape::dashed_line(&pts, Stroke::new(self.w() * 0.8, c), self.s() / 10.0, self.s() / 14.0));
    }
    fn circle(&self, c: (f32, f32), r: f32, col: Color32) {
        self.p.circle_stroke(self.at(c.0, c.1), r * self.s(), Stroke::new(self.w(), col));
    }
    fn arc(&self, c: (f32, f32), r: f32, a0: f32, a1: f32, col: Color32) {
        let n = 24;
        let pts: Vec<Pos2> = (0..=n)
            .map(|i| {
                let a = a0 + (a1 - a0) * i as f32 / n as f32;
                let cc = self.at(c.0, c.1);
                pos2(cc.x + a.cos() * r * self.s(), cc.y - a.sin() * r * self.s())
            })
            .collect();
        self.p.add(Shape::line(pts, Stroke::new(self.w(), col)));
    }
    fn dot(&self, c: (f32, f32), col: Color32) {
        let s = self.s() * 0.11;
        self.p.rect_filled(Rect::from_center_size(self.at(c.0, c.1), vec2(s, s)), 0.0, col);
    }
    fn fill_rect(&self, a: (f32, f32), b: (f32, f32), col: Color32) {
        self.p.rect_filled(Rect::from_two_pos(self.at(a.0, a.1), self.at(b.0, b.1)), 1.0, col);
    }
    fn text(&self, c: (f32, f32), t: &str, size: f32, col: Color32) {
        self.p.text(self.at(c.0, c.1), egui::Align2::CENTER_CENTER, t, egui::FontId::proportional(size * self.s()), col);
    }
}

/// Paints icon `name` inside the given rectangle.
#[allow(non_snake_case)]
pub fn paint(painter: &Painter, rect: Rect, name: &str, dark: bool) {
    let FG = if dark { FG_DARK } else { FG_LIGHT };
    let p = P { p: painter, r: rect.shrink(rect.width() * 0.06) };
    match name {
        "line" => {
            p.line((0.15, 0.85), (0.85, 0.15), FG);
            p.dot((0.15, 0.85), YEL);
            p.dot((0.85, 0.15), YEL);
        }
        "pline" => {
            p.poly(&[(0.1, 0.8), (0.35, 0.3), (0.6, 0.65)], false, FG);
            p.arc((0.75, 0.5), 0.17, PI * 1.1, PI * 2.4, FG);
            p.dot((0.1, 0.8), YEL);
            p.dot((0.35, 0.3), YEL);
            p.dot((0.6, 0.65), YEL);
        }
        "circle" => {
            p.circle((0.5, 0.5), 0.36, FG);
            p.line((0.5, 0.5), (0.82, 0.35), BLUE);
            p.dot((0.5, 0.5), YEL);
        }
        "arc" => {
            p.arc((0.5, 0.75), 0.4, 0.15, PI - 0.15, FG);
            p.dot((0.12, 0.69), YEL);
            p.dot((0.5, 0.35), YEL);
            p.dot((0.88, 0.69), YEL);
        }
        "rect" => {
            p.poly(&[(0.12, 0.25), (0.88, 0.25), (0.88, 0.75), (0.12, 0.75)], true, FG);
            p.dot((0.12, 0.75), YEL);
            p.dot((0.88, 0.25), YEL);
        }
        "polygon" => {
            let pts: Vec<(f32, f32)> = (0..6).map(|i| {
                let a = i as f32 * TAU / 6.0 + PI / 6.0;
                (0.5 + 0.38 * a.cos(), 0.5 - 0.38 * a.sin())
            }).collect();
            p.poly(&pts, true, FG);
            p.dot((0.5, 0.5), YEL);
        }
        "ellipse" => {
            let pts: Vec<(f32, f32)> = (0..=32).map(|i| {
                let a = i as f32 * TAU / 32.0;
                (0.5 + 0.4 * a.cos(), 0.5 - 0.24 * a.sin())
            }).collect();
            p.poly(&pts, false, FG);
            p.dot((0.5, 0.5), YEL);
        }
        "table" => {
            p.poly(&[(0.1, 0.18), (0.9, 0.18), (0.9, 0.82), (0.1, 0.82)], true, FG);
            p.fill_rect((0.1, 0.18), (0.9, 0.36), BLUE);
            for y in [0.36, 0.59] {
                p.line((0.1, y), (0.9, y), FG);
            }
            for x in [0.37, 0.63] {
                p.line((x, 0.36), (x, 0.82), FG);
            }
        }
        "leader" => {
            p.poly(&[(0.12, 0.85), (0.45, 0.42), (0.62, 0.42)], false, FG);
            p.poly(&[(0.12, 0.85), (0.27, 0.78), (0.19, 0.7)], true, FG);
            p.line((0.68, 0.32), (0.92, 0.32), BLUE);
            p.line((0.68, 0.45), (0.9, 0.45), BLUE);
            p.line((0.68, 0.58), (0.84, 0.58), BLUE);
        }
        "spline" => {
            let pts: Vec<(f32, f32)> = (0..=24).map(|i| {
                let t = i as f32 / 24.0;
                (0.1 + 0.8 * t, 0.5 - 0.28 * (t * TAU * 1.0).sin())
            }).collect();
            p.poly(&pts, false, FG);
            p.poly(&[(0.1, 0.5), (0.3, 0.12), (0.7, 0.88), (0.9, 0.5)], false, DIM);
            for c in [(0.1, 0.5), (0.3, 0.12), (0.7, 0.88), (0.9, 0.5)] {
                p.dot(c, YEL);
            }
        }
        "donut" => {
            for r in [0.36, 0.33, 0.3, 0.27, 0.24, 0.21] {
                p.circle((0.5, 0.5), r, FG);
            }
            p.dot((0.5, 0.5), YEL);
        }
        "revcloud" => {
            // Scalloped outline of arcs.
            for (c, a0) in [((0.25, 0.3), PI * 0.5), ((0.5, 0.25), PI * 0.2), ((0.75, 0.3), -PI * 0.2), ((0.8, 0.55), -PI * 0.6), ((0.65, 0.75), -PI), ((0.4, 0.78), -PI * 1.2), ((0.2, 0.6), PI * 0.8)] {
                p.arc(c, 0.13, a0 - 1.4, a0 + 1.4, FG);
            }
        }
        "point" => {
            p.line((0.5, 0.25), (0.5, 0.75), FG);
            p.line((0.25, 0.5), (0.75, 0.5), FG);
            p.circle((0.5, 0.5), 0.12, YEL);
        }
        "xline" => {
            p.line((0.05, 0.75), (0.95, 0.25), FG);
            p.line((0.25, 0.95), (0.75, 0.05), DIM);
            p.dot((0.5, 0.5), YEL);
        }
        "text" => {
            p.text((0.5, 0.5), "A", 0.85, FG);
            p.line((0.15, 0.9), (0.85, 0.9), BLUE);
        }
        "mtext" => {
            p.text((0.3, 0.3), "A", 0.5, FG);
            for (i, y) in [0.3, 0.5, 0.68, 0.86].iter().enumerate() {
                let x0 = if i == 0 { 0.55 } else { 0.1 };
                p.line((x0, *y), (0.9, *y), if i == 0 { FG } else { DIM });
            }
        }
        "move" => {
            p.line((0.5, 0.1), (0.5, 0.9), FG);
            p.line((0.1, 0.5), (0.9, 0.5), FG);
            for (a, b, c) in [((0.5, 0.1), (0.4, 0.22), (0.6, 0.22)), ((0.5, 0.9), (0.4, 0.78), (0.6, 0.78)), ((0.1, 0.5), (0.22, 0.4), (0.22, 0.6)), ((0.9, 0.5), (0.78, 0.4), (0.78, 0.6))] {
                p.poly(&[b, a, c], false, FG);
            }
        }
        "paste" | "paste_block" | "paste_orig" => {
            // A clipboard with a sheet on it.
            p.fill_rect((0.12, 0.14), (0.72, 0.95), Color32::from_rgb(196, 150, 90));
            p.fill_rect((0.3, 0.06), (0.54, 0.2), DIM);
            p.fill_rect((0.4, 0.34), (0.92, 0.95), Color32::from_rgb(236, 238, 242));
            match name {
                "paste_block" => {
                    p.poly(&[(0.5, 0.55), (0.82, 0.55), (0.82, 0.85), (0.5, 0.85)], true, BLUE);
                    p.dot((0.5, 0.85), YEL);
                }
                "paste_orig" => p.text((0.66, 0.66), "XY", 0.32, Color32::from_rgb(40, 90, 170)),
                _ => {
                    for y in [0.5, 0.64, 0.78] {
                        p.line((0.5, y), (0.82, y), DIM);
                    }
                }
            }
        }
        "cut" => {
            p.circle((0.27, 0.78), 0.14, FG);
            p.circle((0.73, 0.78), 0.14, FG);
            p.line((0.35, 0.67), (0.72, 0.08), FG);
            p.line((0.65, 0.67), (0.28, 0.08), FG);
        }
        "copyclip" | "copybase" => {
            p.poly(&[(0.12, 0.3), (0.6, 0.3), (0.6, 0.92), (0.12, 0.92)], true, DIM);
            p.fill_rect((0.4, 0.08), (0.9, 0.7), Color32::from_rgb(236, 238, 242));
            p.poly(&[(0.4, 0.08), (0.9, 0.08), (0.9, 0.7), (0.4, 0.7)], true, FG);
            if name == "copybase" {
                p.dot((0.4, 0.7), YEL);
            }
        }
        "boundary" => {
            p.poly(&[(0.12, 0.2), (0.88, 0.2), (0.88, 0.85), (0.12, 0.85)], true, BLUE);
            p.circle((0.5, 0.52), 0.16, DIM);
            p.dot((0.28, 0.4), YEL);
        }
        "divide" | "measure" => {
            p.line((0.08, 0.6), (0.92, 0.6), FG);
            let marks: &[f32] = if name == "divide" { &[0.08, 0.36, 0.64, 0.92] } else { &[0.08, 0.3, 0.52, 0.74] };
            for x in marks {
                p.line((*x, 0.45), (*x, 0.75), BLUE);
            }
            p.text((0.5, 0.25), if name == "divide" { "÷" } else { "↔" }, 0.38, YEL);
        }
        "draworder" => {
            p.fill_rect((0.1, 0.42), (0.6, 0.9), DIM);
            p.fill_rect((0.38, 0.12), (0.9, 0.6), BLUE);
            p.poly(&[(0.38, 0.12), (0.9, 0.12), (0.9, 0.6), (0.38, 0.6)], true, FG);
        }
        "pedit" | "splinedit" | "hatchedit" => {
            match name {
                "pedit" => p.poly(&[(0.08, 0.85), (0.3, 0.35), (0.55, 0.6), (0.8, 0.15)], false, FG),
                "splinedit" => p.arc((0.45, 0.75), 0.36, 0.2, PI - 0.2, FG),
                _ => {
                    p.poly(&[(0.1, 0.25), (0.7, 0.25), (0.7, 0.85), (0.1, 0.85)], true, FG);
                    for k in 0..4 {
                        let o = k as f32 * 0.15;
                        p.line((0.1 + o, 0.85), (0.1, 0.85 - o * 1.0), DIM);
                    }
                }
            }
            // A pencil.
            p.line((0.62, 0.62), (0.9, 0.34), YEL);
            p.line((0.55, 0.69), (0.62, 0.62), RED);
        }
        "overkill" => {
            p.line((0.1, 0.4), (0.9, 0.4), FG);
            p.line((0.1, 0.62), (0.9, 0.62), DIM);
            p.line((0.6, 0.75), (0.85, 0.95), RED);
            p.line((0.85, 0.75), (0.6, 0.95), RED);
        }
        "group" | "ungroup" | "groupedit" | "pickstyle" => {
            p.dashed((0.08, 0.1), (0.92, 0.1), BLUE);
            p.dashed((0.92, 0.1), (0.92, 0.9), BLUE);
            p.dashed((0.92, 0.9), (0.08, 0.9), BLUE);
            p.dashed((0.08, 0.9), (0.08, 0.1), BLUE);
            p.circle((0.35, 0.4), 0.14, FG);
            p.poly(&[(0.5, 0.5), (0.8, 0.5), (0.8, 0.78), (0.5, 0.78)], true, FG);
            match name {
                "ungroup" => {
                    p.line((0.6, 0.12), (0.85, 0.38), RED);
                    p.line((0.85, 0.12), (0.6, 0.38), RED);
                }
                "groupedit" => p.line((0.2, 0.85), (0.45, 0.6), YEL),
                "pickstyle" => p.dot((0.2, 0.8), YEL),
                _ => {}
            }
        }
        "layiso" | "layuniso" | "laymrg" | "laydel" => {
            for (i, c) in [DIM, BLUE, DIM].iter().enumerate() {
                let y = 0.3 + i as f32 * 0.2;
                let c = if name == "layuniso" { BLUE } else { *c };
                p.poly(&[(0.45, y - 0.13), (0.8, y), (0.45, y + 0.13), (0.1, y)], true, c);
            }
            match name {
                "laymrg" => p.text((0.82, 0.2), "+", 0.4, GRN),
                "laydel" => {
                    p.line((0.68, 0.06), (0.94, 0.32), RED);
                    p.line((0.94, 0.06), (0.68, 0.32), RED);
                }
                _ => {}
            }
        }
        "area" => {
            p.fill_rect((0.15, 0.25), (0.85, 0.8), Color32::from_rgba_unmultiplied(86, 180, 255, 70));
            p.poly(&[(0.15, 0.25), (0.85, 0.25), (0.85, 0.8), (0.15, 0.8)], true, FG);
            p.text((0.5, 0.53), "m²", 0.32, YEL);
        }
        "qselect" | "selectsimilar" => {
            p.poly(&[(0.1, 0.1), (0.55, 0.1), (0.55, 0.55), (0.1, 0.55)], true, BLUE);
            p.poly(&[(0.45, 0.45), (0.9, 0.45), (0.9, 0.9), (0.45, 0.9)], true, if name == "qselect" { DIM } else { BLUE });
            p.text((0.72, 0.25), if name == "qselect" { "?" } else { "=" }, 0.38, YEL);
        }
        "ucs" | "ucs_world" | "ucs_z" | "ucs_object" | "ucs_prev" | "ucs_icon" => {
            // The two axes of a UCS, red X and green Y; then what the option does.
            // Turned for Z and Object: X along (0.8, -0.45), Y across it.
            let (o, x, y) = match name {
                "ucs_z" => ((0.2, 0.75), (0.6, 0.52), (0.02, 0.43)),
                "ucs_object" => ((0.25, 0.8), (0.62, 0.55), (0.0, 0.43)),
                _ => ((0.2, 0.8), (0.65, 0.8), (0.2, 0.35)),
            };
            p.line(o, x, RED);
            p.line(o, y, GRN);
            match name {
                "ucs_world" => p.text((0.68, 0.32), "W", 0.42, FG),
                "ucs_z" => p.arc((0.2, 0.75), 0.3, -0.1, -1.2, YEL),
                "ucs_object" => p.line((0.15, 0.95), (0.9, 0.38), BLUE),
                "ucs_prev" => {
                    p.arc((0.66, 0.36), 0.22, 0.6, 5.2, YEL);
                    p.poly(&[(0.75, 0.12), (0.88, 0.2), (0.74, 0.28)], true, YEL);
                }
                "ucs_icon" => p.poly(&[(0.6, 0.15), (0.9, 0.15), (0.9, 0.45), (0.6, 0.45)], true, BLUE),
                _ => p.dot(o, YEL),
            }
        }
        "script" => {
            // A page of command lines with a play arrow.
            p.poly(&[(0.12, 0.08), (0.62, 0.08), (0.78, 0.24), (0.78, 0.92), (0.12, 0.92)], true, FG);
            for y in [0.3, 0.45, 0.6] {
                p.line((0.22, y), (0.55, y), DIM);
            }
            p.poly(&[(0.55, 0.62), (0.95, 0.8), (0.55, 0.98)], true, GRN);
        }
        "calc" => {
            p.poly(&[(0.2, 0.08), (0.8, 0.08), (0.8, 0.92), (0.2, 0.92)], true, FG);
            p.fill_rect((0.28, 0.16), (0.72, 0.34), BLUE);
            for (x, y) in [(0.33, 0.48), (0.5, 0.48), (0.67, 0.48), (0.33, 0.64), (0.5, 0.64), (0.67, 0.64), (0.33, 0.8), (0.5, 0.8), (0.67, 0.8)] {
                p.dot((x, y), DIM);
            }
        }
        "xattach" | "xref" => {
            p.poly(&[(0.12, 0.08), (0.62, 0.08), (0.78, 0.24), (0.78, 0.92), (0.12, 0.92)], true, FG);
            p.circle((0.45, 0.55), 0.17, BLUE);
            if name == "xattach" {
                p.text((0.82, 0.22), "+", 0.4, GRN);
            } else {
                p.line((0.3, 0.55), (0.6, 0.55), BLUE);
            }
        }
        "imageattach" => {
            // A picture: a frame with a hill and a sun, and a plus.
            p.poly(&[(0.08, 0.18), (0.8, 0.18), (0.8, 0.82), (0.08, 0.82)], true, FG);
            p.poly(&[(0.12, 0.78), (0.35, 0.48), (0.52, 0.66), (0.62, 0.56), (0.76, 0.78)], false, GRN);
            p.circle((0.6, 0.36), 0.08, YEL);
            p.text((0.85, 0.2), "+", 0.4, GRN);
        }
        "refclose" => {
            p.poly(&[(0.12, 0.2), (0.7, 0.2), (0.7, 0.85), (0.12, 0.85)], true, FG);
            p.poly(&[(0.6, 0.55), (0.92, 0.55), (0.92, 0.9), (0.6, 0.9)], true, GRN);
            p.poly(&[(0.66, 0.73), (0.74, 0.82), (0.88, 0.62)], false, GRN);
        }
        "find" => {
            p.text((0.3, 0.3), "A", 0.42, FG);
            p.circle((0.6, 0.6), 0.2, BLUE);
            p.line((0.75, 0.75), (0.95, 0.95), BLUE);
        }
        "field" => {
            // A field: a text on the grey of the fields.
            p.fill_rect((0.1, 0.28), (0.9, 0.72), DIM);
            p.text((0.5, 0.5), "#", 0.5, BLUE);
        }
        "scaletext" | "textedit" => {
            p.text((0.32, 0.55), "A", if name == "scaletext" { 0.4 } else { 0.6 }, FG);
            if name == "scaletext" {
                p.text((0.72, 0.5), "A", 0.7, FG);
            } else {
                p.line((0.62, 0.85), (0.92, 0.25), YEL);
            }
        }
        "dim_ord" => {
            p.line((0.15, 0.85), (0.15, 0.15), DIM);
            p.line((0.15, 0.85), (0.85, 0.85), DIM);
            for x in [0.35, 0.55, 0.75] {
                p.line((x, 0.85), (x, 0.3), FG);
            }
            p.text((0.55, 0.16), "x", 0.3, BLUE);
        }
        "qdim" => {
            p.line((0.1, 0.3), (0.9, 0.3), BLUE);
            for x in [0.1, 0.37, 0.63, 0.9] {
                p.line((x, 0.2), (x, 0.9), FG);
            }
            p.text((0.5, 0.65), "⚡", 0.34, YEL);
        }
        "dimspace" | "dimedit" | "dimtedit" => {
            p.line((0.1, 0.3), (0.9, 0.3), BLUE);
            p.line((0.1, 0.65), (0.9, 0.65), BLUE);
            p.line((0.1, 0.15), (0.1, 0.85), FG);
            p.line((0.9, 0.15), (0.9, 0.85), FG);
            match name {
                "dimspace" => p.poly(&[(0.5, 0.36), (0.5, 0.6)], false, YEL),
                "dimedit" => p.line((0.3, 0.9), (0.6, 0.45), YEL),
                _ => p.text((0.5, 0.48), "T", 0.3, YEL),
            }
        }
        "dimbreak" => {
            // A dimension line cut where a line crosses it.
            p.line((0.1, 0.25), (0.1, 0.75), FG);
            p.line((0.9, 0.25), (0.9, 0.75), FG);
            p.line((0.1, 0.5), (0.4, 0.5), BLUE);
            p.line((0.6, 0.5), (0.9, 0.5), BLUE);
            p.line((0.5, 0.12), (0.5, 0.88), YEL);
        }
        "dimreassoc" | "dimdisassoc" => {
            p.line((0.1, 0.3), (0.9, 0.3), BLUE);
            p.line((0.1, 0.2), (0.1, 0.75), FG);
            p.line((0.9, 0.2), (0.9, 0.75), FG);
            p.circle((0.1, 0.8), 0.07, if name == "dimreassoc" { GRN } else { RED });
            p.circle((0.9, 0.8), 0.07, if name == "dimreassoc" { GRN } else { RED });
        }
        "centermark" | "centerline" => {
            if name == "centermark" {
                p.circle((0.5, 0.5), 0.32, FG);
                p.line((0.5, 0.05), (0.5, 0.95), BLUE);
                p.line((0.05, 0.5), (0.95, 0.5), BLUE);
            } else {
                p.line((0.1, 0.2), (0.9, 0.2), FG);
                p.line((0.1, 0.8), (0.9, 0.8), FG);
                p.dashed((0.05, 0.5), (0.95, 0.5), BLUE);
            }
        }
        "vpclip" | "vplayer" => {
            p.poly(&[(0.1, 0.1), (0.9, 0.1), (0.9, 0.9), (0.1, 0.9)], true, FG);
            if name == "vpclip" {
                p.poly(&[(0.25, 0.25), (0.75, 0.3), (0.7, 0.75), (0.3, 0.7)], true, BLUE);
            } else {
                p.poly(&[(0.5, 0.3), (0.8, 0.45), (0.5, 0.6), (0.2, 0.45)], true, BLUE);
                p.poly(&[(0.5, 0.5), (0.8, 0.65), (0.5, 0.8), (0.2, 0.65)], true, DIM);
            }
        }
        "gradient" => {
            for k in 0..8 {
                let x = 0.12 + k as f32 * 0.1;
                let c = Color32::from_rgb((30.0 + 220.0 * k as f32 / 7.0) as u8, (60.0 + 180.0 * k as f32 / 7.0) as u8, (230.0 - 200.0 * k as f32 / 7.0) as u8);
                p.fill_rect((x, 0.15), (x + 0.1, 0.85), c);
            }
            p.poly(&[(0.12, 0.15), (0.92, 0.15), (0.92, 0.85), (0.12, 0.85)], true, FG);
        }
        "radius" => {
            p.circle((0.5, 0.5), 0.38, FG);
            p.line((0.5, 0.5), (0.77, 0.23), BLUE);
            p.dot((0.5, 0.5), YEL);
        }
        "angle" => {
            p.line((0.12, 0.85), (0.9, 0.85), FG);
            p.line((0.12, 0.85), (0.7, 0.15), FG);
            p.arc((0.12, 0.85), 0.45, 0.0, 0.88, BLUE);
        }
        "selectall" => {
            p.dashed((0.08, 0.08), (0.92, 0.08), BLUE);
            p.dashed((0.92, 0.08), (0.92, 0.92), BLUE);
            p.dashed((0.92, 0.92), (0.08, 0.92), BLUE);
            p.dashed((0.08, 0.92), (0.08, 0.08), BLUE);
            p.circle((0.35, 0.4), 0.13, FG);
            p.line((0.25, 0.75), (0.75, 0.6), FG);
            p.poly(&[(0.55, 0.22), (0.8, 0.22), (0.8, 0.45)], false, FG);
        }
        "units" => {
            p.line((0.1, 0.7), (0.9, 0.7), FG);
            for (i, x) in [0.1, 0.3, 0.5, 0.7, 0.9].into_iter().enumerate() {
                p.line((x, 0.7), (x, if i % 2 == 0 { 0.45 } else { 0.57 }), FG);
            }
            p.text((0.5, 0.25), "mm", 0.3, BLUE);
        }
        "ptype" => {
            for (i, (x, y)) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)].into_iter().enumerate() {
                p.line((x - 0.12, y), (x + 0.12, y), FG);
                p.line((x, y - 0.12), (x, y + 0.12), FG);
                if i == 1 || i == 2 {
                    p.circle((x, y), 0.12, BLUE);
                }
            }
        }
        "rename" => {
            p.poly(&[(0.08, 0.3), (0.92, 0.3), (0.92, 0.7), (0.08, 0.7)], true, FG);
            p.text((0.35, 0.5), "ab", 0.3, BLUE);
            p.line((0.72, 0.2), (0.72, 0.8), YEL);
        }
        "mspace" | "pspace" => {
            p.poly(&[(0.1, 0.15), (0.9, 0.15), (0.9, 0.85), (0.1, 0.85)], true, FG);
            p.text((0.5, 0.5), if name == "mspace" { "M" } else { "P" }, 0.4, BLUE);
        }
        "copy" => {
            p.poly(&[(0.1, 0.35), (0.55, 0.35), (0.55, 0.9), (0.1, 0.9)], true, DIM);
            p.poly(&[(0.4, 0.1), (0.9, 0.1), (0.9, 0.65), (0.4, 0.65)], true, FG);
        }
        "rotate" => {
            p.arc((0.5, 0.5), 0.33, 0.3, PI * 1.75, FG);
            p.poly(&[(0.72, 0.18), (0.8, 0.38), (0.6, 0.38)], true, BLUE);
            p.dot((0.5, 0.5), YEL);
        }
        "scale" => {
            p.poly(&[(0.1, 0.55), (0.45, 0.55), (0.45, 0.9), (0.1, 0.9)], true, DIM);
            p.poly(&[(0.1, 0.1), (0.9, 0.1), (0.9, 0.9), (0.1, 0.9)], true, FG);
            p.line((0.45, 0.55), (0.8, 0.2), BLUE);
        }
        "mirror" => {
            p.dashed((0.5, 0.05), (0.5, 0.95), BLUE);
            p.poly(&[(0.4, 0.2), (0.4, 0.8), (0.1, 0.8)], true, FG);
            p.poly(&[(0.6, 0.2), (0.6, 0.8), (0.9, 0.8)], true, DIM);
        }
        "offset" => {
            p.arc((0.5, 0.95), 0.6, 0.4, PI - 0.4, FG);
            p.arc((0.5, 0.95), 0.38, 0.4, PI - 0.4, BLUE);
        }
        "trim" => {
            p.line((0.1, 0.3), (0.9, 0.3), FG);
            p.line((0.1, 0.7), (0.9, 0.7), FG);
            p.line((0.5, 0.3), (0.5, 0.7), FG);
            p.dashed((0.5, 0.05), (0.5, 0.3), RED);
            p.line((0.4, 0.1), (0.6, 0.2), RED);
            p.line((0.4, 0.2), (0.6, 0.1), RED);
        }
        "extend" => {
            p.line((0.85, 0.1), (0.85, 0.9), FG);
            p.line((0.1, 0.5), (0.5, 0.5), FG);
            p.dashed((0.5, 0.5), (0.85, 0.5), BLUE);
            p.poly(&[(0.65, 0.4), (0.78, 0.5), (0.65, 0.6)], false, BLUE);
        }
        "fillet" => {
            p.line((0.15, 0.9), (0.15, 0.45), FG);
            p.arc((0.45, 0.45), 0.3, PI / 2.0, PI, BLUE);
            p.line((0.45, 0.15), (0.9, 0.15), FG);
        }
        "explode" => {
            p.poly(&[(0.3, 0.3), (0.7, 0.3), (0.7, 0.7), (0.3, 0.7)], true, FG);
            for (a, b) in [((0.2, 0.2), (0.05, 0.05)), ((0.8, 0.2), (0.95, 0.05)), ((0.2, 0.8), (0.05, 0.95)), ((0.8, 0.8), (0.95, 0.95))] {
                p.line(a, b, YEL);
            }
        }
        "erase" => {
            p.poly(&[(0.2, 0.7), (0.55, 0.2), (0.85, 0.42), (0.5, 0.92)], true, FG);
            p.fill_rect((0.25, 0.62), (0.45, 0.8), RED);
            p.line((0.1, 0.95), (0.9, 0.95), DIM);
        }
        "zoom_ext" | "zoom_win" | "zoom_prev" => {
            p.circle((0.42, 0.42), 0.28, FG);
            p.line((0.62, 0.62), (0.9, 0.9), FG);
            match name {
                "zoom_ext" => {
                    p.line((0.3, 0.42), (0.54, 0.42), BLUE);
                    p.line((0.42, 0.3), (0.42, 0.54), BLUE);
                }
                "zoom_win" => p.poly(&[(0.3, 0.32), (0.54, 0.32), (0.54, 0.52), (0.3, 0.52)], true, BLUE),
                _ => p.poly(&[(0.5, 0.3), (0.32, 0.42), (0.5, 0.54)], false, BLUE),
            }
        }
        "dist" => {
            p.line((0.1, 0.6), (0.9, 0.6), FG);
            p.line((0.1, 0.4), (0.1, 0.8), FG);
            p.line((0.9, 0.4), (0.9, 0.8), FG);
            p.text((0.5, 0.3), "↔", 0.5, BLUE);
        }
        "id" => {
            p.line((0.5, 0.2), (0.5, 0.8), FG);
            p.line((0.2, 0.5), (0.8, 0.5), FG);
            p.text((0.78, 0.22), "xy", 0.3, BLUE);
        }
        "list" => {
            p.poly(&[(0.2, 0.1), (0.8, 0.1), (0.8, 0.9), (0.2, 0.9)], true, FG);
            for y in [0.3, 0.45, 0.6, 0.75] {
                p.line((0.3, y), (0.7, y), DIM);
            }
        }
        "layers" => {
            for (i, c) in [GRN, BLUE, YEL].iter().enumerate() {
                let y = 0.3 + i as f32 * 0.2;
                p.poly(&[(0.5, y - 0.15), (0.9, y), (0.5, y + 0.15), (0.1, y)], true, *c);
            }
        }
        "properties" => {
            p.poly(&[(0.15, 0.1), (0.85, 0.1), (0.85, 0.9), (0.15, 0.9)], true, FG);
            p.fill_rect((0.25, 0.22), (0.4, 0.34), RED);
            p.line((0.48, 0.28), (0.75, 0.28), DIM);
            p.fill_rect((0.25, 0.46), (0.4, 0.58), GRN);
            p.line((0.48, 0.52), (0.75, 0.52), DIM);
            p.line((0.25, 0.75), (0.75, 0.75), DIM);
        }
        "new" => {
            p.poly(&[(0.2, 0.08), (0.62, 0.08), (0.82, 0.28), (0.82, 0.92), (0.2, 0.92)], true, FG);
            p.poly(&[(0.62, 0.08), (0.62, 0.28), (0.82, 0.28)], false, FG);
        }
        "open" => {
            p.poly(&[(0.08, 0.25), (0.35, 0.25), (0.42, 0.35), (0.85, 0.35), (0.85, 0.85), (0.08, 0.85)], true, YEL);
            p.poly(&[(0.08, 0.85), (0.22, 0.5), (0.95, 0.5), (0.85, 0.85)], false, YEL);
        }
        "save" | "saveas" => {
            p.poly(&[(0.12, 0.1), (0.75, 0.1), (0.9, 0.25), (0.9, 0.9), (0.12, 0.9)], true, BLUE);
            p.fill_rect((0.28, 0.1), (0.68, 0.35), BLUE);
            p.poly(&[(0.28, 0.55), (0.74, 0.55), (0.74, 0.9), (0.28, 0.9)], true, FG);
            if name == "saveas" {
                p.line((0.55, 0.95), (0.95, 0.55), YEL);
            }
        }
        "undo" | "redo" => {
            let (c, a0, a1, tip) = if name == "undo" {
                ((0.55, 0.6), 0.0, PI * 0.95, [(0.05, 0.5), (0.18, 0.72), (0.32, 0.52)])
            } else {
                ((0.45, 0.6), PI * 0.05, PI, [(0.95, 0.5), (0.82, 0.72), (0.68, 0.52)])
            };
            p.arc(c, 0.35, a0, a1, FG);
            p.poly(&tip, false, FG);
        }
        "plot" => {
            p.poly(&[(0.1, 0.4), (0.9, 0.4), (0.9, 0.75), (0.1, 0.75)], true, FG);
            p.poly(&[(0.25, 0.4), (0.25, 0.1), (0.75, 0.1), (0.75, 0.4)], false, DIM);
            p.poly(&[(0.25, 0.75), (0.25, 0.95), (0.75, 0.95), (0.75, 0.75)], false, FG);
        }
        "matchprop" => {
            p.poly(&[(0.2, 0.5), (0.5, 0.2), (0.6, 0.3), (0.3, 0.6)], true, YEL);
            p.line((0.3, 0.6), (0.15, 0.9), FG);
        }
        // Layer states
        "bulb_on" | "bulb_off" => {
            let c = if name == "bulb_on" { YEL } else { DIM };
            p.circle((0.5, 0.4), 0.25, c);
            p.line((0.4, 0.75), (0.6, 0.75), c);
            p.line((0.42, 0.88), (0.58, 0.88), c);
        }
        "sun" => {
            p.circle((0.5, 0.5), 0.18, YEL);
            for i in 0..8 {
                let a = i as f32 * TAU / 8.0;
                p.line((0.5 + 0.28 * a.cos(), 0.5 + 0.28 * a.sin()), (0.5 + 0.42 * a.cos(), 0.5 + 0.42 * a.sin()), YEL);
            }
        }
        "snow" => {
            for i in 0..3 {
                let a = i as f32 * PI / 3.0;
                p.line((0.5 - 0.4 * a.cos(), 0.5 - 0.4 * a.sin()), (0.5 + 0.4 * a.cos(), 0.5 + 0.4 * a.sin()), BLUE);
            }
        }
        "lock_open" | "lock" => {
            let c = if name == "lock" { YEL } else { DIM };
            p.poly(&[(0.2, 0.45), (0.8, 0.45), (0.8, 0.9), (0.2, 0.9)], true, c);
            if name == "lock" {
                p.arc((0.5, 0.45), 0.2, 0.0, PI, c);
            } else {
                p.arc((0.62, 0.35), 0.18, 0.0, PI, c);
            }
        }
        "app" => paint_app_icon(painter, rect),
        "hatch" => {
            p.poly(&[(0.12, 0.12), (0.88, 0.12), (0.88, 0.88), (0.12, 0.88)], true, FG);
            for k in 1..4 {
                let t = k as f32 * 0.19;
                p.line((0.12, 0.12 + t), (0.12 + t, 0.12), BLUE);
                p.line((0.12 + t, 0.88), (0.88, 0.12 + t), BLUE);
            }
            p.line((0.12, 0.88), (0.88, 0.12), BLUE);
        }
        "chamfer" => {
            p.line((0.15, 0.9), (0.15, 0.4), FG);
            p.line((0.15, 0.4), (0.45, 0.15), BLUE);
            p.line((0.45, 0.15), (0.9, 0.15), FG);
        }
        "break" => {
            p.line((0.1, 0.5), (0.4, 0.5), FG);
            p.line((0.6, 0.5), (0.9, 0.5), FG);
            p.line((0.35, 0.65), (0.45, 0.35), RED);
            p.line((0.55, 0.65), (0.65, 0.35), RED);
        }
        "array" => {
            for i in 0..3 {
                for j in 0..3 {
                    let (x, y) = (0.12 + i as f32 * 0.28, 0.12 + j as f32 * 0.28);
                    p.poly(&[(x, y), (x + 0.2, y), (x + 0.2, y + 0.2), (x, y + 0.2)], true, if i + j == 0 { BLUE } else { FG });
                }
            }
        }
        "arraypolar" => {
            p.circle((0.5, 0.5), 0.33, DIM);
            for i in 0..6 {
                let a = i as f32 * TAU / 6.0;
                p.circle((0.5 + 0.33 * a.cos(), 0.5 - 0.33 * a.sin()), 0.08, if i == 0 { BLUE } else { FG });
            }
            p.dot((0.5, 0.5), YEL);
        }
        "stretch" => {
            p.poly(&[(0.1, 0.35), (0.6, 0.35), (0.6, 0.85), (0.1, 0.85)], true, DIM);
            p.poly(&[(0.1, 0.35), (0.85, 0.35), (0.85, 0.85), (0.1, 0.85)], false, FG);
            p.dashed((0.45, 0.2), (0.95, 0.2), GRN);
            p.dashed((0.45, 0.2), (0.45, 0.95), GRN);
            p.poly(&[(0.72, 0.5), (0.85, 0.6), (0.72, 0.7)], false, BLUE);
        }
        "circle_cd" => {
            p.circle((0.5, 0.5), 0.36, FG);
            p.line((0.14, 0.5), (0.86, 0.5), BLUE);
            p.dot((0.5, 0.5), YEL);
        }
        "circle_2p" => {
            p.circle((0.5, 0.5), 0.36, FG);
            p.dot((0.14, 0.5), YEL);
            p.dot((0.86, 0.5), YEL);
        }
        "circle_3p" => {
            p.circle((0.5, 0.5), 0.36, FG);
            p.dot((0.14, 0.5), YEL);
            p.dot((0.5, 0.14), YEL);
            p.dot((0.81, 0.69), YEL);
        }
        "arc_cse" => {
            p.arc((0.4, 0.65), 0.42, 0.0, PI * 0.75, FG);
            p.dashed((0.4, 0.65), (0.82, 0.65), BLUE);
            p.dot((0.4, 0.65), YEL);
            p.dot((0.82, 0.65), YEL);
        }
        "rect_center" => {
            p.poly(&[(0.12, 0.25), (0.88, 0.25), (0.88, 0.75), (0.12, 0.75)], true, FG);
            p.dashed((0.5, 0.5), (0.88, 0.25), BLUE);
            p.dot((0.5, 0.5), YEL);
        }
        "rect_dims" => {
            p.poly(&[(0.12, 0.32), (0.88, 0.32), (0.88, 0.78), (0.12, 0.78)], true, FG);
            p.line((0.12, 0.15), (0.88, 0.15), BLUE);
            p.line((0.12, 0.1), (0.12, 0.2), BLUE);
            p.line((0.88, 0.1), (0.88, 0.2), BLUE);
        }
        "ellipse_c" => {
            let pts: Vec<(f32, f32)> = (0..=32).map(|i| {
                let a = i as f32 * TAU / 32.0;
                (0.5 + 0.4 * a.cos(), 0.5 - 0.24 * a.sin())
            }).collect();
            p.poly(&pts, false, FG);
            p.line((0.5, 0.5), (0.9, 0.5), BLUE);
            p.dot((0.5, 0.5), YEL);
        }
        "layoff" | "layfrz" | "laylck" | "layulk" | "layon" | "laythw" | "laymcur" => {
            for (i, c) in [GRN, BLUE].iter().enumerate() {
                let y = 0.3 + i as f32 * 0.22;
                p.poly(&[(0.4, y - 0.14), (0.75, y), (0.4, y + 0.14), (0.05, y)], true, *c);
            }
            let badge = Rect::from_min_size(p.at(0.5, 0.5), vec2(p.s() * 0.5, p.s() * 0.5));
            let sub = match name {
                "layoff" => "bulb_off",
                "layon" => "bulb_on",
                "layfrz" => "snow",
                "laythw" => "sun",
                "laylck" => "lock",
                "layulk" => "lock_open",
                _ => "check",
            };
            paint(painter, badge, sub, dark);
        }
        "gear" => {
            // Cog wheel: 8 teeth around a ring with a central hole.
            let c = p.at(0.5, 0.5);
            let s = p.s();
            let teeth = 8;
            let mut pts = Vec::with_capacity(teeth * 4 + 1);
            for i in 0..teeth {
                let a0 = i as f32 * TAU / teeth as f32;
                let w = TAU / teeth as f32;
                for (da, r) in [(0.0, 0.33), (w * 0.12, 0.46), (w * 0.38, 0.46), (w * 0.5, 0.33)] {
                    let a = a0 + da;
                    pts.push(pos2(c.x + a.cos() * r * s, c.y - a.sin() * r * s));
                }
            }
            pts.push(pts[0]);
            painter.add(Shape::line(pts, Stroke::new(p.w(), FG)));
            p.circle((0.5, 0.5), 0.13, FG);
        }
        "dim_lin" | "dim_cont" | "dim_base" => {
            p.line((0.15, 0.85), (0.15, 0.3), DIM);
            p.line((0.85, 0.85), (0.85, 0.3), DIM);
            p.line((0.15, 0.4), (0.85, 0.4), FG);
            p.poly(&[(0.27, 0.33), (0.15, 0.4), (0.27, 0.47)], true, FG);
            p.poly(&[(0.73, 0.33), (0.85, 0.4), (0.73, 0.47)], true, FG);
            p.text((0.5, 0.2), "12", 0.28, BLUE);
            if name == "dim_cont" {
                p.line((0.5, 0.85), (0.5, 0.3), YEL);
            }
            if name == "dim_base" {
                p.line((0.15, 0.62), (0.6, 0.62), YEL);
            }
        }
        "dim_ali" => {
            p.line((0.12, 0.88), (0.12, 0.62), DIM);
            p.line((0.6, 0.4), (0.82, 0.62), DIM);
            p.line((0.2, 0.55), (0.62, 0.15), FG);
            p.text((0.62, 0.62), "12", 0.26, BLUE);
        }
        "dim_ang" => {
            p.line((0.12, 0.88), (0.9, 0.88), DIM);
            p.line((0.12, 0.88), (0.65, 0.2), DIM);
            p.arc((0.12, 0.88), 0.55, 0.0, 0.9, FG);
            p.text((0.68, 0.55), "°", 0.4, BLUE);
        }
        "dim_jog" => {
            p.arc((0.05, 0.95), 0.8, 0.12, 1.45, DIM);
            p.poly(&[(0.3, 0.85), (0.42, 0.55), (0.32, 0.5), (0.62, 0.3)], false, FG);
            p.poly(&[(0.62, 0.3), (0.5, 0.33), (0.56, 0.41)], true, FG);
            p.text((0.82, 0.18), "R", 0.3, BLUE);
        }
        "dim_arc" => {
            p.arc((0.5, 0.98), 0.4, 0.5, PI - 0.5, DIM);
            p.arc((0.5, 0.98), 0.62, 0.55, PI - 0.55, FG);
            for a in [0.5f32, PI - 0.5] {
                p.line((0.5 + 0.44 * a.cos(), 0.98 - 0.44 * a.sin()), (0.5 + 0.68 * a.cos(), 0.98 - 0.68 * a.sin()), FG);
            }
            p.arc((0.5, 0.24), 0.13, 0.0, PI, BLUE);
        }
        "dim_rad" | "dim_dia" => {
            p.circle((0.45, 0.55), 0.33, DIM);
            if name == "dim_rad" {
                p.line((0.45, 0.55), (0.75, 0.3), FG);
                p.text((0.82, 0.18), "R", 0.3, BLUE);
            } else {
                p.line((0.2, 0.75), (0.7, 0.35), FG);
                p.text((0.82, 0.18), "Ø", 0.3, BLUE);
            }
        }
        "dimstyle" => {
            p.poly(&[(0.1, 0.15), (0.9, 0.15), (0.9, 0.85), (0.1, 0.85)], true, DIM);
            p.line((0.2, 0.45), (0.8, 0.45), FG);
            p.poly(&[(0.3, 0.4), (0.2, 0.45), (0.3, 0.5)], true, FG);
            p.poly(&[(0.7, 0.4), (0.8, 0.45), (0.7, 0.5)], true, FG);
            p.line((0.25, 0.68), (0.75, 0.68), BLUE);
        }
        "block_insert" | "block_create" | "block_write" => {
            p.poly(&[(0.15, 0.35), (0.6, 0.35), (0.6, 0.85), (0.15, 0.85)], true, FG);
            p.circle((0.375, 0.6), 0.12, FG);
            match name {
                "block_insert" => {
                    p.line((0.55, 0.15), (0.9, 0.15), BLUE);
                    p.poly(&[(0.75, 0.05), (0.9, 0.15), (0.75, 0.25)], false, BLUE);
                    p.dot((0.15, 0.85), YEL);
                }
                "block_create" => {
                    p.text((0.8, 0.22), "+", 0.5, GRN);
                }
                _ => {
                    p.poly(&[(0.65, 0.05), (0.92, 0.05), (0.92, 0.35), (0.65, 0.35)], true, BLUE);
                    p.line((0.7, 0.15), (0.87, 0.15), BLUE);
                }
            }
        }
        "purge" => {
            p.poly(&[(0.25, 0.3), (0.75, 0.3), (0.7, 0.9), (0.3, 0.9)], true, FG);
            p.line((0.15, 0.25), (0.85, 0.25), FG);
            p.line((0.4, 0.15), (0.6, 0.15), FG);
            p.line((0.42, 0.42), (0.42, 0.8), DIM);
            p.line((0.58, 0.42), (0.58, 0.8), DIM);
        }
        "attedit" => {
            p.poly(&[(0.1, 0.2), (0.9, 0.2), (0.9, 0.8), (0.1, 0.8)], true, FG);
            p.text((0.3, 0.5), "A", 0.4, BLUE);
            p.line((0.5, 0.4), (0.82, 0.4), DIM);
            p.line((0.5, 0.6), (0.82, 0.6), DIM);
        }
        "block_edit" => {
            // Block (square with a circle) and a pencil.
            p.poly(&[(0.08, 0.35), (0.62, 0.35), (0.62, 0.9), (0.08, 0.9)], true, FG);
            p.arc((0.35, 0.62), 0.15, 0.0, std::f32::consts::TAU, BLUE);
            p.line((0.55, 0.45), (0.9, 0.1), YEL);
            p.line((0.6, 0.5), (0.95, 0.15), YEL);
            p.line((0.55, 0.45), (0.6, 0.5), YEL);
        }
        "attdef" => {
            // Tag in a dashed frame with a "+" (new attribute definition).
            p.dashed((0.08, 0.3), (0.72, 0.3), FG);
            p.dashed((0.72, 0.3), (0.72, 0.75), FG);
            p.dashed((0.72, 0.75), (0.08, 0.75), FG);
            p.dashed((0.08, 0.75), (0.08, 0.3), FG);
            p.text((0.4, 0.52), "TAG", 0.22, BLUE);
            p.line((0.84, 0.12), (0.84, 0.36), YEL);
            p.line((0.72, 0.24), (0.96, 0.24), YEL);
        }
        "join" => {
            p.line((0.1, 0.7), (0.45, 0.7), FG);
            p.line((0.55, 0.7), (0.9, 0.3), FG);
            p.dot((0.5, 0.7), YEL);
            p.arc((0.5, 0.55), 0.18, 0.3, PI - 0.3, BLUE);
        }
        "lengthen" => {
            p.line((0.1, 0.55), (0.6, 0.55), FG);
            p.dashed((0.6, 0.55), (0.92, 0.55), BLUE);
            p.poly(&[(0.78, 0.42), (0.92, 0.55), (0.78, 0.68)], false, BLUE);
        }
        "align" => {
            p.poly(&[(0.1, 0.6), (0.4, 0.6), (0.4, 0.9), (0.1, 0.9)], true, DIM);
            p.poly(&[(0.55, 0.15), (0.85, 0.3), (0.7, 0.58), (0.4, 0.43)], true, FG);
            p.dashed((0.4, 0.6), (0.4, 0.43), BLUE);
        }
        "arraypath" => {
            p.arc((0.5, 1.0), 0.6, 0.6, PI - 0.6, DIM);
            for (x, y) in [(0.2, 0.55), (0.5, 0.42), (0.8, 0.55)] {
                p.poly(&[(x - 0.08, y - 0.08), (x + 0.08, y - 0.08), (x + 0.08, y + 0.08), (x - 0.08, y + 0.08)], true, FG);
            }
        }
        "check" => {
            p.poly(&[(0.15, 0.55), (0.4, 0.8), (0.85, 0.2)], false, GRN);
        }
        // Status bar
        "st_grid" => {
            for i in 0..4 {
                let t = 0.14 + i as f32 * 0.24;
                p.line((t, 0.1), (t, 0.9), FG);
                p.line((0.1, t), (0.9, t), FG);
            }
        }
        "st_snap" => {
            for i in 0..4 {
                for j in 0..4 {
                    p.dot((0.14 + i as f32 * 0.24, 0.14 + j as f32 * 0.24), FG);
                }
            }
            p.poly(&[(0.38, 0.38), (0.62, 0.62)], false, BLUE);
        }
        "st_ortho" => {
            p.poly(&[(0.15, 0.1), (0.15, 0.85), (0.9, 0.85)], false, FG);
            p.poly(&[(0.15, 0.65), (0.35, 0.65), (0.35, 0.85)], false, BLUE);
        }
        "st_polar" => {
            p.line((0.15, 0.85), (0.9, 0.85), FG);
            p.line((0.15, 0.85), (0.75, 0.25), FG);
            p.dashed((0.15, 0.85), (0.4, 0.1), BLUE);
            p.arc((0.15, 0.85), 0.35, 0.0, PI / 4.0, BLUE);
        }
        "st_osnap" => {
            p.poly(&[(0.25, 0.25), (0.75, 0.25), (0.75, 0.75), (0.25, 0.75)], true, YEL);
            p.line((0.5, 0.05), (0.5, 0.95), FG);
            p.line((0.05, 0.5), (0.95, 0.5), FG);
        }
        "st_otrack" => {
            p.dashed((0.05, 0.6), (0.95, 0.6), GRN);
            p.dashed((0.4, 0.05), (0.4, 0.95), GRN);
            p.poly(&[(0.3, 0.5), (0.5, 0.5), (0.5, 0.7), (0.3, 0.7)], true, YEL);
        }
        "st_lwt" => {
            p.p.line_segment([p.at(0.1, 0.25), p.at(0.9, 0.25)], Stroke::new(p.w() * 0.7, FG));
            p.p.line_segment([p.at(0.1, 0.5), p.at(0.9, 0.5)], Stroke::new(p.w() * 1.5, FG));
            p.p.line_segment([p.at(0.1, 0.78), p.at(0.9, 0.78)], Stroke::new(p.w() * 2.6, FG));
        }
        "st_dyn" => {
            p.line((0.3, 0.1), (0.3, 0.6), FG);
            p.line((0.05, 0.35), (0.55, 0.35), FG);
            p.poly(&[(0.45, 0.55), (0.95, 0.55), (0.95, 0.85), (0.45, 0.85)], true, BLUE);
        }
        "st_clean" => {
            p.poly(&[(0.1, 0.15), (0.9, 0.15), (0.9, 0.85), (0.1, 0.85)], true, FG);
            p.poly(&[(0.2, 0.42), (0.2, 0.28), (0.34, 0.28)], false, BLUE);
            p.poly(&[(0.66, 0.72), (0.8, 0.72), (0.8, 0.58)], false, BLUE);
        }
        // Menus
        "repeat" => {
            p.arc((0.5, 0.5), 0.32, 0.4, PI * 1.9, FG);
            p.poly(&[(0.72, 0.15), (0.8, 0.36), (0.58, 0.34)], true, GRN);
        }
        "enter" => {
            p.poly(&[(0.85, 0.15), (0.85, 0.6), (0.2, 0.6)], false, FG);
            p.poly(&[(0.38, 0.42), (0.2, 0.6), (0.38, 0.78)], false, FG);
        }
        "cancel" => {
            p.circle((0.5, 0.5), 0.36, RED);
            p.line((0.3, 0.3), (0.7, 0.7), RED);
        }
        "pan" => {
            p.poly(&[(0.3, 0.9), (0.2, 0.5), (0.3, 0.45), (0.38, 0.6), (0.38, 0.15), (0.48, 0.15), (0.48, 0.45), (0.58, 0.12), (0.68, 0.45), (0.78, 0.25), (0.85, 0.5), (0.7, 0.9)], true, FG);
        }
        "zoom" => {
            p.circle((0.42, 0.42), 0.28, FG);
            p.line((0.62, 0.62), (0.9, 0.9), FG);
        }
        "deselect" => {
            p.dashed((0.1, 0.15), (0.9, 0.15), FG);
            p.dashed((0.9, 0.15), (0.9, 0.85), FG);
            p.dashed((0.9, 0.85), (0.1, 0.85), FG);
            p.dashed((0.1, 0.85), (0.1, 0.15), FG);
            p.line((0.3, 0.3), (0.7, 0.7), RED);
            p.line((0.3, 0.7), (0.7, 0.3), RED);
        }
        "exit" => {
            p.poly(&[(0.55, 0.1), (0.15, 0.1), (0.15, 0.9), (0.55, 0.9)], false, FG);
            p.line((0.4, 0.5), (0.92, 0.5), RED);
            p.poly(&[(0.75, 0.33), (0.92, 0.5), (0.75, 0.67)], false, RED);
        }
        "help" => {
            p.circle((0.5, 0.5), 0.38, BLUE);
            p.text((0.5, 0.52), "?", 0.6, FG);
        }
        "keyboard" => {
            p.poly(&[(0.05, 0.25), (0.95, 0.25), (0.95, 0.78), (0.05, 0.78)], true, FG);
            for i in 0..5 {
                p.dot((0.18 + i as f32 * 0.16, 0.42), FG);
            }
            p.line((0.25, 0.62), (0.75, 0.62), FG);
        }
        "display" => {
            p.poly(&[(0.08, 0.15), (0.92, 0.15), (0.92, 0.7), (0.08, 0.7)], true, FG);
            p.line((0.5, 0.7), (0.5, 0.85), FG);
            p.line((0.3, 0.88), (0.7, 0.88), FG);
            p.line((0.2, 0.55), (0.45, 0.3), BLUE);
        }
        "select" => {
            p.poly(&[(0.2, 0.1), (0.2, 0.75), (0.38, 0.6), (0.52, 0.9), (0.62, 0.85), (0.48, 0.56), (0.72, 0.56)], true, FG);
        }
        // Object snap modes (same glyphs as the snap markers)
        "os_end" => p.poly(&[(0.2, 0.2), (0.8, 0.2), (0.8, 0.8), (0.2, 0.8)], true, SNAPC),
        "os_mid" => p.poly(&[(0.5, 0.15), (0.85, 0.8), (0.15, 0.8)], true, SNAPC),
        "os_cen" => p.circle((0.5, 0.5), 0.32, SNAPC),
        "os_node" => {
            p.circle((0.5, 0.5), 0.32, SNAPC);
            p.line((0.3, 0.3), (0.7, 0.7), SNAPC);
            p.line((0.3, 0.7), (0.7, 0.3), SNAPC);
        }
        "os_quad" => p.poly(&[(0.5, 0.12), (0.88, 0.5), (0.5, 0.88), (0.12, 0.5)], true, SNAPC),
        "os_int" => {
            p.line((0.18, 0.18), (0.82, 0.82), SNAPC);
            p.line((0.18, 0.82), (0.82, 0.18), SNAPC);
        }
        "os_ins" => p.poly(&[(0.15, 0.15), (0.55, 0.15), (0.55, 0.45), (0.85, 0.45), (0.85, 0.85), (0.45, 0.85), (0.45, 0.55), (0.15, 0.55)], true, SNAPC),
        "os_per" => {
            p.poly(&[(0.15, 0.15), (0.15, 0.85), (0.85, 0.85)], false, SNAPC);
            p.poly(&[(0.15, 0.5), (0.5, 0.5), (0.5, 0.85)], false, SNAPC);
        }
        "os_tan" => {
            p.circle((0.5, 0.58), 0.28, SNAPC);
            p.line((0.12, 0.3), (0.88, 0.3), SNAPC);
        }
        "os_nea" => p.poly(&[(0.15, 0.15), (0.85, 0.15), (0.15, 0.85), (0.85, 0.85)], true, SNAPC),
        _ => {
            p.poly(&[(0.2, 0.2), (0.8, 0.2), (0.8, 0.8), (0.2, 0.8)], true, DIM);
        }
    }
}

// ---------------------------------------------------------------- application icon

/// Application icon (title bar): the pixels of `appicon`, made once into a texture for
/// each size.
pub fn paint_app_icon(painter: &Painter, rect: Rect) {
    let s = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), vec2(s, s));
    let ctx = painter.ctx();
    // Drawn at the size it has on the screen: scaled down, the letters would blur.
    let n = ((s * ctx.pixels_per_point()).round() as usize).clamp(16, 256);
    let id = egui::Id::NULL.with(("draftwork-app-icon", n));
    let tex = ctx.data_mut(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let image = egui::ColorImage::from_rgba_unmultiplied([n, n], &crate::appicon::rgba(n));
        let t = ctx.load_texture("draftwork-app-icon", image, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    painter.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

/// Raster application icon (64×64 RGBA).
pub fn app_icon() -> egui::IconData {
    egui::IconData { rgba: crate::appicon::rgba(64), width: 64, height: 64 }
}

/// Menu entry with icon, label and right-aligned shortcut text.
pub fn menu_item(ui: &mut egui::Ui, icon: &str, label: &str, shortcut: &str) -> egui::Response {
    let label = t!(label);
    let dark = ui.visuals().dark_mode;
    let w = ui.min_rect().width().clamp(230.0, 300.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 24.0), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    if !icon.is_empty() {
        paint(ui.painter(), Rect::from_min_size(rect.min + vec2(4.0, 3.0), vec2(18.0, 18.0)), icon, dark);
    }
    let col = ui.visuals().text_color();
    ui.painter().text(rect.left_center() + vec2(30.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), col);
    if !shortcut.is_empty() {
        ui.painter().text(
            rect.right_center() - vec2(8.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            shortcut,
            egui::FontId::proportional(11.5),
            col.gamma_multiply(0.6),
        );
    }
    resp
}

/// Framed button with icon and label (dialog toolbars).
pub fn icon_button(ui: &mut egui::Ui, icon: &str, label: &str) -> egui::Response {
    let label = t!(label);
    let dark = ui.visuals().dark_mode;
    let w = label.chars().count() as f32 * 7.2 + 34.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), egui::Sense::click());
    let v = ui.visuals();
    let bg = if resp.hovered() { v.widgets.hovered.weak_bg_fill } else { v.widgets.inactive.weak_bg_fill };
    ui.painter().rect_filled(rect, 4.0, bg);
    paint(ui.painter(), Rect::from_min_size(rect.min + vec2(6.0, 4.0), vec2(18.0, 18.0)), icon, dark);
    ui.painter().text(rect.left_center() + vec2(30.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), v.text_color());
    resp
}
