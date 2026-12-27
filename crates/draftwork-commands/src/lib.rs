// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! # draftwork-commands
//!
//! AutoCAD-style command engine: prompts with keywords, coordinate parsing,
//! dynamic previews and all drawing and editing commands.
//!
//! To add a command: implement [`engine::Command`] and register it in
//! [`default_registry`] with its global name and aliases; translated names and
//! aliases come from the `draftwork-i18n` tables.

pub mod attrib;
pub mod blocks;
pub mod boundary;
pub mod clipboard;
pub mod coords;
pub mod dims;
pub mod dims2;
pub mod draw;
pub mod edit;
pub mod engine;
pub mod everyday;
pub mod everyday2;
pub mod groups;
pub mod modify;
pub mod more;
pub mod more2;
pub mod more3;
pub mod prompt;
pub mod script;
pub mod utility;
pub mod xrefs;

pub use engine::{Command, CommandInfo, Ctx, Engine, PaperInfo, PlotArea, Registry, Request};
pub use prompt::{Input, InputMode, Keyword, Prompt, Step};

use engine::CommandInfo as I;

macro_rules! cmd {
    ($name:expr, [$($alias:expr),*], $desc:expr, $make:expr) => {
        I { name: $name, local: $name, aliases: &[$($alias),*], description: $desc, factory: || Box::new($make) }
    };
}

/// Registry with all standard commands and `acad.pgp`-style aliases.
pub fn default_registry() -> Registry {
    use blocks::*;
    use clipboard::*;
    use dims::*;
    use dims2::*;
    use draw::*;
    use edit::*;
    use everyday::*;
    use everyday2::*;
    use groups::*;
    use modify::*;
    use more::*;
    use more2::*;
    use more3::*;
    use utility::*;
    use xrefs::*;
    let mut r = Registry::default();
    for c in [
        // Drawing
        cmd!("LINE", ["L"], "Creates straight line segments", LineCmd::default()),
        cmd!("PLINE", ["PL"], "Creates a 2D polyline", PlineCmd::default()),
        cmd!("CIRCLE", ["C"], "Creates a circle", CircleCmd::default()),
        cmd!("ARC", ["A"], "Creates an arc", ArcCmd::default()),
        cmd!("RECTANG", ["REC", "RECTANGLE"], "Creates a rectangular polyline", RectangCmd::default()),
        cmd!("POLYGON", ["POL"], "Creates a regular polygon", PolygonCmd::default()),
        cmd!("ELLIPSE", ["EL"], "Creates an ellipse", EllipseCmd::default()),
        cmd!("POINT", ["PO"], "Creates point objects", PointCmd),
        cmd!("TEXT", ["DT", "DTEXT"], "Creates single-line text", TextCmd::default()),
        cmd!("MTEXT", ["T", "MT"], "Creates multiline text", MTextCmd::default()),
        cmd!("FIELD", [], "Creates a multiline text with a field (date, file name, property of an object...)", FieldCmd::default()),
        cmd!("XLINE", ["XL"], "Creates an infinite construction line", XLineCmd::default()),
        cmd!("RAY", [], "Creates a ray", XLineCmd::ray()),
        cmd!("DIMLINEAR", ["DLI", "DIMLIN"], "Horizontal or vertical linear dimension", DimLinearCmd::default()),
        cmd!("DIMALIGNED", ["DAL", "DIMALI"], "Aligned dimension", DimLinearCmd::aligned()),
        cmd!("DIMRADIUS", ["DRA", "DIMRAD"], "Radius dimension of an arc or circle", DimRadiusCmd::default()),
        cmd!("DIMDIAMETER", ["DDI", "DIMDIA"], "Diameter dimension of an arc or circle", DimRadiusCmd::diameter()),
        cmd!("DIMANGULAR", ["DAN", "DIMANG"], "Angular dimension", DimAngularCmd::default()),
        cmd!("DIMARC", ["DAR"], "Arc length dimension", DimArcCmd::default()),
        cmd!("DIMJOGGED", ["DJO", "JOG"], "Jogged radius dimension", DimJoggedCmd::default()),
        cmd!("DIMCONTINUE", ["DCO", "DIMCONT"], "Continued dimension from the previous one", DimContinueCmd::default()),
        cmd!("DIMBASELINE", ["DBA", "DIMBASE"], "Baseline dimensions", DimContinueCmd::baseline()),
        cmd!("MLEADER", ["MLD", "LEADER", "LE", "QLEADER"], "Creates a leader with text", MLeaderCmd::default()),
        cmd!("TABLE", ["TB"], "Creates a table", TableCmd::default()),
        cmd!("DONUT", ["DO"], "Creates filled rings", DonutCmd::default()),
        cmd!("REVCLOUD", [], "Creates a revision cloud", RevcloudCmd::default()),
        cmd!("SPLINE", ["SPL"], "Creates a spline through fit points or control vertices", SplineCmd::default()),
        cmd!("SCALETEXT", [], "Changes the height of texts", ScaleTextCmd::default()),
        cmd!("CAL", [], "Command line calculator", CalCmd),
        cmd!("QSELECT", [], "Quick selection by object type and property", RequestCmd(Request::QuickSelect)),
        cmd!("MVIEW", ["MV"], "Creates a layout viewport", MviewCmd::default()),
        cmd!("VPCLIP", [], "Clips a layout viewport by an object or a polygon", VpclipCmd::default()),
        cmd!("VPLAYER", [], "Freezes or thaws layers in layout viewports", VplayerCmd::default()),
        cmd!("DIMORDINATE", ["DOR", "DIMORD"], "Ordinate dimension", DimOrdinateCmd::default()),
        cmd!("QDIM", [], "Several dimensions at once", QDimCmd::default()),
        cmd!("DIMEDIT", ["DED", "DIMED"], "Edits dimension text and extension lines", DimEditCmd::default()),
        cmd!("DIMTEDIT", ["DIMTED"], "Moves and rotates dimension text", DimTextEditCmd::default()),
        cmd!("DIMSPACE", [], "Equal spacing between linear dimensions", DimSpaceCmd::default()),
        cmd!("DIMBREAK", [], "Breaks dimension lines where objects cross them", DimBreakCmd::default()),
        cmd!("DIMASSOC", [], "New dimensions follow the objects or not", DimAssocCmd),
        cmd!("DIMDISASSOCIATE", ["DDA"], "Dimensions no longer follow the objects", DimTieCmd::default()),
        cmd!("DIMREASSOCIATE", ["DRE"], "Dimensions follow the objects their points lie on", DimTieCmd::tie()),
        cmd!("DIMCENTER", ["DCE"], "Center mark of an arc or circle", CenterMarkCmd::default()),
        cmd!("CENTERMARK", ["CM"], "Center axes of arcs and circles", CenterMarkCmd::axes()),
        cmd!("CENTERLINE", ["CL"], "Line halfway between two lines", CenterLineCmd::default()),
        cmd!("DIMSCALE", ["DIMSCA"], "Overall scale of the current dimension style", DimVarCmd(DimVar::Scale)),
        cmd!("DIMTXT", [], "Text height of the current dimension style", DimVarCmd(DimVar::TextHeight)),
        cmd!("DIMASZ", [], "Arrow size of the current dimension style", DimVarCmd(DimVar::ArrowSize)),
        cmd!("CANNOSCALE", ["ANNOSCALE"], "Annotation scale of the drawing", AnnoScaleCmd),
        cmd!("DIMSTYLE", ["D", "DST", "DDIM"], "Dimension style manager", RequestCmd(Request::DimStyleManager)),
        // Modify
        cmd!("ERASE", ["E", "DELETE"], "Erases objects", EraseCmd::default()),
        cmd!("MOVE", ["M"], "Moves objects", MoveCmd::default()),
        cmd!("COPY", ["CO", "CP"], "Copies objects", MoveCmd::copy()),
        cmd!("ROTATE", ["RO"], "Rotates objects around a base point", RotateCmd::default()),
        cmd!("SCALE", ["SC"], "Scales objects", ScaleCmd::default()),
        cmd!("MIRROR", ["MI"], "Creates a mirrored copy", MirrorCmd::default()),
        cmd!("OFFSET", ["O"], "Creates parallel lines and concentric circles", OffsetCmd::default()),
        cmd!("TRIM", ["TR"], "Trims objects at the edges of other objects", TrimCmd::default()),
        cmd!("EXTEND", ["EX"], "Extends objects to the edges of other objects", TrimCmd::extend()),
        cmd!("FILLET", ["F"], "Rounds the corner between two lines", FilletCmd::default()),
        cmd!("EXPLODE", ["X"], "Breaks a compound object into its parts", ExplodeCmd::default()),
        cmd!("CHAMFER", ["CHA"], "Bevels the corner between two lines", ChamferCmd::default()),
        cmd!("BREAK", ["BR"], "Breaks an object between two points", BreakCmd::default()),
        cmd!("BREAKATPOINT", ["BP"], "Breaks an object at a point", BreakCmd::at_point()),
        cmd!("ARRAYRECT", ["AR", "ARRAY"], "Rectangular array of objects", ArrayCmd::default()),
        cmd!("ARRAYPOLAR", [], "Polar array of objects", ArrayCmd::polar()),
        cmd!("STRETCH", ["S", "ST"], "Stretches the objects crossed by a crossing window", StretchCmd::default()),
        cmd!("MATCHPROP", ["MA", "PAINTER"], "Copies properties from one object to others", MatchPropCmd::default()),
        cmd!("HATCH", ["H", "BH"], "Hatches closed boundaries", HatchCmd::default()),
        cmd!("GRADIENT", ["GD"], "Fills closed boundaries with a gradient", HatchCmd::gradient()),
        cmd!("RECTANGCENTER", ["RECC"], "Rectangle from the center point", RectangCmd::centered()),
        cmd!("LAYOFF", ["LOFF"], "Turns off the layer of the selected object", LayerToolCmd(LayerTool::Off)),
        cmd!("LAYFRZ", ["LFRZ"], "Freezes the layer of the selected object", LayerToolCmd(LayerTool::Freeze)),
        cmd!("LAYLCK", ["LLCK"], "Locks the layer of the selected object", LayerToolCmd(LayerTool::Lock)),
        cmd!("LAYULK", ["LULK"], "Unlocks the layer of the selected object", LayerToolCmd(LayerTool::Unlock)),
        cmd!("LAYMCUR", ["LMC"], "Makes the layer of the selected object current", LayerToolCmd(LayerTool::MakeCurrent)),
        cmd!("LAYON", [], "Turns on all layers", LayerToolCmd(LayerTool::AllOn)),
        cmd!("LAYTHW", [], "Thaws all layers", LayerToolCmd(LayerTool::ThawAll)),
        // Utilities and inquiry
        cmd!("ZOOM", ["Z"], "Zooms the view in or out", ZoomCmd::default()),
        cmd!("DIST", ["DI"], "Measures distance and angle between two points", DistCmd::default()),
        cmd!("ID", [], "Displays the coordinates of a point", IdCmd),
        cmd!("LIST", ["LI", "LS"], "Lists object properties", ListCmd::default()),
        cmd!("LTSCALE", ["LTS"], "Global linetype scale factor", LtScaleCmd),
        cmd!("MEASUREGEOM", ["MEA"], "Measures distance, radius, angle or area", crate::utility::MeasureGeomCmd::default()),
        cmd!("UNITS", ["UN", "DDUNITS"], "Drawing units: lengths, angles, insertion units", RequestCmd(Request::Units)),
        cmd!("LIMITS", [], "Drawing limits and their check", crate::utility::LimitsCmd::default()),
        cmd!("UCS", [], "User coordinate system: origin, X axis, rotation, object, previous, world", crate::utility::UcsCmd::default()),
        cmd!("DDPTYPE", ["PTYPE"], "Point style: symbol and size of the points", RequestCmd(Request::PointStyle)),
        cmd!("PDMODE", [], "Symbol of the points", crate::utility::PointVarCmd(false)),
        cmd!("PDSIZE", [], "Size of the points", crate::utility::PointVarCmd(true)),
        cmd!("REGEN", ["RE", "REGENALL"], "Regenerates the drawing", RequestCmd(Request::Regen)),
        cmd!("LAYER", ["LA"], "Layer properties manager", RequestCmd(Request::LayerManager)),
        cmd!("-LAYER", ["-LA"], "Layers from the command line: make, set, new, rename, on, off, color, linetype, freeze, lock...", crate::script::LayerLineCmd::default()),
        cmd!("SCRIPT", ["SCR"], "Runs a script file (.scr) of commands", RequestCmd(Request::RunScript(None))),
        cmd!("-SCRIPT", [], "Runs the script file whose name is typed", crate::script::ScriptLineCmd),
        cmd!("DELAY", [], "Pauses a script", crate::script::DelayCmd),
        cmd!("PROPERTIES", ["PR", "CH", "MO", "PROPS"], "Properties palette", RequestCmd(Request::Properties)),
        cmd!("OPTIONS", ["OP", "PREFERENCES"], "Options and interface settings", RequestCmd(Request::Options)),
        cmd!("ABOUT", [], "Version, license and links of the program", RequestCmd(Request::About)),
        cmd!("OSNAP", ["OS", "DS", "DSETTINGS"], "Object snap settings", RequestCmd(Request::OsnapSettings)),
        // Files
        cmd!("NEW", ["QNEW"], "New drawing", RequestCmd(Request::New)),
        cmd!("OPEN", [], "Opens a drawing", RequestCmd(Request::Open)),
        cmd!("QSAVE", ["SAVE"], "Saves the drawing", RequestCmd(Request::Save)),
        cmd!("SAVEAS", [], "Saves the drawing under a new name", RequestCmd(Request::SaveAs)),
        cmd!("CLOSE", [], "Closes the drawing", RequestCmd(Request::Close)),
        cmd!("BLOCK", ["B", "BMAKE"], "Creates a block definition from objects", BlockCmd::default()),
        cmd!("INSERT", ["I", "DDINSERT"], "Inserts a block (dialog with previews)", RequestCmd(Request::InsertDialog)),
        cmd!("BLOCKSPALETTE", [], "Shows or hides the blocks palette", RequestCmd(Request::BlocksPalette)),
        cmd!("INSERTCMD", [], "Inserts a block from the command line", InsertCmd::default()),
        cmd!("ATTDEF", ["ATT", "DDATTDEF"], "Creates an attribute definition for blocks", attrib::AttDefCmd::default()),
        cmd!("ATTEDIT", ["ATE", "EATTEDIT", "DDATTE"], "Edits the attribute values of a block reference", attrib::AttEditCmd),
        cmd!("ATTSYNC", [], "Updates the attributes of the block references to the definitions", attrib::AttSyncCmd),
        cmd!("BEDIT", ["BE"], "Opens the block editor", attrib::BEditCmd),
        cmd!("REFEDIT", [], "Edits a block in place", attrib::RefEditCmd),
        cmd!("REFCLOSE", [], "Ends the editing in place, saving it or not", attrib::RefCloseCmd),
        cmd!("MSPACE", ["MS"], "Edits the model through a viewport of the layout", RequestCmd(Request::ModelSpace)),
        cmd!("PSPACE", ["PS"], "Back to the paper space of the layout", RequestCmd(Request::PaperSpace)),
        cmd!("BSAVE", [], "Saves the block in the block editor", attrib::BSaveCmd),
        cmd!("BCLOSE", [], "Closes the block editor", attrib::BCloseCmd),
        cmd!("WBLOCK", ["W"], "Writes objects or a block to a DXF file", WBlockCmd::default()),
        cmd!("PURGE", ["PU"], "Removes unused blocks and layers", PurgeCmd),
        cmd!("XATTACH", ["XA"], "Attaches another drawing as an external reference", XattachCmd::default()),
        cmd!("IMAGEATTACH", ["IAT"], "Attaches a raster image", ImageAttachCmd::default()),
        cmd!("XREF", ["XR", "-XREF"], "Lists, reloads, unloads, binds and detaches external references", XrefCmd::default()),
        cmd!("COPYBASE", [], "Copies objects to the clipboard with a base point", CopyBaseCmd::default()),
        cmd!("PASTEORIG", [], "Pastes at the original coordinates", PasteOrigCmd),
        cmd!("BOUNDARY", ["BO", "BPOLY"], "Creates polylines around a closed area", BoundaryCmd),
        cmd!("HATCHEDIT", ["HE"], "Changes the pattern, scale and angle of hatches", HatchEditCmd::default()),
        cmd!("SPLINEDIT", ["SPE"], "Closes, opens, reverses or converts splines", SplineditCmd::default()),
        cmd!("RENAME", ["REN"], "Renames layers, blocks, styles and linetypes", RenameCmd::default()),
        cmd!("TEXTEDIT", ["DDEDIT", "ED", "TEDIT"], "Edits a text in place", TextEditCmd),
        cmd!("GROUP", ["G"], "Groups objects so that they are selected together", GroupCmd::default()),
        cmd!("UNGROUP", [], "Explodes groups", UngroupCmd),
        cmd!("GROUPEDIT", [], "Adds and removes objects of a group, renames it", GroupEditCmd::default()),
        cmd!("PICKSTYLE", [], "Picking an object selects its group or not", PickStyleCmd),
        cmd!("SKETCH", [], "Draws freehand polylines", SketchCmd::default()),
        cmd!("AREA", ["AA"], "Area and perimeter by points or of objects", AreaCmd::default()),
        cmd!("MEASURE", ["ME"], "Points at a given distance along an object", MeasureCmd::default()),
        cmd!("DIVIDE", ["DIV"], "Points dividing an object in equal parts", MeasureCmd::divide()),
        cmd!("DRAWORDER", ["DR"], "Brings objects to the front or sends them to the back", DrawOrderCmd::default()),
        cmd!("OVERKILL", [], "Deletes duplicate objects", OverkillCmd),
        cmd!("PEDIT", ["PE"], "Edits polylines", PeditCmd::default()),
        cmd!("FIND", [], "Finds and replaces text in the drawing", FindCmd::default()),
        cmd!("SELECTSIMILAR", [], "Selects the objects of the same type and layer", SelectSimilarCmd),
        cmd!("LAYISO", [], "Turns off every layer but those of the selected objects", LayIsoCmd),
        cmd!("LAYUNISO", [], "Restores the layers turned off by LAYISO", LayUnisoCmd),
        cmd!("LAYMRG", [], "Merges a layer into another one", LayDelCmd::merge()),
        cmd!("LAYDEL", [], "Deletes a layer with its objects", LayDelCmd::default()),
        cmd!("JOIN", ["J"], "Joins contiguous lines, arcs and polylines", JoinCmd::default()),
        cmd!("LENGTHEN", ["LEN"], "Changes the length of lines and arcs", LengthenCmd::default()),
        cmd!("ALIGN", ["AL"], "Aligns objects to destination points", AlignCmd::default()),
        cmd!("ARRAYPATH", ["ARP"], "Array of objects along a path", ArrayPathCmd::default()),
        cmd!("COPYCLIP", [], "Copies the selection to the clipboard (Ctrl+C)", CopyClipCmd::default()),
        cmd!("CUTCLIP", [], "Cuts the selection to the clipboard (Ctrl+X)", CopyClipCmd::cut()),
        cmd!("PASTECLIP", [], "Pastes from the clipboard (Ctrl+V)", PasteClipCmd::default()),
        cmd!("PASTEBLOCK", [], "Pastes the clipboard as a block (Ctrl+Shift+V)", crate::clipboard::PasteBlockCmd::default()),
        cmd!("PLOT", ["PRINT"], "Plots the drawing (plot dialog)", RequestCmd(Request::PlotDialog)),
        cmd!("-PLOT", [], "Plots the drawing choosing the area on the command line", PlotCmd::default()),
        cmd!("QUIT", ["EXIT"], "Exits the application", RequestCmd(Request::Exit)),
    ] {
        r.register(c);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use draftwork_core::{Document, Entity, EntityKind};
    use draftwork_geom::Point2;

    struct H {
        e: Engine,
        d: Document,
        s: Vec<draftwork_core::EntityId>,
    }

    impl H {
        fn new() -> Self {
            Self { e: Engine::new(default_registry()), d: Document::new(), s: vec![] }
        }
        fn type_(&mut self, t: &str) {
            self.e.text(t, Point2::new(100.0, 0.0), &mut self.d, &mut self.s, 0.1);
        }
        fn click(&mut self, x: f64, y: f64) {
            self.e.point(Point2::new(x, y), &mut self.d, &mut self.s, 0.1);
        }
    }

    #[test]
    fn aliases_and_prefixes() {
        let r = default_registry();
        assert_eq!(r.find("l").unwrap().name, "LINE");
        assert_eq!(r.find("_line").unwrap().name, "LINE");
        let local = draftwork_i18n::command_names().into_iter().find(|c| c.0 == "LINE").unwrap().1;
        assert_eq!(r.find(&local.to_lowercase()).unwrap().name, "LINE");
        assert_eq!(r.find("TR").unwrap().name, "TRIM");
        assert!(r.find("doesnotexist").is_none());
    }

    #[test]
    fn line_with_typed_coordinates_and_close() {
        let mut h = H::new();
        h.type_("L");
        h.type_("0,0");
        h.type_("@10,0");
        h.type_("@10<90");
        h.type_("C");
        assert!(!h.e.is_active());
        assert_eq!(h.d.entity_count(), 3);
        // A single undo step for the whole command.
        h.type_("U");
        assert_eq!(h.d.entity_count(), 0);
    }

    #[test]
    fn direct_distance_entry() {
        let mut h = H::new();
        h.type_("LINE");
        h.click(0.0, 0.0);
        // Cursor at (100,0): 25 along +X.
        h.type_("25");
        h.type_("");
        let e = h.d.entities().next().unwrap();
        match &e.kind {
            EntityKind::Line(l) => assert!(l.end.approx_eq(Point2::new(25.0, 0.0), 1e-9)),
            _ => panic!(),
        }
    }

    #[test]
    fn enter_repeats_last_command() {
        let mut h = H::new();
        h.type_("CIRCLE");
        h.click(0.0, 0.0);
        h.type_("5");
        assert_eq!(h.d.entity_count(), 1);
        h.type_("");
        assert_eq!(h.e.active_name(), Some("CIRCLE"));
    }

    #[test]
    fn move_with_preselection() {
        let mut h = H::new();
        h.type_("L");
        h.type_("0,0");
        h.type_("10,0");
        h.type_("");
        let id = h.d.entities().next().unwrap().id;
        h.s.push(id);
        h.type_("M");
        h.type_("0,0");
        h.type_("5,5");
        match &h.d.entity(id).unwrap().kind {
            EntityKind::Line(l) => assert!(l.start.approx_eq(Point2::new(5.0, 5.0), 1e-9)),
            _ => panic!(),
        }
    }

    #[test]
    fn copy_multiple_then_exit() {
        let mut h = H::new();
        h.type_("C");
        h.type_("0,0");
        h.type_("1");
        let id = h.d.entities().next().unwrap().id;
        h.s.push(id);
        h.type_("CO");
        h.type_("0,0");
        h.type_("10,0");
        h.type_("20,0");
        h.type_("");
        assert_eq!(h.d.entity_count(), 3);
        assert!(!h.e.is_active());
    }

    #[test]
    fn rectangle_and_offset() {
        let mut h = H::new();
        h.type_("REC");
        h.type_("0,0");
        h.type_("@10,10");
        h.type_("O");
        h.type_("2");
        h.click(10.0, 5.0);
        h.click(20.0, 5.0);
        h.type_("");
        assert_eq!(h.d.entity_count(), 2);
        let bb = h.d.extents();
        assert!(bb.max.approx_eq(Point2::new(12.0, 12.0), 1e-9));
    }

    #[test]
    fn rectangle_center_with_dimensions() {
        let mut h = H::new();
        h.type_("REC");
        h.type_("C");
        h.type_("0,0");
        h.type_("D");
        h.type_("40");
        h.type_("20");
        h.type_("5,5");
        let bb = h.d.extents();
        assert!(bb.min.approx_eq(Point2::new(-20.0, -10.0), 1e-9));
        assert!(bb.max.approx_eq(Point2::new(20.0, 10.0), 1e-9));
    }

    #[test]
    fn hatch_from_preselected_circle() {
        let mut h = H::new();
        h.type_("C");
        h.type_("0,0");
        h.type_("10");
        let id = h.d.entities().next().unwrap().id;
        h.s.push(id);
        h.type_("H");
        assert_eq!(h.d.entity_count(), 2);
        assert!(matches!(h.d.entities().last().unwrap().kind, EntityKind::Hatch(_)));
    }

    #[test]
    fn break_line_between_points() {
        let mut h = H::new();
        h.type_("L");
        h.type_("0,0");
        h.type_("10,0");
        h.type_("");
        h.type_("BR");
        h.click(3.0, 0.0);
        h.type_("6,0");
        assert_eq!(h.d.entity_count(), 2);
    }

    #[test]
    fn rectangular_array() {
        let mut h = H::new();
        h.type_("C");
        h.type_("0,0");
        h.type_("1");
        let id = h.d.entities().next().unwrap().id;
        h.s.push(id);
        h.type_("AR");
        h.type_("2");
        h.type_("3");
        h.type_("10");
        h.type_("10");
        assert_eq!(h.d.entity_count(), 6);
    }

    #[test]
    fn trim_with_fence() {
        let mut h = H::new();
        for t in ["L", "0,0", "100,0", "", "L", "30,-10", "30,10", "", "L", "70,-10", "70,10", "", "TR", "F", "50,5", "50,-5", ""] {
            h.type_(t);
        }
        // The middle part of the horizontal line is gone: two pieces + two verticals.
        assert_eq!(h.d.entity_count(), 4);
        let ext: f64 = h.d.entities().filter_map(|e| match &e.kind {
            EntityKind::Line(l) if l.start.y == 0.0 && l.end.y == 0.0 => Some(l.start.distance(l.end)),
            _ => None,
        }).sum();
        assert!((ext - 60.0).abs() < 1e-9, "{ext}");
    }

    #[test]
    fn donut_revcloud_spline_scaletext_cal() {
        let mut h = H::new();
        // Two donuts with diameters 2 and 6.
        for t in ["DONUT", "2", "6", "0,0", "20,0", ""] {
            h.type_(t);
        }
        let donuts: Vec<_> = h.d.entities().filter_map(|e| match &e.kind {
            EntityKind::Polyline(p) => Some(p.clone()),
            _ => None,
        }).collect();
        assert_eq!(donuts.len(), 2);
        assert_eq!(donuts[0].vertices[0].start_width, 2.0);
        assert!(donuts[0].vertices[0].pos.approx_eq(Point2::new(-2.0, 0.0), 1e-9));
        // Rectangular revision cloud 100 x 50 with arc length 25: 12 arcs.
        for t in ["REVCLOUD", "A", "25", "0,0", "100,50"] {
            h.type_(t);
        }
        let cloud = h.d.entities().last().map(|e| e.kind.clone());
        let Some(EntityKind::Polyline(c)) = cloud else { panic!() };
        assert!(c.closed);
        assert_eq!(c.vertices.len(), 12);
        assert!(c.vertices.iter().all(|v| v.bulge.abs() == 0.5));
        // Spline through 4 control vertices.
        for t in ["SPLINE", "0,0", "10,10", "20,0", "30,10", ""] {
            h.type_(t);
        }
        let Some(EntityKind::Spline(s)) = h.d.entities().last().map(|e| e.kind.clone()) else { panic!() };
        assert_eq!((s.degree, s.control_points.len(), s.knots.len()), (3, 6, 10));
        for t in ["SPLINE", "M", "CV", "0,0", "10,10", "20,0", "30,10", ""] {
            h.type_(t);
        }
        let Some(EntityKind::Spline(s)) = h.d.entities().last().map(|e| e.kind.clone()) else { panic!() };
        assert_eq!((s.degree, s.control_points.len(), s.knots.len()), (3, 4, 8));
        // SCALETEXT on a pre-selected text.
        let id = h.d.add(Entity::new(draftwork_core::entity::Text::new(Point2::ZERO, 2.5, "A")));
        h.s.push(id);
        h.type_("SCALETEXT");
        h.type_("5");
        assert!(matches!(&h.d.entity(id).unwrap().kind, EntityKind::Text(t) if t.height == 5.0));
        // Calculator.
        h.type_("CAL");
        h.type_("(2+3)*4");
        assert_eq!(h.e.history.last().unwrap(), "20");
    }

    #[test]
    fn attribute_definition_block_and_insert() {
        let mut h = H::new();
        // ATTDEF: modes (Enter = done), tag, prompt, default, start point, height.
        for t in ["ATTDEF", "", "code", "Part code", "A1", "0,0", "2.5"] {
            h.type_(t);
        }
        let Some(EntityKind::AttDef(a)) = h.d.entities().last().map(|e| e.kind.clone()) else { panic!() };
        assert_eq!((a.tag.as_str(), a.prompt.as_str(), a.default.as_str(), a.text.value.as_str()), ("CODE", "Part code", "A1", "CODE"));
        // BLOCK converts the objects: the new insert gets the default value.
        h.s = h.d.entities().map(|e| e.id).collect();
        for t in ["BLOCK", "PART", "0,0", ""] {
            h.type_(t);
        }
        let Some(EntityKind::Insert(i)) = h.d.entities().last().map(|e| e.kind.clone()) else { panic!() };
        assert_eq!((i.attributes.len(), i.attributes[0].text.value.as_str()), (1, "A1"));
        // INSERT asks the value after the insertion point.
        for t in ["INSERTCMD", "PART", "50,0", "B7"] {
            h.type_(t);
        }
        assert!(!h.e.is_active());
        let Some(EntityKind::Insert(i)) = h.d.entities().last().map(|e| e.kind.clone()) else { panic!() };
        assert_eq!(i.attributes[0].text.value, "B7");
        assert!(i.attributes[0].text.insert.distance(Point2::new(50.0, 0.0)) < 1e-9);
        // The definition moves (as after BEDIT): ATTSYNC moves the attributes and
        // keeps their values.
        let mut b = h.d.block("PART").cloned().unwrap();
        for e in &mut b.entities {
            if let EntityKind::AttDef(a) = &mut e.kind {
                a.text.insert = Point2::new(0.0, 10.0);
            }
        }
        h.d.insert_block(b);
        for t in ["ATTSYNC", "PART"] {
            h.type_(t);
        }
        let Some(EntityKind::Insert(i)) = h.d.entities().last().map(|e| e.kind.clone()) else { panic!() };
        assert_eq!(i.attributes[0].text.value, "B7");
        assert!(i.attributes[0].text.insert.distance(Point2::new(50.0, 10.0)) < 1e-9);
    }

    #[test]
    fn table_command() {
        let mut h = H::new();
        for t in ["TABLE", "3", "2", "0,100"] {
            h.type_(t);
        }
        let Some(EntityKind::Table(t)) = h.d.entities().last().map(|e| e.kind.clone()) else { panic!() };
        assert_eq!((t.rows(), t.cols()), (4, 3));
        assert_eq!(t.cell(1, 2), "Header 3");
        assert!(t.insert.approx_eq(Point2::new(0.0, 100.0), 1e-9));
    }

    #[test]
    fn mleader_with_text() {
        let mut h = H::new();
        for t in ["MLEADER", "0,0", "20,20", "Weld both sides"] {
            h.type_(t);
        }
        let Some(EntityKind::Leader(l)) = h.d.entities().last().map(|e| e.kind.clone()) else { panic!() };
        // Arrowhead, landing and the horizontal landing towards the right.
        assert_eq!(l.vertices.len(), 3);
        assert!(l.vertices[2].x > l.vertices[1].x && l.vertices[2].y == 20.0);
        let t = l.text.unwrap();
        assert_eq!((t.value.as_str(), t.attachment), ("Weld both sides", 4));
        assert!((t.height - 2.5).abs() < 1e-9);
    }

    #[test]
    fn mview_fits_the_model_extents() {
        let mut h = H::new();
        h.type_("MVIEW");
        assert!(!h.e.is_active(), "MVIEW needs a layout");
        h.e.vars.paper = Some(crate::PaperInfo { width: 420.0, height: 297.0, model_extents: draftwork_geom::BBox::new(Point2::ZERO, Point2::new(1000.0, 500.0)) });
        h.type_("MVIEW");
        h.type_("10,10");
        h.type_("210,110");
        let vp = h.d.entities().find_map(|e| match &e.kind {
            EntityKind::Viewport(v) => Some(v.clone()),
            _ => None,
        });
        let vp = vp.expect("viewport created");
        assert_eq!(vp.id, 2);
        assert!(vp.center.approx_eq(Point2::new(110.0, 60.0), 1e-9));
        assert!(vp.view_center.approx_eq(Point2::new(500.0, 250.0), 1e-9));
        // 200 mm wide for 1000 units: 1:5 with the 5% margin.
        assert!((vp.scale() - 0.2 * 0.95).abs() < 1e-9);
    }

    fn paper(h: &mut H) {
        h.e.vars.paper = Some(crate::PaperInfo { width: 420.0, height: 297.0, model_extents: draftwork_geom::BBox::new(Point2::ZERO, Point2::new(1000.0, 500.0)) });
    }

    fn viewport(h: &H) -> (draftwork_core::EntityId, draftwork_core::Viewport) {
        h.d.entities()
            .find_map(|e| match &e.kind {
                EntityKind::Viewport(v) => Some((e.id, v.clone())),
                _ => None,
            })
            .expect("viewport")
    }

    #[test]
    fn mview_polygonal() {
        let mut h = H::new();
        paper(&mut h);
        for t in ["MVIEW", "P", "10,10", "110,10", "60,90", "C"] {
            h.type_(t);
        }
        let (_, vp) = viewport(&h);
        assert_eq!(vp.clip.as_ref().map(|c| c.len()), Some(3));
        assert!(vp.center.approx_eq(Point2::new(60.0, 50.0), 1e-9));
        assert!((vp.width - 100.0).abs() < 1e-9 && (vp.height - 80.0).abs() < 1e-9);
    }

    #[test]
    fn vpclip_keeps_the_model_in_place() {
        let mut h = H::new();
        paper(&mut h);
        for t in ["MVIEW", "10,10", "410,290", "CIRCLE", "300,150", "50"] {
            h.type_(t);
        }
        let (id, before) = viewport(&h);
        let at = |v: &draftwork_core::Viewport| v.view_center + (Point2::new(300.0, 150.0) - v.center) / v.scale();
        h.type_("VPCLIP");
        h.click(10.0, 100.0);
        h.click(350.0, 150.0);
        let after = match &h.d.entity(id).unwrap().kind {
            EntityKind::Viewport(v) => v.clone(),
            _ => panic!(),
        };
        assert!(after.clip.is_some(), "{:?}", h.e.history);
        // The circle became the boundary; the model point under (300, 150) is the same.
        assert!(!h.d.entities().any(|e| matches!(e.kind, EntityKind::Circle(_))));
        assert!(at(&before).approx_eq(at(&after), 1e-6));
        assert!((after.width - 100.0).abs() < 0.1);
        h.type_("VPCLIP");
        h.click(350.0, 150.0);
        h.type_("D");
        assert!(viewport(&h).1.clip.is_none());
    }

    #[test]
    fn vplayer_freezes_and_thaws() {
        let mut h = H::new();
        paper(&mut h);
        h.d.ensure_layer("MASKS");
        h.d.ensure_layer("TEXTS");
        for t in ["MVIEW", "10,10", "210,110", "VPLAYER", "F", "mask*", "A"] {
            h.type_(t);
        }
        assert_eq!(viewport(&h).1.frozen_layers, ["MASKS"]);
        for t in ["VPLAYER", "T", "masks", "A"] {
            h.type_(t);
        }
        assert!(viewport(&h).1.frozen_layers.is_empty());
    }

    #[test]
    fn dimension_size_variables() {
        let mut h = H::new();
        for t in ["DLI", "0,0", "100,0", "50,20"] {
            h.type_(t);
        }
        h.type_("DIMTXT");
        h.type_("5");
        assert_eq!(h.d.current_dim_style().text_height, 5.0);
        assert!(h.e.history.iter().any(|l| l.contains("1 dimensions updated")));
        h.type_("CANNOSCALE");
        h.type_("1:50");
        assert_eq!(h.d.header.annotation_scale, 50.0);
        // Point style: a valid symbol, a wrong one (asked again), a size relative to the screen.
        for t in ["PDMODE", "35", "PDSIZE", "-10"] {
            h.type_(t);
        }
        assert_eq!((h.d.header.pdmode, h.d.header.pdsize), (35, -10.0));
        for t in ["PDMODE", "5", "66"] {
            h.type_(t);
        }
        assert_eq!(h.d.header.pdmode, 66);
        // Limits: checked, a point outside is refused, one inside taken.
        for t in ["LIMITS", "0,0", "100,100", "LIMITS", "ON"] {
            h.type_(t);
        }
        assert!(h.d.header.limcheck && h.d.header.limmax == Point2::new(100.0, 100.0));
        let before = h.d.entity_count();
        for t in ["LINE", "10,10", "500,10", "50,10", ""] {
            h.type_(t);
        }
        assert!(h.e.history.iter().any(|l| l.contains("Outside limits")));
        assert_eq!(h.d.entity_count(), before + 1);
        h.type_("LIMITS");
        h.type_("OFF");
        assert!(!h.d.header.limcheck);
        // Measures: the radius of a circle, the angle of three points.
        h.d.add(Entity::new(draftwork_core::entity::Circle { center: Point2::new(500.0, 500.0), radius: 7.5 }));
        h.type_("MEASUREGEOM");
        h.type_("R");
        h.click(507.5, 500.0);
        assert!(h.e.history.iter().any(|l| l.contains("Diameter = 15.0000")), "{:?}", h.e.history);
        for t in ["MEASUREGEOM", "A", "", "0,0", "10,0", "0,10"] {
            h.type_(t);
        }
        assert!(h.e.history.iter().any(|l| l.contains("Angle = 90")), "{:?}", h.e.history);
        assert_eq!(crate::utility::annotation_scale_label(0.5), "2:1");
    }

    #[test]
    fn unknown_command_message() {
        let mut h = H::new();
        h.type_("FOOBAR");
        assert!(h.e.history.last().unwrap().contains("Unknown"));
    }
}

#[cfg(test)]
mod keyword_tests {
    use crate::prompt::Prompt;

    #[test]
    fn short_keys_do_not_match_other_labels_by_prefix() {
        let p = Prompt::point("x").keywords(&[("Select objects", "S"), ("Pattern", "P"), ("Scale", "SC")]);
        assert_eq!(p.find_keyword("S").unwrap().key, "S");
        assert_eq!(p.find_keyword("sel").unwrap().key, "S");
        assert_eq!(p.find_keyword("Pat").unwrap().key, "P");
        assert_eq!(p.find_keyword("sca").unwrap().key, "SC");
        // Translated labels are accepted too.
        let it = draftwork_i18n::keyword_any("Scale").unwrap().0;
        assert_eq!(p.find_keyword(it).unwrap().key, "SC");
    }

    #[test]
    fn an_underscore_asks_for_the_english_option() {
        // "C" is the Italian shortcut of Freeze (Congela): "_C" is Color whatever the language.
        let p = Prompt::new("x", crate::prompt::InputMode::Keyword).keywords(&[("Color", "C"), ("Freeze", "F"), ("Lock", "LO")]);
        assert_eq!(p.find_keyword("_C").unwrap().key, "C");
        assert_eq!(p.find_keyword("_F").unwrap().key, "F");
        assert_eq!(p.find_keyword("_lock").unwrap().key, "LO");
        assert!(p.find_keyword("_X").is_none());
    }
}
