//! Dump what the legacy-ppt reader sees, as JSON, for the fidelity audit.
//!
//!     cargo run --release --example ppt_source_dump -- <manifest> > sources.json
//!
//! One object per deck: slide count, picture count, and the text lines of
//! each slide. The audit script (`benchmarks/ppt_verify.py`) compares this
//! against the generated .pptx files using python-pptx — a reader that
//! shares no code with the converter.

fn main() {
    let manifest = std::env::args().nth(1).expect("usage: ppt_source_dump <manifest>");
    let mut out = Vec::new();
    for path in std::fs::read_to_string(&manifest).unwrap().lines().filter(|l| !l.trim().is_empty()) {
        let entry = match office_oxide::Document::open(path) {
            Ok(doc) => match doc.as_ppt() {
                Some(ppt) => serde_json::json!({
                    "file": path,
                    "slides": ppt.slides.len(),
                    "images": ppt.images().len(),
                    "warnings": ppt.warnings().len(),
                    "pictures_per_slide": ppt.slides.iter().map(|s| s.image_refs.len()).collect::<Vec<usize>>(),
                    "tables_per_slide": ppt.slides.iter().map(|s| s.tables.len()).collect::<Vec<usize>>(),
                    "texts": ppt.slides.iter().map(|s| s.text_runs.iter()
                        .filter(|r| !r.text.trim().is_empty())
                        .map(|r| serde_json::json!([format!("{:?}", r.text_type), r.text.clone()]))
                        .collect::<Vec<serde_json::Value>>()).collect::<Vec<Vec<serde_json::Value>>>(),
                }),
                None => serde_json::json!({ "file": path, "error": "not a ppt" }),
            },
            Err(e) => serde_json::json!({ "file": path, "error": format!("{e}") }),
        };
        out.push(entry);
    }
    println!("{}", serde_json::to_string(&out).unwrap());
}
