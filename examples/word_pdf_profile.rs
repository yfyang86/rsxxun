//! Where the time of a laid-out Word PDF goes: reading, layout, export —
//! and what the export's options cost. `word_pdf_profile FILE [N]`.
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("a .doc or .docx");
    let n: usize = args.next().and_then(|v| v.parse().ok()).unwrap_or(200);
    let bytes = std::fs::read(&path).expect("read");
    let read = |bytes: &[u8]| {
        if bytes.starts_with(b"\xD0\xCF\x11\xE0") { wordcraft_docbin::read(bytes).expect("a Word file") } else { wordcraft_docx::read(bytes).expect("a Word file") }
    };
    let time = |what: &str, f: &mut dyn FnMut()| {
        f();
        let start = Instant::now();
        for _ in 0..n {
            f();
        }
        println!("{what:<34} {:>7.3} ms a file", start.elapsed().as_secs_f64() * 1000.0 / n as f64);
    };
    time("read", &mut || {
        std::hint::black_box(read(&bytes));
    });
    let doc = read(&bytes);
    let options = wordcraft_pdf::PdfOptions::default();
    time("layout", &mut || {
        std::hint::black_box(wordcraft_layout::layout(&doc, &mut wordcraft_layout::LayoutCache::new(), &options.layout_options()));
    });
    let layout = wordcraft_layout::layout(&doc, &mut wordcraft_layout::LayoutCache::new(), &options.layout_options());
    let export = |what: &str, options: wordcraft_pdf::PdfOptions| {
        time(what, &mut || {
            std::hint::black_box(wordcraft_pdf::export_layout(&doc, &layout, &options).expect("a PDF").len());
        });
        println!("{:<34} {:>7} bytes", "", wordcraft_pdf::export_layout(&doc, &layout, &options).map(|pdf| pdf.len()).unwrap_or(0));
    };
    export("export, as xxun does", wordcraft_pdf::PdfOptions::default());
    export("export, not tagged", wordcraft_pdf::PdfOptions { tagged: false, ..Default::default() });
    export("export, not compressed", wordcraft_pdf::PdfOptions { compress: false, ..Default::default() });
    export("export, no links", wordcraft_pdf::PdfOptions { links: false, ..Default::default() });
    export("export, none of the three", wordcraft_pdf::PdfOptions { tagged: false, compress: false, links: false, ..Default::default() });
}
