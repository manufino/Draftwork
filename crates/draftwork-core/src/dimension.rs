// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Native dimensions: dimension styles and generation of the dimension geometry.
//!
//! As in AutoCAD, the visible geometry of a dimension (extension lines, dimension
//! line, arrows, text) is stored in an anonymous `*D` block referenced by the
//! DIMENSION entity, so it renders and round-trips through DXF/DWG unchanged.

use crate::document::{Block, Document};
use crate::entity::*;
use crate::style::Named;
use crate::Color;
use draftwork_geom::{Point2, Vec2, ccw_sweep, normalize_angle, rad_to_deg};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// The arrowheads of AutoCAD: the name of their block ("" for the closed filled one,
/// drawn without a block) and their English name.
pub const ARROWS: [(&str, &str); 20] = [
    ("", "Closed filled"),
    ("_ClosedBlank", "Closed blank"),
    ("_Closed", "Closed"),
    ("_Dot", "Dot"),
    ("_ArchTick", "Architectural tick"),
    ("_Oblique", "Oblique"),
    ("_Open", "Open arrow"),
    ("_Origin", "Origin indicator"),
    ("_Origin2", "Origin indicator 2"),
    ("_Open90", "Right angle"),
    ("_Open30", "Open 30"),
    ("_DotSmall", "Dot small"),
    ("_DotBlank", "Dot blank"),
    ("_Small", "Dot small blank"),
    ("_BoxBlank", "Box"),
    ("_BoxFilled", "Box filled"),
    ("_DatumBlank", "Datum triangle"),
    ("_DatumFilled", "Datum triangle filled"),
    ("_Integral", "Integral"),
    ("_None", "None"),
];

/// The name of an arrowhead as AutoCAD names its block (`DOT`, `_dot` → `_Dot`); other
/// names (blocks of the drawing) as they are.
pub fn arrow_name(name: &str) -> String {
    let n = name.trim();
    let bare = n.trim_start_matches('_');
    if bare.is_empty() || bare.eq_ignore_ascii_case("ClosedFilled") || n == "." {
        return String::new();
    }
    ARROWS.iter().find(|a| a.0.len() > 1 && a.0[1..].eq_ignore_ascii_case(bare)).map_or_else(|| n.to_string(), |a| a.0.to_string())
}

/// The name of an arrowhead in the current language (a block of the drawing by its name).
pub fn arrow_label(name: &str) -> String {
    match ARROWS.iter().find(|a| a.0 == name) {
        Some(a) => draftwork_i18n::tr(a.1).to_string(),
        None => name.to_string(),
    }
}

/// The block of an arrowhead of AutoCAD, as AutoCAD defines it: one unit long, its
/// tip at the origin, pointing along X (the line it ends comes from -X).
pub fn arrow_block(name: &str) -> Option<Vec<EntityKind>> {
    let p = Point2::new;
    let line = |a: (f64, f64), b: (f64, f64)| EntityKind::Line(Line::new(p(a.0, a.1), p(b.0, b.1)));
    let circle = |r: f64| EntityKind::Circle(Circle { center: Point2::ZERO, radius: r });
    let dot = |r: f64| {
        EntityKind::Polyline(Polyline {
            vertices: [-r, r].iter().map(|x| PolyVertex { pos: p(*x, 0.0), bulge: 1.0, start_width: 2.0 * r, end_width: 2.0 * r }).collect(),
            closed: true,
            frame: None,
        })
    };
    let solid = |a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)| EntityKind::Solid(Solid { points: [p(a.0, a.1), p(b.0, b.1), p(c.0, c.1), p(d.0, d.1)] });
    let w = 1.0 / 6.0;
    let t = 0.577_350_27;
    Some(match name {
        "_ClosedBlank" => vec![line((-1.0, w), (0.0, 0.0)), line((0.0, 0.0), (-1.0, -w)), line((-1.0, w), (-1.0, -w))],
        "_Closed" => vec![line((-1.0, w), (0.0, 0.0)), line((0.0, 0.0), (-1.0, -w)), line((-1.0, w), (-1.0, -w)), line((0.0, 0.0), (-1.0, 0.0))],
        "_Dot" => vec![dot(0.25), line((-0.5, 0.0), (-1.0, 0.0))],
        "_ArchTick" => vec![EntityKind::Polyline(Polyline {
            vertices: vec![PolyVertex { pos: p(-0.5, -0.5), bulge: 0.0, start_width: 0.15, end_width: 0.15 }, PolyVertex { pos: p(0.5, 0.5), bulge: 0.0, start_width: 0.15, end_width: 0.15 }],
            closed: false,
            frame: None,
        })],
        "_Oblique" => vec![line((-0.5, -0.5), (0.5, 0.5))],
        "_Open" => vec![line((-1.0, w), (0.0, 0.0)), line((-1.0, -w), (0.0, 0.0)), line((0.0, 0.0), (-1.0, 0.0))],
        "_Origin" => vec![circle(0.5), line((0.0, 0.0), (-1.0, 0.0))],
        "_Origin2" => vec![circle(0.5), circle(0.25), line((-0.5, 0.0), (-1.0, 0.0))],
        "_Open90" => vec![line((-0.5, 0.5), (0.0, 0.0)), line((0.0, 0.0), (-0.5, -0.5)), line((0.0, 0.0), (-1.0, 0.0))],
        "_Open30" => vec![line((-1.0, 0.267_949_19), (0.0, 0.0)), line((0.0, 0.0), (-1.0, -0.267_949_19)), line((0.0, 0.0), (-1.0, 0.0))],
        "_DotSmall" => vec![dot(0.0625)],
        "_DotBlank" => vec![circle(0.5), line((-0.5, 0.0), (-1.0, 0.0))],
        "_Small" => vec![circle(0.25)],
        "_BoxBlank" => vec![
            line((-0.5, -0.5), (0.5, -0.5)),
            line((0.5, -0.5), (0.5, 0.5)),
            line((0.5, 0.5), (-0.5, 0.5)),
            line((-0.5, 0.5), (-0.5, -0.5)),
            line((-0.5, 0.0), (-1.0, 0.0)),
        ],
        "_BoxFilled" => vec![solid((-0.5, 0.5), (0.5, 0.5), (-0.5, -0.5), (0.5, -0.5)), line((-0.5, 0.0), (-1.0, 0.0))],
        "_DatumBlank" => vec![line((0.0, t), (-1.0, 0.0)), line((-1.0, 0.0), (0.0, -t)), line((0.0, -t), (0.0, t))],
        "_DatumFilled" => vec![solid((0.0, t), (-1.0, 0.0), (0.0, -t), (0.0, -t))],
        "_Integral" => vec![
            EntityKind::Arc(Arc { center: p(0.444_888_02, -0.091_334_63), radius: 0.454_166_67, start_angle: 102f64.to_radians(), end_angle: 168f64.to_radians() }),
            EntityKind::Arc(Arc { center: p(-0.444_888_02, 0.091_334_63), radius: 0.454_166_67, start_angle: 282f64.to_radians(), end_angle: 348f64.to_radians() }),
        ],
        "_None" => vec![],
        _ => return None,
    })
}

/// Format of the linear measurements (DIMLUNIT / DIMALTU).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LinearUnit {
    /// 1.2500E+01
    Scientific,
    /// 12.50
    #[default]
    Decimal,
    /// Feet and decimal inches: 1'-0.50"
    Engineering,
    /// Feet and fractional inches: 1'-0 1/2"
    Architectural,
    /// 12 1/2
    Fractional,
    /// Decimal with the Windows settings (written as decimal).
    Windows,
}

impl LinearUnit {
    pub const ALL: [LinearUnit; 5] = [LinearUnit::Scientific, LinearUnit::Decimal, LinearUnit::Engineering, LinearUnit::Architectural, LinearUnit::Fractional];

    /// DXF / DWG value (DIMLUNIT, DIMALTU).
    pub fn code(self) -> i64 {
        match self {
            LinearUnit::Scientific => 1,
            LinearUnit::Decimal => 2,
            LinearUnit::Engineering => 3,
            LinearUnit::Architectural => 4,
            LinearUnit::Fractional => 5,
            LinearUnit::Windows => 6,
        }
    }

    pub fn from_code(c: i64) -> Self {
        match c {
            1 => LinearUnit::Scientific,
            3 => LinearUnit::Engineering,
            4 => LinearUnit::Architectural,
            5 => LinearUnit::Fractional,
            6 => LinearUnit::Windows,
            _ => LinearUnit::Decimal,
        }
    }

    /// Name in the current language.
    pub fn label(self) -> &'static str {
        draftwork_i18n::tr(match self {
            LinearUnit::Scientific => "Scientific",
            LinearUnit::Decimal | LinearUnit::Windows => "Decimal",
            LinearUnit::Engineering => "Engineering",
            LinearUnit::Architectural => "Architectural",
            LinearUnit::Fractional => "Fractional",
        })
    }

    /// Precision shown by a number of decimals: fractions use 1/2^n.
    pub fn uses_fractions(self) -> bool {
        matches!(self, LinearUnit::Architectural | LinearUnit::Fractional)
    }
}

/// Format of the angular measurements (DIMAUNIT).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AngleUnit {
    /// 45.5°
    #[default]
    Degrees,
    /// 45°30'
    DegMinSec,
    /// 50.6g
    Gradians,
    /// 0.79r
    Radians,
}

impl AngleUnit {
    pub const ALL: [AngleUnit; 4] = [AngleUnit::Degrees, AngleUnit::DegMinSec, AngleUnit::Gradians, AngleUnit::Radians];

    pub fn code(self) -> i64 {
        match self {
            AngleUnit::Degrees => 0,
            AngleUnit::DegMinSec => 1,
            AngleUnit::Gradians => 2,
            AngleUnit::Radians => 3,
        }
    }

    pub fn from_code(c: i64) -> Self {
        match c {
            1 => AngleUnit::DegMinSec,
            2 => AngleUnit::Gradians,
            3 => AngleUnit::Radians,
            _ => AngleUnit::Degrees,
        }
    }

    pub fn label(self) -> &'static str {
        draftwork_i18n::tr(match self {
            AngleUnit::Degrees => "Decimal degrees",
            AngleUnit::DegMinSec => "Degrees minutes seconds",
            AngleUnit::Gradians => "Gradians",
            AngleUnit::Radians => "Radians",
        })
    }
}

/// A number with `decimals` decimals, the zero suppression of DIMZIN (4: leading,
/// 8: trailing zeros) and the decimal separator.
fn decimal(v: f64, decimals: usize, zin: u8, sep: char) -> String {
    let mut s = format!("{:.*}", decimals.min(12), v);
    if zin & 8 != 0 && s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if zin & 4 != 0 {
        if let Some(r) = s.strip_prefix("0.") {
            s = format!(".{r}");
        } else if let Some(r) = s.strip_prefix("-0.") {
            s = format!("-.{r}");
        }
    }
    if s == "-0" || s.chars().all(|c| c == '-' || c == '0' || c == '.') && s.starts_with('-') {
        s.remove(0);
    }
    s.replace('.', &sep.to_string())
}

/// `v` as a whole number and a fraction with denominator 2^`precision` (reduced):
/// "12", "12 1/2", "1/4".
fn fraction(v: f64, precision: usize) -> String {
    let den = 1i64 << precision.min(8);
    let total = (v.abs() * den as f64).round() as i64;
    let (whole, mut num) = (total / den, total % den);
    let mut d = den;
    while num != 0 && num % 2 == 0 {
        num /= 2;
        d /= 2;
    }
    let sign = if v < 0.0 && total != 0 { "-" } else { "" };
    match (whole, num) {
        (w, 0) => format!("{sign}{w}"),
        (0, n) => format!("{sign}{n}/{d}"),
        (w, n) => format!("{sign}{w} {n}/{d}"),
    }
}

/// A length in inches as feet and inches ("2'-3 1/2\""), the inches as a fraction
/// (architectural) or a decimal (engineering), with the feet/inches zero suppression
/// of DIMZIN (bits 0 and 1).
fn feet_inches(v: f64, decimals: usize, zin: u8, sep: char, frac: bool) -> String {
    let neg = v < 0.0;
    let a = v.abs();
    // Rounded to the precision first, so that 11.999" becomes 1'.
    let step = if frac { 1.0 / (1u64 << decimals.min(8)) as f64 } else { 10f64.powi(-(decimals.min(12) as i32)) };
    let a = (a / step).round() * step;
    let mut feet = (a / 12.0).floor();
    let mut inches = a - feet * 12.0;
    if inches > 12.0 - step / 2.0 {
        feet += 1.0;
        inches = 0.0;
    }
    let inch_text = if frac { fraction(inches, decimals) } else { decimal(inches, decimals, zin & 12, sep) };
    let zero_inches = inches.abs() < step / 2.0;
    let mode = zin & 3;
    let show_feet = feet != 0.0 || mode == 1 || mode == 2;
    let show_inches = !zero_inches || mode == 1 || mode == 3 || feet == 0.0;
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    if show_feet {
        s.push_str(&format!("{}'", feet as i64));
        if show_inches {
            s.push('-');
        }
    }
    if show_inches {
        // After the feet, less than an inch keeps its 0: 1'-0 3/4" (as AutoCAD writes it).
        let whole = if frac && show_feet && inch_text.contains('/') && !inch_text.contains(' ') { "0 " } else { "" };
        s.push_str(&format!("{whole}{inch_text}\""));
    }
    s
}

/// Dimension style (subset of the AutoCAD DIMSTYLE variables).
#[derive(Clone, Debug, PartialEq)]
pub struct DimStyle {
    pub name: String,
    /// DIMTXT
    pub text_height: f64,
    /// DIMASZ
    pub arrow_size: f64,
    /// DIMEXO: gap between the object and the extension line.
    pub ext_offset: f64,
    /// DIMEXE: extension beyond the dimension line.
    pub ext_extend: f64,
    /// DIMGAP: gap between the dimension line and the text.
    pub text_gap: f64,
    /// DIMDLI: spacing of baseline dimensions.
    pub baseline_spacing: f64,
    /// DIMDEC: number of decimals.
    pub decimals: usize,
    /// DIMDSEP: decimal separator.
    pub decimal_separator: char,
    /// DIMSCALE: overall scale factor.
    pub scale: f64,
    /// DIMBLK1 / DIMBLK2 (DIMBLK when they are the same, DIMSAH 0): the arrowheads at
    /// the first and second extension line, by name ([`ARROWS`] or a block).
    pub arrow1: String,
    pub arrow2: String,
    /// DIMLDRBLK: the arrowhead of the leaders (kept).
    pub leader_arrow: String,
    /// DIMCLRD: color of the dimension lines and arrowheads.
    pub line_color: Color,
    /// DIMCLRE: color of the extension lines.
    pub ext_color: Color,
    /// DIMCLRT: color of the text.
    pub text_color: Color,
    /// Suffix appended to the measurement (e.g. " mm").
    pub suffix: String,
    /// Annotative style: the overall scale follows the drawing annotation scale.
    pub annotative: bool,
    /// DIMTXSTY: text style of the dimension text.
    pub text_style: String,
    /// DIMTAD: text above the dimension line (true) or centered in a gap of the line.
    pub text_above: bool,
    /// DIMJUST: the text along the dimension line: 0 centered, 1 and 2 next to the first
    /// and second extension line, 3 and 4 over them.
    pub text_just: u8,
    /// The text horizontal, not along the dimension line, between the extension lines
    /// or inside the circle (DIMTIH) and outside them (DIMTOH).
    pub inside_horizontal: bool,
    pub outside_horizontal: bool,
    /// A text moved by hand (DIMTMOVE): 0 the dimension line moves with it, 1 a leader
    /// from the dimension line to it, 2 it alone.
    pub text_move: u8,
    /// What goes outside the extension lines first when text and arrows do not fit
    /// between them (DIMATFIT): 0 both, 1 the arrows, 2 the text, 3 the best fit.
    pub fit: u8,
    /// The text always between the extension lines (DIMTIX).
    pub text_inside: bool,
    /// No arrows outside the extension lines (DIMSOXD).
    pub suppress_outside_arrows: bool,
    /// The dimension line drawn between the extension lines also with the arrows
    /// outside, and inside the circle of radii and diameters (DIMTOFL).
    pub force_line: bool,
    /// DIMSE1 / DIMSE2: first / second extension line suppressed.
    pub suppress_ext1: bool,
    pub suppress_ext2: bool,
    /// DIMTOL: tolerances appended to the measurement.
    pub tolerance: bool,
    /// DIMTP / DIMTM: upper and lower tolerance (equal values = symmetric ±).
    pub tol_plus: f64,
    pub tol_minus: f64,
    /// DIMLIM: limits (measurement + DIMTP above, - DIMTM below) instead of the
    /// measurement.
    pub limits: bool,
    /// DIMTDEC: decimals of the tolerances.
    pub tol_decimals: usize,
    /// DIMTFAC: height of the tolerance and limit texts / DIMTXT.
    pub tol_height: f64,
    /// DIMLUNIT: format of the linear measurements.
    pub unit: LinearUnit,
    /// DIMFRAC: stacking of the fractions (kept; they are written inline).
    pub fraction_format: i64,
    /// DIMZIN: zero suppression (bits 0-1 feet/inches, 4 leading, 8 trailing).
    pub zero_suppression: u8,
    /// DIMLFAC: scale factor of the linear measurements.
    pub linear_factor: f64,
    /// DIMRND: rounding of the linear measurements (0 = none).
    pub round_off: f64,
    /// DIMAUNIT and DIMADEC: format and decimals of the angles (`None`: DIMDEC).
    pub angle_unit: AngleUnit,
    pub angle_decimals: Option<usize>,
    /// DIMALT: alternate units shown after the measurement, in brackets.
    pub alt_units: bool,
    /// DIMALTF: alternate units per drawing unit (25.4 for inches to mm).
    pub alt_factor: f64,
    /// DIMALTD, DIMALTU, DIMALTZ, DIMALTRND: decimals, format, zero suppression and
    /// rounding of the alternate units.
    pub alt_decimals: usize,
    pub alt_unit: LinearUnit,
    pub alt_zero_suppression: u8,
    pub alt_round_off: f64,
    /// DIMAPOST: suffix of the alternate units (or a pattern with "[]").
    pub alt_suffix: String,
    /// DIMARCSYM: the arc symbol of arc lengths before the text (0), above it (1) or
    /// none (2).
    pub arc_symbol: u8,
    /// DIMJOGANG: angle of the jog of jogged radii (radians).
    pub jog_angle: f64,
    /// Width of the breaks made by objects in the lines of the dimensions (DIMBREAK;
    /// 3.75 in metric drawings, 0.125 in imperial ones).
    pub break_size: f64,
}

impl DimStyle {
    /// The break size of the styles that do not give one (AutoCAD keeps it only when it
    /// is not this).
    pub fn default_break_size(metric: bool) -> f64 {
        if metric { 3.75 } else { 0.125 }
    }

    /// ISO-25 like defaults, as in the metric AutoCAD template.
    pub fn iso25(name: &str) -> Self {
        Self {
            name: name.into(),
            text_height: 2.5,
            arrow_size: 2.5,
            ext_offset: 0.625,
            ext_extend: 1.25,
            text_gap: 0.625,
            baseline_spacing: 3.75,
            decimals: 2,
            decimal_separator: ',',
            scale: 1.0,
            arrow1: String::new(),
            arrow2: String::new(),
            leader_arrow: String::new(),
            line_color: Color::ByBlock,
            ext_color: Color::ByBlock,
            text_color: Color::ByBlock,
            suffix: String::new(),
            annotative: false,
            text_style: "Standard".into(),
            text_above: true,
            text_just: 0,
            inside_horizontal: false,
            outside_horizontal: false,
            text_move: 0,
            fit: 3,
            text_inside: false,
            suppress_outside_arrows: false,
            force_line: true,
            suppress_ext1: false,
            suppress_ext2: false,
            tolerance: false,
            tol_plus: 0.1,
            tol_minus: 0.1,
            limits: false,
            tol_decimals: 2,
            tol_height: 1.0,
            unit: LinearUnit::Decimal,
            fraction_format: 0,
            zero_suppression: 8,
            linear_factor: 1.0,
            round_off: 0.0,
            angle_unit: AngleUnit::Degrees,
            angle_decimals: None,
            alt_units: false,
            alt_factor: 0.0394,
            alt_decimals: 3,
            alt_unit: LinearUnit::Decimal,
            alt_zero_suppression: 0,
            alt_round_off: 0.0,
            alt_suffix: String::new(),
            arc_symbol: 0,
            jog_angle: PI / 4.0,
            break_size: 3.75,
        }
    }

    /// A tolerance value (DIMTDEC, trailing zeros suppressed), without suffix.
    pub fn format_plain(&self, v: f64) -> String {
        decimal(v, self.tol_decimals, self.zero_suppression | 8, self.decimal_separator)
    }

    /// A number in `unit` with `decimals` (fractions: 1/2^decimals), rounded to
    /// `round` (0 = no rounding).
    pub fn format_number(&self, v: f64, unit: LinearUnit, decimals: usize, zin: u8, round: f64) -> String {
        let v = if round > 0.0 { (v / round).round() * round } else { v };
        let sep = self.decimal_separator;
        match unit {
            LinearUnit::Decimal | LinearUnit::Windows => decimal(v, decimals, zin, sep),
            LinearUnit::Scientific => {
                if v == 0.0 {
                    return format!("{}E+00", decimal(0.0, decimals, zin, sep));
                }
                let mut exp = v.abs().log10().floor() as i32;
                let mut m = v / 10f64.powi(exp);
                // The mantissa rounded to the precision may reach 10.
                if decimal(m.abs(), decimals, 0, '.').starts_with("10") {
                    exp += 1;
                    m = v / 10f64.powi(exp);
                }
                format!("{}E{}{:02}", decimal(m, decimals, zin, sep), if exp < 0 { '-' } else { '+' }, exp.abs())
            }
            LinearUnit::Engineering => feet_inches(v, decimals, zin, sep, false),
            LinearUnit::Architectural => feet_inches(v, decimals, zin, sep, true),
            LinearUnit::Fractional => fraction(v, decimals),
        }
    }

    /// The measurement in the primary units, with the DIMPOST prefix/suffix ("<>"
    /// stands for the number).
    fn primary(&self, v: f64) -> String {
        let n = self.format_number(v * self.linear_factor, self.unit, self.decimals, self.zero_suppression, self.round_off);
        if self.suffix.contains("<>") { self.suffix.replace("<>", &n) } else { format!("{n}{}", self.suffix) }
    }

    /// The measurement in the alternate units, in brackets ("[]" in DIMAPOST stands
    /// for the number).
    fn alternate(&self, v: f64) -> String {
        let n = self.format_number(v * self.linear_factor * self.alt_factor, self.alt_unit, self.alt_decimals, self.alt_zero_suppression, self.alt_round_off);
        let n = if self.alt_suffix.contains("[]") { self.alt_suffix.replace("[]", &n) } else { format!("{n}{}", self.alt_suffix) };
        format!("[{n}]")
    }

    /// Text of a linear measurement: primary units, then the alternate ones.
    pub fn format(&self, v: f64) -> String {
        if self.alt_units { format!("{} {}", self.primary(v), self.alternate(v)) } else { self.primary(v) }
    }

    /// Text of an angle given in degrees (DIMAUNIT, DIMADEC).
    pub fn format_angle(&self, deg: f64) -> String {
        let dec = self.angle_decimals.unwrap_or(self.decimals);
        let (zin, sep) = (self.zero_suppression | 8, self.decimal_separator);
        match self.angle_unit {
            AngleUnit::Degrees => format!("{}°", decimal(deg, dec, zin, sep)),
            AngleUnit::Gradians => format!("{}g", decimal(deg * 400.0 / 360.0, dec, zin, sep)),
            AngleUnit::Radians => format!("{}r", decimal(deg.to_radians(), dec, zin, sep)),
            AngleUnit::DegMinSec => {
                // Precision 0: degrees; 1-2: minutes; 3-4: seconds; more: decimal seconds.
                let total_s = (deg.abs() * 3600.0 * 10f64.powi(dec.saturating_sub(4) as i32)).round() / 10f64.powi(dec.saturating_sub(4) as i32);
                let sign = if deg < 0.0 { "-" } else { "" };
                match dec {
                    0 => format!("{sign}{}°", (deg.abs()).round()),
                    1 | 2 => {
                        let m = (deg.abs() * 60.0).round() as i64;
                        format!("{sign}{}°{}'", m / 60, m % 60)
                    }
                    _ => {
                        let d = (total_s / 3600.0).floor();
                        let m = ((total_s - d * 3600.0) / 60.0).floor();
                        let s = total_s - d * 3600.0 - m * 60.0;
                        format!("{sign}{}°{}'{}\"", d, m, decimal(s, dec.saturating_sub(4), 8, sep))
                    }
                }
            }
        }
    }
}

impl DimStyle {
    /// Sets the variable of DXF code `code` (as in a DIMSTYLE table entry or in the
    /// overrides of a dimension); the variables Draftwork does not use are ignored.
    pub fn set_code(&mut self, code: i16, v: &DimValue) {
        let f = v.f();
        let n = v.i();
        let text = || match v {
            DimValue::Text(s) => s.clone(),
            _ => String::new(),
        };
        let color = |n: i64| match n {
            0 => Color::ByBlock,
            256 => Color::ByLayer,
            n => Color::Aci(n.clamp(1, 255) as u8),
        };
        match code {
            140 => self.text_height = f,
            41 => self.arrow_size = f,
            42 => self.ext_offset = f,
            43 => self.baseline_spacing = f,
            44 => self.ext_extend = f,
            147 => self.text_gap = f,
            40 => self.scale = f,
            271 => self.decimals = n.clamp(0, 8) as usize,
            278 => {
                if let Some(c) = char::from_u32(n as u32) {
                    self.decimal_separator = c;
                }
            }
            77 => self.text_above = n != 0,
            280 => self.text_just = n.clamp(0, 4) as u8,
            289 => self.fit = n.clamp(0, 3) as u8,
            73 => self.inside_horizontal = n != 0,
            279 => self.text_move = n.clamp(0, 2) as u8,
            74 => self.outside_horizontal = n != 0,
            174 => self.text_inside = n != 0,
            175 => self.suppress_outside_arrows = n != 0,
            172 => self.force_line = n != 0,
            75 => self.suppress_ext1 = n != 0,
            76 => self.suppress_ext2 = n != 0,
            71 => self.tolerance = n != 0,
            47 => self.tol_plus = f,
            48 => self.tol_minus = f,
            72 => self.limits = n != 0,
            272 => self.tol_decimals = n.clamp(0, 8) as usize,
            146 => self.tol_height = f,
            277 => self.unit = LinearUnit::from_code(n),
            276 => self.fraction_format = n,
            78 => self.zero_suppression = n.clamp(0, 15) as u8,
            144 => self.linear_factor = f,
            45 => self.round_off = f,
            275 => self.angle_unit = AngleUnit::from_code(n),
            179 => self.angle_decimals = (n >= 0).then_some(n.min(8) as usize),
            170 => self.alt_units = n != 0,
            143 => self.alt_factor = f,
            171 => self.alt_decimals = n.clamp(0, 8) as usize,
            273 => self.alt_unit = LinearUnit::from_code(n),
            285 => self.alt_zero_suppression = n.clamp(0, 15) as u8,
            148 => self.alt_round_off = f,
            3 => self.suffix = text(),
            4 => self.alt_suffix = text(),
            340 if !text().is_empty() => self.text_style = text(),
            // DIMBLK (both arrows; DIMSAH picks DIMBLK1 and DIMBLK2), DIMLDRBLK.
            342 => {
                self.arrow1 = arrow_name(&text());
                self.arrow2 = self.arrow1.clone();
            }
            343 => self.arrow1 = arrow_name(&text()),
            344 => self.arrow2 = arrow_name(&text()),
            341 => self.leader_arrow = arrow_name(&text()),
            176 => self.line_color = color(n),
            177 => self.ext_color = color(n),
            178 => self.text_color = color(n),
            _ => {}
        }
    }
}

impl Named for DimStyle {
    fn name(&self) -> &str {
        &self.name
    }
}

/// Geometric definition of a dimension.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DimGeom {
    /// Linear (rotated) dimension between `p1` and `p2`; `angle` is the dimension line direction.
    Linear { p1: Point2, p2: Point2, line_point: Point2, angle: f64, aligned: bool },
    /// `chord`: the point on the circle the arrow is at, `text_point` then where the
    /// text is (as read); without it the arrow is towards `text_point`, the point
    /// picked.
    Radius { center: Point2, radius: f64, text_point: Point2, chord: Option<Point2> },
    Diameter { center: Point2, radius: f64, text_point: Point2, chord: Option<Point2> },
    /// Angle measured counter-clockwise from `a1` to `a2` around `vertex`.
    Angular { vertex: Point2, a1: f64, a2: f64, arc_point: Point2 },
    /// Distance of `feature` from `origin` along X or Y; the leader ends at `end`.
    Ordinate { origin: Point2, feature: Point2, end: Point2, x: bool },
    /// Length of the arc of `center` and `radius` from `a1` counter-clockwise to `a2`;
    /// the dimension arc passes through `arc_point`.
    ArcLength { center: Point2, radius: f64, a1: f64, a2: f64, arc_point: Point2, partial: bool, leader: bool },
    /// Radius of a large arc measured at `chord`, drawn from `shown` (a center nearer
    /// than the true one) with a jog at `jog`; the text is at `text_point`.
    JoggedRadius { center: Point2, chord: Point2, shown: Point2, jog: Point2, text_point: Point2 },
}

/// The jog of a jogged radius: its two ends, from the line of the shown center to the
/// line of the true one, crossing the middle of the two lines (where `jog` is taken to)
/// at `angle` (DIMJOGANG).
pub fn jog_ends(center: Point2, chord: Point2, shown: Point2, jog: Point2, angle: f64) -> (Point2, Point2) {
    let d = (chord - center).normalize();
    let d = if d.length() == 0.0 { Vec2::X } else { d };
    let n = d.perp();
    let mid = (shown - Point2::ZERO).dot(n) / 2.0 + (center - Point2::ZERO).dot(n) / 2.0;
    let j = jog + n * (mid - (jog - Point2::ZERO).dot(n));
    let u = Vec2::from_angle(d.angle() + if angle.sin().abs() > 1e-6 { angle } else { PI / 4.0 });
    let t = (center - j).dot(n) / u.dot(n);
    (j - u * t, j + u * t)
}

/// What a dimension may change of its usual look.
#[derive(Clone, Copy, Debug, Default)]
pub struct DimLook {
    /// Direction of the extension lines (0 = perpendicular).
    pub oblique: f64,
    /// Center of the text.
    pub text_at: Option<Point2>,
    /// Angle of the text (0 = along the dimension line).
    pub text_rotation: f64,
}

/// A measurement with a fraction ("100 1/2", "1'-0 3/4\"", "1/2"): what comes before
/// it (without the space), its numerator and denominator, what comes after it.
fn split_fraction(s: &str) -> Option<(String, String, String, String)> {
    let c: Vec<char> = s.chars().collect();
    let slash = c.iter().position(|&x| x == '/')?;
    let start = (0..slash).rev().take_while(|&i| c[i].is_ascii_digit()).last()?;
    let end = (slash + 1..c.len()).take_while(|&i| c[i].is_ascii_digit()).last()? + 1;
    if start > 0 && c[start - 1] != ' ' {
        return None;
    }
    let text = |r: std::ops::Range<usize>| c[r].iter().collect::<String>();
    Some((text(0..start).trim_end().to_string(), text(start..slash), text(slash + 1..end), text(end..c.len())))
}

/// The angle between two lines (as the ends of each) that contains `p`.
pub fn angular_between(l1: [Point2; 2], l2: [Point2; 2], p: Point2) -> Option<DimGeom> {
    let (v, _, _) = draftwork_geom::intersect::line_line(l1[0], l1[1], l2[0], l2[1])?;
    let d1 = (l1[1] - l1[0]).angle();
    let d2 = (l2[1] - l2[0]).angle();
    let t = (p - v).angle();
    for r1 in [d1, d1 + PI] {
        for r2 in [d2, d2 + PI] {
            for (a, b) in [(r1, r2), (r2, r1)] {
                let sweep = ccw_sweep(a, b);
                if sweep < PI + 1e-9 && normalize_angle(t - a) <= sweep {
                    return Some(DimGeom::Angular { vertex: v, a1: normalize_angle(a), a2: normalize_angle(b), arc_point: p });
                }
            }
        }
    }
    None
}

/// Result of the generation.
pub struct DimBuild {
    pub entities: Vec<Entity>,
    pub measurement: f64,
    pub text: String,
    pub text_point: Point2,
    /// Center and angle of the text, and the lines drawn with it (the bars of stacked
    /// fractions): they move with it.
    text_center: Option<(Point2, f64)>,
    text_lines: Vec<usize>,
    /// The dimension line moved with the text (DIMTMOVE 0): a point of it.
    line_point: Option<Point2>,
}

/// Angle of a text kept readable (never upside down).
pub fn readable(a: f64) -> f64 {
    let a = normalize_angle(a);
    if a > FRAC_PI_2 + 1e-9 && a <= 3.0 * FRAC_PI_2 + 1e-9 { normalize_angle(a + PI) } else { a }
}

/// The closed filled arrowhead, its tip at `tip` pointing along `d` (a unit vector).
fn closed_filled(tip: Point2, d: Vec2, size: f64) -> Solid {
    let n = d.perp();
    let base = tip - d * size;
    let a = base + n * (size / 6.0);
    let b = base - n * (size / 6.0);
    Solid { points: [tip, a, b, b] }
}

/// Where text and arrows of a linear dimension go (DIMATFIT, DIMTIX), as AutoCAD
/// places them: the arrows fit between the extension lines with a gap on each side,
/// the text with a gap; centered text needs both room, text above the line its own.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    arrows_in: bool,
    text_in: bool,
}

/// `room`: what the text takes of the line with its gaps; `centered`: the text on the
/// line, not above it.
fn fit_linear(st: &DimStyle, m: f64, room: f64, centered: bool, g: f64, a: f64, along: bool) -> Fit {
    let eps = 1e-9 * (1.0 + m);
    let arrows = m > 2.0 * (a + g) + eps;
    let text = m + eps >= room;
    let both = if along {
        arrows
    } else if !centered {
        arrows && text
    } else {
        m + eps >= 2.0 * (a + g) + room
    };
    let fit = |arrows_in, text_in| Fit { arrows_in, text_in };
    if both {
        return fit(true, true);
    }
    if st.text_inside || along {
        return fit(false, true);
    }
    match st.fit {
        0 => fit(false, false),
        1 => fit(false, text),
        2 => fit(arrows, false),
        _ if arrows => fit(true, false),
        _ => fit(false, text),
    }
}

struct Builder<'a> {
    st: &'a DimStyle,
    out: Vec<Entity>,
    /// The linear measurement of the text being written (for the limits).
    measure: Option<f64>,
    /// Center and angle of the main text, and the lines that are part of it.
    center: Option<(Point2, f64)>,
    text_lines: Vec<usize>,
    /// The next text centered on its point also when the style puts it above.
    middle: bool,
}

impl Builder<'_> {
    fn s(&self) -> f64 {
        self.st.scale.max(1e-9)
    }

    fn line(&mut self, a: Point2, b: Point2) {
        self.out.push(Entity::new(Line::new(a, b)).with_color(self.st.line_color));
    }

    /// An extension line.
    fn ext(&mut self, a: Point2, b: Point2) {
        self.out.push(Entity::new(Line::new(a, b)).with_color(self.st.ext_color));
    }

    /// Arrowhead with the tip at `tip`, pointing along `dir`: the first or the second
    /// of the style, as AutoCAD draws them (its blocks scaled by the arrow size).
    fn arrow(&mut self, tip: Point2, dir: Vec2, second: bool) {
        let size = self.st.arrow_size * self.s();
        let d = dir.normalize();
        let name = if second { &self.st.arrow2 } else { &self.st.arrow1 };
        let color = self.st.line_color;
        let Some(shape) = arrow_block(name) else {
            if name.is_empty() {
                self.out.push(Entity::new(closed_filled(tip, d, size)).with_color(color));
            } else {
                // A block of the drawing, inserted as AutoCAD inserts it (drawn closed
                // filled if the drawing lacks it: see `Document::user_arrows`).
                let mut i = Insert::new(name, tip);
                i.scale = Vec2::new(size, size);
                i.rotation = d.angle();
                self.out.push(Entity::new(i).with_color(color));
            }
            return;
        };
        let t = draftwork_geom::Affine2::scale(size, size).then(&draftwork_geom::Affine2::rotation(d.angle())).then(&draftwork_geom::Affine2::translation(tip - Point2::ZERO));
        for mut k in shape {
            k.transform(&t);
            self.out.push(Entity::new(k).with_color(color));
        }
    }

    /// A measurement with a stacked fraction, as AutoCAD draws it: the whole part on
    /// its base line, the fraction DIMTFAC high, its numerator over a bar (DIMFRAC 0)
    /// or before a slash (1), the denominator on the base line; centered on `base`.
    #[allow(clippy::too_many_arguments)]
    fn stacked(&mut self, base: Point2, v_align: VAlign, a: f64, before: &str, num: &str, den: &str, after: &str) {
        let h = self.st.text_height * self.s();
        let hf = h * self.st.tol_height.max(0.01);
        let (dir, up) = (Vec2::from_angle(a), Vec2::from_angle(a).perp());
        let line = if v_align == VAlign::Bottom { base } else { base - up * (h / 2.0) };
        let w = |s: &str, th: f64| s.chars().count() as f64 * th * 0.72;
        let (wn, wd) = (w(num, hf), w(den, hf));
        let diagonal = self.st.fraction_format == 1;
        let wf = if diagonal { wn + 0.27 * hf + wd } else { wn.max(wd) };
        let total = w(before, h) + wf + w(after, h);
        // Where the whole part ends and the fraction starts.
        let x0 = line + dir * (w(before, h) - total / 2.0);
        let color = self.st.text_color;
        let mut put = |at: Point2, th: f64, s: &str, h_align: HAlign| {
            if s.is_empty() {
                return;
            }
            let mut t = Text::new(at, th, s);
            t.rotation = a;
            t.h_align = h_align;
            t.v_align = VAlign::Baseline;
            t.align_point = Some(at);
            t.style = self.st.text_style.clone();
            self.out.push(Entity::new(t).with_color(color));
        };
        put(x0, h, before, HAlign::Right);
        let bar = if diagonal {
            put(x0 + up * (1.02 * hf), hf, num, HAlign::Left);
            put(x0 + dir * (wn + 0.27 * hf), hf, den, HAlign::Left);
            (x0 + dir * (wn - 0.42 * hf) + up * (0.2 * hf), x0 + dir * (wn + 0.73 * hf) + up * (1.84 * hf))
        } else {
            let mid = x0 + dir * (wf / 2.0);
            put(mid + up * (1.333 * hf), hf, num, HAlign::Center);
            put(mid, hf, den, HAlign::Center);
            (x0 + up * (1.167 * hf), x0 + dir * wf + up * (1.167 * hf))
        };
        put(x0 + dir * wf, h, after, HAlign::Left);
        self.text_lines.push(self.out.len());
        self.out.push(Entity::new(Line::new(bar.0, bar.1)).with_color(color));
    }

    /// Estimated width of a dimension text (the exact width depends on the font).
    fn text_width(&self, value: &str) -> f64 {
        value.chars().count() as f64 * self.st.text_height * self.s() * 0.72
    }

    /// Text centered on `at`, rotated by `angle`: above the point by the text gap, or
    /// centered on it when the style puts the text inside the dimension line.
    /// Tolerances are added after the measurement.
    fn text(&mut self, at: Point2, angle: f64, value: &str, centered_ok: bool) {
        let h = self.st.text_height * self.s();
        let a = readable(angle);
        let dir = Vec2::from_angle(a);
        let up = dir.perp();
        let centered = centered_ok && (!self.st.text_above || self.middle);
        let (base, v_align) = if centered { (at, VAlign::Middle) } else { (at + up * (self.st.text_gap * self.s()), VAlign::Bottom) };
        let push = |out: &mut Vec<Entity>, at: Point2, th: f64, s: String, h_align: HAlign, color: Color| {
            let mut t = Text::new(at, th, &s);
            t.rotation = a;
            t.h_align = h_align;
            t.v_align = VAlign::Middle;
            t.align_point = Some(at);
            t.style = self.st.text_style.clone();
            out.push(Entity::new(t).with_color(color));
        };
        if let Some(m) = self.measure.filter(|_| self.st.limits) {
            // Limits: the largest value above the smallest one.
            let th = h * self.st.tol_height;
            let mid = if centered { base } else { base + up * (th * 1.15) };
            let (hi, lo) = (self.st.format(m + self.st.tol_plus), self.st.format(m - self.st.tol_minus));
            push(&mut self.out, mid + up * (th * 0.65), th, hi, HAlign::Center, self.st.text_color);
            push(&mut self.out, mid - up * (th * 0.65), th, lo, HAlign::Center, self.st.text_color);
            return;
        }
        self.center = Some((if v_align == VAlign::Bottom { base + up * (h / 2.0) } else { base }, a));
        // A stacked fraction of the measurement (DIMFRAC 0 and 1), as AutoCAD writes it.
        let stack = self.measure.is_some() && self.st.fraction_format != 2 && matches!(self.st.unit, LinearUnit::Architectural | LinearUnit::Fractional);
        if let Some((before, num, den, after)) = split_fraction(value).filter(|_| stack) {
            self.stacked(base, v_align, a, &before, &num, &den, &after);
        } else {
            let mut t = Text::new(base, h, value);
            t.rotation = a;
            t.h_align = HAlign::Center;
            t.v_align = v_align;
            t.align_point = Some(base);
            t.style = self.st.text_style.clone();
            self.out.push(Entity::new(t).with_color(self.st.text_color));
        }
        if self.st.tolerance && !(self.st.tol_plus == 0.0 && self.st.tol_minus == 0.0) {
            // Tolerances: "±t" when symmetric, otherwise stacked "+tp" / "-tm".
            let half = self.text_width(value) / 2.0 + h * 0.15;
            let mid_y = if centered { 0.0 } else { h / 2.0 };
            let origin = base + dir * half + up * mid_y;
            if (self.st.tol_plus - self.st.tol_minus).abs() < 1e-12 {
                push(&mut self.out, origin, h, format!("±{}", self.st.format_plain(self.st.tol_plus)), HAlign::Left, self.st.text_color);
            } else {
                let th = h * self.st.tol_height;
                push(&mut self.out, origin + up * (th * 0.65), th, format!("+{}", self.st.format_plain(self.st.tol_plus)), HAlign::Left, self.st.text_color);
                push(&mut self.out, origin - up * (th * 0.65), th, format!("-{}", self.st.format_plain(self.st.tol_minus)), HAlign::Left, self.st.text_color);
            }
        }
    }
}

/// The lines of a dimension its breaks cut: dimension, extension and leader lines and
/// dimension arcs, not the arrows.
fn breakable(k: &EntityKind, st: &DimStyle) -> bool {
    let short = st.arrow_size * st.scale * 1.5;
    match k {
        EntityKind::Line(l) => l.start.distance(l.end) > short,
        EntityKind::Arc(a) => a.radius * normalize_angle(a.end_angle - a.start_angle) > short,
        _ => false,
    }
}

/// Builds the geometry of a dimension.
pub fn build(st: &DimStyle, geom: &DimGeom, text_override: Option<&str>) -> DimBuild {
    build_look(st, geom, text_override, &DimLook::default())
}

/// [`build`] with the changes made to one dimension.
pub fn build_look(st: &DimStyle, geom: &DimGeom, text_override: Option<&str>, look: &DimLook) -> DimBuild {
    // A linear dimension whose text was moved: as DIMTMOVE says, its line with it (0),
    // a leader to it (1) or the text alone (2).
    if let (DimGeom::Linear { .. }, Some(at), 0.0) = (geom, look.text_at, look.text_rotation) {
        let g = match *geom {
            DimGeom::Linear { p1, p2, angle, aligned, .. } if st.text_move == 0 => DimGeom::Linear { p1, p2, line_point: at, angle, aligned },
            g => g,
        };
        let mut b = build_plain(st, &g, text_override, look.oblique, Some(at));
        b.line_point = (st.text_move == 0).then_some(at);
        return b;
    }
    let mut b = build_plain(st, geom, text_override, look.oblique, None);
    // Center and angle of the (first) text.
    let first = b.entities.iter().find_map(|e| match &e.kind {
        EntityKind::Text(t) => {
            let up = Vec2::from_angle(t.rotation).perp();
            let at = t.align_point.unwrap_or(t.insert);
            Some((if t.v_align == VAlign::Bottom { at + up * (t.height / 2.0) } else { at }, t.rotation))
        }
        _ => None,
    });
    let Some((center, angle)) = b.text_center.or(first) else { return b };
    let turn = if look.text_rotation != 0.0 { readable(look.text_rotation) - angle } else { 0.0 };
    let to = look.text_at.unwrap_or(center);
    if turn != 0.0 || to != center {
        let t = draftwork_geom::Affine2::translation(Point2::ZERO - center)
            .then(&draftwork_geom::Affine2::rotation(turn))
            .then(&draftwork_geom::Affine2::translation(to - Point2::ZERO));
        for (i, e) in b.entities.iter_mut().enumerate() {
            if matches!(e.kind, EntityKind::Text(_)) || b.text_lines.contains(&i) {
                e.kind.transform(&t);
            }
        }
        if look.text_at.is_some() {
            b.text_point = to;
        }
    }
    b
}

/// `moved`: where the text of a linear dimension was moved (see [`build_look`]).
fn build_plain(st: &DimStyle, geom: &DimGeom, text_override: Option<&str>, oblique: f64, moved: Option<Point2>) -> DimBuild {
    let mut b = Builder { st, out: vec![], measure: None, center: None, text_lines: vec![], middle: false };
    let s = b.s();
    let (measurement, text, text_point) = match *geom {
        DimGeom::Linear { p1, p2, line_point, angle, .. } => {
            let d = Vec2::from_angle(angle);
            let n = d.perp();
            // Extension lines: perpendicular, or along the oblique direction.
            let u = Vec2::from_angle(oblique);
            let u = if oblique != 0.0 && u.dot(n).abs() > 1e-3 { u / u.dot(n) } else { n };
            let q1 = p1 + u * (line_point - p1).dot(n);
            let q2 = p2 + u * (line_point - p2).dot(n);
            let dir = q2 - q1;
            let m = dir.length();
            let value = (p2 - p1).dot(d).abs();
            let txt = text_override.map(str::to_string).unwrap_or_else(|| st.format(value));
            b.measure = text_override.is_none().then_some(value);
            let (width, g, a) = (b.text_width(&txt), st.text_gap * s, st.arrow_size * s);
            // DIMJUST 1 and 2: the text next to an extension line, its edge an arrow and
            // two gaps from it, when it fits there; 3 and 4: along an extension line,
            // three gaps beyond the dimension line, as AutoCAD draws them.
            let along = m > 1e-12 && matches!(st.text_just, 3 | 4);
            let side = m > 1e-12 && matches!(st.text_just, 1 | 2) && m >= 2.0 * (a + 2.0 * g) + width;
            for (i, (p, q, suppressed)) in [(p1, q1, st.suppress_ext1), (p2, q2, st.suppress_ext2)].into_iter().enumerate() {
                if suppressed {
                    continue;
                }
                let v = q - p;
                let len = v.length();
                if len > 1e-12 {
                    let u = v / len;
                    // Over the text along it.
                    let over = if along && st.text_above && i + 3 == st.text_just as usize { (4.0 * g + width).max(st.ext_extend * s) } else { st.ext_extend * s };
                    b.ext(p + u * (st.ext_offset * s).min(len), q + u * over);
                }
            }
            let u = if m > 1e-12 { dir / m } else { d };
            // Horizontal text (DIMTIH, DIMTOH) on a sloped line, centered on it inside:
            // what it takes of the line is where the line leaves its box and gaps.
            let sloped = m > 1e-12 && st.text_just == 0 && u.y.abs() > 1e-9;
            let inside_h = sloped && st.inside_horizontal;
            let h = st.text_height * s;
            let half = if inside_h {
                let x = if u.x.abs() > 1e-12 { (width / 2.0 + g) / u.x.abs() } else { f64::INFINITY };
                x.min((h / 2.0 + g) / u.y.abs())
            } else {
                width / 2.0 + g
            };
            let centered = !st.text_above || inside_h;
            let fit = fit_linear(st, m, 2.0 * half, centered, g, a, along);
            let outside = m > 1e-12 && !fit.arrows_in && !st.suppress_outside_arrows;
            let outside_h = sloped && st.outside_horizontal && !fit.text_in;
            // Outside, horizontal: after the line beyond the second arrow, a horizontal
            // line an arrow long (under the whole text when it is above), as AutoCAD.
            let stub = q2 + u * if outside { 2.0 * a } else { a };
            let hook = Vec2::new(if u.x >= 0.0 { 1.0 } else { -1.0 }, 0.0);
            // Moved by hand: along the line between the extension lines (DIMTMOVE 0)
            // as if placed there; beyond them, or with a leader, or alone, below.
            let along_moved = moved.map(|at| (at - q1).dot(u));
            let forced = along_moved.filter(|t| st.text_move == 0 && (0.0..=m).contains(t)).map(|t| q1 + u * t);
            let fit = if forced.is_some() { Fit { text_in: true, ..fit } } else { fit };
            if let Some(at) = moved.filter(|_| forced.is_none()) {
                let arrows_in = m > 2.0 * (a + g) + 1e-9 * (1.0 + m);
                let arrows_out = !arrows_in && !st.suppress_outside_arrows && m > 1e-12;
                if arrows_in || st.force_line {
                    b.line(q1, q2);
                }
                if arrows_in {
                    b.arrow(q1, -dir, false);
                    b.arrow(q2, dir, true);
                } else if arrows_out {
                    b.arrow(q1, dir, false);
                    b.arrow(q2, -dir, true);
                    b.line(q1 - u * a, q1 - u * (2.0 * a));
                    b.line(q2 + u * a, q2 + u * (2.0 * a));
                }
                let point = match st.text_move {
                    0 => {
                        // Beyond an extension line: the line on to the text.
                        let t = along_moved.unwrap_or(0.0);
                        let (from, to) = if t > m { (m, if st.text_above { t + half } else { t - half }) } else { (0.0, if st.text_above { t - half } else { t + half }) };
                        if (to - from).abs() > 1e-12 && (to > from) == (t > m) {
                            b.line(q1 + u * from, q1 + u * to);
                        }
                        let c = q1 + u * t;
                        b.text(c, angle, &txt, true);
                        c
                    }
                    1 => {
                        // A leader from the middle of the line, a line two gaps long (under
                        // the whole text when it is above), the text from the point on.
                        let m0 = q1.midpoint(q2);
                        let td = Vec2::from_angle(readable(angle));
                        let hd = if (at - m0).dot(td) >= 0.0 { td } else { -td };
                        if st.text_above {
                            b.line(m0, at - hd * g);
                            b.line(at - hd * g, at + hd * (width + g));
                        } else {
                            b.line(m0, at - hd * (3.0 * g));
                            b.line(at - hd * (3.0 * g), at - hd * g);
                        }
                        b.text(at + hd * (width / 2.0), angle, &txt, true);
                        at
                    }
                    _ => {
                        b.middle = true;
                        b.text(at, angle, &txt, true);
                        b.middle = false;
                        at
                    }
                };
                return DimBuild { entities: b.out, measurement: value, text: txt, text_point: point, text_center: b.center, text_lines: b.text_lines, line_point: None };
            }
            let mid = match st.text_just {
                _ if forced.is_some() => forced.unwrap_or(q1),
                1 if side => q1 + dir * ((a + 2.0 * g + width / 2.0) / m),
                2 if side => q2 - dir * ((a + 2.0 * g + width / 2.0) / m),
                _ if outside_h => stub + hook * (if st.text_above { 0.0 } else { a } + g + width / 2.0),
                // Outside: beyond the second extension line, after its arrow.
                _ if !fit.text_in => q2 + u * (if outside { a } else { 0.0 } + a + g + width / 2.0),
                _ => q1.midpoint(q2),
            };
            // Between the extension lines: with the arrows there or forced (DIMTOFL);
            // centered text inside interrupts it (when it fits).
            let gap = half;
            if fit.arrows_in || st.force_line {
                if fit.text_in && centered && !along && m > 2.0 * gap + 1e-9 {
                    b.line(q1, mid - u * gap);
                    b.line(mid + u * gap, q2);
                } else {
                    b.line(q1, q2);
                }
            }
            if m > 1e-12 && fit.arrows_in {
                b.arrow(q1, -dir, false);
                b.arrow(q2, dir, true);
            } else if outside {
                // Outside, pointing at the extension lines, a line as long as an arrow
                // beyond each.
                b.arrow(q1, dir, false);
                b.arrow(q2, -dir, true);
                b.line(q1 - u * a, q1 - u * (2.0 * a));
            }
            if outside_h {
                b.line(if outside { q2 + u * a } else { q2 }, stub);
                b.line(stub, stub + hook * if st.text_above { g + width } else { a });
            } else if !fit.text_in && !along {
                // The line goes on to the text (under it when the text is above).
                let from = if outside { q2 + u * a } else { q2 };
                let to = if st.text_above { mid + u * gap } else { mid - u * gap };
                if (to - from).dot(u) > 1e-12 {
                    b.line(from, to);
                }
            } else if outside {
                b.line(q2 + u * a, q2 + u * (2.0 * a));
            }
            if along {
                let (p, q) = if st.text_just == 3 { (p1, q1) } else { (p2, q2) };
                let w = (q - p).normalize();
                let w = if w.length() == 0.0 { n } else { w };
                let at = q + w * (3.0 * g + width / 2.0);
                b.text(at, w.angle(), &txt, true);
                (value, txt, at)
            } else if (fit.text_in && inside_h) || outside_h {
                b.middle = fit.text_in;
                b.text(mid, 0.0, &txt, true);
                b.middle = false;
                (value, txt, mid)
            } else {
                b.text(mid, angle, &txt, !fit.text_in || m > 2.0 * gap);
                (value, txt, mid)
            }
        }
        DimGeom::Radius { center, radius, text_point, chord } | DimGeom::Diameter { center, radius, text_point, chord } => {
            let diameter = matches!(geom, DimGeom::Diameter { .. });
            let dir = (chord.unwrap_or(text_point) - center).normalize();
            let dir = if dir.length() == 0.0 { Vec2::X } else { dir };
            let on_circle = center + dir * radius;
            let value = if diameter { radius * 2.0 } else { radius };
            let prefix = if diameter { "Ø" } else { "R" };
            let txt = text_override.map(str::to_string).unwrap_or_else(|| format!("{prefix}{}", st.format(value)));
            // As AutoCAD draws them: one arrow on the circle, from outside towards the
            // text beyond it or from inside, the line on to the text (under it when the
            // text is above); inside a circle, the line at least an arrow long.
            let (a, g, width) = (st.arrow_size * s, st.text_gap * s, b.text_width(&txt));
            let gap = width / 2.0 + g;
            let along = (text_point - center).dot(dir);
            let outside = along > radius;
            let far = center - dir * radius;
            let horizontal = dir.y.abs() > 1e-9 && if outside { st.outside_horizontal } else { st.inside_horizontal };
            if outside {
                b.arrow(on_circle, -dir, true);
                if st.force_line {
                    // DIMTOFL: the line inside, for a diameter with the other arrow.
                    b.line(if diameter { far } else { center }, on_circle);
                    if diameter {
                        b.arrow(far, dir, false);
                        b.line(far - dir * a, far - dir * (2.0 * a));
                    }
                }
            } else {
                b.arrow(on_circle, dir, true);
            }
            if horizontal {
                // DIMTIH, DIMTOH: the leader to the point picked, then a horizontal
                // line an arrow long (under the whole text when the text is above,
                // outside the circle) away from the circle outside, towards its
                // center inside; the text after it. Read, the point is the text's.
                let hook = Vec2::new(if (dir.x >= 0.0) == outside { 1.0 } else { -1.0 }, 0.0);
                let above = outside && st.text_above;
                let k = if above { gap } else { a + gap };
                let elbow = if chord.is_some() { text_point - hook * k } else { text_point };
                let at = elbow + hook * k;
                let leader = center + dir * if outside { radius + a } else { radius - a };
                b.line(leader, elbow);
                b.line(elbow, elbow + hook * if above { g + width } else { a });
                b.middle = !above;
                b.text(at, 0.0, &txt, true);
                b.middle = false;
                (value, txt, at)
            } else {
                let t = if outside { along } else { along.min(radius - 2.0 * a - gap) };
                let at = center + dir * t;
                if outside {
                    let end = if st.text_above { t + gap } else { t - gap };
                    if end > radius + a {
                        b.line(center + dir * (radius + a), center + dir * end);
                    }
                } else {
                    let from = if st.text_above { t - gap } else { t + gap };
                    b.line(center + dir * from, center + dir * (radius - a));
                }
                b.text(at, dir.angle(), &txt, true);
                (value, txt, at)
            }
        }
        DimGeom::Angular { vertex, a1, a2, arc_point } => {
            let r = vertex.distance(arc_point).max(1e-9);
            let sweep = ccw_sweep(a1, a2);
            b.out.push(
                Entity::new(Arc { center: vertex, radius: r, start_angle: normalize_angle(a1), end_angle: normalize_angle(a2) })
                    .with_color(st.line_color),
            );
            let p_start = vertex.polar(a1, r);
            let p_end = vertex.polar(a2, r);
            b.arrow(p_start, -Vec2::from_angle(a1 + FRAC_PI_2), false);
            b.arrow(p_end, Vec2::from_angle(a2 + FRAC_PI_2), true);
            let deg = rad_to_deg(sweep);
            let txt = text_override.map(str::to_string).unwrap_or_else(|| st.format_angle(deg));
            let mid_a = a1 + sweep / 2.0;
            let tp = vertex.polar(mid_a, r);
            b.text(tp, mid_a - FRAC_PI_2, &txt, false);
            (sweep, txt, tp)
        }
        DimGeom::ArcLength { center, radius, a1, a2, arc_point, leader, .. } => {
            let sweep = ccw_sweep(a1, a2);
            let rd = center.distance(arc_point).max(1e-9);
            let mid = a1 + sweep / 2.0;
            let out = if rd >= radius { 1.0 } else { -1.0 };
            // Extension lines: radial, or parallel to the middle of the arc when it is
            // less than a right angle (as AutoCAD draws them).
            let foot = |a: f64| -> (Point2, Point2, Vec2) {
                let p = center.polar(a, radius);
                if sweep < FRAC_PI_2 {
                    let u = Vec2::from_angle(mid) * out;
                    let w = p - center;
                    let (b, c) = (w.dot(u), w.dot(w) - rd * rd);
                    let disc = b * b - c;
                    if disc >= 0.0 {
                        let t = if out > 0.0 { -b + disc.sqrt() } else { -b - disc.sqrt() };
                        return (p, p + u * t, u);
                    }
                }
                (p, center.polar(a, rd), Vec2::from_angle(a) * out)
            };
            let (f1, f2) = (foot(a1), foot(a2));
            for ((p, q, u), suppressed) in [(f1, st.suppress_ext1), (f2, st.suppress_ext2)] {
                let len = (q - p).dot(u);
                if !suppressed && len > 1e-9 {
                    b.ext(p + u * (st.ext_offset * s).min(len), q + u * (st.ext_extend * s));
                }
            }
            let (b1, b2) = ((f1.1 - center).angle(), (f2.1 - center).angle());
            b.out.push(
                Entity::new(Arc { center, radius: rd, start_angle: normalize_angle(b1), end_angle: normalize_angle(b2) }).with_color(st.line_color),
            );
            b.arrow(f1.1, -Vec2::from_angle(b1 + FRAC_PI_2), false);
            b.arrow(f2.1, Vec2::from_angle(b2 + FRAC_PI_2), true);
            if leader {
                let (from, to) = (center.polar(mid, rd), center.polar(mid, radius));
                if from.distance(to) > 1e-9 {
                    b.line(from, to);
                    b.arrow(to, to - from, false);
                }
            }
            let value = radius * sweep;
            let txt = text_override.map(str::to_string).unwrap_or_else(|| st.format(value));
            b.measure = text_override.is_none().then_some(value);
            let tp = center.polar(mid, rd);
            b.text(tp, mid - FRAC_PI_2, &txt, false);
            // The arc symbol before the text, on its base line, or over the text (as
            // AutoCAD draws them).
            let a = readable(mid - FRAC_PI_2);
            let (dir, up) = (Vec2::from_angle(a), Vec2::from_angle(a).perp());
            let h = st.text_height * s;
            let base = tp + up * (st.text_gap * s);
            match st.arc_symbol {
                0 => {
                    let r = h * 0.96;
                    let at = base - dir * (b.text_width(&txt) / 2.0 + r);
                    b.out.push(Entity::new(Arc { center: at, radius: r, start_angle: a, end_angle: normalize_angle(a + PI) }).with_color(st.text_color));
                }
                1 => {
                    let half = 0.761;
                    let u = a + FRAC_PI_2;
                    b.out.push(
                        Entity::new(Arc { center: base + up * (h / 2.0), radius: h * 1.307, start_angle: normalize_angle(u - half), end_angle: normalize_angle(u + half) })
                            .with_color(st.text_color),
                    );
                }
                _ => {}
            }
            (value, txt, tp)
        }
        DimGeom::JoggedRadius { center, chord, shown, jog, text_point } => {
            let radius = center.distance(chord);
            let (a, b2) = jog_ends(center, chord, shown, jog, st.jog_angle);
            b.line(shown, a);
            b.line(a, b2);
            b.line(b2, chord);
            let dir = if chord.distance(b2) > 1e-9 { chord - b2 } else { chord - center };
            b.arrow(chord, dir, true);
            let txt = text_override.map(str::to_string).unwrap_or_else(|| format!("R{}", st.format(radius)));
            b.measure = text_override.is_none().then_some(radius);
            b.text(text_point, (chord - center).angle(), &txt, false);
            (radius, txt, text_point)
        }
        DimGeom::Ordinate { origin, feature, end, x } => {
            let d = feature - origin;
            let value = if x { d.x.abs() } else { d.y.abs() };
            let txt = text_override.map(str::to_string).unwrap_or_else(|| st.format(value));
            b.measure = text_override.is_none().then_some(value);
            // The leader starts and ends along its axis, with an oblique part between.
            let axis = if x { Vec2::new(0.0, 1.0) } else { Vec2::new(1.0, 0.0) };
            let v = end - feature;
            let len = v.dot(axis);
            let side = if len < 0.0 { -1.0 } else { 1.0 };
            let dir = axis * side;
            let start = feature + dir * (st.ext_offset * s).min(len.abs());
            if (v - axis * len).length() < 1e-9 * (1.0 + len.abs()) {
                b.line(start, end);
            } else {
                let leg = (st.arrow_size * s).min(len.abs() / 3.0);
                let bend = feature + dir * (len.abs() - 2.0 * leg).max(st.ext_offset * s);
                b.line(start, bend);
                b.line(bend, end - dir * leg);
                b.line(end - dir * leg, end);
            }
            // The text goes on from the end of the leader, centered on it.
            let a = if x { FRAC_PI_2 } else { 0.0 };
            let at = end + dir * (st.text_gap * s + b.text_width(&txt) / 2.0);
            let up = Vec2::from_angle(a).perp();
            b.text(at - up * (st.text_gap * s + st.text_height * s / 2.0), a, &txt, false);
            (value, txt, at)
        }
    };
    DimBuild { entities: b.out, measurement, text, text_point, text_center: b.center, text_lines: b.text_lines, line_point: None }
}

/// Vertex of an angular dimension (origin for the other kinds).
fn vertex_of(g: &DimGeom) -> Point2 {
    match *g {
        DimGeom::Angular { vertex, .. } => vertex,
        DimGeom::ArcLength { center, .. } => center,
        // The jog where it is drawn.
        DimGeom::JoggedRadius { center, chord, shown, jog, .. } => {
            let (a, b) = jog_ends(center, chord, shown, jog, PI / 4.0);
            a.midpoint(b)
        }
        _ => Point2::ZERO,
    }
}

/// Rebuilds the geometric definition of a stored dimension.
pub fn geom_of(d: &Dimension) -> Option<DimGeom> {
    Some(match d.dim_type {
        DimensionType::Linear | DimensionType::Aligned => {
            let aligned = d.dim_type == DimensionType::Aligned;
            let angle = if aligned { d.def_point2.angle_to(d.def_point3) } else { d.rotation };
            DimGeom::Linear { p1: d.def_point2, p2: d.def_point3, line_point: d.definition_point, angle, aligned }
        }
        DimensionType::Radius => {
            let c = d.definition_point;
            DimGeom::Radius { center: c, radius: c.distance(d.def_point2), text_point: d.text_mid_point, chord: Some(d.def_point2) }
        }
        DimensionType::Diameter => {
            let c = d.definition_point.midpoint(d.def_point2);
            DimGeom::Diameter { center: c, radius: c.distance(d.def_point2), text_point: d.text_mid_point, chord: Some(d.def_point2) }
        }
        DimensionType::Angular3Point => {
            let v = d.def_point4;
            let (a1, a2) = ((d.def_point2 - v).angle(), (d.def_point3 - v).angle());
            // The points are in any order: the arc passes through its location.
            let (a1, a2) = if normalize_angle((d.definition_point - v).angle() - a1) <= ccw_sweep(a1, a2) { (a1, a2) } else { (a2, a1) };
            DimGeom::Angular { vertex: v, a1, a2, arc_point: d.definition_point }
        }
        DimensionType::Angular => return angular_between([d.def_point2, d.def_point3], [d.def_point4, d.definition_point], d.def_point5),
        DimensionType::Ordinate => DimGeom::Ordinate { origin: d.definition_point, feature: d.def_point2, end: d.def_point3, x: d.ordinate_x },
        DimensionType::JoggedRadius => DimGeom::JoggedRadius {
            center: d.definition_point,
            chord: d.def_point2,
            shown: d.def_point3,
            jog: d.def_point4,
            text_point: d.text_mid_point,
        },
        DimensionType::ArcLength => {
            let c = d.def_point4;
            DimGeom::ArcLength {
                center: c,
                radius: c.distance(d.def_point2),
                a1: (d.def_point2 - c).angle(),
                a2: (d.def_point3 - c).angle(),
                arc_point: d.definition_point,
                partial: d.arc_partial,
                leader: d.arc_leader,
            }
        }
    })
}

impl Document {
    /// Style used to draw a dimension: its style, the annotation scale for annotative
    /// styles and the per-dimension overrides.
    pub fn effective_dim_style(&self, d: &Dimension) -> DimStyle {
        let mut st = self.dim_styles.get(&d.style).cloned().unwrap_or_else(|| self.current_dim_style());
        if st.annotative {
            st.scale = self.header.annotation_scale.max(1e-9);
        }
        let o = &d.overrides;
        for (code, v) in &o.other {
            st.set_code(*code, v);
        }
        if let Some(v) = o.text_height {
            st.text_height = v;
        }
        if let Some(v) = o.arrow_size {
            st.arrow_size = v;
        }
        if let Some(v) = o.scale {
            st.scale = v;
        }
        if let Some(v) = o.text_just {
            st.text_just = v;
        }
        st
    }

    /// The blocks of AutoCAD arrowheads that the dimension styles and the overrides of
    /// the dimensions use and the drawing lacks (they must be in the file).
    pub fn missing_arrow_blocks(&self) -> Vec<Block> {
        let mut names: Vec<String> = self.dim_styles.iter().flat_map(|s| [s.arrow1.clone(), s.arrow2.clone(), s.leader_arrow.clone()]).collect();
        let dims = self.entities().chain(self.blocks().flat_map(|b| b.entities.iter()));
        for e in dims {
            if let EntityKind::Dimension(d) = &e.kind {
                names.extend(d.overrides.other.iter().filter(|o| (341..=344).contains(&o.0)).filter_map(|o| match &o.1 {
                    DimValue::Text(n) => Some(arrow_name(n)),
                    _ => None,
                }));
            }
        }
        names.sort();
        names.dedup();
        names
            .into_iter()
            .filter(|n| !self.blocks().any(|b| b.name.eq_ignore_ascii_case(n)))
            .filter_map(|n| {
                let mut b = Block::new(&n, Point2::ZERO);
                b.entities = arrow_block(&n)?.into_iter().map(|k| Entity::new(k).with_color(Color::ByBlock)).collect();
                Some(b)
            })
            .collect()
    }

    /// Regenerates every dimension accepted by `filter`; returns how many changed.
    pub fn regenerate_dimensions(&mut self, filter: impl Fn(&Dimension) -> bool) -> usize {
        let ids: Vec<EntityId> = self
            .entities()
            .filter(|e| matches!(&e.kind, EntityKind::Dimension(d) if filter(d)))
            .map(|e| e.id)
            .collect();
        ids.into_iter().filter(|id| self.regenerate_dimension(*id)).count()
    }

    /// Sets the annotation scale and redraws the dimensions of annotative styles.
    pub fn set_annotation_scale(&mut self, scale: f64) -> usize {
        self.header.annotation_scale = scale.max(1e-9);
        let annotative: Vec<String> = self.dim_styles.iter().filter(|s| s.annotative).map(|s| s.name.clone()).collect();
        self.regenerate_dimensions(|d| annotative.contains(&d.style))
    }

    fn build_dimension(&self, d: &Dimension) -> Option<DimBuild> {
        let g = geom_of(d)?;
        let st = self.effective_dim_style(d);
        // The definition of radii and diameters has the place of their text already.
        let placed = d.text_moved && !matches!(d.dim_type, DimensionType::Radius | DimensionType::Diameter | DimensionType::JoggedRadius);
        let look = DimLook { oblique: d.oblique, text_at: placed.then_some(d.text_mid_point), text_rotation: d.text_rotation };
        let built = build_look(&st, &g, None, &look);
        let mut built = if !d.text.is_empty() && d.text != "<>" {
            let txt = d.text.replace("<>", &built.text);
            build_look(&st, &g, Some(&txt), &look)
        } else {
            built
        };
        self.break_lines(d, &st, &mut built.entities);
        self.user_arrows(&mut built.entities);
        Some(built)
    }

    /// The arrowheads of a built dimension that are blocks the drawing lacks: drawn
    /// closed filled, as AutoCAD draws them.
    pub fn user_arrows(&self, entities: &mut [Entity]) {
        for e in entities {
            if let EntityKind::Insert(i) = &e.kind
                && self.block(&i.block).is_none()
            {
                e.kind = EntityKind::Solid(closed_filled(i.insert, Vec2::from_angle(i.rotation), i.scale.x));
            }
        }
    }

    /// The objects that can break the lines of a dimension.
    fn breaks_lines(k: &EntityKind) -> bool {
        matches!(
            k,
            EntityKind::Line(_) | EntityKind::Arc(_) | EntityKind::Circle(_) | EntityKind::Ellipse(_) | EntityKind::Polyline(_) | EntityKind::Spline(_) | EntityKind::XLine(_)
        )
    }

    /// The objects of the model space that cross the lines of `d` as it is drawn now
    /// (DIMBREAK Auto).
    pub fn crossing_dimension(&self, d: &Dimension) -> Vec<EntityId> {
        let Some(b) = self.build_dimension(&Dimension { breaks: vec![], ..d.clone() }) else { return vec![] };
        let st = self.effective_dim_style(d);
        let lines: Vec<draftwork_geom::Curve> = b.entities.iter().filter(|e| breakable(&e.kind, &st)).flat_map(|e| e.kind.curves()).collect();
        let Some(bb) = lines.iter().map(|c| c.bbox()).reduce(|a, b| a.union(&b)) else { return vec![] };
        let mut ids: Vec<EntityId> = self
            .query(&bb)
            .into_iter()
            .filter(|id| {
                self.entity(*id).is_some_and(|e| {
                    Self::breaks_lines(&e.kind) && e.kind.curves().iter().any(|c| lines.iter().any(|l| !draftwork_geom::intersect::intersect(l, c, 1e-9).is_empty()))
                })
            })
            .collect();
        ids.sort();
        ids
    }

    /// Cuts the dimension and extension lines of `d` where its breaks are.
    fn break_lines(&self, d: &Dimension, st: &DimStyle, entities: &mut Vec<Entity>) {
        if d.breaks.is_empty() {
            return;
        }
        let gap = st.break_size * st.scale / 2.0;
        let cutters: Vec<draftwork_geom::Curve> = d
            .breaks
            .iter()
            .filter_map(|b| match b {
                DimBreak::Object(id) => self.entity(*id).filter(|e| Self::breaks_lines(&e.kind)),
                DimBreak::Manual(..) => None,
            })
            .flat_map(|e| e.kind.curves())
            .collect();
        // A manual break is on the line nearest to its points.
        let off = |k: &EntityKind, p: Point2| match k {
            EntityKind::Line(l) => {
                let v = l.end - l.start;
                let t = ((p - l.start).dot(v) / v.dot(v).max(1e-300)).clamp(0.0, 1.0);
                p.distance(l.start + v * t)
            }
            EntityKind::Arc(a) => (p.distance(a.center) - a.radius).abs(),
            _ => f64::INFINITY,
        };
        let manual: Vec<(usize, Point2, Point2)> = d
            .breaks
            .iter()
            .filter_map(|b| match b {
                DimBreak::Manual(p, q) => {
                    let m = p.midpoint(*q);
                    let i = (0..entities.len()).filter(|i| breakable(&entities[*i].kind, st)).min_by(|a, b| off(&entities[*a].kind, m).total_cmp(&off(&entities[*b].kind, m)))?;
                    Some((i, *p, *q))
                }
                DimBreak::Object(_) => None,
            })
            .collect();
        let mut out = Vec::with_capacity(entities.len());
        for (i, e) in entities.drain(..).enumerate() {
            if !breakable(&e.kind, st) {
                out.push(e);
                continue;
            }
            let own = e.kind.curves();
            let hits: Vec<Point2> = cutters.iter().flat_map(|c| own.iter().flat_map(move |o| draftwork_geom::intersect::intersect(o, c, 1e-9))).collect();
            let mine: Vec<(Point2, Point2)> = manual.iter().filter(|m| m.0 == i).map(|m| (m.1, m.2)).collect();
            if hits.is_empty() && mine.is_empty() {
                out.push(e);
                continue;
            }
            // The parts left, as intervals of length (lines) or angle (arcs).
            let keep = |len: f64, cuts: &mut Vec<(f64, f64)>| -> Vec<(f64, f64)> {
                cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut parts = vec![];
                let mut at = 0.0;
                for (a, b) in cuts.iter() {
                    if *a > at {
                        parts.push((at, a.min(len)));
                    }
                    at = at.max(*b);
                }
                if at < len {
                    parts.push((at, len));
                }
                parts.into_iter().filter(|(a, b)| b - a > 1e-9).collect()
            };
            match &e.kind {
                EntityKind::Line(l) => {
                    let len = l.start.distance(l.end);
                    let dir = (l.end - l.start).normalize();
                    let along = |p: Point2| (p - l.start).dot(dir);
                    let mut cuts: Vec<(f64, f64)> = hits.iter().map(|p| (along(*p) - gap, along(*p) + gap)).collect();
                    cuts.extend(mine.iter().map(|(p, q)| (along(*p).min(along(*q)), along(*p).max(along(*q)))));
                    for (a, b) in keep(len, &mut cuts) {
                        let mut part = e.clone();
                        part.kind = EntityKind::Line(Line::new(l.start + dir * a, l.start + dir * b));
                        out.push(part);
                    }
                }
                EntityKind::Arc(arc) => {
                    let sweep = normalize_angle(arc.end_angle - arc.start_angle);
                    let along = |p: Point2| normalize_angle((p - arc.center).angle() - arc.start_angle);
                    let g = gap / arc.radius.max(1e-12);
                    let mut cuts: Vec<(f64, f64)> = hits.iter().map(|p| (along(*p) - g, along(*p) + g)).collect();
                    // A cut across the start comes back at the end.
                    let wrapped: Vec<(f64, f64)> = cuts.iter().filter(|c| c.0 < 0.0).map(|c| (c.0 + TAU, c.1 + TAU)).collect();
                    cuts.extend(wrapped);
                    cuts.extend(mine.iter().map(|(p, q)| {
                        let (a, b) = (along(*p), along(*q));
                        (a.min(b), a.max(b))
                    }));
                    for (a, b) in keep(sweep, &mut cuts) {
                        let mut part = e.clone();
                        part.kind = EntityKind::Arc(Arc { center: arc.center, radius: arc.radius, start_angle: arc.start_angle + a, end_angle: arc.start_angle + b });
                        out.push(part);
                    }
                }
                _ => out.push(e),
            }
        }
        *entities = out;
    }

    /// How a dimension is drawn from its definition points (`None` if unsupported).
    pub fn dimension_entities(&self, d: &Dimension) -> Option<Vec<Entity>> {
        self.build_dimension(d).map(|b| b.entities)
    }

    /// After a transformation: a scaled or mirrored dimension is drawn again (its text
    /// keeps the size of the style and reads the right way).
    pub fn refresh_dimension(&mut self, id: EntityId, t: &draftwork_geom::Affine2) {
        if (t.determinant() - 1.0).abs() > 1e-9 {
            self.regenerate_dimension(id);
        }
    }

    /// The document with every moved or rotated dimension in a block of its own, as the
    /// files need (model space, layouts and blocks).
    pub fn with_baked_dimensions(&self) -> std::borrow::Cow<'_, Document> {
        let moved = |e: &Entity| matches!(&e.kind, EntityKind::Dimension(d) if d.block_transform != draftwork_geom::Affine2::IDENTITY);
        if !self.entities().chain(self.blocks().flat_map(|b| b.entities.iter())).any(moved) {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut doc = self.clone();
        let mut n = 0;
        let mut new: Vec<Block> = vec![];
        let mut bake = |e: &Entity| -> Option<Entity> {
            let EntityKind::Dimension(d) = &e.kind else { return None };
            if !moved(e) {
                return None;
            }
            let src = self.block(&d.block)?;
            let name = loop {
                n += 1;
                let name = format!("*D{}", 9000 + n);
                if self.block(&name).is_none() {
                    break name;
                }
            };
            let mut b = Block::new(&name, src.base);
            b.entities = src.entities.iter().map(|x| x.transformed(&d.block_transform)).collect();
            new.push(b);
            let mut e = e.clone();
            if let EntityKind::Dimension(x) = &mut e.kind {
                x.block = name;
                x.block_transform = draftwork_geom::Affine2::IDENTITY;
            }
            e.touched = true;
            Some(e)
        };
        let model: Vec<Entity> = self.entities().filter_map(&mut bake).collect();
        doc.retain_block_entities(|e| {
            if let Some(b) = bake(e) {
                *e = b;
            }
            true
        });
        for e in model {
            doc.replace(e.id, e);
        }
        doc.insert_blocks(new);
        std::borrow::Cow::Owned(doc)
    }

    /// Regenerates the block geometry of a dimension from its definition points
    /// (after grip editing or a dimension style change). Returns false if unsupported.
    pub fn regenerate_dimension(&mut self, id: EntityId) -> bool {
        let Some(EntityKind::Dimension(d)) = self.entity(id).map(|e| e.kind.clone()) else { return false };
        let Some(x) = self.rebuilt_dimension(&d) else { return false };
        self.modify(id, |e| e.kind = EntityKind::Dimension(x))
    }

    /// `d` drawn again: in a new block, with its measurement and text point.
    pub(crate) fn rebuilt_dimension(&mut self, d: &Dimension) -> Option<Dimension> {
        let built = self.build_dimension(d)?;
        // Always a new block: the old one may be shared by a copy, and an undo needs it.
        let name = self.next_dim_block_name();
        let mut block = Block::new(&name, Point2::ZERO);
        block.entities = built.entities;
        self.insert_block(block);
        // The dimension line moved with its text (DIMTMOVE 0): its point there.
        let line = match (built.line_point, geom_of(d)) {
            (Some(lp), Some(DimGeom::Linear { angle, .. })) => {
                let n = Vec2::from_angle(angle).perp();
                Some(d.definition_point + n * (lp - d.definition_point).dot(n))
            }
            _ => None,
        };
        let mut x = d.clone();
        x.block = name;
        x.measurement = built.measurement;
        x.text_mid_point = built.text_point;
        x.block_transform = draftwork_geom::Affine2::IDENTITY;
        if let Some(p) = line {
            x.definition_point = p;
        }
        Some(x)
    }
}

impl Document {
    /// Unique name for a new anonymous dimension block.
    pub fn next_dim_block_name(&self) -> String {
        let mut n = self.blocks().count() + 1;
        loop {
            let name = format!("*D{n}");
            if self.block(&name).is_none() {
                return name;
            }
            n += 1;
        }
    }

    /// Current dimension style (falls back to ISO-25).
    pub fn current_dim_style(&self) -> DimStyle {
        self.dim_styles
            .get(&self.header.current_dim_style)
            .or_else(|| self.dim_styles.iter().next())
            .cloned()
            .unwrap_or_else(|| DimStyle::iso25("ISO-25"))
    }

    /// Creates a dimension entity (and its geometry block) with the current style.
    pub fn create_dimension(&mut self, geom: DimGeom) -> EntityId {
        self.new_dimension(geom, None)
    }

    /// Creates the dimension of the angle between two lines (as the ends of each) that
    /// contains `arc_point`, kept as the lines, as AutoCAD does: it follows them.
    pub fn create_line_angle(&mut self, first: [Point2; 2], second: [Point2; 2], arc_point: Point2) -> Option<EntityId> {
        let geom = angular_between(first, second, arc_point)?;
        Some(self.new_dimension(geom, Some((first, second))))
    }

    fn new_dimension(&mut self, geom: DimGeom, lines: Option<([Point2; 2], [Point2; 2])>) -> EntityId {
        let mut st = self.current_dim_style();
        if st.annotative {
            st.scale = self.header.annotation_scale.max(1e-9);
        }
        let mut built = build(&st, &geom, None);
        self.user_arrows(&mut built.entities);
        let name = self.next_dim_block_name();
        let mut block = Block::new(&name, Point2::ZERO);
        block.entities = built.entities;
        self.insert_block(block);
        let (dim_type, def, p2, p3, rotation) = match geom {
            DimGeom::Linear { p1, p2, line_point, angle, aligned } => {
                let n = Vec2::from_angle(angle).perp();
                let q2 = p2 + n * (line_point - p2).dot(n);
                (if aligned { DimensionType::Aligned } else { DimensionType::Linear }, q2, p1, p2, angle)
            }
            DimGeom::Radius { center, radius, text_point, chord } => {
                let on = center + (chord.unwrap_or(text_point) - center).normalize() * radius;
                (DimensionType::Radius, center, on, on, 0.0)
            }
            DimGeom::Diameter { center, radius, text_point, chord } => {
                let dir = (chord.unwrap_or(text_point) - center).normalize();
                (DimensionType::Diameter, center - dir * radius, center + dir * radius, center + dir * radius, 0.0)
            }
            DimGeom::Angular { vertex, a1, a2, arc_point } => {
                // The angle of an arc is measured at its ends, as AutoCAD does.
                let of_arc = |a: &Arc| {
                    a.center.distance(vertex) <= 1e-9 * (1.0 + vertex.x.abs().max(vertex.y.abs()))
                        && (Vec2::from_angle(a.start_angle) - Vec2::from_angle(a1)).length() < 1e-9
                        && (Vec2::from_angle(a.end_angle) - Vec2::from_angle(a2)).length() < 1e-9
                };
                let arc = self.entities().find_map(|e| match &e.kind {
                    EntityKind::Arc(a) if of_arc(a) => Some(a.radius),
                    _ => None,
                });
                let r = arc.unwrap_or_else(|| vertex.distance(arc_point));
                (DimensionType::Angular3Point, arc_point, vertex.polar(a1, r), vertex.polar(a2, r), 0.0)
            }
            DimGeom::Ordinate { origin, feature, end, .. } => (DimensionType::Ordinate, origin, feature, end, 0.0),
            DimGeom::ArcLength { center, radius, a1, a2, arc_point, .. } => {
                (DimensionType::ArcLength, arc_point, center.polar(a1, radius), center.polar(a2, radius), 0.0)
            }
            DimGeom::JoggedRadius { center, chord, shown, .. } => (DimensionType::JoggedRadius, center, chord, shown, 0.0),
        };
        let dim = Dimension {
            dim_type,
            block: name,
            style: st.name.clone(),
            definition_point: def,
            text_mid_point: built.text_point,
            def_point2: p2,
            def_point3: p3,
            def_point4: vertex_of(&geom),
            def_point5: Point2::ZERO,
            ordinate_x: matches!(geom, DimGeom::Ordinate { x: true, .. }),
            oblique: 0.0,
            assoc: vec![],
            // Placed by the user: AutoCAD must not move it when it draws it again.
            text_moved: matches!(geom, DimGeom::Radius { .. } | DimGeom::Diameter { .. } | DimGeom::JoggedRadius { .. }),
            text_rotation: 0.0,
            text: String::new(),
            measurement: built.measurement,
            rotation,
            block_transform: draftwork_geom::Affine2::IDENTITY,
            overrides: Default::default(),
            arc_partial: matches!(geom, DimGeom::ArcLength { partial: true, .. }),
            breaks: vec![],
            arc_leader: matches!(geom, DimGeom::ArcLength { leader: true, .. }),
        };
        let mut dim = dim;
        // AutoCAD keeps the second line in 13 and 14, the first in 15 and 10.
        if let (Some((first, second)), DimGeom::Angular { vertex, a1, a2, arc_point }) = (lines, geom) {
            // Its arc point at a third of the angle, as AutoCAD keeps it.
            let arc_point = vertex.polar(a1 + ccw_sweep(a1, a2) / 3.0, vertex.distance(arc_point));
            dim.dim_type = DimensionType::Angular;
            dim.def_point2 = second[0];
            dim.def_point3 = second[1];
            dim.def_point4 = first[0];
            dim.definition_point = first[1];
            dim.def_point5 = arc_point;
        }
        let refs = if self.header.dim_assoc { self.find_references(&dim) } else { vec![] };
        let mut e = self.new_entity(dim);
        e.color = self.header.current_color;
        let id = self.add(e);
        if !refs.is_empty() {
            self.set_references(id, refs);
        }
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_uses_comma_and_trims() {
        let st = DimStyle::iso25("ISO-25");
        assert_eq!(st.format(25.0), "25");
        assert_eq!(st.format(12.345), "12,35");
    }

    #[test]
    fn unit_formats() {
        let mut st = DimStyle::iso25("T");
        st.decimal_separator = '.';
        st.zero_suppression = 0;
        st.decimals = 2;
        assert_eq!(st.format(12.5), "12.50");
        st.zero_suppression = 4;
        assert_eq!(st.format(0.5), ".50");
        st.unit = LinearUnit::Scientific;
        st.zero_suppression = 0;
        assert_eq!(st.format(1250.0), "1.25E+03");
        assert_eq!(st.format(0.0125), "1.25E-02");
        // Architectural: 1/16" precision (4), feet and inches.
        st.unit = LinearUnit::Architectural;
        st.decimals = 4;
        assert_eq!(st.format(27.5), "2'-3 1/2\"");
        assert_eq!(st.format(24.0), "2'");
        assert_eq!(st.format(3.25), "3 1/4\"");
        st.zero_suppression = 1;
        assert_eq!(st.format(24.0), "2'-0\"");
        assert_eq!(st.format(3.25), "0'-3 1/4\"");
        // 11.999" rounds up to a whole foot.
        assert_eq!(st.format(23.999), "2'-0\"");
        st.zero_suppression = 0;
        st.unit = LinearUnit::Engineering;
        st.decimals = 2;
        assert_eq!(st.format(27.5), "2'-3.50\"");
        st.unit = LinearUnit::Fractional;
        st.decimals = 3;
        assert_eq!(st.format(12.375), "12 3/8");
        assert_eq!(st.format(0.5), "1/2");
        // Scale factor, rounding, prefix and suffix.
        st.unit = LinearUnit::Decimal;
        st.zero_suppression = 8;
        st.linear_factor = 2.0;
        st.round_off = 0.5;
        st.suffix = "L=<> mm".into();
        assert_eq!(st.format(10.2), "L=20.5 mm");
    }

    #[test]
    fn alternate_units_angles_and_limits() {
        let mut st = DimStyle::iso25("T");
        st.alt_units = true;
        st.alt_factor = 1.0 / 25.4;
        st.alt_decimals = 2;
        assert_eq!(st.format(25.4), "25,4 [1,00]");
        st.alt_suffix = "[]\"".into();
        assert_eq!(st.format(50.8), "50,8 [2,00\"]");
        st.alt_units = false;
        st.angle_decimals = Some(0);
        assert_eq!(st.format_angle(37.5), "38°");
        st.angle_unit = AngleUnit::DegMinSec;
        st.angle_decimals = Some(2);
        assert_eq!(st.format_angle(37.5), "37°30'");
        st.angle_decimals = Some(4);
        assert_eq!(st.format_angle(37.5125), "37°30'45\"");
        st.angle_unit = AngleUnit::Gradians;
        st.angle_decimals = Some(1);
        assert_eq!(st.format_angle(90.0), "100g");
        // Limits: two texts, the largest above.
        let g = DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(100.0, 0.0), line_point: Point2::new(0.0, 20.0), angle: 0.0, aligned: false };
        let mut st = DimStyle::iso25("L");
        st.limits = true;
        st.tol_plus = 0.2;
        st.tol_minus = 0.1;
        let texts: Vec<(String, f64)> = build(&st, &g, None)
            .entities
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Text(t) => Some((t.value.clone(), t.insert.y)),
                _ => None,
            })
            .collect();
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0].0, "100,2");
        assert_eq!(texts[1].0, "99,9");
        assert!(texts[0].1 > texts[1].1);
    }

    #[test]
    fn horizontal_linear_dimension() {
        let mut d = Document::new();
        let id = d.create_dimension(DimGeom::Linear {
            p1: Point2::new(0.0, 0.0),
            p2: Point2::new(100.0, 20.0),
            line_point: Point2::new(50.0, -15.0),
            angle: 0.0,
            aligned: false,
        });
        match &d.entity(id).unwrap().kind {
            EntityKind::Dimension(dim) => {
                assert!((dim.measurement - 100.0).abs() < 1e-9);
                let b = d.block(&dim.block).unwrap();
                // 2 extension lines + dimension line + 2 arrows + text.
                assert_eq!(b.entities.len(), 6);
            }
            _ => panic!(),
        }
        assert!(d.bbox_of(id).min.y < -14.0);
    }

    /// Height of the dimension text in the generated block.
    fn text_height_of(doc: &Document, id: EntityId) -> f64 {
        let Some(EntityKind::Dimension(d)) = doc.entity(id).map(|e| &e.kind) else { panic!() };
        doc.block(&d.block)
            .unwrap()
            .entities
            .iter()
            .find_map(|e| match &e.kind {
                EntityKind::Text(t) => Some(t.height),
                EntityKind::MText(t) => Some(t.height),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn text_placement_suppression_and_tolerances() {
        let g = DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(100.0, 0.0), line_point: Point2::new(0.0, 20.0), angle: 0.0, aligned: false };
        let lines = |b: &DimBuild| b.entities.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count();
        let texts = |b: &DimBuild| -> Vec<String> {
            b.entities.iter().filter_map(|e| match &e.kind {
                EntityKind::Text(t) => Some(t.value.clone()),
                _ => None,
            }).collect()
        };
        let mut st = DimStyle::iso25("T");
        // Above: 2 extension lines + 1 dimension line.
        assert_eq!(lines(&build(&st, &g, None)), 3);
        // Centered: the dimension line is split in two around the text.
        st.text_above = false;
        assert_eq!(lines(&build(&st, &g, None)), 4);
        // Both extension lines suppressed.
        st.suppress_ext1 = true;
        st.suppress_ext2 = true;
        assert_eq!(lines(&build(&st, &g, None)), 2);
        // Symmetric and stacked tolerances.
        st.tolerance = true;
        st.tol_plus = 0.1;
        st.tol_minus = 0.1;
        assert_eq!(texts(&build(&st, &g, None)), vec!["100".to_string(), "±0,1".to_string()]);
        st.tol_minus = 0.05;
        assert_eq!(texts(&build(&st, &g, None)), vec!["100".to_string(), "+0,1".to_string(), "-0,05".to_string()]);
        // The text style is used by the dimension text.
        st.text_style = "ISO".into();
        assert!(build(&st, &g, None).entities.iter().any(|e| matches!(&e.kind, EntityKind::Text(t) if t.style == "ISO")));
    }

    #[test]
    fn annotation_scale_and_overrides() {
        let mut doc = Document::new();
        let mut st = DimStyle::iso25("Anno");
        st.annotative = true;
        doc.dim_styles.insert(st);
        doc.header.current_dim_style = "Anno".into();
        let g = DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(100.0, 0.0), line_point: Point2::new(0.0, 20.0), angle: 0.0, aligned: false };
        let id = doc.create_dimension(g);
        assert!((text_height_of(&doc, id) - 2.5).abs() < 1e-9);
        // 1:20: text 2.5 mm on paper = 50 drawing units.
        assert_eq!(doc.set_annotation_scale(20.0), 1);
        assert!((text_height_of(&doc, id) - 50.0).abs() < 1e-9);
        // Override of the text height only for this dimension.
        doc.modify(id, |e| {
            if let EntityKind::Dimension(d) = &mut e.kind {
                d.overrides.text_height = Some(3.5);
            }
        });
        doc.regenerate_dimension(id);
        assert!((text_height_of(&doc, id) - 70.0).abs() < 1e-9);
    }

    #[test]
    fn angular_dimension_measures_degrees() {
        let st = DimStyle::iso25("ISO-25");
        let b = build(&st, &DimGeom::Angular { vertex: Point2::ZERO, a1: 0.0, a2: FRAC_PI_2, arc_point: Point2::new(10.0, 10.0) }, None);
        assert_eq!(b.text, "90°");
    }

    /// DIMFRAC: stacked fractions as AutoCAD draws them (its numbers, exploded).
    #[test]
    fn stacked_fractions() {
        let mut st = DimStyle::iso25("ISO-25");
        st.unit = LinearUnit::Fractional;
        st.decimals = 3;
        let g = |l: f64| DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(l, 0.0), line_point: Point2::new(0.0, 20.0), angle: 0.0, aligned: false };
        let parts = |st: &DimStyle, l: f64| {
            let b = build(st, &g(l), None);
            let texts: Vec<(String, f64, f64, f64)> = b.entities.iter().filter_map(|e| match &e.kind {
                EntityKind::Text(t) => Some((t.value.clone(), t.height, t.insert.y, t.insert.x)),
                _ => None,
            }).collect();
            let bars: Vec<Line> = b.entities.iter().filter_map(|e| match &e.kind {
                EntityKind::Line(l) if l.start.y > 20.0 => Some(*l),
                _ => None,
            }).collect();
            (texts, bars, b.text)
        };
        // Horizontal: the denominator on the base line, the numerator 1.333 heights
        // over it, the bar at 1.167 (AutoCAD: 20.668, 24.011, 23.595 with txt.shx).
        let (t, bars, text) = parts(&st, 100.5);
        assert_eq!(text, "100 1/2");
        let y = |v: &str| t.iter().find(|x| x.0 == v).unwrap().2;
        assert_eq!(t.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["100", "1", "2"]);
        let base = y("100");
        assert!((y("2") - base).abs() < 1e-9 && (y("1") - base - 3.3325).abs() < 1e-9 && (bars[0].start.y - base - 2.9175).abs() < 1e-9, "{t:?} {bars:?}");
        assert!((base - 20.625).abs() < 1e-9);
        // Diagonal: a slash between them.
        st.fraction_format = 1;
        let (t, bars, _) = parts(&st, 100.375);
        assert!(t.len() == 3 && bars.len() == 1 && bars[0].end.y - bars[0].start.y > 3.0, "{t:?} {bars:?}");
        // Not stacked: one text.
        st.fraction_format = 2;
        let (t, bars, _) = parts(&st, 100.5);
        assert!(t.len() == 1 && t[0].0 == "100 1/2" && bars.is_empty());
        // Architectural, the fraction half high (DIMTFAC 0.5): the inch mark after it.
        st.fraction_format = 0;
        st.unit = LinearUnit::Architectural;
        st.tol_height = 0.5;
        let (t, _, text) = parts(&st, 12.75);
        assert_eq!(text, "1'-0 3/4\"");
        assert_eq!(t.iter().map(|x| (x.0.as_str(), x.1)).collect::<Vec<_>>(), [("1'-0", 2.5), ("3", 1.25), ("4", 1.25), ("\"", 2.5)]);
    }

    /// DIMJUST: the text next to an extension line or along it, as AutoCAD places it.
    #[test]
    fn text_justification() {
        let mut st = DimStyle::iso25("ISO-25");
        let g = |l: f64| DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(l, 0.0), line_point: Point2::new(0.0, 20.0), angle: 0.0, aligned: false };
        // "100" is 5.4 wide: its edge an arrow and two gaps (2.5 + 1.25) from the line.
        let at = |st: &DimStyle, l: f64| build(st, &g(l), None).text_point;
        assert!(at(&st, 100.0).approx_eq(Point2::new(50.0, 20.0), 1e-9));
        st.text_just = 1;
        assert!(at(&st, 100.0).approx_eq(Point2::new(3.75 + 2.7, 20.0), 1e-9));
        st.text_just = 2;
        assert!(at(&st, 100.0).approx_eq(Point2::new(100.0 - 6.45, 20.0), 1e-9));
        // Where it does not fit: centered.
        assert!(at(&st, 8.0).approx_eq(Point2::new(4.0, 20.0), 1e-9));
        // Along the first extension line, three gaps beyond the dimension line; the
        // extension line goes on over it.
        st.text_just = 3;
        let b = build(&st, &g(100.0), None);
        assert!(b.text_point.approx_eq(Point2::new(0.0, 20.0 + 1.875 + 2.7), 1e-9), "{:?}", b.text_point);
        let top = b.entities.iter().filter_map(|e| match &e.kind {
            EntityKind::Line(l) if l.start.x == 0.0 && l.end.x == 0.0 => Some(l.end.y),
            _ => None,
        }).fold(0.0, f64::max);
        assert!((top - (20.0 + 2.5 + 5.4)).abs() < 1e-9, "{top}");
    }

    /// DIMATFIT, DIMTIX, DIMSOXD, DIMTOFL: arrows and text between the extension lines
    /// or outside them, where AutoCAD puts them for the same widths ("88" 3.6 wide,
    /// arrows 2.5, gap 0.625: the text needs 4.85, the arrows more than 6.25, both 11.1
    /// with the text in the line).
    #[test]
    fn fit_options() {
        let mut st = DimStyle::iso25("ISO-25");
        st.text_above = false;
        st.force_line = false;
        let g = |l: f64| DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(l, 0.0), line_point: Point2::new(0.0, -10.0), angle: 0.0, aligned: false };
        // (arrows inside, text inside); the text outside is beyond the second line.
        let place = |st: &DimStyle, l: f64| -> (bool, bool) {
            let b = build(st, &g(l), Some("88"));
            let arrows = b.entities.iter().filter_map(|e| match &e.kind {
                EntityKind::Solid(s) => Some((s.points[0].x + s.points[1].x + s.points[2].x) / 3.0),
                _ => None,
            });
            let inside: Vec<bool> = arrows.map(|x| x > 0.0 && x < l).collect();
            (inside.iter().all(|i| *i) && !inside.is_empty(), b.text_point.x < l)
        };
        let cases = [(4.75, 0), (5.0, 1), (6.25, 1), (6.5, 2), (11.0, 2), (11.25, 3)];
        // Per DIMATFIT 0..3, what each width gives: 0 all outside, 1 the text inside,
        // 2 the arrows inside, 3 both.
        let expect = |fit: u8, k: i32| match (fit, k) {
            (_, 3) => (true, true),
            (0, _) | (_, 0) => (false, false),
            (1, _) => (false, true),
            (2, 1) => (false, false),
            (_, 2) => (true, false),
            _ => (false, true),
        };
        for fit in 0..4 {
            st.fit = fit;
            for (l, k) in cases {
                assert_eq!(place(&st, l), expect(fit, k), "fit {fit} width {l}");
            }
        }
        // Text above the line: both inside once the arrows fit.
        st.text_above = true;
        st.fit = 3;
        assert_eq!(place(&st, 6.5), (true, true));
        assert_eq!(place(&st, 5.0), (false, true));
        // Outside: beyond the second extension line after its arrow, the line on
        // under the text; arrows outside with a line an arrow long.
        let b = build(&st, &g(2.0), Some("88"));
        assert!(b.text_point.approx_eq(Point2::new(2.0 + 5.0 + 0.625 + 1.8, -10.0), 1e-9), "{:?}", b.text_point);
        let lines: Vec<(f64, f64)> = b.entities.iter().filter_map(|e| match &e.kind {
            EntityKind::Line(l) if l.start.y == -10.0 && l.end.y == -10.0 => Some((l.start.x, l.end.x)),
            _ => None,
        }).collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines.iter().any(|l| (l.0 + 2.5).abs() < 1e-9 && (l.1 + 5.0).abs() < 1e-9) && lines.iter().any(|l| (l.0 - 4.5).abs() < 1e-9 && (l.1 - (2.0 + 5.0 + 1.25 + 3.6)).abs() < 1e-9), "{lines:?}");
        // DIMTOFL: the line between the extension lines too.
        st.force_line = true;
        assert_eq!(build(&st, &g(2.0), Some("88")).entities.iter().filter(|e| matches!(&e.kind, EntityKind::Line(l) if l.start.y == -10.0 && l.end.y == -10.0)).count(), 3);
        // DIMTIX: the text inside, the arrows out; DIMSOXD: no arrows outside.
        st.text_above = false;
        st.text_inside = true;
        assert_eq!(place(&st, 6.5), (false, true));
        st.suppress_outside_arrows = true;
        assert!(!build(&st, &g(6.5), Some("88")).entities.iter().any(|e| matches!(e.kind, EntityKind::Solid(_))));
        // A radius with the text outside: one arrow from outside, towards the text; in
        // a small circle the text inside goes back so its line is an arrow long.
        let st = DimStyle::iso25("ISO-25");
        let r = build(&st, &DimGeom::Radius { center: Point2::ZERO, radius: 3.0, text_point: Point2::new(1.0, 0.0), chord: None }, Some("R3"));
        assert!(r.text_point.approx_eq(Point2::new(3.0 - 5.0 - 0.625 - 1.8, 0.0), 1e-9), "{:?}", r.text_point);
        let r = build(&st, &DimGeom::Radius { center: Point2::ZERO, radius: 20.0, text_point: Point2::new(35.0, 0.0), chord: None }, None);
        let tips: Vec<f64> = r.entities.iter().filter_map(|e| match &e.kind {
            EntityKind::Solid(s) => Some((s.points[1].x + s.points[2].x) / 2.0),
            _ => None,
        }).collect();
        assert_eq!(tips, vec![22.5]);
    }

    /// DIMTIH, DIMTOH: horizontal text as AutoCAD places it ("42" 3.6 wide, text 2.5,
    /// arrows 2.5, gap 0.625): inside a sloped line centered on it, the line broken
    /// where it leaves the text box and gaps; outside after a horizontal line; a radius
    /// with a leader to the point picked and a horizontal line, drawn the same again
    /// from what it keeps.
    #[test]
    fn horizontal_text() {
        let mut st = DimStyle::iso25("ISO-25");
        st.inside_horizontal = true;
        st.outside_horizontal = true;
        let g = DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(30.0, 30.0), line_point: Point2::new(-5.0, 5.0), angle: std::f64::consts::FRAC_PI_4, aligned: true };
        let b = build(&st, &g, Some("42"));
        let texts: Vec<(Point2, f64)> = b.entities.iter().filter_map(|e| match &e.kind {
            EntityKind::Text(t) => Some((t.align_point.unwrap_or(t.insert), t.rotation)),
            _ => None,
        }).collect();
        assert_eq!(texts.len(), 1);
        assert!(texts[0].0.approx_eq(Point2::new(10.0, 20.0), 1e-9) && texts[0].1 == 0.0, "{texts:?}");
        // The box half 1.875 high: the line leaves it 1.875·√2 from the middle.
        let ends: Vec<f64> = b.entities.iter().filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some(l.start.distance(Point2::new(10.0, 20.0)).min(l.end.distance(Point2::new(10.0, 20.0)))).filter(|d| *d < 3.0),
            _ => None,
        }).collect();
        assert!(ends.len() == 2 && ends.iter().all(|e| (e - 1.875 * 2f64.sqrt()).abs() < 1e-9), "{ends:?}");
        // Too short for the text inside: out, after a line an arrow long.
        let g = DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(3.0, 3.0), line_point: Point2::new(-2.0, 4.0), angle: std::f64::consts::FRAC_PI_4, aligned: true };
        let b = build(&st, &g, Some("4"));
        let q2 = Point2::new(0.0, 6.0);
        let stub = q2 + Vec2::from_angle(std::f64::consts::FRAC_PI_4) * 5.0;
        assert!(b.entities.iter().any(|e| matches!(&e.kind, EntityKind::Line(l) if l.start.approx_eq(stub, 1e-9) && l.end.approx_eq(stub + Vec2::new(0.625 + 1.8, 0.0), 1e-9))), "{:?}", b.entities);
        // A radius with the text outside: leader to the point, a horizontal line; read
        // back (the point of the text kept), the same.
        let mut d = Document::new();
        let mut s2 = d.current_dim_style();
        s2.inside_horizontal = true;
        s2.outside_horizontal = true;
        s2.text_above = false;
        let name = s2.name.clone();
        d.dim_styles.insert(s2);
        d.header.current_dim_style = name;
        d.begin("T");
        let id = d.create_dimension(DimGeom::Radius { center: Point2::ZERO, radius: 20.0, text_point: Point2::new(28.0, 21.0), chord: None });
        d.commit();
        let lines = |d: &Document| -> Vec<Line> {
            let EntityKind::Dimension(x) = &d.entity(id).unwrap().kind else { panic!() };
            d.block(&x.block).unwrap().entities.iter().filter_map(|e| match &e.kind {
                EntityKind::Line(l) => Some(*l),
                _ => None,
            }).collect()
        };
        let before = lines(&d);
        assert!(before.iter().any(|l| l.start.approx_eq(Point2::new(28.0, 21.0), 1e-9) && l.end.approx_eq(Point2::new(30.5, 21.0), 1e-9)), "{before:?}");
        d.regenerate_dimension(id);
        let after = lines(&d);
        assert!(after.len() == before.len() && after.iter().zip(&before).all(|(a, b)| a.start.approx_eq(b.start, 1e-9) && a.end.approx_eq(b.end, 1e-9)), "{after:?}");
    }

    /// DIMTMOVE: a linear dimension whose text was moved, as AutoCAD draws it (text
    /// 2.5, gap 0.625, "30" 3.6 wide): its line moved there (0), a leader from the
    /// middle of the line to a line two gaps long before the text (1), the text alone
    /// with the line whole (2).
    #[test]
    fn moved_text() {
        let mut st = DimStyle::iso25("ISO-25");
        st.text_above = false;
        let g = DimGeom::Linear { p1: Point2::ZERO, p2: Point2::new(30.0, 0.0), line_point: Point2::new(15.0, -10.0), angle: 0.0, aligned: false };
        let look = DimLook { text_at: Some(Point2::new(45.0, -20.0)), ..Default::default() };
        let lines = |b: &DimBuild| -> Vec<(Point2, Point2)> { b.entities.iter().filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some((l.start, l.end)),
            _ => None,
        }).collect() };
        let has = |b: &DimBuild, a: (f64, f64), z: (f64, f64)| lines(b).iter().any(|l| l.0.approx_eq(Point2::new(a.0, a.1), 1e-9) && l.1.approx_eq(Point2::new(z.0, z.1), 1e-9));
        st.text_move = 0;
        let b = build_look(&st, &g, None, &look);
        assert!(has(&b, (0.0, -20.0), (30.0, -20.0)) && has(&b, (30.0, -20.0), (45.0 - 1.8 - 0.625, -20.0)), "{:?}", lines(&b));
        assert_eq!(b.line_point, Some(Point2::new(45.0, -20.0)));
        st.text_move = 1;
        let b = build_look(&st, &g, None, &look);
        assert!(has(&b, (0.0, -10.0), (30.0, -10.0)) && has(&b, (15.0, -10.0), (43.125, -20.0)) && has(&b, (43.125, -20.0), (44.375, -20.0)), "{:?}", lines(&b));
        assert!(b.text_point.approx_eq(Point2::new(45.0, -20.0), 1e-9));
        st.text_move = 2;
        let b = build_look(&st, &g, None, &look);
        assert_eq!(lines(&b).iter().filter(|l| l.0.y == -10.0 && l.1.y == -10.0).count(), 1, "{:?}", lines(&b));
    }

    /// DIMARCSYM: the arc symbol before the text, above it or none; DIMJOGANG: the jog.
    #[test]
    fn arc_symbol_and_jog_angle() {
        let mut st = DimStyle::iso25("ISO-25");
        let arc = DimGeom::ArcLength { center: Point2::ZERO, radius: 10.0, a1: 0.0, a2: FRAC_PI_2, arc_point: Point2::new(15.0, 15.0), partial: false, leader: false };
        // The arcs drawn besides the dimension arc: the symbol.
        let symbol = |st: &DimStyle| -> Vec<Arc> {
            build(st, &arc, None).entities.iter().filter_map(|e| match &e.kind {
                EntityKind::Arc(a) if a.center != Point2::ZERO => Some(*a),
                _ => None,
            }).collect()
        };
        assert_eq!(symbol(&st).len(), 1);
        st.arc_symbol = 1;
        let above = symbol(&st);
        // Over the text (at 45°), as AutoCAD draws it: radius 3.27, from 1.4° to 88.6°.
        assert!(above.len() == 1 && (above[0].radius - 3.2675).abs() < 1e-3 && (above[0].start_angle.to_degrees() - 1.4).abs() < 0.1, "{above:?}");
        st.arc_symbol = 2;
        assert!(symbol(&st).is_empty());
        // The jog at 60° from the dimension line, as AutoCAD draws it with DIMJOGANG 60.
        st.jog_angle = 60f64.to_radians();
        let jog = DimGeom::JoggedRadius { center: Point2::ZERO, chord: Point2::new(47.434165, 15.811388), shown: Point2::new(80.0, -20.0), jog: Point2::new(70.0, 0.0), text_point: Point2::new(60.0, 20.0) };
        let lines: Vec<Line> = build(&st, &jog, None).entities.iter().filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some(*l),
            _ => None,
        }).collect();
        let near = |a: Point2, b: Point2| a.distance(b) < 1e-3;
        assert!(lines.iter().any(|l| near(l.start, Point2::new(64.87564, -25.04145)) && near(l.end, Point2::new(75.12436, 25.04145))), "{lines:?}");
    }

    /// DIMBREAK: the lines of a dimension cut where objects cross them, as wide as the
    /// break size, or between two points; the gaps follow the objects.
    #[test]
    fn breaks() {
        let p = Point2::new;
        let mut d = Document::new();
        let lines = |d: &Document, id: EntityId| -> Vec<(i64, i64, i64, i64)> {
            let Some(EntityKind::Dimension(x)) = d.entity(id).map(|e| &e.kind) else { panic!() };
            let r = |v: f64| (v * 1000.0).round() as i64;
            let mut v: Vec<_> = d.block(&x.block).unwrap().entities.iter().filter_map(|e| match &e.kind {
                EntityKind::Line(l) => Some((r(l.start.x), r(l.start.y), r(l.end.x), r(l.end.y))),
                _ => None,
            }).collect();
            v.sort();
            v
        };
        let set = |d: &mut Document, id: EntityId, b: Vec<DimBreak>| {
            d.begin("break");
            d.modify(id, |e| {
                if let EntityKind::Dimension(x) = &mut e.kind {
                    x.breaks = b;
                }
            });
            d.regenerate_dimension(id);
            d.commit();
        };
        let dim = d.create_dimension(DimGeom::Linear { p1: p(0.0, 0.0), p2: p(100.0, 0.0), line_point: p(50.0, 20.0), angle: 0.0, aligned: false });
        let across = d.add(Entity::new(Line::new(p(30.0, -10.0), p(30.0, 40.0))));
        let along = d.add(Entity::new(Line::new(p(-10.0, 10.0), p(110.0, 10.0))));
        d.add(Entity::new(Line::new(p(200.0, 0.0), p(200.0, 50.0))));
        let x = |d: &Document| match &d.entity(dim).unwrap().kind {
            EntityKind::Dimension(x) => x.clone(),
            _ => panic!(),
        };
        assert_eq!(d.crossing_dimension(&x(&d)), vec![across, along]);
        // As AutoCAD draws them: 3.75 wide gaps in the dimension line and both
        // extension lines.
        set(&mut d, dim, vec![DimBreak::Object(across), DimBreak::Object(along)]);
        assert_eq!(lines(&d, dim), [
            (0, 625, 0, 8125), (0, 11875, 0, 21250), (0, 20000, 28125, 20000), (31875, 20000, 100000, 20000), (100000, 625, 100000, 8125), (100000, 11875, 100000, 21250)
        ]);
        // The object moved: the gap follows; erased: no gap; undone: back.
        d.begin("move");
        d.modify(across, |e| e.kind = EntityKind::Line(Line::new(p(60.0, -10.0), p(60.0, 40.0))));
        d.commit();
        assert!(lines(&d, dim).contains(&(61875, 20000, 100000, 20000)));
        d.begin("erase");
        d.erase(along);
        d.commit();
        assert!(lines(&d, dim).contains(&(0, 625, 0, 21250)));
        d.undo();
        assert!(lines(&d, dim).contains(&(0, 11875, 0, 21250)));
        // A manual break: between its points, on the dimension line.
        set(&mut d, dim, vec![DimBreak::Manual(p(20.0, 20.0), p(25.0, 20.0))]);
        assert_eq!(lines(&d, dim).iter().filter(|l| l.1 == 20000).copied().collect::<Vec<_>>(), [(0, 20000, 20000, 20000), (25000, 20000, 100000, 20000)]);
        // A wider break in the style.
        let mut st = d.current_dim_style();
        st.break_size = 10.0;
        d.dim_styles.insert(st);
        set(&mut d, dim, vec![DimBreak::Object(across)]);
        assert!(lines(&d, dim).contains(&(65000, 20000, 100000, 20000)), "{:?}", lines(&d, dim));
    }
}
