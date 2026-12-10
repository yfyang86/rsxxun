//! LOCAL CHANGE (xxun S40). Tests of xxun's changes to this reader.

use super::*;

fn paras(rtf: &[u8]) -> Vec<Para> {
    parse(rtf).expect("reads").blocks.into_iter().filter_map(|b| if let FBlock::Para(p) = b { Some(p) } else { None }).collect()
}

const LISTS: &str = r"{\rtf1\ansi{\*\listtable
{\list\listtemplateid1{\listlevel\levelnfc255\levelstartat1{\leveltext \'00;}{\levelnumbers;}}{\listlevel\levelnfc255\levelstartat1{\leveltext \'00;}{\levelnumbers;}}\listid1}
{\list\listtemplateid2{\listlevel\levelnfc0\levelstartat1{\leveltext \'02\'00.;}{\levelnumbers\'01;}}{\listlevel\levelnfc4\levelstartat1{\leveltext \'02\'01);}{\levelnumbers\'01;}}\listid2}
{\list\listtemplateid3{\listlevel\levelnfc23\levelstartat1{\leveltext \'01\u8226 ?;}{\levelnumbers;}}\listid3}}
{\listoverridetable{\listoverride\listid1\listoverridecount0\ls1}{\listoverride\listid2\listoverridecount0\ls2}{\listoverride\listid3\listoverridecount0\ls3}}
\pard\outlinelevel0\ilvl0\ls1 Heading\par
\pard\ilvl0\ls2 One\par
\pard\ilvl1\ls2 Sub\par
\pard Plain between\par
\pard\ilvl0\ls2 Two\par
\pard\ilvl0\ls3 Dot\par
\pard\ilvl0\ls9 No such list\par}";

/// A level that shows nothing gives its paragraphs no list at all (LibreOffice's outline, which
/// its headings are in); a paragraph says which list it is in, so a list goes on after a plain
/// paragraph and the list after it is another one.
#[test]
fn lists_keep_their_identity_and_a_silent_list_has_no_mark() {
    use craft_wordmodel::section::NumFormat;
    let p = paras(LISTS.as_bytes());
    let list = |i: usize| p[i].list;
    assert_eq!(p[0].text(), "Heading");
    assert!(list(0).is_none(), "the heading is in no list: {:?}", list(0));
    let (one, sub, two, dot) = (list(1).unwrap(), list(2).unwrap(), list(4).unwrap(), list(5).unwrap());
    assert!(list(3).is_none());
    assert_eq!((one.list, sub.list, two.list), (2, 2, 2), "one list, before and after the plain paragraph");
    assert_eq!((one.level, sub.level), (0, 1));
    assert!(one.ordered && sub.ordered && !dot.ordered);
    assert_eq!(sub.label.map(|l| (l.format, l.suffix.as_str().to_string())), Some((NumFormat::LowerLetter, ")".to_string())));
    assert_eq!(dot.list, 3, "another list");
    // A list the file does not define: an item still, of no stated list.
    assert_eq!(list(6).map(|l| l.list), Some(0));
}

const MATH: &str = r"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0 Cambria Math;}}
\pard The roots are {\mmath{\*\moMath{\rtlch\fcs1 \af0 \ltrch\fcs0 \f0\insrsid1 }{\mr\mscr0\msty2 x}{\mr\mscr0\msty2 =}{\mf{\mfPr{\mctrlPr\f0 }}{\mnum{\mr\mscr0\msty2 -b\'b1}{\mrad{\mradPr{\mdegHide on}{\mctrlPr\f0 }}{\mdeg}{\me{\msSup{\me{\mr\mscr0\msty2 b}}{\msup{\mr\mscr0\msty2 2}}}{\mr\mscr0\msty2 -4ac}}}}{\mden{\mr\mscr0\msty2 2a}}}}{\mmathPict{\*\mmathPr}{\pict\pngblip\picw1\pich1 89504e47}}} for any a.\par
\pard {\mmath{\*\moMathPara{\moMathParaPr{\mjc centerGroup}}{\*\moMath{\mnary{\mnaryPr{\mchr \u8721 ?}{\mlimLoc undOvr}{\mctrlPr\f0 }}{\msub{\mr\mscr0\msty2 i=1}}{\msup{\mr\mscr0\msty2 n}}{\me{\msSub{\me{\mr\mscr0\msty2 x}}{\msub{\mr\mscr0\msty2 i}}}}}{\mr\mscr0\msty2 =}{\mfunc{\mfName{\mr\mscr0\msty0 sin}}{\me{\md{\mdPr{\mctrlPr\f0 }}{\me{\mr\mscr0\msty2 \u952 ?}}}}}}{\*\moMath{\mr\mnor where }{\mr\mscr0\msty2 \u8722 ?1<x}}}}\par
\pard A price of $5 or $6 is not math.\par
\pard Odd: {\mmath{\mwhatever{\mr\msty2 a+\u946 ?}}{\mr\msty2 =c}} kept.\par}";

/// An equation in RTF's math markup is an equation of the document — inline in its sentence, or
/// each `oMath` of a display paragraph — and no longer nothing. Markup that is not Word's keeps
/// the characters of its runs as text, and is counted.
#[test]
fn rtf_math_is_read_as_equations() {
    let _ = take_math_not_read();
    let p = paras(MATH.as_bytes());
    let equations = |para: &Para| -> Vec<(String, bool)> {
        para.inlines.iter().filter_map(|i| if let Inline::Equation { linear, display } = i { Some((linear.clone(), *display)) } else { None }).collect()
    };
    // Inline: one equation between the two halves of the sentence.
    let first = equations(&p[0]);
    assert_eq!(first.len(), 1);
    assert!(!first[0].1, "inline");
    let linear = &first[0].0;
    for part in ["x=", "√", "b^2", "-4ac", "/2a", "±"] {
        assert!(linear.contains(part), "{part:?} not in {linear:?}");
    }
    assert!(p[0].text().starts_with("The roots are ") && p[0].text().ends_with(" for any a."), "{:?}", p[0].text());
    assert!(!p[0].text().contains("89504e47"), "the fallback picture's data is not text");
    // Display: both equations of the paragraph, which used to be lost whole.
    let second = equations(&p[1]);
    assert_eq!(second.len(), 2, "{second:?}");
    assert!(second.iter().all(|(_, display)| *display));
    assert!(second[0].0.contains('∑') && second[0].0.contains("i=1") && second[0].0.contains("sin") && second[0].0.contains('θ'), "{:?}", second[0].0);
    assert!(second[1].0.contains("where") && second[1].0.contains("−1<x"), "{:?}", second[1].0);
    // Not math.
    assert!(equations(&p[2]).is_empty());
    assert_eq!(p[2].text(), "A price of $5 or $6 is not math.");
    // Not Word's markup: the characters, as text, and a count.
    assert!(equations(&p[3]).is_empty());
    assert_eq!(p[3].text(), "Odd: a+β=c kept.");
}

#[test]
fn math_that_cannot_be_rebuilt_is_counted_once() {
    let _ = take_math_not_read();
    let _ = paras(MATH.as_bytes());
    assert_eq!(take_math_not_read(), 1);
    assert_eq!(take_math_not_read(), 0);
    // Hostile nesting ends; nothing panics.
    let deep = format!(r"{{\rtf1 a{{\mmath{}{}}}b\par}}", r"{\*\moMath{\me".repeat(500), "}}".repeat(500));
    let p = paras(deep.as_bytes());
    assert!(p[0].text().starts_with('a') && p[0].text().ends_with('b'), "{:?}", p[0].text());
    let unclosed = br"{\rtf1 a{\mmath{\*\moMath{\mr x".to_vec();
    let _ = parse(&unclosed);
}

/// LOCAL CHANGE (xxun S41). An empty paragraph carries the size and font in effect at its
/// `\par` — its mark's, which is what makes it tall or short — and a paragraph with text does
/// not need one.
#[test]
fn an_empty_paragraphs_mark_keeps_its_size() {
    let rtf = br"{\rtf1\ansi{\fonttbl{\f0 Times New Roman;}{\f1 Arial;}}\pard\plain\fs21 {\f1\fs2 \par}\pard\plain\fs24 Text\par\pard\plain\par}";
    let p = paras(rtf);
    let mark = p[0].mark.as_deref().expect("the empty paragraph has a mark");
    assert_eq!(mark.size, Some(1.0));
    assert_eq!(mark.font.as_deref(), Some("Arial"));
    assert_eq!(p[1].text(), "Text");
    assert!(p[1].mark.is_none());
}
