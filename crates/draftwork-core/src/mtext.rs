// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Multiline texts with stacked fractions (`\S`) and heights (`\H`), laid out as
//! AutoCAD lays them out (its numbers, measured on its exploded texts).

use crate::document::Document;
use crate::entity::{MText, Text};
use crate::geometry::TextFrame;
use draftwork_geom::{Point2, Vec2};

/// A piece of a line of a multiline text.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// Text of one height (`%%` codes kept).
    Text { text: String, height: f64 },
    /// A stacked fraction: `/` over a bar, `#` diagonal, `^` without bar (tolerance).
    Stack { num: String, den: String, kind: char, height: f64 },
}

/// A line: its pieces and the height in use where it starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub items: Vec<Item>,
    pub height: f64,
}

/// Whether a multiline text needs the run layout: stacked fractions or heights.
pub fn is_rich(value: &str) -> bool {
    value.contains("\\S") || value.contains("\\H")
}

/// The lines of a multiline text with their pieces; `height` is the text height.
pub fn parse(value: &str, height: f64) -> Vec<Line> {
    let chars: Vec<char> = value.chars().collect();
    let mut lines = vec![Line { items: vec![], height }];
    let mut scopes: Vec<f64> = vec![];
    let mut h = height;
    let mut text = String::new();
    let flush = |lines: &mut Vec<Line>, text: &mut String, h: f64| {
        if !text.is_empty() {
            lines.last_mut().unwrap().items.push(Item::Text { text: std::mem::take(text), height: h });
        }
    };
    // The argument of a code, up to its ';'.
    let arg = |i: usize| -> (String, usize) {
        let mut j = i;
        while j < chars.len() && chars[j] != ';' {
            j += 1;
        }
        (chars[i..j].iter().collect(), j + 1)
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '{' => {
                scopes.push(h);
                i += 1;
            }
            '}' => {
                flush(&mut lines, &mut text, h);
                h = scopes.pop().unwrap_or(height);
                i += 1;
            }
            '\\' if i + 1 < chars.len() => {
                let code = chars[i + 1];
                match code {
                    'P' | 'X' => {
                        flush(&mut lines, &mut text, h);
                        lines.push(Line { items: vec![], height: h });
                        i += 2;
                    }
                    '~' => {
                        text.push(' ');
                        i += 2;
                    }
                    '\\' | '{' | '}' => {
                        text.push(code);
                        i += 2;
                    }
                    'L' | 'l' | 'O' | 'o' | 'K' | 'k' => i += 2,
                    'U' if i + 2 < chars.len() && chars[i + 2] == '+' => {
                        let hex: String = chars.iter().skip(i + 3).take(4).collect();
                        if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                            text.push(ch);
                        }
                        i += 7;
                    }
                    'H' => {
                        let (a, next) = arg(i + 2);
                        let a = a.trim();
                        let v = a.trim_end_matches(['x', 'X']).trim().parse::<f64>().ok().filter(|v| *v > 0.0);
                        if let Some(v) = v {
                            flush(&mut lines, &mut text, h);
                            h = if a.ends_with(['x', 'X']) { h * v } else { v };
                        }
                        i = next;
                    }
                    'S' => {
                        let (a, next) = arg(i + 2);
                        flush(&mut lines, &mut text, h);
                        let at = a.find(['/', '#', '^']);
                        let item = match at {
                            Some(k) => {
                                let kind = a[k..].chars().next().unwrap();
                                let den = &a[k + 1..];
                                // AutoCAD writes spaces after '^'.
                                let den = if kind == '^' { den.trim_start() } else { den };
                                Item::Stack { num: a[..k].to_string(), den: den.to_string(), kind, height: h }
                            }
                            None => Item::Text { text: a, height: h },
                        };
                        lines.last_mut().unwrap().items.push(item);
                        i = next;
                    }
                    // Codes with an argument terminated by ';' (\f \F \C \c \Q \W \T \A \p)
                    _ => i = arg(i + 2).1,
                }
            }
            _ => {
                text.push(c);
                i += 1;
            }
        }
    }
    flush(&mut lines, &mut text, h);
    lines
}

/// A multiline text laid out: its texts (left aligned on their base line), the bars
/// of its fractions and its frame.
#[derive(Clone, Debug)]
pub struct Layout {
    pub texts: Vec<Text>,
    pub bars: Vec<[Point2; 2]>,
    pub frame: TextFrame,
}

/// Room of a text with the font of the style: its advance, and where its ink starts
/// and how wide it is.
struct Metrics {
    shx: Option<std::sync::Arc<crate::shx::ShxFont>>,
}

impl Metrics {
    fn advance(&self, s: &str, h: f64) -> f64 {
        let s = crate::text::decode_percent_codes(s);
        match &self.shx {
            Some(f) => crate::shx::advance(f, &s, h, 1.0),
            None => crate::tolerance::arial_em(&s) * h / ARIAL_CAP,
        }
    }

    /// Start and width of the ink of a text (AutoCAD stacks on the ink).
    fn ink(&self, s: &str, h: f64) -> (f64, f64) {
        let s = crate::text::decode_percent_codes(s);
        let adv = self.advance(&s, h);
        match &self.shx {
            Some(f) => {
                let (strokes, _) = crate::shx::layout(f, &s, h, 1.0);
                let xs = strokes.iter().flatten().map(|p| p.x);
                let lo = xs.clone().fold(f64::MAX, f64::min);
                let hi = xs.fold(f64::MIN, f64::max);
                if lo <= hi { (lo, hi - lo) } else { (0.0, adv) }
            }
            None => {
                // The side bearings of Arial ("1" is narrow and stands right).
                let em = h / ARIAL_CAP;
                let lsb = if s.starts_with('1') { 0.109 } else { 0.04 };
                let rsb = if s.ends_with('1') { 0.184 } else { 0.05 };
                if s.trim().is_empty() { (0.0, adv) } else { (lsb * em, (adv - (lsb + rsb) * em).max(0.0)) }
            }
        }
    }

    /// Top of the ink of digits, in heights (Arial digits stand out of the cap height).
    fn top(&self) -> f64 {
        if self.shx.is_some() { 1.0 } else { 1.004 }
    }
}

/// Cap height of Arial in em.
const ARIAL_CAP: f64 = 0.716;

impl Document {
    /// Layout of a multiline text with stacked fractions or heights (`None` for the
    /// others, drawn line by line).
    pub fn mtext_layout(&self, m: &MText) -> Option<Layout> {
        if !is_rich(&m.value) {
            return None;
        }
        let me = Metrics { shx: self.shx_of(&m.style) };
        let k = me.top();
        // Each line at its base line 0: texts (x, y, height, text), bars, ascent,
        // descent and width.
        struct Placed {
            texts: Vec<(f64, f64, f64, String)>,
            bars: Vec<[(f64, f64); 2]>,
            ascent: f64,
            descent: f64,
            width: f64,
        }
        let lines: Vec<Placed> = parse(&m.value, m.height)
            .into_iter()
            .map(|line| {
                let mut p = Placed { texts: vec![], bars: vec![], ascent: 0.0, descent: 0.0, width: 0.0 };
                let mut x = 0.0;
                // The space after a fraction, not counted at the end of the line.
                let mut trail = 0.0;
                let mut stacked = false;
                for item in &line.items {
                    match item {
                        Item::Text { text, height } => {
                            p.texts.push((x, 0.0, *height, text.clone()));
                            x += me.advance(text, *height);
                            trail = 0.0;
                            p.ascent = p.ascent.max(*height);
                            p.descent = p.descent.max(height / 3.0);
                        }
                        Item::Stack { num, den, kind, height: hs } => {
                            stacked = true;
                            trail = 0.0669 * hs;
                            let ((ln, wn), (ld, wd)) = (me.ink(num, *hs), me.ink(den, *hs));
                            let gap = 0.0669 * hs;
                            match kind {
                                '#' => {
                                    // Numerator raised to the top of the denominator,
                                    // a slash at 55° between them, 2 heights long.
                                    let y = k * hs;
                                    p.texts.push((x - ln, y, *hs, num.clone()));
                                    p.texts.push((x + wn + hs / 3.0 - ld, 0.0, *hs, den.clone()));
                                    let c = (x + wn + hs / 6.0, y);
                                    let d = Vec2::from_angle(55f64.to_radians()) * *hs;
                                    p.bars.push([(c.0 - d.x, c.1 - d.y), (c.0 + d.x, c.1 + d.y)]);
                                    x += wn + hs / 3.0 + wd + gap;
                                    p.ascent = p.ascent.max(2.0 * k * hs);
                                }
                                _ => {
                                    // Numerator over the denominator, a third of the
                                    // height between them; '/' centers them on a bar.
                                    let w = wn.max(wd);
                                    let y = k * hs + hs / 3.0;
                                    let (xn, xd) = if *kind == '/' { (x + (w - wn) / 2.0 - ln, x + (w - wd) / 2.0 - ld) } else { (x - ln, x - ld) };
                                    p.texts.push((xn, y, *hs, num.clone()));
                                    p.texts.push((xd, 0.0, *hs, den.clone()));
                                    if *kind == '/' {
                                        let yb = k * hs + hs / 6.0;
                                        p.bars.push([(x, yb), (x + w, yb)]);
                                    }
                                    x += w + gap;
                                    p.ascent = p.ascent.max(2.0 * k * hs + hs / 3.0);
                                }
                            }
                        }
                    }
                }
                if line.items.is_empty() {
                    p.ascent = line.height;
                    p.descent = line.height / 3.0;
                }
                // A line with a fraction has no descent (as AutoCAD spaces it).
                if stacked {
                    p.descent = 0.0;
                }
                p.texts.retain(|t| !t.3.is_empty());
                p.width = x - trail;
                p
            })
            .collect();
        // Base lines from the top: the descent of a line, the ascent of the next and
        // a third of the text height between them (5/3 heights for plain lines).
        let extra = m.height * crate::geometry::MTEXT_LINE_FACTOR * (m.line_spacing - 1.0);
        let mut base = vec![];
        let mut y = 0.0;
        for (i, l) in lines.iter().enumerate() {
            y -= if i == 0 { l.ascent } else { lines[i - 1].descent + l.ascent + m.height / 3.0 + extra };
            base.push(y);
        }
        let total = -y;
        let longest = lines.iter().map(|l| l.width).fold(0.0, f64::max);
        let a = m.attachment.clamp(1, 9) - 1;
        let h_frac = [0.0, 0.5, 1.0][(a % 3) as usize];
        let top = [0.0, total / 2.0, total][(a / 3) as usize];
        let dx = Vec2::from_angle(m.rotation);
        let up = dx.perp();
        let at = |x: f64, y: f64| m.insert + dx * x + up * y;
        let mut out = Layout { texts: vec![], bars: vec![], frame: crate::geometry::mtext_frame_sized(m, Some(longest)) };
        for (l, b) in lines.iter().zip(&base) {
            let shift = -h_frac * l.width;
            for (x, y, h, s) in &l.texts {
                let mut t = Text::new(at(x + shift, top + b + y), *h, s);
                t.rotation = m.rotation;
                t.style = m.style.clone();
                out.texts.push(t);
            }
            for [p, q] in &l.bars {
                out.bars.push([at(p.0 + shift, top + b + p.1), at(q.0 + shift, top + b + q.1)]);
            }
        }
        out.frame.height = total;
        let ox = [0.0, -out.frame.width / 2.0, -out.frame.width][(a % 3) as usize];
        out.frame.origin = at(ox, top - total);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_stacks_and_heights() {
        let lines = parse(r"AB{\H0.7x;\S1/2;}CD\PX\S+0.1^ -0.2;\H2.5;Y", 10.0);
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0].items,
            vec![
                Item::Text { text: "AB".into(), height: 10.0 },
                Item::Stack { num: "1".into(), den: "2".into(), kind: '/', height: 7.0 },
                Item::Text { text: "CD".into(), height: 10.0 },
            ]
        );
        assert_eq!(
            lines[1].items,
            vec![
                Item::Text { text: "X".into(), height: 10.0 },
                Item::Stack { num: "+0.1".into(), den: "-0.2".into(), kind: '^', height: 10.0 },
                Item::Text { text: "Y".into(), height: 2.5 },
            ]
        );
        assert!(!is_rich(r"{\fArial|b1;A}\PB"));
    }

    /// Stacked fractions where AutoCAD puts them (Arial, height 10: its exploded
    /// texts and lines).
    #[test]
    fn stacked_fractions_as_autocad() {
        let mut doc = Document::new();
        doc.text_styles.get_mut("Standard").unwrap().font = "arial.ttf".into();
        let mtext = |y: f64, a: u8, v: &str| MText { attachment: a, ..MText::new(Point2::new(0.0, y), 10.0, v) };
        let near = |a: f64, b: f64, tol: f64| assert!((a - b).abs() < tol, "{a} != {b}");
        let base = |l: &Layout, s: &str| l.texts.iter().find(|t| t.value == s).unwrap().insert;

        // AB\S1/2;CD: the bar after AB, the fraction full high, AB on the denominator.
        let l = doc.mtext_layout(&mtext(0.0, 1, r"AB\S1/2;CD")).unwrap();
        near(base(&l, "AB").y, -23.415, 0.05);
        near(base(&l, "1").y, -10.041, 0.05);
        near(l.bars[0][0].y, -11.708, 0.05);
        near(l.bars[0][0].x, 18.636, 0.3);
        near(l.bars[0][1].x - l.bars[0][0].x, 6.623, 0.3);
        near(base(&l, "CD").x, 25.928, 0.4);

        // 70% (as the editor writes it).
        let l = doc.mtext_layout(&mtext(0.0, 1, r"AB{\H0.7x;\S1/2;}CD")).unwrap();
        near(base(&l, "AB").y, -16.391, 0.05);
        near(base(&l, "1").y, -7.029, 0.05);
        assert_eq!(l.texts.iter().find(|t| t.value == "2").unwrap().height, 7.0);

        // Diagonal: the slash 2 heights long at 55°.
        let l = doc.mtext_layout(&mtext(0.0, 1, r"AB\S1#2;CD")).unwrap();
        near(base(&l, "AB").y, -20.082, 0.05);
        near(base(&l, "1").y, -10.041, 0.05);
        let [p, q] = l.bars[0];
        near(p.distance(q), 20.0, 1e-9);
        near((q - p).angle().to_degrees(), 55.0, 1e-9);
        near(p.midpoint(q).y, -10.041, 0.05);

        // A line with a fraction has no descent; the next one 4/3 heights below.
        let l = doc.mtext_layout(&mtext(0.0, 1, r"X\P\S1/2;\PY")).unwrap();
        near(base(&l, "X").y, -10.0, 1e-9);
        near(base(&l, "2").y, -40.082, 0.05);
        near(base(&l, "Y").y, -53.415, 0.05);
        near(l.frame.height, 53.415, 0.05);

        // Heights: the taller text sets the line.
        let l = doc.mtext_layout(&mtext(0.0, 1, r"AB\H2x;CD\PE")).unwrap();
        near(base(&l, "CD").y, -20.0, 0.4);
        near(base(&l, "E").y, -50.0, 0.4);

        // Middle center: the bar on the insertion point.
        let l = doc.mtext_layout(&mtext(0.0, 5, r"A\S1/2;")).unwrap();
        near(l.bars[0][0].y, 0.0, 0.05);
        near(base(&l, "A").y, -11.708, 0.05);
        near(l.bars[0][1].x, -base(&l, "A").x, 0.6);
    }
}
