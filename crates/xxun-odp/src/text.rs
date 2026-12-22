//! The text of a slide: `text:p`, `text:h` and `text:list` into paragraphs
//! and runs, with what their styles and spans say.

use deckcraft_model::style::ColorRef;
use deckcraft_model::text::{Align, Anchor, BodyProps, Bullet, Caps, Paragraph, ParaProps, Run, RunKind, RunProps, Spacing, Strike, TextBody};
use roxmltree::Node;

use super::styles::{self, Props, at, is, length, percent};
use super::{Reader, MAX_TEXT};

/// How deep text is followed into the elements that hold it: a file nested
/// further is read flat from there, its text kept.
const MAX_NESTING: usize = 64;

/// What a frame gives its paragraphs before they say anything of their own.
#[derive(Clone, Default)]
pub struct TextCtx {
    /// The frame's `draw:text-style-name`, resolved.
    run: RunProps,
    /// The list styles the paragraph lies in, from the outermost.
    lists: Vec<Option<String>>,
}

impl TextCtx {
    pub fn new(run: RunProps) -> TextCtx {
        TextCtx { run, lists: Vec::new() }
    }
}

impl Reader {
    /// The paragraphs a holder draws: its `text:p`, `text:h` and lists, in
    /// order.
    pub fn paragraphs(&mut self, holder: Node, ctx: &TextCtx) -> TextBody {
        let mut ctx = ctx.clone();
        let mut out = Vec::new();
        self.paragraphs_in(holder, 0, 0, &mut ctx, &mut out);
        TextBody { paragraphs: out, ..Default::default() }
    }

    fn paragraphs_in(&mut self, node: Node, depth: usize, nested: usize, ctx: &mut TextCtx, out: &mut Vec<Paragraph>) {
        if nested > MAX_NESTING {
            return;
        }
        for child in node.children() {
            if is(child, "text:list") {
                // A list of no style of its own goes on in the one around it.
                // A list of headers only is how LibreOffice wraps a title's text: not a level.
                let items = child.children().any(|n| is(n, "text:list-item"));
                if depth < 16 {
                    let own = at(child, "text:style-name").filter(|_| items).map(str::to_string);
                    ctx.lists.push(own.or_else(|| ctx.lists.last().cloned().flatten()).filter(|_| items));
                    self.paragraphs_in(child, depth + usize::from(items), nested + 1, ctx, out);
                    ctx.lists.pop();
                }
            } else if is(child, "text:list-item") || is(child, "text:list-header") || is(child, "text:section") || is(child, "draw:text-box") {
                self.paragraphs_in(child, depth, nested + 1, ctx, out);
            } else if is(child, "text:p") || is(child, "text:h") {
                out.push(self.paragraph(child, depth, ctx));
            }
        }
    }

    fn paragraph(&mut self, p: Node, depth: usize, ctx: &TextCtx) -> Paragraph {
        let style = self.st.resolve(at(p, "text:style-name"), styles::Family::Paragraph);
        let heading = is(p, "text:h");
        let outline = if heading { at(p, "text:outline-level").and_then(|v| v.parse::<u8>().ok()).or(Some(1)) } else { at(p, "text:outline-level").and_then(|v| v.parse::<u8>().ok()) };
        // The paragraph's level: its outline level, else its depth in lists.
        let (level, list) = match outline {
            Some(l) => (l.clamp(1, 9) - 1, self.st.outline_level(l)),
            None => {
                let d = (depth.max(1) - 1).min(8) as u8;
                let props = ctx.lists.iter().rev().flatten().find_map(|name| self.st.list(name, d + 1)).cloned().unwrap_or_default();
                (d, props)
            }
        };
        let listed = outline.is_some() || (depth > 0 && ctx.lists.iter().any(Option::is_some));

        // What a run says: its span, else the paragraph's style, else the
        // frame's text style, else the level's.
        let mut run = run_props(&style, &self.st);
        run.inherit(&ctx.run);
        run.inherit(&run_props(&list, &self.st));
        let mut runs = Vec::new();
        self.inline_children(p, run, 0, &mut runs);

        let mut props = para_props(&style);
        if listed && !runs.is_empty() {
            set_bullet(&list, &self.st, &mut props);
        }
        Paragraph { level, props, runs, ..Default::default() }
    }

    /// The text `node`'s children hold: their text, spans, breaks and spaces.
    fn inline_children(&mut self, node: Node, run: RunProps, nested: usize, out: &mut Vec<Run>) {
        if nested > MAX_NESTING {
            // Nested past what is followed: the text below, as its holder says it.
            for text in node.descendants().filter(Node::is_text) {
                self.push_text(text.text().unwrap_or_default(), run.clone(), out);
            }
            return;
        }
        for child in node.children() {
            if child.is_text() {
                self.push_text(child.text().unwrap_or_default(), run.clone(), out);
            } else if child.is_element() {
                self.inline_element(child, run.clone(), nested, out);
            }
        }
    }

    fn inline_element(&mut self, child: Node, run: RunProps, nested: usize, out: &mut Vec<Run>) {
        let mut run = run;
        if is(child, "text:span") {
            let mut over = run_props(&self.st.resolve(at(child, "text:style-name"), styles::Family::Text), &self.st);
            over.inherit(&run);
            run = over;
        } else if is(child, "text:line-break") {
            out.push(Run { text: String::new(), props: run, kind: RunKind::Break });
            return;
        } else if is(child, "text:tab") {
            self.push_text("\t", run, out);
            return;
        } else if is(child, "text:s") {
            let n = at(child, "text:c").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).min(200);
            self.push_text(&" ".repeat(n), run, out);
            return;
        } else if is(child, "text:a") {
            self.left.links += 1;
        } else if is(child, "text:page-number") {
            out.push(Run { text: child.text().unwrap_or("1").to_string(), props: run, kind: RunKind::Field { field: "slidenum".into() } });
            return;
        } else if is(child, "draw:frame") || is(child, "draw:g") {
            // A picture inside a paragraph: drawn by nobody; its text, if any, is kept.
            return;
        }
        self.inline_children(child, run, nested + 1, out);
    }

    fn push_text(&mut self, text: &str, run: RunProps, out: &mut Vec<Run>) {
        if text.is_empty() || self.text_bytes >= MAX_TEXT {
            return;
        }
        let mut end = text.len().min(MAX_TEXT - self.text_bytes);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.text_bytes += end;
        if end > 0 {
            out.push(Run::with(&text[..end], run));
        }
    }
}

/// What a paragraph's style says of the paragraph itself.
pub fn para_props(style: &Props) -> ParaProps {
    ParaProps {
        align: style.get("fo:text-align").map(|v| match v.trim() {
            "center" => Align::Center,
            "end" | "right" => Align::Right,
            "justify" => Align::Justify,
            _ => Align::Left,
        }),
        margin_left: style.get("fo:margin-left").and_then(length),
        indent: style.get("fo:text-indent").and_then(length),
        line_spacing: style.get("fo:line-height").and_then(|v| percent(v).map(Spacing::Pct).or_else(|| length(v).map(Spacing::Pts))),
        space_before: style.get("fo:margin-top").and_then(length).map(Spacing::Pts),
        space_after: style.get("fo:margin-bottom").and_then(length).map(Spacing::Pts),
        ..ParaProps::default()
    }
}

/// The marker of a list level or an outline level, as the paragraph's bullet.
fn set_bullet(level: &Props, st: &styles::Styles, p: &mut ParaProps) {
    let min_label = level.get("text:min-label-width").and_then(length).unwrap_or(0.0);
    let before = level.get("text:space-before").and_then(length).unwrap_or(0.0);
    p.margin_left = Some(before + min_label);
    p.indent = Some(-min_label);
    if let Some(c) = level.get("text:bullet-char") {
        // The character and what follows it (`•\t`): the character alone is the marker.
        p.bullet = c.chars().next().map(|c| Bullet::Char { char: c.to_string() });
        if let Some(font) = level.get("style:font-name").or_else(|| level.get("fo:font-family")) {
            p.bullet_font = Some(st.font(font));
        }
        // The marker's size as a part of the text's (`45%`).
        p.bullet_size = percent_prop(level);
    } else if level.get("style:num-format").is_some_and(|f| !f.is_empty()) {
        let start_at = level.get("text:start-value").and_then(|v| v.parse().ok()).unwrap_or(1);
        p.bullet = Some(Bullet::AutoNum { scheme: number_scheme(level).into(), start_at });
    } else {
        p.bullet = None;
    }
}

/// A numbered list level as PowerPoint names it: `1`, `a`, `A`, `i`, `I`
/// by `style:num-format`; what follows the number by `style:num-suffix`.
fn number_scheme(level: &Props) -> String {
    let base = match level.get("style:num-format").unwrap_or("1") {
        "a" => "alphaLc",
        "A" => "alphaUc",
        "i" => "romanLc",
        "I" => "romanUc",
        _ => "arabic",
    };
    let end = match level.get("style:num-suffix").unwrap_or(".") {
        ")" => "ParenR",
        "" => "Plain",
        _ => "Period",
    };
    format!("{base}{end}")
}

/// A list level's `fo:font-size` as a part (`45%` → 0.45).
fn percent_prop(level: &Props) -> Option<f64> {
    level.get("fo:font-size").and_then(percent)
}

/// What a body of text's shape says of it.
pub fn body_props(style: &Props) -> BodyProps {
    let mut b = BodyProps::default();
    let padding = style.get("fo:padding").and_then(length);
    b.inset_l = style.get("fo:padding-left").and_then(length).or(padding);
    b.inset_t = style.get("fo:padding-top").and_then(length).or(padding);
    b.inset_r = style.get("fo:padding-right").and_then(length).or(padding);
    b.inset_b = style.get("fo:padding-bottom").and_then(length).or(padding);
    b.anchor = style.get("draw:textarea-vertical-align").map(|v| match v.trim() {
        "middle" => Anchor::Middle,
        "bottom" => Anchor::Bottom,
        "justify" => Anchor::Justified,
        "top" | "" => Anchor::Top,
        _ => Anchor::Top,
    });
    b.wrap = style.get("fo:wrap-option").map(|v| v.trim() != "no-wrap");
    b
}

/// `draw:textarea-horizontal-align`: where a paragraph that says nothing
/// of its own lies in the box.
pub fn body_align(style: &Props) -> Option<Align> {
    match style.get("draw:textarea-horizontal-align")?.trim() {
        "center" => Some(Align::Center),
        "right" => Some(Align::Right),
        "justify" => Some(Align::Justify),
        _ => None,
    }
}

/// What a style says of its runs.
pub fn run_props(style: &Props, st: &styles::Styles) -> RunProps {
    let mut r = RunProps::default();
    if let Some(name) = style.get("style:font-name").or_else(|| style.get("fo:font-family")) {
        r.font = Some(st.font(name));
    }
    if let Some(name) = style.get("style:font-name-asian") {
        r.font_ea = Some(st.font(name));
    }
    if let Some(name) = style.get("style:font-name-complex") {
        r.font_cs = Some(st.font(name));
    }
    if let Some(v) = style.get("fo:font-size") {
        // An absolute size, or a part of what is under it (a span's `75%`).
        if let Some(pt) = length(v) {
            r.size = Some(pt);
        }
    }
    if let Some(v) = style.get("fo:font-weight") {
        r.bold = Some(v.trim() == "bold" || v.trim().parse::<u32>().is_ok_and(|n| n >= 600));
    }
    if let Some(v) = style.get("fo:font-style") {
        r.italic = Some(v.trim() == "italic" || v.trim() == "oblique");
    }
    if let Some(c) = style.get("fo:color").and_then(styles::colour) {
        r.fill = Some(deckcraft_model::Fill::solid(ColorRef::rgb(c)));
    }
    if let Some(v) = style.get("style:text-underline-style") {
        r.underline = Some(if v.trim() == "none" { "none".into() } else { "sng".into() });
    }
    if let Some(v) = style.get("style:text-line-through-style") {
        r.strike = match v.trim() {
            "double" => Some(Strike::Double),
            "none" => Some(Strike::None),
            _ => Some(Strike::Single),
        };
    }
    if let Some(v) = style.get("style:text-position").and_then(text_position) {
        r.baseline = Some(v);
    }
    if let Some(v) = style.get("style:text-transform") {
        r.caps = match v.trim() {
            "uppercase" => Some(Caps::All),
            "small-caps" => Some(Caps::Small),
            _ => None,
        };
    }
    if let Some(d) = style.get("fo:letter-spacing").and_then(length) {
        r.spacing = Some(d);
    }
    r
}

/// `style:text-position`: `super 58%`, `sub` — the shift in thousandths of
/// a percent (as PowerPoint writes it).
fn text_position(v: &str) -> Option<f64> {
    let mut parts = v.split_whitespace();
    match parts.next()? {
        "super" => Some(30_000.0),
        "sub" => Some(-25_000.0),
        _ => None,
    }
}
