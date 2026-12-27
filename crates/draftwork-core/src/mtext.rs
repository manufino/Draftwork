// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Multiline texts with their formatting (stacked fractions, heights, colors, fonts,
//! widths, tracking, obliquing, underline, overline, strikethrough), laid out as
//! AutoCAD lays them out (its numbers, measured on its exploded texts).

use crate::color::Color;
use crate::document::Document;
use crate::entity::{MText, Text};
use crate::geometry::TextFrame;
use draftwork_geom::{Point2, Vec2};
use std::sync::Arc;

/// The formatting in use at a point of a multiline text.
#[derive(Clone, Debug, PartialEq)]
pub struct Format {
    pub height: f64,
    /// `None`: the color of the text.
    pub color: Option<Color>,
    /// Font file (`timesbd.ttf`, `romans.shx`); `None`: that of the text style.
    pub font: Option<String>,
    /// The font as the text names it: a family of Windows (`Times New Roman`) or a
    /// font file (`romans.shx`).
    pub face: Option<String>,
    pub width: f64,
    /// Obliquing angle in degrees.
    pub oblique: f64,
    pub tracking: f64,
    pub underline: bool,
    pub overline: bool,
    pub strike: bool,
}

impl Format {
    fn new(height: f64) -> Self {
        Format { height, color: None, font: None, face: None, width: 1.0, oblique: 0.0, tracking: 1.0, underline: false, overline: false, strike: false }
    }
}

/// A piece of a line of a multiline text.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// Text of one format (`%%` codes kept).
    Text { text: String, format: Format },
    /// A stacked fraction: `/` over a bar, `#` diagonal, `^` without bar (tolerance).
    Stack { num: String, den: String, kind: char, format: Format },
}

/// A line: its pieces and the format in use where it starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub items: Vec<Item>,
    pub format: Format,
}

/// Whether a multiline text needs the run layout: its formatting changes along it.
pub fn is_rich(value: &str) -> bool {
    let b = value.as_bytes();
    b.windows(2).any(|w| w[0] == b'\\' && b"SHCcfFWQTLOK".contains(&w[1]))
}

/// The font file of a font family of Windows (`\f`), bold and italic.
pub fn font_file(family: &str, bold: bool, italic: bool) -> String {
    let f = family.trim().to_lowercase();
    let files: Option<[&str; 4]> = match f.as_str() {
        "arial" => Some(["arial", "arialbd", "ariali", "arialbi"]),
        "arial narrow" => Some(["arialn", "arialnb", "arialni", "arialnbi"]),
        "times new roman" => Some(["times", "timesbd", "timesi", "timesbi"]),
        "courier new" => Some(["cour", "courbd", "couri", "courbi"]),
        "calibri" => Some(["calibri", "calibrib", "calibrii", "calibriz"]),
        "verdana" => Some(["verdana", "verdanab", "verdanai", "verdanaz"]),
        "tahoma" => Some(["tahoma", "tahomabd", "tahoma", "tahomabd"]),
        "segoe ui" => Some(["segoeui", "segoeuib", "segoeuii", "segoeuiz"]),
        "century gothic" => Some(["gothic", "gothicb", "gothici", "gothicbi"]),
        "georgia" => Some(["georgia", "georgiab", "georgiai", "georgiaz"]),
        "trebuchet ms" => Some(["trebuc", "trebucbd", "trebucit", "trebucbi"]),
        "consolas" => Some(["consola", "consolab", "consolai", "consolaz"]),
        "isocpeur" => Some(["isocpeur", "isocpeur", "isocteur", "isocteur"]),
        "isocp" => Some(["isocp", "isocp", "isoct", "isoct"]),
        _ => None,
    };
    match files {
        Some(v) => format!("{}.ttf", v[bold as usize + 2 * italic as usize]),
        None => format!("{}.ttf", f.replace(' ', "")),
    }
}

/// The lines of a multiline text with their pieces; `height` is the text height.
pub fn parse(value: &str, height: f64) -> Vec<Line> {
    parse_from(value, Format::new(height))
}

/// The lines of a multiline text starting from the format `base` (the height,
/// width and obliquing of its style).
pub fn parse_from(value: &str, base: Format) -> Vec<Line> {
    let chars: Vec<char> = value.chars().collect();
    let mut lines = vec![Line { items: vec![], format: base.clone() }];
    let mut scopes: Vec<Format> = vec![];
    let mut f = base;
    let mut text = String::new();
    let flush = |lines: &mut Vec<Line>, text: &mut String, f: &Format| {
        if !text.is_empty() {
            lines.last_mut().unwrap().items.push(Item::Text { text: std::mem::take(text), format: f.clone() });
        }
    };
    // The argument of a code, up to its ';'.
    let arg = |i: usize| -> (String, usize) {
        let mut j = i;
        while j < chars.len() && chars[j] != ';' {
            j += 1;
        }
        (chars[i..j.min(chars.len())].iter().collect(), j + 1)
    };
    let num = |a: &str| a.trim().trim_end_matches(['x', 'X']).trim().parse::<f64>().ok();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '{' => {
                scopes.push(f.clone());
                i += 1;
            }
            '}' => {
                flush(&mut lines, &mut text, &f);
                if let Some(s) = scopes.pop() {
                    f = s;
                }
                i += 1;
            }
            '\\' if i + 1 < chars.len() => {
                let code = chars[i + 1];
                // A change of format: what was written so far keeps the old one.
                if "HCcfFWQTLlOoKk".contains(code) {
                    flush(&mut lines, &mut text, &f);
                }
                match code {
                    'P' | 'X' => {
                        flush(&mut lines, &mut text, &f);
                        lines.push(Line { items: vec![], format: f.clone() });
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
                    'L' | 'l' | 'O' | 'o' | 'K' | 'k' => {
                        let on = code.is_ascii_uppercase();
                        match code.to_ascii_uppercase() {
                            'L' => f.underline = on,
                            'O' => f.overline = on,
                            _ => f.strike = on,
                        }
                        i += 2;
                    }
                    'U' if i + 2 < chars.len() && chars[i + 2] == '+' => {
                        let hex: String = chars.iter().skip(i + 3).take(4).collect();
                        if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                            text.push(ch);
                        }
                        i += 7;
                    }
                    'S' => {
                        let (a, next) = arg(i + 2);
                        flush(&mut lines, &mut text, &f);
                        let item = match a.find(['/', '#', '^']) {
                            Some(k) => {
                                let kind = a[k..].chars().next().unwrap();
                                let den = &a[k + 1..];
                                // AutoCAD writes spaces after '^'.
                                let den = if kind == '^' { den.trim_start() } else { den };
                                Item::Stack { num: a[..k].to_string(), den: den.to_string(), kind, format: f.clone() }
                            }
                            None => Item::Text { text: a, format: f.clone() },
                        };
                        lines.last_mut().unwrap().items.push(item);
                        i = next;
                    }
                    _ => {
                        let (a, next) = arg(i + 2);
                        let relative = a.trim().ends_with(['x', 'X']);
                        match code {
                            'H' => {
                                if let Some(v) = num(&a).filter(|v| *v > 0.0) {
                                    f.height = if relative { f.height * v } else { v };
                                }
                            }
                            'W' => {
                                if let Some(v) = num(&a).filter(|v| *v > 0.0) {
                                    f.width = if relative { f.width * v } else { v };
                                }
                            }
                            'T' => {
                                if let Some(v) = num(&a).filter(|v| *v > 0.0) {
                                    f.tracking = if relative { f.tracking * v } else { v };
                                }
                            }
                            'Q' => f.oblique = num(&a).unwrap_or(0.0),
                            'C' => {
                                f.color = a.trim().parse::<u32>().ok().map(|n| match n {
                                    0 => Color::ByBlock,
                                    1..=255 => Color::Aci(n as u8),
                                    _ => Color::ByLayer,
                                })
                            }
                            // True color, blue in the high byte.
                            'c' => {
                                f.color = a.trim().parse::<u32>().ok().map(|n| Color::True(crate::color::Rgb(n as u8, (n >> 8) as u8, (n >> 16) as u8)))
                            }
                            'f' => {
                                let mut parts = a.split('|');
                                let family = parts.next().unwrap_or("").trim();
                                let (mut bold, mut italic) = (false, false);
                                for p in parts {
                                    bold |= p == "b1";
                                    italic |= p == "i1";
                                }
                                f.font = if family.is_empty() {
                                    None
                                } else if family.contains('.') {
                                    Some(family.to_lowercase())
                                } else {
                                    Some(font_file(family, bold, italic))
                                };
                                f.face = (!family.is_empty()).then(|| family.to_string());
                            }
                            'F' => {
                                let file = a.split('|').next().unwrap_or("").trim().to_lowercase();
                                f.font = if file.is_empty() {
                                    None
                                } else if file.contains('.') {
                                    Some(file)
                                } else {
                                    Some(format!("{file}.shx"))
                                };
                                f.face = f.font.clone();
                            }
                            // Other codes with an argument (\A \p \N...): not laid out.
                            _ => {}
                        }
                        i = next;
                    }
                }
            }
            _ => {
                text.push(c);
                i += 1;
            }
        }
    }
    flush(&mut lines, &mut text, &f);
    lines
}

/// The lines wrapped in a width as AutoCAD wraps them: at the spaces, a word wider
/// than the width alone on its line, the spaces where a line breaks dropped.
pub fn wrap(lines: Vec<Line>, width: f64, measure: impl Fn(&Item) -> f64) -> Vec<Line> {
    if width <= 0.0 {
        return lines;
    }
    let format_of = |i: &Item| match i {
        Item::Text { format, .. } | Item::Stack { format, .. } => format.clone(),
    };
    let mut out = vec![];
    for line in lines {
        // Words, runs of spaces and fractions, each with its format.
        let mut tokens: Vec<(Item, bool)> = vec![];
        for item in line.items {
            match item {
                Item::Text { text, format } => {
                    let (mut cur, mut space) = (String::new(), false);
                    for ch in text.chars() {
                        if !cur.is_empty() && (ch == ' ') != space {
                            tokens.push((Item::Text { text: std::mem::take(&mut cur), format: format.clone() }, space));
                        }
                        space = ch == ' ';
                        cur.push(ch);
                    }
                    if !cur.is_empty() {
                        tokens.push((Item::Text { text: cur, format }, space));
                    }
                }
                stack => tokens.push((stack, false)),
            }
        }
        let mut cur = Line { items: vec![], format: line.format };
        let (mut used, mut pending) = (0.0, 0.0);
        let mut spaces: Vec<Item> = vec![];
        for (item, space) in tokens {
            let w = measure(&item);
            if space {
                pending += w;
                spaces.push(item);
                continue;
            }
            if !cur.items.is_empty() && !spaces.is_empty() && used + pending + w > width + 1e-9 {
                let next = Line { items: vec![], format: format_of(&item) };
                out.push(std::mem::replace(&mut cur, next));
                (used, pending) = (0.0, 0.0);
                spaces.clear();
            }
            cur.items.append(&mut spaces);
            used += pending + w;
            pending = 0.0;
            cur.items.push(item);
        }
        cur.items.append(&mut spaces);
        out.push(cur);
    }
    // Texts of one format together again.
    for line in &mut out {
        let mut items: Vec<Item> = vec![];
        for item in line.items.drain(..) {
            match (items.last_mut(), item) {
                (Some(Item::Text { text, format }), Item::Text { text: t, format: f }) if *format == f => text.push_str(&t),
                (_, item) => items.push(item),
            }
        }
        line.items = items;
    }
    out
}

/// The font of a piece of a multiline text.
#[derive(Clone, Debug)]
pub enum Font {
    /// That of the text style.
    Style,
    Ttf(Arc<str>),
    Shx(Arc<crate::shx::ShxFont>),
}

/// A text of a laid out multiline text: placed on its base line, at the left
/// (`h_frac` 0) or at the center or right of its line.
#[derive(Clone, Debug)]
pub struct Piece {
    pub text: Text,
    pub h_frac: f64,
    pub font: Font,
    /// The font as the text names it and its file (see [`Format::face`]).
    pub face: Option<(String, String)>,
    pub color: Option<Color>,
    pub underline: bool,
    pub overline: bool,
    pub strike: bool,
}

/// A multiline text laid out: its texts, the bars of its fractions, its underlines,
/// overlines and strikethroughs (texts of their own when exploded) with their
/// colors, and its frame.
#[derive(Clone, Debug)]
pub struct Layout {
    pub pieces: Vec<Piece>,
    pub lines: Vec<([Point2; 2], Option<Color>)>,
    pub rules: Vec<([Point2; 2], Option<Color>)>,
    pub frame: TextFrame,
}

/// Room of a text with its font: its advance, and where its ink starts and how wide
/// it is.
struct Metrics<'a> {
    font: &'a Font,
    style_shx: Option<&'a Arc<crate::shx::ShxFont>>,
}

impl Metrics<'_> {
    fn shx(&self) -> Option<&Arc<crate::shx::ShxFont>> {
        match self.font {
            Font::Shx(f) => Some(f),
            Font::Ttf(_) => None,
            Font::Style => self.style_shx,
        }
    }

    fn advance(&self, s: &str, f: &Format) -> f64 {
        let s = crate::text::decode_percent_codes(s);
        let h = f.height;
        let adv = match self.shx() {
            Some(font) => crate::shx::advance(font, &s, h, 1.0),
            None => crate::tolerance::arial_em(&s) * h / ARIAL_CAP,
        };
        // Tracking: the same room added after each character (AutoCAD).
        adv * f.width + (f.tracking - 1.0) * 0.6166 * h * s.chars().count() as f64
    }

    /// Start and width of the ink of a text (AutoCAD stacks on the ink).
    fn ink(&self, s: &str, f: &Format) -> (f64, f64) {
        let s = crate::text::decode_percent_codes(s);
        let h = f.height;
        let adv = self.advance(&s, f);
        match self.shx() {
            Some(font) => {
                let (strokes, _) = crate::shx::layout(font, &s, h, f.width);
                let xs = strokes.iter().flatten().map(|p| p.x);
                let lo = xs.clone().fold(f64::MAX, f64::min);
                let hi = xs.fold(f64::MIN, f64::max);
                if lo <= hi { (lo, hi - lo) } else { (0.0, adv) }
            }
            None => {
                // The side bearings of Arial ("1" is narrow and stands right).
                let em = h / ARIAL_CAP * f.width;
                let lsb = if s.starts_with('1') { 0.109 } else { 0.04 };
                let rsb = if s.ends_with('1') { 0.184 } else { 0.05 };
                if s.trim().is_empty() { (0.0, adv) } else { (lsb * em, (adv - (lsb + rsb) * em).max(0.0)) }
            }
        }
    }

    /// Top of the ink of digits, in heights (Arial digits stand out of the cap height).
    fn top(&self) -> f64 {
        if self.shx().is_some() { 1.0 } else { 1.004 }
    }
}

/// Cap height of Arial in em.
const ARIAL_CAP: f64 = 0.716;

impl Document {
    /// Width factor and obliquing angle (radians) a multiline text takes from its
    /// style, as AutoCAD.
    pub fn mtext_style_look(&self, style: &str) -> (f64, f64) {
        match self.text_styles.get(style) {
            Some(st) => (if st.width_factor > 0.0 { st.width_factor } else { 1.0 }, st.oblique),
            None => (1.0, 0.0),
        }
    }

    /// The text styles of the pieces of a multiline text exploded, as AutoCAD gives
    /// them, and the styles to add for that. A piece in a font other than that of
    /// the style takes a style `MtXpl_<font>` (the name cut to 20 characters, then
    /// `_1`, `_2`... when the name is taken by another font file); the other pieces
    /// keep the style of the piece before them (AutoCAD does not go back).
    pub fn explode_styles(&self, m: &MText, l: &Layout) -> (Vec<String>, Vec<crate::style::TextStyle>) {
        let norm = |f: &str| {
            let f = f.trim().to_lowercase();
            let f = f.rsplit(['\\', '/']).next().unwrap_or(&f).to_string();
            if f.contains('.') { f } else { format!("{f}.shx") }
        };
        let style_file = self.text_styles.get(&m.style).map(|s| norm(&s.font)).unwrap_or_default();
        let mut added: Vec<crate::style::TextStyle> = vec![];
        let mut current = m.style.clone();
        let mut names = vec![];
        for p in &l.pieces {
            if let Some((face, file)) = &p.face {
                let regular = if face.contains('.') { norm(face) } else { font_file(face, false, false) };
                if regular != style_file {
                    let file = norm(file);
                    let base: String = format!("MtXpl_{}", face.replace([' ', '.'], "_")).chars().take(20).collect();
                    let mut k = 0;
                    current = loop {
                        let name = if k == 0 { base.clone() } else { format!("{base}_{k}") };
                        let taken = added.iter().find(|s| s.name.eq_ignore_ascii_case(&name)).or_else(|| self.text_styles.get(&name));
                        match taken.map(|s| norm(&s.font)) {
                            Some(f) if f == file => break name,
                            Some(_) => k += 1,
                            None => {
                                added.push(crate::style::TextStyle { name: name.clone(), font: file.clone(), ..crate::style::TextStyle::standard() });
                                break name;
                            }
                        }
                    };
                }
            }
            names.push(current.clone());
        }
        (names, added)
    }

    /// Layout of a multiline text whose formatting changes along it (`None` for the
    /// others, drawn line by line).
    pub fn mtext_layout(&self, m: &MText) -> Option<Layout> {
        let rich = is_rich(&m.value);
        if !rich && m.width <= 0.0 {
            return None;
        }
        let style_shx = self.shx_of(&m.style);
        let font_of = |f: &Format| -> Font {
            match &f.font {
                None => Font::Style,
                Some(name) if name.ends_with(".shx") => crate::shx::font(name).map(Font::Shx).unwrap_or(Font::Style),
                Some(name) => Font::Ttf(Arc::from(name.as_str())),
            }
        };
        // Lines wrapped in the width of the text; plain texts that need no wrapping
        // are drawn line by line.
        let (width, oblique) = self.mtext_style_look(&m.style);
        let base = Format { width, oblique: oblique.to_degrees(), ..Format::new(m.height) };
        let parsed = parse_from(&m.value, base);
        let count = parsed.len();
        let parsed = wrap(parsed, m.width, |item| {
            let font = match item {
                Item::Text { format, .. } | Item::Stack { format, .. } => font_of(format),
            };
            let me = Metrics { font: &font, style_shx: style_shx.as_ref() };
            match item {
                Item::Text { text, format } => me.advance(text, format),
                Item::Stack { num, den, kind, format } => {
                    let (wn, wd) = (me.ink(num, format).1, me.ink(den, format).1);
                    let hs = format.height;
                    if *kind == '#' { wn + hs / 3.0 + wd } else { wn.max(wd) }
                }
            }
        });
        if !rich && parsed.len() == count {
            return None;
        }
        // Each line at its base line 0: texts (x, y, text, format, font, whole line),
        // lines, ascent, descent and width.
        struct Placed {
            texts: Vec<(f64, f64, String, Format, Font)>,
            lines: Vec<([(f64, f64); 2], Option<Color>)>,
            rules: Vec<([(f64, f64); 2], Option<Color>)>,
            ascent: f64,
            descent: f64,
            width: f64,
            /// One plain text: placed by the renderer on its own width.
            single: bool,
        }
        let lines: Vec<Placed> = parsed
            .into_iter()
            .map(|line| {
                let mut p = Placed { texts: vec![], lines: vec![], rules: vec![], ascent: 0.0, descent: 0.0, width: 0.0, single: false };
                let mut x = 0.0;
                // The space after a fraction, not counted at the end of the line.
                let mut trail = 0.0;
                let mut stacked = false;
                for item in &line.items {
                    match item {
                        Item::Text { text, format: f } => {
                            let font = font_of(f);
                            let w = Metrics { font: &font, style_shx: style_shx.as_ref() }.advance(text, f);
                            let h = f.height;
                            // Underline, overline and strikethrough, along the text.
                            for (on, y) in [(f.underline, -0.2 * h), (f.overline, 1.2 * h), (f.strike, 0.5 * h)] {
                                if on {
                                    p.rules.push(([(x, y), (x + w, y)], f.color));
                                }
                            }
                            p.texts.push((x, 0.0, text.clone(), f.clone(), font));
                            x += w;
                            trail = 0.0;
                            p.ascent = p.ascent.max(if f.overline { 1.2 * h } else { h });
                            p.descent = p.descent.max(h / 3.0);
                        }
                        Item::Stack { num, den, kind, format: f } => {
                            stacked = true;
                            let font = font_of(f);
                            let me = Metrics { font: &font, style_shx: style_shx.as_ref() };
                            let (k, hs) = (me.top(), f.height);
                            let ((ln, wn), (ld, wd)) = (me.ink(num, f), me.ink(den, f));
                            let gap = 0.0669 * hs;
                            trail = gap;
                            match kind {
                                '#' => {
                                    // Numerator raised to the top of the denominator,
                                    // a slash at 55° between them, 2 heights long.
                                    let y = k * hs;
                                    p.texts.push((x - ln, y, num.clone(), f.clone(), font.clone()));
                                    p.texts.push((x + wn + hs / 3.0 - ld, 0.0, den.clone(), f.clone(), font));
                                    let c = (x + wn + hs / 6.0, y);
                                    let d = Vec2::from_angle(55f64.to_radians()) * hs;
                                    p.lines.push(([(c.0 - d.x, c.1 - d.y), (c.0 + d.x, c.1 + d.y)], f.color));
                                    x += wn + hs / 3.0 + wd + gap;
                                    p.ascent = p.ascent.max(2.0 * k * hs);
                                }
                                _ => {
                                    // Numerator over the denominator, a third of the
                                    // height between them; '/' centers them on a bar.
                                    let w = wn.max(wd);
                                    let y = k * hs + hs / 3.0;
                                    let (xn, xd) = if *kind == '/' { (x + (w - wn) / 2.0 - ln, x + (w - wd) / 2.0 - ld) } else { (x - ln, x - ld) };
                                    p.texts.push((xn, y, num.clone(), f.clone(), font.clone()));
                                    p.texts.push((xd, 0.0, den.clone(), f.clone(), font));
                                    if *kind == '/' {
                                        let yb = k * hs + hs / 6.0;
                                        p.lines.push(([(x, yb), (x + w, yb)], f.color));
                                    }
                                    x += w + gap;
                                    p.ascent = p.ascent.max(2.0 * k * hs + hs / 3.0);
                                }
                            }
                        }
                    }
                }
                if line.items.is_empty() {
                    p.ascent = line.format.height;
                    p.descent = line.format.height / 3.0;
                }
                // A line with a fraction has no descent (as AutoCAD spaces it).
                if stacked {
                    p.descent = 0.0;
                }
                p.texts.retain(|t| !t.2.is_empty());
                p.width = x - trail;
                p.single = p.texts.len() == 1 && p.rules.is_empty() && p.texts[0].3.tracking == 1.0;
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
        let mut out = Layout { pieces: vec![], lines: vec![], rules: vec![], frame: crate::geometry::mtext_frame_sized(m, Some(longest)) };
        for (l, b) in lines.into_iter().zip(&base) {
            let shift = -h_frac * l.width;
            let single = l.single;
            for (x, y, s, f, font) in l.texts {
                let (x, frac) = if single { (x, h_frac) } else { (x + shift, 0.0) };
                let mut t = Text::new(at(x, top + b + y), f.height, &s);
                t.rotation = m.rotation;
                t.style = m.style.clone();
                t.width_factor = f.width;
                t.oblique = f.oblique.to_radians();
                let face = f.face.clone().zip(f.font.clone());
                out.pieces.push(Piece { text: t, h_frac: frac, font, face, color: f.color, underline: f.underline, overline: f.overline, strike: f.strike });
            }
            let place = |v: Vec<([(f64, f64); 2], Option<Color>)>| v.into_iter().map(|([p, q], c)| ([at(p.0 + shift, top + b + p.1), at(q.0 + shift, top + b + q.1)], c)).collect::<Vec<_>>();
            out.lines.extend(place(l.lines));
            out.rules.extend(place(l.rules));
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

    fn items(l: &Line) -> Vec<(String, f64)> {
        l.items
            .iter()
            .map(|i| match i {
                Item::Text { text, format } => (text.clone(), format.height),
                Item::Stack { num, den, kind, format } => (format!("{num}{kind}{den}"), format.height),
            })
            .collect()
    }

    #[test]
    fn parse_stacks_and_heights() {
        let lines = parse(r"AB{\H0.7x;\S1/2;}CD\PX\S+0.1^ -0.2;\H2.5;Y", 10.0);
        assert_eq!(lines.len(), 2);
        assert_eq!(items(&lines[0]), vec![("AB".into(), 10.0), ("1/2".into(), 7.0), ("CD".into(), 10.0)]);
        assert_eq!(items(&lines[1]), vec![("X".into(), 10.0), ("+0.1^-0.2".into(), 10.0), ("Y".into(), 2.5)]);
        assert!(!is_rich(r"A\PB\~C"));
    }

    /// Colors (true colors with blue in the high byte, as AutoCAD reads them), fonts,
    /// widths, tracking, obliquing and lines, each in its scope.
    #[test]
    fn parse_formats() {
        let lines = parse(r"A\C1;B\c255;C{\fTimes New Roman|b1|i0|c0|p18;\W2;\Q15;\T1.5;\LD}E{\Fromans;F}", 10.0);
        let f: Vec<(String, Format)> = lines[0]
            .items
            .iter()
            .map(|i| match i {
                Item::Text { text, format } => (text.clone(), format.clone()),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(f.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["A", "B", "C", "D", "E", "F"]);
        assert_eq!(f[0].1.color, None);
        assert_eq!(f[1].1.color, Some(Color::Aci(1)));
        assert_eq!(f[2].1.color, Some(Color::True(crate::color::Rgb(255, 0, 0))));
        let d = &f[3].1;
        assert_eq!((d.font.as_deref(), d.width, d.oblique, d.tracking, d.underline), (Some("timesbd.ttf"), 2.0, 15.0, 1.5, true));
        // Back to the format before the braces.
        assert_eq!((f[4].1.font.as_deref(), f[4].1.width, f[4].1.underline), (None, 1.0, false));
        assert_eq!(f[5].1.font.as_deref(), Some("romans.shx"));
        assert_eq!(font_file("Arial", false, true), "ariali.ttf");
    }

    /// Stacked fractions where AutoCAD puts them (Arial, height 10: its exploded
    /// texts and lines).
    #[test]
    fn stacked_fractions_as_autocad() {
        let mut doc = Document::new();
        doc.text_styles.get_mut("Standard").unwrap().font = "arial.ttf".into();
        let mtext = |y: f64, a: u8, v: &str| MText { attachment: a, ..MText::new(Point2::new(0.0, y), 10.0, v) };
        let near = |a: f64, b: f64, tol: f64| assert!((a - b).abs() < tol, "{a} != {b}");
        let base = |l: &Layout, s: &str| l.pieces.iter().find(|p| p.text.value == s).unwrap().text.insert;
        let bar = |l: &Layout| l.lines[0].0;

        // AB\S1/2;CD: the bar after AB, the fraction full high, AB on the denominator.
        let l = doc.mtext_layout(&mtext(0.0, 1, r"AB\S1/2;CD")).unwrap();
        near(base(&l, "AB").y, -23.415, 0.05);
        near(base(&l, "1").y, -10.041, 0.05);
        near(bar(&l)[0].y, -11.708, 0.05);
        near(bar(&l)[0].x, 18.636, 0.3);
        near(bar(&l)[1].x - bar(&l)[0].x, 6.623, 0.3);
        near(base(&l, "CD").x, 25.928, 0.4);

        // 70% (as the editor writes it).
        let l = doc.mtext_layout(&mtext(0.0, 1, r"AB{\H0.7x;\S1/2;}CD")).unwrap();
        near(base(&l, "AB").y, -16.391, 0.05);
        near(base(&l, "1").y, -7.029, 0.05);
        assert_eq!(l.pieces.iter().find(|p| p.text.value == "2").unwrap().text.height, 7.0);

        // Diagonal: the slash 2 heights long at 55°.
        let l = doc.mtext_layout(&mtext(0.0, 1, r"AB\S1#2;CD")).unwrap();
        near(base(&l, "AB").y, -20.082, 0.05);
        near(base(&l, "1").y, -10.041, 0.05);
        let [p, q] = bar(&l);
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
        near(bar(&l)[0].y, 0.0, 0.05);
        near(base(&l, "A").y, -11.708, 0.05);
        near(bar(&l)[1].x, -base(&l, "A").x, 0.6);
    }

    /// A multiline text takes the width and obliquing of its style, as AutoCAD
    /// explodes it; `\W` and `\Q` change them.
    #[test]
    fn style_width_and_obliquing() {
        let mut doc = Document::new();
        let st = doc.text_styles.get_mut("Standard").unwrap();
        st.font = "arial.ttf".into();
        st.width_factor = 1.5;
        st.oblique = 20f64.to_radians();
        let l = doc.mtext_layout(&MText::new(Point2::ZERO, 10.0, r"Abc\P{\W1;\Q0;Def}")).unwrap();
        let t = |s: &str| l.pieces.iter().find(|p| p.text.value == s).unwrap().text.clone();
        assert_eq!((t("Abc").width_factor, t("Abc").oblique), (1.5, 20f64.to_radians()));
        assert_eq!((t("Def").width_factor, t("Def").oblique), (1.0, 0.0));
        // Plain texts too, drawn line by line.
        let mut items = vec![];
        doc.draw_items(&crate::entity::Entity::new(MText::new(Point2::ZERO, 10.0, "Abc")), 0.01, &mut items);
        assert!(items.iter().any(|i| matches!(i.prim, crate::render::Prim::Text { width_factor, oblique, .. } if width_factor == 1.5 && oblique == 20f64.to_radians())));
    }

    /// The styles of the texts of exploded multiline texts, as AutoCAD 2022 makes
    /// them (style OB with arial.ttf).
    #[test]
    fn explode_styles_as_autocad() {
        let mut doc = Document::new();
        doc.text_styles.insert(crate::style::TextStyle { name: "OB".into(), ..crate::style::TextStyle::standard() });
        let mut run = |v: &str| {
            let m = MText { style: "OB".into(), ..MText::new(Point2::ZERO, 10.0, v) };
            let l = doc.mtext_layout(&m).unwrap();
            let (names, added) = doc.explode_styles(&m, &l);
            for s in added {
                doc.text_styles.insert(s);
            }
            l.pieces.iter().zip(names).map(|(p, n)| format!("{}:{n}", p.text.value)).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(run(r"A{\fTimes New Roman|b1|i0|c0|p18;B}C"), "A:OB B:MtXpl_Times_New_Roma C:MtXpl_Times_New_Roma");
        assert_eq!(
            run(r"{\fTimes New Roman|b0|i0|c0|p18;A}{\fTimes New Roman|b1|i0|c0|p18;B}{\fCourier New|b0|i0|c0|p18;C}\PD"),
            "A:MtXpl_Times_New_Roma_1 B:MtXpl_Times_New_Roma C:MtXpl_Courier_New D:MtXpl_Courier_New"
        );
        assert_eq!(run(r"{\Ftxt;A}{\Fromans.shx;B}{\fArial|b1|i0|c0|p34;C}D"), "A:MtXpl_txt_shx B:MtXpl_romans_shx C:MtXpl_romans_shx D:MtXpl_romans_shx");
        let font = |n: &str| doc.text_styles.get(n).unwrap().font.clone();
        assert_eq!((font("MtXpl_Times_New_Roma"), font("MtXpl_Times_New_Roma_1"), font("MtXpl_Courier_New")), ("timesbd.ttf".into(), "times.ttf".into(), "cour.ttf".into()));
        assert_eq!((font("MtXpl_txt_shx"), font("MtXpl_romans_shx")), ("txt.shx".into(), "romans.shx".into()));
    }

    /// Lines wrapped in the width as AutoCAD wraps them (Arial, height 10).
    #[test]
    fn wrapped_as_autocad() {
        let mut doc = Document::new();
        doc.text_styles.get_mut("Standard").unwrap().font = "arial.ttf".into();
        let lines = |w: f64, a: u8, v: &str| {
            let m = MText { width: w, attachment: a, ..MText::new(Point2::ZERO, 10.0, v) };
            doc.mtext_layout(&m).map(|l| l.pieces.iter().map(|p| (p.text.value.clone(), p.text.insert.y.round())).collect::<Vec<_>>())
        };
        let words = |v: Vec<(String, f64)>| v.into_iter().map(|p| p.0).collect::<Vec<_>>();
        assert_eq!(words(lines(60.0, 1, "ONE TWO THREE FOUR FIVE SIX").unwrap()), ["ONE", "TWO", "THREE", "FOUR", "FIVE SIX"]);
        assert_eq!(lines(60.0, 1, "ONE TWO THREE").unwrap()[2].1, -43.0);
        // A word wider than the width stays whole.
        assert_eq!(words(lines(30.0, 1, "ABCDEFGHIJ KL").unwrap()), ["ABCDEFGHIJ", "KL"]);
        // A fraction stays with its word; the rest goes on.
        assert_eq!(words(lines(45.0, 1, r"AB\S1/2;CD EF GH").unwrap()), ["AB", "1", "2", "CD", "EF GH"]);
        // Plain texts that fit are drawn line by line.
        assert!(lines(200.0, 1, "ONE TWO").is_none());
    }

    /// Widths and tracking move what follows as in AutoCAD (Arial, height 10).
    #[test]
    fn widths_and_tracking_as_autocad() {
        let mut doc = Document::new();
        doc.text_styles.get_mut("Standard").unwrap().font = "arial.ttf".into();
        let at = |v: &str, s: &str| {
            let l = doc.mtext_layout(&MText::new(Point2::ZERO, 10.0, v)).unwrap();
            l.pieces.iter().find(|p| p.text.value == s).unwrap().text.insert.x
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 0.3, "{a} != {b}");
        // AutoCAD: D at 48.151, 41.078, 53.411; B at 9.338.
        let b = at(r"A\W2;BC\W1;D", "BC");
        near(at(r"A\W2;BC\W1;D", "D") - b, 48.151 - 9.338);
        near(at(r"A\T2;BC\T1;D", "D") - b, 41.078 - 9.338);
        near(at(r"A\T3;BC\T1;D", "D") - b, 53.411 - 9.338);
        near(at(r"A\H5;\T2;BC\T1;D", "D") - b, 25.208 - 9.338);
    }
}
