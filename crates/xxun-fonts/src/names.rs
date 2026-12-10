//! Font names: which face stands in for which, and what script a text is in.
//!
//! Nothing here opens a font file or knows an engine: the tables answer
//! "what is this font called", "what may be drawn in its place" and "what
//! script is this", and the caller says which families its machine has.

/// A font's name as a table can be asked for it: full-width letters as
/// plain ones (`ＭＳ Ｐゴシック` is `MS Pゴシック`), lower case, and without the
/// script suffix old Windows fonts carry (`Arial Cyr`, `Arial CE` are
/// Arial).
pub fn canonical(name: &str) -> String {
    let plain: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            c => c,
        })
        .flat_map(char::to_lowercase)
        .collect();
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    for suffix in [" cyr", " ce", " tur", " greek", " baltic", " (western)", " (hebrew)", " (arabic)", " (thai)", " (vietnamese)"] {
        if let Some(base) = plain.strip_suffix(suffix) {
            return base.to_string();
        }
    }
    plain
}

// Faces of one script and kind, best first: those whose digits and Latin
// letters are as wide as the fonts they stand in for (half an em in the
// fixed-pitch Gothic, Song and Ming fonts), then any face of the script.
pub const JP_GOTHIC: &[&str] = &["IPAPGothic", "Noto Sans CJK JP", "Source Han Sans JP", "Source Han Sans", "TakaoPGothic", "VL PGothic", "Hiragino Sans", "Hiragino Kaku Gothic ProN", "Yu Gothic", "IPAGothic", "TakaoGothic", "Droid Sans Fallback"];
pub const JP_GOTHIC_FIXED: &[&str] = &["IPAGothic", "TakaoGothic", "VL Gothic", "Noto Sans Mono CJK JP", "Osaka-Mono", "IPAPGothic", "Noto Sans CJK JP", "Hiragino Sans", "Droid Sans Fallback"];
pub const JP_MINCHO: &[&str] = &["IPAPMincho", "IPAMincho", "Noto Serif CJK JP", "Source Han Serif JP", "Source Han Serif", "TakaoPMincho", "Hiragino Mincho ProN", "Yu Mincho", "IPAPGothic", "IPAGothic", "Droid Sans Fallback"];
pub const SC_SONG: &[&str] = &["AR PL UMing CN", "Noto Sans Mono CJK SC", "WenQuanYi Zen Hei Mono", "Noto Serif CJK SC", "Source Han Serif SC", "Source Han Serif", "Songti SC", "STSong", "WenQuanYi Micro Hei Mono", "WenQuanYi Zen Hei", "Droid Sans Fallback"];
// For running text (a Word document): a Song or Ming face before a Hei.
pub const SC_SONG_PROPORTIONAL: &[&str] = &["Noto Serif CJK SC", "Source Han Serif SC", "Source Han Serif", "Songti SC", "STSong", "AR PL UMing CN", "Noto Sans CJK SC", "WenQuanYi Micro Hei", "WenQuanYi Zen Hei", "Droid Sans Fallback"];
pub const SC_HEI: &[&str] = &["Noto Sans CJK SC", "Source Han Sans SC", "Source Han Sans", "PingFang SC", "Heiti SC", "STHeiti", "Hiragino Sans GB", "WenQuanYi Micro Hei", "WenQuanYi Zen Hei", "Droid Sans Fallback"];
// 新細明體 (PMingLiU) is the proportional Ming: its commas and spaces are a
// quarter em. 細明體 (MingLiU) is the fixed-pitch one. A proportional font
// drawn in a fixed-pitch face does not fit the columns made for it.
pub const TC_MING: &[&str] = &["Noto Serif CJK TC", "Source Han Serif TC", "Source Han Serif", "Songti TC", "Noto Sans CJK TC", "Source Han Sans TC", "PingFang TC", "WenQuanYi Micro Hei", "WenQuanYi Zen Hei", "Droid Sans Fallback"];
pub const TC_MING_FIXED: &[&str] = &["AR PL UMing TW", "Noto Sans Mono CJK TC", "WenQuanYi Zen Hei Mono", "WenQuanYi Micro Hei Mono", "Noto Serif CJK TC", "Songti TC", "WenQuanYi Zen Hei", "Droid Sans Fallback"];
pub const TC_HEI: &[&str] = &["Noto Sans CJK TC", "Source Han Sans TC", "Source Han Sans", "PingFang TC", "Heiti TC", "WenQuanYi Micro Hei", "WenQuanYi Zen Hei", "Droid Sans Fallback"];
pub const KR_GOTHIC: &[&str] = &["Noto Sans CJK KR", "Source Han Sans KR", "Source Han Sans", "NanumGothic", "Apple SD Gothic Neo", "UnDotum", "Baekmuk Dotum", "WenQuanYi Zen Hei", "Droid Sans Fallback"];
pub const KR_GOTHIC_FIXED: &[&str] = &["Noto Sans Mono CJK KR", "NanumGothicCoding", "D2Coding", "WenQuanYi Zen Hei Mono", "Noto Sans CJK KR", "Apple SD Gothic Neo", "Droid Sans Fallback"];
pub const KR_SERIF: &[&str] = &["Noto Serif CJK KR", "Source Han Serif KR", "Source Han Serif", "NanumMyeongjo", "AppleMyungjo", "UnBatang", "Baekmuk Batang", "NanumGothic", "Apple SD Gothic Neo", "Droid Sans Fallback"];

/// The faces that have a font's metrics, best first: the font itself, then
/// the faces made to stand in for it. Carlito is Calibri's widths, the
/// Liberation and Croscore families Arial's, Times New Roman's and Courier
/// New's, Caladea Cambria's. For the CJK fonts Office documents are set
/// in — by either of their names — faces of the same script and kind
/// (Sprints/S19): no free face has their exact widths, but their digits
/// are half an em, as these are, and not Helvetica's 556.
pub fn stand_ins(asked: &str) -> &'static [&'static str] {
    match canonical(asked).as_str() {
        "calibri" => &["Carlito"],
        "arial" | "helvetica" | "helv" | "arial unicode ms" | "microsoft sans serif" | "ms sans serif" | "sans" | "sans serif" | "helvetica neue" | "arial narrow" => {
            &["Arial", "Liberation Sans", "Arimo", "Nimbus Sans"]
        }
        "times new roman" | "times" | "tms rmn" | "ms serif" | "serif" => &["Times New Roman", "Liberation Serif", "Tinos", "Nimbus Roman"],
        "courier new" | "courier" => &["Courier New", "Liberation Mono", "Cousine", "Nimbus Mono PS"],
        "cambria" => &["Caladea"],
        "verdana" | "tahoma" => &["DejaVu Sans"],
        other => cjk_stand_ins(other),
    }
}

/// The stand-ins of a CJK font Office documents are set in, by its
/// canonical name; empty for any other font.
pub fn cjk_stand_ins(canonical_name: &str) -> &'static [&'static str] {
    match canonical_name {
        // Japanese
        "ms pゴシック" | "ms pgothic" | "ms ui gothic" | "メイリオ" | "meiryo" | "meiryo ui" | "游ゴシック" | "yu gothic" | "yu gothic ui" | "hg丸ｺﾞｼｯｸm-pro" | "osaka" => JP_GOTHIC,
        "ms ゴシック" | "ms gothic" => JP_GOTHIC_FIXED,
        "ms p明朝" | "ms pmincho" | "ms 明朝" | "ms mincho" | "游明朝" | "yu mincho" => JP_MINCHO,
        // Chinese, simplified
        // 宋体 (SimSun) has proportional Latin letters; 新宋体 (NSimSun) is the
        // fixed-pitch one, and the FangSong and Kai faces are set like it.
        "宋体" | "simsun" | "simsun-extb" => SC_SONG_PROPORTIONAL,
        "新宋体" | "nsimsun" | "仿宋" | "fangsong" | "仿宋_gb2312" | "楷体" | "kaiti" | "楷体_gb2312" => SC_SONG,
        "黑体" | "simhei" | "微软雅黑" | "microsoft yahei" | "microsoft yahei ui" | "等线" | "dengxian" | "华文细黑" | "stxihei" => SC_HEI,
        // Chinese, traditional
        "新細明體" | "pmingliu" | "pmingliu-extb" => TC_MING,
        "細明體" | "mingliu" | "標楷體" | "dfkai-sb" | "mingliu_hkscs" => TC_MING_FIXED,
        "微軟正黑體" | "microsoft jhenghei" | "microsoft jhenghei ui" => TC_HEI,
        // Korean
        "돋움" | "dotum" | "굴림" | "gulim" | "맑은 고딕" | "malgun gothic" => KR_GOTHIC,
        "돋움체" | "dotumche" | "굴림체" | "gulimche" => KR_GOTHIC_FIXED,
        "바탕" | "batang" | "궁서" | "gungsuh" | "바탕체" | "batangche" => KR_SERIF,
        _ => &[],
    }
}

/// The script a document's CJK text is written in, as far as its
/// characters say: kana make it Japanese, Hangul Korean; Han characters
/// alone are Chinese. `None`: no CJK text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CjkScript {
    Chinese,
    Japanese,
    Korean,
}

pub fn cjk_script_of(text: &str) -> Option<CjkScript> {
    let (mut han, mut kana, mut hangul) = (0usize, 0usize, 0usize);
    for c in text.chars() {
        match c as u32 {
            0x3040..=0x30FF | 0xFF66..=0xFF9F => kana += 1,
            0xAC00..=0xD7AF | 0x1100..=0x11FF => hangul += 1,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF => han += 1,
            _ => {}
        }
    }
    if kana > 0 && kana * 20 >= han {
        Some(CjkScript::Japanese)
    } else if hangul > han {
        Some(CjkScript::Korean)
    } else if han > 0 {
        Some(CjkScript::Chinese)
    } else {
        (kana > 0).then_some(CjkScript::Japanese).or((hangul > 0).then_some(CjkScript::Korean))
    }
}

/// The faces of a script, best first, of one kind: Song, Ming, Mincho and
/// Batang for text set in a serif face, Hei and Gothic otherwise. For a
/// character that has no font of its own (a drawing: Sprints/S35).
pub fn faces_of_script(script: CjkScript, serif: bool) -> &'static [&'static str] {
    match (script, serif) {
        (CjkScript::Chinese, true) => SC_SONG_PROPORTIONAL,
        (CjkScript::Chinese, false) => SC_HEI,
        (CjkScript::Japanese, true) => JP_MINCHO,
        (CjkScript::Japanese, false) => JP_GOTHIC,
        (CjkScript::Korean, true) => KR_SERIF,
        (CjkScript::Korean, false) => KR_GOTHIC,
    }
}

/// Whether a family is a bitmap face kept for characters nothing else has.
pub fn is_last_resort_family(name: &str) -> bool {
    LAST_RESORT.iter().any(|family| name.eq_ignore_ascii_case(family))
}

/// The first of a font and its stand-ins that `installed` has: what a font
/// is drawn in on a machine with those families.
pub fn stand_in_family(asked: &str, installed: impl Fn(&str) -> bool) -> Option<String> {
    std::iter::once(asked).chain(stand_ins(asked).iter().copied()).chain(of_script(asked).iter().copied()).find(|family| installed(family)).map(str::to_string)
}

/// For a Word document: the family to draw a CJK font in when the machine
/// does not have it — the first of its stand-ins, or of the faces of the
/// script its name is written in, that `installed` says is there. `None`
/// for a font that is not a CJK one (wordcraft knows the Latin fonts and
/// their metric twins itself) and for one with no face on the machine.
///
/// `text` is the script of the document's own text. A Japanese font on a
/// document with no kana — the East Asian font of Word's and python-docx's
/// default template, under Chinese text — is drawn in a Chinese face of
/// the same kind: a Japanese face has the characters the two share and
/// not the simplified ones, and a sentence would be set in two fonts.
pub fn word_alternate(asked: &str, text: Option<CjkScript>, installed: impl Fn(&str) -> bool) -> Option<&'static str> {
    let own = cjk_stand_ins(&canonical(asked));
    let first: &[&str] = match (text, own) {
        (Some(CjkScript::Chinese), list) if std::ptr::eq(list, JP_MINCHO) => SC_SONG_PROPORTIONAL,
        (Some(CjkScript::Chinese), list) if std::ptr::eq(list, JP_GOTHIC) || std::ptr::eq(list, JP_GOTHIC_FIXED) => SC_HEI,
        _ => &[],
    };
    first.iter().chain(own).chain(of_script(asked)).copied().find(|family| !family.eq_ignore_ascii_case(asked) && installed(family))
}
/// For a font the table does not know and the machine does not have, when
/// its name is written in a CJK script: the faces of that script (kana or
/// a `ゴシック`/`明朝` in the name is Japanese, Hangul Korean, anything else
/// in Han characters Chinese).
pub fn of_script(asked: &str) -> &'static [&'static str] {
    let has = |from: u32, to: u32| asked.chars().any(|c| (from..=to).contains(&(c as u32)));
    if has(0x3040, 0x30FF) || has(0xFF66, 0xFF9F) {
        JP_GOTHIC
    } else if has(0xAC00, 0xD7AF) || has(0x1100, 0x11FF) {
        KR_GOTHIC
    } else if has(0x4E00, 0x9FFF) {
        SC_HEI
    } else {
        &[]
    }
}

/// Bitmap faces kept for characters nothing else has: better than an empty
/// box, never chosen while an outline face has the character.
pub const LAST_RESORT: &[&str] = &["Unifont", "Unifont-JP", "GNU Unifont"];

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn a_font_is_known_by_either_of_its_names() {
        assert_eq!(canonical("ＭＳ Ｐゴシック"), "ms pゴシック");
        assert_eq!(canonical(" Arial  Cyr "), "arial");
        assert_eq!(stand_ins("ＭＳ Ｐゴシック"), stand_ins("MS PGothic"));
        assert_eq!(stand_ins("宋体"), stand_ins("SimSun"));
        assert_eq!(stand_ins("新細明體"), stand_ins("PMingLiU"));
        assert_ne!(stand_ins("新細明體"), stand_ins("細明體"), "the proportional Ming and the fixed-pitch one");
        assert_eq!(stand_ins("돋움"), stand_ins("Dotum"));
        assert_eq!(stand_ins("Arial Tur"), stand_ins("Arial"));
        assert!(stand_ins("ＭＳ ゴシック").first() == Some(&"IPAGothic"), "a fixed-pitch font gets a fixed-pitch face first");
        assert!(stand_ins("Frutiger 45 Light").is_empty());
    }

    #[test]
    fn a_word_document_is_given_an_alternate_only_for_a_cjk_font() {
        let has = |family: &str| ["IPAGothic", "WenQuanYi Zen Hei", "Liberation Sans"].contains(&family);
        let japanese = cjk_script_of("四半期報告書のまとめ");
        assert_eq!(japanese, Some(CjkScript::Japanese));
        assert_eq!(word_alternate("ＭＳ ゴシック", japanese, has), Some("IPAGothic"));
        assert_eq!(word_alternate("宋体", None, has), Some("WenQuanYi Zen Hei"));
        assert_eq!(word_alternate("HY견고딕", None, has), Some("WenQuanYi Zen Hei"), "by the script of its name");
        assert_eq!(word_alternate("Arial", japanese, has), None, "the engine knows Arial's twin itself");
        assert_eq!(word_alternate("宋体", None, |_| false), None);
    }

    /// Chinese text under a Japanese font name (the default template's East
    /// Asian font) is one Chinese face, not a Japanese one with holes.
    #[test]
    fn a_japanese_font_on_chinese_text_is_drawn_in_a_chinese_face() {
        let has = |family: &str| ["IPAGothic", "IPAPGothic", "WenQuanYi Zen Hei"].contains(&family);
        let chinese = cjk_script_of("质量验收，营业收入第 1 项。Review3");
        assert_eq!(chinese, Some(CjkScript::Chinese));
        assert_eq!(word_alternate("ＭＳ ゴシック", chinese, has), Some("WenQuanYi Zen Hei"));
        assert_eq!(word_alternate("ＭＳ 明朝", chinese, has), Some("WenQuanYi Zen Hei"));
        assert_eq!(cjk_script_of("Quarterly report"), None);
        assert_eq!(cjk_script_of("분기 보고서 2024"), Some(CjkScript::Korean));
    }

    /// The owner's training server (problems/set01): Droid Sans Fallback is
    /// its only CJK family, the Nimbus faces its Arial, Times and Courier.
    /// Every CJK font of the table is drawn there; Calibri has no face with
    /// its widths (install Carlito), and the note of a workbook says so.
    #[test]
    fn the_fonts_of_the_owners_server_serve_every_cjk_font() {
        let list = include_str!("../../../tests/fixtures/reference/fonts-training-server-linux.txt");
        let families: Vec<String> = list.lines().filter_map(|line| line.split(':').next()).flat_map(|names| names.split(',')).map(|name| name.trim().to_ascii_lowercase()).collect();
        let installed = |family: &str| families.iter().any(|f| *f == family.to_ascii_lowercase());
        for font in ["宋体", "新宋体", "黑体", "微软雅黑", "ＭＳ ゴシック", "ＭＳ Ｐゴシック", "ＭＳ 明朝", "メイリオ", "新細明體", "細明體", "微軟正黑體", "돋움", "굴림체", "바탕", "方正姚体"] {
            assert_eq!(stand_in_family(font, installed).as_deref(), Some("Droid Sans Fallback"), "{font}");
            assert_eq!(word_alternate(font, None, installed), Some("Droid Sans Fallback"), "{font}");
        }
        assert_eq!(stand_in_family("Arial", installed).as_deref(), Some("Nimbus Sans"));
        assert_eq!(stand_in_family("Times New Roman", installed).as_deref(), Some("Nimbus Roman"));
        assert_eq!(stand_in_family("Courier New", installed).as_deref(), Some("Nimbus Mono PS"));
        assert_eq!(stand_in_family("Calibri", installed), None);
    }

    #[test]
    fn an_unknown_font_named_in_a_cjk_script_gets_a_face_of_that_script() {
        assert_eq!(of_script("ＨＧ創英角ｺﾞｼｯｸUB"), JP_GOTHIC);
        assert_eq!(of_script("HY견고딕"), KR_GOTHIC);
        assert_eq!(of_script("方正姚体"), SC_HEI);
        assert!(of_script("Frutiger 45 Light").is_empty());
    }
}
