// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Native DWG reader (no external tools), written from the Open Design Alliance
//! "Open Design Specification for .dwg files".
//!
//! Pipeline: file container → sections (header, classes, object map, objects) →
//! decoded objects → an in-memory DXF that the DXF reader turns into a
//! [`Document`](draftwork_core::Document). Going through DXF reuses all the entity
//! conversion logic (OCS, blocks, layouts, dimensions...).
//!
//! The [`write`] module is the native writer of AutoCAD 2000 files.

pub mod bits;
pub mod container;
pub mod container2007;

/// DWG format version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ver {
    R2000,
    R2004,
    R2007,
    R2010,
    R2013,
    R2018,
}

impl Ver {
    pub fn from_magic(m: &[u8]) -> Option<Ver> {
        Some(match m.get(..6)? {
            b"AC1015" => Ver::R2000,
            b"AC1018" => Ver::R2004,
            b"AC1021" => Ver::R2007,
            b"AC1024" => Ver::R2010,
            b"AC1027" => Ver::R2013,
            b"AC1032" => Ver::R2018,
            _ => return None,
        })
    }
}

pub mod emit;
pub mod header;
pub mod objects;
mod dynamic;
pub mod preserve;
pub mod write;

/// Decoding statistics.
#[derive(Debug, Default, Clone)]
pub struct Stats {
    pub objects: usize,
    pub decoded: usize,
    pub unsupported: usize,
    pub failed: usize,
    /// Entity types that are not converted, with their count.
    pub skipped_entities: std::collections::BTreeMap<String, usize>,
    /// Evaluation graphs: one per dynamic block definition.
    pub dynamic_blocks: usize,
    /// AutoCAD tables.
    pub tables: usize,
}

/// Reads the data sections of the file container of version `ver`.
pub fn read_sections(
    data: &[u8],
    ver: Ver,
) -> Result<std::collections::HashMap<String, Vec<u8>>, String> {
    match ver {
        Ver::R2004 | Ver::R2010 | Ver::R2013 | Ver::R2018 => container::read_sections(data),
        Ver::R2007 => container2007::read_sections(data),
        Ver::R2000 => r2000_sections(data),
    }
}

/// R13-R2000 files have no container: the section locator records after the file
/// header give the address and size of each section, and the object map holds
/// absolute file addresses (the objects "section" is the whole file).
fn r2000_sections(data: &[u8]) -> Result<std::collections::HashMap<String, Vec<u8>>, String> {
    let rl = |p: usize| -> Result<usize, String> {
        data.get(p..p + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
            .ok_or_else(|| "truncated file header".to_string())
    };
    let count = rl(0x15)?;
    let mut out = std::collections::HashMap::new();
    for i in 0..count.min(16) {
        let p = 0x19 + i * 9;
        let number = *data.get(p).ok_or("truncated file header")?;
        let (addr, size) = (rl(p + 1)?, rl(p + 5)?);
        let name = match number {
            0 => "AcDb:Header",
            1 => "AcDb:Classes",
            2 => "AcDb:Handles",
            _ => continue,
        };
        let body = data.get(addr..addr + size).ok_or_else(|| format!("section {name} outside the file"))?;
        out.insert(name.to_string(), body.to_vec());
    }
    out.insert("AcDb:AcDbObjects".to_string(), data.to_vec());
    Ok(out)
}

/// Converts a DWG file image to DXF text.
pub fn to_dxf(data: &[u8]) -> Result<(String, Stats), String> {
    let (objs, stats, version, header, _) = decode(data, false)?;
    Ok((emit::to_dxf(&version, &header, &objs, true), stats))
}

type Decoded = (Vec<objects::Obj>, Stats, String, Vec<header::HeaderVar>, Option<draftwork_core::preserve::Preserved>);

/// Decodes every object of a DWG file image (on all the processors).
fn decode(data: &[u8], keep: bool) -> Result<Decoded, String> {
    let ver = Ver::from_magic(data).ok_or("unsupported DWG version")?;
    let maint = *data.get(0x0B).unwrap_or(&0);
    let sections = read_sections(data, ver)?;
    let get = |n: &str| {
        sections
            .get(n)
            .map(|v| v.as_slice())
            .ok_or_else(|| format!("section {n} missing"))
    };
    let map = objects::object_map(get("AcDb:Handles")?, ver);
    let classes = objects::classes(get("AcDb:Classes")?, ver, maint);
    let dec = objects::Decoder {
        ver,
        data: get("AcDb:AcDbObjects")?,
        classes,
    };
    let mut stats = Stats {
        objects: map.len(),
        ..Default::default()
    };
    let mut objs = Vec::with_capacity(map.len());
    let offsets: Vec<usize> = map.into_iter().map(|(_, off)| off).collect();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    // Many small chunks, taken in turn: the objects have very different sizes.
    let chunks: Vec<&[usize]> = offsets.chunks((offsets.len() / (threads * 16)).max(64)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut decoded: Vec<(usize, Vec<_>)> = std::thread::scope(|s| {
        let work = || {
            let mut out = vec![];
            loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(c) = chunks.get(i) else { return out };
                out.push((i, c.iter().map(|off| dec.decode(*off)).collect::<Vec<_>>()));
            }
        };
        let handles: Vec<_> = (0..threads.min(chunks.len())).map(|_| s.spawn(work)).collect();
        handles.into_iter().flat_map(|h| h.join().expect("DWG decoding thread")).collect()
    });
    decoded.sort_by_key(|(i, _)| *i);
    for (off, result) in offsets.iter().copied().zip(decoded.into_iter().flat_map(|(_, r)| r)) {
        match result {
            Ok(Some(o)) => {
                stats.decoded += 1;
                if o.kind == "INSERT" && dec.type_at(off).ok().and_then(|(t, _)| dec.classes.get(&t)).is_some_and(|c| c.dxf_name == "ACAD_TABLE") {
                    stats.tables += 1;
                }
                objs.push(o);
            }
            Ok(None) => {
                stats.unsupported += 1;
                let typ = dec.type_at(off).ok();
                if typ.and_then(|(t, _)| dec.classes.get(&t)).is_some_and(|c| c.dxf_name == "ACAD_EVALUATION_GRAPH") {
                    stats.dynamic_blocks += 1;
                }
                if let Some(name) = typ
                    .and_then(|(t, _)| objects::skipped_entity_name(t, &dec.classes))
                {
                    *stats.skipped_entities.entry(name).or_default() += 1;
                }
            }
            Err(_) => stats.failed += 1,
        }
    }
    let version = String::from_utf8_lossy(&data[..6]).into_owned();
    let mut header = sections.get("AcDb:Header").map(|h| header::read(h, ver, maint)).unwrap_or_default();
    if let Some(s) = sections.get("AcDb:SummaryInfo") {
        header.extend(header::summary(s, ver >= Ver::R2007));
    }
    // 2007 files are written by converters: nothing can be put back in them.
    let kept = (keep && ver != Ver::R2007).then(|| preserve::collect(&dec, &version, &offsets, &objs));
    Ok((objs, stats, version, header, kept))
}

/// Reads a DWG file into a document with the native reader.
pub fn read_document(
    data: &[u8],
) -> Result<(draftwork_core::Document, draftwork_dxf::ImportReport), String> {
    let (mut objs, stats, version, header, kept) = decode(data, true)?;
    if stats.decoded == 0 {
        return Err("no object could be decoded".into());
    }
    let dxf = emit::to_dxf(&version, &header, &objs, false);
    let vertices = objs
        .iter_mut()
        .filter(|o| !o.vertices.is_empty())
        .map(|o| (format!("{:X}", o.handle), std::mem::take(&mut o.vertices)))
        .collect();
    drop(objs);
    let (mut doc, mut report) = draftwork_dxf::read_bytes_with(dxf.as_bytes(), vertices).map_err(|e| e.to_string())?;
    report.add_converted("dynamic blocks", stats.dynamic_blocks);
    report.add_converted("tables", stats.tables);
    for (k, v) in stats.skipped_entities {
        *report.unsupported.entry(k).or_default() += v;
    }
    if stats.failed > 0 {
        log::warn!(
            "native DWG reader: {} of {} objects could not be decoded",
            stats.failed,
            stats.objects
        );
        *report
            .unsupported
            .entry(draftwork_i18n::t!("undecodable objects").to_string())
            .or_default() += stats.failed;
    }
    if let Some(p) = &kept {
        doc.apply_draw_order(p);
    }
    doc.dropped = report.losses();
    // What is kept of a DWG is in `preserved`.
    doc.dxf_kept = None;
    if let Some(mut p) = kept {
        // What comes back when the drawing is saved in the same version.
        {
            p.kept.extend(report.unsupported.keys().filter(|k| !matches!(k.as_str(), "DIMASSOC" | "BREAKDATA" | "GROUP")).cloned());
        }
        let mut back = vec!["dynamic blocks", "multileaders", "tables"];
        if data.len() < 24 << 20 {
            back.push("3D objects (made flat)");
        }
        for k in back {
            let k = draftwork_i18n::tf!("{} (simplified)", draftwork_i18n::tr(k)).to_string();
            if doc.dropped.contains_key(&k) {
                p.kept.insert(k);
            }
        }
        doc.clear_touched();
        let table = |e: &&draftwork_core::Entity| p.read.get(&e.source).is_some_and(|o| o.place.is_some());
        let tables = doc.entities().chain(doc.blocks().flat_map(|b| b.entities.iter())).filter(table).map(|e| (e.source, e.clone())).collect();
        p.tables_read = tables;
        doc.preserved = Some(std::sync::Arc::new(p));
    }
    Ok((doc, report))
}
