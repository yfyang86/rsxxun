//! Markdown from the common IR.
//!
//! One projection with fixed rules; the IR stays the source of truth.
//!
//! Text documents:
//!
//! - headings with their number, and the bookmark a table of contents
//!   points at written as an anchor;
//! - paragraphs, code fences, math (`$ … $` inside text, `\[ … \]` on
//!   lines of its own), footnotes;
//! - lists: an item's label as the source counts it, on a marker Markdown
//!   reads as a list;
//! - pipe tables: the header rows folded into one, a cell that spans
//!   columns shown once, a cell merged over rows holding its column;
//! - pictures, with the caption under them as their alt text;
//! - a comment as a quote with the author where it is anchored, in a
//!   section at the end, both, or nowhere;
//! - page headers and footers at the close, one entry per distinct text.
//!
//! A workbook has its own writer (`render::sheets`): a sheet is a pipe
//! table with its addresses, written row by row. A deck too (`render::decks`):
//! a slide is a heading, its picture, and its blocks in natural reading
//! order. Read by anydoc, both are text.
//!
//! What the reader could not carry is an HTML comment at the top: an agent
//! sees it, a person does not.

use std::collections::{HashMap, HashSet};

use crate::ir::{
    plain_text, Align, Baseline, Block, BlockKind, Bundle, CharProps, Comment, Figure, Field, Heading, Inline, Ir, Kind,
    LinkTarget, List, Marker, Media, Note, ResourceId, Section, StoryVariant, Table,
};

use super::gfm::{anchor_slug, backtick_fence_len, escape_text, guard_line, styled, url_target, Nest};

/// Where comments appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CommentPlacement {
    /// A quote with the author, after the block the comment is anchored to.
    #[default]
    Inline,
    /// A section at the end of the file.
    End,
    /// Both.
    Both,
    /// Not in the Markdown; the IR still has them.
    Off,
}

#[derive(Debug, Clone, Default)]
pub struct MarkdownOptions {
    pub comments: CommentPlacement,
}

/// Render a bundle to Markdown. `links` maps each resource id to the URL
/// (relative link target) the Markdown should reference.
pub fn render(bundle: &Bundle, links: &HashMap<ResourceId, String>, options: &MarkdownOptions) -> String {
    let mut renderer = Renderer::new(&bundle.ir, links, options);
    let (body, comments) = match &bundle.ir.kind {
        Kind::Text(text) => (&text.body[..], &text.comments[..]),
        Kind::Flow(blocks) => (blocks.as_slice(), &[][..]),
        // A workbook is written sheet by sheet; it has its own writer.
        Kind::Sheets(_) => return super::sheets::to_markdown(bundle, links).unwrap_or_else(|e| {
            format!("<!-- xxun could not write the workbook: {e} -->\n")
        }),
        // A deck is written slide by slide; it has its own writer.
        Kind::Slides(_) => {
            return super::decks::to_markdown(bundle, links, options);
        }
    };
    let mut parts = vec![loss_comment(&bundle.ir.losses), renderer.blocks(body)];
    renderer.append_notes(comments, &mut parts);
    if let Kind::Text(text) = &bundle.ir.kind {
        parts.push(stories(&text.sections, &mut renderer));
    }
    join(parts)
}

pub(super) fn join(parts: Vec<String>) -> String {
    let mut out = parts.into_iter().filter(|p| !p.trim().is_empty()).collect::<Vec<_>>().join("\n\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

pub(crate) fn loss_comment(losses: &[crate::ir::Loss]) -> String {
    if losses.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = losses
        .iter()
        .map(|loss| match &loss.detail {
            Some(detail) => format!("{} ({}): {}", loss.feature, loss.count, detail),
            None => format!("{} ({})", loss.feature, loss.count),
        })
        .collect();
    format!("<!-- xxun did not carry: {} -->", lines.join("; "))
}

pub(super) struct Renderer<'a> {
    links: &'a HashMap<ResourceId, String>,
    options: &'a MarkdownOptions,
    /// The document's footnotes and endnotes.
    notes: &'a [Note],
    /// Note id -> its number, in first-reference order.
    note_numbers: HashMap<String, usize>,
    /// Note ids in first-reference order, as met while rendering.
    referenced: Vec<String>,
    comments: HashMap<String, &'a Comment>,
    /// Comments already shown where they are anchored.
    shown: HashSet<String>,
    /// Comments whose anchor was met in the block just rendered.
    anchored: Vec<String>,
    /// The hints of the paragraph being rendered; a run is marked only
    /// where it differs from them.
    base: CharProps,
    /// Inside a page header or footer.
    page_story: bool,
    /// Fields open whose result is not shown.
    hidden_field: usize,
}

impl<'a> Renderer<'a> {
    pub(super) fn new(ir: &'a Ir, links: &'a HashMap<ResourceId, String>, options: &'a MarkdownOptions) -> Self {
        let mut comments = HashMap::new();
        match &ir.kind {
            Kind::Text(text) => text.comments.iter().for_each(|c| {
                comments.insert(c.id.clone(), c);
            }),
            Kind::Slides(slides) => {
                for slide in &slides.slides {
                    for comment in &slide.comments {
                        comments.insert(comment.id.clone(), comment);
                    }
                }
            }
            Kind::Flow(_) | Kind::Sheets(_) => {}
        }
        let notes: &'a [Note] = match &ir.kind {
            Kind::Text(text) => &text.notes,
            Kind::Flow(_) | Kind::Sheets(_) | Kind::Slides(_) => &[],
        };
        let note_numbers = note_order(ir).into_iter().enumerate().map(|(i, id)| (id, i + 1)).collect();
        Renderer {
            links,
            options,
            notes,
            note_numbers,
            referenced: Vec::new(),
            comments,
            shown: HashSet::new(),
            anchored: Vec::new(),
            base: CharProps::default(),
            page_story: false,
            hidden_field: 0,
        }
    }

    fn blocks(&mut self, blocks: &'a [Block]) -> String {
        self.each(blocks.iter())
    }

    /// Blocks in the given order, each as it is: no caption is folded into
    /// a picture (on a slide a caption is a shape of its own, at its place).
    pub(super) fn each_plain(&mut self, blocks: impl Iterator<Item = &'a Block>) -> String {
        let mut parts: Vec<String> = Vec::new();
        for block in blocks {
            if let Some(text) = self.block(block) {
                parts.push(text);
            }
            parts.extend(self.take_anchored_comments());
        }
        parts.join("\n\n")
    }

    /// Blocks in the given order, with the comments anchored in them. A
    /// picture on a line of its own takes the caption under it as its alt
    /// text: all of it when it is short, its first sentence when it runs
    /// long and stays a paragraph of its own.
    fn each(&mut self, blocks: impl Iterator<Item = &'a Block>) -> String {
        let blocks: Vec<&Block> = blocks.collect();
        let mut parts: Vec<String> = Vec::new();
        // Where in `parts` a picture without alt text waits for its caption.
        let mut picture: Option<usize> = None;
        for block in blocks {
            if let Some(text) = self.block(block) {
                let centered = matches!(&block.kind, BlockKind::Paragraph(p) if p.props.align == Align::Center);
                match picture.filter(|_| is_caption(&text, centered)) {
                    Some(at) => {
                        let plain = plain_text(std::slice::from_ref(block));
                        let short = text.chars().count() <= SHORT_CAPTION;
                        let alt = if short { plain.trim().to_string() } else { first_sentence(&plain) };
                        let line = parts[at].clone();
                        parts[at] = with_alt(&line, &alt);
                        picture = None;
                        if !short {
                            parts.push(text);
                        }
                    }
                    None => {
                        picture = bare_picture(&text).then_some(parts.len());
                        parts.push(text);
                    }
                }
            }
            parts.extend(self.take_anchored_comments());
        }
        parts.join("\n\n")
    }

    /// The comments anchored inside what was just rendered, when they go
    /// inline.
    fn take_anchored_comments(&mut self) -> Vec<String> {
        let anchored = std::mem::take(&mut self.anchored);
        if !matches!(self.options.comments, CommentPlacement::Inline | CommentPlacement::Both) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for id in anchored {
            if !self.shown.insert(id.clone()) {
                continue;
            }
            // The reference outlives the borrow of `self`.
            if let Some(comment) = self.comments.get(&id).copied() {
                let body = self.blocks(&comment.blocks);
                let who = who(comment);
                out.push(format!("> **{who}**: {}", body.replace('\n', "\n> ")));
            }
        }
        out
    }

    fn block(&mut self, block: &'a Block) -> Option<String> {
        if block.decorative {
            return None;
        }
        match &block.kind {
            BlockKind::Paragraph(paragraph) => self.in_context(paragraph.base.clone(), |r| r.paragraph(&paragraph.runs)),
            BlockKind::Heading(heading) => self.in_context(heading.base.clone(), |r| r.heading(heading)),
            BlockKind::List(list) => self.list(list),
            BlockKind::Table(table) => self.table(table),
            BlockKind::Figure(figure) => Some(self.figure(figure)),
            BlockKind::Code { language, text } => {
                let fence = "`".repeat(backtick_fence_len(text).max(3));
                Some(format!("{fence}{}\n{text}\n{fence}", language.as_deref().unwrap_or("")))
            }
            BlockKind::Math { latex } => {
                let latex = latex.trim();
                (!latex.is_empty()).then(|| format!("\\[\n{latex}\n\\]"))
            }
            BlockKind::Quote { children } => quote(self.blocks(children)),
            // A field shows its result.
            BlockKind::Field(Field { result, .. }) => Some(self.blocks(result)).filter(|s| !s.is_empty()),
            BlockKind::CommentRef(comment) => {
                if !comment.start {
                    self.anchored.push(comment.id.clone());
                }
                None
            }
            // Page and column breaks are layout; line breaks come from the inlines.
            BlockKind::Break { .. } => None,
            BlockKind::Rule => Some("---".into()),
            BlockKind::Group { children } => Some(self.blocks(children)).filter(|s| !s.is_empty()),
            // Children in natural reading order: top to bottom, then left to right.
            BlockKind::Canvas { children } => {
                let mut ordered: Vec<&'a Block> = children.iter().collect();
                ordered.sort_by(|a, b| {
                    match (a.frame, b.frame) {
                        (Some(a), Some(b)) => (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap_or(std::cmp::Ordering::Equal),
                        // What has no frame comes first.
                        (None, Some(_)) => std::cmp::Ordering::Less,
                        (Some(_), None) => std::cmp::Ordering::Greater,
                        (None, None) => std::cmp::Ordering::Equal,
                    }
                });
                Some(self.each(ordered.into_iter())).filter(|s| !s.is_empty())
            }
        }
    }

    /// Render with the hints of the enclosing paragraph in effect.
    fn in_context(&mut self, base: CharProps, render: impl FnOnce(&mut Self) -> Option<String>) -> Option<String> {
        let outer = std::mem::replace(&mut self.base, base);
        let result = render(self);
        self.base = outer;
        result
    }

    fn paragraph(&mut self, runs: &[Inline]) -> Option<String> {
        // A leading checkbox renders as a GFM task list marker.
        let mut out = String::new();
        let mut runs = runs;
        if let Some(Inline::Checkbox { checked }) = runs.first() {
            out.push_str(if *checked { "[x] " } else { "[ ] " });
            runs = &runs[1..];
        }
        out.push_str(&self.inlines(runs, Nest::Normal));
        let text = out.lines().map(guard_line).collect::<Vec<_>>().join("\n");
        // Spaces typed in front of a paragraph (a slide's text is often set
        // centred by hand) would open a code block in Markdown.
        let text = text.trim_start();
        (!text.trim().is_empty()).then(|| text.to_string())
    }

    fn heading(&mut self, heading: &Heading) -> Option<String> {
        // A bookmark at the start of a heading is what a table of contents
        // points at.
        let anchor = match heading.runs.first() {
            Some(Inline::Bookmark { id }) if !id.is_empty() && !id.contains(['"', '<', '>', '&']) => {
                format!("<a id=\"{id}\"></a>\n\n")
            }
            _ => String::new(),
        };
        let text = self.inlines(&heading.runs, Nest::Normal);
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        // Markdown stops at six; deeper levels share the last one.
        let level = usize::from(heading.level.clamp(1, 6));
        // A numbered heading keeps its number: "2.1", "第3章", "A".
        let text = match heading.number.as_deref().filter(|number| !number.is_empty()) {
            Some(number) => format!("{number} {text}"),
            None => text.to_string(),
        };
        Some(format!("{anchor}{} {}", "#".repeat(level), guard_line(&text)))
    }

    fn list(&mut self, list: &'a List) -> Option<String> {
        if list.items.is_empty() {
            return None;
        }
        let mut rendered = Vec::new();
        let mut loose = false;
        for (i, item) in list.items.iter().enumerate() {
            // A level opened only to carry a deeper one holds nothing.
            if item.blocks.is_empty() {
                continue;
            }
            let n = list.start.saturating_add(i as u64);
            let label = item.marker_label.as_deref().filter(|label| !label.is_empty());
            let marker = match (label, list.ordered, list.marker) {
                // A decimal label is an ordered marker Markdown knows.
                (Some(label), _, _) => match decimal(label) {
                    Some(n) => format!("{n}. "),
                    // Any other label stays as text on a bullet: "a)", "1.1.", "（一）".
                    None => format!("- {label}{}", label_gap(label)),
                },
                (None, false, _) => "- ".to_string(),
                // Markdown lists count in digits only.
                (None, true, Some(Marker::LowerAlpha)) => format!("- {}. ", alpha(n)),
                (None, true, Some(Marker::UpperAlpha)) => format!("- {}. ", alpha(n).to_uppercase()),
                (None, true, Some(Marker::LowerRoman)) => format!("- {}. ", roman(n)),
                (None, true, Some(Marker::UpperRoman)) => format!("- {}. ", roman(n).to_uppercase()),
                // Decimal and the other numbering systems keep their number.
                (None, true, _) => format!("{n}. "),
            };
            // Two paragraphs in an item need a blank line between them; a
            // paragraph and the list under it do not, and the list stays tight.
            let is_text = |block: &Block| matches!(block.kind, BlockKind::Paragraph(_) | BlockKind::Heading(_));
            let mut body = String::new();
            let mut previous: Option<&Block> = None;
            for block in &item.blocks {
                if block.decorative {
                    continue;
                }
                let Some(part) = self.block(block) else { continue };
                if !body.is_empty() {
                    let blank = previous.is_some_and(|above| is_text(above) && is_text(block));
                    body.push_str(if blank { "\n\n" } else { "\n" });
                }
                body.push_str(&part);
                previous = Some(block);
            }
            loose |= body.contains("\n\n");
            let indent = " ".repeat(marker.chars().count());
            let mut lines = body.lines();
            let first = lines.next().unwrap_or("");
            let mut text = format!("{marker}{}", guard_line(first));
            for line in lines {
                text.push('\n');
                if line.is_empty() {
                    loose = true;
                } else {
                    text.push_str(&indent);
                    text.push_str(line);
                }
            }
            rendered.push(text);
        }
        Some(rendered.join(if loose { "\n\n" } else { "\n" }))
    }

    /// A pipe table. Markdown has no spans: a cell that covers several
    /// columns keeps its text in the first and leaves the others empty; the
    /// rows a cell covers through a row span hold an empty cell in its place.
    /// The header rows fold into the one Markdown has: a column is named by
    /// the header cells over it, from the band down to the column's own.
    fn table(&mut self, table: &'a Table) -> Option<String> {
        let cols = table.col_count as usize;
        if table.rows.is_empty() || cols == 0 {
            return None;
        }
        let sep = format!("|{}|", vec!["---"; cols].join("|"));
        let header_rows = (table.header_rows as usize).min(table.rows.len());
        let mut lines: Vec<String> = Vec::new();
        // Per column: rows that an earlier cell still covers.
        let mut covered = vec![0usize; cols];
        // Per column: the names the header rows give it.
        let mut names: Vec<Vec<String>> = vec![Vec::new(); cols];
        for (ri, row) in table.rows.iter().enumerate() {
            let mut cells = vec![String::new(); cols];
            let mut col = (row.grid_before as usize).min(cols);
            for cell in &row.cells {
                while col < cols && covered[col] > 0 {
                    col += 1;
                }
                if col >= cols {
                    break;
                }
                let mut body: Vec<String> = Vec::new();
                for block in &cell.blocks {
                    match &block.kind {
                        // Markdown has no list inside a table cell.
                        BlockKind::List(list) => body.extend(self.cell_list(list, 0)),
                        _ => body.extend(self.block(block)),
                    }
                }
                let text = one_line(&body);
                let over = (col + cell.col_span as usize).min(cols);
                if ri < header_rows {
                    for name in &mut names[col..over] {
                        if !text.is_empty() && name.last() != Some(&text) {
                            name.push(text.clone());
                        }
                    }
                }
                cells[col] = text;
                // This row and the rows the cell spans; one is used up below.
                for left in covered.iter_mut().take(over).skip(col) {
                    *left = cell.row_span as usize;
                }
                col += cell.col_span.max(1) as usize;
            }
            for left in covered.iter_mut() {
                *left = left.saturating_sub(1);
            }
            if ri >= header_rows {
                lines.push(format!("| {} |", cells.join(" | ")));
            }
        }
        // GFM tables need a header row: an empty one when the source had none.
        let names: Vec<String> = names.iter().map(|name| name.join("<br>")).collect();
        let mut out = vec![format!("| {} |", names.join(" | ")), sep];
        out.extend(lines);
        let mut out = out.join("\n");
        let caption = self.blocks(table.caption.as_deref().unwrap_or(&[]));
        if !caption.is_empty() {
            out.push_str("\n\n");
            out.push_str(&caption);
        }
        Some(out)
    }

    /// A list inside a table cell: one item to a line, its label (or a dash)
    /// in front and a list within the item indented.
    fn cell_list(&mut self, list: &'a List, depth: usize) -> Vec<String> {
        let mut out = Vec::new();
        for (i, item) in list.items.iter().enumerate() {
            if item.blocks.is_empty() {
                continue;
            }
            let marker = match item.marker_label.as_deref().filter(|label| !label.is_empty()) {
                Some(label) => format!("{label}{}", label_gap(label)),
                None if list.ordered => format!("{}. ", list.start.saturating_add(i as u64)),
                None => "- ".to_string(),
            };
            let mut lines = Vec::new();
            for block in &item.blocks {
                match &block.kind {
                    BlockKind::List(inner) => lines.extend(self.cell_list(inner, depth + 1)),
                    _ => lines.extend(self.block(block)),
                }
            }
            let indent = "&nbsp;&nbsp;&nbsp;&nbsp;".repeat(depth);
            for (k, line) in lines.iter().enumerate() {
                out.push(format!("{indent}{}{line}", if k == 0 { marker.as_str() } else { "" }));
            }
        }
        out
    }

    fn figure(&mut self, figure: &'a Figure) -> String {
        let url = match (figure.resource, &figure.src) {
            (Some(id), _) => self.links.get(&id).cloned(),
            (None, src) => src.as_deref().map(url_target),
        };
        let mut parts: Vec<String> = Vec::new();
        match (&figure.media, url) {
            // A chart is its data: what an agent or a database can use. The
            // drawing of it is in the slide's picture.
            (Media::Chart(chart), _) => parts.push(chart_table(chart, &figure.alt)),
            // A video or an audio clip is not a picture: a link to its file.
            (Media::Video | Media::Audio, Some(url)) => parts.push(format!("[{}]({url})", escape_text(&figure.alt))),
            (_, Some(url)) => parts.push(format!("![{}]({})", escape_text(&figure.alt), url)),
            (_, None) if !figure.alt.is_empty() => parts.push(escape_text(&figure.alt)),
            (_, None) => {}
        }
        let caption = self.blocks(&figure.caption);
        if !caption.is_empty() {
            parts.push(caption);
        }
        parts.join("\n\n")
    }

    fn inlines(&mut self, inlines: &[Inline], nest: Nest) -> String {
        let mut out = String::new();
        for inline in inlines {
            // Inside a field whose result is not shown.
            if self.hidden_field > 0 {
                if matches!(inline, Inline::FieldEnd) {
                    self.hidden_field -= 1;
                }
                continue;
            }
            match inline {
                Inline::Text { text, props } => {
                    if props.hidden {
                        continue;
                    }
                    // A heading is bold by itself: mark only what departs
                    // from the paragraph's own style.
                    let hints = CharProps {
                        bold: props.bold && !self.base.bold,
                        italic: props.italic && !self.base.italic,
                        strike: props.strike && !self.base.strike,
                        ..props.clone()
                    };
                    let text = styled(text, hints.marker_style(), nest);
                    // Markdown has no underline or baseline shift; inline HTML
                    // keeps the hint.
                    let text = if props.underline { format!("<u>{text}</u>") } else { text };
                    let text = match props.baseline {
                        Baseline::Normal => text,
                        Baseline::Super => format!("<sup>{text}</sup>"),
                        Baseline::Sub => format!("<sub>{text}</sub>"),
                    };
                    out.push_str(&text);
                }
                Inline::LineBreak => out.push_str("\\\n"),
                Inline::Tab => out.push(' '),
                Inline::Link { target, runs } => {
                    let label = self.inlines(runs, Nest::InLink);
                    let label = label.trim();
                    if label.is_empty() {
                        continue;
                    }
                    match target {
                        LinkTarget::External(url) | LinkTarget::Relative(url) => {
                            out.push_str(&format!("[{label}]({})", url_target(url)));
                        }
                        LinkTarget::Anchor(anchor) => {
                            let slug = anchor_slug(anchor);
                            if slug.is_empty() {
                                out.push_str(label);
                            } else {
                                out.push_str(&format!("[{label}](#{slug})"));
                            }
                        }
                    }
                }
                Inline::Image { resource, src, alt } => {
                    let url = match (resource, src) {
                        (Some(id), _) => self.links.get(id).cloned(),
                        (None, Some(src)) => Some(url_target(src)),
                        (None, None) => None,
                    };
                    match (nest, url) {
                        // Inside a link label: an image is written as itself
                        // when it is a picture of its own.
                        (Nest::InLink, Some(url)) => out.push_str(&format!("![{}]({url})", escape_text(alt))),
                        (_, Some(url)) => out.push_str(&format!("![{}]({})", escape_text(alt), url)),
                        (_, None) => out.push_str(&escape_text(alt)),
                    }
                }
                Inline::NoteRef { id } => {
                    if !self.referenced.contains(id) {
                        self.referenced.push(id.clone());
                    }
                    if let Some(n) = self.note_numbers.get(id) {
                        out.push_str(&format!("[^{n}]"));
                    }
                }
                Inline::Bookmark { .. } => {}
                Inline::CommentRef(comment) => {
                    if !comment.start {
                        self.anchored.push(comment.id.clone());
                    }
                }
                Inline::Math { latex, display } => {
                    let latex = latex.trim();
                    if latex.is_empty() {
                        continue;
                    }
                    if *display {
                        out.push_str(&format!("\\[{latex}\\]"));
                    } else {
                        out.push_str(&format!("${latex}$"));
                    }
                }
                Inline::Checkbox { checked } => out.push_str(if *checked { "[x] " } else { "[ ] " }),
                // The result of a field is the text between its markers; the
                // markers themselves print nothing. A page number in a page
                // header or footer is a field, not the number Word last saved.
                Inline::FieldStart { instruction } => {
                    if self.page_story && is_page_number(instruction) {
                        self.hidden_field += 1;
                        let name = instruction.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
                        out.push_str(&format!("{{{name}}}"));
                    }
                }
                Inline::FieldEnd => {}
            }
        }
        out
    }

    /// Footnote definitions, then the section of comments when they go to
    /// the end.
    fn append_notes(&mut self, comments: &'a [Comment], parts: &mut Vec<String>) {
        let mut order = self.referenced.clone();
        for note in self.notes {
            if !order.contains(&note.id) {
                order.push(note.id.clone());
            }
        }
        for id in order {
            let Some(note) = self.notes.iter().find(|n| n.id == id) else { continue };
            let Some(&num) = self.note_numbers.get(&note.id) else { continue };
            let body = self.blocks(&note.blocks);
            if body.trim().is_empty() {
                continue;
            }
            let mut lines = body.lines();
            let mut text = format!("[^{num}]: {}", guard_line(lines.next().unwrap_or("")));
            for line in lines {
                text.push('\n');
                if !line.is_empty() {
                    text.push_str("    ");
                    text.push_str(line);
                }
            }
            parts.push(text);
        }
        if !matches!(self.options.comments, CommentPlacement::End | CommentPlacement::Both) {
            return;
        }
        let mut entries = Vec::new();
        for comment in comments {
            let body = self.blocks(&comment.blocks);
            if body.trim().is_empty() {
                continue;
            }
            let when = comment.date.as_deref().filter(|d| !d.is_empty()).map(|d| format!(" ({d})")).unwrap_or_default();
            entries.push(format!("- **{}**{when}: {}", who(comment), body.replace('\n', " ")));
        }
        if !entries.is_empty() {
            parts.push(format!("## Comments\n\n{}", entries.join("\n\n")));
        }
    }
}

/// A chart as a pipe table: a column per series, a row per category. The
/// numbers are the file's.
pub(super) fn chart_table(chart: &crate::ir::Chart, alt: &str) -> String {
    use crate::ir::CellValue;
    let cell = |value: &CellValue| match value {
        CellValue::Empty => String::new(),
        CellValue::Number(number) if number.is_finite() => number.to_string(),
        CellValue::Number(_) => String::new(),
        CellValue::Text(text) => escape_text(text),
        CellValue::Bool(value) => if *value { "TRUE" } else { "FALSE" }.to_string(),
        CellValue::Error(error) => escape_text(error),
        CellValue::Date(serial) => serial.to_string(),
    };
    let rows = chart.categories.len().max(chart.series.iter().map(|series| series.points.len()).max().unwrap_or(0));
    let columns = chart.series.len();
    if rows == 0 && columns == 0 {
        return String::new();
    }
    let mut head = vec![String::new()];
    head.extend(chart.series.iter().map(|series| escape_text(&series.name)));
    let mut lines = vec![format!("| {} |", head.join(" | ")), format!("|{}|", vec!["---"; head.len()].join("|"))];
    for row in 0..rows {
        // A category the chart does not name is its row.
        let label = chart.categories.get(row).filter(|label| !label.trim().is_empty()).cloned().unwrap_or_else(|| (row + 1).to_string());
        let mut cells = vec![escape_text(&label)];
        for series in &chart.series {
            cells.push(series.points.get(row).map(cell).unwrap_or_default());
        }
        lines.push(format!("| {} |", cells.join(" | ")));
    }
    let title = chart.title.as_deref().filter(|title| !title.trim().is_empty()).unwrap_or(alt);
    let mut out = String::new();
    if !title.trim().is_empty() {
        out.push_str(&format!("**Chart: {}** ({})\n\n", escape_text(title), chart.kind));
    }
    out.push_str(&lines.join("\n"));
    out
}

fn quote(inner: String) -> Option<String> {
    (!inner.is_empty()).then(|| {
        inner.lines().map(|l| if l.is_empty() { ">".to_string() } else { format!("> {l}") }).collect::<Vec<_>>().join("\n")
    })
}

pub(super) fn who(comment: &Comment) -> String {
    let author = comment.author.trim();
    if author.is_empty() { "Comment".to_string() } else { format!("Comment by {author}") }
}

/// Note ids in first-reference order across the document.
fn note_order(ir: &Ir) -> Vec<String> {
    fn inlines(items: &[Inline], order: &mut Vec<String>) {
        for inline in items {
            match inline {
                Inline::NoteRef { id } if !order.contains(id) => order.push(id.clone()),
                Inline::Link { runs, .. } => inlines(runs, order),
                _ => {}
            }
        }
    }
    fn blocks(items: &[Block], order: &mut Vec<String>) {
        for block in items {
            match &block.kind {
                BlockKind::Paragraph(paragraph) => inlines(&paragraph.runs, order),
                BlockKind::Heading(heading) => inlines(&heading.runs, order),
                BlockKind::List(list) => list.items.iter().for_each(|item| blocks(&item.blocks, order)),
                BlockKind::Table(table) => {
                    for row in &table.rows {
                        for cell in &row.cells {
                            blocks(&cell.blocks, order);
                        }
                    }
                    blocks(table.caption.as_deref().unwrap_or(&[]), order);
                }
                BlockKind::Quote { children } | BlockKind::Group { children } | BlockKind::Canvas { children } => {
                    blocks(children, order)
                }
                BlockKind::Figure(figure) => blocks(&figure.caption, order),
                BlockKind::Field(field) => blocks(&field.result, order),
                BlockKind::Code { .. }
                | BlockKind::Math { .. }
                | BlockKind::CommentRef(_)
                | BlockKind::Break { .. }
                | BlockKind::Rule => {}
            }
        }
    }
    let mut order = Vec::new();
    match &ir.kind {
        Kind::Text(text) => {
            blocks(&text.body, &mut order);
            for note in &text.notes {
                blocks(&note.blocks, &mut order);
            }
            for section in &text.sections {
                for story in &section.headers {
                    blocks(&story.blocks, &mut order);
                }
                for story in &section.footers {
                    blocks(&story.blocks, &mut order);
                }
            }
        }
        Kind::Flow(blocks_) => blocks(blocks_, &mut order),
        Kind::Sheets(sheets) => {
            for sheet in &sheets.sheets {
                blocks(&sheet.drawings, &mut order);
            }
        }
        Kind::Slides(slides) => {
            for slide in &slides.slides {
                blocks(&slide.blocks, &mut order);
                blocks(&slide.notes, &mut order);
            }
        }
    }
    order
}

/// Page headers and footers: one entry for each text, with the sections
/// that show it.
fn stories<'a>(sections: &'a [Section], renderer: &mut Renderer<'a>) -> String {
    // (what, variant, text, sections), in first-seen order.
    let mut entries: Vec<(&str, StoryVariant, String, Vec<usize>)> = Vec::new();
    renderer.page_story = true;
    for (i, section) in sections.iter().enumerate() {
        for (what, stories) in [("Header", &section.headers), ("Footer", &section.footers)] {
            for story in stories {
                let body = renderer.blocks(&story.blocks);
                if body.trim().is_empty() {
                    continue;
                }
                let text = body.replace('\n', " ");
                let known = entries.iter_mut().find(|(w, v, t, _)| *w == what && *v == story.variant && *t == text);
                match known {
                    Some((_, _, _, where_)) => where_.push(i + 1),
                    None => entries.push((what, story.variant, text, vec![i + 1])),
                }
            }
        }
    }
    renderer.page_story = false;
    let parts: Vec<String> = entries
        .into_iter()
        .map(|(what, variant, text, where_)| {
            let variant = match variant {
                StoryVariant::Default => "",
                StoryVariant::FirstPage => ", first page",
                StoryVariant::EvenPages => ", even pages",
            };
            let which = if sections.len() <= 1 {
                String::new()
            } else if let [only] = where_[..] {
                format!(", section {only}")
            } else {
                format!(", sections {}", ranges(&where_))
            };
            format!("**{what}{variant}{which}:** {text}")
        })
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("## Page headers and footers\n\n{}", parts.join("\n\n"))
    }
}

/// Whether a field's instruction counts pages: `PAGE`, `NUMPAGES`,
/// `SECTIONPAGES`.
fn is_page_number(instruction: &str) -> bool {
    matches!(instruction.split_whitespace().next().unwrap_or("").to_ascii_uppercase().as_str(), "PAGE" | "NUMPAGES" | "SECTIONPAGES")
}

/// Numbers as a list with its runs closed up: "3–4, 7, 9–13".
fn ranges(numbers: &[usize]) -> String {
    let mut out = Vec::new();
    let mut i = 0;
    while i < numbers.len() {
        let from = numbers[i];
        let mut j = i;
        while j + 1 < numbers.len() && numbers[j + 1] == numbers[j] + 1 {
            j += 1;
        }
        out.push(if j > i { format!("{from}–{}", numbers[j]) } else { from.to_string() });
        i = j + 1;
    }
    out.join(", ")
}

/// A caption no longer than this, in characters, is all a picture's alt text.
const SHORT_CAPTION: usize = 200;

/// A picture alone on a line, with no alt text a reader would miss: none,
/// or the name of the file it came from.
fn bare_picture(line: &str) -> bool {
    let Some((alt, _)) = line.strip_prefix("![").and_then(|rest| rest.strip_suffix(')')).and_then(|rest| rest.split_once("](")) else {
        return false;
    };
    !line.contains('\n') && (alt.is_empty() || file_name(alt))
}

/// The picture line with another alt text.
fn with_alt(line: &str, alt: &str) -> String {
    let (_, target) = line.split_once("](").unwrap_or(("", ""));
    format!("![{}]({target}", escape_text(alt))
}

/// The first sentence of a caption, for a picture's alt text: at most 120
/// characters, cut at a word end.
fn first_sentence(text: &str) -> String {
    let text = text.trim();
    // A sentence ends at its mark when a space follows: not inside "version 5.5".
    let end = text.char_indices().find(|(i, c)| {
        let next = text[i + c.len_utf8()..].chars().next();
        *i >= 12 && (matches!(c, '。' | '！' | '？') || matches!(c, '.' | '!' | '?') && next.is_none_or(char::is_whitespace))
    });
    let cut = end.map_or(text.len().min(120), |(i, c)| i + c.len_utf8());
    let mut out: String = text.chars().take(text[..cut].chars().count().min(120)).collect();
    // Cut short of a sentence end: say so, at a word end.
    if end.is_none() && out.chars().count() < text.chars().count() {
        if let Some((at, _)) = out.char_indices().rev().find(|(_, c)| c.is_whitespace()) && at >= 40 {
            out.truncate(at);
        }
        out.push('…');
    }
    out.trim().to_string()
}

/// What separates a list label from the item's text: a space, unless the
/// label closes with punctuation that carries its own.
fn label_gap(label: &str) -> &'static str {
    if label.ends_with(['）', '】', '》', '、', '：', '。']) { "" } else { " " }
}

/// Whether `alt` is a file name rather than a description:
/// "figures/overview.pdf", "fig3.png".
fn file_name(alt: &str) -> bool {
    let alt = alt.replace('\\', "");
    !alt.contains(char::is_whitespace)
        && (alt.contains('/')
            || alt.rsplit_once('.').is_some_and(|(_, ext)| !ext.is_empty() && ext.len() <= 4 && ext.chars().all(|c| c.is_ascii_alphanumeric())))
}

/// Whether a line reads as the caption of a picture or a table above it:
/// "图1 …", "表 2-1 …", "Figure 3: …". With a mark after the number it may
/// run long, as captions of papers do. Without one it has to be short and
/// centered, so that "Figure 3 shows …", which opens a paragraph, is left
/// alone.
fn is_caption(line: &str, centered: bool) -> bool {
    if line.contains('\n') || line.chars().count() > 1500 {
        return false;
    }
    let text = line.trim_start_matches(['*', '_', ' ']);
    let numbered = |rest: &str| {
        let rest = rest.trim_start_matches(' ');
        let digits = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || c.is_uppercase()).collect::<String>();
        let marked = matches!(rest[digits.len()..].chars().next(), Some(':' | '.' | '—' | '–' | '）' | ')'));
        (marked || (centered && line.chars().count() <= SHORT_CAPTION)) && rest.starts_with(|c: char| c.is_ascii_digit())
    };
    ["图", "表", "Figure", "Fig.", "Table", "Exhibit", "Scheme", "Chart"]
        .iter()
        .any(|word| text.strip_prefix(word).is_some_and(numbered))
}

/// The number of a decimal list label: "12." or "12)".
fn decimal(label: &str) -> Option<u64> {
    label
        .strip_suffix(['.', ')'])
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))?
        .parse()
        .ok()
}

/// What a table cell holds, on one line: its blocks and line breaks become `<br>`.
fn one_line(parts: &[String]) -> String {
    parts.join("<br>").replace("\\\n", "<br>").replace('\n', "<br>")
}

fn alpha(mut n: u64) -> String {
    if n == 0 {
        return "0".to_string();
    }
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(b'a' + (n % 26) as u8);
        n /= 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

fn roman(mut n: u64) -> String {
    if n == 0 || n > 3999 {
        return n.to_string();
    }
    const NUMERALS: [(u64, &str); 13] = [
        (1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"),
        (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i"),
    ];
    let mut out = String::new();
    for (value, numeral) in NUMERALS {
        while n >= value {
            out.push_str(numeral);
            n -= value;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{CellProps, CommentRef, Insets, ListItem, ParaProps, Paragraph, SectionProps, Source, Story, TableCell, TableRow, TextDoc, VAlign};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn id() -> String {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        format!("b{}", NEXT.fetch_add(1, Ordering::Relaxed))
    }

    fn text(value: &str) -> Inline {
        Inline::Text { text: value.into(), props: CharProps::default() }
    }

    fn para(runs: Vec<Inline>) -> Block {
        Block::new(id(), BlockKind::Paragraph(Paragraph { runs, props: ParaProps::default(), base: CharProps::default() }))
    }

    fn centered(value: &str) -> Block {
        let mut block = para(vec![text(value)]);
        if let BlockKind::Paragraph(paragraph) = &mut block.kind {
            paragraph.props.align = Align::Center;
        }
        block
    }

    fn picture(alt: &str) -> Block {
        para(vec![Inline::Image { resource: Some(0), src: None, alt: alt.into() }])
    }

    fn cell(value: &str, col_span: u32, row_span: u32) -> TableCell {
        TableCell {
            blocks: vec![para(vec![text(value)])],
            col_span,
            row_span,
            props: CellProps { fill: None, borders: Vec::new(), valign: VAlign::Top },
        }
    }

    fn row(cells: Vec<TableCell>, grid_before: u32) -> TableRow {
        TableRow { cells, height: None, grid_before }
    }

    fn table(rows: Vec<TableRow>, header_rows: u32) -> Block {
        let cols = rows.iter().map(|row| row.grid_before + row.cells.iter().map(|cell| cell.col_span).sum::<u32>()).max().unwrap_or(0);
        Block::new(id(), BlockKind::Table(Table { rows, col_count: cols, header_rows, widths: Vec::new(), caption: None }))
    }

    fn item(label: Option<&str>, blocks: Vec<Block>) -> ListItem {
        ListItem { blocks, marker_label: label.map(str::to_string) }
    }

    fn list(ordered: bool, marker: Option<Marker>, items: Vec<ListItem>) -> Block {
        Block::new(id(), BlockKind::List(List { ordered, start: 1, marker, items }))
    }

    fn bundle(body: Vec<Block>) -> Bundle {
        Bundle {
            source: Source { name: "x.docx".into(), format: "docx".into(), engine: "test".into(), mode: "ir".into() },
            ir: Ir {
                kind: Kind::Text(TextDoc { body, sections: Vec::new(), notes: Vec::new(), comments: Vec::new() }),
                resources: Vec::new(),
                styles: Default::default(),
                names: Vec::new(),
                losses: Vec::new(),
            },
        }
    }

    fn links() -> HashMap<ResourceId, String> {
        HashMap::from([(0, "media/a.png".to_string())])
    }

    fn shown(body: Vec<Block>) -> String {
        render(&bundle(body), &links(), &MarkdownOptions::default()).trim().to_string()
    }

    #[test]
    fn a_caption_under_a_picture_becomes_its_alt_text() {
        let md = shown(vec![
            // No mark after the number: a caption because it is centered.
            picture(""),
            centered("图1 流程示意图"),
            // A picture with alt text of its own keeps the line under it.
            picture("own alt"),
            centered("图2 不是图注，是一段很长的正文"),
            // The same words set to the left are a paragraph.
            picture(""),
            para(vec![text("图3 左对齐的一句话")]),
        ]);
        assert_eq!(
            md,
            "![图1 流程示意图](media/a.png)\n\n![own alt](media/a.png)\n\n图2 不是图注，是一段很长的正文\n\n![](media/a.png)\n\n图3 左对齐的一句话"
        );
    }

    #[test]
    fn a_long_caption_lends_its_first_sentence_and_stays() {
        let long = format!("Figure 1: The pipeline in one picture. {}", "Starting from the raw file, the reader and the writer hand blocks through the IR to the Markdown. ".repeat(4));
        let md = shown(vec![
            // The alt text is the file the picture came from, not a description.
            picture("figures/overview.pdf"),
            para(vec![text(&long)]),
            // "Figure 3 shows …" opens a paragraph: not a caption.
            picture(""),
            para(vec![text("Figure 3 shows the results of the second run.")]),
        ]);
        let lines: Vec<&str> = md.split("\n\n").collect();
        assert_eq!(lines[0], "![Figure 1: The pipeline in one picture.](media/a.png)");
        assert_eq!(lines[1], long);
        assert_eq!(lines[2], "![](media/a.png)");
        assert_eq!(lines[3], "Figure 3 shows the results of the second run.");
    }

    #[test]
    fn the_first_sentence_ends_at_its_mark_not_inside_a_number() {
        let decimal = "Figure 3: Scores of model B 5.5 against model B 3.8, with the data set fixed.";
        assert_eq!(first_sentence(decimal), decimal);
        assert_eq!(first_sentence("图1 示意图。第二句话。"), "图1 示意图。");
        assert_eq!(
            first_sentence("A caption without any end mark that goes on and on and on and must be cut at a word boundary before it is too long to be an alt text"),
            "A caption without any end mark that goes on and on and on and must be cut at a word boundary before it is too long to…"
        );
    }

    #[test]
    fn list_markers_are_ones_markdown_reads_as_lists() {
        let md = shown(vec![
            list(true, Some(Marker::Decimal), vec![item(Some("1."), vec![para(vec![text("one")])]), item(Some("2)"), vec![para(vec![text("two")])])]),
            list(
                true,
                Some(Marker::LowerAlpha),
                vec![item(Some("a)"), vec![para(vec![text("first")])]), item(Some("b)"), vec![para(vec![text("second")])])],
            ),
            // A lettered list whose labels are not known counts A, B, … on a bullet.
            list(true, Some(Marker::UpperAlpha), vec![item(None, vec![para(vec![text("unknown")])])]),
            list(true, Some(Marker::Ideograph), vec![item(Some("（一）"), vec![para(vec![text("total")])])]),
            list(false, None, vec![item(None, vec![para(vec![text("plain")])])]),
        ]);
        assert_eq!(md, "1. one\n2. two\n\n- a) first\n- b) second\n\n- A. unknown\n\n- （一）total\n\n- plain");
    }

    #[test]
    fn a_list_under_a_list_item_stays_tight_but_two_paragraphs_do_not() {
        let inner = list(true, Some(Marker::Decimal), vec![item(Some("1)"), vec![para(vec![text("under")])])]);
        let first = item(Some("b)"), vec![para(vec![text("Region")]), inner]);
        let second = item(Some("c)"), vec![para(vec![text("two")]), para(vec![text("paragraphs")])]);
        let md = shown(vec![list(true, Some(Marker::LowerAlpha), vec![first, second])]);
        assert_eq!(md, "- b) Region\n     1. under\n\n- c) two\n\n     paragraphs");
    }

    #[test]
    fn a_two_row_header_folds_and_merged_cells_hold_their_place() {
        let folded = table(
            vec![
                row(vec![cell("Region", 2, 1), cell("Total", 1, 1)], 0),
                row(vec![cell("North", 1, 1), cell("South", 1, 1), cell("", 1, 1)], 0),
                // "Q1" spans two rows: the row under it starts one column in.
                row(vec![cell("Q1", 1, 2), cell("sales", 1, 1), cell("10", 1, 1)], 0),
                row(vec![cell("costs", 1, 1), cell("4", 1, 1)], 0),
            ],
            2,
        );
        // A row that starts after an empty column.
        let offset = table(vec![row(vec![cell("a", 1, 1)], 1), row(vec![cell("b", 1, 1)], 1)], 0);
        let bare = table(vec![row(vec![cell("x", 1, 1), cell("y", 1, 1)], 0)], 0);
        let md = shown(vec![folded, offset, bare]);
        let parts: Vec<&str> = md.split("\n\n").collect();
        assert_eq!(parts[0], "| Region<br>North | Region<br>South | Total |\n|---|---|---|\n| Q1 | sales | 10 |\n|  | costs | 4 |");
        // A row that starts after an empty column leaves it empty.
        assert_eq!(parts[1], "|  |  |\n|---|---|\n|  | a |\n|  | b |");
        assert_eq!(parts[2], "|  |  |\n|---|---|\n| x | y |");
    }

    #[test]
    fn a_list_inside_a_cell_is_one_item_to_a_line() {
        let listed = TableCell {
            blocks: vec![list(
                true,
                Some(Marker::Decimal),
                vec![item(Some("1、"), vec![para(vec![text("first")])]), item(Some("2、"), vec![para(vec![text("second")])])],
            )],
            col_span: 1,
            row_span: 1,
            props: CellProps { fill: None, borders: Vec::new(), valign: VAlign::Top },
        };
        assert_eq!(
            shown(vec![table(vec![row(vec![cell("Level", 1, 1), cell("Notes", 1, 1)], 0), row(vec![cell("High", 1, 1), listed], 0)], 1)]),
            "| Level | Notes |\n|---|---|\n| High | 1、first<br>2、second |"
        );
    }

    #[test]
    fn a_bookmark_at_a_heading_is_what_the_contents_point_at() {
        let heading = Block::new(
            id(),
            BlockKind::Heading(Heading {
                level: 2,
                number: Some("2.1".into()),
                runs: vec![Inline::Bookmark { id: "_Toc1001".into() }, text("Scope")],
                props: ParaProps::default(),
                base: CharProps { bold: true, ..CharProps::default() },
            }),
        );
        assert_eq!(shown(vec![heading]), "<a id=\"_Toc1001\"></a>\n\n## 2.1 Scope");
    }

    #[test]
    fn a_comment_is_a_quote_where_it_is_anchored_or_a_section_at_the_end() {
        let claim = para(vec![text("A claim."), Inline::CommentRef(CommentRef { id: "c1".into(), start: false })]);
        let mut bundle = bundle(vec![claim]);
        let Kind::Text(doc) = &mut bundle.ir.kind else { unreachable!() };
        doc.comments = vec![Comment {
            id: "c1".into(),
            author: "Ada".into(),
            date: Some("2026-11-24T10:00:00Z".into()),
            blocks: vec![para(vec![text("a source?")])],
            replies: Vec::new(),
        }];
        let inline = render(&bundle, &links(), &MarkdownOptions::default());
        assert_eq!(inline.trim(), "A claim.\n\n> **Comment by Ada**: a source?");
        let end = render(&bundle, &links(), &MarkdownOptions { comments: CommentPlacement::End });
        assert_eq!(end.trim(), "A claim.\n\n## Comments\n\n- **Comment by Ada** (2026-11-24T10:00:00Z): a source?");
        let off = render(&bundle, &links(), &MarkdownOptions { comments: CommentPlacement::Off });
        assert_eq!(off.trim(), "A claim.");
    }

    #[test]
    fn page_headers_and_footers_fold_and_a_page_field_is_not_a_number() {
        let header = || Story { variant: StoryVariant::Default, blocks: vec![para(vec![text("Report 7")])] };
        let footer = || Story {
            variant: StoryVariant::Default,
            blocks: vec![para(vec![Inline::FieldStart { instruction: " PAGE  * MERGEFORMAT ".into() }, text("7"), Inline::FieldEnd])],
        };
        let props = SectionProps {
            page: None,
            landscape: false,
            margins: Some(Insets { top: 72.0, right: 72.0, bottom: 72.0, left: 72.0 }),
            columns: 1,
        };
        let even = Story { variant: StoryVariant::EvenPages, blocks: vec![para(vec![text("even")])] };
        let mut bundle = bundle(vec![para(vec![text("body")])]);
        let Kind::Text(doc) = &mut bundle.ir.kind else { unreachable!() };
        doc.sections = vec![
            Section { upto: Some(1), props: props.clone(), headers: vec![header()], footers: vec![footer()] },
            Section { upto: None, props, headers: vec![header(), even], footers: Vec::new() },
        ];
        let md = render(&bundle, &links(), &MarkdownOptions::default());
        assert_eq!(
            md.trim(),
            // In the order met: section by section, headers then footers.
            "body\n\n## Page headers and footers\n\n**Header, sections 1–2:** Report 7\n\n**Footer, section 1:** {PAGE}\n\n**Header, even pages, section 2:** even"
        );
        assert_eq!(ranges(&[3, 4, 7, 9, 10, 11, 13]), "3–4, 7, 9–11, 13");
    }

    #[test]
    fn what_was_not_carried_is_said_first() {
        let mut bundle = bundle(Vec::new());
        bundle.ir.losses = vec![
            crate::ir::Loss { feature: "shape".into(), count: 20, detail: None },
            crate::ir::Loss { feature: "opaque object".into(), count: 1, detail: Some("ChartEx".into()) },
        ];
        assert_eq!(render(&bundle, &links(), &MarkdownOptions::default()), "<!-- xxun did not carry: shape (20); opaque object (1): ChartEx -->\n");
    }
}
