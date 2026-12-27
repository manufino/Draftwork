// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Header variables of a DWG, R2000 and later, in file order (ODA specification,
//! chapter 9; the field order follows LibreDWG's `header_variables.spec`).

use super::bitw::{BitW, r2004, r2007, r2010, r2013};
use super::dxfin::Rec;
use std::collections::HashMap;

/// Handles the header refers to.
#[derive(Default)]
pub struct HeaderHandles {
    pub handseed: u64,
    pub clayer: u64,
    pub textstyle: u64,
    pub celtype: u64,
    pub dimstyle: u64,
    pub cmlstyle: u64,
    pub dimtxsty: u64,
    pub block_control: u64,
    pub layer_control: u64,
    pub style_control: u64,
    pub ltype_control: u64,
    pub view_control: u64,
    pub ucs_control: u64,
    pub vport_control: u64,
    pub appid_control: u64,
    pub dimstyle_control: u64,
    pub vx_control: u64,
    pub dict_group: u64,
    pub dict_mlinestyle: u64,
    pub dict_named: u64,
    pub dict_layout: u64,
    pub dict_plotsettings: u64,
    pub dict_plotstylename: u64,
    pub dict_material: u64,
    pub dict_color: u64,
    /// R2007+: visual styles and the current material.
    pub dict_visualstyle: u64,
    pub cmaterial: u64,
    /// R2013+: REQUIREDVERSIONS.
    pub required_versions: u64,
    pub paper: u64,
    pub model: u64,
    pub ltype_bylayer: u64,
    pub ltype_byblock: u64,
    pub ltype_continuous: u64,
}

struct Vars<'a>(&'a HashMap<String, Rec>);

impl Vars<'_> {
    fn f(&self, name: &str, code: i32, def: f64) -> f64 {
        self.0.get(name).map(|r| r.f(code, def)).unwrap_or(def)
    }
    fn i(&self, name: &str, code: i32, def: i64) -> i64 {
        self.0.get(name).map(|r| r.i(code, def)).unwrap_or(def)
    }
    fn b(&self, name: &str, def: bool) -> bool {
        self.i(name, 70, def as i64) != 0
    }
    fn s(&self, name: &str, code: i32) -> String {
        self.0.get(name).map(|r| r.s(code)).unwrap_or_default()
    }
    fn pt(&self, name: &str, def: [f64; 3]) -> [f64; 3] {
        self.0.get(name).map(|r| r.pt_or(10, def)).unwrap_or(def)
    }
}

/// Julian day and milliseconds of the current time.
fn now() -> (i32, i32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = 2_440_588 + (secs / 86_400) as i32;
    let ms = ((secs % 86_400) * 1000) as i32;
    (days, ms)
}

/// The data stream of the header (with its string stream from R2007) and the handle
/// stream (R2007+; the handles are in the data before).
struct Hw {
    d: BitW,
    h: BitW,
}

impl Hw {
    /// A handle of the header.
    fn hd(&mut self, code: u8, value: u64) {
        if r2007() { self.h.h(code, value) } else { self.d.h(code, value) }
    }
}

impl std::ops::Deref for Hw {
    type Target = BitW;
    fn deref(&self) -> &BitW {
        &self.d
    }
}

impl std::ops::DerefMut for Hw {
    fn deref_mut(&mut self) -> &mut BitW {
        &mut self.d
    }
}

/// Encodes the header variables (the bit data between the size and the CRC).
pub fn header_vars(vars: &HashMap<String, Rec>, h: &HeaderHandles) -> Vec<u8> {
    let v = Vars(vars);
    let mut w = Hw { d: BitW::with_strings(), h: BitW::new() };
    let metric = v.i("$MEASUREMENT", 70, 1) != 0;
    if r2013() {
        w.bll(h.required_versions); // REQUIREDVERSIONS
    }
    // Unit conversion ratios and names (fixed values written by AutoCAD).
    w.bd(412148564080.0);
    w.bd(1.0);
    w.bd(1.0);
    w.bd(1.0);
    for name in ["m", "", "", ""] {
        w.t(name);
    }
    w.bl(0);
    w.bl(0);
    if !r2004() {
        w.hd(5, 0); // current VX
    }
    w.b(v.b("$DIMASO", true));
    w.b(v.b("$DIMSHO", true));
    w.b(v.b("$PLINEGEN", false));
    w.b(v.b("$ORTHOMODE", false));
    w.b(v.b("$REGENMODE", true));
    w.b(v.b("$FILLMODE", true));
    w.b(v.b("$QTEXTMODE", false));
    w.b(v.b("$PSLTSCALE", true));
    w.b(v.b("$LIMCHECK", false));
    if r2004() {
        w.b(false); // undocumented
    }
    w.b(v.b("$USRTIMER", true));
    w.b(v.b("$SKPOLY", false));
    w.b(v.b("$ANGDIR", false));
    w.b(v.b("$SPLFRAME", false));
    w.b(v.b("$MIRRTEXT", false));
    w.b(v.b("$WORLDVIEW", true));
    w.b(v.b("$TILEMODE", true));
    w.b(v.b("$PLIMCHECK", false));
    w.b(v.b("$VISRETAIN", true));
    w.b(v.b("$DISPSILH", false));
    w.b(v.b("$PELLIPSE", false));
    w.bs(v.i("$PROXYGRAPHICS", 70, 1) as i16);
    w.bs(v.i("$TREEDEPTH", 70, 3020) as i16);
    w.bs(v.i("$LUNITS", 70, 2) as i16);
    w.bs(v.i("$LUPREC", 70, 4) as i16);
    w.bs(v.i("$AUNITS", 70, 0) as i16);
    w.bs(v.i("$AUPREC", 70, 0) as i16);
    w.bs(v.i("$ATTMODE", 70, 1) as i16);
    w.bs(v.i("$PDMODE", 70, 0) as i16);
    if r2004() {
        // Unknown values, as AutoCAD 2004 writes them.
        for v in [0x3030_3030, 0x1D00_0000, 0x4D30_3030] {
            w.bl(v);
        }
    }
    for _ in 0..5 {
        w.bs(0); // USERI1..5
    }
    w.bs(v.i("$SPLINESEGS", 70, 8) as i16);
    w.bs(v.i("$SURFU", 70, 6) as i16);
    w.bs(v.i("$SURFV", 70, 6) as i16);
    w.bs(v.i("$SURFTYPE", 70, 6) as i16);
    w.bs(v.i("$SURFTAB1", 70, 6) as i16);
    w.bs(v.i("$SURFTAB2", 70, 6) as i16);
    w.bs(v.i("$SPLINETYPE", 70, 6) as i16);
    w.bs(v.i("$SHADEDGE", 70, 3) as i16);
    w.bs(v.i("$SHADEDIF", 70, 70) as i16);
    w.bs(v.i("$UNITMODE", 70, 0) as i16);
    w.bs(v.i("$MAXACTVP", 70, 64) as i16);
    w.bs(v.i("$ISOLINES", 70, 4) as i16);
    w.bs(v.i("$CMLJUST", 70, 0) as i16);
    w.bs(v.i("$TEXTQLTY", 70, 50) as i16);
    w.bd(v.f("$LTSCALE", 40, 1.0));
    w.bd(v.f("$TEXTSIZE", 40, if metric { 2.5 } else { 0.2 }));
    w.bd(v.f("$TRACEWID", 40, if metric { 1.0 } else { 0.05 }));
    w.bd(v.f("$SKETCHINC", 40, if metric { 1.0 } else { 0.1 }));
    w.bd(v.f("$FILLETRAD", 40, 0.0));
    w.bd(v.f("$THICKNESS", 40, 0.0));
    w.bd(v.f("$ANGBASE", 50, 0.0).to_radians());
    w.bd(v.f("$PDSIZE", 40, 0.0));
    w.bd(v.f("$PLINEWID", 40, 0.0));
    for _ in 0..5 {
        w.bd(0.0); // USERR1..5
    }
    for name in ["$CHAMFERA", "$CHAMFERB", "$CHAMFERC", "$CHAMFERD"] {
        w.bd(v.f(name, 40, 0.0));
    }
    w.bd(v.f("$FACETRES", 40, 0.5));
    w.bd(v.f("$CMLSCALE", 40, if metric { 20.0 } else { 1.0 }));
    w.bd(v.f("$CELTSCALE", 40, 1.0));
    w.t(&v.s("$MENU", 1));
    let (days, ms) = now();
    // TDUCREATE (UTC; the drawing has its local time), TDUUPDATE.
    let created = Some(v.f("$TDCREATE", 40, 0.0)).filter(|j| *j > 0.0).map(draftwork_core::fields::Moment::utc_julian);
    let (cd, cms) = created.map_or((days, ms), |j| (j.floor() as i32, ((j - j.floor()) * 86_400_000.0).round() as i32));
    w.bl(cd);
    w.bl(cms);
    w.bl(days);
    w.bl(ms);
    if r2004() {
        for v in [0x4D30_3030, 0x1D00_0000, 0x3030_3030] {
            w.bl(v); // unknown, as AutoCAD 2004 writes them
        }
    }
    for _ in 0..2 {
        // TDINDWG, TDUSRTIMER
        w.bl(0);
        w.bl(0);
    }
    w.cmc(v.i("$CECOLOR", 62, 256) as i16);
    w.h(0, h.handseed);
    w.hd(5, h.clayer);
    w.hd(5, h.textstyle);
    w.hd(5, h.celtype);
    if r2007() {
        w.hd(5, h.cmaterial);
    }
    w.hd(5, h.dimstyle);
    w.hd(5, h.cmlstyle);
    w.bd(v.f("$PSVPSCALE", 40, 0.0));
    // Paper space: insertion base, extents, limits, elevation, UCS.
    w.bd3(v.pt("$PINSBASE", [0.0; 3]));
    w.bd3(v.pt("$PEXTMIN", [1e20, 1e20, 1e20]));
    w.bd3(v.pt("$PEXTMAX", [-1e20, -1e20, -1e20]));
    let plmin = v.pt("$PLIMMIN", [0.0; 3]);
    w.rd2(plmin[0], plmin[1]);
    let plmax = v.pt("$PLIMMAX", if metric { [420.0, 297.0, 0.0] } else { [12.0, 9.0, 0.0] });
    w.rd2(plmax[0], plmax[1]);
    w.bd(v.f("$PELEVATION", 40, 0.0));
    ucs(&mut w);
    // Model space.
    w.bd3(v.pt("$INSBASE", [0.0; 3]));
    w.bd3(v.pt("$EXTMIN", [1e20, 1e20, 1e20]));
    w.bd3(v.pt("$EXTMAX", [-1e20, -1e20, -1e20]));
    let lmin = v.pt("$LIMMIN", [0.0; 3]);
    w.rd2(lmin[0], lmin[1]);
    let lmax = v.pt("$LIMMAX", if metric { [420.0, 297.0, 0.0] } else { [12.0, 9.0, 0.0] });
    w.rd2(lmax[0], lmax[1]);
    w.bd(v.f("$ELEVATION", 40, 0.0));
    ucs_at(&mut w, v.pt("$UCSORG", [0.0; 3]), v.pt("$UCSXDIR", [1.0, 0.0, 0.0]), v.pt("$UCSYDIR", [0.0, 1.0, 0.0]));
    w.t(&v.s("$DIMPOST", 1));
    w.t(&v.s("$DIMAPOST", 1));
    // Dimension variables.
    w.bd(v.f("$DIMSCALE", 40, 1.0));
    w.bd(v.f("$DIMASZ", 40, if metric { 2.5 } else { 0.18 }));
    w.bd(v.f("$DIMEXO", 40, if metric { 0.625 } else { 0.0625 }));
    w.bd(v.f("$DIMDLI", 40, if metric { 3.75 } else { 0.38 }));
    w.bd(v.f("$DIMEXE", 40, if metric { 1.25 } else { 0.18 }));
    w.bd(v.f("$DIMRND", 40, 0.0));
    w.bd(v.f("$DIMDLE", 40, 0.0));
    w.bd(v.f("$DIMTP", 40, 0.0));
    w.bd(v.f("$DIMTM", 40, 0.0));
    if r2007() {
        w.bd(v.f("$DIMFXL", 40, 1.0));
        w.bd(v.f("$DIMJOGANG", 40, 45.0).to_radians());
        w.bs(v.i("$DIMTFILL", 70, 0) as i16);
        w.cmc(v.i("$DIMTFILLCLR", 62, 0) as i16);
    }
    w.b(v.b("$DIMTOL", false));
    w.b(v.b("$DIMLIM", false));
    w.b(v.b("$DIMTIH", !metric));
    w.b(v.b("$DIMTOH", !metric));
    w.b(v.b("$DIMSE1", false));
    w.b(v.b("$DIMSE2", false));
    w.bs(v.i("$DIMTAD", 70, if metric { 1 } else { 0 }) as i16);
    w.bs(v.i("$DIMZIN", 70, if metric { 8 } else { 0 }) as i16);
    w.bs(v.i("$DIMAZIN", 70, 0) as i16);
    if r2007() {
        w.bs(v.i("$DIMARCSYM", 70, 0) as i16);
    }
    w.bd(v.f("$DIMTXT", 40, if metric { 2.5 } else { 0.18 }));
    w.bd(v.f("$DIMCEN", 40, if metric { 2.5 } else { 0.09 }));
    w.bd(v.f("$DIMTSZ", 40, 0.0));
    w.bd(v.f("$DIMALTF", 40, 25.4));
    w.bd(v.f("$DIMLFAC", 40, 1.0));
    w.bd(v.f("$DIMTVP", 40, 0.0));
    w.bd(v.f("$DIMTFAC", 40, 1.0));
    w.bd(v.f("$DIMGAP", 40, if metric { 0.625 } else { 0.09 }));
    w.bd(v.f("$DIMALTRND", 40, 0.0));
    w.b(v.b("$DIMALT", false));
    w.bs(v.i("$DIMALTD", 70, 2) as i16);
    w.b(v.b("$DIMTOFL", metric));
    w.b(v.b("$DIMSAH", false));
    w.b(v.b("$DIMTIX", false));
    w.b(v.b("$DIMSOXD", false));
    w.cmc(v.i("$DIMCLRD", 70, 0) as i16);
    w.cmc(v.i("$DIMCLRE", 70, 0) as i16);
    w.cmc(v.i("$DIMCLRT", 70, 0) as i16);
    w.bs(v.i("$DIMADEC", 70, 0) as i16);
    w.bs(v.i("$DIMDEC", 70, if metric { 2 } else { 4 }) as i16);
    w.bs(v.i("$DIMTDEC", 70, if metric { 2 } else { 4 }) as i16);
    w.bs(v.i("$DIMALTU", 70, 2) as i16);
    w.bs(v.i("$DIMALTTD", 70, 2) as i16);
    w.bs(v.i("$DIMAUNIT", 70, 0) as i16);
    w.bs(v.i("$DIMFRAC", 70, 0) as i16);
    w.bs(v.i("$DIMLUNIT", 70, 2) as i16);
    w.bs(v.i("$DIMDSEP", 70, if metric { 44 } else { 46 }) as i16);
    w.bs(v.i("$DIMTMOVE", 70, 0) as i16);
    w.bs(v.i("$DIMJUST", 70, 0) as i16);
    w.b(v.b("$DIMSD1", false));
    w.b(v.b("$DIMSD2", false));
    w.bs(v.i("$DIMTOLJ", 70, 1) as i16);
    w.bs(v.i("$DIMTZIN", 70, if metric { 8 } else { 0 }) as i16);
    w.bs(v.i("$DIMALTZ", 70, 0) as i16);
    w.bs(v.i("$DIMALTTZ", 70, 0) as i16);
    w.b(v.b("$DIMUPT", false));
    w.bs(v.i("$DIMATFIT", 70, 3) as i16);
    if r2007() {
        w.b(v.b("$DIMFXLON", false));
    }
    if r2010() {
        w.b(v.b("$DIMTXTDIRECTION", false));
        w.bd(v.f("$DIMALTMZF", 40, 100.0));
        w.t(&v.s("$DIMALTMZS", 1));
        w.bd(v.f("$DIMMZF", 40, 100.0));
        w.t(&v.s("$DIMMZS", 1));
    }
    w.hd(5, h.dimtxsty);
    for _ in 0..4 {
        w.hd(5, 0); // DIMLDRBLK, DIMBLK, DIMBLK1, DIMBLK2
    }
    if r2007() {
        for _ in 0..3 {
            w.hd(5, 0); // DIMLTYPE, DIMLTEX1, DIMLTEX2
        }
    }
    w.bs(v.i("$DIMLWD", 70, -2) as i16);
    w.bs(v.i("$DIMLWE", 70, -2) as i16);
    // Tables and dictionaries.
    w.hd(3, h.block_control);
    w.hd(3, h.layer_control);
    w.hd(3, h.style_control);
    w.hd(3, h.ltype_control);
    w.hd(3, h.view_control);
    w.hd(3, h.ucs_control);
    w.hd(3, h.vport_control);
    w.hd(3, h.appid_control);
    w.hd(3, h.dimstyle_control);
    if !r2004() {
        w.hd(3, h.vx_control);
    }
    w.hd(5, h.dict_group);
    w.hd(5, h.dict_mlinestyle);
    w.hd(3, h.dict_named);
    w.bs(v.i("$TSTACKALIGN", 70, 1) as i16);
    w.bs(v.i("$TSTACKSIZE", 70, 70) as i16);
    w.t(&v.s("$HYPERLINKBASE", 1));
    w.t(&v.s("$STYLESHEET", 1));
    w.hd(5, h.dict_layout);
    w.hd(5, h.dict_plotsettings);
    w.hd(5, h.dict_plotstylename);
    if r2004() {
        w.hd(5, h.dict_material);
        w.hd(5, h.dict_color);
    }
    if r2007() {
        w.hd(5, h.dict_visualstyle);
    }
    if r2013() {
        w.hd(5, 0); // unknown dictionary
    }
    // Flags: current lineweight (ByLayer = 29), lineweight display, XEDIT.
    let celweight = super::enc::lw_index(v.i("$CELWEIGHT", 370, -1)) as i32;
    let mut flags = celweight & 0x1F;
    if !v.b("$LWDISPLAY", false) {
        flags |= 0x200;
    }
    flags |= 0x800; // EXTNAMES
    flags |= 0x2000; // PSTYLEMODE: colour-dependent plot styles
    w.bl(flags);
    w.bs(v.i("$INSUNITS", 70, if metric { 4 } else { 1 }) as i16);
    w.bs(0); // CEPSNTYPE: by layer
    w.t(&guid(h.handseed ^ 0x5341_4D52));
    w.t(&guid(h.handseed.wrapping_mul(2_654_435_761)));
    if r2004() {
        // SORTENTS, INDEXCTL, HIDETEXT, XCLIPFRAME, DIMASSOC, HALOGAP as AutoCAD
        // 2004 writes them.
        for v in [127, 0, 0, 2, 1, 0] {
            w.rc(v);
        }
        w.bs(257); // OBSCUREDCOLOR
        w.bs(257); // INTERSECTIONCOLOR
        w.rc(0); // OBSCUREDLTYPE
        w.rc(0); // INTERSECTIONDISPLAY
        w.t(""); // PROJECTNAME
    }
    w.hd(5, h.paper);
    w.hd(5, h.model);
    w.hd(5, h.ltype_bylayer);
    w.hd(5, h.ltype_byblock);
    w.hd(5, h.ltype_continuous);
    if r2007() {
        r2007_vars(&mut w);
    } else {
        for _ in 0..4 {
            w.bs(0); // unknown R14+ values
        }
    }
    if r2007() {
        let Hw { d, h } = w;
        return super::with_bitsize(d, &h);
    }
    w.align();
    let n = w.byte_len();
    w.d.buf.truncate(n);
    w.d.buf
}

/// The R2007+ variables (camera, solids history, lofting, geographic location,
/// lights, interference and shadows) with AutoCAD's default values.
fn r2007_vars(w: &mut Hw) {
    w.b(false); // CAMERADISPLAY
    w.bl(0);
    w.bl(10);
    w.bd(1.0);
    w.bd(2.0); // STEPSPERSEC
    w.bd(6.0); // STEPSIZE
    w.bd(2.0); // 3DDWFPREC
    w.bd(50.0); // LENSLENGTH
    w.bd(0.0); // CAMERAHEIGHT
    w.rc(0); // SOLIDHIST
    w.rc(1); // SHOWHIST
    w.bd(0.25); // PSOLWIDTH
    w.bd(4.0); // PSOLHEIGHT
    w.bd(std::f64::consts::FRAC_PI_2); // LOFTANG1
    w.bd(std::f64::consts::FRAC_PI_2); // LOFTANG2
    w.bd(0.0); // LOFTMAG1
    w.bd(0.0); // LOFTMAG2
    w.bs(7); // LOFTPARAM
    w.rc(1); // LOFTNORMALS
    w.bd(37.795); // LATITUDE
    w.bd(-122.394); // LONGITUDE
    w.bd(0.0); // NORTHDIRECTION
    w.bl(-8000); // TIMEZONE
    w.rc(1); // LIGHTGLYPHDISPLAY
    w.rc(1); // TILEMODELIGHTSYNCH
    w.rc(2); // DWFFRAME
    w.rc(0); // DGNFRAME
    w.b(true); // REALWORLDSCALE
    w.cmc(1); // INTERFERECOLOR
    w.hd(5, 0); // INTERFEREOBJVS
    w.hd(5, 0); // INTERFEREVPVS
    w.hd(5, 0); // DRAGVS
    w.rc(0); // CSHADOW
    w.bd(0.0); // SHADOWPLANELOCATION
}

/// UCS origin and axes (world) and the R2000 orthographic UCS fields.
fn ucs(w: &mut Hw) {
    ucs_at(w, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
}

/// The UCS with this origin and axes.
fn ucs_at(w: &mut Hw, origin: [f64; 3], x: [f64; 3], y: [f64; 3]) {
    w.bd3(origin);
    w.bd3(x);
    w.bd3(y);
    w.hd(5, 0); // UCSNAME
    w.hd(5, 0); // UCSORTHOREF
    w.bs(0); // UCSORTHOVIEW
    w.hd(5, 0); // UCSBASE
    for _ in 0..6 {
        w.bd3([0.0, 0.0, 0.0]); // origins of the orthographic UCSs
    }
}

/// A GUID string "{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}" from a seed and the time.
fn guid(seed: u64) -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut x = seed ^ t ^ 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let (a, b) = (next(), next());
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:04X}-{:012X}}}",
        a >> 32,
        (a >> 16) & 0xFFFF,
        (a & 0x0FFF) | 0x4000,
        ((b >> 48) & 0x3FFF) | 0x8000,
        b & 0xFFFF_FFFF_FFFF
    )
}
