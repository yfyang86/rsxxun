//! Debug: dump what the xls picture walker sees in a Workbook stream.
//!
//!     cargo run --release --example xls_pictures_dump -- <file.xls>

fn main() {
    let path = std::env::args().nth(1).expect("usage: xls_pictures_dump <file.xls>");
    let bytes = std::fs::read(&path).unwrap();
    let mut cfb = office_oxide::cfb::CfbReader::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
    let name = if cfb.has_stream("Workbook") { "Workbook" } else { "Book" };
    let stream = cfb.open_stream(name).unwrap();
    println!("stream {name}: {} bytes", stream.len());

    // Record histogram by type, with depth tracking like the walker.
    let mut pos = 0usize;
    let mut depth = 0usize;
    let mut hist: std::collections::BTreeMap<(usize, u16), usize> = Default::default();
    let mut bofs = Vec::new();
    while let Some(h) = stream.get(pos..pos + 4) {
        let kind = u16::from_le_bytes([h[0], h[1]]);
        let len = u16::from_le_bytes([h[2], h[3]]) as usize;
        let Some(payload) = stream.get(pos + 4..pos + 4 + len) else { break };
        if kind == 0x0809 {
            depth += 1;
            let vers = u16::from_le_bytes([payload[0], payload[1]]);
            let dt = u16::from_le_bytes([payload[2], payload[3]]);
            bofs.push((pos, depth, vers, dt));
        } else if kind == 0x000A {
            depth = depth.saturating_sub(1);
        }
        *hist.entry((depth, kind)).or_default() += 1;
        pos += 4 + len;
    }
    println!("BOFs (pos, depth, vers, dt): {:?}", &bofs[..bofs.len().min(12)]);
    for ((d, k), n) in hist {
        if matches!(k, 0x00EC | 0x00EB | 0x003C | 0x0809 | 0x000A | 0x005D | 0x001C) {
            println!("  depth {d} record 0x{k:04X}: {n}");
        }
    }
    // The globals drawing: top-level OfficeArt records.
    let r = xxun::pipeline::xls_pictures::pictures(&stream);
    println!("walker: placed {} unplaced {} unsupported {}", r.placed.len(), r.unplaced, r.unsupported);
    println!("oxide blips: {}", office_oxide::Document::open(&path).unwrap().as_xls().unwrap().images().len());
}
