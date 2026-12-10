//! Prints the fields of a Word 97-2003 file as wordcraft's reader hands
//! them over — the instruction and the result, control characters shown —
//! and the paragraphs around each: a table of contents is one field object
//! after the empty paragraphs of its entries.
use wordcraft_doc::InlineObject;

fn main() {
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).expect("read");
        let doc = wordcraft_docbin::read(&bytes).expect("a Word file");
        for (i, block) in doc.body.iter().enumerate() {
            let Some(para) = block.as_para() else { continue };
            for object in &para.objects {
                if let InlineObject::Field { instr, result, .. } = object {
                    let lines = result.matches('\n').count();
                    println!("paragraph {i}: field {:?}, {lines} line(s), result {:?}", instr.chars().take(60).collect::<String>(), result.chars().take(120).collect::<String>());
                    for j in i.saturating_sub(lines + 2)..=i {
                        let shown = doc.body[j].as_para().map(|p| format!("{:?} ({} object(s))", p.text.chars().take(40).collect::<String>(), p.objects.len()));
                        println!("   {j}: {}", shown.unwrap_or_else(|| "a table".into()));
                    }
                }
            }
        }
    }
}
