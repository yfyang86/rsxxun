//! LOCAL CHANGE (xxun S40). RTF math, read.
//!
//! Word writes an equation into RTF as OMML spelled in control words: `{\mf{\mnum …}{\mden …}}`
//! is `<m:f><m:num>…</m:num><m:den>…</m:den></m:f>`, a run is `{\mr\msty2 x}`, a property's value
//! is the text of its group (`{\mchr \u8721 ?}`, `{\mdegHide on}`). The whole of it sits in
//! `{\mmath{\*\moMath …}}` (inline) or `{\mmath{\*\moMathPara{\*\moMath …}…}}` (display), with a
//! picture of the equation for readers that know no math (`\mmathPict`).
//!
//! This reader had the math destinations among those it skips, so an equation was dropped — and
//! with a display equation the paragraph it is. Here the control words are turned back into OMML
//! text and read by `craft-math`, the reader of the same markup in a `.docx`.

use crate::lex::{Token, Tokens};

/// Deepest nesting of math groups read; deeper ones are dropped with their content.
const MAX_DEPTH: usize = 64;
/// Most elements of one equation.
const MAX_NODES: usize = 20_000;

/// One group of the math markup.
#[derive(Default)]
struct Group {
    /// The OMML element's local name (`f`, `num`, `r`), empty for a group that names none.
    name: String,
    children: Vec<Group>,
    text: String,
    /// A run's `\mscr`, `\msty`, `\mnor`.
    script: Option<i32>,
    style: Option<i32>,
    normal: bool,
}

/// The equations of one `\mmath` group, whose bytes after the word are `inner` (up to, not
/// including, the brace that closes the group): each as OMML text and whether it is displayed.
/// `None` when the markup is not what Word writes; the caller then keeps the characters
/// ([`plain_text`]).
pub(super) fn equations(inner: &[u8]) -> Option<Vec<(String, bool)>> {
    let mut tokens = Tokens::new(inner);
    let mut nodes = 0usize;
    let mut top = Group::default();
    read_children(&mut tokens, &mut top, 0, &mut nodes)?;
    let mut out = Vec::new();
    for g in &top.children {
        match g.name.as_str() {
            "oMath" => out.push((omml(g)?, false)),
            "oMathPara" => {
                for m in g.children.iter().filter(|c| c.name == "oMath") {
                    out.push((omml(m)?, true));
                }
            }
            _ => {}
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The characters of the runs (`\mr`) of a `\mmath` group, in order, whatever is around them:
/// what is kept of an equation that could not be rebuilt.
pub(super) fn plain_text(inner: &[u8]) -> String {
    let mut out = String::new();
    // For each open group: whether it is a run, and whether its first word is still to come.
    let mut groups: Vec<(bool, bool)> = Vec::new();
    let mut skip = 0usize;
    for token in Tokens::new(inner) {
        let in_run = groups.last().is_some_and(|g| g.0);
        match token {
            Token::Open => groups.push((false, true)),
            Token::Close => {
                groups.pop();
            }
            Token::Star => {}
            Token::Word { name, param } => {
                if let Some(group) = groups.last_mut() {
                    if group.1 {
                        *group = (name == "mr", false);
                    }
                }
                if name == "u" && in_run {
                    let code = param.unwrap_or(0);
                    let code = if code < 0 { code + 65_536 } else { code };
                    out.push(u32::try_from(code).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}'));
                    skip = 1;
                }
            }
            Token::Text(bytes) if in_run => {
                let bytes = &bytes[skip.min(bytes.len())..];
                skip = 0;
                out.extend(bytes.iter().map(|b| craft_codepage::cp1252(*b)));
            }
            Token::Hex(b) if in_run => {
                if skip > 0 {
                    skip -= 1;
                } else {
                    out.push(craft_codepage::cp1252(b));
                }
            }
            _ => {}
        }
        if out.len() > 100_000 {
            break;
        }
    }
    out
}

/// Reads tokens into `into` until the group closes or the input ends.
fn read_children(tokens: &mut Tokens, into: &mut Group, depth: usize, nodes: &mut usize) -> Option<()> {
    // After `\uN`, the character that stands for it in old readers is passed over.
    let mut skip = 0usize;
    while let Some(token) = tokens.next() {
        match token {
            Token::Open => {
                *nodes += 1;
                if depth >= MAX_DEPTH || *nodes > MAX_NODES {
                    return None;
                }
                let mut child = Group::default();
                read_group(tokens, &mut child, depth + 1, nodes)?;
                if !child.name.is_empty() {
                    into.children.push(child);
                }
            }
            Token::Close => return Some(()),
            Token::Word { name: "u", param } => {
                let code = param.unwrap_or(0);
                let code = if code < 0 { code + 65_536 } else { code };
                into.text.push(u32::try_from(code).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}'));
                skip = 1;
            }
            Token::Word { name: "mscr", param } => into.script = param,
            Token::Word { name: "msty", param } => into.style = param,
            Token::Word { name: "mnor", param } => into.normal = param != Some(0),
            Token::Word { .. } | Token::Star | Token::Bin(_) => {}
            Token::Hex(b) => {
                if skip > 0 {
                    skip -= 1;
                } else {
                    into.text.push(craft_codepage::cp1252(b));
                }
            }
            Token::Symbol(b) => match b {
                b'\\' | b'{' | b'}' => into.text.push(char::from(b)),
                b'~' => into.text.push('\u{A0}'),
                _ => {}
            },
            Token::Text(bytes) => {
                let bytes = &bytes[skip.min(bytes.len())..];
                skip = 0;
                into.text.extend(bytes.iter().map(|b| craft_codepage::cp1252(*b)));
            }
        }
    }
    Some(())
}

/// Reads one group, just opened: its name from its first control word, then its content. A
/// group that is not math (formatting, the fallback picture) is read past.
fn read_group(tokens: &mut Tokens, group: &mut Group, depth: usize, nodes: &mut usize) -> Option<()> {
    let mut peek = tokens.clone();
    let mut first = peek.next();
    if matches!(first, Some(Token::Star)) {
        first = peek.next();
    }
    match first {
        Some(Token::Word { name, .. }) if name != "mmathPict" && name != "mctrlPr" && name.len() > 1 && name.starts_with('m') && element(&name[1..]) => {
            group.name = name[1..].to_string();
            *tokens = peek;
            read_children(tokens, group, depth, nodes)
        }
        // Anything else: to its closing brace, nothing kept.
        _ => {
            let mut open = 1usize;
            for token in tokens.by_ref() {
                match token {
                    Token::Open => open += 1,
                    Token::Close => {
                        open -= 1;
                        if open == 0 {
                            return Some(());
                        }
                    }
                    _ => {}
                }
            }
            Some(())
        }
    }
}

/// Whether `name` is an OMML element this reader writes out: the structures, their parts and
/// their properties. (A name outside the list is formatting or something newer; its group is
/// read past.)
fn element(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "oMath", "oMathPara", "oMathParaPr", "r", "f", "fPr", "num", "den", "rad", "radPr", "deg", "e", "sSup", "sSupPr", "sSub", "sSubPr", "sSubSup",
        "sSubSupPr", "sPre", "sPrePr", "sub", "sup", "nary", "naryPr", "func", "funcPr", "fName", "d", "dPr", "m", "mPr", "mr", "mcs", "mc", "mcPr",
        "acc", "accPr", "bar", "barPr", "box", "boxPr", "borderBox", "borderBoxPr", "groupChr", "groupChrPr", "limLow", "limLowPr", "limUpp",
        "limUppPr", "lim", "eqArr", "eqArrPr", "phant", "phantPr", "chr", "begChr", "endChr", "sepChr", "pos", "vertJc", "limLoc", "jc", "type",
        "degHide", "subHide", "supHide", "grow", "count", "mcJc", "baseJc", "maxDist", "objDist", "rSp", "rSpRule", "cGp", "cGpRule", "cSp", "plcHide",
        "show", "zeroWid", "zeroAsc", "zeroDesc", "transp", "opEmu", "noBreak", "diff", "aln", "hideTop", "hideBot", "hideLeft", "hideRight",
        "strikeH", "strikeV", "strikeBLTR", "strikeTLBR",
    ];
    NAMES.contains(&name)
}

/// The elements whose group holds a value, not structure: `{\mchr \u8721 ?}` is `m:chr` with
/// `m:val="∑"`.
fn is_value(name: &str) -> bool {
    !matches!(
        name,
        "oMath" | "oMathPara" | "oMathParaPr" | "r" | "f" | "fPr" | "num" | "den" | "rad" | "radPr" | "deg" | "e" | "sSup" | "sSupPr" | "sSub" | "sSubPr"
            | "sSubSup" | "sSubSupPr" | "sPre" | "sPrePr" | "sub" | "sup" | "nary" | "naryPr" | "func" | "funcPr" | "fName" | "d" | "dPr" | "m" | "mPr"
            | "mr" | "mcs" | "mc" | "mcPr" | "acc" | "accPr" | "bar" | "barPr" | "box" | "boxPr" | "borderBox" | "borderBoxPr" | "groupChr" | "groupChrPr"
            | "limLow" | "limLowPr" | "limUpp" | "limUppPr" | "lim" | "eqArr" | "eqArrPr" | "phant" | "phantPr"
    )
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Not XML characters.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
}

/// One `oMath` group as OMML text.
fn omml(math: &Group) -> Option<String> {
    let mut out = String::from("<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\">");
    for child in &math.children {
        write(child, &mut out);
    }
    out.push_str("</m:oMath>");
    Some(out)
}

fn write(g: &Group, out: &mut String) {
    match g.name.as_str() {
        "r" => {
            out.push_str("<m:r>");
            let script = match g.script {
                Some(1) => Some("script"),
                Some(2) => Some("fraktur"),
                Some(3) => Some("double-struck"),
                Some(4) => Some("sans-serif"),
                Some(5) => Some("monospace"),
                _ => None,
            };
            let style = match g.style {
                Some(0) => Some("p"),
                Some(1) => Some("b"),
                Some(3) => Some("bi"),
                _ => None,
            };
            if g.normal || script.is_some() || style.is_some() {
                out.push_str("<m:rPr>");
                if g.normal {
                    out.push_str("<m:nor/>");
                }
                if let Some(v) = script {
                    out.push_str(&format!("<m:scr m:val=\"{v}\"/>"));
                }
                if let Some(v) = style {
                    out.push_str(&format!("<m:sty m:val=\"{v}\"/>"));
                }
                out.push_str("</m:rPr>");
            }
            out.push_str("<m:t xml:space=\"preserve\">");
            escape(&g.text, out);
            out.push_str("</m:t></m:r>");
        }
        name if is_value(name) => {
            let value = g.text.trim();
            out.push_str(&format!("<m:{name}"));
            if !value.is_empty() {
                out.push_str(" m:val=\"");
                escape(value, out);
                out.push('"');
            }
            out.push_str("/>");
        }
        name => {
            out.push_str(&format!("<m:{name}>"));
            for child in &g.children {
                write(child, out);
            }
            out.push_str(&format!("</m:{name}>"));
        }
    }
}
