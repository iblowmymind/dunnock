//! Render a byte stream for a Xerox 4045 in Diablo 630 emulation to a PDF,
//! as `[serial] dce = 4045` would print it: `cargo run --example diablo2pdf IN OUT.pdf`.
fn main() {
    let mut args = std::env::args().skip(1);
    let (input, out) = (args.next().expect("usage: diablo2pdf IN OUT.pdf"), args.next().expect("usage: diablo2pdf IN OUT.pdf"));
    let data = std::fs::read(&input).expect("read input");
    let mut p = dunnock::host::print::diablo::DiabloPrinter::new("4045", dunnock::host::print::Paper::LETTER);
    p.write(&data);
    let job = p.take_job().expect("nothing printed");
    std::fs::write(&out, job.to_pdf()).expect("write PDF");
    println!("{} page(s) -> {out}", job.pages.len());
}
