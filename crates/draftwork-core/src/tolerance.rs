// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Geometric tolerances (AutoCAD TOLERANCE, feature control frames): rows of
//! compartments separated by `%%v` in the text, symbols in the GDT font
//! (`{\Fgdt;j}`), sized by the dimension style as AutoCAD does: rows `h + 4 gap`
//! high, compartments as wide as their contents plus `2 gap` on each side, the
//! insertion point at the middle of the left side of the first row.

use crate::document::Document;
use crate::entity::Tolerance;
use crate::render::{Prim, ShxText, TextVPos};
use draftwork_geom::{Point2, Vec2};
use std::sync::Arc;

/// A run of text of a compartment: plain text or GDT symbols.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub gdt: bool,
}

/// Rows of compartments of a tolerance text.
pub fn parse(text: &str) -> Vec<Vec<Vec<Run>>> {
    let text = text.replace("^J", "\n");
    text.split(['\n', '\r'])
        .filter(|row| !row.is_empty())
        .map(|row| {
            split_ci(row, "%%v")
                .into_iter()
                .map(|cell| {
                    let mut runs: Vec<Run> = vec![];
                    let mut rest = cell;
                    while !rest.is_empty() {
                        match rest.find('{') {
                            Some(0) => {
                                let end = rest.find('}').unwrap_or(rest.len());
                                let inner = &rest[1..end.min(rest.len())];
                                // {\Fgdt;x}: symbols; other fonts keep their text.
                                let (gdt, body) = match inner.split_once(';') {
                                    Some((f, b)) if f.to_lowercase().starts_with("\\fgdt") => (true, b),
                                    Some((_, b)) => (false, b),
                                    None => (false, inner),
                                };
                                if !body.is_empty() {
                                    runs.push(Run { text: body.to_string(), gdt });
                                }
                                rest = &rest[(end + 1).min(rest.len())..];
                            }
                            Some(i) => {
                                runs.push(Run { text: crate::text::decode_percent_codes(&rest[..i]), gdt: false });
                                rest = &rest[i..];
                            }
                            None => {
                                runs.push(Run { text: crate::text::decode_percent_codes(rest), gdt: false });
                                rest = "";
                            }
                        }
                    }
                    runs
                })
                .collect()
        })
        .collect()
}

/// Splits on a separator ignoring the case.
fn split_ci<'a>(s: &'a str, sep: &str) -> Vec<&'a str> {
    let lower = s.to_lowercase();
    let mut out = vec![];
    let mut start = 0;
    while let Some(i) = lower[start..].find(sep) {
        out.push(&s[start..start + i]);
        start += i + sep.len();
    }
    out.push(&s[start..]);
    out
}

/// Unicode stand-ins of the GDT font letters (when gdt.shx is not available).
fn gdt_char(c: char) -> char {
    match c {
        'a' => '∠',
        'b' => '⟂',
        'c' => '⏥',
        'd' => '⌓',
        'e' => '○',
        'f' => '∥',
        'g' => '⌭',
        'h' => '↗',
        'i' => '⌯',
        'j' => '⌖',
        'k' => '⌒',
        'l' => 'Ⓛ',
        'm' => 'Ⓜ',
        'n' => '⌀',
        'p' => 'Ⓟ',
        'r' => '◎',
        's' => 'Ⓢ',
        't' => '⌰',
        'u' => '⏤',
        c => c,
    }
}

/// Advance of a text in em of Arial (TrueType texts are not measured by the core).
pub(crate) fn arial_em(text: &str) -> f64 {
    // Advances of Arial, in em.
    text.chars()
        .map(|c| match c {
            'A' | 'B' | 'E' | 'K' | 'P' | 'S' | 'V' | 'X' | 'Y' | '&' => 0.667,
            'C' | 'D' | 'H' | 'N' | 'R' | 'U' | 'w' => 0.722,
            'G' | 'O' | 'Q' | 'Ø' => 0.778,
            'F' | 'T' | 'Z' => 0.611,
            'M' | 'm' => 0.833,
            'W' => 0.944,
            'J' | 'c' | 'k' | 's' | 'v' | 'x' | 'y' | 'z' => 0.5,
            'L' => 0.556,
            'i' | 'j' | 'l' => 0.222,
            'I' | 'f' | 't' | ' ' | '.' | ',' | ':' | ';' | '/' | '!' | '|' | '\\' => 0.278,
            'r' | '-' | '(' | ')' | '[' | ']' | '{' | '}' => 0.333,
            '+' | '=' | '<' | '>' | '~' => 0.584,
            '±' => 0.549,
            '%' => 0.889,
            '°' => 0.4,
            '*' => 0.389,
            '"' => 0.355,
            '\'' => 0.191,
            '0'..='9' | 'a'..='z' | '$' | '#' | '_' | '?' => 0.556,
            _ => 0.6,
        })
        .sum()
}

/// The drawing of a tolerance: frame lines and placed texts.
pub struct Layout {
    pub lines: Vec<[Point2; 2]>,
    pub texts: Vec<Prim>,
}

impl Document {
    /// Frame and texts of a tolerance in the drawing.
    pub fn tolerance_layout(&self, t: &Tolerance) -> Layout {
        let mut st = self.dim_styles.get(&t.style).cloned().unwrap_or_else(|| self.current_dim_style());
        if st.annotative {
            st.scale = self.header.annotation_scale.max(1e-9);
        }
        let s = if st.scale > 0.0 { st.scale } else { 1.0 };
        let h = st.text_height * s;
        let gap = st.text_gap.abs() * s;
        let row_h = h + 4.0 * gap;
        let shx = self.shx_of(&st.text_style);
        let ttf = self.ttf_of(&st.text_style);
        let gdt = crate::shx::font("gdt.shx");
        let dir = if t.direction.length() > 1e-12 { t.direction.normalize() } else { Vec2::X };
        let up = dir.perp();
        let at = |x: f64, y: f64| t.insert + dir * x + up * y;
        // GDT symbols take the room of their strokes (as AutoCAD sizes them).
        let ink = |f: &crate::shx::ShxFont, text: &str| -> (f64, f64) {
            let (strokes, adv) = crate::shx::layout(f, text, h, 1.0);
            let xs = strokes.iter().flatten().map(|p| p.x);
            let lo = xs.clone().fold(f64::MAX, f64::min);
            let hi = xs.fold(f64::MIN, f64::max);
            if lo <= hi { (lo, hi - lo) } else { (0.0, adv) }
        };
        let width = |r: &Run| -> f64 {
            match (&gdt, &shx) {
                (Some(g), _) if r.gdt => ink(g, &r.text).1,
                _ if r.gdt => r.text.chars().count() as f64 * h * 1.2,
                (_, Some(f)) => crate::shx::advance(f, &r.text, h, 1.0),
                _ => arial_em(&r.text) * h / 0.716,
            }
        };
        let mut out = Layout { lines: vec![], texts: vec![] };
        for (row_i, row) in parse(&t.text).iter().enumerate() {
            let top = row_h / 2.0 - row_i as f64 * row_h;
            let bottom = top - row_h;
            let baseline = (top + bottom) / 2.0 - h / 2.0;
            let mut x = 0.0;
            for cell in row {
                let x0 = x;
                x += 2.0 * gap;
                for r in cell {
                    let w = width(r);
                    let shift = match &gdt {
                        Some(g) if r.gdt => ink(g, &r.text).0,
                        _ => 0.0,
                    };
                    let anchor = at(x - shift, baseline);
                    let prim = match (&gdt, &shx) {
                        (Some(g), _) if r.gdt => shx_prim(g, anchor, dir, h, &r.text),
                        _ if r.gdt => text_prim(anchor, dir, h, r.text.chars().map(gdt_char).collect(), ttf.clone()),
                        (_, Some(f)) => shx_prim(f, anchor, dir, h, &r.text),
                        _ => text_prim(anchor, dir, h, r.text.clone(), ttf.clone()),
                    };
                    out.texts.push(prim);
                    x += w;
                }
                x += 2.0 * gap;
                // Compartment: its left side, top and bottom (the right side is the
                // left side of the next one, or the end).
                out.lines.push([at(x0, bottom), at(x0, top)]);
                out.lines.push([at(x0, top), at(x, top)]);
                out.lines.push([at(x0, bottom), at(x, bottom)]);
            }
            if !row.is_empty() {
                out.lines.push([at(x, bottom), at(x, top)]);
            }
        }
        out
    }
}

fn shx_prim(font: &Arc<crate::shx::ShxFont>, anchor: Point2, dir: Vec2, h: f64, text: &str) -> Prim {
    Prim::Shx(Arc::new(ShxText {
        font: font.clone(),
        anchor,
        angle: dir.angle(),
        height: h,
        width_factor: 1.0,
        h_frac: 0.0,
        v_pos: TextVPos::Baseline,
        fit_width: None,
        text: text.to_string(),
        oblique: 0.0,
    }))
}

fn text_prim(anchor: Point2, dir: Vec2, h: f64, text: String, font: Option<Arc<str>>) -> Prim {
    Prim::Text { anchor, angle: dir.angle(), height: h, width_factor: 1.0, h_frac: 0.0, v_pos: TextVPos::Baseline, fit_width: None, text, font, oblique: 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compartments_and_symbols() {
        let rows = parse("{\\Fgdt;j}%%v{\\Fgdt;n}0.05{\\Fgdt;m}%%vA%%vB^J{\\Fgdt;u}%%v0.02");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len(), 4);
        assert_eq!(rows[0][1], vec![Run { text: "n".into(), gdt: true }, Run { text: "0.05".into(), gdt: false }, Run { text: "m".into(), gdt: true }]);
        assert_eq!(rows[0][2], vec![Run { text: "A".into(), gdt: false }]);
        assert_eq!(rows[1][1], vec![Run { text: "0.02".into(), gdt: false }]);
    }

    #[test]
    fn frame_follows_the_dimension_style() {
        let mut doc = Document::new();
        let mut st = crate::dimension::DimStyle::iso25("Standard");
        st.text_height = 2.5;
        st.text_gap = 0.625;
        st.scale = 1.0;
        doc.dim_styles.insert(st);
        let t = Tolerance { insert: Point2::new(0.0, 40.0), direction: Vec2::X, text: "A%%vB".into(), style: "Standard".into() };
        let l = doc.tolerance_layout(&t);
        // Rows h + 4 gap = 5 high, centred on the insertion point.
        let ys: Vec<f64> = l.lines.iter().flat_map(|s| [s[0].y, s[1].y]).collect();
        assert!((ys.iter().cloned().fold(f64::MIN, f64::max) - 42.5).abs() < 1e-9);
        assert!((ys.iter().cloned().fold(f64::MAX, f64::min) - 37.5).abs() < 1e-9);
        // Compartment of "A": its width plus 2 gap on each side (AutoCAD: 4.84).
        let xs: Vec<f64> = l.lines.iter().filter(|s| (s[0].x - s[1].x).abs() < 1e-12).map(|s| s[0].x).collect();
        assert!((xs[1] - xs[0] - 4.84).abs() < 0.05, "{xs:?}");
    }
}
