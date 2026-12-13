//! Host-side framebuffer shared by the machines and the front ends.

pub const WHITE: u32 = 0x00ff_ffff;
pub const BLACK: u32 = 0x0000_0000;

/// One MSB-first monochrome byte expanded to opaque-screen RGB values.
/// The caller can complement the byte for black ink on white paper.
pub(crate) static MONO: [[u32; 8]; 256] = {
    let mut pixels = [[BLACK; 8]; 256];
    let mut byte = 0;
    while byte < 256 {
        let mut bit = 0;
        while bit < 8 {
            if byte & (0x80 >> bit) != 0 {
                pixels[byte][bit] = WHITE;
            }
            bit += 1;
        }
        byte += 1;
    }
    pixels
};

pub struct Framebuffer {
    pub width: usize,
    pub height: usize,
    /// 0x00RRGGBB pixels, row-major.
    pub pixels: Vec<u32>,
    /// Incremented at every vertical sync; front ends redraw when it changes.
    pub frames: u64,
}

impl Framebuffer {
    pub fn new(width: usize, height: usize) -> Framebuffer {
        Framebuffer { width, height, pixels: vec![BLACK; width * height], frames: 0 }
    }

    pub fn clear(&mut self) {
        self.pixels.iter_mut().for_each(|p| *p = BLACK);
    }

    /// Draw a row of 1-bit pixels, MSB first in each word.  A set bit is black
    /// unless `invert` (the Xerox convention: 1 = black ink on white paper).
    pub fn draw_words(&mut self, y: usize, x0: usize, words: &[u16], invert: bool) {
        if y >= self.height {
            return;
        }
        let row = &mut self.pixels[y * self.width..(y + 1) * self.width];
        let Some(dst) = row.get_mut(x0..) else { return };
        let xor = if invert { 0 } else { 0xffff };
        for (pixels, word) in dst.chunks_mut(16).zip(words) {
            let [hi, lo] = (word ^ xor).to_be_bytes();
            if pixels.len() == 16 {
                pixels[..8].copy_from_slice(&MONO[hi as usize]);
                pixels[8..].copy_from_slice(&MONO[lo as usize]);
            } else {
                for (part, byte) in pixels.chunks_mut(8).zip([hi, lo]) {
                    part.copy_from_slice(&MONO[byte as usize][..part.len()]);
                }
            }
        }
    }

    /// Write the framebuffer as a binary PPM (used by the headless runner).
    pub fn to_ppm(&self) -> Vec<u8> {
        let mut out = format!("P6\n{} {}\n255\n", self.width, self.height).into_bytes();
        out.reserve(self.width * self.height * 3);
        for &p in &self.pixels {
            out.push((p >> 16) as u8);
            out.push((p >> 8) as u8);
            out.push(p as u8);
        }
        out
    }

    /// Write the framebuffer as an uncompressed PNG (no external crates).
    pub fn to_png(&self) -> Vec<u8> {
        let mut raw = Vec::with_capacity((self.width * 3 + 1) * self.height);
        for y in 0..self.height {
            raw.push(0);
            for &p in &self.pixels[y * self.width..(y + 1) * self.width] {
                raw.push((p >> 16) as u8);
                raw.push((p >> 8) as u8);
                raw.push(p as u8);
            }
        }
        png_encode(self.width as u32, self.height as u32, &raw)
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut c: u32 = 0xffff_ffff;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

fn png_encode(w: u32, h: u32, raw: &[u8]) -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut c = Vec::with_capacity(4 + data.len());
        c.extend_from_slice(kind);
        c.extend_from_slice(data);
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc32(&c).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    // zlib stream of stored (uncompressed) deflate blocks
    let mut z = vec![0x78, 0x01];
    let mut pos = 0;
    while pos < raw.len() || raw.is_empty() {
        let n = (raw.len() - pos).min(65535);
        let last = pos + n >= raw.len();
        z.push(last as u8);
        z.extend_from_slice(&(n as u16).to_le_bytes());
        z.extend_from_slice(&(!(n as u16)).to_le_bytes());
        z.extend_from_slice(&raw[pos..pos + n]);
        pos += n;
        if raw.is_empty() {
            break;
        }
    }
    z.extend_from_slice(&adler32(raw).to_be_bytes());
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}
