//! Debug aid: print the typst source generated for one input document.
//!
//!     cargo run --example dump_typst -- file.docx [verbatim] [compile]

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: dump_typst <file> [verbatim] [compile]");
    // Direct .typ compilation for debugging generated markup.
    if path.ends_with(".typ") {
        let src = std::fs::read_to_string(&path).unwrap();
        let env = xxun::pipeline::to_pdf::TypstEnv::shared();
        match env.compile_to_pdf(src, Default::default()) {
            Ok(pdf) => eprintln!("OK: {} bytes", pdf.len()),
            Err(e) => eprintln!("COMPILE ERROR: {e:#}"),
        }
        return;
    }
    let verbatim = args.next().as_deref() == Some("verbatim");
    let compile = std::env::args().any(|a| a == "compile");
    let bytes = std::fs::read(&path).unwrap();
    let doc = match anydoc::to_document(
        &bytes,
        anydoc::Format::from_path(std::path::Path::new(&path)),
    ) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("PARSE ERROR: {e:?}");
            std::process::exit(3);
        }
    };
    let used = xxun::render::gfm::collect_assets(&doc);
    let names: std::collections::HashMap<_, _> = used
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let mt = doc.assets.get(id.0).map(|a| a.media_type.as_str()).unwrap_or("bin");
            (*id, xxun::naming::media_file_name(i + 1, mt))
        })
        .collect();
    let rendered = xxun::render::typst_gen::render(&doc, &names, verbatim);
    if compile {
        let mut files = std::collections::HashMap::new();
        for (v, id) in &rendered.assets {
            if let Some(a) = doc.assets.get(id.0) {
                files.insert(v.clone(), a.bytes.clone());
            }
        }
        let env = xxun::pipeline::to_pdf::TypstEnv::shared();
        match env.compile_to_pdf(rendered.source.clone(), files) {
            Ok(pdf) => eprintln!("OK: {} bytes", pdf.len()),
            Err(e) => eprintln!("COMPILE ERROR: {e:#}"),
        }
    }
    print!("{}", rendered.source);
}
