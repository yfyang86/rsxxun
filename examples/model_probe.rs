//! Debug probe: print a document's inline model around a keyword.
fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap();
    let needle = args.next().unwrap_or_default();
    let bytes = std::fs::read(&path).unwrap();
    let doc = anydoc::to_document(&bytes, anydoc::Format::from_path(std::path::Path::new(&path)))
        .unwrap();
    for b in &doc.blocks {
        let inlines: &Vec<anydoc::model::Inline> = match b {
            anydoc::model::Block::Paragraph(i) => i,
            anydoc::model::Block::List(l) => {
                for item in &l.items {
                    for ib in &item.blocks {
                        if let anydoc::model::Block::Paragraph(i) = ib {
                            dump_if(i, &needle);
                        }
                    }
                }
                continue;
            }
            _ => continue,
        };
        dump_if(inlines, &needle);
    }
}

fn dump_if(inlines: &[anydoc::model::Inline], needle: &str) {
    let plain = anydoc::model::inlines_to_plain_text(inlines);
    if plain.contains(needle) {
        for i in inlines {
            println!("{i:?}");
        }
        println!("---");
    }
}
