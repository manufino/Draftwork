// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Opening and saving DXF/DWG (DWG work runs in a separate thread).

use crate::app::DraftworkApp;
use draftwork_core::Document;
use draftwork_dwg::DwgVersion;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

pub enum JobResult {
    Opened(Box<Document>, String),
    Saved(PathBuf, String),
    /// Message for the command line (e.g. printing completed).
    Message(String),
    Error(String),
}

/// Background operation.
pub struct Job {
    rx: Receiver<JobResult>,
}

impl Job {
    pub fn try_take(&self) -> Option<JobResult> {
        self.rx.try_recv().ok()
    }
}

pub fn spawn(f: impl FnOnce() -> JobResult + Send + 'static) -> Job {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    Job { rx }
}

fn is_dwg(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dwg"))
}

pub fn pick_open() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(t!("Select File"))
        .add_filter(t!("Drawings (*.dxf, *.dwg)"), &["dxf", "dwg"])
        .add_filter("DWG", &["dwg"])
        .add_filter("DXF", &["dxf"])
        .pick_file()
}

/// Reads the external references; the text to add to the message of the opened file.
fn load_xrefs(doc: &mut Document) -> String {
    let (found, missing) = draftwork_dwg::load_xrefs(doc);
    let mut s = String::new();
    if !found.is_empty() {
        s.push_str(&tf!(". References loaded: {}", found.join(", ")));
    }
    if !missing.is_empty() {
        s.push_str(&tf!(". References not found: {}", missing.join(", ")));
    }
    s
}

/// XATTACH: asks for a drawing, refers to it in this one and runs the command again to
/// place it.
pub fn attach_xref(app: &mut DraftworkApp) {
    if app.in_layout() || app.in_block_editor() {
        app.engine.print("This command works in the model space only.");
        return;
    }
    let Some(path) = pick_open() else { return };
    let base: String = path.file_stem().map(|s| s.to_string_lossy().replace(['|', '*', '<', '>', '?', '"', '=', '`', ','], "_")).unwrap_or_default();
    if app.doc.file_path.as_ref().is_some_and(|p| p.canonicalize().ok() == path.canonicalize().ok()) {
        app.engine.print("A drawing cannot refer to itself.");
        return;
    }
    let mut name = base.clone();
    let mut k = 1;
    while app.doc.block(&name).is_some() {
        name = format!("{base}_{k}");
        k += 1;
    }
    // Relative to the drawing when it has a folder, as AutoCAD does.
    let folder = app.doc.file_path.as_ref().and_then(|p| p.parent()).and_then(|p| p.canonicalize().ok());
    let full = path.canonicalize().ok();
    let stored = full.zip(folder).and_then(|(f, d)| draftwork_dwg::relative_path(&f, &d)).unwrap_or_else(|| path.to_string_lossy().into_owned());
    app.doc.begin("XATTACH");
    let missing = app.doc.edit_tables(|d| {
        let mut b = draftwork_core::Block::new(&name, draftwork_geom::Point2::ZERO);
        b.xref = Some(draftwork_core::xref::Xref { path: stored, overlay: false, unloaded: false, loaded: false });
        d.insert_block(b);
        draftwork_dwg::load_xrefs(d).1
    });
    if missing.contains(&name) {
        app.engine.print(tf!("The drawing could not be read: {}", path.display()));
    }
    app.engine.vars.placing_xref = Some(name);
    app.run_command("XATTACH");
}

/// IMAGEATTACH: asks for an image file and runs the command again to place it; the
/// path is stored relative to the drawing when it has a folder, as AutoCAD does.
pub fn attach_image(app: &mut DraftworkApp) {
    let Some(path) = rfd::FileDialog::new()
        .set_title(t!("Select Image File"))
        .add_filter(t!("Images (*.png, *.jpg, *.bmp, *.tif)"), &["png", "jpg", "jpeg", "bmp", "tif", "tiff"])
        .pick_file()
    else {
        return;
    };
    let Some((w, h)) = draftwork_plot::images::size(&path) else {
        app.engine.print(tf!("The image could not be read: {}", path.display()));
        return;
    };
    let folder = app.doc.file_path.as_ref().and_then(|p| p.parent()).and_then(|p| p.canonicalize().ok());
    let full = path.canonicalize().ok();
    let stored = full.zip(folder).and_then(|(f, d)| draftwork_dwg::relative_path(&f, &d)).unwrap_or_else(|| path.to_string_lossy().into_owned());
    app.engine.vars.placing_image = Some((stored, w as f64, h as f64));
    app.run_command("IMAGEATTACH");
}

/// Reloads every external reference.
pub fn reload_xrefs(app: &mut DraftworkApp) {
    if app.in_layout() || app.in_block_editor() {
        app.engine.print("This command works in the model space only.");
        return;
    }
    let (found, missing) = draftwork_dwg::load_xrefs(&mut app.doc);
    app.engine.print(tf!("{} references loaded, {} not found.", found.len(), missing.len()));
}

/// The fields of the texts of a drawing just opened, as AutoCAD works them out.
fn opened_fields(doc: &mut Document, path: &Path) {
    if doc.update_fields(&draftwork_core::fields::FieldContext::new(Some(path))) > 0 {
        doc.modified = false;
    }
}

pub fn open_async(path: PathBuf) -> Job {
    spawn(move || {
        let t0 = std::time::Instant::now();
        if is_dwg(&path) {
            match draftwork_dwg::read_file(&path) {
                Ok((mut doc, rep, backend)) => {
                    let refs = load_xrefs(&mut doc);
                    opened_fields(&mut doc, &path);
                    JobResult::Opened(
                    Box::new(doc),
                    tf!("Opened {} [{}] — {} ({} s)", path.display(), backend, rep.summary(), format!("{:.1}", t0.elapsed().as_secs_f64())) + &refs,
                    )
                }
                Err(e) => JobResult::Error(e.to_string()),
            }
        } else {
            match draftwork_dxf::read_file(&path) {
                Ok((mut doc, rep)) => {
                    let refs = load_xrefs(&mut doc);
                    opened_fields(&mut doc, &path);
                    JobResult::Opened(
                    Box::new(doc),
                    tf!("Opened {} — {} ({} s)", path.display(), rep.summary(), format!("{:.1}", t0.elapsed().as_secs_f64())) + &refs,
                    )
                }
                Err(e) => JobResult::Error(e.to_string()),
            }
        }
    })
}

/// Version a DWG is saved in: that of the file when it is saved over itself, as AutoCAD
/// does, otherwise the one of the options.
fn dwg_version(app: &DraftworkApp, path: &Path) -> DwgVersion {
    let chosen = DwgVersion::ALL[app.settings.dwg_version.min(DwgVersion::ALL.len() - 1)];
    let own = app.full_document().preserved.as_ref().and_then(|p| DwgVersion::of_file(&p.version));
    own.filter(|_| app.doc.file_path.as_deref() == Some(path)).unwrap_or(chosen)
}

/// What saving in this version loses: what was dropped, less what is kept of the file,
/// and what the version cannot hold.
fn lost(doc: &Document, path: &Path, version: DwgVersion) -> Vec<String> {
    let back = doc.preserved.as_ref().filter(|p| is_dwg(path) && DwgVersion::of_file(&p.version) == Some(version));
    // A DXF read gives back in DXF what it kept.
    let dxf_back = doc.dxf_kept.as_ref().filter(|_| !is_dwg(path));
    let mut list: Vec<String> = doc
        .dropped
        .iter()
        .filter(|(k, _)| !back.is_some_and(|p| p.kept.contains(*k)) && !dxf_back.is_some_and(|p| p.kept.contains(*k)))
        .map(|(k, n)| format!("{k} ×{n}"))
        .collect();
    if is_dwg(path) {
        list.extend(draftwork_dwg::simplified(doc, version).iter().map(|(k, n)| format!("{k} ×{n}")));
    }
    list
}

/// "Type ×count" list of the objects of the opened file that Draftwork does not keep.
pub fn dropped_list(app: &DraftworkApp) -> String {
    let path = app.doc.file_path.clone().unwrap_or_default();
    lost(&app.full_document(), &path, dwg_version(app, &path)).join(", ")
}

/// After a save: the objects of the opened file that were not written (the saved
/// file never has them, so they are forgotten).
pub fn report_dropped(app: &mut DraftworkApp) {
    let list = std::mem::take(&mut app.lost);
    if !list.is_empty() {
        app.engine.print(tf!("Not saved, or simplified: {}", list.join(", ")));
        // The file has them no more.
        app.doc.dropped.retain(|k, n| !list.contains(&format!("{k} ×{n}")));
    }
}

/// Saves the document (asking for a name if `save_as` or if it has no path yet).
pub fn save(app: &mut DraftworkApp, save_as: bool) {
    if app.job.is_some() {
        app.engine.print("Wait for the current operation to finish.");
        return;
    }
    // The contents of the block would be saved as objects of the drawing.
    if app.refedit_open() {
        return;
    }
    let path = match (&app.doc.file_path, save_as) {
        (Some(p), false) => p.clone(),
        (current, _) => {
            let name = current
                .as_ref()
                .and_then(|p| p.file_stem())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| t!("Drawing1").into());
            let Some(p) = rfd::FileDialog::new()
                .set_title(t!("Save Drawing As"))
                // DXF is the default format; DWG needs an external converter.
                .set_file_name(format!("{name}.dxf"))
                .add_filter("DXF AutoCAD R2000 (*.dxf)", &["dxf"])
                .add_filter(t!("AutoCAD Drawing (*.dwg)"), &["dwg"])
                .save_file()
            else {
                return;
            };
            p
        }
    };
    // Saving over a file with objects Draftwork does not keep, or that its version
    // holds in a simpler form: asked first, once for each list accepted.
    let version = dwg_version(app, &path);
    let lost = lost(&app.full_document(), &path, version);
    let kind = |k: &String| k.rsplit_once(" ×").map_or(k.clone(), |(a, _)| a.to_string());
    let accepted = app.lossy_accepted.iter().any(|(p, l)| *p == path && lost.iter().all(|k| l.iter().any(|a| kind(a) == kind(k))));
    if app.doc.file_path.as_ref() == Some(&path) && !lost.is_empty() && !accepted && !app.lossy_ok {
        app.lossy_prompt = true;
        return;
    }
    if app.lossy_ok {
        app.lossy_accepted.retain(|(p, _)| *p != path);
        app.lossy_accepted.push((path.clone(), lost.clone()));
    }
    app.lossy_ok = false;
    app.lost = lost;
    // The fields of the texts, as AutoCAD works them out when saving.
    app.update_fields(Some(&path), true);
    if is_dwg(&path) {
        // The whole drawing, with the paper space being edited stored back.
        let mut doc = app.full_document().into_owned();
        draftwork_dwg::rebase_xrefs(&mut doc, &path);
        app.engine.print(tf!("Saving DWG ({})...", version.label()));
        app.job = Some(spawn(move || match draftwork_dwg::write_file(&doc, &path, version) {
            Ok(b) => JobResult::Saved(path.clone(), tf!("Saved {} [{}]", path.display(), b)),
            Err(e) => JobResult::Error(e.to_string()),
        }));
    } else {
        let mut doc = app.full_document();
        // Copied only when the paths of its references change.
        if !doc.xrefs().is_empty() {
            draftwork_dwg::rebase_xrefs(doc.to_mut(), &path);
        }
        let written = draftwork_dxf::write_file(&doc, &path);
        drop(doc);
        match written {
            Ok(()) => {
                app.engine.print(tf!("Saved {}", path.display()));
                draftwork_dwg::rebase_xrefs(&mut app.doc, &path);
                app.doc.file_path = Some(path);
                app.doc.modified = false;
                report_dropped(app);
                if let Some(p) = app.after_save.take() {
                    app.do_pending(p);
                }
            }
            Err(e) => app.engine.print(tf!("Save error: {}", e)),
        }
    }
}
