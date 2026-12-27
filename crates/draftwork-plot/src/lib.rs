// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! # draftwork-plot
//!
//! Vector plotting of a Draftwork document to PDF, without external dependencies.
//! The GUI-independent display list of `draftwork-core` is converted into PDF
//! path operators: strokes (with native PDF dash patterns for linetypes),
//! even-odd fills (holes supported) and Helvetica texts with real metrics.

use draftwork_core::render::{DrawItem, Prim, TextVPos};
use draftwork_core::{Document, Rgb};
use draftwork_geom::{BBox, Point2, Vec2};
use std::fmt::Write as _;

pub mod images;
#[cfg(windows)]
pub mod winprint;

/// Points per millimeter.
const PT_PER_MM: f64 = 72.0 / 25.4;

/// Paper format.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    pub name: &'static str,
    /// Width and height in millimeters (portrait).
    pub w: f64,
    pub h: f64,
}

pub const PAPERS: [Paper; 16] = [
    Paper { name: "ISO A4", w: 210.0, h: 297.0 },
    Paper { name: "ISO A3", w: 297.0, h: 420.0 },
    Paper { name: "ISO A2", w: 420.0, h: 594.0 },
    Paper { name: "ISO A1", w: 594.0, h: 841.0 },
    Paper { name: "ISO A0", w: 841.0, h: 1189.0 },
    Paper { name: "ISO B4", w: 250.0, h: 353.0 },
    Paper { name: "ISO B3", w: 353.0, h: 500.0 },
    Paper { name: "ANSI A (Letter)", w: 215.9, h: 279.4 },
    Paper { name: "ANSI B (Tabloid)", w: 279.4, h: 431.8 },
    Paper { name: "ANSI C", w: 431.8, h: 558.8 },
    Paper { name: "ANSI D", w: 558.8, h: 863.6 },
    Paper { name: "ANSI E", w: 863.6, h: 1117.6 },
    Paper { name: "Legal", w: 215.9, h: 355.6 },
    Paper { name: "ARCH C", w: 457.2, h: 609.6 },
    Paper { name: "ARCH D", w: 609.6, h: 914.4 },
    Paper { name: "ARCH E", w: 914.4, h: 1219.2 },
];

/// Standard plot scales (paper mm, drawing units, label) as listed by AutoCAD.
pub const STANDARD_SCALES: [(f64, f64, &str); 20] = [
    (1.0, 1.0, "1:1"),
    (1.0, 2.0, "1:2"),
    (1.0, 4.0, "1:4"),
    (1.0, 5.0, "1:5"),
    (1.0, 8.0, "1:8"),
    (1.0, 10.0, "1:10"),
    (1.0, 16.0, "1:16"),
    (1.0, 20.0, "1:20"),
    (1.0, 25.0, "1:25"),
    (1.0, 30.0, "1:30"),
    (1.0, 40.0, "1:40"),
    (1.0, 50.0, "1:50"),
    (1.0, 100.0, "1:100"),
    (1.0, 200.0, "1:200"),
    (1.0, 500.0, "1:500"),
    (1.0, 1000.0, "1:1000"),
    (2.0, 1.0, "2:1"),
    (4.0, 1.0, "4:1"),
    (8.0, 1.0, "8:1"),
    (10.0, 1.0, "10:1"),
];

/// Pen assignments, like the AutoCAD plot style tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlotStyle {
    /// Object colors (white plots black).
    None,
    /// `monochrome.ctb`: everything black.
    Monochrome,
    /// `Grayscale.ctb`: colors converted to gray levels.
    Grayscale,
}

impl PlotStyle {
    pub const ALL: [PlotStyle; 3] = [PlotStyle::None, PlotStyle::Monochrome, PlotStyle::Grayscale];

    pub fn file_name(self) -> &'static str {
        match self {
            PlotStyle::None => "None",
            PlotStyle::Monochrome => "monochrome.ctb",
            PlotStyle::Grayscale => "Grayscale.ctb",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            PlotStyle::None => "none",
            PlotStyle::Monochrome => "monochrome",
            PlotStyle::Grayscale => "grayscale",
        }
    }

    pub fn from_code(s: &str) -> PlotStyle {
        PlotStyle::ALL.into_iter().find(|p| p.code() == s).unwrap_or(PlotStyle::None)
    }
}

/// Plot scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlotScale {
    /// Fit the area to the printable region.
    Fit,
    /// `paper_mm` millimeters on paper = `units` drawing units (e.g. 1 = 10 for 1:10).
    Ratio { paper_mm: f64, units: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlotSettings {
    /// Drawing area to plot (world coordinates).
    pub area: BBox,
    pub paper: Paper,
    pub landscape: bool,
    pub scale: PlotScale,
    /// Unprintable border of the device (mm).
    pub margin_mm: f64,
    /// Pen assignments.
    pub style: PlotStyle,
    pub lineweights: bool,
    /// Scale the lineweights with the plot scale (1 unit = 1 mm at 1:1).
    pub scale_lineweights: bool,
    /// Line width used when lineweights are disabled (mm).
    pub default_width_mm: f64,
    /// Center the plot on the printable area; otherwise `offset_mm` is used.
    pub center: bool,
    /// Offset of the area's lower-left corner from the printable area origin (mm).
    pub offset_mm: (f64, f64),
    /// Rotate the plot by 180 degrees.
    pub upside_down: bool,
    /// Text plotted along the lower margin (plot stamp).
    pub stamp: Option<String>,
}

impl PlotSettings {
    pub fn new(area: BBox) -> Self {
        Self {
            area,
            paper: PAPERS[1],
            landscape: true,
            scale: PlotScale::Fit,
            margin_mm: 5.0,
            style: PlotStyle::None,
            lineweights: true,
            scale_lineweights: false,
            default_width_mm: 0.18,
            center: true,
            offset_mm: (0.0, 0.0),
            upside_down: false,
            stamp: None,
        }
    }

    /// Size of the printable area in millimeters.
    pub fn printable_size(&self) -> (f64, f64) {
        let (pw, ph) = self.paper_size();
        ((pw - 2.0 * self.margin_mm).max(1.0), (ph - 2.0 * self.margin_mm).max(1.0))
    }

    /// Offset that centers the area on the printable region (mm).
    pub fn centered_offset(&self) -> (f64, f64) {
        let (aw, ah) = self.printable_size();
        let k = self.mm_per_unit();
        ((aw - self.area.width() * k) / 2.0, (ah - self.area.height() * k) / 2.0)
    }

    /// Paper size in millimeters honoring the orientation.
    pub fn paper_size(&self) -> (f64, f64) {
        let (w, h) = (self.paper.w, self.paper.h);
        if self.landscape { (w.max(h), w.min(h)) } else { (w.min(h), w.max(h)) }
    }

    /// Drawing units → paper millimeters factor.
    pub fn mm_per_unit(&self) -> f64 {
        let (aw, ah) = self.printable_size();
        match self.scale {
            PlotScale::Fit => {
                let w = self.area.width().max(1e-9);
                let h = self.area.height().max(1e-9);
                (aw / w).min(ah / h)
            }
            PlotScale::Ratio { paper_mm, units } => paper_mm / units.max(1e-12),
        }
    }

    /// Maps a world point to paper millimeters (origin bottom-left of the sheet).
    pub fn to_paper(&self, p: Point2) -> Point2 {
        let (pw, ph) = self.paper_size();
        let k = self.mm_per_unit();
        let (ox, oy) = if self.center { self.centered_offset() } else { self.offset_mm };
        let q = Point2::new(
            self.margin_mm + ox + (p.x - self.area.min.x) * k,
            self.margin_mm + oy + (p.y - self.area.min.y) * k,
        );
        if self.upside_down { Point2::new(pw - q.x, ph - q.y) } else { q }
    }

    /// Rotation added to texts (radians).
    fn text_rotation(&self) -> f64 {
        if self.upside_down { std::f64::consts::PI } else { 0.0 }
    }

    /// Human readable scale, e.g. "1:12,5".
    pub fn scale_label(&self) -> String {
        let k = self.mm_per_unit();
        if k >= 1.0 {
            format!("{}:1", fmt_num(k))
        } else {
            format!("1:{}", fmt_num(1.0 / k))
        }
    }
}

fn fmt_num(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').replace('.', &draftwork_i18n::decimal_separator().to_string())
}

/// Helvetica advance widths (1/1000 em) for ASCII 32..=126.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556,
    556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833,
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556,
    556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334,
    260, 334, 584,
];

fn text_width(s: &str, size: f64) -> f64 {
    s.chars()
        .map(|c| {
            let i = c as u32;
            if (32..=126).contains(&i) { HELVETICA[(i - 32) as usize] as f64 } else { 556.0 }
        })
        .sum::<f64>()
        / 1000.0
        * size
}

/// Encodes a string as a PDF literal in WinAnsi encoding.
fn pdf_string(s: &str) -> String {
    let mut out = String::from("(");
    for c in s.chars() {
        let b: u32 = match c {
            '€' => 0x80,
            '…' => 0x85,
            '–' => 0x96,
            '—' => 0x97,
            '‘' => 0x91,
            '’' => 0x92,
            '“' => 0x93,
            '”' => 0x94,
            c if (c as u32) < 256 => c as u32,
            _ => '?' as u32,
        };
        match b {
            0x28 | 0x29 | 0x5C => {
                out.push('\\');
                out.push(b as u8 as char);
            }
            32..=126 => out.push(b as u8 as char),
            _ => {
                let _ = write!(out, "\\{b:03o}");
            }
        }
    }
    out.push(')');
    out
}

/// Drawing operation on the sheet, in millimeters (origin at the lower-left corner).
/// The same list is written to PDF or sent to a Windows printer.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// Polyline; `dash` is the dash pattern in mm (on, off, ...).
    Stroke { pts: Vec<Point2>, closed: bool, width: f64, color: Rgb, dash: Option<Vec<f64>> },
    /// Even-odd fill of the loops.
    Fill { loops: Vec<Vec<Point2>>, color: Rgb },
    /// Single line text (Helvetica metrics): `size` is the em size in mm, `angle` in
    /// radians, `wf` the horizontal scale factor.
    /// `font` is the TrueType file of the text style (used by printers; PDF uses Helvetica).
    Text { origin: Point2, angle: f64, size: f64, wf: f64, text: String, color: Rgb, font: Option<String>, oblique: f64 },
    /// Raster image mapped on the parallelogram of its corners (lower-left,
    /// lower-right, upper-right, upper-left), optionally clipped to a polygon.
    Image { corners: [Point2; 4], file: std::path::PathBuf, clip: Option<Vec<Point2>>, fade: u8 },
    /// Restricts the following operations to a rectangle until `PopClip`.
    PushClip(BBox),
    /// Restricts the following operations to a polygon until `PopClip`.
    PushClipPolygon(Vec<Point2>),
    PopClip,
}

/// A plotted sheet: size in millimeters and its drawing operations.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub width: f64,
    pub height: f64,
    pub ops: Vec<Op>,
    pub title: String,
}

/// Advance width of a text in the units of `size` (Helvetica metrics).
pub fn text_advance(s: &str, size: f64) -> f64 {
    text_width(s, size)
}

/// Converts display list items into sheet operations.
struct Collector<'a> {
    ops: Vec<Op>,
    st: &'a PlotSettings,
    /// Transform applied before the plot mapping (model → paper for viewports).
    pre: draftwork_geom::Affine2,
    k: f64,
}

impl Collector<'_> {
    fn p(&self, p: Point2) -> Point2 {
        self.st.to_paper(self.pre.apply(p))
    }

    fn pts(&self, pts: &[Point2]) -> Vec<Point2> {
        pts.iter().map(|p| self.p(*p)).collect()
    }

    /// Plotted color: pen assignments; white (color 7) plots black, as in AutoCAD.
    fn color(&self, c: Rgb) -> Rgb {
        if c == draftwork_core::render::MASK_RGB {
            // WIPEOUT masks plot as white paper.
            return Rgb::WHITE;
        }
        match self.st.style {
            PlotStyle::Monochrome => Rgb::BLACK,
            _ if c == Rgb::WHITE => Rgb::BLACK,
            PlotStyle::Grayscale => {
                // Luminance, darkened so that light colors stay visible on paper.
                let l = (0.299 * c.0 as f64 + 0.587 * c.1 as f64 + 0.114 * c.2 as f64) * 0.8;
                let g = l.round().clamp(0.0, 255.0) as u8;
                Rgb(g, g, g)
            }
            PlotStyle::None => c,
        }
    }

    fn item(&mut self, it: &DrawItem) {
        let color = self.color(it.color);
        let lw = if self.st.lineweights { it.lineweight_mm } else { self.st.default_width_mm };
        let lw = if self.st.scale_lineweights { lw * self.st.mm_per_unit() } else { lw };
        match &it.prim {
            Prim::Path { pts, closed, width } => {
                if pts.len() < 2 {
                    return;
                }
                let dash = it
                    .pattern
                    .as_ref()
                    .filter(|p| p.iter().map(|v| v.abs()).sum::<f64>() * self.k > 0.5)
                    .map(|p| p.iter().map(|v| (v.abs() * self.k).max(0.0035)).collect());
                let op = Op::Stroke { pts: self.pts(pts), closed: *closed, width: (*width * self.k).max(lw), color, dash };
                self.ops.push(op);
            }
            Prim::Fill { loops } => {
                let loops: Vec<Vec<Point2>> = loops.iter().filter(|l| l.len() >= 3).map(|l| self.pts(l)).collect();
                if !loops.is_empty() {
                    self.ops.push(Op::Fill { loops, color });
                }
            }
            Prim::Shx(t) => {
                for pts in t.paths().into_iter().filter(|p| p.len() >= 2) {
                    self.ops.push(Op::Stroke { pts: self.pts(&pts), closed: false, width: lw, color, dash: None });
                }
            }
            Prim::Image(im) => {
                if let Some(file) = &im.file {
                    let c = im.corners;
                    let corners = [self.p(c[0]), self.p(c[1]), self.p(c[2]), self.p(c[3])];
                    let clip = im.clip.as_ref().map(|c| self.pts(c));
                    self.ops.push(Op::Image { corners, file: file.clone(), clip, fade: im.fade });
                }
            }
            Prim::Dot { pos } => {
                let c = self.p(*pos);
                let r = 0.15;
                let sq = vec![c + Vec2::new(-r, -r), c + Vec2::new(r, -r), c + Vec2::new(r, r), c + Vec2::new(-r, r)];
                self.ops.push(Op::Fill { loops: vec![sq], color });
            }
            Prim::Infinite { base, dir, ray } => {
                let reach = self.st.area.width().max(self.st.area.height()) * 4.0 + base.distance(self.st.area.center());
                let a = if *ray { *base } else { *base - *dir * reach };
                let op = Op::Stroke { pts: self.pts(&[a, *base + *dir * reach]), closed: false, width: lw, color, dash: None };
                self.ops.push(op);
            }
            Prim::Text { anchor, angle, height, width_factor, h_frac, v_pos, fit_width, text, font, oblique } => {
                let h_mm = height * self.k;
                if h_mm < 0.3 || text.is_empty() {
                    return;
                }
                // AutoCAD height = cap height; Helvetica cap height is 0.718 em.
                let mut size = h_mm / 0.718;
                let mut wf = width_factor.max(0.01);
                let natural = text_width(text, size) * wf;
                if let Some(fw) = fit_width {
                    let target = fw * self.k;
                    if natural > 0.0 {
                        size *= target / natural;
                        wf = 1.0;
                    }
                }
                let w_world = text_width(text, size) * wf / self.k;
                let dir = Vec2::from_angle(*angle);
                let up = dir.perp();
                let base = match v_pos {
                    TextVPos::Baseline => *anchor,
                    TextVPos::Bottom => *anchor + up * (height * 0.3),
                    TextVPos::Middle => *anchor - up * (height / 2.0),
                    TextVPos::Top => *anchor - up * *height,
                };
                let origin = self.p(base - dir * (h_frac * w_world));
                let angle = angle + self.st.text_rotation();
                self.ops.push(Op::Text { origin, angle, size, wf, text: text.clone(), color, font: font.as_deref().map(str::to_string), oblique: *oblique });
            }
        }
    }

    /// Plot stamp along the lower margin, unaffected by the plot transform.
    fn stamp(&mut self) {
        let Some(text) = self.st.stamp.clone().filter(|t| !t.is_empty()) else { return };
        let m = self.st.margin_mm + 1.5;
        self.ops.push(Op::Text { origin: Point2::new(m, m), angle: 0.0, size: 2.2 / 0.718, wf: 1.0, text, color: Rgb::BLACK, font: None, oblique: 0.0 });
    }
}

/// Plots the model space area of `st` to a sheet.
pub fn sheet_model(doc: &Document, st: &PlotSettings) -> Sheet {
    let k = st.mm_per_unit();
    let (pw, ph) = st.paper_size();
    // Chord tolerance of 0.05 mm on paper.
    let tol = 0.05 / k.max(1e-12);
    let mut c = Collector { ops: vec![], st, pre: draftwork_geom::Affine2::IDENTITY, k };
    let m = st.margin_mm;
    c.ops.push(Op::PushClip(BBox::new(Point2::new(m, m), Point2::new(pw - m, ph - m))));
    let mut items = Vec::new();
    for e in doc.entities() {
        if !doc.is_visible(e) || !doc.layer_or_default(&e.layer).plot {
            continue;
        }
        let bb = doc.bbox_of(e.id);
        if !bb.is_empty() && !bb.intersects(&st.area.inflate(st.area.width().max(st.area.height()) * 0.5)) {
            continue;
        }
        items.clear();
        doc.draw_items(e, tol, &mut items);
        for it in &items {
            c.item(it);
        }
    }
    c.stamp();
    c.ops.push(Op::PopClip);
    Sheet { width: pw, height: ph, ops: c.ops, title: doc.title() }
}

/// Plots a paper space layout at 1:1: paper entities plus the model seen through
/// each viewport (clipped to the viewport frame). Style options (pen assignments,
/// lineweights, orientation, stamp) are taken from `opts`.
pub fn sheet_layout(doc: &Document, layout: &draftwork_core::entity::Layout, opts: &PlotSettings) -> Sheet {
    use draftwork_core::EntityKind;
    let area = BBox::new(Point2::ZERO, Point2::new(layout.paper_width, layout.paper_height));
    let mut st = opts.clone();
    st.area = area;
    st.paper = Paper { name: "Layout", w: layout.paper_width, h: layout.paper_height };
    st.landscape = layout.paper_width >= layout.paper_height;
    st.scale = PlotScale::Ratio { paper_mm: 1.0, units: 1.0 };
    st.margin_mm = 0.0;
    st.center = false;
    st.offset_mm = (0.0, 0.0);
    let (pw, ph) = st.paper_size();
    let mut c = Collector { ops: vec![], st: &st, pre: draftwork_geom::Affine2::IDENTITY, k: 1.0 };
    let mut items = Vec::new();
    for e in doc.block(&layout.block).map(|b| b.entities.as_slice()).unwrap_or_default() {
        if !doc.is_visible(e) {
            continue;
        }
        if let EntityKind::Viewport(vp) = &e.kind {
            if vp.id <= 1 || vp.width <= 0.0 || vp.height <= 0.0 {
                continue;
            }
            // Model seen through the viewport, clipped to its frame (or to its
            // clipping polygon).
            let corners = vp.corners();
            match vp.clip.as_ref().filter(|p| p.len() >= 3) {
                Some(poly) => c.ops.push(Op::PushClipPolygon(c.pts(poly))),
                None => c.ops.push(Op::PushClip(BBox::new(c.p(corners[0]), c.p(corners[2])))),
            }
            c.pre = vp.model_to_paper();
            c.k = vp.scale();
            let half = draftwork_geom::Vec2::new(vp.width, vp.height) / (2.0 * vp.scale());
            let model_area = BBox::new(vp.view_center - half, vp.view_center + half);
            let tol = 0.05 / vp.scale().max(1e-12);
            for id in doc.query(&model_area) {
                let Some(me) = doc.entity(id) else { continue };
                if !doc.layer_or_default(&me.layer).plot || vp.is_frozen(&me.layer) {
                    continue;
                }
                items.clear();
                doc.draw_items(me, tol, &mut items);
                for it in &items {
                    c.item(it);
                }
            }
            c.ops.push(Op::PopClip);
            c.pre = draftwork_geom::Affine2::IDENTITY;
            c.k = 1.0;
            // The frame itself is a paper space entity: drawn below.
        }
        items.clear();
        doc.draw_items(e, 0.05, &mut items);
        for it in &items {
            c.item(it);
        }
    }
    c.stamp();
    Sheet { width: pw, height: ph, ops: c.ops, title: doc.title() }
}

/// PDF content stream of a sheet and the images it draws (`/Im0`, `/Im1`...).
fn pdf_content(sheet: &Sheet) -> (String, Vec<(std::path::PathBuf, u8)>) {
    let mut images: Vec<(std::path::PathBuf, u8)> = vec![];
    let mut s = String::from("1 J 1 j\n");
    let mut color: Option<Rgb> = None;
    let mut width = -1.0;
    let set_color = |s: &mut String, color: &mut Option<Rgb>, c: Rgb| {
        if *color != Some(c) {
            let f = |v: u8| v as f64 / 255.0;
            let _ = writeln!(s, "{:.3} {:.3} {:.3} RG {:.3} {:.3} {:.3} rg", f(c.0), f(c.1), f(c.2), f(c.0), f(c.1), f(c.2));
            *color = Some(c);
        }
    };
    let path = |s: &mut String, pts: &[Point2], closed: bool| {
        for (i, p) in pts.iter().enumerate() {
            let _ = writeln!(s, "{:.3} {:.3} {}", p.x * PT_PER_MM, p.y * PT_PER_MM, if i == 0 { "m" } else { "l" });
        }
        if closed {
            s.push_str("h\n");
        }
    };
    for op in &sheet.ops {
        match op {
            Op::Stroke { pts, closed, width: w, color: c, dash } => {
                set_color(&mut s, &mut color, *c);
                let w = (w * PT_PER_MM).max(0.1);
                if (w - width).abs() > 1e-6 {
                    let _ = writeln!(s, "{w:.3} w");
                    width = w;
                }
                if let Some(d) = dash {
                    let arr: Vec<String> = d.iter().map(|v| format!("{:.3}", v * PT_PER_MM)).collect();
                    let _ = writeln!(s, "[{}] 0 d", arr.join(" "));
                }
                path(&mut s, pts, *closed);
                s.push_str("S\n");
                if dash.is_some() {
                    s.push_str("[] 0 d\n");
                }
            }
            Op::Fill { loops, color: c } => {
                set_color(&mut s, &mut color, *c);
                for l in loops {
                    path(&mut s, l, true);
                }
                s.push_str("f*\n");
            }
            Op::Text { origin, angle, size, wf, text, color: c, oblique, .. } => {
                set_color(&mut s, &mut color, *c);
                let (cs, sn) = (angle.cos(), angle.sin());
                // The vertical axis of the glyphs leans forward when obliqued.
                let lean = oblique.tan();
                let _ = writeln!(
                    s,
                    "BT /F1 {:.3} Tf {:.4} {:.4} {:.4} {:.4} {:.3} {:.3} Tm {} Tj ET",
                    size * PT_PER_MM,
                    cs * wf,
                    sn * wf,
                    -sn + cs * lean,
                    cs + sn * lean,
                    origin.x * PT_PER_MM,
                    origin.y * PT_PER_MM,
                    pdf_string(text)
                );
            }
            Op::PushClip(r) => {
                let _ = writeln!(
                    s,
                    "q {:.3} {:.3} {:.3} {:.3} re W n",
                    r.min.x * PT_PER_MM,
                    r.min.y * PT_PER_MM,
                    r.width() * PT_PER_MM,
                    r.height() * PT_PER_MM
                );
            }
            Op::PushClipPolygon(pts) => {
                s.push_str("q ");
                path(&mut s, pts, true);
                s.push_str("W n\n");
            }
            Op::PopClip => {
                // Q restores the graphics state saved by q.
                s.push_str("Q\n");
                color = None;
                width = -1.0;
            }
            Op::Image { corners: c, file, clip, fade } => {
                let key = (file.clone(), *fade);
                let n = match images.iter().position(|i| *i == key) {
                    Some(n) => n,
                    None => {
                        images.push(key);
                        images.len() - 1
                    }
                };
                s.push_str("q\n");
                if let Some(cl) = clip.as_ref().filter(|c| c.len() >= 3) {
                    path(&mut s, cl, true);
                    s.push_str("W n\n");
                }
                // The unit square of the image mapped on the corners.
                let (u, v) = (c[1] - c[0], c[3] - c[0]);
                let k = PT_PER_MM;
                let _ = writeln!(s, "{:.4} {:.4} {:.4} {:.4} {:.3} {:.3} cm /Im{n} Do Q", u.x * k, u.y * k, v.x * k, v.y * k, c[0].x * k, c[0].y * k);
            }
        }
    }
    (s, images)
}

/// Compressed colour, compressed alpha mask (when not opaque), width, height.
type PdfImage = (Vec<u8>, Option<Vec<u8>>, u32, u32);

/// The PDF image objects of a picture: colour, and the alpha mask when it is not
/// opaque; `fade` blends the colours towards the white paper.
fn pdf_image(file: &std::path::Path, fade: u8) -> Option<PdfImage> {
    let px = images::load(file)?;
    let (w, h) = (px.width(), px.height());
    let f = fade.min(100) as u32;
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    let mut alpha = Vec::with_capacity((w * h) as usize);
    for p in px.pixels() {
        for c in &p.0[..3] {
            rgb.push(((*c as u32 * (100 - f) + 255 * f) / 100) as u8);
        }
        alpha.push(p.0[3]);
    }
    let zip = |data: &[u8]| {
        use std::io::Write as _;
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        let _ = e.write_all(data);
        e.finish().unwrap_or_default()
    };
    let mask = alpha.iter().any(|a| *a < 255).then(|| zip(&alpha));
    Some((zip(&rgb), mask, w, h))
}

/// Writes a sheet as a single-page PDF.
pub fn sheet_pdf(sheet: &Sheet) -> Vec<u8> {
    let (content, images) = pdf_content(sheet);
    write_pdf(sheet.width * PT_PER_MM, sheet.height * PT_PER_MM, &content, &images, &sheet.title)
}

/// Renders the document to a single-page PDF.
pub fn plot_pdf(doc: &Document, st: &PlotSettings) -> Vec<u8> {
    sheet_pdf(&sheet_model(doc, st))
}

/// Renders a paper space layout to PDF at 1:1 (see [`sheet_layout`]).
pub fn plot_layout_pdf(doc: &Document, layout: &draftwork_core::entity::Layout, opts: &PlotSettings) -> Vec<u8> {
    sheet_pdf(&sheet_layout(doc, layout, opts))
}


/// Assembles the PDF file: catalog, pages, page, content stream, Helvetica font,
/// info, then the images (each with its alpha mask when it has one).
fn write_pdf(w: f64, h: f64, content: &str, images: &[(std::path::PathBuf, u8)], title: &str) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut offsets = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    // Image objects from number 7 on.
    let mut extra: Vec<Vec<u8>> = vec![];
    let mut refs = String::new();
    for (n, (file, fade)) in images.iter().enumerate() {
        let Some((rgb, mask, iw, ih)) = pdf_image(file, *fade) else { continue };
        let id = 7 + extra.len();
        let smask = mask.as_ref().map(|_| format!(" /SMask {} 0 R", id + 1)).unwrap_or_default();
        let mut o = format!("<< /Type /XObject /Subtype /Image /Width {iw} /Height {ih} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {}{smask} >>\nstream\n", rgb.len()).into_bytes();
        o.extend_from_slice(&rgb);
        o.extend_from_slice(b"\nendstream");
        extra.push(o);
        if let Some(m) = mask {
            let mut o = format!("<< /Type /XObject /Subtype /Image /Width {iw} /Height {ih} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n", m.len()).into_bytes();
            o.extend_from_slice(&m);
            o.extend_from_slice(b"\nendstream");
            extra.push(o);
        }
        let _ = write!(refs, " /Im{n} {id} 0 R");
    }
    let xobjects = if refs.is_empty() { String::new() } else { format!(" /XObject <<{refs} >>") };
    let objects: Vec<Vec<u8>> = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.3} {h:.3}] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >>{xobjects} >> >>"),
        format!("<< /Length {} >>\nstream\n{}endstream", content.len(), content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
        format!("<< /Title {} /Producer (Draftwork) /Creator (Draftwork) >>", pdf_string(title)),
    ]
    .into_iter()
    .map(String::into_bytes)
    .chain(extra)
    .collect();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    let mut x = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for o in &offsets {
        let _ = writeln!(x, "{o:010} 00000 n ");
    }
    let _ = write!(x, "trailer\n<< /Size {} /Root 1 0 R /Info 6 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1);
    out.extend_from_slice(x.as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use draftwork_core::entity::{Circle, Line, Text};
    use draftwork_core::Entity;

    fn sample() -> Document {
        let mut d = Document::new();
        d.add(Entity::new(Line::new(Point2::new(0.0, 0.0), Point2::new(100.0, 50.0))));
        d.add(Entity::new(Circle { center: Point2::new(50.0, 25.0), radius: 10.0 }));
        d.add(Entity::new(Text::new(Point2::new(5.0, 5.0), 3.5, "Dimension (A) Ø50 °")));
        d
    }

    #[test]
    fn fit_scale_and_mapping() {
        let mut st = PlotSettings::new(BBox::new(Point2::new(0.0, 0.0), Point2::new(400.0, 277.0)));
        st.margin_mm = 10.0;
        // A3 landscape 420x297, 10 mm margins → 400x277 printable: scale 1:1.
        assert!((st.mm_per_unit() - 1.0).abs() < 1e-9);
        assert_eq!(st.scale_label(), "1:1");
        let p = st.to_paper(Point2::new(0.0, 0.0));
        assert!(p.approx_eq(Point2::new(10.0, 10.0), 1e-9));
    }

    #[test]
    fn offset_and_upside_down() {
        let mut st = PlotSettings::new(BBox::new(Point2::new(100.0, 100.0), Point2::new(200.0, 150.0)));
        st.margin_mm = 5.0;
        st.scale = PlotScale::Ratio { paper_mm: 1.0, units: 1.0 };
        st.center = false;
        st.offset_mm = (20.0, 30.0);
        // Lower-left corner of the area at printable origin + offset.
        assert!(st.to_paper(Point2::new(100.0, 100.0)).approx_eq(Point2::new(25.0, 35.0), 1e-9));
        st.center = true;
        // Centered: the area center lands on the sheet center (420x297).
        assert!(st.to_paper(Point2::new(150.0, 125.0)).approx_eq(Point2::new(210.0, 148.5), 1e-9));
        st.upside_down = true;
        assert!(st.to_paper(Point2::new(100.0, 100.0)).approx_eq(Point2::new(420.0 - 160.0, 297.0 - 123.5), 1e-9));
    }

    #[test]
    fn truetype_family_name() {
        // Uses the Windows fonts when available.
        let Some(dir) = std::env::var_os("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts")) else { return };
        let Ok(data) = std::fs::read(dir.join("arial.ttf")) else { return };
        assert_eq!(ttf_family(&data).as_deref(), Some("Arial"));
        assert_eq!(ttf_family(b"not a font"), None);
    }

    /// A clipped viewport: polygon clipping path in the PDF, frozen layers left out.
    #[test]
    fn clipped_viewport_with_frozen_layer() {
        use draftwork_core::entity::{Layout, Viewport};
        let mut d = Document::new();
        for (layer, y) in [("KEEP", 10.0), ("HIDE", 20.0)] {
            let mut e = Entity::new(Line::new(Point2::new(0.0, y), Point2::new(50.0, y)));
            e.layer = layer.into();
            d.add(e);
        }
        let mut vp = Viewport { center: Point2::new(50.0, 50.0), width: 80.0, height: 80.0, view_center: Point2::new(25.0, 15.0), view_height: 80.0, id: 2, ..Default::default() };
        vp.set_clip(Some(vec![Point2::new(10.0, 10.0), Point2::new(90.0, 10.0), Point2::new(50.0, 90.0)]));
        let plot = |d: &mut Document, vp: &Viewport| {
            let mut b = draftwork_core::Block::new("*Paper_Space", Point2::ZERO);
            b.entities.push(Entity::new(vp.clone()));
            d.insert_block(b);
            let l = Layout { name: "L".into(), block: "*Paper_Space".into(), paper_width: 210.0, paper_height: 297.0, tab_order: 1 };
            sheet_layout(d, &l, &PlotSettings::new(d.extents()))
        };
        let strokes = |s: &Sheet| s.ops.iter().filter(|o| matches!(o, Op::Stroke { .. })).count();
        let all = plot(&mut d, &vp);
        let clip = all.ops.iter().find_map(|o| if let Op::PushClipPolygon(p) = o { Some(p.clone()) } else { None }).expect("polygon clip");
        assert!(clip.len() == 3 && clip[2].approx_eq(Point2::new(50.0, 90.0), 1e-9), "{clip:?}");
        assert!(pdf_content(&all).0.contains("h\nW n"));
        vp.frozen_layers = vec!["hide".into()];
        let frozen = plot(&mut d, &vp);
        assert_eq!(strokes(&frozen) + 1, strokes(&all));
    }

    #[test]
    fn sheet_operations_are_balanced() {
        let d = sample();
        let st = PlotSettings::new(d.extents());
        let sheet = sheet_model(&d, &st);
        assert_eq!((sheet.width, sheet.height), (420.0, 297.0));
        let push = sheet.ops.iter().filter(|o| matches!(o, Op::PushClip(_) | Op::PushClipPolygon(_))).count();
        let pop = sheet.ops.iter().filter(|o| matches!(o, Op::PopClip)).count();
        assert_eq!((push, pop), (1, 1));
        assert!(sheet.ops.iter().any(|o| matches!(o, Op::Text { text, .. } if text.starts_with("Dimension"))));
        // Everything lies on the sheet.
        for o in &sheet.ops {
            if let Op::Stroke { pts, .. } = o {
                assert!(pts.iter().all(|p| p.x >= 0.0 && p.x <= 420.0 && p.y >= 0.0 && p.y <= 297.0));
            }
        }
    }

    #[test]
    fn grayscale_and_stamp() {
        let d = sample();
        let mut st = PlotSettings::new(d.extents());
        st.style = PlotStyle::Grayscale;
        st.stamp = Some("Drawing1.dxf - Model".into());
        let s = String::from_utf8_lossy(&plot_pdf(&d, &st)).into_owned();
        assert!(s.contains("(Drawing1.dxf - Model) Tj"));
        // Every stroke color is a gray level (r = g = b).
        for l in s.lines().filter(|l| l.ends_with(" rg") && l.contains(" RG ")) {
            let v: Vec<&str> = l.split_whitespace().collect();
            assert!(v[0] == v[1] && v[1] == v[2], "{l}");
        }
    }

    #[test]
    fn pdf_is_well_formed() {
        let d = sample();
        let st = PlotSettings::new(d.extents());
        let pdf = plot_pdf(&d, &st);
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.starts_with("%PDF-1.4"));
        assert!(s.contains("/BaseFont /Helvetica"));
        assert!(s.contains(" Tj ET"));
        assert!(s.contains("\\(A\\)"));
        assert!(s.trim_end().ends_with("%%EOF"));
        // The xref offset must point to the "xref" keyword.
        let start = s.rfind("startxref\n").unwrap() + 10;
        let off: usize = s[start..].lines().next().unwrap().trim().parse().unwrap();
        assert_eq!(&pdf[off..off + 4], b"xref");
    }

    #[test]
    fn winansi_escape() {
        assert_eq!(pdf_string("Ø"), "(\\330)");
        assert_eq!(pdf_string("a(b)"), "(a\\(b\\))");
    }
}

/// Family name (name table, name id 1) of a TrueType/OpenType font or of the first
/// font of a collection; the English Windows name is preferred.
pub fn ttf_family(data: &[u8]) -> Option<String> {
    let be16 = |o: usize| -> Option<u16> { Some(u16::from_be_bytes([*data.get(o)?, *data.get(o + 1)?])) };
    let be32 = |o: usize| -> Option<u32> { Some(u32::from_be_bytes(data.get(o..o + 4)?.try_into().ok()?)) };
    let mut font = 0usize;
    if data.get(0..4)? == b"ttcf" {
        font = be32(12)? as usize;
    }
    let tables = be16(font + 4)? as usize;
    let mut name_off = None;
    for i in 0..tables {
        let rec = font + 12 + i * 16;
        if data.get(rec..rec + 4)? == b"name" {
            name_off = Some(be32(rec + 8)? as usize);
        }
    }
    let base = name_off?;
    let count = be16(base + 2)? as usize;
    let strings = base + be16(base + 4)? as usize;
    let mut best: Option<(u8, String)> = None;
    for i in 0..count {
        let r = base + 6 + i * 12;
        let (platform, _enc, lang, id, len, off) = (be16(r)?, be16(r + 2)?, be16(r + 4)?, be16(r + 6)?, be16(r + 8)? as usize, be16(r + 10)? as usize);
        if id != 1 {
            continue;
        }
        let raw = data.get(strings + off..strings + off + len)?;
        let (rank, text) = match platform {
            3 => {
                let units: Vec<u16> = raw.chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                (if lang == 0x409 { 0 } else { 1 }, String::from_utf16_lossy(&units))
            }
            1 => (2, raw.iter().map(|b| *b as char).collect()),
            _ => continue,
        };
        if best.as_ref().is_none_or(|(b, _)| rank < *b) {
            best = Some((rank, text));
        }
    }
    best.map(|(_, t)| t).filter(|t| !t.is_empty())
}
