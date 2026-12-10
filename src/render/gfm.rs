//! GitHub-Flavored Markdown renderer for the anydoc document model.
//!
//! anydoc's own `to_markdown` renders embedded images as their alt text
//! because Markdown cannot carry bytes. This renderer instead links them to
//! files the caller extracts under `--media-path`, keeping the payload
//! byte-for-byte as stored in the source document.

use std::collections::HashMap;

use anydoc::model::{AssetId, Block, CellSlot, Document, Inline, List, MarkerKind, Style, Table};

/// Asset ids in first-use order: image number 1 gets `img-001.<ext>`.
pub fn collect_assets(doc: &Document) -> Vec<AssetId> {
    let mut used: Vec<AssetId> = Vec::new();
    let mut push = |id: AssetId, used: &mut Vec<AssetId>| {
        if !used.contains(&id) {
            used.push(id);
        }
    };
    fn walk_blocks(blocks: &[Block], f: &mut impl FnMut(AssetId, &mut Vec<AssetId>), used: &mut Vec<AssetId>) {
        for b in blocks {
            match b {
                Block::Heading { content, .. } | Block::Paragraph(content) => {
                    walk_inlines(content, f, used)
                }
                Block::List(l) => {
                    for item in &l.items {
                        walk_blocks(&item.blocks, f, used);
                    }
                }
                Block::Table(t) => {
                    for row in &t.grid {
                        for slot in row {
                            if let CellSlot::Origin(cell) = slot {
                                walk_blocks(&cell.blocks, f, used);
                            }
                        }
                    }
                }
                Block::BlockQuote(bs) => walk_blocks(bs, f, used),
                Block::CodeBlock { .. } | Block::Rule | Block::Math(_) => {}
            }
        }
    }
    fn walk_inlines(
        inlines: &[Inline],
        f: &mut impl FnMut(AssetId, &mut Vec<AssetId>),
        used: &mut Vec<AssetId>,
    ) {
        for i in inlines {
            match i {
                Inline::Image { source: anydoc::model::ImageSource::Asset(id), .. } => f(*id, used),
                Inline::Link { content, .. } => walk_inlines(content, f, used),
                _ => {}
            }
        }
    }
    walk_blocks(&doc.blocks, &mut push, &mut used);
    used
}

/// Render the document to GFM. `links` maps each used asset id to the URL
/// (relative link target) the markdown should reference.
pub fn render(doc: &Document, links: &HashMap<AssetId, String>) -> String {
    let mut r = Renderer { links, notes: number_notes(doc) };
    let mut parts: Vec<String> = doc.blocks.iter().filter_map(|b| r.block(b)).collect();
    // Footnote definitions in reference order.
    let order: Vec<usize> = {
        let mut seen: Vec<usize> = Vec::new();
        for n in order_by_reference(doc, &r.notes) {
            if !seen.contains(&n) {
                seen.push(n);
            }
        }
        seen
    };
    for num in order {
        if let Some(note) = doc.notes.iter().find(|n| r.notes.get(&n.id) == Some(&num)) {
            let body = r.blocks(&note.blocks);
            if body.trim().is_empty() {
                continue;
            }
            let mut lines = body.lines();
            let first = lines.next().unwrap_or("");
            let mut s = format!("[^{num}]: {}", guard_line(first));
            for line in lines {
                s.push('\n');
                if !line.is_empty() {
                    s.push_str("    ");
                    s.push_str(line);
                }
            }
            parts.push(s);
        }
    }
    let mut out = parts.join("\n\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Note numbers in first-reference order across the body.
fn order_by_reference(doc: &Document, notes: &HashMap<String, usize>) -> Vec<usize> {
    let mut order: Vec<usize> = Vec::new();
    fn walk(blocks: &[Block], notes: &HashMap<String, usize>, order: &mut Vec<usize>) {
        for b in blocks {
            match b {
                Block::Heading { content, .. } | Block::Paragraph(content) => {
                    walk_inlines(content, notes, order)
                }
                Block::List(l) => {
                    for item in &l.items {
                        walk(&item.blocks, notes, order);
                    }
                }
                Block::Table(t) => {
                    for row in &t.grid {
                        for slot in row {
                            if let CellSlot::Origin(cell) = slot {
                                walk(&cell.blocks, notes, order);
                            }
                        }
                    }
                }
                Block::BlockQuote(bs) => walk(bs, notes, order),
                Block::CodeBlock { .. } | Block::Rule | Block::Math(_) => {}
            }
        }
    }
    fn walk_inlines(
        inlines: &[Inline],
        notes: &HashMap<String, usize>,
        order: &mut Vec<usize>,
    ) {
        for i in inlines {
            match i {
                Inline::NoteRef(id) => {
                    if let Some(n) = notes.get(id) {
                        if !order.contains(n) {
                            order.push(*n);
                        }
                    }
                }
                Inline::Link { content, .. } => walk_inlines(content, notes, order),
                _ => {}
            }
        }
    }
    walk(&doc.blocks, notes, &mut order);
    order
}

/// Note id -> rendered number in first-reference order.
fn number_notes(doc: &Document) -> HashMap<String, usize> {
    let mut order: Vec<String> = Vec::new();
    fn walk(blocks: &[Block], order: &mut Vec<String>) {
        for b in blocks {
            let inlines: &[Vec<Inline>] = match b {
                Block::Heading { content, .. } | Block::Paragraph(content) => std::slice::from_ref(content),
                Block::List(l) => {
                    for item in &l.items {
                        walk(&item.blocks, order);
                    }
                    &[]
                }
                Block::Table(t) => {
                    for row in &t.grid {
                        for slot in row {
                            if let CellSlot::Origin(cell) = slot {
                                walk(&cell.blocks, order);
                            }
                        }
                    }
                    &[]
                }
                Block::BlockQuote(bs) => {
                    walk(bs, order);
                    &[]
                }
                Block::CodeBlock { .. } | Block::Rule | Block::Math(_) => &[],
            };
            for v in inlines {
                walk_inlines(v, order);
            }
        }
    }
    fn walk_inlines(inlines: &[Inline], order: &mut Vec<String>) {
        for i in inlines {
            match i {
                Inline::NoteRef(id) => {
                    if !order.contains(id) {
                        order.push(id.clone());
                    }
                }
                Inline::Link { content, .. } => walk_inlines(content, order),
                _ => {}
            }
        }
    }
    walk(&doc.blocks, &mut order);
    order.into_iter().enumerate().map(|(i, id)| (id, i + 1)).collect()
}

struct Renderer<'a> {
    links: &'a HashMap<AssetId, String>,
    notes: HashMap<String, usize>,
}

impl<'a> Renderer<'a> {
    fn blocks(&mut self, blocks: &[Block]) -> String {
        blocks.iter().filter_map(|b| self.block(b)).collect::<Vec<_>>().join("\n\n")
    }

    fn block(&mut self, block: &Block) -> Option<String> {
        match block {
            Block::Heading { level, content, .. } => {
                let text = self.inlines(content, Nest::Normal);
                let text = text.trim();
                if text.is_empty() {
                    return None;
                }
                let level = (*level).clamp(1, 6) as usize;
                Some(format!("{} {}", "#".repeat(level), guard_line(text)))
            }
            Block::Paragraph(inlines) => {
                let text = self.paragraph(inlines);
                let trimmed = text.trim_matches('\n');
                if trimmed.trim().is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }
            Block::List(list) => self.list(list),
            Block::Table(t) => self.table(t),
            Block::BlockQuote(bs) => {
                let inner = self.blocks(bs);
                if inner.is_empty() {
                    return None;
                }
                Some(
                    inner
                        .lines()
                        .map(|l| if l.is_empty() { ">".to_string() } else { format!("> {l}") })
                        .collect::<Vec<_>>()
                        .join("\n"),
                )
            }
            Block::CodeBlock { lang, text } => {
                let fence = "`".repeat(backtick_fence_len(text).max(3));
                let lang = lang.as_deref().unwrap_or("");
                Some(format!("{fence}{lang}\n{text}\n{fence}"))
            }
            Block::Rule => Some("---".into()),
            Block::Math(tex) => {
                let tex = tex.trim();
                if tex.is_empty() {
                    return None;
                }
                Some(format!("$$\n{}\n$$", tex.replace('$', "\\$")))
            }
        }
    }

    fn paragraph(&mut self, inlines: &[Inline]) -> String {
        // A leading checkbox renders as a GFM task list marker.
        let mut out = String::new();
        let mut inlines = inlines;
        if let Some(Inline::Checkbox(checked)) = inlines.first() {
            out.push_str(if *checked { "[x] " } else { "[ ] " });
            inlines = &inlines[1..];
        }
        out.push_str(&self.inlines(inlines, Nest::Normal));
        out.lines().map(guard_line).collect::<Vec<_>>().join("\n")
    }

    fn list(&mut self, list: &List) -> Option<String> {
        if list.items.is_empty() {
            return None;
        }
        let mut rendered = Vec::new();
        let mut loose = false;
        for (i, item) in list.items.iter().enumerate() {
            let marker = match (&item.marker_label, list.marker) {
                (Some(label), _) => format!("- {} ", label),
                (None, MarkerKind::Bullet) => "- ".to_string(),
                (None, MarkerKind::Decimal) => {
                    format!("{}. ", list.start.saturating_add(i as u64))
                }
                (None, kind) => {
                    format!("- {} ", kind.label(list.start.saturating_add(i as u64)))
                }
            };
            let body = self.blocks(&item.blocks);
            if item.blocks.len() > 1 {
                loose = true;
            }
            let indent = " ".repeat(marker.chars().count());
            let mut lines = body.lines();
            let first = lines.next().unwrap_or("");
            let mut s = format!("{marker}{}", guard_line(first));
            for line in lines {
                s.push('\n');
                if line.is_empty() {
                    loose = true;
                } else {
                    s.push_str(&indent);
                    s.push_str(line);
                }
            }
            rendered.push(s);
        }
        Some(rendered.join(if loose { "\n\n" } else { "\n" }))
    }

    fn table(&mut self, t: &Table) -> Option<String> {
        if t.grid.is_empty() {
            return None;
        }
        let cols = t.grid.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            return None;
        }
        let sep = format!("|{}|", vec!["---"; cols].join("|"));
        let mut lines: Vec<String> = Vec::new();
        let header_rows = t.header_rows.min(t.grid.len());
        for (ri, row) in t.grid.iter().enumerate() {
            if ri == header_rows && ri > 0 {
                lines.push(sep.clone());
            }
            let cells: Vec<String> =
                row.iter()
                    .filter_map(|slot| match slot {
                        CellSlot::Origin(cell) => Some(self.cell(cell)),
                        CellSlot::Covered { .. } => None, // span shadow: no cell
                    })
                    .collect();
            if cells.is_empty() {
                continue;
            }
            lines.push(format!("| {} |", cells.join(" | ")));
        }
        // GFM tables need a header row: synthesize an empty one when the
        // source had none.
        if header_rows == 0 {
            let empty_cells = vec![String::new(); cols].join(" | ");
            lines.insert(0, sep);
            lines.insert(0, format!("| {empty_cells} |"));
        } else if lines.len() == header_rows {
            // grid contained only header rows; still needs the separator
            lines.push(sep);
        }
        Some(lines.join("\n"))
    }

    /// Table cell: single line; block separators become explicit `<br>`s
    /// (generated markup, not document content).
    fn cell(&mut self, cell: &anydoc::model::Cell) -> String {
        let parts: Vec<String> = cell
            .blocks
            .iter()
            .filter_map(|b| self.block(b))
            .collect();
        parts.join("<br>").replace('\n', "<br>")
    }

    fn inlines(&mut self, inlines: &[Inline], nest: Nest) -> String {
        let mut out = String::new();
        for i in inlines {
            match i {
                Inline::Text { text, style } => out.push_str(&styled(text, *style, nest)),
                Inline::Link { content, target } => {
                    let label = self.inlines(content, Nest::InLink);
                    let label = label.trim();
                    if label.is_empty() {
                        continue;
                    }
                    match target {
                        anydoc::model::LinkTarget::External(url)
                        | anydoc::model::LinkTarget::Relative(url) => {
                            out.push_str(&format!("[{}]({})", label, url_target(url)));
                        }
                        anydoc::model::LinkTarget::Anchor(a) => {
                            let slug = anchor_slug(a);
                            if slug.is_empty() {
                                out.push_str(&label);
                            } else {
                                out.push_str(&format!("[{label}](#{slug})"));
                            }
                        }
                    }
                }
                Inline::Image { alt, source } => match source {
                    anydoc::model::ImageSource::Asset(id) => {
                        match (nest, self.links.get(id)) {
                            (Nest::InLink, _) => out.push_str(&escape_text(alt)), // no nesting in GFM
                            (_, Some(url)) => {
                                out.push_str(&format!("![{}]({})", escape_text(alt), url_target(url)))
                            }
                            (_, None) => out.push_str(&escape_text(alt)),
                        }
                    }
                    anydoc::model::ImageSource::External(url) => {
                        if nest == Nest::InLink {
                            out.push_str(&escape_text(alt));
                        } else {
                            out.push_str(&format!("![{}]({})", escape_text(alt), url_target(url)))
                        }
                    }
                    anydoc::model::ImageSource::Unavailable => out.push_str(&escape_text(alt)),
                },
                Inline::Anchor(_) => {}
                Inline::NoteRef(id) => {
                    if let Some(n) = self.notes.get(id) {
                        out.push_str(&format!("[^{n}]"));
                    }
                }
                Inline::LineBreak => {
                    out.push('\\');
                    out.push('\n');
                }
                Inline::Math(tex) => {
                    let t = tex.replace('$', "\\$");
                    out.push_str(&format!("${t}$"));
                }
                Inline::Checkbox(checked) => {
                    out.push_str(if *checked { "[x] " } else { "[ ] " });
                }
            }
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Nest {
    Normal,
    /// Inside a link label: images and links degrade to plain text.
    InLink,
}

/// Apply GFM emphasis markers around `text` per `style`, escaping the text.
pub(crate) fn styled(text: &str, style: Style, _nest: Nest) -> String {
    if style.code {
        // Code span: content is taken literally (never escaped), fenced with
        // one more backtick than the longest run inside, and padded when the
        // content would touch the fence with a backtick or space.
        let n = backtick_fence_len(text).max(1);
        let pad = text.starts_with('`')
            || text.ends_with('`')
            || text.starts_with(' ')
            || text.ends_with(' ');
        let core = if pad && !text.is_empty() { format!(" {text} ") } else { text.to_string() };
        return format!("{}{}{}", "`".repeat(n), core, "`".repeat(n));
    }
    let escaped = escape_text(text);
    if style == Style::PLAIN || escaped.trim().is_empty() {
        return escaped;
    }
    let lead: String = escaped.chars().take_while(|c| c.is_whitespace()).collect();
    let trail: String = escaped.chars().rev().take_while(|c| c.is_whitespace()).collect();
    let core_len = escaped.chars().count() - lead.chars().count() - trail.chars().count();
    let core: String = escaped.chars().skip(lead.chars().count()).take(core_len).collect();
    let mut marks = String::new();
    if style.bold {
        marks.push_str("**");
    }
    if style.italic {
        marks.push('*');
    }
    if style.strike {
        marks.push_str("~~");
    }
    let closing: String = marks.chars().rev().collect();
    format!("{lead}{marks}{core}{closing}{}", trail.chars().rev().collect::<String>())
}

/// Escape text so it cannot introduce Markdown structure. Invisible
/// separators Word embeds (ZWSP and friends) are dropped: they render as
/// nothing and can splice tokens when pasted onward.
pub(crate) fn escape_text(s: &str) -> String {
    let s: String = s
        .chars()
        .filter(|c| !matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{2060}'))
        .collect();
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 8);
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' => {
                out.push('\\');
                out.push(c);
            }
            '&' => {
                // Only entity-looking sequences need escaping.
                let next = chars.get(i + 1);
                if next.is_some_and(|n| n.is_ascii_alphabetic() || *n == '#') {
                    out.push_str("&amp;");
                } else {
                    out.push('&');
                }
            }
            '!' => {
                if chars.get(i + 1) == Some(&'[') {
                    out.push('\\');
                }
                out.push('!');
            }
            '~' => {
                if chars.get(i + 1) == Some(&'~') {
                    out.push('\\');
                }
                out.push('~');
            }
            _ => out.push(c),
        }
    }
    out
}

/// Neutralize markers that only trigger at the start of a line.
pub(crate) fn guard_line(line: &str) -> String {
    let trimmed = line.trim_start();
    let lead = &line[..line.len() - trimmed.len()];
    let needs_guard = {
        let mut chars = trimmed.chars();
        let first = chars.next();
        match first {
            Some('#') => matches!(chars.next(), None | Some(' ')),
            Some('-') | Some('+') => chars.next() == Some(' ') || trimmed.len() == 1,
            Some('>') => true,
            Some('=') => trimmed == "=",
            Some('/') => trimmed.starts_with("//"),
            Some(c) if c.is_ascii_digit() => {
                let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
                matches!(trimmed[digits.len()..].chars().next(), Some('.') | Some(')'))
                    && matches!(trimmed[digits.len() + 1..].chars().next(), Some(' ') | None)
            }
            _ => false,
        }
    };
    if needs_guard {
        let mut out = String::with_capacity(line.len() + 1);
        out.push_str(lead);
        out.push('\\');
        out.push_str(trimmed);
        out
    } else {
        line.to_string()
    }
}

/// Number of backticks that safely fences `text` (longest run + 1).
pub(crate) fn backtick_fence_len(text: &str) -> usize {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    longest + 1
}

/// URL for a link/image target: percent-encode spaces, balance parens.
pub(crate) fn url_target(url: &str) -> String {
    let mut out = String::with_capacity(url.len() + 8);
    for c in url.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            _ => out.push(c),
        }
    }
    out
}

/// GitHub-style anchor slug (best effort; used only for internal links).
pub(crate) fn anchor_slug(a: &str) -> String {
    let mut slug = String::new();
    let mut dash = false;
    for c in a.chars().flat_map(|c| c.to_lowercase()) {
        if c.is_alphanumeric() || c == '-' {
            slug.push(c);
            dash = false;
        } else if c.is_whitespace() && !slug.is_empty() && !dash {
            slug.push('-');
            dash = true;
        }
    }
    slug.trim_matches('-').to_string()
}
