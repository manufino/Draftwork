// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Object decoding (ODA specification, chapters 20 and 23): object map, classes,
//! common object/entity data and the prescriptions of the supported types.
//! Every object becomes an [`Obj`] holding DXF group codes, so the DXF reader can
//! convert it.

use super::Ver;
use super::bits::{Bits, DwgColor, Eof, Href, R};
use std::collections::HashMap;

/// DXF value of a decoded object.
#[derive(Debug, Clone, PartialEq)]
pub enum V {
    S(String),
    F(f64),
    I(i64),
    /// A handle written as hexadecimal (code 5, 330, 340...).
    H(u64),
    /// A handle resolved to the name of the referenced table record or block.
    Name(u64),
}

/// A decoded object.
#[derive(Debug, Clone, Default)]
pub struct Obj {
    pub handle: u64,
    /// DXF type name ("LINE", "LAYER", "BLOCK_HEADER"...).
    pub kind: String,
    pub is_entity: bool,
    /// Entity mode: 0 = owner handle present, 1 = paper space, 2 = model space.
    pub entmode: u8,
    pub owner: u64,
    /// Table record or block name.
    pub name: String,
    pub codes: Vec<(i32, V)>,
    /// Vertices of an LWPOLYLINE (not in `codes`: drawings with millions of them
    /// would become hundreds of megabytes of DXF text).
    pub vertices: Vec<draftwork_core::entity::PolyVertex>,
    /// Owned objects (block entities, polyline vertices, insert attributes).
    pub owned: Vec<u64>,
    /// Extra handle: layout of a block header, block record of a layout.
    pub link: u64,
    /// Tables: the bits of the insertion point.
    pub place: Option<(usize, usize)>,
}

impl Obj {
    fn push(&mut self, code: i32, v: V) {
        self.codes.push((code, v));
    }
    fn f(&mut self, code: i32, v: f64) {
        self.codes.push((code, V::F(v)));
    }
    fn i(&mut self, code: i32, v: i64) {
        self.codes.push((code, V::I(v)));
    }
    fn s(&mut self, code: i32, v: String) {
        self.codes.push((code, V::S(v)));
    }
    fn pt(&mut self, code: i32, p: [f64; 3]) {
        self.f(code, p[0]);
        self.f(code + 10, p[1]);
        self.f(code + 20, p[2]);
    }
    fn pt2(&mut self, code: i32, p: [f64; 2]) {
        self.f(code, p[0]);
        self.f(code + 10, p[1]);
    }
    fn extrusion(&mut self, e: [f64; 3]) {
        if e != [0.0, 0.0, 1.0] {
            self.pt(210, e);
        }
    }
}

/// Reads the object map (AcDb:Handles): handle → offset in AcDb:AcDbObjects.
pub fn object_map(data: &[u8], ver: Ver) -> Vec<(u64, usize)> {
    let mut out = vec![];
    let mut pos = 0usize;
    while pos + 2 <= data.len() {
        let size = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
        if size <= 2 {
            break;
        }
        // Handles and offsets are deltas from the previous entry of the same section.
        let mut last_h: u64 = 0;
        let mut last_loc: i64 = 0;
        let end = (pos + size).min(data.len());
        let mut r = Bits::new(&data[..end], ver);
        r.pos = (pos + 2) * 8;
        while r.pos < end * 8 {
            let (Ok(dh), Ok(dl)) = (r.umc(), r.mc()) else {
                break;
            };
            last_h = last_h.wrapping_add(dh);
            last_loc += dl;
            if last_loc >= 0 {
                out.push((last_h, last_loc as usize));
            }
        }
        pos = end + 2; // CRC
    }
    out
}

/// A custom class: DXF name and whether its objects are entities.
#[derive(Debug, Clone)]
pub struct Class {
    pub dxf_name: String,
    pub is_entity: bool,
    pub cpp: String,
    pub app: String,
    pub flags: i64,
    pub zombie: bool,
    pub version: i64,
    pub maintenance: i64,
}

impl Class {
    pub fn definition(&self) -> draftwork_core::preserve::ClassDef {
        draftwork_core::preserve::ClassDef {
            dxf: self.dxf_name.clone(),
            cpp: self.cpp.clone(),
            app: self.app.clone(),
            flags: self.flags,
            zombie: self.zombie,
            entity: self.is_entity,
            version: self.version,
            maintenance: self.maintenance,
        }
    }
}

/// Reads the class definitions (AcDb:Classes), keyed by class number (500...).
pub fn classes(data: &[u8], ver: Ver, maint: u8) -> HashMap<u16, Class> {
    let mut out = HashMap::new();
    let _ = read_classes(data, ver, maint, &mut out);
    out
}

fn read_classes(data: &[u8], ver: Ver, maint: u8, out: &mut HashMap<u16, Class>) -> R<()> {
    let mut r = Bits::new(data, ver);
    r.pos = 16 * 8;
    let size = r.rl()? as usize;
    if super::header::has_size_hi(ver, maint) {
        r.rl()?; // high 32 bits of the size
    }
    let mut strings = None;
    if ver >= Ver::R2007 {
        // The bit size counts from the position of the bit size field itself.
        let base = r.pos;
        let bitsize = r.rl()? as usize;
        let endbit = base + bitsize;
        let st = string_stream(data, ver, endbit);
        // Class data ends where the string stream begins.
        r.end = if st.end > 0 { st.pos } else { endbit };
        strings = Some(st);
    } else {
        r.end = (20 + size) * 8;
    }
    if ver >= Ver::R2004 {
        let _max = r.bs()?;
        r.rc()?;
        r.rc()?;
        r.b()?;
    }
    loop {
        let num = r.bs()? as u16;
        let flags = r.bs()? as u16 as i64;
        let (app, cpp, dxf) = match strings.as_mut() {
            Some(s) => (s.tu()?, s.tu()?, s.tu()?),
            None => (r.t8()?, r.t8()?, r.t8()?),
        };
        let zombie = r.b()?;
        let id = r.bs()?;
        let (mut version, mut maintenance) = (20, 0);
        if ver >= Ver::R2004 {
            r.bl()?;
            version = r.bs()? as i64;
            maintenance = r.bs()? as i64;
            r.bl()?;
            r.bl()?;
        }
        out.insert(
            num,
            Class {
                dxf_name: dxf,
                is_entity: id == 0x1F2,
                cpp,
                app,
                flags,
                zombie,
                version,
                maintenance,
            },
        );
        if r.end.saturating_sub(r.pos) < 16 {
            return Ok(());
        }
    }
}

/// DXF groups (1000-1071) of the extended data of one application (ODA 2.14):
/// each item is a byte group code - 1000 followed by its value.
fn eed_codes(d: &[u8], ver: Ver, out: &mut Vec<(i32, V)>) {
    let mut p = 0usize;
    let take = |p: &mut usize, n: usize| -> Option<&[u8]> {
        let s = d.get(*p..*p + n)?;
        *p += n;
        Some(s)
    };
    let f64_at = |b: &[u8]| f64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
    while p < d.len() {
        let code = d[p];
        p += 1;
        let item = match code {
            0 => {
                if ver >= Ver::R2007 {
                    let Some(n) = take(&mut p, 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize) else { break };
                    let Some(b) = take(&mut p, n * 2) else { break };
                    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                    (1000, V::S(String::from_utf16_lossy(&units)))
                } else {
                    let Some(n) = take(&mut p, 1).map(|b| b[0] as usize) else { break };
                    if take(&mut p, 2).is_none() {
                        break; // code page
                    }
                    let Some(b) = take(&mut p, n) else { break };
                    (1000, V::S(super::bits::decode_ansi(b)))
                }
            }
            2 => {
                let Some(b) = take(&mut p, 1) else { break };
                (1002, V::S(if b[0] == 0 { "{" } else { "}" }.into()))
            }
            3 | 5 => {
                let Some(b) = take(&mut p, 8) else { break };
                let h = u64::from_be_bytes(b.try_into().unwrap_or([0; 8]));
                if code == 3 { (1003, V::Name(h)) } else { (1005, V::H(h)) }
            }
            4 => {
                let Some(n) = take(&mut p, 1).map(|b| b[0] as usize) else { break };
                let Some(b) = take(&mut p, n) else { break };
                (1004, V::S(b.iter().map(|x| format!("{x:02X}")).collect()))
            }
            10..=13 => {
                let Some(b) = take(&mut p, 24) else { break };
                let c = 1000 + code as i32;
                out.push((c, V::F(f64_at(&b[0..8]))));
                out.push((c + 10, V::F(f64_at(&b[8..16]))));
                (c + 20, V::F(f64_at(&b[16..24])))
            }
            40..=42 => {
                let Some(b) = take(&mut p, 8) else { break };
                (1000 + code as i32, V::F(f64_at(b)))
            }
            70 => {
                let Some(b) = take(&mut p, 2) else { break };
                (1070, V::I(i16::from_le_bytes([b[0], b[1]]) as i64))
            }
            71 => {
                let Some(b) = take(&mut p, 4) else { break };
                (1071, V::I(i32::from_le_bytes(b.try_into().unwrap_or([0; 4])) as i64))
            }
            _ => break,
        };
        out.push(item);
    }
}

/// Locates the string stream of an R2007+ object whose data ends at `endbit`.
pub(crate) fn string_stream(data: &[u8], ver: Ver, endbit: usize) -> Bits<'_> {
    let empty = Bits::at(data, ver, 0, 0);
    if endbit == 0 || endbit > data.len() * 8 {
        return empty;
    }
    let mut r = Bits::at(data, ver, endbit - 1, endbit);
    if r.b() != Ok(true) {
        return empty;
    }
    let mut start = endbit - 1;
    let Some(s) = start.checked_sub(16) else {
        return empty;
    };
    start = s;
    let mut r = Bits::at(data, ver, start, endbit);
    let Ok(mut size) = r.rs().map(|v| v as usize) else {
        return empty;
    };
    if size & 0x8000 != 0 {
        let Some(s) = start.checked_sub(16) else {
            return empty;
        };
        start = s;
        let mut r = Bits::at(data, ver, start, endbit);
        let Ok(hi) = r.rs() else { return empty };
        size = (size & 0x7FFF) | ((hi as usize) << 15);
    }
    match start.checked_sub(size) {
        Some(s) => Bits::at(data, ver, s, start),
        None => empty,
    }
}

/// Readers of one object: data stream, string stream (R2007+) and handle stream.
struct O<'a> {
    d: Bits<'a>,
    s: Bits<'a>,
    h: Bits<'a>,
    ver: Ver,
    handle: u64,
}

impl O<'_> {
    fn tv(&mut self) -> R<String> {
        if self.ver >= Ver::R2007 {
            self.s.tu()
        } else {
            self.d.t8()
        }
    }

    fn cmc(&mut self) -> R<DwgColor> {
        if self.ver < Ver::R2004 {
            return Ok(DwgColor {
                index: self.d.bs()?,
                ..Default::default()
            });
        }
        let idx = self.d.bs()?;
        let rgb = self.d.bl()? as u32;
        let flags = self.d.rc()?;
        if flags & 1 != 0 {
            self.tv()?;
        }
        if flags & 2 != 0 {
            self.tv()?;
        }
        Ok(match rgb >> 24 {
            0xC0 => DwgColor {
                index: 256,
                ..Default::default()
            },
            0xC1 => DwgColor {
                index: 0,
                ..Default::default()
            },
            0xC2 => DwgColor {
                index: idx,
                rgb: Some(rgb & 0xFF_FFFF),
                has_book: false,
            },
            0xC3 => DwgColor {
                index: (rgb & 0xFF) as i16,
                ..Default::default()
            },
            _ => DwgColor {
                index: idx,
                ..Default::default()
            },
        })
    }

    /// Next handle of the handle stream, as an absolute handle.
    fn href(&mut self) -> R<u64> {
        let h: Href = self.h.h()?;
        Ok(h.absolute(self.handle))
    }

    /// Text entity data (TEXT, ATTRIB, ATTDEF) as DXF codes; `vcode` is the vertical
    /// alignment code (73 for TEXT, 74 for attributes).
    fn text_data(&mut self, o: &mut Obj, vcode: i32) -> R<()> {
        let df = self.d.rc()?;
        let elev = if df & 1 == 0 { self.d.rd()? } else { 0.0 };
        let ins = self.d.rd2()?;
        let align = if df & 2 == 0 {
            Some([self.d.dd(ins[0])?, self.d.dd(ins[1])?])
        } else {
            None
        };
        let ext = self.d.be()?;
        let _th = self.d.bt()?;
        let oblique = if df & 4 == 0 { self.d.rd()? } else { 0.0 };
        let rot = if df & 8 == 0 { self.d.rd()? } else { 0.0 };
        let height = self.d.rd()?;
        let width = if df & 0x10 == 0 { self.d.rd()? } else { 1.0 };
        let value = self.tv()?;
        let _gen = if df & 0x20 == 0 { self.d.bs()? } else { 0 };
        let ha = if df & 0x40 == 0 { self.d.bs()? } else { 0 };
        let va = if df & 0x80 == 0 { self.d.bs()? } else { 0 };
        o.pt(10, [ins[0], ins[1], elev]);
        if let Some(a) = align {
            o.pt(11, [a[0], a[1], elev]);
        }
        o.f(40, height);
        o.s(1, value);
        o.f(50, rot.to_degrees());
        o.f(41, width);
        o.f(51, oblique.to_degrees());
        o.i(72, ha as i64);
        o.i(vcode, va as i64);
        o.extrusion(ext);
        Ok(())
    }
}

/// Lineweight index (DWG) → DXF lineweight (1/100 mm, -1 by layer, -2 by block, -3 default).
pub fn lineweight(idx: u8) -> i64 {
    const LW: [i64; 24] = [
        0, 5, 9, 13, 15, 18, 20, 25, 30, 35, 40, 50, 53, 60, 70, 80, 90, 100, 106, 120, 140, 158,
        200, 211,
    ];
    match idx {
        0..=23 => LW[idx as usize],
        // 28 is found in old files: AutoCAD reads it as by layer.
        28 | 29 => -1,
        30 => -2,
        _ => -3,
    }
}

/// The values of a MLEADERSTYLE in their order: DXF code and kind (S short, L long,
/// D double, B bit, T text, C color, H handle).
pub const MLEADER_STYLE: &[(i32, char)] = &[
    (170, 'S'), (171, 'S'), (172, 'S'), (90, 'L'), (40, 'D'), (41, 'D'), (173, 'S'), (91, 'C'), (340, 'H'), (92, 'L'), (290, 'B'), (42, 'D'), (291, 'B'), (43, 'D'), (3, 'T'),
    (341, 'H'), (44, 'D'), (300, 'T'), (342, 'H'), (174, 'S'), (178, 'S'), (175, 'S'), (176, 'S'), (93, 'C'), (45, 'D'), (292, 'B'), (297, 'B'), (46, 'D'), (343, 'H'), (94, 'C'),
    (47, 'D'), (49, 'D'), (140, 'D'), (293, 'B'), (141, 'D'), (294, 'B'), (177, 'S'), (142, 'D'), (295, 'B'), (296, 'B'), (143, 'D'),
];

/// A color as the long integer of the multileaders.
fn raw_color(c: &super::bits::DwgColor) -> i64 {
    let v: u32 = match (c.rgb, c.index) {
        (Some(rgb), _) => 0xC200_0000 | rgb & 0xFF_FFFF,
        (None, 256) => 0xC000_0000,
        (None, 0) => 0xC100_0000,
        (None, i) => 0xC300_0000 | (i.clamp(1, 255) as u32),
    };
    v as i32 as i64
}

/// Decoding context shared by all objects.
pub struct Decoder<'a> {
    pub ver: Ver,
    pub data: &'a [u8],
    pub classes: HashMap<u16, Class>,
}

/// Name of an entity type the decoder skips (for the import report), `None` for
/// non-entity objects.
pub fn skipped_entity_name(typ: u16, classes: &HashMap<u16, Class>) -> Option<String> {
    Some(
        match typ {
            4..=6 => return None, // BLOCK, ENDBLK, SEQEND: rebuilt from the block headers
            12..=14 => "VERTEX",
            29 => "POLYFACE MESH",
            30 => "POLYGON MESH",
            33 => "SHAPE",
            37 => "REGION",
            38 => "3DSOLID",
            39 => "BODY",
            43 => "OLEFRAME",
            74 => "OLE2FRAME",
            t if t >= 500 => {
                let c = classes.get(&t)?;
                if !c.is_entity {
                    return None;
                }
                return Some(c.dxf_name.clone());
            }
            _ => return None,
        }
        .to_string(),
    )
}

/// Entity common data needed later in the handle stream.
struct EntCommon {
    entmode: u8,
    reactors: i32,
    xdic: bool,
    color: DwgColor,
    ltflags: u8,
    psflags: u8,
    matflags: u8,
    vs: [bool; 3],
    ltscale: f64,
    lw: u8,
    invisible: bool,
    /// Before R2004: the previous / next entity handles are present.
    links: bool,
}

impl<'a> Decoder<'a> {
    /// Object type and size at `offset` (diagnostics).
    pub fn type_at(&self, offset: usize) -> R<(u16, usize)> {
        let mut r = Bits::new(self.data.get(offset..).ok_or(Eof)?, self.ver);
        let size = r.ms()? as usize;
        if self.ver >= Ver::R2010 {
            r.umc()?;
        }
        Ok((r.ot()?, size))
    }

    /// Decodes the object at `offset`; `Ok(None)` for unsupported types.
    pub fn decode(&self, offset: usize) -> R<Option<Obj>> {
        let ver = self.ver;
        let mut r = Bits::new(self.data.get(offset..).ok_or(Eof)?, ver);
        let size = r.ms()? as usize;
        let hsize = if ver >= Ver::R2010 {
            r.umc()? as usize
        } else {
            0
        };
        let start = offset + r.pos / 8;
        let body = self.data.get(start..start + size).ok_or(Eof)?;
        let mut d = Bits::new(body, ver);
        let typ = d.ot()?;
        let endbit = if ver >= Ver::R2010 {
            (size * 8).checked_sub(hsize).ok_or(Eof)?
        } else {
            d.rl()? as usize
        };
        let handle = d.h()?.value;
        let s = if ver >= Ver::R2007 {
            string_stream(body, ver, endbit)
        } else {
            Bits::at(body, ver, 0, 0)
        };
        let h = Bits::at(body, ver, endbit, size * 8);
        d.end = endbit;
        let mut o = O {
            d,
            s,
            h,
            ver,
            handle,
        };
        // Extended entity data: (application, data bytes).
        let mut eed: Vec<(u64, Vec<u8>)> = vec![];
        loop {
            let n = o.d.bs()?;
            if n <= 0 {
                break;
            }
            let app = o.d.h()?.value;
            let mut data = Vec::with_capacity(n as usize);
            for _ in 0..n {
                data.push(o.d.rc()?);
            }
            eed.push((app, data));
        }
        let kind: &str = match typ {
            1 => "TEXT",
            2 => "ATTRIB",
            3 => "ATTDEF",
            7 => "INSERT",
            8 => "MINSERT",
            10 => "VERTEX_2D",
            11 => "VERTEX_3D",
            15 => "POLYLINE_2D",
            16 => "POLYLINE_3D",
            17 => "ARC",
            18 => "CIRCLE",
            19 => "LINE",
            20..=26 => "DIMENSION",
            27 => "POINT",
            28 => "3DFACE",
            31 => "SOLID",
            32 => "TRACE",
            34 => "VIEWPORT",
            35 => "ELLIPSE",
            36 => "SPLINE",
            40 => "RAY",
            41 => "XLINE",
            44 => "MTEXT",
            45 => "LEADER",
            46 => "TOLERANCE",
            47 => "MLINE",
            42 => "DICTIONARY",
            72 => "GROUP",
            73 => "MLINESTYLE",
            79 => "XRECORD",
            48 => "BLOCK_CONTROL",
            49 => "BLOCK_HEADER",
            51 => "LAYER",
            53 => "STYLE",
            57 => "LTYPE",
            67 => "APPID",
            69 => "DIMSTYLE",
            77 => "LWPOLYLINE",
            78 => "HATCH",
            82 => "LAYOUT",
            t if t >= 500 => match self.classes.get(&t).map(|c| c.dxf_name.as_str()) {
                Some("LWPOLYLINE") => "LWPOLYLINE",
                Some("HATCH") => "HATCH",
                Some("LAYOUT") => "LAYOUT",
                Some("MULTILEADER") => "MULTILEADER",
                Some("ACAD_TABLE") => "ACAD_TABLE",
                Some("ARC_DIMENSION") => "ARC_DIMENSION",
                Some("LARGE_RADIAL_DIMENSION") => "LARGE_RADIAL_DIMENSION",
                Some("IMAGE") => "IMAGE",
                Some("WIPEOUT") => "WIPEOUT",
                Some("IMAGEDEF") => "IMAGEDEF",
                Some("DIMASSOC") => "DIMASSOC",
                Some("BREAKDATA") => "BREAKDATA",
                Some("MLEADERSTYLE") => "MLEADERSTYLE",
                Some("FIELD") => "FIELD",
                Some("FIELDLIST") => "FIELDLIST",
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let is_entity = !matches!(
            kind,
            "BLOCK_CONTROL" | "BLOCK_HEADER" | "LAYER" | "STYLE" | "LTYPE" | "DIMSTYLE" | "LAYOUT" | "APPID" | "IMAGEDEF" | "MLINESTYLE" | "GROUP" | "DICTIONARY" | "DIMASSOC" | "MLEADERSTYLE" | "BREAKDATA" | "FIELD" | "FIELDLIST" | "XRECORD"
        );
        let mut obj = Obj {
            handle,
            kind: kind.to_string(),
            is_entity,
            ..Default::default()
        };
        if is_entity {
            let c = self.entity_common(&mut o)?;
            obj.entmode = c.entmode;
            obj.push(5, V::H(handle));
            self.entity(&mut o, &mut obj, typ, &c)?;
            for (app, data) in &eed {
                obj.push(1001, V::Name(*app));
                eed_codes(data, ver, &mut obj.codes);
            }
        } else {
            let reactors = o.d.bl()?;
            let xdic = if ver >= Ver::R2004 { !o.d.b()? } else { true };
            if ver >= Ver::R2013 {
                o.d.b()?;
            }
            obj.owner = o.href()?;
            for _ in 0..reactors.max(0) {
                o.href()?;
            }
            if xdic {
                o.href()?;
            }
            obj.push(5, V::H(handle));
            self.object(&mut o, &mut obj)?;
            // Dimension styles of AutoCAD 2000 and 2004 keep some variables as xdata.
            if kind == "DIMSTYLE" {
                for (app, data) in &eed {
                    obj.push(1001, V::Name(*app));
                    eed_codes(data, ver, &mut obj.codes);
                }
            }
        }
        Ok(Some(obj))
    }

    fn entity_common(&self, o: &mut O) -> R<EntCommon> {
        let ver = self.ver;
        if o.d.b()? {
            let n = if ver >= Ver::R2010 {
                o.d.bll()? as usize
            } else {
                o.d.rl()? as usize
            };
            o.d.pos += n * 8;
        }
        let entmode = o.d.bb()?;
        let reactors = o.d.bl()?;
        let xdic = if ver >= Ver::R2004 { !o.d.b()? } else { true };
        if ver >= Ver::R2013 {
            o.d.b()?;
        }
        // The "no links" bit only exists before R2004 (links are not used since);
        // when it is clear, the previous and next entity handles follow the
        // extension dictionary.
        let mut links = false;
        if ver < Ver::R2004 {
            links = !o.d.b()?;
        }
        let color = o.d.enc()?;
        let ltscale = o.d.bd()?;
        let ltflags = o.d.bb()?;
        let psflags = o.d.bb()?;
        let mut matflags = 0;
        if ver >= Ver::R2007 {
            matflags = o.d.bb()?;
            o.d.rc()?;
        }
        let mut vs = [false; 3];
        if ver >= Ver::R2010 {
            vs = [o.d.b()?, o.d.b()?, o.d.b()?];
        }
        let invisible = o.d.bs()? & 1 != 0;
        let lw = o.d.rc()?;
        Ok(EntCommon {
            entmode,
            reactors,
            xdic,
            color,
            ltflags,
            psflags,
            matflags,
            vs,
            ltscale,
            lw,
            invisible,
            links,
        })
    }

    /// Common entity handles, then the layer/linetype/color DXF codes.
    fn entity_handles(&self, o: &mut O, obj: &mut Obj, c: &EntCommon) -> R<()> {
        if c.entmode == 0 {
            obj.owner = o.href()?;
        }
        for _ in 0..c.reactors.max(0) {
            o.href()?;
        }
        if c.xdic {
            o.href()?;
        }
        if c.links {
            o.href()?; // previous entity
            o.href()?; // next entity
        }
        if self.ver >= Ver::R2004 && c.color.has_book {
            o.href()?;
        }
        let layer = o.href()?;
        obj.push(8, V::Name(layer));
        match c.ltflags {
            1 => obj.s(6, "ByBlock".into()),
            2 => obj.s(6, "Continuous".into()),
            3 => {
                let lt = o.href()?;
                obj.push(6, V::Name(lt));
            }
            _ => {}
        }
        if self.ver >= Ver::R2007 && c.matflags == 3 {
            o.href()?;
        }
        if c.psflags == 3 {
            o.href()?;
        }
        if self.ver >= Ver::R2010 {
            for on in c.vs {
                if on {
                    o.href()?;
                }
            }
        }
        if c.color.index != 256 {
            obj.i(62, c.color.index as i64);
        }
        if let Some(rgb) = c.color.rgb {
            obj.i(420, rgb as i64);
        }
        let lw = lineweight(c.lw);
        if lw != -1 {
            obj.i(370, lw);
        }
        if c.ltscale != 1.0 {
            obj.f(48, c.ltscale);
        }
        if c.invisible {
            obj.i(60, 1);
        }
        Ok(())
    }

    /// MULTILEADER (ODA 20.4.86): the leaders and the text of its annotation
    /// context, written as the DXF CONTEXT_DATA groups the DXF reader draws.
    fn mleader(&self, o: &mut O, obj: &mut Obj, c: &EntCommon) -> R<()> {
        let ver = self.ver;
        let count = |n: i32| -> R<usize> { if (0..5000).contains(&n) { Ok(n as usize) } else { Err(Eof) } };
        let pt = |v: &mut Vec<(i32, V)>, code: i32, p: [f64; 3]| v.extend([(code, V::F(p[0])), (code + 10, V::F(p[1])), (code + 20, V::F(p[2]))]);
        let int = |n: i64| V::I(n);
        if ver >= Ver::R2010 {
            o.d.bs()?; // class version
        }
        // The common handles come first, then those met in the data.
        self.entity_handles(o, obj, c)?;
        let mut leaders: Vec<(i32, V)> = vec![];
        for _ in 0..count(o.d.bl()?)? {
            leaders.push((302, V::S("LEADER{".into())));
            let has_last = o.d.b()?;
            let has_dogleg = o.d.b()?;
            leaders.extend([(290, int(has_last as i64)), (291, int(has_dogleg as i64))]);
            if has_last {
                pt(&mut leaders, 10, o.d.bd3()?);
            }
            if has_dogleg {
                pt(&mut leaders, 11, o.d.bd3()?);
            }
            for _ in 0..count(o.d.bl()?)? {
                pt(&mut leaders, 12, o.d.bd3()?);
                pt(&mut leaders, 13, o.d.bd3()?);
            }
            leaders.push((90, int(o.d.bl()? as i64)));
            leaders.push((40, V::F(o.d.bd()?)));
            for _ in 0..count(o.d.bl()?)? {
                leaders.push((304, V::S("LEADER_LINE{".into())));
                for _ in 0..count(o.d.bl()?)? {
                    pt(&mut leaders, 10, o.d.bd3()?);
                }
                for _ in 0..count(o.d.bl()?)? {
                    pt(&mut leaders, 11, o.d.bd3()?);
                    pt(&mut leaders, 12, o.d.bd3()?);
                }
                leaders.push((91, int(o.d.bl()? as i64)));
                if ver >= Ver::R2010 {
                    leaders.push((170, int(o.d.bs()? as i64)));
                    let color = o.cmc()?;
                    leaders.push((92, int(raw_color(&color))));
                    leaders.push((340, V::H(o.href()?)));
                    leaders.push((171, int(o.d.bl()? as i64)));
                    leaders.push((40, V::F(o.d.bd()?)));
                    leaders.push((341, V::H(o.href()?)));
                    leaders.push((93, int(o.d.bl()? as i64)));
                }
                leaders.push((305, V::S("}".into())));
            }
            if ver >= Ver::R2010 {
                leaders.push((271, int(o.d.bs()? as i64)));
            }
            leaders.push((303, V::S("}".into())));
        }
        // Context data.
        obj.s(100, "AcDbMLeader".into());
        obj.i(270, 2);
        obj.s(300, "CONTEXT_DATA{".into());
        obj.f(40, o.d.bd()?);
        obj.pt(10, o.d.bd3()?);
        obj.f(41, o.d.bd()?);
        obj.f(140, o.d.bd()?);
        obj.f(145, o.d.bd()?);
        for code in 174..178 {
            obj.i(code, o.d.bs()? as i64);
        }
        let text = o.d.b()?;
        obj.i(290, text as i64);
        if text {
            let t = o.tv()?;
            obj.s(304, t);
            obj.pt(11, o.d.bd3()?);
            let h = o.href()?;
            obj.push(340, V::H(h));
            obj.pt(12, o.d.bd3()?);
            obj.pt(13, o.d.bd3()?);
            for code in [42, 43, 44, 45] {
                obj.f(code, o.d.bd()?);
            }
            obj.i(170, o.d.bs()? as i64);
            let color = o.cmc()?;
            obj.i(90, raw_color(&color));
            obj.i(171, o.d.bs()? as i64);
            obj.i(172, o.d.bs()? as i64);
            let color = o.cmc()?;
            obj.i(91, raw_color(&color));
            obj.f(141, o.d.bd()?);
            obj.i(92, o.d.bl()? as i64);
            obj.i(291, o.d.b()? as i64);
            obj.i(292, o.d.b()? as i64);
            obj.i(173, o.d.bs()? as i64);
            obj.i(293, o.d.b()? as i64);
            obj.f(142, o.d.bd()?);
            obj.f(143, o.d.bd()?);
            obj.i(294, o.d.b()? as i64);
            for _ in 0..count(o.d.bl()?)? {
                obj.f(144, o.d.bd()?);
            }
            obj.i(295, o.d.b()? as i64);
            obj.i(296, o.d.b()? as i64);
        } else {
            let block = o.d.b()?;
            obj.i(296, block as i64);
            if block {
                let h = o.href()?;
                obj.push(341, V::H(h));
                obj.pt(14, o.d.bd3()?);
                obj.pt(15, o.d.bd3()?);
                obj.pt(16, o.d.bd3()?);
                obj.f(46, o.d.bd()?);
                let color = o.cmc()?;
                obj.i(93, raw_color(&color));
                for _ in 0..16 {
                    obj.f(47, o.d.bd()?);
                }
            }
        }
        obj.pt(110, o.d.bd3()?);
        obj.pt(111, o.d.bd3()?);
        obj.pt(112, o.d.bd3()?);
        obj.i(297, o.d.b()? as i64);
        let attach = if ver >= Ver::R2010 { Some((o.d.bs()?, o.d.bs()?)) } else { None };
        obj.codes.extend(leaders);
        if let Some((top, bottom)) = attach {
            obj.i(272, top as i64);
            obj.i(273, bottom as i64);
        }
        obj.s(301, "}".into());
        // The data of the entity: multileader style, line linetype, arrowhead, text
        // style and block, in the order of the handles.
        let handles = [o.href()?, o.href()?, o.href()?, o.href()?, o.href()?];
        obj.push(340, V::H(handles[0]));
        obj.i(90, o.d.bl()? as i64);
        obj.i(170, o.d.bs()? as i64);
        let color = o.cmc()?;
        obj.i(91, raw_color(&color));
        obj.push(341, V::H(handles[1]));
        obj.i(171, o.d.bl()? as i64);
        obj.i(290, o.d.b()? as i64);
        obj.i(291, o.d.b()? as i64);
        obj.f(41, o.d.bd()?);
        obj.push(342, V::H(handles[2]));
        obj.f(42, o.d.bd()?);
        obj.i(172, o.d.bs()? as i64);
        obj.push(343, V::H(handles[3]));
        obj.i(173, o.d.bs()? as i64);
        obj.i(95, o.d.bs()? as i64);
        obj.i(174, o.d.bs()? as i64);
        obj.i(175, o.d.bs()? as i64);
        let color = o.cmc()?;
        obj.i(92, raw_color(&color));
        obj.i(292, o.d.b()? as i64);
        obj.push(344, V::H(handles[4]));
        let color = o.cmc()?;
        obj.i(93, raw_color(&color));
        obj.pt(10, o.d.bd3()?);
        obj.f(43, o.d.bd()?);
        obj.i(176, o.d.bs()? as i64);
        obj.i(293, o.d.b()? as i64);
        if ver <= Ver::R2007 {
            for _ in 0..count(o.d.bl()?)? {
                obj.i(94, o.d.b()? as i64);
                let h = o.href()?;
                obj.push(345, V::H(h));
            }
        }
        for _ in 0..count(o.d.bl()?)? {
            let h = o.href()?;
            obj.push(330, V::H(h));
            let t = o.tv()?;
            obj.i(177, o.d.bs()? as i64);
            obj.f(44, o.d.bd()?);
            obj.s(302, t);
        }
        obj.i(294, o.d.b()? as i64);
        obj.i(178, o.d.bs()? as i64);
        obj.i(179, o.d.bs()? as i64);
        obj.f(45, o.d.bd()?);
        if ver >= Ver::R2010 {
            for code in [271, 272, 273] {
                obj.i(code, o.d.bs()? as i64);
            }
        }
        if ver >= Ver::R2013 {
            obj.i(295, o.d.b()? as i64);
        }
        Ok(())
    }

    fn entity(&self, o: &mut O, obj: &mut Obj, typ: u16, c: &EntCommon) -> R<()> {
        let ver = self.ver;
        match obj.kind.as_str() {
            "TEXT" => {
                o.text_data(obj, 73)?;
                self.entity_handles(o, obj, c)?;
                let st = o.href()?;
                obj.push(7, V::Name(st));
            }
            "ATTRIB" | "ATTDEF" => {
                o.text_data(obj, 74)?;
                if ver >= Ver::R2010 {
                    o.d.rc()?;
                }
                let mut single = true;
                if ver >= Ver::R2018 {
                    single = o.d.rc()? <= 1;
                }
                if single {
                    let tag = o.tv()?;
                    o.d.bs()?;
                    let flags = o.d.rc()?;
                    if ver >= Ver::R2007 {
                        o.d.b()?;
                    }
                    obj.s(2, tag);
                    obj.i(70, flags as i64);
                    if obj.kind == "ATTDEF" {
                        if ver >= Ver::R2010 {
                            o.d.rc()?;
                        }
                        let prompt = o.tv()?;
                        obj.s(3, prompt);
                    }
                }
                self.entity_handles(o, obj, c)?;
                let st = o.href()?;
                obj.push(7, V::Name(st));
            }
            // A table starts like an insert: its anonymous "*T" block holds the
            // drawn table (lines and cell texts), so it is read as an INSERT of it.
            "INSERT" | "MINSERT" | "ACAD_TABLE" => {
                let from = o.d.pos;
                let ins = o.d.bd3()?;
                if obj.kind == "ACAD_TABLE" {
                    obj.place = Some((from, o.d.pos));
                }
                let (sx, sy, sz) = match o.d.bb()? {
                    3 => (1.0, 1.0, 1.0),
                    1 => (1.0, o.d.dd(1.0)?, o.d.dd(1.0)?),
                    2 => {
                        let x = o.d.rd()?;
                        (x, x, x)
                    }
                    _ => {
                        let x = o.d.rd()?;
                        (x, o.d.dd(x)?, o.d.dd(x)?)
                    }
                };
                let rot = o.d.bd()?;
                let ext = o.d.bd3()?;
                if ext != [0.0, 0.0, 1.0] {
                    obj.place = None; // seen from below: the point read is another
                }
                let has_attribs = o.d.b()?;
                let mut owned = 0;
                if ver >= Ver::R2004 && has_attribs {
                    owned = o.d.bl()?;
                }
                obj.pt(10, ins);
                obj.f(41, sx);
                obj.f(42, sy);
                obj.f(43, sz);
                obj.f(50, rot.to_degrees());
                if obj.kind == "MINSERT" {
                    obj.i(70, o.d.bs()? as i64);
                    obj.i(71, o.d.bs()? as i64);
                    obj.f(44, o.d.bd()?);
                    obj.f(45, o.d.bd()?);
                }
                obj.extrusion(ext);
                obj.kind = "INSERT".into();
                self.entity_handles(o, obj, c)?;
                let block = o.href()?;
                obj.push(2, V::Name(block));
                if has_attribs {
                    if ver >= Ver::R2004 {
                        for _ in 0..owned.max(0) {
                            obj.owned.push(o.href()?);
                        }
                    } else {
                        // First and last attribute: the attributes are found by their owner.
                        o.href()?;
                        o.href()?;
                    }
                    obj.i(66, 1);
                }
            }
            "VERTEX_2D" => {
                let flags = o.d.rc()?;
                let p = o.d.bd3()?;
                let mut sw = o.d.bd()?;
                let ew = if sw < 0.0 {
                    sw = -sw;
                    sw
                } else {
                    o.d.bd()?
                };
                let bulge = o.d.bd()?;
                obj.kind = "VERTEX".into();
                obj.pt(10, p);
                obj.f(40, sw);
                obj.f(41, ew);
                obj.f(42, bulge);
                obj.i(70, flags as i64);
                self.entity_handles(o, obj, c)?;
            }
            "VERTEX_3D" => {
                let flags = o.d.rc()?;
                let p = o.d.bd3()?;
                obj.kind = "VERTEX".into();
                obj.pt(10, p);
                obj.i(70, (flags | 32) as i64);
                self.entity_handles(o, obj, c)?;
            }
            "POLYLINE_2D" | "POLYLINE_3D" => {
                let mut owned = 0;
                if obj.kind == "POLYLINE_2D" {
                    let flags = o.d.bs()?;
                    let _curve = o.d.bs()?;
                    let sw = o.d.bd()?;
                    let ew = o.d.bd()?;
                    let _th = o.d.bt()?;
                    let elev = o.d.bd()?;
                    let ext = o.d.be()?;
                    obj.i(70, flags as i64);
                    obj.f(40, sw);
                    obj.f(41, ew);
                    obj.pt(10, [0.0, 0.0, elev]);
                    obj.extrusion(ext);
                } else {
                    let _f1 = o.d.rc()?;
                    let f2 = o.d.rc()?;
                    obj.i(70, 8 | (f2 & 1) as i64);
                }
                if ver >= Ver::R2004 {
                    owned = o.d.bl()?;
                }
                obj.kind = "POLYLINE".into();
                obj.i(66, 1);
                self.entity_handles(o, obj, c)?;
                if ver >= Ver::R2004 {
                    for _ in 0..owned.max(0) {
                        obj.owned.push(o.href()?);
                    }
                }
            }
            "ARC" | "CIRCLE" => {
                let center = o.d.bd3()?;
                let r = o.d.bd()?;
                let _th = o.d.bt()?;
                let ext = o.d.be()?;
                obj.pt(10, center);
                obj.f(40, r);
                if obj.kind == "ARC" {
                    obj.f(50, o.d.bd()?.to_degrees());
                    obj.f(51, o.d.bd()?.to_degrees());
                }
                obj.extrusion(ext);
                self.entity_handles(o, obj, c)?;
            }
            "LINE" => {
                let zz = o.d.b()?;
                let x0 = o.d.rd()?;
                let x1 = o.d.dd(x0)?;
                let y0 = o.d.rd()?;
                let y1 = o.d.dd(y0)?;
                let (z0, z1) = if zz {
                    (0.0, 0.0)
                } else {
                    let z0 = o.d.rd()?;
                    (z0, o.d.dd(z0)?)
                };
                let _th = o.d.bt()?;
                let ext = o.d.be()?;
                obj.pt(10, [x0, y0, z0]);
                obj.pt(11, [x1, y1, z1]);
                obj.extrusion(ext);
                self.entity_handles(o, obj, c)?;
            }
            "POINT" => {
                let p = o.d.bd3()?;
                obj.pt(10, p);
                self.entity_handles(o, obj, c)?;
            }
            "3DFACE" => {
                let _no_flags = o.d.b()?;
                let zz = o.d.b()?;
                let x = o.d.rd()?;
                let y = o.d.rd()?;
                let z = if zz { 0.0 } else { o.d.rd()? };
                let mut p = [x, y, z];
                obj.pt(10, p);
                for code in [11, 12, 13] {
                    p = [o.d.dd(p[0])?, o.d.dd(p[1])?, o.d.dd(p[2])?];
                    obj.pt(code, p);
                }
                self.entity_handles(o, obj, c)?;
            }
            "SOLID" | "TRACE" => {
                let _th = o.d.bt()?;
                let elev = o.d.bd()?;
                for code in [10, 11, 12, 13] {
                    let p = o.d.rd2()?;
                    obj.pt(code, [p[0], p[1], elev]);
                }
                let ext = o.d.be()?;
                obj.extrusion(ext);
                self.entity_handles(o, obj, c)?;
            }
            "VIEWPORT" => {
                let center = o.d.bd3()?;
                let w = o.d.bd()?;
                let h = o.d.bd()?;
                let _target = o.d.bd3()?;
                let _dir = o.d.bd3()?;
                let _twist = o.d.bd()?;
                let vh = o.d.bd()?;
                for _ in 0..4 {
                    o.d.bd()?;
                }
                let vc = o.d.rd2()?;
                for _ in 0..3 {
                    o.d.rd2()?; // snap base, snap and grid spacing
                }
                o.d.bs()?; // circle zoom
                if ver >= Ver::R2007 {
                    o.d.bs()?; // major grid lines
                }
                let frozen = o.d.bl()?;
                let status = o.d.bl()?;
                obj.pt(10, center);
                obj.f(40, w);
                obj.f(41, h);
                obj.pt2(12, vc);
                obj.f(45, vh);
                obj.i(90, status as i64);
                self.entity_handles(o, obj, c)?;
                // Layers frozen in the viewport, then the clipping boundary.
                for _ in 0..frozen.clamp(0, 1 << 16) {
                    let layer = o.href()?;
                    obj.push(331, V::H(layer));
                }
                let clip = o.href()?;
                if clip != 0 {
                    obj.push(340, V::H(clip));
                }
            }
            "ELLIPSE" => {
                obj.pt(10, o.d.bd3()?);
                obj.pt(11, o.d.bd3()?);
                let ext = o.d.bd3()?;
                obj.f(40, o.d.bd()?);
                obj.f(41, o.d.bd()?);
                obj.f(42, o.d.bd()?);
                obj.extrusion(ext);
                self.entity_handles(o, obj, c)?;
            }
            "SPLINE" => {
                let mut scenario = o.d.bl()?;
                let mut flags = 0;
                if ver >= Ver::R2013 {
                    // The method tells which of the two it is: the scenario may not.
                    let method = o.d.bl()?;
                    let parameter = o.d.bl()?;
                    scenario = if method & 1 != 0 && parameter != 15 { 2 } else { 1 };
                    if scenario == 2 {
                        flags = (method >> 2 & 1) as i64 | [32, 64, 128].get(parameter.max(0) as usize).copied().unwrap_or(0);
                    }
                }
                let degree = o.d.bl()?;
                let (mut nk, mut nc, mut nf, mut weighted) = (0, 0, 0, false);
                if scenario == 2 {
                    o.d.bd()?;
                    for code in [12, 13] {
                        let t = o.d.bd3()?;
                        if t != [0.0; 3] {
                            obj.pt(code, t);
                        }
                    }
                    nf = o.d.bl()?;
                } else {
                    let rational = o.d.b()?;
                    let closed = o.d.b()?;
                    let periodic = o.d.b()?;
                    o.d.bd()?;
                    o.d.bd()?;
                    nk = o.d.bl()?;
                    nc = o.d.bl()?;
                    weighted = o.d.b()?;
                    flags = closed as i64 | (periodic as i64) << 1 | (rational as i64) << 2;
                }
                obj.i(70, flags);
                obj.i(71, degree as i64);
                for _ in 0..nk.clamp(0, 1 << 20) {
                    obj.f(40, o.d.bd()?);
                }
                for _ in 0..nc.clamp(0, 1 << 20) {
                    obj.pt(10, o.d.bd3()?);
                    if weighted {
                        obj.f(41, o.d.bd()?);
                    }
                }
                for _ in 0..nf.clamp(0, 1 << 20) {
                    obj.pt(11, o.d.bd3()?);
                }
                self.entity_handles(o, obj, c)?;
            }
            "RAY" | "XLINE" => {
                obj.pt(10, o.d.bd3()?);
                obj.pt(11, o.d.bd3()?);
                self.entity_handles(o, obj, c)?;
            }
            "MTEXT" => {
                let ins = o.d.bd3()?;
                let ext = o.d.bd3()?;
                let xdir = o.d.bd3()?;
                let w = o.d.bd()?;
                if ver >= Ver::R2007 {
                    o.d.bd()?;
                }
                let th = o.d.bd()?;
                let att = o.d.bs()?;
                let dir = o.d.bs()?;
                o.d.bd()?;
                o.d.bd()?;
                let text = o.tv()?;
                let ls_style = o.d.bs()?;
                let ls = o.d.bd()?;
                o.d.b()?;
                let mut background = None;
                if ver >= Ver::R2004 {
                    let fill = o.d.bl()?;
                    if fill & 1 != 0 || (ver >= Ver::R2018 && fill & 16 != 0) {
                        let scale = o.d.bd()?;
                        let color = o.cmc()?;
                        o.d.bl()?; // transparency
                        background = Some((fill, scale, color));
                    }
                }
                obj.pt(10, ins);
                obj.f(40, th);
                obj.f(41, w);
                obj.i(71, att as i64);
                obj.f(44, ls);
                obj.i(72, dir as i64);
                obj.i(73, ls_style as i64);
                if let Some((fill, scale, color)) = background {
                    obj.i(90, fill as i64);
                    obj.f(45, scale);
                    obj.i(63, color.index as i64);
                    if let Some(rgb) = color.rgb {
                        obj.i(421, rgb as i64);
                    }
                }
                obj.pt(11, xdir);
                obj.extrusion(ext);
                // Long texts are split in 250-character chunks (codes 3, then 1).
                let chars: Vec<char> = text.chars().collect();
                let mut chunks: Vec<String> =
                    chars.chunks(250).map(|c| c.iter().collect()).collect();
                let last = chunks.pop().unwrap_or_default();
                for ch in chunks {
                    obj.s(3, ch);
                }
                obj.s(1, last);
                self.entity_handles(o, obj, c)?;
                let st = o.href()?;
                obj.push(7, V::Name(st));
            }
            "MULTILEADER" => self.mleader(o, obj, c)?,
            "LEADER" => {
                o.d.b()?;
                let _annot = o.d.bs()?;
                let path = o.d.bs()?;
                let n = o.d.bl()?;
                let mut pts = vec![];
                for _ in 0..n.clamp(0, 1 << 16) {
                    pts.push(o.d.bd3()?);
                }
                o.d.bd3()?;
                let ext = o.d.bd3()?;
                o.d.bd3()?;
                o.d.bd3()?;
                o.d.bd3()?;
                // The size of the text box is not in the newer files.
                if ver < Ver::R2010 {
                    o.d.bd()?;
                    o.d.bd()?;
                }
                let hook = o.d.b()?;
                let arrow = o.d.b()?;
                obj.i(71, arrow as i64);
                obj.i(72, path as i64);
                obj.i(75, hook as i64);
                obj.i(76, pts.len() as i64);
                for p in pts {
                    obj.pt(10, p);
                }
                obj.extrusion(ext);
                self.entity_handles(o, obj, c)?;
                let annot = o.href()?;
                if annot != 0 {
                    obj.push(340, V::H(annot));
                }
                let style = o.href()?;
                if style != 0 {
                    obj.push(3, V::Name(style));
                }
            }
            "LWPOLYLINE" => {
                let flag = o.d.bs()?;
                let cw = if flag & 4 != 0 { o.d.bd()? } else { 0.0 };
                let elev = if flag & 8 != 0 { o.d.bd()? } else { 0.0 };
                if flag & 2 != 0 {
                    o.d.bd()?;
                }
                let ext = if flag & 1 != 0 {
                    o.d.bd3()?
                } else {
                    [0.0, 0.0, 1.0]
                };
                let np = o.d.bl()?.clamp(0, 1 << 22) as usize;
                let nb = if flag & 16 != 0 {
                    o.d.bl()?.clamp(0, 1 << 22) as usize
                } else {
                    0
                };
                let nid = if ver >= Ver::R2010 && flag & 1024 != 0 {
                    o.d.bl()?.clamp(0, 1 << 22) as usize
                } else {
                    0
                };
                let nw = if flag & 32 != 0 {
                    o.d.bl()?.clamp(0, 1 << 22) as usize
                } else {
                    0
                };
                let mut pts = Vec::with_capacity(np);
                if np > 0 {
                    let mut p = o.d.rd2()?;
                    pts.push(p);
                    for _ in 1..np {
                        p = [o.d.dd(p[0])?, o.d.dd(p[1])?];
                        pts.push(p);
                    }
                }
                let mut bulges = vec![0.0; np];
                for k in 0..nb {
                    let b = o.d.bd()?;
                    if let Some(x) = bulges.get_mut(k) {
                        *x = b;
                    }
                }
                for _ in 0..nid {
                    o.d.bl()?;
                }
                let mut widths = vec![(cw, cw); np];
                for k in 0..nw {
                    let w = (o.d.bd()?, o.d.bd()?);
                    if let Some(x) = widths.get_mut(k) {
                        *x = w;
                    }
                }
                obj.i(90, np as i64);
                obj.i(70, if flag & 512 != 0 { 1 } else { 0 } | if flag & 256 != 0 { 128 } else { 0 });
                if cw != 0.0 {
                    obj.f(43, cw);
                }
                obj.f(38, elev);
                obj.vertices = (0..np)
                    .map(|k| draftwork_core::entity::PolyVertex {
                        pos: draftwork_core::geom::Point2::new(pts[k][0], pts[k][1]),
                        bulge: bulges[k],
                        start_width: widths[k].0,
                        end_width: widths[k].1,
                    })
                    .collect();
                obj.extrusion(ext);
                self.entity_handles(o, obj, c)?;
            }
            "HATCH" => self.hatch(o, obj, c)?,
            "DIMENSION" => self.dimension(o, obj, typ, c)?,
            "IMAGE" | "WIPEOUT" => self.image(o, obj, c)?,
            "MLINE" => self.mline(o, obj, c)?,
            "TOLERANCE" => {
                let ins = o.d.bd3()?;
                let xdir = o.d.bd3()?;
                o.d.bd3()?; // extrusion
                let text = o.tv()?;
                self.entity_handles(o, obj, c)?;
                let style = o.href()?;
                obj.pt(10, ins);
                obj.pt(11, xdir);
                // DXF caret notation: line breaks as "^J", a caret as "^ ".
                obj.s(1, text.replace('^', "^ ").replace("\r\n", "^J").replace(['\n', '\r'], "^J"));
                obj.push(3, V::Name(style));
            }
            // Arc length dimensions: the common dimension data, then their own.
            "ARC_DIMENSION" => self.dimension(o, obj, 0, c)?,
            // Jogged radius dimensions: the common dimension data, then their own.
            "LARGE_RADIAL_DIMENSION" => self.dimension(o, obj, 1, c)?,
            _ => {}
        }
        Ok(())
    }

    /// MLINE: scale, justification, base point, then for every vertex its position,
    /// direction, miter and the parameters of every line of the style.
    fn mline(&self, o: &mut O, obj: &mut Obj, c: &EntCommon) -> R<()> {
        obj.f(40, o.d.bd()?);
        obj.i(70, o.d.rc()? as i64);
        let base = o.d.bd3()?;
        let ext = o.d.bd3()?;
        let flags = o.d.bs()?;
        let lines = o.d.rc()? as i64;
        let verts = o.d.bs()?;
        if verts < 0 {
            return Err(Eof);
        }
        obj.i(71, flags as i64);
        obj.i(72, verts as i64);
        obj.i(73, lines);
        obj.pt(10, base);
        obj.extrusion(ext);
        let count = |n: i16| if (0..10_000).contains(&n) { Ok(n as usize) } else { Err(Eof) };
        for _ in 0..verts {
            obj.pt(11, o.d.bd3()?);
            obj.pt(12, o.d.bd3()?);
            obj.pt(13, o.d.bd3()?);
            for _ in 0..lines {
                let n = count(o.d.bs()?)?;
                obj.i(74, n as i64);
                for _ in 0..n {
                    obj.f(41, o.d.bd()?);
                }
                let n = count(o.d.bs()?)?;
                obj.i(75, n as i64);
                for _ in 0..n {
                    obj.f(42, o.d.bd()?);
                }
            }
        }
        self.entity_handles(o, obj, c)?;
        let style = o.href()?;
        obj.push(340, V::H(style));
        Ok(())
    }

    /// A point reference of a DIMASSOC, with the one nested in it; false when the rest of
    /// the object cannot be read.
    /// A value of a field (AcValue): its type and data, and since AutoCAD 2007 its
    /// flags, unit type, format and text.
    fn acvalue(&self, o: &mut O, obj: &mut Obj) -> R<()> {
        let new = self.ver >= Ver::R2007;
        let flags = if new { o.d.bl()? } else { 0 };
        if new {
            obj.i(93, flags as i64);
        }
        let typ = o.d.bl()?;
        obj.i(90, typ as i64);
        if !(new && flags & 1 != 0) {
            match typ {
                0 | 1 => {
                    let v = o.d.bl()?;
                    obj.i(91, v as i64);
                }
                2 => {
                    let v = o.d.bd()?;
                    obj.f(140, v);
                }
                // Since 2007 the text is in the data, as UTF-16 bytes with their size.
                4 if new => {
                    let n = o.d.bl()?.clamp(0, 1 << 20) as usize;
                    let mut units = Vec::with_capacity(n / 2);
                    for _ in 0..n / 2 {
                        let lo = o.d.rc()? as u16;
                        units.push(lo | (o.d.rc()? as u16) << 8);
                    }
                    if n % 2 == 1 {
                        o.d.rc()?;
                    }
                    let v = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
                    obj.s(1, v);
                }
                4 => {
                    let v = o.tv()?;
                    obj.s(1, v);
                }
                8 => {
                    let n = o.d.bl()?;
                    obj.i(92, n as i64);
                    let mut hex = String::new();
                    for _ in 0..n.clamp(0, 4096) {
                        hex.push_str(&format!("{:02X}", o.d.rc()?));
                    }
                    obj.s(310, hex);
                }
                16 | 32 => {
                    let n = o.d.bl()?;
                    obj.i(92, n as i64);
                    let x = o.d.rd()?;
                    let y = o.d.rd()?;
                    obj.f(11, x);
                    obj.f(21, y);
                    if typ == 32 {
                        let z = o.d.rd()?;
                        obj.f(31, z);
                    }
                }
                64 => {
                    let h = o.href()?;
                    obj.push(330, V::H(h));
                }
                _ => {}
            }
        }
        if new {
            let unit = o.d.bl()?;
            obj.i(94, unit as i64);
            let f = o.tv()?;
            obj.s(300, f);
            let v = o.tv()?;
            obj.s(302, v);
        }
        obj.s(304, "ACVALUE_END".into());
        Ok(())
    }

    fn point_ref(&self, o: &mut O, obj: &mut Obj) -> R<bool> {
        let class = o.tv()?;
        // Other kinds of reference have data of their own: what was read stays.
        if class != "AcDbOsnapPointRef" {
            return Ok(false);
        }
        let snap = o.d.rc()?;
        // A point that follows nothing has another layout.
        if !(1..=13).contains(&snap) {
            return Ok(false);
        }
        obj.s(1, class);
        obj.i(72, snap as i64);
        // The object, inside its inserts (then named by paths).
        let count = o.d.bl()?;
        if !(0..1000).contains(&count) {
            return Ok(false);
        }
        for _ in 0..count {
            let id = o.href()?;
            obj.push(331, V::H(id));
        }
        o.d.bs()?; // subentity type
        obj.i(91, o.d.bl()? as i64);
        if o.d.bs()? != 0 {
            return Ok(false);
        }
        obj.f(40, o.d.bd()?);
        o.d.bd3()?;
        // The second object of an intersection.
        if snap == 6 || snap == 11 {
            let count = o.d.bl()?;
            if !(0..1000).contains(&count) {
                return Ok(false);
            }
            for _ in 0..count {
                let id = o.href()?;
                obj.push(332, V::H(id));
            }
            o.d.bs()?;
            o.d.bl()?;
            if o.d.bs()? != 0 {
                return Ok(false);
            }
        }
        let nested = o.d.b()?;
        obj.i(75, nested as i64);
        if nested { self.point_ref(o, obj) } else { Ok(true) }
    }

    /// IMAGE and WIPEOUT (a wipeout is an image without a file): placement in pixel
    /// vectors, display values and the clipping boundary in pixel coordinates.
    fn image(&self, o: &mut O, obj: &mut Obj, c: &EntCommon) -> R<()> {
        obj.i(90, o.d.bl()? as i64);
        obj.pt(10, o.d.bd3()?);
        obj.pt(11, o.d.bd3()?);
        obj.pt(12, o.d.bd3()?);
        obj.pt2(13, o.d.rd2()?);
        let display = o.d.bs()?;
        let clipping = o.d.b()?;
        let values = [o.d.rc()?, o.d.rc()?, o.d.rc()?];
        if self.ver >= Ver::R2010 {
            o.d.b()?; // clip mode (inside / outside)
        }
        let typ = o.d.bs()?;
        let n = if typ == 1 { 2 } else { o.d.bl()? };
        if !(0..100_000).contains(&n) {
            return Err(Eof);
        }
        let mut pts = Vec::with_capacity(n as usize);
        for _ in 0..n {
            pts.push(o.d.rd2()?);
        }
        self.entity_handles(o, obj, c)?;
        let def = o.href()?;
        o.href()?; // image definition reactor
        obj.push(340, V::H(def));
        obj.i(70, display as i64);
        obj.i(280, clipping as i64);
        for (code, v) in [281, 282, 283].into_iter().zip(values) {
            obj.i(code, v as i64);
        }
        obj.i(71, typ as i64);
        obj.i(91, pts.len() as i64);
        for p in pts {
            obj.pt2(14, p);
        }
        Ok(())
    }

    fn dimension(&self, o: &mut O, obj: &mut Obj, typ: u16, c: &EntCommon) -> R<()> {
        let ver = self.ver;
        if ver >= Ver::R2010 {
            o.d.rc()?;
        }
        let ext = o.d.bd3()?;
        let mid = o.d.rd2()?;
        let elev = o.d.bd()?;
        let flags1 = o.d.rc()?;
        let text = o.tv()?;
        let text_rot = o.d.bd()?;
        let _hdir = o.d.bd()?;
        o.d.bd3()?;
        o.d.bd()?;
        let mut measurement = 0.0;
        if ver >= Ver::R2000 {
            o.d.bs()?;
            o.d.bs()?;
            o.d.bd()?;
            measurement = o.d.bd()?;
        }
        if ver >= Ver::R2007 {
            o.d.b()?;
            o.d.b()?;
            o.d.b()?;
        }
        let _p12 = o.d.rd2()?;
        let mut arc = None;
        let mut dxf_type: i64 = match typ {
            0 => 5,
            1 => 9,
            20 => 6,
            21 => 0,
            22 => 1,
            23 => 5,
            24 => 2,
            25 => 4,
            _ => 3,
        };
        obj.pt(11, [mid[0], mid[1], elev]);
        obj.s(1, text);
        obj.f(42, measurement);
        if flags1 & 1 == 0 {
            dxf_type |= 128;
        }
        if text_rot != 0.0 {
            obj.f(53, text_rot.to_degrees());
        }
        match typ {
            20 => {
                obj.pt(10, o.d.bd3()?);
                obj.pt(13, o.d.bd3()?);
                obj.pt(14, o.d.bd3()?);
                if o.d.rc()? & 1 != 0 {
                    dxf_type |= 64;
                }
            }
            21 | 22 => {
                obj.pt(13, o.d.bd3()?);
                obj.pt(14, o.d.bd3()?);
                obj.pt(10, o.d.bd3()?);
                obj.f(52, o.d.bd()?.to_degrees());
                if typ == 21 {
                    obj.f(50, o.d.bd()?.to_degrees());
                }
            }
            23 => {
                obj.pt(10, o.d.bd3()?);
                obj.pt(13, o.d.bd3()?);
                obj.pt(14, o.d.bd3()?);
                obj.pt(15, o.d.bd3()?);
            }
            24 => {
                let p16 = o.d.rd2()?;
                obj.pt(16, [p16[0], p16[1], elev]);
                obj.pt(13, o.d.bd3()?);
                obj.pt(14, o.d.bd3()?);
                obj.pt(15, o.d.bd3()?);
                obj.pt(10, o.d.bd3()?);
            }
            25 => {
                obj.pt(10, o.d.bd3()?);
                obj.pt(15, o.d.bd3()?);
                obj.f(40, o.d.bd()?);
            }
            // Arc length (ARC_DIMENSION): arc location, ends, center, partial flag,
            // measured angles, leader flag and two more points.
            0 => {
                obj.pt(10, o.d.bd3()?);
                let mut a = Obj::default();
                a.s(100, "AcDbArcDimension".into());
                a.pt(13, o.d.bd3()?);
                a.pt(14, o.d.bd3()?);
                a.pt(15, o.d.bd3()?);
                a.i(70, o.d.b()? as i64);
                a.f(40, o.d.bd()?);
                a.f(41, o.d.bd()?);
                a.i(71, o.d.b()? as i64);
                a.pt(16, o.d.bd3()?);
                a.pt(17, o.d.bd3()?);
                arc = Some(a);
            }
            // Jogged radius (LARGE_RADIAL_DIMENSION): center, chord point, leader
            // length, overridden center, jog point.
            1 => {
                obj.pt(10, o.d.bd3()?);
                let mut a = Obj::default();
                a.s(100, "AcDbRadialDimensionLarge".into());
                let chord = o.d.bd3()?;
                let len = o.d.bd()?;
                a.pt(13, o.d.bd3()?);
                a.pt(14, o.d.bd3()?);
                a.pt(15, chord);
                a.pt(16, [0.0; 3]);
                a.f(40, len);
                arc = Some(a);
            }
            _ => {
                obj.pt(15, o.d.bd3()?);
                obj.pt(10, o.d.bd3()?);
                obj.f(40, o.d.bd()?);
            }
        }
        if flags1 & 1 == 0 {
            dxf_type |= 128;
        }
        if flags1 & 2 != 0 {
            dxf_type |= 32;
        }
        obj.i(70, dxf_type);
        obj.extrusion(ext);
        // After the common data: their codes are used again.
        if let Some(a) = arc {
            obj.codes.extend(a.codes);
        }
        self.entity_handles(o, obj, c)?;
        let style = o.href()?;
        let block = o.href()?;
        obj.push(3, V::Name(style));
        obj.push(2, V::Name(block));
        Ok(())
    }

    fn hatch(&self, o: &mut O, obj: &mut Obj, c: &EntCommon) -> R<()> {
        let ver = self.ver;
        // The gradient: put after everything else, as DXF has it.
        let mut gradient: Vec<(i32, V)> = vec![];
        if ver >= Ver::R2004 {
            let on = o.d.bl()?;
            let reserved = o.d.bl()?;
            let angle = o.d.bd()?;
            let shift = o.d.bd()?;
            let one = o.d.bl()?;
            let tint = o.d.bd()?;
            let n = o.d.bl()?;
            gradient.extend([(450, V::I(on as i64)), (451, V::I(reserved as i64)), (452, V::I(one as i64)), (453, V::I(n.clamp(0, 1 << 16) as i64))]);
            for _ in 0..n.clamp(0, 1 << 16) {
                let value = o.d.bd()?;
                o.d.bs()?;
                let rgb = o.d.bl()?;
                o.d.rc()?;
                gradient.extend([(463, V::F(value)), (63, V::I(5)), (421, V::I((rgb & 0xFF_FFFF) as i64))]);
            }
            let name = o.tv()?;
            gradient.extend([(460, V::F(angle)), (461, V::F(shift)), (462, V::F(tint)), (470, V::S(name))]);
        }
        let _z = o.d.bd()?;
        let ext = o.d.bd3()?;
        let name = o.tv()?;
        let solid = o.d.b()?;
        let _assoc = o.d.b()?;
        let npaths = o.d.bl()?.clamp(0, 1 << 16);
        obj.s(2, name);
        obj.i(70, solid as i64);
        obj.i(91, npaths as i64);
        let mut pixel = false;
        let mut nbound = 0i64;
        for _ in 0..npaths {
            let flag = o.d.bl()?;
            obj.i(92, flag as i64);
            if flag & 4 != 0 {
                pixel = true;
            }
            if flag & 2 == 0 {
                let nseg = o.d.bl()?.clamp(0, 1 << 20);
                obj.i(93, nseg as i64);
                for _ in 0..nseg {
                    let t = o.d.rc()?;
                    obj.i(72, t as i64);
                    match t {
                        1 => {
                            obj.pt2(10, o.d.rd2()?);
                            obj.pt2(11, o.d.rd2()?);
                        }
                        2 => {
                            obj.pt2(10, o.d.rd2()?);
                            obj.f(40, o.d.bd()?);
                            obj.f(50, o.d.bd()?.to_degrees());
                            obj.f(51, o.d.bd()?.to_degrees());
                            obj.i(73, o.d.b()? as i64);
                        }
                        3 => {
                            obj.pt2(10, o.d.rd2()?);
                            obj.pt2(11, o.d.rd2()?);
                            obj.f(40, o.d.bd()?);
                            obj.f(50, o.d.bd()?.to_degrees());
                            obj.f(51, o.d.bd()?.to_degrees());
                            obj.i(73, o.d.b()? as i64);
                        }
                        4 => {
                            let degree = o.d.bl()?;
                            let rational = o.d.b()?;
                            let periodic = o.d.b()?;
                            let nk = o.d.bl()?.clamp(0, 1 << 20);
                            let nc = o.d.bl()?.clamp(0, 1 << 20);
                            obj.i(94, degree as i64);
                            obj.i(73, rational as i64);
                            obj.i(74, periodic as i64);
                            obj.i(95, nk as i64);
                            obj.i(96, nc as i64);
                            for _ in 0..nk {
                                obj.f(40, o.d.bd()?);
                            }
                            for _ in 0..nc {
                                obj.pt2(10, o.d.rd2()?);
                                if rational {
                                    obj.f(42, o.d.bd()?);
                                }
                            }
                            if ver >= Ver::R2010 {
                                let nf = o.d.bl()?.clamp(0, 1 << 20);
                                obj.i(97, nf as i64);
                                if nf > 0 {
                                    for _ in 0..nf {
                                        obj.pt2(11, o.d.rd2()?);
                                    }
                                    obj.pt2(12, o.d.rd2()?);
                                    obj.pt2(13, o.d.rd2()?);
                                }
                            }
                        }
                        _ => return Err(Eof),
                    }
                }
            } else {
                let bulges = o.d.b()?;
                let closed = o.d.b()?;
                let n = o.d.bl()?.clamp(0, 1 << 20);
                obj.i(72, bulges as i64);
                obj.i(73, closed as i64);
                obj.i(93, n as i64);
                for _ in 0..n {
                    obj.pt2(10, o.d.rd2()?);
                    if bulges {
                        obj.f(42, o.d.bd()?);
                    }
                }
            }
            let nb = o.d.bl()?;
            nbound += nb.max(0) as i64;
            obj.i(97, 0);
        }
        let _ = nbound;
        obj.i(75, o.d.bs()? as i64);
        obj.i(76, o.d.bs()? as i64);
        if !solid {
            obj.f(52, o.d.bd()?.to_degrees());
            obj.f(41, o.d.bd()?);
            obj.i(77, o.d.b()? as i64);
            let nl = o.d.bs()?.max(0);
            obj.i(78, nl as i64);
            for _ in 0..nl {
                obj.f(53, o.d.bd()?.to_degrees());
                // Not a point (43, 53): the base of a line family is 43, 44.
                let base = o.d.bd2()?;
                obj.f(43, base[0]);
                obj.f(44, base[1]);
                let off = o.d.bd2()?;
                obj.f(45, off[0]);
                obj.f(46, off[1]);
                let nd = o.d.bs()?.max(0);
                obj.i(79, nd as i64);
                for _ in 0..nd {
                    obj.f(49, o.d.bd()?);
                }
            }
        }
        if pixel {
            o.d.bd()?;
        }
        obj.extrusion(ext);
        if gradient.first().is_some_and(|g| matches!(g.1, V::I(1))) {
            for (code, v) in gradient {
                obj.push(code, v);
            }
        }
        self.entity_handles(o, obj, c)?;
        Ok(())
    }

    /// Table records and other non-entity objects.
    fn object(&self, o: &mut O, obj: &mut Obj) -> R<()> {
        let ver = self.ver;
        match obj.kind.as_str() {
            "BLOCK_HEADER" | "LAYER" | "STYLE" | "LTYPE" | "DIMSTYLE" | "APPID" => {
                obj.name = o.tv()?;
                // R2007+ keeps only the "xref resolved" short of the table flags.
                if ver >= Ver::R2007 {
                    o.d.bs()?;
                } else {
                    o.d.b()?;
                    o.d.bs()?;
                    o.d.b()?;
                }
                o.href()?; // external reference block
            }
            _ => {}
        }
        match obj.kind.as_str() {
            "BLOCK_CONTROL" => {
                let n = o.d.bl()?;
                // Handle stream: entries, then *Model_Space and *Paper_Space.
                for _ in 0..n.clamp(0, 1 << 20) {
                    o.href()?;
                }
                o.href()?;
                obj.link = o.href()?;
            }
            "BLOCK_HEADER" => {
                let anonymous = o.d.b()?;
                let hasatts = o.d.b()?;
                let isxref = o.d.b()?;
                let overlaid = o.d.b()?;
                // The "loaded" bit of the specification is set for unloaded references.
                let unloaded = o.d.b()?;
                let mut owned = 0;
                if ver >= Ver::R2004 && !isxref && !overlaid {
                    owned = o.d.bl()?;
                }
                let base = o.d.bd3()?;
                obj.i(
                    70,
                    anonymous as i64
                        | (hasatts as i64) << 1
                        | (isxref as i64) << 2
                        | (overlaid as i64) << 3,
                );
                if isxref && unloaded {
                    obj.i(71, 1);
                }
                obj.pt(10, base);
                let path = o.tv()?;
                if !path.is_empty() {
                    obj.s(1, path);
                }
                let mut inserts = 0;
                while o.d.rc()? != 0 {
                    inserts += 1;
                }
                let _desc = o.tv()?;
                let preview = o.d.bl()?;
                let _ = preview;
                o.href()?; // BLOCK entity
                for _ in 0..owned.max(0) {
                    obj.owned.push(o.href()?);
                }
                o.href()?; // ENDBLK
                for _ in 0..inserts {
                    o.href()?;
                }
                obj.link = o.href().unwrap_or(0);
            }
            "LAYER" => {
                let flags = o.d.bs()? as u16;
                let color = o.cmc()?;
                let on = flags & 2 == 0;
                let mut aci = if color.index == 0 || color.index > 255 {
                    7
                } else {
                    color.index as i64
                };
                if !on {
                    aci = -aci;
                }
                obj.i(70, ((flags & 1) | (flags & 8) >> 1) as i64);
                obj.i(62, aci);
                if let Some(rgb) = color.rgb {
                    obj.i(420, rgb as i64);
                }
                obj.i(370, lineweight(((flags & 0x3E0) >> 5) as u8));
                obj.i(290, (flags & 16 != 0) as i64);
                o.href()?; // plot style
                if ver >= Ver::R2007 {
                    o.href()?; // material
                }
                let lt = o.href()?;
                obj.push(6, V::Name(lt));
            }
            "STYLE" => {
                let _vertical = o.d.b()?;
                let shape = o.d.b()?;
                let h = o.d.bd()?;
                let w = o.d.bd()?;
                let obl = o.d.bd()?;
                o.d.rc()?;
                o.d.bd()?;
                let font = o.tv()?;
                let big = o.tv()?;
                if shape {
                    obj.name.clear();
                }
                obj.f(40, h);
                obj.f(41, w);
                obj.f(50, obl.to_degrees());
                obj.s(3, font);
                obj.s(4, big);
            }
            "DIMSTYLE" => {
                let post = o.tv()?;
                let apost = o.tv()?;
                if !post.is_empty() {
                    obj.s(3, post);
                }
                if !apost.is_empty() {
                    obj.s(4, apost);
                }
                let bd = |o: &mut O, obj: &mut Obj, code: i32| -> R<()> {
                    let v = o.d.bd()?;
                    obj.f(code, v);
                    Ok(())
                };
                for code in [40, 41, 42, 43, 44, 45, 46, 47, 48] {
                    bd(o, obj, code)?; // DIMSCALE ... DIMTM
                }
                if ver >= Ver::R2007 {
                    o.d.bd()?; // DIMFXL
                    let jog = o.d.bd()?;
                    obj.f(50, jog.to_degrees()); // DIMJOGANG
                    o.d.bs()?; // DIMTFILL
                    o.cmc()?; // DIMTFILLCLR
                }
                for code in [71, 72, 73, 74, 75, 76] {
                    let v = o.d.b()?;
                    obj.i(code, v as i64); // DIMTOL ... DIMSE2
                }
                for code in [77, 78, 79] {
                    let v = o.d.bs()?;
                    obj.i(code, v as i64); // DIMTAD, DIMZIN, DIMAZIN
                }
                if ver >= Ver::R2007 {
                    let sym = o.d.bs()?;
                    obj.i(90, sym as i64); // DIMARCSYM
                }
                for code in [140, 141, 142, 143, 144, 145, 146, 147, 148] {
                    bd(o, obj, code)?; // DIMTXT ... DIMALTRND
                }
                let alt = o.d.b()?;
                obj.i(170, alt as i64);
                let altd = o.d.bs()?;
                obj.i(171, altd as i64);
                for code in [172, 173, 174, 175] {
                    let v = o.d.b()?;
                    obj.i(code, v as i64); // DIMTOFL, DIMSAH, DIMTIX, DIMSOXD
                }
                for code in [176, 177, 178] {
                    let c = o.cmc()?;
                    obj.i(code, c.index as i64); // DIMCLRD, DIMCLRE, DIMCLRT
                }
                for code in [179, 271, 272, 273, 274, 275, 276, 277, 278, 279, 280] {
                    let v = o.d.bs()?;
                    obj.i(code, v as i64); // DIMADEC ... DIMJUST
                }
                o.d.b()?; // DIMSD1
                o.d.b()?; // DIMSD2
                for code in [283, 284, 285, 286] {
                    let v = o.d.bs()?;
                    obj.i(code, v as i64); // DIMTOLJ, DIMTZIN, DIMALTZ, DIMALTTZ
                }
                o.d.b()?; // DIMUPT
                let fit = o.d.bs()?;
                obj.i(289, fit as i64); // DIMATFIT
                // The text style is the first handle after the common ones.
                let style = o.href()?;
                if style != 0 {
                    obj.push(340, V::H(style));
                }
                // The arrowheads: DIMLDRBLK, DIMBLK, DIMBLK1, DIMBLK2 (blocks).
                for code in [341, 342, 343, 344] {
                    if let Ok(h) = o.href()
                        && h != 0
                    {
                        obj.push(code, V::H(h));
                    }
                }
            }
            "LTYPE" => {
                let desc = o.tv()?;
                let len = o.d.bd()?;
                o.d.rc()?;
                let n = o.d.rc()?;
                obj.s(3, desc);
                obj.i(72, 65);
                obj.i(73, n as i64);
                obj.f(40, len);
                for _ in 0..n {
                    let dash = o.d.bd()?;
                    o.d.bs()?;
                    o.d.rd()?;
                    o.d.rd()?;
                    o.d.bd()?;
                    o.d.bd()?;
                    o.d.bs()?;
                    obj.f(49, dash);
                }
            }
            "DICTIONARY" => {
                let n = o.d.bl()?;
                o.d.bs()?;
                o.d.rc()?;
                let mut names = vec![];
                for _ in 0..n {
                    names.push(o.tv()?);
                }
                for name in names {
                    let h = o.href()?;
                    obj.s(3, name);
                    obj.push(350, V::H(h));
                }
            }
            "GROUP" => {
                let desc = o.tv()?;
                let unnamed = o.d.bs()?;
                let selectable = o.d.bs()?;
                let n = o.d.bl()?;
                obj.s(300, desc);
                obj.i(70, unnamed as i64);
                obj.i(71, selectable as i64);
                for _ in 0..n {
                    let h = o.href()?;
                    obj.push(340, V::H(h));
                }
            }
            "MLEADERSTYLE" => {
                if ver >= Ver::R2010 {
                    o.d.bs()?; // class version
                }
                obj.s(100, "AcDbMLeaderStyle".into());
                obj.i(179, 2);
                for (code, kind) in MLEADER_STYLE {
                    match kind {
                        'S' => obj.i(*code, o.d.bs()? as i64),
                        'L' => obj.i(*code, o.d.bl()? as i64),
                        'D' => obj.f(*code, o.d.bd()?),
                        'B' => obj.i(*code, o.d.b()? as i64),
                        'T' => {
                            let t = o.tv()?;
                            obj.s(*code, t);
                        }
                        'C' => {
                            let c = o.cmc()?;
                            obj.i(*code, raw_color(&c));
                        }
                        _ => {
                            let h = o.href()?;
                            obj.push(*code, V::H(h));
                        }
                    }
                }
                if ver >= Ver::R2010 {
                    for code in [271, 272, 273] {
                        obj.i(code, o.d.bs()? as i64);
                    }
                }
                if ver >= Ver::R2013 {
                    obj.i(298, o.d.b()? as i64);
                }
            }
            // The breaks of a dimension: each one with the head of an object, then its
            // kind, its points (manual) or the objects that make it.
            "BREAKDATA" => {
                let flags = o.d.bs()?;
                let n = o.d.bl()?;
                let dim = o.href()?;
                obj.s(100, "AcDbBreakData".into());
                obj.i(70, flags as i64);
                obj.push(330, V::H(dim));
                obj.i(90, n as i64);
                for _ in 0..n.clamp(0, 1000) {
                    let reactors = o.d.bl()?;
                    let no_dictionary = ver >= Ver::R2004 && o.d.b()?;
                    if ver >= Ver::R2013 {
                        o.d.b()?;
                    }
                    let kind = o.d.bs()?;
                    let k72 = o.d.bs()?;
                    let k91 = o.d.bl()?;
                    let (p, q) = (o.d.bd3()?, o.d.bd3()?);
                    let count = o.d.bl()?;
                    o.href()?; // owner
                    for _ in 0..reactors.clamp(0, 1000) {
                        o.href()?;
                    }
                    if !no_dictionary {
                        o.href()?;
                    }
                    obj.s(100, "AcDbBreakPointRef".into());
                    obj.i(71, kind as i64);
                    obj.i(72, k72 as i64);
                    obj.i(91, k91 as i64);
                    obj.pt(10, p);
                    obj.pt(11, q);
                    for _ in 0..count.clamp(0, 1000) {
                        let h = o.href()?;
                        obj.push(331, V::H(h));
                    }
                    if count > 0 {
                        obj.i(73, o.d.bs()? as i64);
                        obj.i(92, o.d.bl()? as i64);
                        o.d.bs()?;
                    }
                }
            }
            // A field of a text: its code, the fields inside it, the objects it names
            // and its values.
            "FIELD" => {
                let evaluator = o.tv()?;
                let code = o.tv()?;
                let children = o.d.bl()?;
                let objects = o.d.bl()?;
                obj.s(100, "AcDbField".into());
                obj.s(1, evaluator);
                obj.s(2, code);
                obj.i(90, children as i64);
                for _ in 0..children.clamp(0, 10000) {
                    let h = o.href()?;
                    obj.push(360, V::H(h));
                }
                obj.i(97, objects as i64);
                for _ in 0..objects.clamp(0, 10000) {
                    let h = o.href()?;
                    obj.push(331, V::H(h));
                }
                if ver < Ver::R2007 {
                    let f = o.tv()?;
                    obj.s(4, f);
                }
                for code in [91, 92, 94, 95, 96] {
                    let v = o.d.bl()?;
                    obj.i(code, v as i64);
                }
                let msg = o.tv()?;
                obj.s(300, msg);
                self.acvalue(o, obj)?;
                let s = o.tv()?;
                obj.s(301, s);
                let n = o.d.bl()?;
                obj.i(98, n as i64);
                let n = o.d.bl()?;
                obj.i(93, n as i64);
                for _ in 0..n.clamp(0, 10000) {
                    let k = o.tv()?;
                    obj.s(6, k);
                    self.acvalue(o, obj)?;
                }
            }
            // The fields of the drawing.
            "FIELDLIST" => {
                let n = o.d.bl()?;
                o.d.b()?;
                obj.s(100, "AcDbIdSet".into());
                obj.i(90, n as i64);
                for _ in 0..n.clamp(0, 100000) {
                    let h = o.href()?;
                    obj.push(330, V::H(h));
                }
            }
            // Records of data: their strings, numbers and points (those of the
            // drawing properties are used).
            "XRECORD" => {
                let n = o.d.bl()?.clamp(0, 1 << 20) as usize;
                let mut bytes = Vec::with_capacity(n);
                for _ in 0..n {
                    bytes.push(o.d.rc()?);
                }
                obj.s(100, "AcDbXrecord".into());
                xrecord_items(&bytes, self.ver >= Ver::R2007, obj);
            }
            // Associative dimension: the points present (4 bits) and what they follow.
            "DIMASSOC" => {
                let dim = o.href()?;
                let flags = o.d.bl()?;
                let trans = o.d.b()?; // tied to the model from a layout
                o.d.rc()?; // rotated type
                obj.s(100, "AcDbDimAssoc".into());
                obj.push(330, V::H(dim));
                obj.i(90, flags as i64);
                obj.i(70, trans as i64);
                for slot in 0..4 {
                    // A reference read badly ends the object, it does not lose it.
                    if flags >> slot & 1 != 0 && !self.point_ref(o, obj).unwrap_or(false) {
                        break;
                    }
                }
            }
            // Multiline style: the DWG flag bits differ from the DXF ones.
            "MLINESTYLE" => {
                let name = o.tv()?;
                let desc = o.tv()?;
                let f = o.d.bs()? as i64;
                let swap = |f: i64, a: i64, b: i64| (f & !(a | b)) | if f & a != 0 { b } else { 0 } | if f & b != 0 { a } else { 0 };
                let flags = swap(swap(swap(f, 1, 2), 32, 64), 512, 1024);
                let fill = o.cmc()?;
                let (a0, a1) = (o.d.bd()?, o.d.bd()?);
                let n = o.d.rc()?;
                obj.s(2, name);
                obj.i(70, flags);
                obj.s(3, desc);
                obj.i(62, fill.index as i64);
                obj.f(51, a0.to_degrees());
                obj.f(52, a1.to_degrees());
                obj.i(71, n as i64);
                for _ in 0..n {
                    obj.f(49, o.d.bd()?);
                    obj.i(62, o.cmc()?.index as i64);
                    if ver >= Ver::R2018 {
                        let lt = o.href()?;
                        obj.push(6, V::Name(lt));
                    } else {
                        let lt = match o.d.bs()? {
                            32766 => "BYBLOCK",
                            _ => "BYLAYER",
                        };
                        obj.s(6, lt.into());
                    }
                }
            }
            // The file of the images that refer to it.
            "IMAGEDEF" => {
                o.d.bl()?;
                let size = o.d.rd2()?;
                let path = o.tv()?;
                obj.s(1, path);
                obj.pt2(10, size);
            }
            "LAYOUT" => {
                o.tv()?;
                o.tv()?;
                o.d.bs()?;
                for _ in 0..4 {
                    o.d.bd()?;
                }
                let pw = o.d.bd()?;
                let ph = o.d.bd()?;
                o.tv()?;
                o.d.bd2()?;
                let units = o.d.bs()?;
                let rotation = o.d.bs()?;
                o.d.bs()?;
                o.d.bd2()?;
                o.d.bd2()?;
                if ver < Ver::R2004 {
                    o.tv()?;
                }
                o.d.bd()?;
                o.d.bd()?;
                o.tv()?;
                o.d.bs()?;
                o.d.bd()?;
                o.d.bd2()?;
                if ver >= Ver::R2004 {
                    o.d.bs()?;
                    o.d.bs()?;
                    o.d.bs()?;
                }
                let name = o.tv()?;
                let tab = o.d.bl()?;
                obj.f(44, pw);
                obj.f(45, ph);
                obj.i(72, units as i64);
                obj.i(73, rotation as i64);
                obj.s(100, "AcDbLayout".into());
                obj.s(1, name.clone());
                obj.i(71, tab as i64);
                obj.name = name;
                if ver >= Ver::R2004 {
                    o.href()?; // plot view
                }
                if ver >= Ver::R2007 {
                    o.href()?; // visual style
                }
                obj.link = o.href()?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// The items of the data of an XRECORD (group code and value), up to the first one of
/// a kind not known.
fn xrecord_items(b: &[u8], wide: bool, obj: &mut Obj) {
    let mut i = 0;
    let take = |i: &mut usize, n: usize| -> Option<&[u8]> {
        let s = b.get(*i..*i + n)?;
        *i += n;
        Some(s)
    };
    let u16_at = |s: &[u8]| u16::from_le_bytes([s[0], s[1]]);
    while let Some(c) = take(&mut i, 2) {
        let code = u16_at(c) as i32;
        let ok = match code {
            1..=9 | 100..=109 | 300..=309 | 1000..=1009 => (|| {
                let len = u16_at(take(&mut i, 2)?) as usize;
                let v = if wide {
                    let units: Vec<u16> = take(&mut i, len * 2)?.chunks(2).map(u16_at).collect();
                    String::from_utf16_lossy(&units)
                } else {
                    take(&mut i, 1)?; // code page
                    take(&mut i, len)?.iter().map(|&c| c as char).collect()
                };
                obj.s(code, v);
                Some(())
            })(),
            10..=17 => take(&mut i, 24).map(|s| {
                let f = |k: usize| f64::from_le_bytes(s[k..k + 8].try_into().unwrap());
                obj.f(code, f(0));
                obj.f(code + 10, f(8));
                obj.f(code + 20, f(16));
            }),
            40..=59 | 140..=149 => take(&mut i, 8).map(|s| obj.f(code, f64::from_le_bytes(s.try_into().unwrap()))),
            60..=79 | 170..=179 => take(&mut i, 2).map(|s| obj.i(code, u16_at(s) as i16 as i64)),
            90..=99 => take(&mut i, 4).map(|s| obj.i(code, i32::from_le_bytes(s.try_into().unwrap()) as i64)),
            280..=289 | 290..=299 => take(&mut i, 1).map(|s| obj.i(code, s[0] as i64)),
            _ => None,
        };
        if ok.is_none() {
            break;
        }
    }
}
