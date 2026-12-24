//! The scanner's glass: the page the 6085's SPO scanner (a 7650 Pro Imager)
//! would scan. The user places a page from the File menu; it is kept as a
//! 300 dpi bilevel image for the scanner to read.
//!
//! Sources: a PDF (its first page, rasterized by poppler's `pdftoppm`, or by
//! `sips` on macOS), or a PBM, PGM or uncompressed BMP image.

use std::path::Path;
use std::sync::Mutex;

/// The scanner's resolution.
pub const DPI: u32 = 300;

/// A page on the glass: rows of `(width + 7) / 8` bytes, most significant
/// bit first, 1 = black.
#[derive(Clone, Debug)]
pub struct ScanPage {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub bits: Vec<u8>,
}

impl ScanPage {
    /// The page size in inches.
    pub fn inches(&self) -> (f32, f32) {
        (self.width as f32 / DPI as f32, self.height as f32 / DPI as f32)
    }

    pub fn black(&self, x: u32, y: u32) -> bool {
        let stride = self.width.div_ceil(8) as usize;
        self.bits[y as usize * stride + (x / 8) as usize] & (0x80 >> (x % 8)) != 0
    }
}

/// One scanner's glass, shared between the machine that scans it and the
/// window that puts pages on it.
#[derive(Debug, Default)]
pub struct Glass(Mutex<Option<ScanPage>>);

impl Glass {
    /// Place a page on the glass (None removes it).
    pub fn place(&self, page: Option<ScanPage>) {
        *self.0.lock().unwrap() = page;
    }

    /// The page on the glass.
    pub fn page(&self) -> Option<ScanPage> {
        self.0.lock().unwrap().clone()
    }
}

/// Load the page in `path`.
pub fn load(path: &Path) -> Result<ScanPage, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let gray = if ext == "pdf" {
        rasterize_pdf(path)?
    } else {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        decode_image(&data)?
    };
    Ok(threshold(name, gray))
}

/// The longest side an image may have, in pixels: several times the
/// glass.  A header that claims more is a damaged or hostile file, and
/// would otherwise have the loader ask for all the memory there is.
const MAX_SIDE: u32 = 20_000;

fn sized(width: u32, height: u32) -> Result<(), String> {
    if (1..=MAX_SIDE).contains(&width) && (1..=MAX_SIDE).contains(&height) {
        Ok(())
    } else {
        Err(format!("an image of {width} x {height} pixels cannot be placed"))
    }
}

/// An 8-bit grey image (0 = black).
struct Gray {
    width: u32,
    height: u32,
    px: Vec<u8>,
}

fn threshold(name: String, g: Gray) -> ScanPage {
    let stride = g.width.div_ceil(8) as usize;
    let mut bits = vec![0u8; stride * g.height as usize];
    for y in 0..g.height as usize {
        for x in 0..g.width as usize {
            if g.px[y * g.width as usize + x] < 128 {
                bits[y * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    ScanPage { name, width: g.width, height: g.height, bits }
}

/// Windows' process creation flag for a console program without a window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The first page of a PDF as a grey image at the scanner's resolution.
fn rasterize_pdf(path: &Path) -> Result<Gray, String> {
    let dir = std::env::temp_dir().join(format!("dunnock-scan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let result = (|| {
        let prefix = dir.join("page");
        let mut poppler = std::process::Command::new("pdftoppm");
        // Dunnock has no console to share, so Windows would open one for it.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut poppler, CREATE_NO_WINDOW);
        let poppler = poppler
            .args(["-r", &DPI.to_string(), "-f", "1", "-l", "1", "-gray", "-singlefile"])
            .arg(path)
            .arg(&prefix)
            .status();
        if matches!(poppler, Ok(s) if s.success()) {
            return decode_image(&std::fs::read(prefix.with_extension("pgm")).map_err(|e| e.to_string())?);
        }
        if cfg!(target_os = "macos") {
            // sips renders at 72 dpi; scale the long side to letter/A4 at 300 dpi.
            let out = dir.join("page.bmp");
            let ok = std::process::Command::new("sips")
                .args(["-s", "format", "bmp", "-Z", "3508"])
                .arg(path)
                .arg("--out")
                .arg(&out)
                .stdout(std::process::Stdio::null())
                .status();
            if matches!(ok, Ok(s) if s.success()) {
                return decode_image(&std::fs::read(&out).map_err(|e| e.to_string())?);
            }
        }
        Err("no PDF renderer found: install poppler (pdftoppm), or place a PBM, PGM or BMP image".to_string())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn decode_image(d: &[u8]) -> Result<Gray, String> {
    if d.starts_with(b"BM") {
        return decode_bmp(d);
    }
    if d.len() > 2 && d[0] == b'P' && matches!(d[1], b'1' | b'2' | b'4' | b'5') {
        return decode_pnm(d);
    }
    Err("not a PDF, PBM, PGM or BMP file".into())
}

/// Netpbm: P1/P4 bitmaps, P2/P5 greymaps.
fn decode_pnm(d: &[u8]) -> Result<Gray, String> {
    let kind = d[1];
    let mut pos = 2;
    let next = |pos: &mut usize| -> Result<u32, String> {
        loop {
            while *pos < d.len() && d[*pos].is_ascii_whitespace() {
                *pos += 1;
            }
            if *pos < d.len() && d[*pos] == b'#' {
                while *pos < d.len() && d[*pos] != b'\n' {
                    *pos += 1;
                }
                continue;
            }
            break;
        }
        let start = *pos;
        while *pos < d.len() && d[*pos].is_ascii_digit() {
            *pos += 1;
        }
        std::str::from_utf8(&d[start..*pos]).ok().and_then(|s| s.parse().ok()).ok_or_else(|| "bad PNM header".to_string())
    };
    let width = next(&mut pos)?;
    let height = next(&mut pos)?;
    let max = if matches!(kind, b'2' | b'5') { next(&mut pos)?.clamp(1, 65535) } else { 1 };
    sized(width, height)?;
    let n = (width as usize) * (height as usize);
    let mut px = Vec::with_capacity(n);
    match kind {
        b'4' => {
            pos += 1;
            let stride = width.div_ceil(8) as usize;
            let raw = d.get(pos..pos + stride * height as usize).ok_or("short PBM")?;
            for y in 0..height as usize {
                for x in 0..width as usize {
                    px.push(if raw[y * stride + x / 8] & (0x80 >> (x % 8)) != 0 { 0 } else { 255 });
                }
            }
        }
        b'5' => {
            pos += 1;
            if max > 255 {
                let raw = d.get(pos..pos + 2 * n).ok_or("short PGM")?;
                px.extend(raw.chunks(2).map(|c| (((u16::from_be_bytes([c[0], c[1]]) as u32).min(max) * 255) / max) as u8));
            } else {
                let raw = d.get(pos..pos + n).ok_or("short PGM")?;
                px.extend(raw.iter().map(|&v| (((v as u32).min(max) * 255) / max) as u8));
            }
        }
        _ => {
            for _ in 0..n {
                let v = next(&mut pos)?;
                px.push(if kind == b'1' { if v != 0 { 0 } else { 255 } } else { ((v.min(max) * 255) / max) as u8 });
            }
        }
    }
    Ok(Gray { width, height, px })
}

/// Uncompressed BMP (1, 8, 24 or 32 bits per pixel).
fn decode_bmp(d: &[u8]) -> Result<Gray, String> {
    let u32_at = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or("short BMP");
    let u16_at = |o: usize| d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or("short BMP");
    let off = u32_at(10)? as usize;
    let hdr = u32_at(14)? as usize;
    let width = u32_at(18)? as i32;
    let h = u32_at(22)? as i32;
    let bpp = u16_at(28)?;
    let compression = u32_at(30)?;
    if width <= 0 || h == 0 || !(compression == 0 || compression == 3) {
        return Err("unsupported BMP".into());
    }
    let (height, top_down) = (h.unsigned_abs(), h < 0);
    sized(width as u32, height)?;
    if !matches!(bpp, 1 | 8 | 24 | 32) {
        return Err(format!("unsupported BMP depth {bpp}"));
    }
    let palette: Vec<u8> = if bpp <= 8 {
        let n = match u32_at(46)? {
            0 => 1usize << bpp,
            c => (c as usize).min(256),
        };
        (0..n).map(|i| {
            let p = 14 + hdr + 4 * i;
            d.get(p..p + 3).map(|c| ((c[0] as u32 + c[1] as u32 + c[2] as u32) / 3) as u8).unwrap_or(0)
        })
        .collect()
    } else {
        Vec::new()
    };
    let stride = (width as usize * bpp as usize).div_ceil(32) * 4;
    let mut px = vec![255u8; width as usize * height as usize];
    for row in 0..height as usize {
        let src = off + stride * if top_down { row } else { height as usize - 1 - row };
        let line = d.get(src..src + stride).ok_or("short BMP")?;
        for x in 0..width as usize {
            let v = match bpp {
                1 => palette.get(((line[x / 8] >> (7 - x % 8)) & 1) as usize).copied().unwrap_or(0),
                8 => palette.get(line[x] as usize).copied().unwrap_or(0),
                _ => {
                    let b = &line[x * (bpp as usize / 8)..];
                    ((b[0] as u32 + b[1] as u32 + b[2] as u32) / 3) as u8
                }
            };
            px[row * width as usize + x] = v;
        }
    }
    Ok(Gray { width: width as u32, height, px })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_pbm_and_pgm() {
        let p = decode_image(b"P1\n# c\n3 2\n1 0 1\n0 1 0\n").unwrap();
        let s = threshold("t".into(), p);
        assert!(s.black(0, 0) && !s.black(1, 0) && s.black(2, 0) && s.black(1, 1));
        let g = decode_image(b"P5 2 1 255\n\x00\xff").unwrap();
        let s = threshold("g".into(), g);
        assert!(s.black(0, 0) && !s.black(1, 0));
    }

    /// A header claiming an enormous image must not have the loader ask for
    /// all the memory there is: that is a panic, with machines running.
    #[test]
    fn damaged_images_are_refused() {
        let mut bmp = vec![0u8; 54];
        bmp[..2].copy_from_slice(b"BM");
        bmp[10] = 54;
        bmp[14] = 40;
        bmp[18..22].copy_from_slice(&0x7fff_ffffu32.to_le_bytes());
        bmp[22..26].copy_from_slice(&0x7fff_ffffu32.to_le_bytes());
        bmp[28] = 24;
        let cases: [&[u8]; 9] = [b"P1 4000000000 4000000000 1", b"P5 99999 99999 255\n", b"P4 0 0\n", b"P2 1 1 0 9", b"P2 1 1 1 4000000000", b"P5", b"P5 2 2 255\n\x00", b"BM", &bmp];
        for case in cases {
            let _ = decode_image(case);
        }
        assert!(decode_image(cases[0]).is_err() && decode_image(&bmp).is_err());
        // Samples above the stated maximum are white, not a wrapped grey.
        assert_eq!(decode_image(b"P2 1 1 9 4000000000").unwrap().px, [255]);
    }

    #[test]
    fn loads_bmp() {
        // 2x1, 24 bpp: black, white (rows padded to 4 bytes).
        let mut d = vec![0u8; 54];
        d[0] = b'B';
        d[1] = b'M';
        d[10] = 54;
        d[14] = 40;
        d[18] = 2;
        d[22] = 1;
        d[26] = 1;
        d[28] = 24;
        d.extend_from_slice(&[0, 0, 0, 255, 255, 255, 0, 0]);
        let s = threshold("b".into(), decode_image(&d).unwrap());
        assert!(s.black(0, 0) && !s.black(1, 0));
    }
}
