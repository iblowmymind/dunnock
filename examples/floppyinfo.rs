//! Print a summary of floppy images (format check).
fn main() {
    for p in std::env::args().skip(1) {
        match dunnock::host::media::floppy::FloppyImage::load(std::path::Path::new(&p)) {
            Ok(img) => {
                let mut tracks = 0; let mut sectors = 0; let mut errs = 0; let mut sizes = std::collections::BTreeSet::new(); let mut spt = std::collections::BTreeSet::new();
                for c in 0..img.cylinders() { for h in 0..2 { if let Some(t) = img.track(c, h) { tracks += 1; spt.insert(t.sectors.len()); for s in &t.sectors { sectors += 1; sizes.insert(s.data.len()); if s.crc_error { errs += 1; } } } } }
                println!("{p}: cyl={} ds={} tracks={tracks} sectors={sectors} sizes={sizes:?} spt={spt:?} errs={errs}", img.cylinders(), img.double_sided());
            }
            Err(e) => println!("{p}: ERROR {e}"),
        }
    }
}
