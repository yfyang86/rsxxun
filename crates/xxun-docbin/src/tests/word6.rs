//! Word 6.0/95 fixtures, built in code. No public specification describes this version; these
//! build the layout observed in real files and described in `crate::word6`.

use proptest::prelude::*;

use super::{body_texts, cfb_file};
use crate::{DocbinError, read};

/// Where the text starts: right after the FIB, as in every observed file.
const TEXT_AT: u32 = 0x300;

/// One stylesheet entry as Word 6/95 stores it.
#[derive(Clone, Copy, Default)]
struct Std<'a> {
    /// The built-in style id, or 0x0FFE for a user-defined style.
    sti: u16,
    /// 1 paragraph, 2 character.
    sgc: u16,
    /// The base style's index, or 0x0FFF.
    base: u16,
    name: &'a str,
    /// Paragraph sprms (paragraph styles only).
    papx: &'a [u8],
    /// Character sprms.
    chpx: &'a [u8],
}

/// The stylesheet bytes for `styles`: the 14-byte header (count, fixed-part size 8, …), then per
/// style a size and the entry, or 0 for an empty slot.
fn stylesheet(styles: &[Option<Std>]) -> Vec<u8> {
    let mut v = vec![14u8, 0];
    for w in [styles.len() as u16, 8, 1, 0x4B, 0x0F, 0, 0] {
        v.extend_from_slice(&w.to_le_bytes());
    }
    for (istd, st) in styles.iter().enumerate() {
        let Some(st) = st else {
            v.extend_from_slice(&[0, 0]);
            continue;
        };
        let cupx: u16 = if st.sgc == 1 { 2 } else { 1 };
        let mut e = Vec::new();
        for w in [st.sti, st.sgc | st.base << 4, cupx, 0] {
            e.extend_from_slice(&w.to_le_bytes());
        }
        e.push(st.name.len() as u8);
        e.extend_from_slice(st.name.as_bytes());
        e.push(0);
        let upx = |e: &mut Vec<u8>, bytes: &[u8]| {
            if e.len() % 2 == 1 {
                e.push(0);
            }
            e.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
            e.extend_from_slice(bytes);
        };
        if st.sgc == 1 {
            let mut papx = (istd as u16).to_le_bytes().to_vec();
            papx.extend_from_slice(st.papx);
            upx(&mut e, &papx);
        }
        upx(&mut e, st.chpx);
        v.extend_from_slice(&(e.len() as u16).to_le_bytes());
        v.extend_from_slice(&e);
    }
    v
}

/// What a test Word 6.0/95 file holds. Offsets in `runs` and `pieces` are into `text`.
#[derive(Clone, Default)]
struct Doc6<'a> {
    nfib: u16,
    flags: u16,
    /// The stored 8-bit text.
    text: &'a [u8],
    /// (charset, name) per font index.
    fonts: &'a [(u8, &'a str)],
    /// The font table's entries as raw bytes instead of `fonts` (the size word is added).
    raw_fonts: Option<&'a [u8]>,
    /// Contiguous character runs (lo, hi, grpprl), all in one FKP page.
    runs: &'a [(u32, u32, &'a [u8])],
    /// Contiguous paragraph runs (lo, hi, grpprl), style 0, all in one FKP page. Each covers the
    /// paragraph whose mark lies in it.
    paras: &'a [(u32, u32, &'a [u8])],
    /// For a fast-saved file: (length, offset) per piece, in CP order.
    pieces: Option<&'a [(u32, u32)]>,
    /// Each piece's Prm (0 when absent or shorter than `pieces`).
    prms: &'a [u16],
    /// The Clx's Prc grpprls, which a Prm1 indexes.
    prcs: &'a [&'a [u8]],
    /// The FIB's character set word at 0x14.
    chse: u16,
    /// The style of each paragraph run (0, Normal, when absent or shorter than `paras`).
    para_styles: &'a [u16],
    /// The stylesheet: one entry per style index, `None` for an empty slot.
    styles: &'a [Option<Std<'a>>],
    /// The main text's length in characters, when it isn't the stored bytes' (16-bit text).
    ccp: Option<u32>,
}

fn put16(v: &mut [u8], at: usize, x: u16) {
    v[at..at + 2].copy_from_slice(&x.to_le_bytes());
}

fn put32(v: &mut [u8], at: usize, x: u32) {
    v[at..at + 4].copy_from_slice(&x.to_le_bytes());
}

/// Append one FKP page for `runs` and its bin table, and return the bin table's (fc, lcb). A
/// character page has a 1-byte entry per run and CHPXs (byte count + grpprl); a paragraph page
/// has 7-byte entries and PAPXs (word count + style 0 + grpprl padded to whole words).
fn fkp(w: &mut Vec<u8>, runs: &[(u32, u32, &[u8])], papx: bool, istds: &[u16]) -> (u32, u32) {
    let (Some(first), Some(last)) = (runs.first(), runs.last()) else { return (0, 0) };
    w.resize(w.len().div_ceil(512) * 512, 0);
    let pn = (w.len() / 512) as u16;
    let crun = runs.len();
    let entry = if papx { 7 } else { 1 };
    let mut page = [0u8; 512];
    for (k, (lo, _, _)) in runs.iter().enumerate() {
        put32(&mut page, 4 * k, TEXT_AT + lo);
    }
    put32(&mut page, 4 * crun, TEXT_AT + last.1);
    // Records from the end of the page down, each at an even offset.
    let mut top = 511usize;
    for (k, (_, _, g)) in runs.iter().enumerate() {
        let body: Vec<u8> = if papx {
            let mut b = istds.get(k).copied().unwrap_or(0).to_le_bytes().to_vec();
            b.extend_from_slice(g);
            if b.len() % 2 == 1 {
                b.push(0);
            }
            b
        } else if g.is_empty() {
            continue;
        } else {
            g.to_vec()
        };
        let at = (top - 1 - body.len()) & !1;
        page[at] = if papx { (body.len() / 2) as u8 } else { body.len() as u8 };
        page[at + 1..at + 1 + body.len()].copy_from_slice(&body);
        page[4 * (crun + 1) + entry * k] = (at / 2) as u8;
        top = at;
    }
    page[511] = crun as u8;
    w.extend_from_slice(&page);
    let mut bte = Vec::new();
    bte.extend_from_slice(&(TEXT_AT + first.0).to_le_bytes());
    bte.extend_from_slice(&(TEXT_AT + last.1).to_le_bytes());
    bte.extend_from_slice(&pn.to_le_bytes());
    let at = w.len() as u32;
    w.extend_from_slice(&bte);
    (at, bte.len() as u32)
}

/// The WordDocument stream: FIB, text, then the FKP pages, font table and piece table.
fn word_stream(d: &Doc6) -> Vec<u8> {
    let mut w = vec![0u8; TEXT_AT as usize];
    w.extend_from_slice(d.text);
    let ccp = match (d.ccp, d.pieces) {
        (Some(ccp), _) => ccp,
        (None, pieces) => match pieces {
            Some(p) => p.iter().map(|(len, _)| len).sum(),
            None => d.text.len() as u32,
        },
    };
    let mut pairs: Vec<(usize, u32, u32)> = Vec::new();
    for (pair, runs, papx) in [(12, d.runs, false), (13, d.paras, true)] {
        let (fc, lcb) = fkp(&mut w, runs, papx, d.para_styles);
        if lcb > 0 {
            pairs.push((pair, fc, lcb));
        }
    }
    if !d.styles.is_empty() {
        let st = stylesheet(d.styles);
        pairs.push((1, w.len() as u32, st.len() as u32));
        w.extend_from_slice(&st);
    }
    if !d.fonts.is_empty() || d.raw_fonts.is_some() {
        let mut ffn = vec![0u8, 0];
        ffn.extend_from_slice(d.raw_fonts.unwrap_or_default());
        for (charset, name) in d.fonts {
            let mut e = vec![0u8, 0x16, 0x90, 0x01, *charset, 0x00];
            e.extend_from_slice(name.as_bytes());
            e.push(0);
            e[0] = (e.len() - 1) as u8;
            ffn.extend_from_slice(&e);
        }
        let size = ffn.len() as u16;
        put16(&mut ffn, 0, size);
        pairs.push((15, w.len() as u32, ffn.len() as u32));
        w.extend_from_slice(&ffn);
    }
    if let Some(pieces) = d.pieces {
        let mut plc = Vec::new();
        let mut cp = 0u32;
        plc.extend_from_slice(&cp.to_le_bytes());
        for (len, _) in pieces {
            cp += len;
            plc.extend_from_slice(&cp.to_le_bytes());
        }
        for (i, (_, off)) in pieces.iter().enumerate() {
            plc.extend_from_slice(&[0, 0]);
            plc.extend_from_slice(&(TEXT_AT + off).to_le_bytes());
            plc.extend_from_slice(&d.prms.get(i).copied().unwrap_or(0).to_le_bytes());
        }
        let mut clx = Vec::new();
        for g in d.prcs {
            clx.push(0x01);
            clx.extend_from_slice(&(g.len() as u16).to_le_bytes());
            clx.extend_from_slice(g);
        }
        clx.push(0x02);
        clx.extend_from_slice(&(plc.len() as u32).to_le_bytes());
        clx.extend_from_slice(&plc);
        pairs.push((33, w.len() as u32, clx.len() as u32));
        w.extend_from_slice(&clx);
    }
    put16(&mut w, 0x00, 0xA5DC);
    put16(&mut w, 0x02, if d.nfib == 0 { 0x0065 } else { d.nfib });
    put16(&mut w, 0x06, 0x0409);
    put16(&mut w, 0x0A, d.flags | if d.pieces.is_some() { 0x0004 } else { 0 });
    put16(&mut w, 0x0C, 0x0065);
    put16(&mut w, 0x14, d.chse);
    put32(&mut w, 0x18, TEXT_AT);
    put32(&mut w, 0x1C, TEXT_AT + d.text.len() as u32);
    let len = w.len() as u32;
    put32(&mut w, 0x20, len);
    put32(&mut w, 0x34, ccp);
    for (i, fc, lcb) in pairs {
        put32(&mut w, 0x58 + i * 8, fc);
        put32(&mut w, 0x58 + i * 8 + 4, lcb);
    }
    w
}

/// A Word 6.0/95 file holding `d`: the WordDocument stream only, as the real ones have no Table
/// stream.
fn word6_file(d: &Doc6) -> Vec<u8> {
    cfb_file(&[("WordDocument", &word_stream(d))])
}

fn texts(d: &Doc6) -> Vec<String> {
    body_texts(&read(&word6_file(d)).expect("a Word 6.0/95 file opens"))
}

/// Fonts 0 (Western) and 1 (Cyrillic, charset 204), as the Russian files have.
const FONTS: &[(u8, &str)] = &[(0, "Times New Roman"), (204, "Times New Roman Cyr")];

#[test]
fn word_6_and_95_files_open_as_paragraphs() {
    for nfib in [0x0065, 0x0068] {
        let d = Doc6 { nfib, text: b"Hello\rWorld\r", ..Default::default() };
        assert_eq!(texts(&d), ["Hello", "World"], "nFib 0x{nfib:04X}");
    }
}

#[test]
fn fast_saved_text_follows_the_piece_table() {
    // Stored out of order; the pieces' fcs are plain byte offsets (Word 97 would halve them).
    let d = Doc6 { text: b"World\rHello\r", pieces: Some(&[(6, 6), (6, 0)]), ..Default::default() };
    assert_eq!(texts(&d), ["Hello", "World"]);
}

#[test]
fn fast_saved_file_without_a_piece_table_is_malformed() {
    let d = Doc6 { flags: 0x0004, text: b"Hello\r", ..Default::default() };
    assert!(matches!(read(&word6_file(&d)), Err(DocbinError::Malformed(_))));
}

#[test]
fn a_runs_font_charset_chooses_its_code_page() {
    // "Da " in font 0, then 0xC4 0xE0 ("Да" in Windows-1251) in the Cyrillic font 1.
    let text = b"Da \xC4\xE0\r";
    let runs: &[(u32, u32, &[u8])] = &[(0, 3, &[]), (3, 5, &[0x5D, 0x01, 0x00]), (5, 6, &[])];
    let d = Doc6 { text, fonts: FONTS, runs, ..Default::default() };
    assert_eq!(texts(&d), ["Da Да"]);
}

/// LOCAL CHANGE (xxun S32). Text in an East Asian code page — a font of charset 128 (Shift-JIS),
/// 134 (GBK), 136 (Big5) or 129 (UHC) — is read: a lead and a trail byte are one character, a
/// half-width katakana is one byte, and ASCII beside them is itself. It was refused before
/// ("East Asian text is not read yet"), with every Word 6.0/95 file that names such a font.
#[test]
fn east_asian_text_is_read_by_lead_and_trail_byte() {
    let cases: &[(u8, &str, &[u8], &str)] = &[
        (128, "MS Mincho", &b"\x8e\x6c\x94\xbc\x8a\xfa\x82\xcc\x94\x84\x8f\xe3\x8d\x82\xb6\xc0\xb6\xc5"[..], "四半期の売上高ｶﾀｶﾅ"),
        (134, "SimSun", &b"\xbc\xec\xd0\xde\xbc\xc7\xc2\xbc\xa3\xac\xd6\xca\xc1\xbf\xd1\xe9\xca\xd5"[..], "检修记录，质量验收"),
        (136, "MingLiU", &b"\xc0\xcb\xad\xd7\xb0\x4f\xbf\xfd\xa1\x41\xbd\xe8\xb6\x71\xc5\xe7\xa6\xac"[..], "檢修記錄，質量驗收"),
        (129, "Batang", &b"\xba\xd0\xb1\xe2\x20\xb8\xc5\xc3\xe2"[..], "분기 매출"),
    ];
    for (charset, font, bytes, expected) in cases {
        let fonts: &[(u8, &str)] = &[(0, "Times New Roman"), (*charset, font)];
        // "Q3 " in the Western font, then the East Asian text in font 1, then " 12" in font 0.
        let mut text = b"Q3 ".to_vec();
        text.extend_from_slice(bytes);
        text.extend_from_slice(b" 12\r");
        let (lo, hi) = (3u32, 3 + bytes.len() as u32);
        let runs: &[(u32, u32, &[u8])] = &[(0, lo, &[]), (lo, hi, &[0x5D, 0x01, 0x00]), (hi, hi + 4, &[])];
        let d = Doc6 { text: &text, fonts, runs, ..Default::default() };
        assert_eq!(texts(&d), [format!("Q3 {expected} 12")], "charset {charset}");
    }
    // A lead byte followed by what is no trail byte: a replacement character, and the text after
    // it is still read.
    let fonts: &[(u8, &str)] = &[(0, "Times New Roman"), (128, "MS Mincho")];
    let runs: &[(u32, u32, &[u8])] = &[(0, 4, &[0x5D, 0x01, 0x00]), (4, 7, &[])];
    let d = Doc6 { text: b"\x93\xfa\x93 ok\r", fonts, runs, ..Default::default() };
    assert_eq!(texts(&d), ["日\u{FFFD} ok"]);
    // Big5's F9 FE is what Windows' cp950 says it is, not what the web's Big5 says.
    let fonts: &[(u8, &str)] = &[(0, "Times New Roman"), (136, "MingLiU")];
    let runs: &[(u32, u32, &[u8])] = &[(0, 2, &[0x5D, 0x01, 0x00]), (2, 3, &[])];
    let d = Doc6 { text: b"\xf9\xfe\r", fonts, runs, ..Default::default() };
    assert_eq!(texts(&d), ["\u{2593}"]);
    let fonts: &[(u8, &str)] = &[(0, "Times New Roman"), (128, "MS Mincho")];
    // The same bytes in a Western font are Windows-1252 letters, as before.
    let d = Doc6 { text: b"\x93\xfa\r", fonts, runs: &[], ..Default::default() };
    assert_eq!(texts(&d).len(), 1);
}

/// LOCAL CHANGE (xxun S33). Text no font or language labels: a hint decides it, else a guess
/// from the bytes when there are enough, else Windows-1252 — and the decision is reported once.
#[test]
fn unlabelled_text_takes_the_hint_or_a_guess() {
    // One font with the ANSI charset, no language anywhere: nothing in the file says.
    let fonts: &[(u8, &str)] = &[(0, "Tms Rmn")];
    let cases: &[(u16, &[u8], &str)] = &[
        (936, &b"\xbc\xec\xd0\xde\xbc\xc7\xc2\xbc\xcf\xd4\xca\xbe\xa3\xac\xb1\xbe\xbc\xbe\xb6\xc8\xd3\xaa\xd2\xb5\xca\xd5\xc8\xeb\xcd\xac\xb1\xc8\xd4\xf6\xb3\xa4\xb0\xd9\xb7\xd6\xd6\xae\xca\xae\xb6\xfe\xa1\xa3\xd6\xca\xc1\xbf\xd1\xe9\xca\xd5\xd2\xd1\xbe\xad\xcd\xea\xb3\xc9\xa3\xac\xbc\xbc\xca\xf5\xbd\xbb\xb5\xd7\xca\xe9\xd2\xd1\xcc\xe1\xbd\xbb\xc9\xf3\xbc\xc6\xb2\xbf\xc3\xc5\xa1\xa3"[..], "检修记录显示，本季度营业收入同比增长百分之十二。质量验收已经完成，技术交底书已提交审计部门。"),
        (932, &b"\x8el\x94\xbc\x8a\xfa\x82\xcc\x94\x84\x8f\xe3\x8d\x82\x82\xcd\x91O\x94N\x93\xaf\x8a\xfa\x94\xe4\x82\xc5\x91\x9d\x89\xc1\x82\xb5\x82\xdc\x82\xb5\x82\xbd\x81B\x95i\x8e\xbf\x8c\x9f\x8d\xb8\x82\xcd\x8a\xae\x97\xb9\x82\xb5\x81A\x8bZ\x8fp\x95\xb6\x8f\x91\x82\xcd\x8a\xc4\x8d\xb8\x95\x94\x96\xe5\x82\xc9\x92\xf1\x8fo\x82\xb3\x82\xea\x82\xdc\x82\xb5\x82\xbd\x81B"[..], "四半期の売上高は前年同期比で増加しました。品質検査は完了し、技術文書は監査部門に提出されました。"),
        (950, &b"\xc0\xcb\xad\xd7\xb0O\xbf\xfd\xc5\xe3\xa5\xdc\xa1A\xa5\xbb\xa9u\xab\xd7\xc0\xe7\xb7~\xa6\xac\xa4J\xa6P\xa4\xf1\xbcW\xaa\xf8\xa6\xca\xa4\xc0\xa4\xa7\xa4Q\xa4G\xa1C\xbd\xe8\xb6q\xc5\xe7\xa6\xac\xa4w\xb8g\xa7\xb9\xa6\xa8\xa1A\xa7\xde\xb3N\xa5\xe6\xa9\xb3\xae\xd1\xa4w\xb4\xa3\xa5\xe6\xbcf\xadp\xb3\xa1\xaa\xf9\xa1C"[..], "檢修記錄顯示，本季度營業收入同比增長百分之十二。質量驗收已經完成，技術交底書已提交審計部門。"),
        (949, &b"\xba\xd0\xb1\xe2 \xb8\xc5\xc3\xe2\xc0\xba \xc0\xfc\xb3\xe2 \xb5\xbf\xb1\xe2 \xb4\xeb\xba\xf1 \xc1\xf5\xb0\xa1\xc7\xdf\xbd\xc0\xb4\xcf\xb4\xd9. \xc7\xb0\xc1\xfa \xb0\xcb\xbb\xe7\xb0\xa1 \xbf\xcf\xb7\xe1\xb5\xc7\xbe\xfa\xb0\xed \xb1\xe2\xbc\xfa \xb9\xae\xbc\xad\xb0\xa1 \xb0\xa8\xbb\xe7 \xba\xce\xbc\xad\xbf\xa1 \xc1\xa6\xc3\xe2\xb5\xc7\xbe\xfa\xbd\xc0\xb4\xcf\xb4\xd9."[..], "분기 매출은 전년 동기 대비 증가했습니다. 품질 검사가 완료되었고 기술 문서가 감사 부서에 제출되었습니다."),
        (1251, &b"\xca\xe2\xe0\xf0\xf2\xe0\xeb\xfc\xed\xe0\xff \xe2\xfb\xf0\xf3\xf7\xea\xe0 \xe2\xfb\xf0\xee\xf1\xeb\xe0 \xed\xe0 \xe4\xe2\xe5\xed\xe0\xe4\xf6\xe0\xf2\xfc \xef\xf0\xee\xf6\xe5\xed\xf2\xee\xe2 \xef\xee \xf1\xf0\xe0\xe2\xed\xe5\xed\xe8\xfe \xf1 \xef\xf0\xee\xf8\xeb\xfb\xec \xe3\xee\xe4\xee\xec. \xcf\xf0\xee\xe2\xe5\xf0\xea\xe0 \xea\xe0\xf7\xe5\xf1\xf2\xe2\xe0 \xe7\xe0\xe2\xe5\xf0\xf8\xe5\xed\xe0."[..], "Квартальная выручка выросла на двенадцать процентов по сравнению с прошлым годом. Проверка качества завершена."),
    ];
    for (code_page, bytes, expected) in cases {
        let mut text = bytes.to_vec();
        text.push(b'\r');
        let d = Doc6 { text: &text, fonts, ..Default::default() };
        // Asked: that code page, said to be asked.
        crate::set_code_page_hint(Some(*code_page));
        assert_eq!(texts(&d), [expected.to_string()], "hint {code_page}");
        let decision = crate::take_code_page_decision().expect("a decision");
        assert_eq!((decision.code_page, decision.source), (*code_page, crate::CodePageSource::Hint));
        assert!(decision.bytes > 20);
        assert_eq!(crate::take_code_page_decision(), None, "reported once");
        // Not asked: guessed from a paragraph of running text.
        crate::set_code_page_hint(None);
        assert_eq!(texts(&d), [expected.to_string()], "guess for {code_page}");
        let decision = crate::take_code_page_decision().expect("a decision");
        assert_eq!((decision.code_page, decision.source), (*code_page, crate::CodePageSource::Guessed));
    }
    // Western text with accents: Windows-1252, as before, and nothing to report.
    let d = Doc6 { text: b"Le caf\xe9 de la Gr\xf6\xdfe: d\xe9j\xe0 vu \xe0 Z\xfcrich, o\xf9 l'\xe9l\xe8ve a \xe9t\xe9 re\xe7u. Se\xf1or Mu\xf1oz est\xe1 aqu\xed.\r", fonts, ..Default::default() };
    assert_eq!(texts(&d), ["Le café de la Größe: déjà vu à Zürich, où l'élève a été reçu. Señor Muñoz está aquí."]);
    assert_eq!(crate::take_code_page_decision(), None);
    // Too little to guess from: Windows-1252, silently.
    let d = Doc6 { text: b"\xd6\xd0\xce\xc4\r", fonts, ..Default::default() };
    assert_eq!(texts(&d), ["ÖÐÎÄ"]);
    assert_eq!(crate::take_code_page_decision(), None);
    // ...and the same four bytes with a hint are the two characters they were.
    crate::set_code_page_hint(Some(936));
    assert_eq!(texts(&d), ["中文"]);
    // A hint never replaces what the file says: a font of the Cyrillic charset stays Cyrillic.
    let runs: &[(u32, u32, &[u8])] = &[(0, 2, &[0x5D, 0x01, 0x00]), (2, 3, &[])];
    let d = Doc6 { text: b"\xC4\xE0\r", fonts: FONTS, runs, ..Default::default() };
    assert_eq!(texts(&d), ["Да"]);
    assert_eq!(crate::take_code_page_decision(), None, "all of it was labelled");
    // A code page that is none is no hint.
    crate::set_code_page_hint(Some(12345));
    let d = Doc6 { text: b"caf\xe9\r", fonts, ..Default::default() };
    assert_eq!(texts(&d), ["café"]);
    crate::set_code_page_hint(None);
}

/// LOCAL CHANGE (xxun S33). A guess must not break what was right: Western text in several
/// languages, long and short, and a line of symbols, stay Windows-1252 with nothing reported.
#[test]
fn western_text_is_not_guessed_into_another_code_page() {
    let fonts: &[(u8, &str)] = &[(0, "Tms Rmn")];
    let cases: &[(&[u8], &str)] = &[
        (&b"Die Gr\xf6\xdfe des Geb\xe4udes \xfcbertrifft alle Erwartungen; die Pr\xfcfung wurde f\xfcr n\xe4chste Woche angek\xfcndigt."[..], "Die Größe des Gebäudes übertrifft alle Erwartungen; die Prüfung wurde für nächste Woche angekündigt."),
        (&b"L'\xe9l\xe8ve a \xe9t\xe9 re\xe7u \xe0 l'\xe9cole apr\xe8s avoir pr\xe9sent\xe9 un m\xe9moire tr\xe8s d\xe9taill\xe9 sur les for\xeats."[..], "L'élève a été reçu à l'école après avoir présenté un mémoire très détaillé sur les forêts."),
        (&b"El se\xf1or Mu\xf1oz present\xf3 la informaci\xf3n t\xe9cnica en la reuni\xf3n de ma\xf1ana; \xbfest\xe1 todo seg\xfan lo previsto?"[..], "El señor Muñoz presentó la información técnica en la reunión de mañana; ¿está todo según lo previsto?"),
        (&b"A avalia\xe7\xe3o t\xe9cnica da opera\xe7\xe3o n\xe3o est\xe1 conclu\xedda; as conclus\xf5es ser\xe3o apresentadas amanh\xe3 \xe0 dire\xe7\xe3o."[..], "A avaliação técnica da operação não está concluída; as conclusões serão apresentadas amanhã à direção."),
        (&b"F\xf6retaget \xf6kade f\xf6rs\xe4ljningen under \xe5ret; ledningen \xe4r n\xf6jd och f\xf6resl\xe5r en h\xf6gre utdelning p\xe5 st\xe4mman."[..], "Företaget ökade försäljningen under året; ledningen är nöjd och föreslår en högre utdelning på stämman."),
        (&b"La societ\xe0 ha gi\xe0 comunicato che l'attivit\xe0 proseguir\xe0; pi\xf9 di met\xe0 delle unit\xe0 \xe8 stata verificata."[..], "La società ha già comunicato che l'attività proseguirà; più di metà delle unità è stata verificata."),
        (&b"\xc5rsregnskabet er godkendt af bestyrelsen; for\xf8gelsen skyldes h\xf8jere indt\xe6gter p\xe5 de \xf8vrige omr\xe5der."[..], "Årsregnskabet er godkendt af bestyrelsen; forøgelsen skyldes højere indtægter på de øvrige områder."),
        (&b"M\xfcller & S\xf6hne \x97 Stra\xdfe 12, Z\xfcrich. Gesch\xe4ftsf\xfchrer: J\xfcrgen M\xfcller."[..], "Müller & Söhne — Straße 12, Zürich. Geschäftsführer: Jürgen Müller."),
        (&b"R\xe9sum\xe9 \x97 na\xefve caf\xe9, d\xe9j\xe0 vu."[..], "Résumé — naïve café, déjà vu."),
        (&b"Price: \xa31,200 \x95 \x801,350 \x95 \xa5150,000 \x97 \x93quoted\x94 \x91as is\x92 \xa9 1995 \xae \x99 \xbd \xbc \xb0C \xb1 \xb5m"[..], "Price: £1,200 • €1,350 • ¥150,000 — “quoted” ‘as is’ © 1995 ® ™ ½ ¼ °C ± µm"),
    ];
    crate::set_code_page_hint(None);
    for (bytes, expected) in cases {
        let mut text = bytes.to_vec();
        text.push(b'\r');
        let d = Doc6 { text: &text, fonts, ..Default::default() };
        assert_eq!(texts(&d), [expected.to_string()]);
        assert_eq!(crate::take_code_page_decision(), None, "{expected}");
    }
}

/// LOCAL CHANGE (xxun S33). Writes the Word 6.0/95 files xxun's own tests convert
/// (`tests/fixtures/word6/`): run with `XXUN_WORD6_FIXTURES=<dir> cargo test -p xxun-docbin
/// -- --ignored writes_the_fixtures`.
#[test]
#[ignore = "writes files; see the comment"]
fn writes_the_fixtures() {
    let dir = std::path::PathBuf::from(std::env::var("XXUN_WORD6_FIXTURES").expect("XXUN_WORD6_FIXTURES"));
    let ansi: &[(u8, &str)] = &[(0, "Tms Rmn")];
    // GBK that nothing labels, enough to guess from.
    let d = Doc6 { text: b"\xbc\xec\xd0\xde\xbc\xc7\xc2\xbc\xcf\xd4\xca\xbe\xa3\xac\xb1\xbe\xbc\xbe\xb6\xc8\xd3\xaa\xd2\xb5\xca\xd5\xc8\xeb\xcd\xac\xb1\xc8\xd4\xf6\xb3\xa4\xb0\xd9\xb7\xd6\xd6\xae\xca\xae\xb6\xfe\xa1\xa3\xd6\xca\xc1\xbf\xd1\xe9\xca\xd5\xd2\xd1\xbe\xad\xcd\xea\xb3\xc9\xa3\xac\xbc\xbc\xca\xf5\xbd\xbb\xb5\xd7\xca\xe9\xd2\xd1\xcc\xe1\xbd\xbb\xc9\xf3\xbc\xc6\xb2\xbf\xc3\xc5\xa1\xa3\r", fonts: ansi, ..Default::default() };
    std::fs::write(dir.join("unlabelled-gbk.doc"), word6_file(&d)).unwrap();
    // The same, too short to guess from.
    let d = Doc6 { text: b"\xd6\xd0\xce\xc4\r", fonts: ansi, ..Default::default() };
    std::fs::write(dir.join("unlabelled-short.doc"), word6_file(&d)).unwrap();
    // Cyrillic that its font labels.
    let runs: &[(u32, u32, &[u8])] = &[(0, 6, &[0x5D, 0x01, 0x00]), (6, 7, &[])];
    let d = Doc6 { text: b"\xcf\xf0\xe8\xe2\xe5\xf2\r", fonts: FONTS, runs, ..Default::default() };
    std::fs::write(dir.join("labelled-cyrillic.doc"), word6_file(&d)).unwrap();
}

#[test]
fn the_font_sprm_is_found_after_other_sprms() {
    // As in real files: bold-like toggles, a size, a picture anchor's length-prefixed sprm.
    let text = b"\xC4\xE0\r";
    for g in [&[0x55, 0x81, 0x63, 0x18, 0x00, 0x5D, 0x01, 0x00][..], &[0x75, 0x01, 0x44, 0x04, 0, 0, 0, 0, 0x5D, 0x01, 0x00][..]] {
        let runs: &[(u32, u32, &[u8])] = &[(0, 2, g), (2, 3, &[])];
        let d = Doc6 { text, fonts: FONTS, runs, ..Default::default() };
        assert_eq!(texts(&d), ["Да"], "grpprl {g:02X?}");
    }
}

#[test]
fn the_last_font_sprm_of_a_run_chooses_its_code_page() {
    // Font 0, then font 1 (Cyrillic): the later sprm is the one the formatting applies.
    let runs: &[(u32, u32, &[u8])] = &[(0, 2, &[0x5D, 0x00, 0x00, 0x5D, 0x01, 0x00]), (2, 3, &[])];
    let d = Doc6 { text: b"\xC4\xE0\r", fonts: FONTS, runs, ..Default::default() };
    assert_eq!(texts(&d), ["Да"]);
}

#[test]
fn an_unknown_sprm_leaves_font_0() {
    // 0x99 has no known operand length, so the rest can't be framed: font 0 (Windows-1252).
    let text = b"\xC4\xE0\r";
    let runs: &[(u32, u32, &[u8])] = &[(0, 2, &[0x99, 0x5D, 0x01, 0x00]), (2, 3, &[])];
    let d = Doc6 { text, fonts: FONTS, runs, ..Default::default() };
    assert_eq!(texts(&d), ["Äà"]);
}

#[test]
fn the_toggle_sprms_before_the_font_are_framed() {
    // 0x57 (strike, a one-byte toggle in [MS-DOC]'s Prm0 isprm table) before the font sprm: the
    // font must still be found, or the Cyrillic text reads as Windows-1252.
    let text = b"\xC4\xE0\r";
    for op in [0x57, 0x58, 0x59, 0x5C] {
        let g = [op, 0x01, 0x5D, 0x01, 0x00];
        let runs: &[(u32, u32, &[u8])] = &[(0, 2, &g), (2, 3, &[])];
        let d = Doc6 { text, fonts: FONTS, runs, ..Default::default() };
        assert_eq!(texts(&d), ["Да"], "opcode 0x{op:02X}");
    }
}

#[test]
fn a_font_entry_too_short_for_its_charset_ends_the_font_table() {
    // Entry 0 says it is 3 bytes long, which can't hold the charset at offset 4. The bytes after
    // it (the next entry, whose flags byte is 0xCC) must not be read as font 0's charset.
    let raw: &[u8] = &[0x02, 0x16, 0x90, 0x05, 0xCC, 0x90, 0x01, 0xCC, 0x00, b'X', 0];
    let d = Doc6 { text: b"\xC4\xE0\r", raw_fonts: Some(raw), runs: &[(0, 3, &[])], ..Default::default() };
    assert_eq!(texts(&d), ["Äà"], "font 0 has no charset: Windows-1252");
}

#[test]
fn a_bin_table_naming_one_page_many_times_reads_it_once() {
    // A hostile bin table: 1,000,000 entries, all naming one page of 50 Cyrillic runs. The text still
    // reads right; that the page is read once is pinned in `word6::tests`.
    let text: Vec<u8> = std::iter::repeat_n(0xC4u8, 50).chain(*b"\r").collect();
    let g: &[u8] = &[0x5D, 0x01, 0x00];
    let runs: Vec<(u32, u32, &[u8])> = (0..50).map(|i| (i, i + 1, g)).chain([(50, 51, &[][..])]).collect();
    let mut w = word_stream(&Doc6 { text: &text, fonts: FONTS, runs: &runs, ..Default::default() });
    let u32_at = |w: &[u8], at: usize| u32::from_le_bytes([w[at], w[at + 1], w[at + 2], w[at + 3]]);
    let bte_fc = u32_at(&w, 0x58 + 12 * 8) as usize;
    let pn = u16::from_le_bytes([w[bte_fc + 8], w[bte_fc + 9]]);
    let n = 1_000_000usize;
    let mut bte = Vec::with_capacity(4 * (n + 1) + 2 * n);
    bte.extend_from_slice(&TEXT_AT.to_le_bytes());
    for _ in 0..n {
        bte.extend_from_slice(&(TEXT_AT + 51).to_le_bytes());
    }
    for _ in 0..n {
        bte.extend_from_slice(&pn.to_le_bytes());
    }
    let at = w.len() as u32;
    w.extend_from_slice(&bte);
    put32(&mut w, 0x58 + 12 * 8, at);
    put32(&mut w, 0x58 + 12 * 8 + 4, bte.len() as u32);
    let doc = read(&cfb_file(&[("WordDocument", &w)])).expect("opens");
    assert_eq!(body_texts(&doc), ["Д".repeat(50)]);
}

/// `s` as UTF-16LE bytes.
fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn a_file_with_extended_characters_holds_utf16_text() {
    // fExtChar (0x1000): Word reads the text as 16-bit units.
    let text = utf16("Да ok\r");
    let d = Doc6 { flags: 0x1000, text: &text, ccp: Some(6), ..Default::default() };
    assert_eq!(texts(&d), ["Да ok"]);
}

#[test]
fn utf16_text_stops_at_the_end_of_its_bytes() {
    // Word reads no more 16-bit characters than the text's byte range (0x18..0x1C) holds, even
    // when the character count says more.
    let text = utf16("Hi\r");
    let d = Doc6 { flags: 0x1000, text: &text, ccp: Some(50), ..Default::default() };
    assert_eq!(texts(&d), ["Hi"]);
}

#[test]
fn text_stops_at_the_end_of_its_bytes() {
    // The same for 8-bit text: Word read 19 characters of a file whose count said 40. The font
    // table after the text must not be read as body text.
    let d = Doc6 { text: b"Hi\r", ccp: Some(50), fonts: FONTS, ..Default::default() };
    assert_eq!(texts(&d), ["Hi"]);
}

#[test]
fn fast_saved_utf16_pieces_are_at_plain_byte_offsets() {
    let text = utf16("World\rHello\r");
    let d = Doc6 { flags: 0x1000, text: &text, pieces: Some(&[(6, 12), (6, 0)]), ..Default::default() };
    assert_eq!(texts(&d), ["Hello", "World"]);
}

#[test]
fn a_macintosh_document_reads_as_mac_roman() {
    // FIB 0x14 = 0x0100: byte 0x8E is "é" (Mac Roman), not "Ž" (Windows-1252), even in a run whose
    // font is Cyrillic.
    let runs: &[(u32, u32, &[u8])] = &[(0, 2, &[0x5D, 0x01, 0x00]), (2, 3, &[])];
    let d = Doc6 { chse: 0x0100, text: b"H\x8E\r", fonts: FONTS, runs, ..Default::default() };
    assert_eq!(texts(&d), ["Hé"]);
}

#[test]
fn a_symbol_document_maps_characters_to_private_use() {
    // FIB 0x14 = 0x0002: every character from the space up is U+F000 + byte; marks stay marks.
    let d = Doc6 { chse: 0x0002, text: b"Hi\x8E\rA\r", ..Default::default() };
    assert_eq!(texts(&d), ["\u{F048}\u{F069}\u{F08E}", "\u{F041}"]);
}

#[test]
fn another_character_set_leaves_only_ascii_readable() {
    let d = Doc6 { chse: 0x0001, text: b"H\x8Ei\r", ..Default::default() };
    assert_eq!(texts(&d), ["H\u{FFFD}i"]);
}

#[test]
fn a_prm_on_the_marks_piece_formats_its_paragraph() {
    // As Word 95 fast-saves a 1" left indent on the first paragraph: the piece holding its mark
    // has Prm1 -> Prc `11 a0 05` (left indent 1440), and its PAPX says nothing. Word shows 72 pt;
    // the second paragraph keeps none.
    let text = b"First\rSecond\r";
    let pieces: &[(u32, u32)] = &[(5, 0), (1, 5), (7, 6)];
    let d = Doc6 { text, pieces: Some(pieces), prms: &[0, 0x0001], prcs: &[&[0x11, 0xA0, 0x05]], ..Default::default() };
    let doc = read(&word6_file(&d)).expect("opens");
    let paras: Vec<_> = doc.body.iter().filter_map(|b| b.as_para()).collect();
    assert_eq!(paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["First", "Second"]);
    assert_eq!((paras[0].props.indent_left, paras[1].props.indent_left), (Some(72.0), None));
}

#[test]
fn a_pieces_prm_formats_its_text() {
    // As Word 95 fast-saves formatting: piece 0 has Prm1 -> a Prc setting font 1 and bold, which
    // its character run doesn't. Piece 0 shows in font 1, bold (and decodes in its code page);
    // piece 1 keeps the run's plain formatting.
    let text = b"\xC4\xE0\xC4\xE0\r";
    let d =
        Doc6 { text, fonts: FONTS, pieces: Some(&[(2, 0), (3, 2)]), prms: &[0x0001], prcs: &[&[0x5D, 0x01, 0x00, 0x55, 0x01]], ..Default::default() };
    let doc = read(&word6_file(&d)).expect("opens");
    let p = first_para(&doc);
    assert_eq!(p.text, "ДаÄà");
    let first = &p.runs.first().expect("a run").props;
    assert_eq!((first.font.as_deref(), first.bold), (Some("Times New Roman Cyr"), Some(true)));
    let last = &p.runs.last().expect("a run").props;
    assert_eq!((last.font.as_deref(), last.bold), (None, None));
}

#[test]
fn a_font_in_a_pieces_prm_chooses_its_code_page() {
    // As Word 95 fast-saves a font change: piece 0 ("\xC4\xE0") has Prm1 -> Prc 0 = sprm 0x5D font 1
    // (Cyrillic), while its character run names no font. Piece 1 keeps the run's font 0.
    let text = b"\xC4\xE0\xC4\xE0\r";
    let d = Doc6 { text, fonts: FONTS, pieces: Some(&[(2, 0), (3, 2)]), prms: &[0x0001], prcs: &[&[0x5D, 0x01, 0x00]], ..Default::default() };
    assert_eq!(texts(&d), ["ДаÄà"]);
}

#[test]
fn a_prm_index_past_the_prcs_is_ignored() {
    let d = Doc6 { text: b"\xC4\xE0\r", fonts: FONTS, pieces: Some(&[(3, 0)]), prms: &[0x0011], prcs: &[&[0x5D, 0x01, 0x00]], ..Default::default() };
    assert_eq!(texts(&d), ["Äà"]);
}

#[test]
fn password_protected_files_are_refused() {
    let d = Doc6 { flags: 0x0100, text: b"secret\r", ..Default::default() };
    assert!(matches!(read(&word6_file(&d)), Err(DocbinError::Encryption(_))));
}

/// The first paragraph of `doc`'s body.
fn first_para(doc: &craft_wordmodel::Document) -> &craft_wordmodel::para::Paragraph {
    doc.body.iter().find_map(|b| b.as_para()).expect("a paragraph")
}

#[test]
fn character_formatting_is_read() {
    // Bold on, italic as the opposite of the (unread, so plain) style, 14 pt, red, single
    // underline, font 2: the Word 6 opcodes as observed.
    let g: &[u8] = &[0x55, 0x01, 0x56, 0x81, 0x63, 0x1C, 0x00, 0x62, 0x06, 0x5E, 0x01, 0x5D, 0x02, 0x00];
    let runs: &[(u32, u32, &[u8])] = &[(0, 2, g), (2, 3, &[])];
    let fonts = &[(0, "Times New Roman"), (2, "Symbol"), (0, "Arial")];
    let doc = read(&word6_file(&Doc6 { text: b"Hi\r", fonts, runs, ..Default::default() })).expect("opens");
    let p = first_para(&doc);
    let c = &p.runs.first().expect("a run").props;
    assert_eq!((c.bold, c.italic, c.size), (Some(true), Some(true), Some(14.0)));
    assert_eq!(c.color, Some(craft_wordmodel::props::TextColor::Rgb(craft_wordmodel::props::Rgb(0xFF, 0, 0))));
    assert_eq!(c.underline, Some(craft_wordmodel::props::Underline::Single));
    assert_eq!(c.font.as_deref(), Some("Arial"));
}

#[test]
fn unseen_operand_values_are_left_unread() {
    // Underline 3 and "multiple" line spacing were never seen in a real file, so they aren't
    // guessed at.
    let runs: &[(u32, u32, &[u8])] = &[(0, 3, &[0x5E, 0x03])];
    let paras: &[(u32, u32, &[u8])] = &[(0, 3, &[0x14, 0xF0, 0x00, 0x01, 0x00])];
    let doc = read(&word6_file(&Doc6 { text: b"Hi\r", runs, paras, ..Default::default() })).expect("opens");
    let p = first_para(&doc);
    assert_eq!(p.runs.first().and_then(|r| r.props.underline), None);
    assert_eq!(p.props.line_spacing, None);
}

#[test]
fn an_unseen_alignment_value_is_left_unread() {
    // Only 0-3 were seen; 4 would otherwise become "distribute" and 0xFF "left".
    for jc in [0x04u8, 0xFF] {
        let g = [0x05, jc];
        let paras: &[(u32, u32, &[u8])] = &[(0, 3, &g)];
        let doc = read(&word6_file(&Doc6 { text: b"Hi\r", paras, ..Default::default() })).expect("opens");
        assert_eq!(first_para(&doc).props.align, None, "jc {jc:#04x}");
    }
}

#[test]
fn paragraph_formatting_is_read() {
    // Justified, 0.5" left and 0.25" right indents, a 0.5" hanging first line, at least 27 pt.
    let g: &[u8] = &[0x05, 0x03, 0x11, 0xD0, 0x02, 0x10, 0x68, 0x01, 0x13, 0x30, 0xFD, 0x14, 0x1C, 0x02, 0x00, 0x00];
    let paras: &[(u32, u32, &[u8])] = &[(0, 3, g), (3, 6, &[0x05, 0x01])];
    let doc = read(&word6_file(&Doc6 { text: b"Hi\rHo\r", paras, ..Default::default() })).expect("opens");
    let ps: Vec<_> = doc.body.iter().filter_map(|b| b.as_para()).collect();
    let p = &ps[0].props;
    assert_eq!(p.align, Some(craft_wordmodel::props::Align::Justify));
    assert_eq!((p.indent_left, p.indent_right, p.indent_first), (Some(36.0), Some(18.0), Some(-36.0)));
    assert_eq!(p.line_spacing, Some(craft_wordmodel::props::LineSpacing::AtLeast(27.0)));
    assert_eq!(ps[1].props.align, Some(craft_wordmodel::props::Align::Center));
}

/// A Word 6 table definition sprm (0xBE): the cell edges, then a 10-byte descriptor per cell
/// whose first word holds the merge flags.
fn def_table(edges: &[i16], rgfs: &[u16]) -> Vec<u8> {
    let mut rest = vec![rgfs.len() as u8];
    for e in edges {
        rest.extend_from_slice(&e.to_le_bytes());
    }
    for r in rgfs {
        rest.extend_from_slice(&r.to_le_bytes());
        rest.extend_from_slice(&[0; 8]);
    }
    let mut v = vec![0xBE];
    v.extend_from_slice(&((rest.len() + 1) as u16).to_le_bytes());
    v.extend_from_slice(&rest);
    v
}

/// The rows of the first table in `doc`'s body, each as its cells' texts.
fn table_rows(doc: &craft_wordmodel::Document) -> Vec<Vec<String>> {
    let t = doc.body.iter().find_map(|b| match b.as_ref() {
        craft_wordmodel::Block::Table(t) => Some(t),
        _ => None,
    });
    let t = t.expect("a table");
    t.rows
        .iter()
        .map(|r| r.cells.iter().map(|c| c.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.clone()).collect::<Vec<_>>().join("|")).collect())
        .collect()
}

#[test]
fn table_rows_and_merged_cells_are_read() {
    // Row 1: "A", "B". Row 2: "C" merged across both cells. In-table marks carry 0x18, the row
    // ends 0x18, 0x19 and the table definition.
    let text = b"A\x07B\x07\x07C\x07\x07\x07after\r";
    let mut row1 = vec![0x18, 1, 0x19, 1];
    row1.extend(def_table(&[0, 1440, 2880], &[0, 0]));
    let mut row2 = vec![0x18, 1, 0x19, 1];
    row2.extend(def_table(&[0, 1440, 2880], &[0x0001, 0x0002]));
    let cell: &[u8] = &[0x18, 1];
    let paras: &[(u32, u32, &[u8])] = &[(0, 2, cell), (2, 4, cell), (4, 5, &row1), (5, 7, cell), (7, 8, cell), (8, 9, &row2), (9, 15, &[])];
    let doc = read(&word6_file(&Doc6 { text, paras, ..Default::default() })).expect("opens");
    assert_eq!(table_rows(&doc), [vec!["A", "B"], vec!["C"]]);
    assert_eq!(body_texts(&doc), ["after"], "the paragraph after the table stays outside it");
}

#[test]
fn several_merges_in_one_row_each_keep_their_cells() {
    // Five cells merged as [A B] [C] [D E]: the second merge must not be shifted by the first.
    let text = b"A\x07B\x07C\x07D\x07E\x07\x07";
    let mut row = vec![0x18, 1, 0x19, 1];
    row.extend(def_table(&[0, 100, 200, 300, 400, 500], &[0x0001, 0x0002, 0x0000, 0x0001, 0x0002]));
    let cell: &[u8] = &[0x18, 1];
    let paras: &[(u32, u32, &[u8])] = &[(0, 2, cell), (2, 4, cell), (4, 6, cell), (6, 8, cell), (8, 10, cell), (10, 11, &row)];
    let doc = read(&word6_file(&Doc6 { text, paras, ..Default::default() })).expect("opens");
    assert_eq!(table_rows(&doc), [vec!["A|B", "C", "D|E"]]);
}

#[test]
fn a_field_shows_its_cached_result() {
    let d = Doc6 { text: b"Date \x13DATE \x1412/12/97\x15\r", ..Default::default() };
    let text = read(&word6_file(&d)).expect("opens").plain_text(craft_wordmodel::StoryRef::Body);
    assert!(text.contains("Date 12/12/97"), "{text:?}");
    assert!(!text.contains("DATE"), "{text:?}");
}

/// A fixture's paragraph styles: Normal, an empty slot, then "Mine" (user-defined, centred, bold, on
/// Normal) and "Heading" stored under a local name with sti 1.
const STYLES: &[Option<Std>] = &[
    Some(Std { sti: 0, sgc: 1, base: 0x0FFF, name: "Standard", papx: &[], chpx: &[0x61, 0x09, 0x04] }),
    None,
    Some(Std { sti: 0x0FFE, sgc: 1, base: 0, name: "Mine", papx: &[0x05, 0x01], chpx: &[0x55, 0x01] }),
    Some(Std { sti: 1, sgc: 1, base: 0, name: "Überschrift 1", papx: &[0x08, 0x01], chpx: &[0x55, 0x81, 0x63, 0x20, 0x00] }),
];

/// Each paragraph's style name, through the document's style sheet.
fn style_names(doc: &craft_wordmodel::Document) -> Vec<String> {
    doc.body
        .iter()
        .filter_map(|b| b.as_para())
        .map(|p| p.props.style.as_deref().and_then(|id| doc.styles.get(id)).map_or(String::new(), |s| s.name.clone()))
        .collect()
}

#[test]
fn paragraphs_take_their_styles() {
    let paras: &[(u32, u32, &[u8])] = &[(0, 2, &[]), (2, 4, &[]), (4, 6, &[])];
    let d = Doc6 { text: b"A\rB\rC\r", paras, para_styles: &[0, 2, 3], styles: STYLES, ..Default::default() };
    let doc = read(&word6_file(&d)).expect("opens");
    // A built-in style goes by its built-in name, whatever the file stores (as in Word).
    assert_eq!(style_names(&doc), ["Normal", "Mine", "Heading 1"]);
}

#[test]
fn styles_carry_their_formatting_and_base() {
    let d = Doc6 { text: b"A\r", styles: STYLES, ..Default::default() };
    let doc = read(&word6_file(&d)).expect("opens");
    let mine = doc.styles.styles.iter().find(|s| s.name == "Mine").expect("Mine");
    assert_eq!(mine.para.align, Some(craft_wordmodel::props::Align::Center));
    assert_eq!(mine.chr.bold, Some(true));
    assert_eq!(mine.based_on.as_deref().and_then(|id| doc.styles.get(id)).map(|s| s.name.as_str()), Some("Normal"));
    let heading = doc.styles.styles.iter().find(|s| s.name == "Heading 1").expect("Heading 1");
    assert_eq!((heading.para.keep_next, heading.chr.size), (Some(true), Some(16.0)));
}

#[test]
fn bulleted_styles_frame_past_their_numbering() {
    // 0x0D (1 byte) and 0x0C (a count byte and its bytes) before the indents, as in the corpus.
    let mut papx = vec![0x05, 0x03, 0x0D, 0x0B, 0x11, 0x1C, 0x01, 0x13, 0xE4, 0xFE, 0x0C, 4, 0xFF, 0x01, 0x00, 0x08];
    papx.extend_from_slice(&[0x0E, 0x01, 0x2C, 0x00, 0x1D, 0x60, 0x1A, 0xF8, 0xFF, 0x25, 0x02, 0x10, 0x68, 0x01]);
    let styles = &[Some(Std { sgc: 1, base: 0x0FFF, name: "Normal", papx: &papx, ..Default::default() })];
    let doc = read(&word6_file(&Doc6 { text: b"A\r", styles, ..Default::default() })).expect("opens");
    let normal = doc.styles.get("Normal").expect("Normal");
    assert_eq!((normal.para.indent_left, normal.para.indent_first, normal.para.indent_right), (Some(14.2), Some(-14.2), Some(18.0)));
}

#[test]
fn a_runs_language_or_its_styles_chooses_the_code_page_without_a_font() {
    // No font named anywhere: the style's language decides (Russian -> Windows-1251), as in Word.
    let styles = &[Some(Std { sgc: 1, base: 0x0FFF, name: "Normal", chpx: &[0x61, 0x19, 0x04], ..Default::default() })];
    let d = Doc6 { text: b"\xC4\xE0\r", fonts: FONTS, styles, ..Default::default() };
    assert_eq!(texts(&d), ["Да"]);
    // The run's own language outranks the style's.
    let runs: &[(u32, u32, &[u8])] = &[(0, 3, &[0x61, 0x09, 0x04])];
    let d = Doc6 { text: b"\xC4\xE0\r", fonts: FONTS, styles, runs, ..Default::default() };
    assert_eq!(texts(&d), ["Äà"]);
}

#[test]
fn font_0_is_not_a_fallback() {
    // Font 0 is Cyrillic, but nothing names it and the style's language is English: Word reads
    // Windows-1252.
    let fonts = &[(204, "Times New Roman Cyr"), (0, "Arial")];
    let styles = &[Some(Std { sgc: 1, base: 0x0FFF, name: "Normal", chpx: &[0x61, 0x09, 0x04], ..Default::default() })];
    // A character run that names no font (where the reader used to take font 0).
    let runs: &[(u32, u32, &[u8])] = &[(0, 3, &[])];
    let d = Doc6 { text: b"\xC4\xE0\r", fonts, styles, runs, ..Default::default() };
    assert_eq!(texts(&d), ["Äà"]);
}

#[test]
fn a_font_named_in_the_style_chooses_the_code_page() {
    // The base style names the Cyrillic font 1; the run and its own style name none.
    let styles = &[
        Some(Std { sgc: 1, base: 0x0FFF, name: "Normal", chpx: &[0x5D, 0x01, 0x00], ..Default::default() }),
        Some(Std { sti: 0x0FFE, sgc: 1, base: 0, name: "Child", ..Default::default() }),
    ];
    let paras: &[(u32, u32, &[u8])] = &[(0, 3, &[])];
    let d = Doc6 { text: b"\xC4\xE0\r", fonts: FONTS, styles, paras, para_styles: &[1], ..Default::default() };
    assert_eq!(texts(&d), ["Да"]);
}

#[test]
fn an_ansi_font_leaves_the_code_page_to_the_language() {
    // Arial (ANSI) named on the run, the style's language Russian: Word reads Cyrillic.
    let fonts = &[(0, "Times New Roman"), (0, "Arial")];
    let styles = &[Some(Std { sgc: 1, base: 0x0FFF, name: "Normal", chpx: &[0x61, 0x19, 0x04], ..Default::default() })];
    let runs: &[(u32, u32, &[u8])] = &[(0, 2, &[0x5D, 0x01, 0x00]), (2, 3, &[])];
    let d = Doc6 { text: b"\xC4\xE0\r", fonts, styles, runs, ..Default::default() };
    assert_eq!(texts(&d), ["Да"]);
}

/// A fixture with every structure read: runs, fonts and a piece table.
fn full_stream() -> Vec<u8> {
    let runs: &[(u32, u32, &[u8])] = &[(0, 6, &[0x55, 0x81]), (6, 9, &[0x5D, 0x01, 0x00]), (9, 12, &[])];
    let styles = &[
        Some(Std { sgc: 1, base: 0x0FFF, name: "Normal", chpx: &[0x61, 0x09, 0x04], ..Default::default() }),
        None,
        Some(Std { sti: 0x0FFE, sgc: 1, base: 0, name: "Mine", papx: &[0x05, 0x01], chpx: &[0x55, 0x01] }),
    ];
    let paras: &[(u32, u32, &[u8])] = &[(0, 6, &[]), (6, 12, &[])];
    word_stream(&Doc6 {
        text: b"Hello\r\xC4\xE0\rx\r\r",
        fonts: FONTS,
        runs,
        paras,
        para_styles: &[2, 0],
        styles,
        pieces: Some(&[(6, 0), (6, 6)]),
        ..Default::default()
    })
}

#[test]
fn the_full_fixture_reads() {
    let f = cfb_file(&[("WordDocument", &full_stream())]);
    let doc = read(&f).expect("opens");
    assert_eq!(body_texts(&doc), ["Hello", "Да", "x", ""]);
    assert_eq!(style_names(&doc)[0], "Mine");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn corrupt_word6_streams_never_panic(edits in proptest::collection::vec((0..0x700usize, any::<u8>()), 1..16)) {
        let mut w = full_stream();
        for (at, b) in edits {
            if let Some(x) = w.get_mut(at) {
                *x = b;
            }
        }
        let _ = read(&cfb_file(&[("WordDocument", &w)]));
    }

    #[test]
    fn truncated_word6_streams_never_panic(n in 0..0x700usize) {
        let w = full_stream();
        let _ = read(&cfb_file(&[("WordDocument", &w[..n.min(w.len())])]));
    }
}
