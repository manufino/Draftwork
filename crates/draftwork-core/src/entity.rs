// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! 2D graphic entity definitions.

use crate::color::Color;
use crate::style::LineWeight;
use draftwork_geom::{Affine2, Point2, Vec2};

/// Unique identifier of an entity in the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct EntityId(pub u64);

/// Entity with common properties.
#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub id: EntityId,
    pub layer: String,
    pub color: Color,
    /// Linetype name, or "ByLayer" / "ByBlock".
    pub linetype: String,
    pub linetype_scale: f64,
    pub lineweight: LineWeight,
    /// Z of the object: kept for the other programs, not used here.
    pub elevation: f64,
    /// Polyline: the linetype goes on through the vertices.
    pub plinegen: bool,
    /// Handle in the file it was read from (0: none), for what is kept of the file.
    pub source: u64,
    /// Changed since it was read.
    pub touched: bool,
    /// Not shown, whatever its layer (the hidden states of a dynamic block).
    pub invisible: bool,
    pub kind: EntityKind,
}

/// Properties of a part of an object (an attribute, the text of a leader).
#[derive(Clone, Debug, PartialEq)]
pub struct Props {
    pub layer: String,
    pub color: Color,
    pub linetype: String,
    pub linetype_scale: f64,
    pub lineweight: LineWeight,
}

impl Props {
    pub fn of(e: &Entity) -> Self {
        Self { layer: e.layer.clone(), color: e.color, linetype: e.linetype.clone(), linetype_scale: e.linetype_scale, lineweight: e.lineweight }
    }

    /// `kind` as an entity with these properties.
    pub fn entity(&self, kind: EntityKind) -> Entity {
        let mut e = Entity::new(kind);
        e.layer = self.layer.clone();
        e.color = self.color;
        e.linetype = self.linetype.clone();
        e.linetype_scale = self.linetype_scale;
        e.lineweight = self.lineweight;
        e
    }
}

impl Entity {
    /// Every layer the object names: its own and those of its parts.
    pub fn layers(&self) -> Vec<&String> {
        let mut v = vec![&self.layer];
        match &self.kind {
            EntityKind::Insert(i) => v.extend(i.attributes.iter().filter_map(|a| a.props.as_ref()).map(|p| &p.layer)),
            EntityKind::Leader(l) => v.extend(l.text_props.as_ref().map(|p| &p.layer)),
            _ => {}
        }
        v
    }

    pub fn layers_mut(&mut self) -> Vec<&mut String> {
        let mut v = vec![&mut self.layer];
        match &mut self.kind {
            EntityKind::Insert(i) => v.extend(i.attributes.iter_mut().filter_map(|a| a.props.as_mut()).map(|p| &mut p.layer)),
            EntityKind::Leader(l) => v.extend(l.text_props.as_mut().map(|p| &mut p.layer)),
            _ => {}
        }
        v
    }

    /// Is the layer used by the object or by one of its parts?
    pub fn uses_layer(&self, name: &str) -> bool {
        self.layers().iter().any(|l| l.eq_ignore_ascii_case(name))
    }

    /// New entity with ByLayer properties on layer "0".
    pub fn new(kind: impl Into<EntityKind>) -> Self {
        Self {
            id: EntityId(0),
            layer: "0".into(),
            color: Color::ByLayer,
            linetype: "ByLayer".into(),
            linetype_scale: 1.0,
            lineweight: LineWeight::ByLayer,
            elevation: 0.0,
            plinegen: false,
            source: 0,
            touched: false,
            invisible: false,
            kind: kind.into(),
        }
    }

    pub fn on_layer(mut self, layer: &str) -> Self {
        self.layer = layer.into();
        self
    }

    pub fn with_color(mut self, c: Color) -> Self {
        self.color = c;
        self
    }

    /// Copies the properties (layer, color, linetype, scale, lineweight) from another entity.
    pub fn with_props_of(mut self, o: &Entity) -> Self {
        self.layer = o.layer.clone();
        self.color = o.color;
        self.linetype = o.linetype.clone();
        self.linetype_scale = o.linetype_scale;
        self.lineweight = o.lineweight;
        self
    }

    pub fn type_name(&self) -> &'static str {
        self.kind.type_name()
    }

    pub fn transformed(&self, t: &Affine2) -> Entity {
        let mut e = self.clone();
        e.kind.transform(t);
        e.touched = true;
        e
    }
}

/// Entity-specific geometry.
#[derive(Clone, Debug, PartialEq)]
pub enum EntityKind {
    Line(Line),
    Circle(Circle),
    Arc(Arc),
    Ellipse(Ellipse),
    Polyline(Polyline),
    Point(PointEnt),
    Text(Text),
    MText(MText),
    Spline(Spline),
    Insert(Insert),
    Hatch(Hatch),
    Solid(Solid),
    Dimension(Dimension),
    XLine(XLine),
    /// Paper space viewport showing the model space.
    Viewport(Viewport),
    /// Leader with arrowhead and optional text (MLEADER / LEADER).
    Leader(Leader),
    /// Table with editable cells.
    Table(Table),
    /// Attribute definition (in a block definition).
    AttDef(AttDef),
    /// Raster image (IMAGE) referencing an image file.
    Image(Image),
    /// Multiline (MLINE): parallel lines along a path.
    MLine(MLine),
    /// Geometric tolerance (TOLERANCE, feature control frame).
    Tolerance(Tolerance),
}

impl EntityKind {
    /// DXF name of the entity.
    pub fn type_name(&self) -> &'static str {
        match self {
            EntityKind::Line(_) => "LINE",
            EntityKind::Circle(_) => "CIRCLE",
            EntityKind::Arc(_) => "ARC",
            EntityKind::Ellipse(_) => "ELLIPSE",
            EntityKind::Polyline(_) => "LWPOLYLINE",
            EntityKind::Point(_) => "POINT",
            EntityKind::Text(_) => "TEXT",
            EntityKind::MText(_) => "MTEXT",
            EntityKind::Spline(_) => "SPLINE",
            EntityKind::Insert(_) => "INSERT",
            EntityKind::Hatch(_) => "HATCH",
            EntityKind::Solid(_) => "SOLID",
            EntityKind::Dimension(_) => "DIMENSION",
            EntityKind::Viewport(_) => "VIEWPORT",
            EntityKind::Leader(_) => "LEADER",
            EntityKind::Table(_) => "TABLE",
            EntityKind::AttDef(_) => "ATTDEF",
            EntityKind::Image(_) => "IMAGE",
            EntityKind::MLine(_) => "MLINE",
            EntityKind::Tolerance(_) => "TOLERANCE",
            EntityKind::XLine(x) => {
                if x.ray {
                    "RAY"
                } else {
                    "XLINE"
                }
            }
        }
    }
}

macro_rules! impl_from_kind {
    ($($t:ident),*) => {
        $(impl From<$t> for EntityKind {
            fn from(v: $t) -> Self { EntityKind::$t(v) }
        })*
    };
}
impl_from_kind!(Line, Circle, Arc, Ellipse, Polyline, Text, MText, Spline, Insert, Hatch, Solid, Dimension, XLine, Viewport, Leader, Table, AttDef, Image, MLine, Tolerance);

impl From<PointEnt> for EntityKind {
    fn from(v: PointEnt) -> Self {
        EntityKind::Point(v)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub start: Point2,
    pub end: Point2,
}

impl Line {
    pub fn new(start: Point2, end: Point2) -> Self {
        Self { start, end }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    pub center: Point2,
    pub radius: f64,
}

/// Counter-clockwise arc (angles in radians).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arc {
    pub center: Point2,
    pub radius: f64,
    pub start_angle: f64,
    pub end_angle: f64,
}

impl Arc {
    pub fn start_point(&self) -> Point2 {
        self.center.polar(self.start_angle, self.radius)
    }
    pub fn end_point(&self) -> Point2 {
        self.center.polar(self.end_angle, self.radius)
    }
}

/// Ellipse or elliptical arc.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipse {
    pub center: Point2,
    /// Major semi-axis (vector relative to the center).
    pub major_axis: Vec2,
    /// Minor axis / major axis ratio.
    pub ratio: f64,
    pub start_param: f64,
    pub end_param: f64,
}

impl Ellipse {
    pub fn minor_axis(&self) -> Vec2 {
        self.major_axis.perp() * self.ratio
    }

    pub fn point_at(&self, u: f64) -> Point2 {
        self.center + self.major_axis * u.cos() + self.minor_axis() * u.sin()
    }

    pub fn is_full(&self) -> bool {
        let s = draftwork_geom::ccw_sweep(self.start_param, self.end_param);
        (s - std::f64::consts::TAU).abs() < 1e-9
    }
}

/// Polyline vertex with bulge and widths.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PolyVertex {
    pub pos: Point2,
    pub bulge: f64,
    pub start_width: f64,
    pub end_width: f64,
}

impl PolyVertex {
    pub fn new(pos: Point2) -> Self {
        Self { pos, ..Default::default() }
    }

    pub fn with_bulge(pos: Point2, bulge: f64) -> Self {
        Self { pos, bulge, ..Default::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Polyline {
    pub vertices: Vec<PolyVertex>,
    pub closed: bool,
    /// What a fitted or splined polyline was made from (PEDIT Fit and Spline, the
    /// curve-fit and spline-fit polylines of AutoCAD): Decurve brings it back.
    pub frame: Option<std::sync::Arc<PolyFrame>>,
}

/// The vertices a polyline was fitted or splined from.
#[derive(Clone, Debug, PartialEq)]
pub struct PolyFrame {
    /// Splined (a B-spline with the vertices as control points), else fitted (arcs
    /// through the vertices).
    pub spline: bool,
    pub vertices: Vec<PolyVertex>,
    /// Where the vertices of the curve were when it was made: the frame holds only
    /// while they are still there (any other edit leaves a plain polyline).
    pub curve: Vec<Point2>,
}

impl Polyline {
    pub fn from_points(pts: &[Point2], closed: bool) -> Self {
        Self { vertices: pts.iter().map(|p| PolyVertex::new(*p)).collect(), closed, frame: None }
    }

    /// The frame, if the polyline is still the curve made from it.
    pub fn frame(&self) -> Option<&PolyFrame> {
        let f = self.frame.as_deref()?;
        let near = |a: Point2, b: Point2| (a - b).length() <= 1e-9 * (1.0 + a.x.abs().max(a.y.abs()));
        (f.curve.len() == self.vertices.len() && f.vertices.len() >= 2 && f.curve.iter().zip(&self.vertices).all(|(c, v)| near(*c, v.pos))).then_some(f)
    }

    /// Records that the polyline is now the curve made from `frame`.
    pub fn set_frame(&mut self, spline: bool, frame: Vec<PolyVertex>) {
        let curve = self.vertices.iter().map(|v| v.pos).collect();
        self.frame = Some(std::sync::Arc::new(PolyFrame { spline, vertices: frame, curve }));
    }

    /// Number of segments.
    pub fn segment_count(&self) -> usize {
        let n = self.vertices.len();
        if n < 2 {
            0
        } else if self.closed {
            n
        } else {
            n - 1
        }
    }

    /// Start and end vertices (with bulge) of segment `i`.
    pub fn segment(&self, i: usize) -> (PolyVertex, PolyVertex) {
        let n = self.vertices.len();
        (self.vertices[i], self.vertices[(i + 1) % n])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointEnt {
    pub pos: Point2,
}

/// Horizontal alignment of TEXT (DXF code 72).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HAlign {
    #[default]
    Left,
    Center,
    Right,
    Aligned,
    Middle,
    Fit,
}

/// Vertical alignment of TEXT (DXF code 73).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VAlign {
    #[default]
    Baseline,
    Bottom,
    Middle,
    Top,
}

/// Single-line text.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub insert: Point2,
    /// Second alignment point (used when the alignment is not Left/Baseline).
    pub align_point: Option<Point2>,
    pub height: f64,
    pub rotation: f64,
    pub width_factor: f64,
    pub oblique: f64,
    pub value: String,
    pub style: String,
    pub h_align: HAlign,
    pub v_align: VAlign,
    /// Fields of the text (`%<\AcVar Date>%`...): the text with its field codes,
    /// `value` being what they give (see [`crate::fields`]).
    pub field: Option<String>,
}

impl Text {
    pub fn new(insert: Point2, height: f64, value: &str) -> Self {
        Self {
            insert,
            align_point: None,
            height,
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            value: value.into(),
            style: "Standard".into(),
            h_align: HAlign::Left,
            v_align: VAlign::Baseline,
            field: None,
        }
    }

    /// Effective reference point for the alignment.
    pub fn anchor(&self) -> Point2 {
        if self.h_align == HAlign::Left && self.v_align == VAlign::Baseline {
            self.insert
        } else {
            self.align_point.unwrap_or(self.insert)
        }
    }
}

/// Multiline text.
#[derive(Clone, Debug, PartialEq)]
pub struct MText {
    pub insert: Point2,
    pub height: f64,
    /// Width of the reference box (0 = no automatic wrapping).
    pub width: f64,
    pub rotation: f64,
    /// 1..9: TopLeft, TopCenter, TopRight, MiddleLeft, ..., BottomRight.
    pub attachment: u8,
    /// Content with the original MTEXT formatting codes.
    pub value: String,
    pub style: String,
    pub line_spacing: f64,
    /// Spacing: 1 at least, 2 exactly; direction of the text (1, 3, 5 by style).
    pub spacing_style: u8,
    pub direction: u8,
    /// Mask behind the text.
    pub background: Option<TextBackground>,
    /// Fields of the text, as for [`Text::field`].
    pub field: Option<String>,
}

/// Background of a text: its color (`None`: that of the drawing area) and how much
/// larger than the text it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextBackground {
    pub color: Option<Color>,
    pub scale: f64,
}

impl MText {
    pub fn new(insert: Point2, height: f64, value: &str) -> Self {
        Self {
            insert,
            height,
            width: 0.0,
            rotation: 0.0,
            attachment: 1,
            value: value.into(),
            style: "Standard".into(),
            line_spacing: 1.0,
            spacing_style: 1,
            direction: 1,
            background: None,
            field: None,
        }
    }

    /// Plain text lines, without formatting codes.
    pub fn plain_lines(&self) -> Vec<String> {
        crate::text::mtext_to_plain(&self.value).split('\n').map(str::to_string).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Spline {
    pub degree: usize,
    pub control_points: Vec<Point2>,
    pub weights: Vec<f64>,
    pub knots: Vec<f64>,
    pub fit_points: Vec<Point2>,
    pub closed: bool,
}

/// Block reference (also MINSERT with rows/columns).
#[derive(Clone, Debug, PartialEq)]
pub struct Insert {
    pub block: String,
    pub insert: Point2,
    pub scale: Vec2,
    pub rotation: f64,
    pub columns: u16,
    pub rows: u16,
    pub column_spacing: f64,
    pub row_spacing: f64,
    /// Attributes (ATTRIB) already placed in world coordinates.
    pub attributes: Vec<Attribute>,
    /// The multileader this insert shows.
    pub mleader: Option<std::sync::Arc<crate::mleader::MLeaderData>>,
    /// The visibility state chosen, of a dynamic block.
    pub state: Option<String>,
    /// The values given to its other parameters.
    pub records: Vec<crate::dynamic::Record>,
}

impl Insert {
    pub fn new(block: &str, insert: Point2) -> Self {
        Self {
            block: block.into(),
            insert,
            scale: Vec2::new(1.0, 1.0),
            rotation: 0.0,
            columns: 1,
            rows: 1,
            column_spacing: 0.0,
            row_spacing: 0.0,
            attributes: vec![],
            mleader: None,
            state: None,
            records: vec![],
        }
    }

    /// Block → world transform for cell (col, row), given the block base point.
    pub fn transform(&self, base: Point2, col: u16, row: u16) -> Affine2 {
        let offset = Vec2::new(col as f64 * self.column_spacing, row as f64 * self.row_spacing);
        Affine2::translation(-base + offset)
            .then(&Affine2::scale(self.scale.x, self.scale.y))
            .then(&Affine2::rotation(self.rotation))
            .then(&Affine2::translation(self.insert))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attribute {
    pub tag: String,
    pub text: Text,
    pub invisible: bool,
    /// Not shown by the visibility state of its block.
    pub hidden: bool,
    /// Its own properties (`None`: those of the insert).
    pub props: Option<Props>,
    /// Handle in the file it was read from (see `Entity::source`).
    pub source: u64,
}

/// Attribute definition (ATTDEF): placed in a block definition, it gives every
/// insert of the block an attribute with its own value.
///
/// `text` is the displayed text, whose value is the tag (as AutoCAD shows attribute
/// definitions); the default value is kept in `default`.
#[derive(Clone, Debug, PartialEq)]
pub struct AttDef {
    pub tag: String,
    pub prompt: String,
    pub default: String,
    pub text: Text,
    pub invisible: bool,
    /// Constant: same value in every insert, not asked when inserting.
    pub constant: bool,
    /// Preset: the default value is used without asking.
    pub preset: bool,
}

impl AttDef {
    pub fn new(insert: Point2, height: f64, tag: &str, prompt: &str, default: &str) -> Self {
        let tag = tag.trim().to_uppercase().replace(' ', "_");
        Self {
            text: Text::new(insert, height, &tag),
            tag,
            prompt: prompt.to_string(),
            default: default.to_string(),
            invisible: false,
            constant: false,
            preset: false,
        }
    }

    /// Changes the tag (kept in sync with the displayed text).
    pub fn set_tag(&mut self, tag: &str) {
        self.tag = tag.trim().to_uppercase().replace(' ', "_");
        self.text.value = self.tag.clone();
    }

    /// DXF flags (code 70): 1 invisible, 2 constant, 8 preset.
    pub fn flags(&self) -> i64 {
        self.invisible as i64 | (self.constant as i64) << 1 | (self.preset as i64) << 3
    }

    pub fn set_flags(&mut self, f: i64) {
        self.invisible = f & 1 != 0;
        self.constant = f & 2 != 0;
        self.preset = f & 8 != 0;
    }

    /// Text shown in an insert: the value placed with the insert transform.
    pub fn attribute(&self, value: &str, xf: &Affine2) -> Attribute {
        let mut k = EntityKind::Text(Text { value: String::new(), ..self.text.clone() });
        k.transform(xf);
        let EntityKind::Text(mut text) = k else { unreachable!() };
        // The fields of the default value, while the value is that.
        if value != self.default {
            text.field = None;
        }
        text.value = value.to_string();
        Attribute { tag: self.tag.clone(), text, invisible: self.invisible, hidden: false, props: None, source: 0 }
    }
}

/// Hatch boundary: vertices with bulge, always closed.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct HatchLoop {
    pub vertices: Vec<PolyVertex>,
}

/// Line family of a hatch pattern (already scaled and rotated, as in DXF).
#[derive(Clone, Debug, PartialEq)]
pub struct PatternLine {
    pub angle: f64,
    pub base: Point2,
    pub offset: Vec2,
    pub dashes: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hatch {
    pub pattern: String,
    pub solid: bool,
    pub angle: f64,
    pub scale: f64,
    pub loops: Vec<HatchLoop>,
    /// Pattern definition; when empty a predefined pattern (or ANSI31) is used.
    pub pattern_lines: Vec<PatternLine>,
    /// Islands (0 normal, 1 outermost, 2 ignored), pattern type (0 user, 1 predefined,
    /// 2 custom) and double lines: kept as in the file.
    pub flags: HatchFlags,
    /// A gradient fill instead of a pattern.
    pub gradient: Option<Box<Gradient>>,
}

/// A gradient fill: the colours blend over the area of the hatch.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    /// LINEAR, CYLINDER, INVCYLINDER, SPHERICAL, INVSPHERICAL, HEMISPHERICAL,
    /// INVHEMISPHERICAL, CURVED, INVCURVED.
    pub name: String,
    pub color1: crate::color::Rgb,
    pub color2: crate::color::Rgb,
    /// Radians.
    pub angle: f64,
    /// 0: centered; 0.25 and more moves the light towards one side.
    pub shift: f64,
    /// One colour blended with white or black, as `tint` says (0 dark, 1 light).
    pub one_color: bool,
    pub tint: f64,
}

impl Gradient {
    pub const NAMES: [&'static str; 9] = ["LINEAR", "CYLINDER", "INVCYLINDER", "SPHERICAL", "INVSPHERICAL", "HEMISPHERICAL", "INVHEMISPHERICAL", "CURVED", "INVCURVED"];

    /// The second colour, also when there is only one.
    pub fn second(&self) -> crate::color::Rgb {
        if !self.one_color {
            return self.color2;
        }
        let c = self.color1;
        let (to, k) = if self.tint >= 0.5 { (255.0, (self.tint - 0.5) * 2.0) } else { (0.0, (0.5 - self.tint) * 2.0) };
        let mix = |v: u8| (v as f64 + (to - v as f64) * k).round().clamp(0.0, 255.0) as u8;
        crate::color::Rgb(mix(c.0), mix(c.1), mix(c.2))
    }

    /// Where a point of the area is between the first colour (0) and the second (1):
    /// `u` along the direction of the gradient and `v` across it, both 0..1 over the area.
    pub fn amount(&self, u: f64, v: f64) -> f64 {
        let c = 0.5 - self.shift.clamp(-0.5, 0.5);
        let t = match self.name.to_ascii_uppercase().as_str() {
            "CYLINDER" => 1.0 - ((u - c).abs() / c.max(1.0 - c)),
            "INVCYLINDER" => (u - c).abs() / c.max(1.0 - c),
            "SPHERICAL" => 1.0 - ((u - c).hypot(v - 0.5) / 0.75),
            "INVSPHERICAL" => (u - c).hypot(v - 0.5) / 0.75,
            "HEMISPHERICAL" => 1.0 - ((u - c).hypot(v) / 1.1),
            "INVHEMISPHERICAL" => (u - c).hypot(v) / 1.1,
            "CURVED" => 1.0 - (1.0 - v).powi(2),
            "INVCURVED" => (1.0 - v).powi(2),
            _ => u,
        };
        t.clamp(0.0, 1.0)
    }

    pub fn color_at(&self, t: f64) -> crate::color::Rgb {
        let (a, b) = (self.color1, self.second());
        let mix = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round().clamp(0.0, 255.0) as u8;
        crate::color::Rgb(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HatchFlags {
    pub style: u8,
    pub kind: u8,
    pub double: bool,
}

impl Default for HatchFlags {
    fn default() -> Self {
        Self { style: 0, kind: 1, double: false }
    }
}

impl Hatch {
    /// Effective pattern lines: file definition, predefined pattern or ANSI31.
    pub fn effective_pattern(&self) -> Vec<PatternLine> {
        if !self.pattern_lines.is_empty() {
            return self.pattern_lines.clone();
        }
        predefined_pattern(&self.pattern, self.angle, self.scale)
            .or_else(|| predefined_pattern("ANSI31", self.angle, self.scale))
            .unwrap_or_default()
    }
}

/// Predefined patterns (subset of acadiso.pat): (angle, origin x, origin y, shift, spacing, dashes).
const PATTERNS: &[(&str, &[(f64, f64, f64, f64, f64, &[f64])])] = &[
    ("ANSI31", &[(45.0, 0.0, 0.0, 0.0, 3.175, &[])]),
    ("ANSI32", &[(45.0, 0.0, 0.0, 0.0, 9.525, &[]), (45.0, 4.49013, 0.0, 0.0, 9.525, &[])]),
    ("ANSI37", &[(45.0, 0.0, 0.0, 0.0, 3.175, &[]), (135.0, 0.0, 0.0, 0.0, 3.175, &[])]),
    ("NET", &[(0.0, 0.0, 0.0, 0.0, 3.175, &[]), (90.0, 0.0, 0.0, 0.0, 3.175, &[])]),
    ("LINE", &[(0.0, 0.0, 0.0, 0.0, 3.175, &[])]),
    ("DASH", &[(0.0, 0.0, 0.0, 3.175, 3.175, &[3.175, -3.175])]),
    ("SQUARE", &[(0.0, 0.0, 0.0, 0.0, 3.175, &[3.175, -3.175]), (90.0, 0.0, 0.0, 0.0, 3.175, &[3.175, -3.175])]),
    ("BRICK", &[(0.0, 0.0, 0.0, 0.0, 6.35, &[]), (90.0, 0.0, 0.0, 6.35, 6.35, &[6.35, -6.35]), (90.0, 6.35, 0.0, 6.35, 6.35, &[-6.35, 6.35])]),
    ("CROSS", &[(0.0, 0.0, 0.0, 6.35, 6.35, &[3.175, -9.525]), (90.0, 1.5875, -1.5875, 6.35, 6.35, &[3.175, -9.525])]),
    ("DOTS", &[(0.0, 0.0, 0.0, 0.79375, 1.5875, &[0.0, -1.5875])]),
];

/// Names of the available patterns (SOLID included).
pub fn pattern_names() -> Vec<&'static str> {
    let mut v = vec!["SOLID"];
    v.extend(PATTERNS.iter().map(|(n, _)| *n));
    v
}

/// Lines of a predefined pattern, rotated and scaled.
pub fn predefined_pattern(name: &str, angle: f64, scale: f64) -> Option<Vec<PatternLine>> {
    let (_, lines) = PATTERNS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name))?;
    let s = if scale > 0.0 { scale } else { 1.0 };
    Some(
        lines
            .iter()
            .map(|(a, ox, oy, dx, dy, dashes)| {
                let la = a.to_radians() + angle;
                PatternLine {
                    angle: la,
                    base: Point2::new(*ox, *oy).rotate(angle) * s,
                    offset: Vec2::new(*dx, *dy).rotate(la) * s,
                    dashes: dashes.iter().map(|d| d * s).collect(),
                }
            })
            .collect(),
    )
}

/// 2D SOLID: four vertices (DXF order 1,2,3,4 drawn as 1-2-4-3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    pub points: [Point2; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DimensionType {
    #[default]
    Linear,
    Aligned,
    Angular,
    Diameter,
    Radius,
    Angular3Point,
    Ordinate,
    /// Length of an arc (AutoCAD ARC_DIMENSION).
    ArcLength,
    /// Radius with a jogged line from another center (AutoCAD LARGE_RADIAL_DIMENSION):
    /// `definition_point` is the center, `def_point2` the point on the arc,
    /// `def_point3` the center shown, `def_point4` the jog.
    JoggedRadius,
}

/// Dimension. The displayed geometry lives in the anonymous block (*D...).
#[derive(Clone, Debug, PartialEq)]
pub struct Dimension {
    pub dim_type: DimensionType,
    pub block: String,
    pub style: String,
    pub definition_point: Point2,
    pub text_mid_point: Point2,
    pub def_point2: Point2,
    pub def_point3: Point2,
    /// Vertex of a 3-point angle, or start of the second line of a 2-line one (DXF 15).
    pub def_point4: Point2,
    /// Arc location of a 2-line angle (DXF 16).
    pub def_point5: Point2,
    /// Ordinate along X (along Y otherwise).
    pub ordinate_x: bool,
    /// Direction of the extension lines of a linear dimension (0 = perpendicular).
    pub oblique: f64,
    /// Objects of the model space its points follow (see `assoc.rs`).
    pub assoc: Vec<crate::assoc::DimRef>,
    /// The text was placed by the user: `text_mid_point` is its center.
    pub text_moved: bool,
    /// Angle of the text (0 = along the dimension line).
    pub text_rotation: f64,
    pub text: String,
    pub measurement: f64,
    pub rotation: f64,
    /// Transform applied after import (MOVE/ROTATE...) to the block geometry.
    pub block_transform: Affine2,
    /// Dimension style overrides of this dimension only (as AutoCAD DIMOVERRIDE).
    pub overrides: DimOverrides,
    /// Arc length of a part of the arc only (DIMARC Partial).
    pub arc_partial: bool,
    /// Arc length with a leader to the arc (DIMARC Leader).
    pub arc_leader: bool,
    /// Where its lines are broken (DIMBREAK).
    pub breaks: Vec<DimBreak>,
}

/// A break of the lines of a dimension (DIMBREAK).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DimBreak {
    /// Where an object of the model space crosses them, as wide as the break size of
    /// the style.
    Object(EntityId),
    /// Between two points, on the line nearest to them.
    Manual(Point2, Point2),
}

/// A value of a dimension style variable.
#[derive(Clone, Debug, PartialEq)]
pub enum DimValue {
    Int(i64),
    Real(f64),
    /// Text, or the name of what a handle refers to (text style, arrow block, linetype).
    Text(String),
    /// A handle as read from a file, until it is named.
    Handle(String),
}

impl DimValue {
    pub fn f(&self) -> f64 {
        match self {
            DimValue::Int(v) => *v as f64,
            DimValue::Real(v) => *v,
            _ => 0.0,
        }
    }

    pub fn i(&self) -> i64 {
        match self {
            DimValue::Int(v) => *v,
            DimValue::Real(v) => *v as i64,
            _ => 0,
        }
    }
}

/// Per-dimension overrides of the dimension style; `None` uses the style value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DimOverrides {
    /// DIMTXT
    pub text_height: Option<f64>,
    /// DIMASZ
    pub arrow_size: Option<f64>,
    /// DIMSCALE
    pub scale: Option<f64>,
    /// DIMJUST (DIMTEDIT left, right, center)
    pub text_just: Option<u8>,
    /// The other variables, by their DXF code, as AutoCAD lists them (DSTYLE xdata):
    /// units, precision, suffix, gaps, tolerances, arrows, colors...
    pub other: Vec<(i16, DimValue)>,
}

impl DimOverrides {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The value of the variable of DXF code `code`, when overridden.
    pub fn get(&self, code: i16) -> Option<&DimValue> {
        self.other.iter().find(|o| o.0 == code).map(|o| &o.1)
    }

    /// Overrides the variable of DXF code `code` (`None`: the style value again).
    pub fn set(&mut self, code: i16, value: Option<DimValue>) {
        self.other.retain(|o| o.0 != code);
        if let Some(v) = value {
            self.other.push((code, v));
            self.other.sort_by_key(|o| o.0);
        }
    }
}

/// Geometric tolerance (AutoCAD TOLERANCE): compartments separated by `%%v`, GDT
/// symbols as `{\Fgdt;x}`, rows separated by line breaks; sized by its dimension
/// style (see `tolerance.rs`).
#[derive(Clone, Debug, PartialEq)]
pub struct Tolerance {
    /// Middle of the left side of the first row.
    pub insert: Point2,
    /// Direction of the rows (unit).
    pub direction: Vec2,
    pub text: String,
    /// Dimension style.
    pub style: String,
}

/// A line of a multiline style.
#[derive(Clone, Debug, PartialEq)]
pub struct MLineElement {
    /// Offset from the multiline path (scaled by the multiline scale).
    pub offset: f64,
    pub color: Color,
    /// Linetype name ("BYLAYER", "BYBLOCK" or a linetype of the drawing).
    pub linetype: String,
}

/// Multiline style (AutoCAD MLINESTYLE), kept with each multiline.
#[derive(Clone, Debug, PartialEq)]
pub struct MLineStyle {
    pub name: String,
    pub description: String,
    /// DXF flags: 1 fill, 2 joints shown, 16 start line, 32 start inner arcs,
    /// 64 start round, 256 end line, 512 end inner arcs, 1024 end round.
    pub flags: i32,
    pub fill: Color,
    /// Angles of the end lines (radians, 90° = square).
    pub start_angle: f64,
    pub end_angle: f64,
    pub elements: Vec<MLineElement>,
}

impl MLineStyle {
    /// AutoCAD's STANDARD style: two lines 1 apart, square ends off.
    pub fn standard() -> Self {
        let el = |offset| MLineElement { offset, color: Color::ByLayer, linetype: "BYLAYER".into() };
        MLineStyle {
            name: "STANDARD".into(),
            description: String::new(),
            flags: 0,
            fill: Color::ByLayer,
            start_angle: std::f64::consts::FRAC_PI_2,
            end_angle: std::f64::consts::FRAC_PI_2,
            elements: vec![el(0.5), el(-0.5)],
        }
    }
}

/// A vertex of a multiline.
#[derive(Clone, Debug, PartialEq)]
pub struct MLineVertex {
    pub pos: Point2,
    /// Direction of the segment that starts here (unit).
    pub dir: Vec2,
    /// Direction along which the element lines are placed at this vertex (unit).
    pub miter: Vec2,
    /// For each element: distance along the miter, then the distances along the
    /// segment where its pieces start and end (breaks).
    pub params: Vec<Vec<f64>>,
    /// For each element: area fill parameters (kept as read).
    pub fills: Vec<Vec<f64>>,
}

/// Multiline (AutoCAD MLINE): the lines of its style along a path.
#[derive(Clone, Debug, PartialEq)]
pub struct MLine {
    pub style: MLineStyle,
    pub scale: f64,
    /// 0 top, 1 zero, 2 bottom.
    pub justification: i32,
    pub closed: bool,
    pub suppress_start: bool,
    pub suppress_end: bool,
    pub vertices: Vec<MLineVertex>,
}

impl MLine {
    /// Point of element `e` at vertex `i`.
    pub fn element_point(&self, i: usize, e: usize) -> Point2 {
        let v = &self.vertices[i];
        let d = v.params.get(e).and_then(|p| p.first()).copied().unwrap_or(0.0);
        v.pos + v.miter * d
    }

    /// The lines of each element: polylines, broken where the element has gaps.
    pub fn element_paths(&self) -> Vec<Vec<Vec<Point2>>> {
        let n = self.vertices.len();
        let segs = if self.closed { n } else { n.saturating_sub(1) };
        let count = self.vertices.first().map_or(0, |v| v.params.len());
        let mut out = vec![];
        for e in 0..count {
            let mut pieces: Vec<Vec<Point2>> = vec![];
            let mut cur: Vec<Point2> = vec![];
            for i in 0..segs {
                let j = (i + 1) % n;
                let (a, b) = (self.element_point(i, e), self.element_point(j, e));
                let dir = self.vertices[i].dir;
                let len = (b - a).length();
                let breaks: &[f64] = self.vertices[i].params.get(e).map_or(&[], |p| if p.len() > 1 { &p[1..] } else { &[] });
                let whole = breaks.len() <= 1 && breaks.first().is_none_or(|d| d.abs() < 1e-12);
                if whole {
                    if cur.is_empty() {
                        cur.push(a);
                    }
                    cur.push(b);
                    continue;
                }
                // Pieces [d0, d1], [d2, d3]... along the segment; an odd last one runs to its end.
                if cur.len() > 1 {
                    pieces.push(std::mem::take(&mut cur));
                }
                cur.clear();
                let mut k = 0;
                while k < breaks.len() {
                    let s = breaks[k].clamp(0.0, len);
                    let t = breaks.get(k + 1).copied().unwrap_or(len).clamp(0.0, len);
                    if t > s + 1e-12 {
                        let piece = vec![a + dir * s, a + dir * t];
                        if k + 1 >= breaks.len() {
                            // Runs to the end of the segment: may continue on the next one.
                            cur = piece;
                        } else {
                            pieces.push(piece);
                        }
                    }
                    k += 2;
                }
            }
            if cur.len() > 1 {
                pieces.push(cur);
            }
            out.push(pieces);
        }
        out
    }

    /// The two outermost elements (smallest and largest offset).
    pub fn outer_elements(&self) -> Option<(usize, usize)> {
        let els = &self.style.elements;
        let count = self.vertices.first().map_or(0, |v| v.params.len()).min(els.len().max(1));
        if count == 0 {
            return None;
        }
        let by = |f: fn(f64, f64) -> bool| (0..count).reduce(|a, b| if f(els.get(b).map_or(0.0, |x| x.offset), els.get(a).map_or(0.0, |x| x.offset)) { b } else { a });
        Some((by(|x, y| x < y)?, by(|x, y| x > y)?))
    }
}

/// Raster image (AutoCAD IMAGE): an image file placed by its lower-left corner and
/// the vectors of one pixel along its width and its height.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    /// Lower-left corner of the image.
    pub insert: Point2,
    /// One pixel along the width (the image is `u * width` wide).
    pub u: Vec2,
    /// One pixel along the height, upwards.
    pub v: Vec2,
    /// Size in pixels.
    pub width: f64,
    pub height: f64,
    /// Image file as stored in the drawing (absolute, or relative to the drawing).
    pub path: String,
    /// Clipping polygon in pixel coordinates (pixel centers at integer positions,
    /// row 0 at the top; the whole image is -0.5..width-0.5 × -0.5..height-0.5).
    /// Empty: the whole image.
    pub clip: Vec<Point2>,
    /// The clipping polygon is used (AutoCAD code 280).
    pub clipping: bool,
    /// Display flags (AutoCAD code 70: 1 show, 2 show when not aligned, 4 use
    /// the clipping boundary, 8 transparency).
    pub display: i32,
    pub brightness: u8,
    pub contrast: u8,
    pub fade: u8,
}

impl Image {
    pub fn new(path: &str, insert: Point2, width: f64, height: f64, pixel: f64) -> Self {
        Image {
            insert,
            u: Vec2::new(pixel, 0.0),
            v: Vec2::new(0.0, pixel),
            width,
            height,
            path: path.into(),
            clip: vec![],
            clipping: false,
            display: 7,
            brightness: 50,
            contrast: 50,
            fade: 0,
        }
    }

    /// A point in pixel coordinates in the drawing.
    pub fn pixel_to_world(&self, p: Point2) -> Point2 {
        self.insert + self.u * (p.x + 0.5) + self.v * (self.height - 0.5 - p.y)
    }

    /// Corners of the whole image: lower-left, lower-right, upper-right, upper-left.
    pub fn corners(&self) -> [Point2; 4] {
        let (u, v) = (self.u * self.width, self.v * self.height);
        [self.insert, self.insert + u, self.insert + u + v, self.insert + v]
    }

    /// The visible outline in the drawing: the clipping polygon when clipping is
    /// on, otherwise the corners.
    pub fn boundary(&self) -> Vec<Point2> {
        if self.clipped() {
            self.clip.iter().map(|p| self.pixel_to_world(*p)).collect()
        } else {
            self.corners().to_vec()
        }
    }

    /// Whether the clipping polygon is used.
    pub fn clipped(&self) -> bool {
        self.clipping && self.clip.len() >= 3
    }
}

/// Infinite construction line (XLINE) or ray (RAY).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct XLine {
    pub base: Point2,
    pub direction: Vec2,
    pub ray: bool,
}

/// Leader (AutoCAD MLEADER / LEADER): a polyline starting at the arrowhead and
/// ending at the landing, with an optional multiline text placed after the landing.
#[derive(Clone, Debug, PartialEq)]
pub struct Leader {
    /// Arrowhead first, landing end last.
    pub vertices: Vec<Point2>,
    pub arrow: bool,
    pub arrow_size: f64,
    /// Dimension style.
    pub style: String,
    /// A curve through the vertices.
    pub spline: bool,
    pub text: Option<MText>,
    /// Properties of the text (`None`: those of the leader).
    pub text_props: Option<Props>,
}

/// Table (AutoCAD TABLE): a grid of cells with text, the first row optionally a
/// title spanning every column. `insert` is the top-left corner.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub insert: Point2,
    pub rotation: f64,
    pub row_heights: Vec<f64>,
    pub col_widths: Vec<f64>,
    /// Cell texts, row by row (rows x cols).
    pub cells: Vec<String>,
    pub text_height: f64,
    /// The first row is a title merged across the columns.
    pub title: bool,
}

impl Table {
    pub fn new(insert: Point2, rows: usize, cols: usize, row_height: f64, col_width: f64, text_height: f64) -> Self {
        Self {
            insert,
            rotation: 0.0,
            row_heights: vec![row_height; rows.max(1)],
            col_widths: vec![col_width; cols.max(1)],
            cells: vec![String::new(); rows.max(1) * cols.max(1)],
            text_height,
            title: true,
        }
    }

    pub fn rows(&self) -> usize {
        self.row_heights.len()
    }

    pub fn cols(&self) -> usize {
        self.col_widths.len()
    }

    pub fn cell(&self, r: usize, c: usize) -> &str {
        self.cells.get(r * self.cols() + c).map(String::as_str).unwrap_or("")
    }

    pub fn cell_mut(&mut self, r: usize, c: usize) -> Option<&mut String> {
        let cols = self.cols();
        self.cells.get_mut(r * cols + c)
    }

    pub fn width(&self) -> f64 {
        self.col_widths.iter().sum()
    }

    pub fn height(&self) -> f64 {
        self.row_heights.iter().sum()
    }

    /// Local (unrotated) point → world point; local Y grows downwards from the top.
    pub fn to_world(&self, x: f64, y_down: f64) -> Point2 {
        self.insert + Vec2::new(x, -y_down).rotate(self.rotation)
    }

    /// Corners: top-left, top-right, bottom-right, bottom-left.
    pub fn corners(&self) -> [Point2; 4] {
        let (w, h) = (self.width(), self.height());
        [self.to_world(0.0, 0.0), self.to_world(w, 0.0), self.to_world(w, h), self.to_world(0.0, h)]
    }

    /// Grid lines (world coordinates); the title row has no inner vertical lines.
    pub fn grid_lines(&self) -> Vec<[Point2; 2]> {
        let (w, h) = (self.width(), self.height());
        let mut v = vec![];
        let mut y = 0.0;
        for r in 0..=self.rows() {
            v.push([self.to_world(0.0, y), self.to_world(w, y)]);
            if r < self.rows() {
                y += self.row_heights[r];
            }
        }
        let top = if self.title { self.row_heights.first().copied().unwrap_or(0.0) } else { 0.0 };
        let mut x = 0.0;
        for c in 0..=self.cols() {
            let start = if c == 0 || c == self.cols() { 0.0 } else { top };
            v.push([self.to_world(x, start), self.to_world(x, h)]);
            if c < self.cols() {
                x += self.col_widths[c];
            }
        }
        v
    }

    /// Rebuilds a table from its drawing (the anonymous "*T" block AutoCAD keeps
    /// for every table): the horizontal and vertical grid lines give the rows and
    /// the columns, each text goes to the cell that contains its insertion point.
    /// The first row is a title when no inner column line crosses it. Texts are
    /// `(insertion point, MTEXT value, height, rotation)`; the result is in the
    /// same coordinates, with `insert` at the top-left corner. A rotated table
    /// (AutoCAD rotates the block drawing, not the insert) takes the direction of
    /// its texts, or of its longest line with the origin at the top-left corner.
    /// `None` without a grid.
    pub fn from_grid(lines: &[[Point2; 2]], texts: &[(Point2, String, f64, f64)]) -> Option<Table> {
        let angle = Self::grid_angle(lines, texts);
        let un = |p: &Point2| p.rotate(-angle);
        let lines: Vec<[Point2; 2]> = lines.iter().map(|[a, b]| [un(a), un(b)]).collect();
        let texts: Vec<(Point2, String, f64)> = texts.iter().map(|(p, v, h, _)| (un(p), v.clone(), *h)).collect();
        let mut t = Self::from_axis_grid(&lines, &texts)?;
        t.insert = t.insert.rotate(angle);
        t.rotation = angle;
        Some(t)
    }

    /// Direction of a table drawing (see [`Table::from_grid`]).
    fn grid_angle(lines: &[[Point2; 2]], texts: &[(Point2, String, f64, f64)]) -> f64 {
        use std::f64::consts::FRAC_PI_2;
        if let Some((_, _, _, r)) = texts.first() {
            return *r;
        }
        let Some([a, b]) = lines.iter().max_by(|x, y| x[0].distance(x[1]).total_cmp(&y[0].distance(y[1]))) else {
            return 0.0;
        };
        let d = *b - *a;
        let base = d.y.atan2(d.x).rem_euclid(FRAC_PI_2);
        let base = if base > FRAC_PI_2 / 2.0 { base - FRAC_PI_2 } else { base };
        if base.abs() < 1e-9 {
            return 0.0;
        }
        // Of the four orientations, the one that puts the origin at the top-left.
        (0..4)
            .map(|k| base + k as f64 * FRAC_PI_2)
            .find(|&ang| {
                let pts: Vec<Point2> = lines.iter().flatten().map(|p| p.rotate(-ang)).collect();
                let min_x = pts.iter().map(|p| p.x).fold(f64::MAX, f64::min);
                let max_y = pts.iter().map(|p| p.y).fold(f64::MIN, f64::max);
                let tol = 1e-6 * (1.0 + d.length());
                min_x.abs() <= tol && max_y.abs() <= tol
            })
            .unwrap_or(base)
    }

    /// [`Table::from_grid`] for an unrotated drawing.
    fn from_axis_grid(lines: &[[Point2; 2]], texts: &[(Point2, String, f64)]) -> Option<Table> {
        let (mut lo, mut hi) = (Point2::new(f64::MAX, f64::MAX), Point2::new(f64::MIN, f64::MIN));
        for p in lines.iter().flatten() {
            lo = Point2::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Point2::new(hi.x.max(p.x), hi.y.max(p.y));
        }
        let eps = ((hi.x - lo.x).abs() + (hi.y - lo.y).abs()).max(1e-9) * 1e-6;
        let (mut xs, mut ys) = (vec![], vec![]);
        let mut verticals: Vec<(f64, f64, f64)> = vec![];
        for [a, b] in lines {
            let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
            if dy <= eps && dx > eps {
                ys.push(a.y);
            } else if dx <= eps && dy > eps {
                xs.push(a.x);
                verticals.push((a.x, a.y.min(b.y), a.y.max(b.y)));
            }
        }
        let unique = |v: &mut Vec<f64>| {
            v.sort_by(|a, b| a.total_cmp(b));
            v.dedup_by(|a, b| (*a - *b).abs() <= eps * 10.0);
        };
        unique(&mut xs);
        unique(&mut ys);
        ys.reverse(); // top to bottom
        if xs.len() < 2 || ys.len() < 2 || xs.len() > 1001 || ys.len() > 10001 {
            return None;
        }
        let (rows, cols) = (ys.len() - 1, xs.len() - 1);
        let mid = (ys[0] + ys[1]) / 2.0;
        let title = rows > 1
            && cols > 1
            && !verticals.iter().any(|(x, y0, y1)| {
                *x > xs[0] + eps * 10.0 && *x < xs[cols] - eps * 10.0 && *y0 <= mid && *y1 >= mid
            });
        let mut cells = vec![String::new(); rows * cols];
        let mut heights = vec![];
        for (p, value, h) in texts {
            let c = (0..cols).find(|&c| p.x < xs[c + 1]).unwrap_or(cols - 1);
            let r = (0..rows).find(|&r| p.y > ys[r + 1]).unwrap_or(rows - 1);
            let c = if title && r == 0 { 0 } else { c };
            if !(title && r == 0) {
                heights.push(*h);
            }
            let text = crate::text::mtext_to_plain(value);
            let cell = &mut cells[r * cols + c];
            if !cell.is_empty() {
                cell.push('\n');
            }
            cell.push_str(&text);
        }
        heights.sort_by(|a, b| a.total_cmp(b));
        let row_heights: Vec<f64> = ys.windows(2).map(|w| w[0] - w[1]).collect();
        let text_height = heights.get(heights.len() / 2).copied().unwrap_or(row_heights[rows - 1] * 0.4);
        Some(Table {
            insert: Point2::new(xs[0], ys[0]),
            rotation: 0.0,
            row_heights,
            col_widths: xs.windows(2).map(|w| w[1] - w[0]).collect(),
            cells,
            text_height,
            title,
        })
    }

    /// Non-empty cell texts with the world point of the cell center.
    pub fn cell_texts(&self) -> Vec<(Point2, String)> {
        let mut out = vec![];
        let mut y = 0.0;
        for r in 0..self.rows() {
            let rh = self.row_heights[r];
            let mut x = 0.0;
            for c in 0..self.cols() {
                let cw = self.col_widths[c];
                let txt = self.cell(r, c);
                if r == 0 && self.title {
                    // Title: the first cell spans the whole width.
                    if c == 0 && !txt.is_empty() {
                        out.push((self.to_world(self.width() / 2.0, y + rh / 2.0), txt.to_string()));
                    }
                } else if !txt.is_empty() {
                    out.push((self.to_world(x + cw / 2.0, y + rh / 2.0), txt.to_string()));
                }
                x += cw;
            }
            y += rh;
        }
        out
    }

    /// Inserts a row after `r` (copying its height) or removes row `r`.
    pub fn insert_row(&mut self, r: usize) {
        let cols = self.cols();
        let r = r.min(self.rows() - 1);
        self.row_heights.insert(r + 1, self.row_heights[r]);
        let at = (r + 1) * cols;
        self.cells.splice(at..at, std::iter::repeat_n(String::new(), cols));
    }

    pub fn remove_row(&mut self, r: usize) {
        if self.rows() > 1 && r < self.rows() {
            let cols = self.cols();
            self.row_heights.remove(r);
            self.cells.drain(r * cols..(r + 1) * cols);
        }
    }

    /// Inserts a column after `c` (copying its width) or removes column `c`.
    pub fn insert_col(&mut self, c: usize) {
        let c = c.min(self.cols() - 1);
        let (rows, cols) = (self.rows(), self.cols());
        self.col_widths.insert(c + 1, self.col_widths[c]);
        for r in (0..rows).rev() {
            self.cells.insert(r * cols + c + 1, String::new());
        }
    }

    pub fn remove_col(&mut self, c: usize) {
        if self.cols() > 1 && c < self.cols() {
            let (rows, cols) = (self.rows(), self.cols());
            self.col_widths.remove(c);
            for r in (0..rows).rev() {
                self.cells.remove(r * cols + c);
            }
        }
    }
}

/// Paper space viewport (DXF VIEWPORT): a window on the paper showing part of the model.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Viewport {
    /// Center on the paper (paper units).
    pub center: Point2,
    pub width: f64,
    pub height: f64,
    /// Model space point at the center of the viewport.
    pub view_center: Point2,
    /// Model space height shown by the viewport.
    pub view_height: f64,
    /// Viewport id: 1 is the paper space "viewport" itself and is not drawn.
    pub id: i32,
    /// Clipping boundary on the paper: the viewport shows the model inside this
    /// polygon only (and is drawn as it), instead of its rectangle.
    pub clip: Option<Vec<Point2>>,
    /// Layers frozen in this viewport only (names).
    pub frozen_layers: Vec<String>,
}

impl Viewport {
    /// The outline of the viewport on the paper: the clipping polygon, or the rectangle.
    pub fn outline(&self) -> Vec<Point2> {
        match &self.clip {
            Some(c) if c.len() >= 3 => c.clone(),
            _ => self.corners().to_vec(),
        }
    }

    /// Clips the viewport to `poly` (paper coordinates): its rectangle becomes the
    /// polygon's extents and the model stays where it is on the paper. `None` removes
    /// the clipping (the rectangle stays).
    pub fn set_clip(&mut self, poly: Option<Vec<Point2>>) {
        let Some(poly) = poly.filter(|p| p.len() >= 3) else {
            self.clip = None;
            return;
        };
        let (mut lo, mut hi) = (poly[0], poly[0]);
        for p in &poly {
            lo = Point2::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Point2::new(hi.x.max(p.x), hi.y.max(p.y));
        }
        let s = self.scale();
        let c = Point2::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
        self.view_center = self.view_center + (c - self.center) / s;
        self.center = c;
        self.width = hi.x - lo.x;
        self.height = hi.y - lo.y;
        self.view_height = self.height / s;
        self.clip = Some(poly);
    }

    /// Whether `layer` is frozen in this viewport.
    pub fn is_frozen(&self, layer: &str) -> bool {
        self.frozen_layers.iter().any(|l| l.eq_ignore_ascii_case(layer))
    }

    /// Model → paper scale factor.
    pub fn scale(&self) -> f64 {
        if self.view_height.abs() > 1e-12 { self.height / self.view_height } else { 1.0 }
    }

    /// Model space → paper space transform.
    pub fn model_to_paper(&self) -> Affine2 {
        Affine2::translation(-self.view_center)
            .then(&Affine2::scale(self.scale(), self.scale()))
            .then(&Affine2::translation(self.center))
    }

    pub fn corners(&self) -> [Point2; 4] {
        let (w, h) = (self.width / 2.0, self.height / 2.0);
        let c = self.center;
        [Point2::new(c.x - w, c.y - h), Point2::new(c.x + w, c.y - h), Point2::new(c.x + w, c.y + h), Point2::new(c.x - w, c.y + h)]
    }
}

/// Paper space layout (tab).
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub name: String,
    /// Block holding the paper space entities (e.g. "*Paper_Space").
    pub block: String,
    /// Paper size in paper units (usually mm).
    pub paper_width: f64,
    pub paper_height: f64,
    pub tab_order: i32,
}
