// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Header variables (AcDb:Header section, ODA specification chapter 9).
//!
//! The variables are stored in a fixed order that depends on the version; only the
//! ones used by Draftwork are kept, the others are read and discarded. From R2007
//! strings are in a string stream and handles in a handle stream; before, both are
//! inline in the data stream.

use super::Ver;
use super::bits::{Bits, R};
use super::objects::{V, lineweight, string_stream};

/// A header variable as DXF: name ("$LTSCALE") and group codes.
pub type HeaderVar = (String, Vec<(i32, V)>);

/// Sentinel at the start of the header section.
const SENTINEL: [u8; 16] = [0xCF, 0x7B, 0x1F, 0x23, 0xFD, 0xDE, 0x38, 0xA9, 0x5F, 0x7C, 0x68, 0xB8, 0x4E, 0x6D, 0x33, 0x5F];

/// True when the section sizes have a high 32-bit word (R2010+ files with a
/// maintenance version above 3, and all R2018+ files).
pub fn has_size_hi(ver: Ver, maint: u8) -> bool {
    ver >= Ver::R2018 || (ver >= Ver::R2010 && maint > 3)
}

struct Hd<'a> {
    d: Bits<'a>,
    h: Bits<'a>,
    ver: Ver,
}

impl Hd<'_> {
    /// Handle: handle stream from R2007, data stream before.
    fn href(&mut self) -> R<u64> {
        let h = if self.ver >= Ver::R2007 { self.h.h()? } else { self.d.h()? };
        Ok(h.value)
    }

    /// Text inline in the data stream (before R2007 only).
    fn tv_old(&mut self) -> R<()> {
        if self.ver < Ver::R2007 {
            self.d.t8()?;
        }
        Ok(())
    }

    fn skip_b(&mut self, n: usize) -> R<()> {
        for _ in 0..n {
            self.d.b()?;
        }
        Ok(())
    }

    fn skip_bs(&mut self, n: usize) -> R<()> {
        for _ in 0..n {
            self.d.bs()?;
        }
        Ok(())
    }

    fn skip_bd(&mut self, n: usize) -> R<()> {
        for _ in 0..n {
            self.d.bd()?;
        }
        Ok(())
    }

    fn skip_bl(&mut self, n: usize) -> R<()> {
        for _ in 0..n {
            self.d.bl()?;
        }
        Ok(())
    }

    fn skip_3bd(&mut self, n: usize) -> R<()> {
        for _ in 0..n {
            self.d.bd3()?;
        }
        Ok(())
    }

    fn cmc(&mut self) -> R<()> {
        self.d.bs()?;
        if self.ver >= Ver::R2004 {
            self.d.bl()?;
            let flags = self.d.rc()?;
            // Color names: inline before R2007 (in the string stream after).
            if self.ver < Ver::R2007 {
                if flags & 1 != 0 {
                    self.d.t8()?;
                }
                if flags & 2 != 0 {
                    self.d.t8()?;
                }
            }
        }
        Ok(())
    }
}

/// Reads the header variables; returns an empty list when the section cannot be read.
pub fn read(data: &[u8], ver: Ver, maint: u8) -> Vec<HeaderVar> {
    let mut out = vec![];
    if data.len() < 32 || data[..16] != SENTINEL {
        return out;
    }
    let _ = read_vars(data, ver, maint, &mut out);
    out
}

fn read_vars(data: &[u8], ver: Ver, maint: u8, out: &mut Vec<HeaderVar>) -> R<()> {
    let mut d = Bits::new(data, ver);
    d.pos = 16 * 8;
    let size = d.rl()? as usize;
    let mut h = Bits::at(data, ver, 0, 0);
    if ver >= Ver::R2007 {
        if has_size_hi(ver, maint) {
            d.rl()?;
        }
        let base = d.pos;
        let bitsize = d.rl()? as usize;
        let endbit = base + bitsize;
        let s = string_stream(data, ver, endbit);
        d.end = if s.end > 0 { s.pos } else { endbit };
        h = Bits::at(data, ver, endbit, data.len() * 8);
    } else {
        d.end = (20 + size) * 8;
    }
    let mut x = Hd { d, h, ver };
    let f = |v: f64| V::F(v);
    if ver >= Ver::R2013 {
        x.d.bll()?;
    }
    x.skip_bd(4)?;
    if ver < Ver::R2007 {
        for _ in 0..4 {
            x.d.t8()?;
        }
    }
    x.skip_bl(2)?;
    if ver < Ver::R2004 {
        x.href()?; // current VX (R13-R2000)
    }
    x.skip_b(2)?; // DIMASO, DIMSHO
    x.skip_b(6)?; // PLINEGEN ... PSLTSCALE
    let limcheck = x.d.b()?;
    out.push(("$LIMCHECK".into(), vec![(70, V::I(limcheck as i64))]));
    if ver >= Ver::R2004 {
        x.skip_b(1)?; // unknown (R2004+)
    }
    x.skip_b(2)?; // USRTIMER, SKPOLY
    let angdir = x.d.b()?;
    out.push(("$ANGDIR".into(), vec![(70, V::I(angdir as i64))]));
    x.skip_b(1)?; // SPLFRAME
    x.skip_b(2)?; // MIRRTEXT, WORLDVIEW
    x.skip_b(3)?; // TILEMODE, PLIMCHECK, VISRETAIN
    x.skip_b(2)?; // DISPSILH, PELLIPSE
    x.skip_bs(2)?; // PROXYGRAPHICS, TREEDEPTH
    for name in ["$LUNITS", "$LUPREC", "$AUNITS", "$AUPREC"] {
        let v = x.d.bs()?;
        out.push((name.into(), vec![(70, V::I(v as i64))]));
    }
    x.skip_bs(1)?; // ATTMODE
    let pdmode = x.d.bs()?;
    if ver >= Ver::R2004 {
        x.skip_bl(3)?;
    }
    x.skip_bs(5)?; // USERI1-5
    x.skip_bs(14)?; // SPLINESEGS ... TEXTQLTY
    let ltscale = x.d.bd()?;
    let textsize = x.d.bd()?;
    x.skip_bd(2)?; // TRACEWID, SKETCHINC
    let filletrad = x.d.bd()?;
    x.skip_bd(2)?; // THICKNESS, ANGBASE
    let pdsize = x.d.bd()?;
    x.skip_bd(1 + 5 + 4 + 2)?; // PLINEWID, USERR1-5, CHAMFERA-D, FACETRES, CMLSCALE
    let celtscale = x.d.bd()?;
    x.tv_old()?; // MENU
    // TDUCREATE (UTC), then TDUUPDATE.
    let (days, ms) = (x.d.bl()?, x.d.bl()?);
    if days > 0 {
        out.push(("$TDUCREATE".into(), vec![(40, f(days as f64 + ms as f64 / 86_400_000.0))]));
    }
    x.skip_bl(2)?;
    if ver >= Ver::R2004 {
        x.skip_bl(3)?;
    }
    x.skip_bl(4)?; // TDINDWG, TDUSRTIMER
    x.cmc()?; // CECOLOR
    x.d.h()?; // HANDSEED (always in the data stream)
    let clayer = x.href()?;
    let textstyle = x.href()?;
    let celtype = x.href()?;
    if ver >= Ver::R2007 {
        x.href()?; // CMATERIAL
    }
    let dimstyle = x.href()?;
    x.href()?; // CMLSTYLE
    out.push(("$LTSCALE".into(), vec![(40, f(ltscale))]));
    out.push(("$CELTSCALE".into(), vec![(40, f(celtscale))]));
    out.push(("$TEXTSIZE".into(), vec![(40, f(textsize))]));
    out.push(("$FILLETRAD".into(), vec![(40, f(filletrad))]));
    out.push(("$PDMODE".into(), vec![(70, V::I(pdmode as i64))]));
    out.push(("$PDSIZE".into(), vec![(40, f(pdsize))]));
    out.push(("$CLAYER".into(), vec![(8, V::Name(clayer))]));
    out.push(("$TEXTSTYLE".into(), vec![(7, V::Name(textstyle))]));
    out.push(("$CELTYPE".into(), vec![(6, V::Name(celtype))]));
    out.push(("$DIMSTYLE".into(), vec![(2, V::Name(dimstyle))]));

    // Paper space settings.
    x.skip_bd(1)?; // PSVPSCALE
    x.skip_3bd(3)?; // PINSBASE, PEXTMIN, PEXTMAX
    x.d.rd2()?;
    x.d.rd2()?;
    x.skip_bd(1)?;
    x.skip_3bd(3)?;
    x.href()?; // PUCSNAME
    x.href()?; // PUCSORTHOREF
    x.skip_bs(1)?;
    x.href()?; // PUCSBASE
    x.skip_3bd(6)?;
    // Model space settings.
    let insbase = x.d.bd3()?;
    out.push(("$INSBASE".into(), vec![(10, f(insbase[0])), (20, f(insbase[1])), (30, f(insbase[2]))]));
    x.skip_3bd(2)?; // EXTMIN, EXTMAX
    for name in ["$LIMMIN", "$LIMMAX"] {
        let p = x.d.rd2()?;
        out.push((name.into(), vec![(10, f(p[0])), (20, f(p[1]))]));
    }
    x.skip_bd(1)?; // ELEVATION
    for name in ["$UCSORG", "$UCSXDIR", "$UCSYDIR"] {
        let p = x.d.bd3()?;
        out.push((name.into(), vec![(10, f(p[0])), (20, f(p[1])), (30, f(p[2]))]));
    }
    x.href()?; // UCSNAME
    x.href()?; // UCSORTHOREF
    x.skip_bs(1)?;
    x.href()?; // UCSBASE
    x.skip_3bd(6)?;
    x.tv_old()?; // DIMPOST
    x.tv_old()?; // DIMAPOST
    let dimscale = x.d.bd()?;
    out.push(("$DIMSCALE".into(), vec![(40, f(dimscale))]));
    x.skip_bd(8)?; // DIMASZ ... DIMTM
    if ver >= Ver::R2007 {
        x.skip_bd(2)?;
        x.skip_bs(1)?;
        x.cmc()?;
    }
    x.skip_b(6)?;
    x.skip_bs(3)?;
    if ver >= Ver::R2007 {
        x.skip_bs(1)?;
    }
    x.skip_bd(8)?; // DIMTXT ... DIMGAP
    x.skip_bd(1)?; // DIMALTRND
    x.skip_b(1)?;
    x.skip_bs(1)?;
    x.skip_b(4)?;
    x.cmc()?;
    x.cmc()?;
    x.cmc()?;
    x.skip_bs(11)?; // DIMADEC ... DIMJUST
    x.skip_b(2)?;
    x.skip_bs(4)?;
    x.skip_b(1)?;
    x.skip_bs(1)?; // DIMATFIT
    if ver >= Ver::R2007 {
        x.skip_b(1)?;
    }
    if ver >= Ver::R2010 {
        x.skip_b(1)?;
        x.skip_bd(2)?;
    }
    for _ in 0..5 {
        x.href()?; // DIMTXSTY, DIMLDRBLK, DIMBLK, DIMBLK1, DIMBLK2
    }
    if ver >= Ver::R2007 {
        for _ in 0..3 {
            x.href()?;
        }
    }
    x.skip_bs(2)?; // DIMLWD, DIMLWE
    // Control objects (with VX_CONTROL before R2004) and dictionaries.
    for _ in 0..if ver < Ver::R2004 { 13 } else { 12 } {
        x.href()?;
    }
    x.skip_bs(2)?; // TSTACKALIGN, TSTACKSIZE
    x.tv_old()?;
    x.tv_old()?;
    for _ in 0..3 {
        x.href()?;
    }
    if ver >= Ver::R2004 {
        x.href()?; // DICTIONARY_MATERIAL
        x.href()?; // DICTIONARY_COLOR
    }
    if ver >= Ver::R2007 {
        x.href()?;
    }
    if ver >= Ver::R2013 {
        x.href()?;
    }
    let flags = x.d.bl()?;
    out.push(("$CELWEIGHT".into(), vec![(370, V::I(lineweight((flags & 0x1F) as u8)))]));
    let insunits = x.d.bs()?;
    out.push(("$INSUNITS".into(), vec![(70, V::I(insunits as i64))]));
    Ok(())
}

/// The drawing properties of the AcDb:SummaryInfo section (AutoCAD 2004 and later), as
/// the header variables of a DXF file: texts of 8 bits up to 2004, of 16 from 2007.
pub fn summary(data: &[u8], wide: bool) -> Vec<HeaderVar> {
    // A text: its length (with the final zero), then its characters.
    fn text(data: &[u8], i: &mut usize, wide: bool) -> Option<String> {
        let n = u16::from_le_bytes(data.get(*i..*i + 2)?.try_into().ok()?) as usize;
        *i += 2;
        let size = if wide { 2 * n } else { n };
        let b = data.get(*i..*i + size)?;
        *i += size;
        let s: String = if wide { String::from_utf16_lossy(&b.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) } else { b.iter().map(|&c| c as char).collect() };
        Some(s.trim_end_matches('\0').to_string())
    }
    let mut out = vec![];
    let mut i = 0;
    for name in ["$TITLE", "$SUBJECT", "$AUTHOR", "$KEYWORDS", "$COMMENTS", "$LASTSAVEDBY", "$REVISIONNUMBER", "$HYPERLINKBASE"] {
        let Some(v) = text(data, &mut i, wide) else { return out };
        out.push((name.into(), vec![(1, V::S(v))]));
    }
    // Editing time, creation and update (UTC), then the custom properties.
    i += 24;
    let Some(n) = data.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]])) else { return out };
    i += 2;
    for _ in 0..n.min(1000) {
        let (Some(k), Some(v)) = (text(data, &mut i, wide), text(data, &mut i, wide)) else { break };
        out.push(("$CUSTOMPROPERTYTAG".into(), vec![(1, V::S(k))]));
        out.push(("$CUSTOMPROPERTY".into(), vec![(1, V::S(v))]));
    }
    out
}
