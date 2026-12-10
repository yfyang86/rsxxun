//! The decoders xxun's readers use for the East Asian Windows code pages
//! (`encoding_rs`, by the names `craft-codepage` gives it) against the
//! tables Microsoft published for those code pages
//! (`tests/fixtures/codepages/`, from unicode.org): every byte sequence a
//! table lists, decoded, must give the table's character — or be one of
//! the differences counted and explained here. What Word wrote in a
//! Word 6.0/95 file, it wrote in these code pages (Sprints/S32).

use std::path::PathBuf;

/// (bytes, the table's code point) for every line of a mapping table that
/// maps to a character.
fn table(name: &str) -> Vec<(Vec<u8>, char)> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codepages").join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let hex = |field: &str| u32::from_str_radix(field.trim().trim_start_matches("0x"), 16).ok();
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let (bytes, code) = (hex(fields.next()?)?, hex(fields.next()?)?);
            let bytes = if bytes > 0xFF { vec![(bytes >> 8) as u8, bytes as u8] } else { vec![bytes as u8] };
            Some((bytes, char::from_u32(code)?))
        })
        .collect()
}

/// The entries of `name` the decoder of `label` reads otherwise:
/// (bytes, the table's character, what the decoder gave).
fn differences(name: &str, label: &str) -> (usize, Vec<(Vec<u8>, char, String)>) {
    let encoding = encoding_rs::Encoding::for_label(label.as_bytes()).expect(label);
    let entries = table(name);
    let wrong = entries
        .iter()
        .filter_map(|(bytes, expected)| {
            let (decoded, _) = encoding.decode_without_bom_handling(bytes);
            (decoded.chars().eq(std::iter::once(*expected))).then_some(()).map_or_else(|| Some((bytes.clone(), *expected, decoded.into_owned())), |_| None)
        })
        .collect();
    (entries.len(), wrong)
}

#[test]
fn the_decoders_agree_with_microsofts_tables() {
    // Shift-JIS, GBK and UHC: every entry, 47,011 of them.
    for (name, label, entries) in [("CP932.TXT", "shift_jis", 7915), ("CP936.TXT", "gbk", 21920), ("CP949.TXT", "euc-kr", 17176)] {
        let (all, wrong) = differences(name, label);
        assert_eq!(all, entries, "{name}: the table as fetched");
        assert!(wrong.is_empty(), "{name} as {label}: {:02X?}", wrong.iter().take(5).collect::<Vec<_>>());
    }
    // Big5: one entry of 13,631. Windows reads F9 FE as U+2593, a shaded
    // block; the web's Big5 as U+FFED, a half-width black square. The
    // reader of Word 6.0/95 text gives Windows' (crates/xxun-docbin,
    // `multibyte_char`): a new difference here is a new exception there.
    let (all, wrong) = differences("CP950.TXT", "big5");
    assert_eq!(all, 13631);
    assert_eq!(wrong, [(vec![0xF9, 0xFE], '\u{2593}', "\u{FFED}".to_string())]);
}
