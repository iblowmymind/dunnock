//! The print dialog for finished print jobs (see `crate::host::print`).
//!
//! * macOS: the job is written to a temporary PDF and printed through PDFKit's
//!   print operation, which shows the system print panel (with its PDF menu
//!   for saving instead). The temporary file is deleted afterwards.
//! * Windows: the system print dialog (PrintDlg), then the pages are drawn on
//!   the chosen printer ("Microsoft Print to PDF" saves a PDF instead).
//! * Elsewhere there is no system print dialog: the PDF is saved on the
//!   Desktop.
//!
//! Returns a line for the status bar.

use crate::host::print::Job;

pub fn present(job: &Job) -> String {
    platform::present(job)
}

#[cfg(target_os = "macos")]
mod platform {
    use crate::host::print::Job;
    use objc2::rc::Retained;
    use objc2::AnyThread;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSPaperOrientation, NSPrintInfo};
    use objc2_foundation::{NSCopying, NSSize, NSString, NSURL};
    use objc2_pdf_kit::{PDFDocument, PDFPrintScalingMode};

    pub fn present(job: &Job) -> String {
        let path = match crate::host::print::temp_pdf(job) {
            Ok(p) => p,
            Err(e) => return format!("Printing failed: {e}"),
        };
        // The print panel is run from the window's update, on the main thread.
        let Some(mtm) = MainThreadMarker::new() else {
            return "Printing failed: not on the main thread".to_string();
        };
        let result = unsafe {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            match PDFDocument::initWithURL(PDFDocument::alloc(), &url) {
                Some(doc) => {
                    let info: Retained<NSPrintInfo> = NSPrintInfo::sharedPrintInfo();
                    let info = info.copy();
                    info.setPaperSize(NSSize::new(job.paper.width as f64, job.paper.height as f64));
                    info.setOrientation(NSPaperOrientation::Portrait);
                    match doc.printOperationForPrintInfo_scalingMode_autoRotate(Some(&info), PDFPrintScalingMode::PageScaleNone, true, mtm) {
                        Some(op) => {
                            op.setShowsPrintPanel(true);
                            op.setShowsProgressPanel(true);
                            op.setJobTitle(Some(&NSString::from_str(&job.title)));
                            if op.runOperation() {
                                format!("Printed \"{}\"", job.title)
                            } else {
                                format!("Printing \"{}\" cancelled", job.title)
                            }
                        }
                        None => "Printing failed: no print operation".to_string(),
                    }
                }
                None => "Printing failed: the PDF could not be opened".to_string(),
            }
        };
        let _ = std::fs::remove_file(&path);
        result
    }
}

#[cfg(windows)]
mod platform {
    use crate::host::print::{Face, Job, Page, Paper};
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::Storage::Xps::*;
    use windows_sys::Win32::System::Memory::*;
    use windows_sys::Win32::UI::Controls::Dialogs::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn dm_paper(p: Paper) -> i16 {
        match p.name {
            "Legal" => 5,
            "A4" => 9,
            "A3" => 8,
            "Ledger" => 4,
            "B4" => 12,
            _ => 1,
        }
    }

    /// A DEVMODE asking for the job's paper size, for the dialog to start from.
    unsafe fn devmode_for(paper: Paper) -> HGLOBAL {
        let h = GlobalAlloc(GHND, size_of::<DEVMODEW>());
        if h.is_null() {
            return h;
        }
        let dm = GlobalLock(h) as *mut DEVMODEW;
        if dm.is_null() {
            // No paper size to offer: the dialog starts from the printer's own.
            GlobalFree(h);
            return std::ptr::null_mut();
        }
        (*dm).dmSize = size_of::<DEVMODEW>() as u16;
        (*dm).dmFields = DM_PAPERSIZE;
        (*dm).Anonymous1.Anonymous1.dmPaperSize = dm_paper(paper);
        GlobalUnlock(h);
        h
    }

    pub fn present(job: &Job) -> String {
        unsafe {
            let mut pd: PRINTDLGW = zeroed();
            pd.lStructSize = size_of::<PRINTDLGW>() as u32;
            pd.Flags = PD_RETURNDC | PD_NOSELECTION | PD_NOPAGENUMS | PD_USEDEVMODECOPIESANDCOLLATE;
            pd.hDevMode = devmode_for(job.paper);
            pd.nCopies = 1;
            if PrintDlgW(&mut pd) == 0 {
                if !pd.hDevMode.is_null() {
                    GlobalFree(pd.hDevMode);
                }
                return format!("Printing \"{}\" cancelled", job.title);
            }
            let dc = pd.hDC;
            let title = wide(&job.title);
            let mut di: DOCINFOW = zeroed();
            di.cbSize = size_of::<DOCINFOW>() as i32;
            di.lpszDocName = title.as_ptr();
            let mut ok = StartDocW(dc, &di) > 0;
            let (lx, ly) = (GetDeviceCaps(dc, LOGPIXELSX as _) as f32, GetDeviceCaps(dc, LOGPIXELSY as _) as f32);
            let (ox, oy) = (GetDeviceCaps(dc, PHYSICALOFFSETX as _) as f32, GetDeviceCaps(dc, PHYSICALOFFSETY as _) as f32);
            for page in &job.pages {
                if !ok || StartPage(dc) <= 0 {
                    ok = false;
                    break;
                }
                match page {
                    Page::Raster { width, height, dpi, bits } => {
                        // DIB rows are 32-bit aligned; a negative height means top-down.
                        let src = width.div_ceil(8) as usize;
                        let stride = (*width as usize).div_ceil(32) * 4;
                        let mut dib = vec![0u8; stride * *height as usize];
                        for y in 0..*height as usize {
                            dib[y * stride..y * stride + src].copy_from_slice(&bits[y * src..(y + 1) * src]);
                        }
                        #[repr(C)]
                        struct Bmi {
                            h: BITMAPINFOHEADER,
                            c: [RGBQUAD; 2],
                        }
                        let mut bmi: Bmi = zeroed();
                        bmi.h.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                        bmi.h.biWidth = *width as i32;
                        bmi.h.biHeight = -(*height as i32);
                        bmi.h.biPlanes = 1;
                        bmi.h.biBitCount = 1;
                        bmi.c[0] = RGBQUAD { rgbBlue: 255, rgbGreen: 255, rgbRed: 255, rgbReserved: 0 };
                        let dw = (*width as f32 / dpi * lx) as i32;
                        let dh = (*height as f32 / dpi * ly) as i32;
                        StretchDIBits(dc, -ox as i32, -oy as i32, dw, dh, 0, 0, *width as i32, *height as i32, dib.as_ptr() as _, &bmi as *const Bmi as *const BITMAPINFO, DIB_RGB_COLORS, SRCCOPY);
                    }
                    Page::Glyphs { glyphs } => {
                        // Baseline-aligned text, one font per size/weight/underline.
                        SetTextAlign(dc, TA_BASELINE | TA_LEFT);
                        let faces = [wide("Courier New"), wide("Times New Roman")];
                        let mut fonts: Vec<((u32, bool, bool, Face), HFONT)> = Vec::new();
                        let mut old: HGDIOBJ = std::ptr::null_mut();
                        for g in glyphs {
                            let key = ((g.size * 100.0) as u32, g.bold, g.underline, g.face);
                            let font = match fonts.iter().find(|(k, _)| *k == key) {
                                Some((_, f)) => *f,
                                None => {
                                    let (name, family) = match g.face {
                                        Face::Fixed => (&faces[0], FIXED_PITCH | FF_MODERN),
                                        Face::Proportional => (&faces[1], VARIABLE_PITCH | FF_ROMAN),
                                    };
                                    let f = CreateFontW(-(g.size * ly / 72.0) as i32, 0, 0, 0, if g.bold { FW_BOLD } else { FW_NORMAL } as i32, 0, g.underline as u32, 0, ANSI_CHARSET as u32, 0, 0, 0, family as u32, name.as_ptr());
                                    fonts.push((key, f));
                                    f
                                }
                            };
                            let prev = SelectObject(dc, font as _);
                            if old.is_null() {
                                old = prev;
                            }
                            let w: Vec<u16> = g.ch.to_string().encode_utf16().collect();
                            TextOutW(dc, (g.x / 72.0 * lx - ox) as i32, (g.y / 72.0 * ly - oy) as i32, w.as_ptr(), w.len() as i32);
                        }
                        if !old.is_null() {
                            SelectObject(dc, old);
                        }
                        for (_, f) in fonts {
                            DeleteObject(f as _);
                        }
                        SetTextAlign(dc, TA_TOP | TA_LEFT);
                    }
                    Page::Text { lines, cpi, lpi } => {
                        let size = 72.0 / (cpi * 0.6);
                        let face = wide("Courier New");
                        let font = CreateFontW(-(size * ly / 72.0) as i32, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, ANSI_CHARSET as u32, 0, 0, 0, (FIXED_PITCH | FF_MODERN) as u32, face.as_ptr());
                        let old = SelectObject(dc, font as _);
                        let lead = ly / lpi;
                        for (k, line) in lines.iter().enumerate() {
                            let w: Vec<u16> = line.encode_utf16().collect();
                            TextOutW(dc, (0.25 * lx - ox) as i32, (k as f32 * lead - oy) as i32, w.as_ptr(), w.len() as i32);
                        }
                        SelectObject(dc, old);
                        DeleteObject(font as _);
                    }
                }
                if EndPage(dc) <= 0 {
                    ok = false;
                    break;
                }
            }
            if ok {
                EndDoc(dc);
            } else {
                AbortDoc(dc);
            }
            DeleteDC(dc);
            if !pd.hDevMode.is_null() {
                GlobalFree(pd.hDevMode);
            }
            if !pd.hDevNames.is_null() {
                GlobalFree(pd.hDevNames);
            }
            if ok {
                format!("Printed \"{}\"", job.title)
            } else {
                format!("Printing \"{}\" failed", job.title)
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use crate::host::print::Job;

    pub fn present(job: &Job) -> String {
        match crate::host::print::save_to_desktop(job) {
            Ok(p) => format!("Printed \"{}\" to {}", job.title, p.display()),
            Err(e) => format!("Printing \"{}\" failed: {e}", job.title),
        }
    }
}
