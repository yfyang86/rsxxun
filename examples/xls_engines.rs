//! Engine shootout for xls -> xlsx: office_oxide (IR round-trip) vs rxls
//! (typed model round-trip). For one real workbook it converts with both
//! engines and reports what survives, read straight from the output package.
//!
//!     cargo run --release --example xls_engines -- <file.xls> [out-dir]

use std::io::Read;

#[derive(Default, Debug)]
struct ZipStats {
    sheets: usize,
    formulas: usize,
    num_fmts: usize,
    fonts: usize,
    fills: usize,
    cell_xfs: usize,
    merges: usize,
    col_defs: usize,
    row_heights: usize,
    drawings: usize,
    media: usize,
    comments: usize,
    data_validations: usize,
    conditional: usize,
    defined_names: usize,
}

fn count(xml: &str, needle: &str) -> usize {
    xml.matches(needle).count()
}

fn zip_stats(path: &std::path::Path) -> ZipStats {
    let mut s = ZipStats::default();
    let file = std::fs::File::open(path).unwrap();
    let mut zip = zip::ZipArchive::new(file).unwrap();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap_or_default().to_string();
        if name.contains("/media/") {
            s.media += 1;
            continue;
        }
        if name.contains("/drawings/drawing") && name.ends_with(".xml") {
            s.drawings += 1;
        }
        if name.ends_with(".xml") {
            let mut xml = String::new();
            f.read_to_string(&mut xml).unwrap();
            if name.contains("/worksheets/sheet") {
                s.sheets += 1;
                s.formulas += count(&xml, "<f>") + count(&xml, "<f ");
                s.merges += count(&xml, "<mergeCell ");
                s.col_defs += count(&xml, "<col ");
                s.row_heights += count(&xml, "ht=");
                s.comments += count(&xml, "<comment ");
                s.data_validations += count(&xml, "<dataValidation ");
                s.conditional += count(&xml, "<cfRule ");
            } else if name.ends_with("styles.xml") {
                s.num_fmts += count(&xml, "<numFmt ");
                s.fonts += count(&xml, "<font>");
                s.fonts += count(&xml, "<font ");
                s.fills += count(&xml, "<fill>");
                s.cell_xfs += count(&xml, "<xf ");
            } else if name.ends_with("workbook.xml") {
                s.defined_names += count(&xml, "<definedName ");
            }
        }
    }
    s
}

fn print_row(label: &str, s: &ZipStats) {
    println!(
        "{:<16}{}",
        label,
        format_args!(
            "sheets {:>3} | formulas {:>4} | numFmts {:>3} | fonts {:>3} | fills {:>3} | xf {:>3} | merges {:>4} | cols {:>4} | rows {:>5} | draw {:>3} | media {:>3} | cmt {:>3} | dv {:>3} | cf {:>3} | names {:>3}",
            s.sheets, s.formulas, s.num_fmts, s.fonts, s.fills, s.cell_xfs, s.merges,
            s.col_defs, s.row_heights, s.drawings, s.media, s.comments,
            s.data_validations, s.conditional, s.defined_names
        )
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let input = args.next().expect("usage: xls_engines <file.xls> [out-dir]");
    let out_dir = args.next().unwrap_or_else(|| "/tmp/xls-engines".into());
    std::fs::create_dir_all(&out_dir).unwrap();
    let path = std::path::Path::new(&input);
    let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
    println!("file: {}", path.file_name().unwrap().to_string_lossy());

    // ---- rxls ---------------------------------------------------------------
    let t = std::time::Instant::now();
    match rxls::Workbook::open(&std::fs::read(path).unwrap()) {
        Ok(wb) => {
            let mut formulas = 0usize;
            let mut cells = 0usize;
            let mut merges = 0usize;
            let mut images = 0usize;
            for sh in &wb.sheets {
                for (_, _, c) in sh.cells() {
                    cells += 1;
                    if matches!(c, rxls::Cell::Formula { .. }) {
                        formulas += 1;
                    }
                }
                merges += sh.merged_ranges().len();
                images += sh.images().len();
            }
            let out = std::path::Path::new(&out_dir).join(format!("{stem}.rxls.xlsx"));
            match wb.to_xlsx_checked() {
                Ok(bytes) => {
                    std::fs::write(&out, &bytes).unwrap();
                    println!(
                        "rxls   : {} sheets, {cells} cells, {formulas} formulas, {merges} merges, {images} images -> {} bytes in {:.0} ms",
                        wb.sheets.len(), bytes.len(), t.elapsed().as_secs_f64() * 1000.0
                    );
                    print_row("  out:", &zip_stats(&out));
                }
                Err(e) => println!("rxls   : WRITE FAILED: {e}"),
            }
        }
        Err(e) => println!("rxls   : OPEN FAILED: {e:?}"),
    }

    // ---- office_oxide -------------------------------------------------------
    let t = std::time::Instant::now();
    match office_oxide::Document::open(path) {
        Ok(doc) => {
            let out = std::path::Path::new(&out_dir).join(format!("{stem}.oxide.xlsx"));
            match doc.save_as(&out) {
                Ok(()) => {
                    println!(
                        "oxide  : -> {} bytes in {:.0} ms",
                        std::fs::metadata(&out).unwrap().len(),
                        t.elapsed().as_secs_f64() * 1000.0
                    );
                    print_row("  out:", &zip_stats(&out));
                }
                Err(e) => println!("oxide  : SAVE FAILED: {e}"),
            }
        }
        Err(e) => println!("oxide  : OPEN FAILED: {e}"),
    }
}
