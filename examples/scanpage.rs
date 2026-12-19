//! Place a page on the scanner glass the way File > Scanner > Place Page does,
//! and report its size: `cargo run --example scanpage FILE`.
fn main() {
    let path = std::env::args().nth(1).expect("usage: scanpage FILE");
    match dunnock::host::scan::load(std::path::Path::new(&path)) {
        Ok(p) => {
            let (w, h) = p.inches();
            let black = (0..p.height).flat_map(|y| (0..p.width).map(move |x| (x, y))).filter(|&(x, y)| p.black(x, y)).count();
            println!("{}: {} x {} px, {w:.2} x {h:.2} in, {black} black pixels", p.name, p.width, p.height);
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
