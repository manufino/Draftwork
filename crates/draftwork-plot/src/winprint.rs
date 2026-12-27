// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Plotting to Windows printers through GDI: the sheet operations are drawn on the
//! printer device context in device units (vector output, as the PDF).

use crate::{Op, Sheet};
use draftwork_core::Rgb;
use draftwork_geom::Point2;
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::Printing::*;
use windows_sys::Win32::Storage::Xps::{DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    // SAFETY: `p` is a NUL terminated UTF-16 string returned by the spooler.
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

/// Names of the installed printers (local and network connections).
pub fn printers() -> Vec<String> {
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let (mut needed, mut count) = (0u32, 0u32);
    // SAFETY: first call asks for the buffer size, second one fills the buffer.
    unsafe {
        EnumPrintersW(flags, std::ptr::null(), 4, std::ptr::null_mut(), 0, &mut needed, &mut count);
        if needed == 0 {
            return vec![];
        }
        let mut buf = vec![0u8; needed as usize];
        if EnumPrintersW(flags, std::ptr::null(), 4, buf.as_mut_ptr(), needed, &mut needed, &mut count) == 0 {
            return vec![];
        }
        let infos = std::slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_4W, count as usize);
        infos.iter().map(|i| from_wide(i.pPrinterName)).filter(|n| !n.is_empty()).collect()
    }
}

/// Name of the default printer.
pub fn default_printer() -> Option<String> {
    let mut len = 0u32;
    // SAFETY: size query, then the call filling the buffer.
    unsafe {
        GetDefaultPrinterW(std::ptr::null_mut(), &mut len);
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        if GetDefaultPrinterW(buf.as_mut_ptr(), &mut len) == 0 {
            return None;
        }
        Some(from_wide(buf.as_ptr()))
    }
}

/// Printer settings with the requested orientation and number of copies.
fn devmode(printer: &[u16], landscape: bool, copies: u16, paper: (f64, f64)) -> Option<Vec<u8>> {
    // SAFETY: standard OpenPrinter / DocumentProperties sequence with a buffer of the
    // size returned by the first DocumentProperties call.
    unsafe {
        let mut h: PRINTER_HANDLE = std::mem::zeroed();
        if OpenPrinterW(printer.as_ptr(), &mut h, std::ptr::null()) == 0 {
            return None;
        }
        let size = DocumentPropertiesW(std::ptr::null_mut(), h, printer.as_ptr(), std::ptr::null_mut(), std::ptr::null(), 0);
        if size <= 0 {
            ClosePrinter(h);
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let dm = buf.as_mut_ptr() as *mut DEVMODEW;
        DocumentPropertiesW(std::ptr::null_mut(), h, printer.as_ptr(), dm, std::ptr::null(), DM_OUT_BUFFER);
        (*dm).Anonymous1.Anonymous1.dmOrientation = if landscape { DMORIENT_LANDSCAPE as i16 } else { DMORIENT_PORTRAIT as i16 };
        (*dm).Anonymous1.Anonymous1.dmCopies = copies.max(1) as i16;
        (*dm).dmFields |= DM_ORIENTATION | DM_COPIES;
        // Paper: a standard size when known, otherwise a custom size in tenths of mm.
        let (pw, ph) = (paper.0.min(paper.1), paper.0.max(paper.1));
        let known = [((210.0, 297.0), 9), ((297.0, 420.0), 8), ((420.0, 594.0), 66), ((215.9, 279.4), 1), ((215.9, 355.6), 5), ((279.4, 431.8), 3), ((250.0, 353.0), 42)];
        match known.iter().find(|((kw, kh), _)| (kw - pw).abs() < 0.5 && (kh - ph).abs() < 0.5) {
            Some((_, code)) => {
                (*dm).Anonymous1.Anonymous1.dmPaperSize = *code;
                (*dm).dmFields |= DM_PAPERSIZE;
            }
            None => {
                (*dm).Anonymous1.Anonymous1.dmPaperSize = 0;
                (*dm).Anonymous1.Anonymous1.dmPaperWidth = (pw * 10.0).round() as i16;
                (*dm).Anonymous1.Anonymous1.dmPaperLength = (ph * 10.0).round() as i16;
                (*dm).dmFields |= DM_PAPERWIDTH | DM_PAPERLENGTH;
            }
        }
        DocumentPropertiesW(std::ptr::null_mut(), h, printer.as_ptr(), dm, dm, DM_IN_BUFFER | DM_OUT_BUFFER);
        ClosePrinter(h);
        Some(buf)
    }
}

fn colorref(c: Rgb) -> u32 {
    c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16
}

/// Sheet millimeters → device pixels.
struct Mapping {
    dpi_x: f64,
    dpi_y: f64,
    /// Scale applied when the sheet is larger than the printer paper.
    fit: f64,
    /// Offset of the sheet in physical page pixels (centering).
    off_x: f64,
    off_y: f64,
    /// Physical page offset of the printable area.
    phys_x: f64,
    phys_y: f64,
    sheet_h: f64,
}

impl Mapping {
    fn px(&self, p: Point2) -> POINT {
        let (x, y) = self.pxf(p);
        POINT { x: x.round() as i32, y: y.round() as i32 }
    }

    /// Device position of a sheet point (not rounded).
    fn pxf(&self, p: Point2) -> (f64, f64) {
        let x = p.x * self.fit / 25.4 * self.dpi_x + self.off_x - self.phys_x;
        let y = (self.sheet_h - p.y) * self.fit / 25.4 * self.dpi_y + self.off_y - self.phys_y;
        (x, y)
    }

    fn len(&self, mm: f64) -> f64 {
        mm * self.fit / 25.4 * self.dpi_x
    }
}

/// Prints the sheet on `printer` (to `output` instead of the device when given).
/// If the sheet is larger than the printer paper it is
/// scaled down to fit; returns the scale factor applied (1 = actual size).
pub fn print_sheet(printer: &str, sheet: &Sheet, landscape: bool, copies: u16, output: Option<&std::path::Path>) -> Result<f64, String> {
    let name = wide(printer);
    let dm = devmode(&name, landscape, copies, (sheet.width, sheet.height));
    let driver = wide("WINSPOOL");
    // SAFETY: GDI calls on a printer DC created here and deleted at the end; every
    // GDI object created is deselected and deleted after use.
    unsafe {
        let hdc = CreateDCW(driver.as_ptr(), name.as_ptr(), std::ptr::null(), dm.as_ref().map_or(std::ptr::null(), |b| b.as_ptr() as *const DEVMODEW));
        if hdc.is_null() {
            return Err(format!("cannot open the printer \"{printer}\""));
        }
        let cap = |i: u32| GetDeviceCaps(hdc, i as i32) as f64;
        let (dpi_x, dpi_y) = (cap(LOGPIXELSX), cap(LOGPIXELSY));
        let (page_w, page_h) = (cap(PHYSICALWIDTH), cap(PHYSICALHEIGHT));
        let (sheet_w, sheet_h) = (sheet.width / 25.4 * dpi_x, sheet.height / 25.4 * dpi_y);
        let fit = (page_w / sheet_w).min(page_h / sheet_h).min(1.0);
        let map = Mapping {
            dpi_x,
            dpi_y,
            fit,
            off_x: (page_w - sheet_w * fit) / 2.0,
            off_y: (page_h - sheet_h * fit) / 2.0,
            phys_x: cap(PHYSICALOFFSETX),
            phys_y: cap(PHYSICALOFFSETY),
            sheet_h: sheet.height,
        };
        let title = wide(&sheet.title);
        // Optional output file ("print to file", e.g. with Microsoft Print to PDF).
        let out = output.map(|p| wide(&p.to_string_lossy()));
        let info = DOCINFOW { cbSize: std::mem::size_of::<DOCINFOW>() as i32, lpszDocName: title.as_ptr(), lpszOutput: out.as_ref().map_or(std::ptr::null(), |o| o.as_ptr()), lpszDatatype: std::ptr::null(), fwType: 0 };
        if StartDocW(hdc, &info) <= 0 {
            DeleteDC(hdc);
            return Err(format!("the printer \"{printer}\" refused the job"));
        }
        StartPage(hdc);
        SetBkMode(hdc, TRANSPARENT as i32);
        SetPolyFillMode(hdc, ALTERNATE);
        SetTextAlign(hdc, TA_BASELINE | TA_LEFT);
        for op in &sheet.ops {
            draw(hdc, &map, op);
        }
        EndPage(hdc);
        EndDoc(hdc);
        DeleteDC(hdc);
        Ok(fit)
    }
}

/// Draws one operation.
///
/// # Safety
/// `hdc` must be a valid device context.
unsafe fn draw(hdc: HDC, map: &Mapping, op: &Op) {
    unsafe {
        match op {
            Op::Stroke { pts, closed, width, color, dash } => {
                let mut p: Vec<POINT> = pts.iter().map(|q| map.px(*q)).collect();
                if *closed && !p.is_empty() {
                    p.push(p[0]);
                }
                let brush = LOGBRUSH { lbStyle: BS_SOLID, lbColor: colorref(*color), lbHatch: 0 };
                let w = map.len(*width).max(1.0).round() as u32;
                let base = (PS_GEOMETRIC | PS_ENDCAP_ROUND | PS_JOIN_ROUND) as u32;
                let style: Vec<u32> = dash.as_ref().map(|d| d.iter().map(|v| map.len(*v).max(1.0).round() as u32).collect()).unwrap_or_default();
                let pen = if style.len() >= 2 {
                    ExtCreatePen(base | PS_USERSTYLE as u32, w, &brush, style.len() as u32, style.as_ptr())
                } else {
                    ExtCreatePen(base | PS_SOLID as u32, w, &brush, 0, std::ptr::null())
                };
                let old = SelectObject(hdc, pen);
                Polyline(hdc, p.as_ptr(), p.len() as i32);
                SelectObject(hdc, old);
                DeleteObject(pen);
            }
            Op::Fill { loops, color } => {
                let mut pts: Vec<POINT> = vec![];
                let mut counts: Vec<i32> = vec![];
                for l in loops {
                    pts.extend(l.iter().map(|q| map.px(*q)));
                    counts.push(l.len() as i32);
                }
                let brush = CreateSolidBrush(colorref(*color));
                let old_b = SelectObject(hdc, brush);
                let old_p = SelectObject(hdc, GetStockObject(NULL_PEN));
                PolyPolygon(hdc, pts.as_ptr(), counts.as_ptr(), counts.len() as i32);
                SelectObject(hdc, old_p);
                SelectObject(hdc, old_b);
                DeleteObject(brush);
            }
            Op::Text { origin, angle, size, wf, text, color, font, .. } => {
                let h = map.len(*size).round() as i32;
                if h < 1 {
                    return;
                }
                // Negative height = em height; Arial average width is about half the em.
                let width = if (*wf - 1.0).abs() > 1e-3 { (h as f64 * 0.5 * wf).round() as i32 } else { 0 };
                let tenths = (angle.to_degrees() * 10.0).round() as i32;
                // Face of the style TrueType font, Arial otherwise.
                let face = wide(&font.as_deref().and_then(face_name).unwrap_or_else(|| "Arial".to_string()));
                let font = CreateFontW(-h, width, tenths, tenths, 400, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, ANTIALIASED_QUALITY as u32, 0, face.as_ptr());
                let old = SelectObject(hdc, font);
                SetTextColor(hdc, colorref(*color));
                let p = map.px(*origin);
                let t: Vec<u16> = text.encode_utf16().collect();
                TextOutW(hdc, p.x, p.y, t.as_ptr(), t.len() as i32);
                SelectObject(hdc, old);
                DeleteObject(font);
            }
            Op::PushClip(r) => {
                SaveDC(hdc);
                let a = map.px(Point2::new(r.min.x, r.max.y));
                let b = map.px(Point2::new(r.max.x, r.min.y));
                IntersectClipRect(hdc, a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y));
            }
            Op::PushClipPolygon(pts) => {
                SaveDC(hdc);
                let px: Vec<POINT> = pts.iter().map(|p| map.px(*p)).collect();
                let rgn = CreatePolygonRgn(px.as_ptr(), px.len() as i32, ALTERNATE);
                ExtSelectClipRgn(hdc, rgn, RGN_AND);
                DeleteObject(rgn);
            }
            Op::PopClip => {
                RestoreDC(hdc, -1);
            }
            Op::Image { corners: c, file, clip, fade } => {
                let Some(px) = crate::images::load(file) else { return };
                let (w, h) = (px.width() as i32, px.height() as i32);
                // Top-down 32-bit DIB, composed on the white paper (alpha, fade).
                let f = (*fade).min(100) as u32;
                let mut bits: Vec<u8> = Vec::with_capacity((w * h * 4) as usize);
                for p in px.pixels() {
                    let a = p.0[3] as u32;
                    for k in [2, 1, 0] {
                        let c = (p.0[k] as u32 * a + 255 * (255 - a)) / 255;
                        bits.push(((c * (100 - f) + 255 * f) / 100) as u8);
                    }
                    bits.push(0);
                }
                SaveDC(hdc);
                if let Some(cl) = clip.as_ref().filter(|c| c.len() >= 3) {
                    let p: Vec<POINT> = cl.iter().map(|q| map.px(*q)).collect();
                    BeginPath(hdc);
                    Polygon(hdc, p.as_ptr(), p.len() as i32);
                    EndPath(hdc);
                    SelectClipPath(hdc, RGN_AND);
                }
                // Pixel (x, y) of the image → device, from its upper-left corner.
                let (ul, ur, ll) = (map.pxf(c[3]), map.pxf(c[2]), map.pxf(c[0]));
                let xf = XFORM {
                    eM11: ((ur.0 - ul.0) / w as f64) as f32,
                    eM12: ((ur.1 - ul.1) / w as f64) as f32,
                    eM21: ((ll.0 - ul.0) / h as f64) as f32,
                    eM22: ((ll.1 - ul.1) / h as f64) as f32,
                    eDx: ul.0 as f32,
                    eDy: ul.1 as f32,
                };
                SetGraphicsMode(hdc, GM_ADVANCED);
                SetWorldTransform(hdc, &xf);
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                bmi.bmiHeader.biWidth = w;
                bmi.bmiHeader.biHeight = -h;
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB;
                SetStretchBltMode(hdc, HALFTONE);
                StretchDIBits(hdc, 0, 0, w, h, 0, 0, w, h, bits.as_ptr().cast(), &bmi, DIB_RGB_COLORS, SRCCOPY);
                RestoreDC(hdc, -1);
            }
        }
    }
}

/// Family name of a TrueType/OpenType font file ("arial.ttf" → "Arial"), cached.
fn face_name(file: &str) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(v) = cache.lock().ok()?.get(file) {
        return v.clone();
    }
    let dir = std::env::var_os("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts"))?;
    let name = std::fs::read(dir.join(file)).ok().and_then(|d| crate::ttf_family(&d));
    cache.lock().ok()?.insert(file.to_string(), name.clone());
    name
}
