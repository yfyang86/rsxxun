//! wordcraft's model to the IR.
//!
//! wordcraft reads docx with L0 to L3: every story, fields, numbering,
//! tables with spans and borders, text boxes as stories placed by frames,
//! math. Its resolvers give effective formatting (document defaults, the
//! style chains, direct formatting), which is what the IR's text hints are.
//!
//! Lists are rebuilt from paragraph numbering: consecutive numbered
//! paragraphs form a list, each with the label Word counts for it ("1.",
//! "a)", "1.1.", "（一）"). Within one list the numbering level is the
//! nesting; another list nests when its text starts further right than the
//! one open. A numbered paragraph without a label of its own continues the
//! item before it. Consecutive code paragraphs form one code block. Hidden
//! text and text deleted by a tracked change are left out and counted as
//! losses.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use wordcraft_doc::numbering::{Counters, Level};
use wordcraft_doc::props::{BorderStyle, Borders, CharProps as WcCharProps, NumRef, VMerge, VAlign as WcVAlign, TextColor, Underline, VertAlign};
use wordcraft_doc::resolve::{ResolvedChar, ResolvedPara};
use wordcraft_doc::section::NumFormat;
use wordcraft_doc::{
    Block as WcBlock, Comment as WcComment, Document, InlineObject, Numbering, Paragraph, Part, PartKind, SectionProps,
    StyleSheet, StyleKind,
};

use super::{
    Align, Baseline, Block, BlockKind, Border, CellProps, CharProps, Colour, Comment, CommentRef, Converted,
    DefinedName, ElemId, Frame, Heading, Ids, Inline, Insets, Ir, Kind, LinkTarget, List, ListItem, Losses, Marker,
    MediaTable, Note, NoteKind, ParaProps, ParaStyle, ResourceId, Section, Size, Source, Story, StoryVariant, Styles,
    Table, TableCell, TableRow, TextDoc, VAlign,
};

/// Object replacement character: marks an inline object in paragraph text.
const OBJ: char = '\u{FFFC}';
/// Manual line break, column break, page break.
const LINE_BREAK: char = '\n';
const COLUMN_BREAK: char = '\u{000E}';
const PAGE_BREAK: char = '\u{000C}';

/// Style names that make a paragraph code.
const CODE_STYLES: [&str; 5] = ["sourcecode", "html preformatted", "preformatted", "verbatim", "code"];
/// Indents closer than this, in points, are the same depth.
const INDENT_SLACK: f32 = 0.5;
/// Text that starts this close, in points, to the text of an open list item
/// belongs to the item.
const TEXT_SLACK: f32 = 2.0;

/// Convert wordcraft's document into a bundle. Takes the model by value.
pub fn from_wordcraft(doc: Document, source: Source) -> Converted {
    let Document { body: source_body, last_section, parts, styles, numbering, comments, revisions, media, .. } = doc;
    let mut a = Adapter {
        ids: Ids::default(),
        losses: Losses::default(),
        media: MediaTable::default(),
        source_media: &media,
        styles: &styles,
        numbering: &numbering,
        counters: Counters::default(),
        parts: &parts,
        lists: Vec::new(),
        code: None,
        placed: Vec::new(),
        stories_used: HashSet::new(),
    };
    if !revisions.is_empty() {
        a.losses.add("tracked change", revisions.len() as u32);
    }

    // The body, with a section cut where a paragraph ends one.
    let mut body = Vec::new();
    let mut sections = Vec::new();
    for block in &source_body {
        let ends_section = match &**block {
            WcBlock::Para(p) => p.section.as_deref(),
            WcBlock::Table(_) => None,
        };
        a.one(block, &mut body);
        if let Some(props) = ends_section {
            sections.push(a.section(Some(body.len()), props));
        }
    }
    a.end_lists(&mut body);
    a.flush_code(&mut body);
    // A text box no shape points at still holds its text.
    for (id, part) in &parts {
        if part.kind == PartKind::TextBox && !a.stories_used.contains(id) {
            body.extend(a.flow(&part.blocks));
        }
    }
    sections.push(a.section(None, &last_section));

    let notes = parts
        .iter()
        .filter(|(_, part)| matches!(part.kind, PartKind::Footnote | PartKind::Endnote))
        .map(|(id, part)| {
            let mut blocks = a.flow(&part.blocks);
            drop_own_mark(&mut blocks, *id);
            Note {
                id: id.to_string(),
                kind: if part.kind == PartKind::Footnote { NoteKind::Footnote } else { NoteKind::Endnote },
                blocks,
            }
        })
        .collect();
    let comments = comments.iter().map(|(id, comment)| a.comment(*id, comment)).collect();
    let paragraph_styles = styles
        .styles
        .iter()
        .filter(|style| style.kind == StyleKind::Paragraph)
        .map(|style| (style.id.clone(), ParaStyle {
            name: style.name.clone(),
            based_on: style.based_on.clone(),
            next: style.next.clone(),
            outline_level: style.para.outline_level,
            props: ParaProps::default(),
            runs: direct_char_props(&style.chr),
        }))
        .collect();
    Converted {
        bundle: super::Bundle {
            source,
            ir: Ir {
                kind: Kind::Text(TextDoc { body, sections, notes, comments }),
                resources: a.media.resources,
                styles: Styles { paragraph: paragraph_styles, cell: Vec::new() },
                names: Vec::<DefinedName>::new(),
                losses: a.losses.into_list(),
            },
        },
        media: a.media.bytes,
    }
}

/// Takes the reference mark off the start of a note: a note often repeats
/// its own mark, which is not a reference to itself. The space that kept
/// the text off the mark goes with it.
fn drop_own_mark(blocks: &mut Vec<Block>, id: u32) {
    let Some(block) = blocks.first_mut() else { return };
    let BlockKind::Paragraph(paragraph) = &mut block.kind else { return };
    if matches!(paragraph.runs.first(), Some(Inline::NoteRef { id: mark }) if *mark == id.to_string()) {
        paragraph.runs.remove(0);
        if let Some(Inline::Text { text, .. }) = paragraph.runs.first_mut() {
            *text = text.trim_start().to_string();
        }
        // A paragraph left without a word is not a block.
        let wordless = paragraph.runs.iter().all(|run| matches!(run, Inline::Text { text, .. } if text.is_empty()));
        if wordless {
            blocks.remove(0);
        }
    }
}

/// An open list while a story is walked, innermost last.
struct OpenList {
    num: u32,
    level: u8,
    ordered: bool,
    start: u64,
    marker: Option<Marker>,
    id: ElemId,
    /// Where its items' text starts, in points from the margin.
    indent: f32,
    items: Vec<ListItem>,
}

struct Adapter<'a> {
    ids: Ids,
    losses: Losses,
    media: MediaTable,
    source_media: &'a BTreeMap<String, Arc<Vec<u8>>>,
    styles: &'a StyleSheet,
    numbering: &'a Numbering,
    /// Word's list counters, advanced once per numbered paragraph in reading order.
    counters: Counters,
    parts: &'a BTreeMap<u32, Part>,
    lists: Vec<OpenList>,
    /// A code block being merged from consecutive code paragraphs: (id, text).
    code: Option<(ElemId, String)>,
    /// Shapes hung on the paragraph being converted (a canvas of text boxes).
    placed: Vec<Block>,
    /// Stories a shape pointed at.
    stories_used: HashSet<u32>,
}

impl<'a> Adapter<'a> {
    /// A story (body, table cell, header, note): its blocks with lists
    /// grouped and code paragraphs merged.
    fn flow(&mut self, blocks: &[Arc<WcBlock>]) -> Vec<Block> {
        let outer = std::mem::take(&mut self.lists);
        let outer_code = std::mem::take(&mut self.code);
        let mut out = Vec::new();
        for block in blocks {
            self.one(block, &mut out);
        }
        self.end_lists(&mut out);
        self.flush_code(&mut out);
        self.lists = outer;
        self.code = outer_code;
        out
    }

    /// One wordcraft block, then what hung on it.
    fn one(&mut self, block: &WcBlock, out: &mut Vec<Block>) {
        match block {
            WcBlock::Para(p) => self.paragraph(p, out),
            WcBlock::Table(t) => {
                self.end_lists(out);
                self.flush_code(out);
                if let Some(table) = self.table(t) {
                    out.push(table);
                }
            }
        }
        out.append(&mut self.placed);
    }

    fn paragraph(&mut self, p: &Paragraph, out: &mut Vec<Block>) {
        let rp = self.styles.resolve_para(&p.props);
        let style_id = rp.style.clone();
        let style_name = self.styles.get(&style_id).map(|s| s.name.as_str()).unwrap_or("");
        let code = is_code(style_name);
        let props = para_props(&rp);
        let base = char_props(&self.styles.resolve_char(Some(&style_id), &WcCharProps::default()));
        let numbered = rp.numbering.filter(|n| self.numbering.shows_label(n.num, n.level));
        // The label Word counts for this paragraph. It is taken here, once per
        // numbered paragraph in reading order: a numbered heading or code
        // line counts too, and the levels below it count from it.
        let label = numbered.and_then(|n| self.counters.next_label(self.numbering, n.num, n.level));

        // Consecutive code paragraphs are one code block.
        if code && rp.outline_level.is_none() {
            let text: String = p.text.chars().filter(|c| *c != OBJ).collect();
            match &mut self.code {
                Some((_, buffer)) => {
                    buffer.push(LINE_BREAK);
                    buffer.push_str(&text);
                }
                None => {
                    self.end_lists(out);
                    self.code = Some((self.ids.next("b"), text));
                }
            }
            return;
        }
        self.flush_code(out);
        let runs = self.inlines(p, Some(&style_id));

        // A numbered paragraph that shows no label of its own continues the
        // item before it; so does a paragraph without numbering whose text
        // starts where an open list's does (a line broken by hand).
        let unlabelled = rp.numbering.filter(|_| label.as_ref().is_none_or(|(text, _)| text.is_empty()));
        let lined_up = if rp.numbering.is_none() {
            self.lists.iter().rposition(|l| l.indent > INDENT_SLACK && (rp.indent_left - l.indent).abs() <= TEXT_SLACK)
        } else {
            None
        };
        let same_list_open = unlabelled.is_some_and(|n| self.lists.last().is_some_and(|l| l.num == n.num));
        if same_list_open && rp.outline_level.is_none() {
            self.append_to_item(runs, props, &style_id, base);
            return;
        }
        if let (Some(depth), None) = (lined_up, rp.outline_level) {
            while self.lists.len() > depth + 1 {
                self.close_innermost(out);
            }
            self.append_to_item(runs, props, &style_id, base);
            return;
        }
        // A numbered heading keeps its number: "2.1", "第3章", "A".
        let number = label
            .as_ref()
            .filter(|(_, def)| def.format != NumFormat::Bullet)
            .map(|(text, _)| text.clone())
            .filter(|text| !text.is_empty());
        if let (Some(n), Some(label), None) = (numbered, label, rp.outline_level) {
            let block = text_block(&mut self.ids, runs, props, "", base);
            self.list_item(n, label, &rp, p, block, out);
            return;
        }
        self.end_lists(out);
        let block = match rp.outline_level {
            Some(level) => {
                let id = self.ids.next("b");
                Block::new(id, BlockKind::Heading(Heading { level: level.saturating_add(1), number, runs, props, base }))
            }
            None => match text_block(&mut self.ids, runs, props, &style_id, base) {
                Some(block) => block,
                None => return,
            },
        };
        out.push(block);
    }

    /// Close the code block being merged, if any.
    fn flush_code(&mut self, out: &mut Vec<Block>) {
        if let Some((id, text)) = self.code.take() {
            out.push(Block::new(id, BlockKind::Code { language: None, text }));
        }
    }

    /// A numbered paragraph as a list item, with the label Word gives it.
    /// Lists nest as Word shows them: within one list the numbering level is
    /// the depth; another list is nested when its text starts further right
    /// than the one open.
    fn list_item(&mut self, n: NumRef, label: (String, Level), rp: &ResolvedPara, p: &Paragraph, block: Option<Block>, out: &mut Vec<Block>) {
        let (text, level) = label;
        // A bullet has no label to show: its glyph is Markdown's own.
        let marker_label = (level.format != NumFormat::Bullet).then_some(text);
        let indent = list_indent(rp, p, &level, self.styles);
        // Lists deeper than this close, until the list that holds the item is
        // on top: the same list at this level, or one this nests in.
        while let Some(open) = self.lists.last() {
            let same = open.num == n.num;
            let nested = if same { n.level > open.level } else { indent > open.indent + INDENT_SLACK };
            if nested || (same && n.level == open.level) {
                break;
            }
            self.close_innermost(out);
        }
        // The list open now holds the item when it is the same list at this
        // level; otherwise a list opens inside it, with the levels of the
        // same list in between as empty items holding what lies deeper.
        if !self.lists.last().is_some_and(|l| l.num == n.num && l.level == n.level) {
            let from = self.lists.last().filter(|l| l.num == n.num).map_or(0, |l| l.level.saturating_add(1));
            for depth in from..n.level {
                if let Some(def) = self.numbering.level(n.num, depth).cloned() {
                    let indent = def.indent;
                    self.open_list(NumRef { num: n.num, level: depth }, def, indent);
                    self.push_item(ListItem { blocks: Vec::new(), marker_label: None });
                }
            }
            self.open_list(n, level, indent);
        }
        self.push_item(ListItem { blocks: block.into_iter().collect(), marker_label });
    }

    /// The paragraph as one more block of the item open innermost.
    fn append_to_item(&mut self, runs: Vec<Inline>, props: ParaProps, style_id: &str, base: CharProps) {
        let block = text_block(&mut self.ids, runs, props, style_id, base);
        if let (Some(block), Some(item)) = (block, self.lists.last_mut().and_then(|l| l.items.last_mut())) {
            item.blocks.push(block);
        }
    }

    /// Start a list inside the list open now (or at the top of the story).
    fn open_list(&mut self, n: NumRef, def: Level, indent: f32) {
        self.lists.push(OpenList {
            num: n.num,
            level: n.level,
            ordered: def.format != NumFormat::Bullet,
            start: u64::from(def.start),
            marker: marker_of(def.format),
            id: self.ids.next("b"),
            indent,
            items: Vec::new(),
        });
    }

    /// Add an item to the list open innermost.
    fn push_item(&mut self, item: ListItem) {
        if let Some(list) = self.lists.last_mut() {
            list.items.push(item);
        }
    }

    /// Close the innermost list into the list below it, or into `out`.
    fn close_innermost(&mut self, out: &mut Vec<Block>) {
        let Some(list) = self.lists.pop() else { return };
        if list.items.is_empty() {
            return;
        }
        let block = Block::new(
            list.id,
            BlockKind::List(List { ordered: list.ordered, start: list.start, marker: list.marker, items: list.items }),
        );
        let parent = self.lists.last_mut().and_then(|l| l.items.last_mut());
        match parent {
            Some(item) => item.blocks.push(block),
            None => match self.lists.last_mut() {
                Some(list) => list.items.push(ListItem { blocks: vec![block], marker_label: None }),
                None => out.push(block),
            },
        }
    }

    fn end_lists(&mut self, out: &mut Vec<Block>) {
        while !self.lists.is_empty() {
            self.close_innermost(out);
        }
    }

    /// The runs of a paragraph as inlines, with effective formatting.
    fn inlines(&mut self, p: &Paragraph, style_id: Option<&str>) -> Vec<Inline> {
        let objects: Vec<(usize, &InlineObject)> = p.objects_with_offsets().collect();
        let styles = self.styles;
        let mut out = Vec::new();
        for (range, props) in p.run_ranges() {
            let effective = styles.resolve_char(style_id, props);
            let run = Run {
                props: char_props(&effective),
                link: effective.link.clone().filter(|l| !l.is_empty()),
                deleted: effective.del.is_some(),
            };
            let mut text = String::new();
            let mut offset = range.start;
            let Some(slice) = p.text.get(range) else { continue };
            for ch in slice.chars() {
                match ch {
                    OBJ => {
                        push_text(&mut out, &mut text, &run, &mut self.losses);
                        if let Some((_, object)) = objects.iter().find(|(at, _)| *at == offset) {
                            self.object(object, &run, &mut out);
                        }
                    }
                    PAGE_BREAK => {
                        push_text(&mut out, &mut text, &run, &mut self.losses);
                        self.losses.add("manual page break", 1);
                    }
                    COLUMN_BREAK => {
                        push_text(&mut out, &mut text, &run, &mut self.losses);
                        self.losses.add("manual column break", 1);
                    }
                    '\t' => {
                        push_text(&mut out, &mut text, &run, &mut self.losses);
                        out.push(Inline::Tab);
                    }
                    _ => text.push(ch),
                }
                offset += ch.len_utf8();
            }
            push_text(&mut out, &mut text, &run, &mut self.losses);
        }
        out
    }

    /// A paragraph's objects: pictures, notes and fields stay in the text;
    /// shapes become a canvas after the paragraph.
    fn object(&mut self, object: &InlineObject, run: &Run, out: &mut Vec<Inline>) {
        match object {
            InlineObject::Image { media, alt, .. } => {
                let resource = self.resource(media);
                if resource.is_none() {
                    self.losses.add("picture without bytes", 1);
                }
                out.push(Inline::Image { resource, src: None, alt: alt.clone() });
            }
            InlineObject::Graphic { alt, .. } => {
                self.losses.add("vector drawing", 1);
                out.push(Inline::Image { resource: None, src: None, alt: alt.clone() });
            }
            InlineObject::Shape { story: Some(story), .. } => {
                let blocks = self.story_blocks(*story);
                self.placed.push(Block::new(self.ids.next("b"), BlockKind::Group { children: blocks }));
            }
            InlineObject::Shape { .. } => self.losses.add("shape", 1),
            InlineObject::Group { children, w, h, ch_w, ch_h, .. } => {
                self.group(children, 0.0, 0.0, scale(*w, *ch_w), scale(*h, *ch_h));
            }
            InlineObject::Field { instr, result, .. } => {
                out.push(Inline::FieldStart { instruction: instr.clone() });
                push_text(out, &mut result.clone(), run, &mut self.losses);
                out.push(Inline::FieldEnd);
            }
            InlineObject::FieldStart { instr, .. } => out.push(Inline::FieldStart { instruction: instr.clone() }),
            InlineObject::FieldEnd => out.push(Inline::FieldEnd),
            InlineObject::NoteRef { id, .. } => out.push(Inline::NoteRef { id: id.to_string() }),
            InlineObject::CommentStart { id } => {
                out.push(Inline::CommentRef(CommentRef { id: id.to_string(), start: true }));
            }
            InlineObject::CommentEnd { id } => {
                out.push(Inline::CommentRef(CommentRef { id: id.to_string(), start: false }));
            }
            InlineObject::Equation { linear, display, math } => {
                let latex = if math.nodes.is_empty() { linear.clone() } else { wordcraft_doc::math_latex::to_latex(&math.nodes) };
                out.push(Inline::Math { latex, display: *display });
            }
            InlineObject::Ruby { base, .. } => push_text(out, &mut base.clone(), run, &mut self.losses),
            InlineObject::PositionalTab { .. } => out.push(Inline::Tab),
            InlineObject::Opaque { format, text, .. } => {
                self.losses.note("opaque content", format.clone());
                push_text(out, &mut text.clone(), run, &mut self.losses);
            }
            // The words between the control's marks are carried; the wrapper
            // itself is not something a reader saw.
            InlineObject::ControlStart { .. } | InlineObject::ControlEnd => {}
            InlineObject::BookmarkStart { name } => out.push(Inline::Bookmark { id: name.clone() }),
            InlineObject::BookmarkEnd { .. } | InlineObject::PermStart { .. } | InlineObject::PermEnd { .. } => {}
        }
    }

    /// The children of a group of shapes, each where it sits. `(ox, oy)` is
    /// the group's own place and `(sx, sy)` the scale from its child space.
    fn group(&mut self, children: &[wordcraft_doc::para::GroupChild], ox: f32, oy: f32, sx: f32, sy: f32) {
        for child in children {
            let (x, y) = (ox + child.x * sx, oy + child.y * sy);
            let size = |w: f32, h: f32| Size { width: w * sx, height: h * sy };
            let frame = |w: f32, h: f32| Frame { x, y, size: size(w, h), rotation_deg: 0.0, floating: false };
            match &child.obj {
                InlineObject::Shape { story: Some(story), w, h, .. } => {
                    let blocks = self.story_blocks(*story);
                    let mut block = Block::new(self.ids.next("b"), BlockKind::Group { children: blocks });
                    block.frame = Some(frame(*w, *h));
                    self.placed.push(block);
                }
                InlineObject::Image { media, alt, w, h, .. } => {
                    let resource = self.resource(media);
                    let figure = super::Figure { media: super::Media::Image, resource, src: None, alt: alt.clone(), crop: None, caption: Vec::new() };
                    let mut block = Block::new(self.ids.next("b"), BlockKind::Figure(figure));
                    block.frame = Some(frame(*w, *h));
                    self.placed.push(block);
                }
                InlineObject::Graphic { alt, w, h, .. } => {
                    self.losses.add("vector drawing", 1);
                    let figure = super::Figure { media: super::Media::Image, resource: None, src: None, alt: alt.clone(), crop: None, caption: Vec::new() };
                    let mut block = Block::new(self.ids.next("b"), BlockKind::Figure(figure));
                    block.frame = Some(frame(*w, *h));
                    self.placed.push(block);
                }
                InlineObject::Group { children, w, h, ch_w, ch_h, .. } => {
                    self.group(children, x, y, sx * scale(*w, *ch_w), sy * scale(*h, *ch_h));
                }
                other => {
                    let mut runs = Vec::new();
                    self.object(other, &Run::plain(), &mut runs);
                    if let Some(block) = text_block(&mut self.ids, runs, ParaProps::default(), "", CharProps::default()) {
                        self.placed.push(block);
                    }
                }
            }
        }
    }

    /// The blocks of a text box story, in natural reading order.
    fn story_blocks(&mut self, story: u32) -> Vec<Block> {
        self.stories_used.insert(story);
        match self.parts.get(&story) {
            Some(part) => self.flow(&part.blocks),
            None => Vec::new(),
        }
    }

    /// The resource of a picture, registered the first time it is used.
    fn resource(&mut self, name: &str) -> Option<ResourceId> {
        if let Some(id) = self.media.get(name) {
            return Some(id);
        }
        let source = self.source_media;
        let bytes = source.get(name)?;
        Some(self.media.register(name, media_type(name), bytes.as_ref().clone()))
    }

    fn table(&mut self, t: &wordcraft_doc::Table) -> Option<Block> {
        if t.rows.is_empty() {
            return None;
        }
        let mut rows: Vec<TableRow> = Vec::new();
        let mut seams: Vec<Vec<Seam>> = Vec::new();
        let mut flagged = 0;
        let mut cols = t.grid.len();
        // Open vertical merges: column -> (row, cell) of the cell that started the merge.
        let mut open: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        for (ri, row) in t.rows.iter().enumerate() {
            let places = place(&t.grid, row);
            let mut cells = Vec::new();
            let mut row_seams = Vec::new();
            for (cell, &(col, span)) in row.cells.iter().zip(&places) {
                match cell.props.vmerge {
                    // Covered by the cell above: lengthen that cell.
                    VMerge::Continue => {
                        if let Some(&(r, c)) = open.get(&col) {
                            rows[r].cells[c].row_span += 1;
                        }
                        continue;
                    }
                    VMerge::Restart => {
                        open.insert(col, (ri, cells.len()));
                    }
                    VMerge::None => {
                        open.remove(&col);
                    }
                }
                let blocks = self.flow(&cell.blocks);
                cells.push(TableCell { blocks, col_span: span as u32, row_span: 1, props: cell_props(&cell.props) });
                row_seams.push(Seam::of(&cell.props, col, span));
            }
            cols = cols.max(places.last().map(|&(col, span)| col + span).unwrap_or(0));
            if row.props.header && flagged == ri {
                flagged += 1;
            }
            let grid_before = places.first().map_or(0, |&(col, _)| col) as u32;
            rows.push(TableRow { cells, height: row.props.height, grid_before });
            seams.push(row_seams);
        }
        // Cells the source draws no line between read as one.
        for (row, seams) in rows.iter_mut().zip(seams.iter_mut()) {
            join_unbordered(row, seams);
        }
        if rows.iter().all(|r| r.cells.is_empty()) {
            return None;
        }
        let caption = t.props.caption.as_ref().and_then(|text| {
            let runs: Vec<Inline> = vec![Inline::Text { text: text.clone(), props: CharProps::default() }];
            text_block(&mut self.ids, runs, ParaProps::default(), "", CharProps::default())
        });
        let mut table = Table {
            rows,
            col_count: cols as u32,
            header_rows: flagged as u32,
            widths: t.grid.iter().map(|w| (*w > 0.0).then_some(*w)).collect(),
            caption: caption.map(|block| vec![block]),
        };
        // Columns too narrow for a word hold margin, not data; a file
        // converted from .doc starts many a table with one.
        drop_margin_columns(&mut table);
        // A table whose source marks no header row still has one in the
        // reader's eye.
        if table.header_rows == 0 {
            table.header_rows = table.infer_header_rows();
        }
        Some(Block::new(self.ids.next("b"), BlockKind::Table(table)))
    }

    fn section(&mut self, upto: Option<usize>, props: &SectionProps) -> Section {
        Section {
            upto,
            props: super::SectionProps {
                page: (props.page_w > 0.0 && props.page_h > 0.0).then_some(Size { width: props.page_w, height: props.page_h }),
                landscape: props.landscape,
                margins: Some(Insets {
                    top: props.margin_top,
                    right: props.margin_right,
                    bottom: props.margin_bottom,
                    left: props.margin_left,
                }),
                columns: props.columns.count,
            },
            headers: self.stories(&props.headers),
            footers: self.stories(&props.footers),
        }
    }

    fn stories(&mut self, set: &wordcraft_doc::section::HeaderSet) -> Vec<Story> {
        [
            (StoryVariant::Default, set.default),
            (StoryVariant::FirstPage, set.first),
            (StoryVariant::EvenPages, set.even),
        ]
        .into_iter()
        .filter_map(|(variant, id)| {
            let blocks = self.flow(&self.parts.get(&id?)?.blocks);
            (!blocks.is_empty()).then_some(Story { variant, blocks })
        })
        .collect()
    }

    fn comment(&mut self, id: u32, comment: &WcComment) -> Comment {
        let blocks = match self.parts.get(&comment.part) {
            Some(part) => self.flow(&part.blocks),
            None => Vec::new(),
        };
        Comment {
            id: id.to_string(),
            author: comment.author.clone(),
            date: (!comment.date.is_empty()).then(|| comment.date.clone()),
            blocks,
            replies: Vec::new(),
        }
    }
}

/// Formatting of one run, resolved.
struct Run {
    props: CharProps,
    link: Option<String>,
    /// Removed by a tracked change.
    deleted: bool,
}

impl Run {
    fn plain() -> Self {
        Run { props: CharProps::default(), link: None, deleted: false }
    }
}

/// Move `text` into `out` as inlines: a line break is an inline of its own,
/// a hyperlink wraps what it covers.
fn push_text(out: &mut Vec<Inline>, text: &mut String, run: &Run, losses: &mut Losses) {
    let text = std::mem::take(text);
    if text.is_empty() {
        return;
    }
    if run.deleted {
        losses.add("text deleted by a tracked change", text.chars().count() as u32);
        return;
    }
    if run.props.hidden {
        losses.add("hidden text", text.chars().count() as u32);
        return;
    }
    let mut pieces: Vec<Inline> = Vec::new();
    for (i, piece) in text.split(LINE_BREAK).enumerate() {
        if i > 0 {
            pieces.push(Inline::LineBreak);
        }
        if !piece.is_empty() {
            pieces.push(Inline::Text { text: piece.to_string(), props: run.props.clone() });
        }
    }
    match &run.link {
        Some(url) => out.push(Inline::Link { target: LinkTarget::External(url.clone()), runs: pieces }),
        None => out.extend(pieces),
    }
}

/// A text block from inlines; `None` when nothing is in them.
fn text_block(ids: &mut Ids, runs: Vec<Inline>, props: ParaProps, style: &str, base: CharProps) -> Option<Block> {
    if runs.is_empty() {
        return None;
    }
    let mut block = Block::new(ids.next("b"), BlockKind::Paragraph(super::Paragraph { runs, props, base }));
    if !style.is_empty() && style != "Normal" {
        block.style = Some(style.to_string());
    }
    Some(block)
}

fn scale(outer: f32, inner: f32) -> f32 {
    if inner > 0.0 {
        outer / inner
    } else {
        1.0
    }
}

fn is_code(style_name: &str) -> bool {
    let name = style_name.to_ascii_lowercase();
    CODE_STYLES.iter().any(|code| name.contains(code))
}

fn para_props(rp: &ResolvedPara) -> ParaProps {
    let not_zero = |v: f32| (v != 0.0).then_some(v);
    ParaProps {
        align: match rp.align {
            wordcraft_doc::props::Align::Left => Align::Left,
            wordcraft_doc::props::Align::Center => Align::Center,
            wordcraft_doc::props::Align::Right => Align::Right,
            wordcraft_doc::props::Align::Justify | wordcraft_doc::props::Align::Distribute => Align::Justify,
        },
        indent_left: not_zero(rp.indent_left),
        indent_first: not_zero(rp.indent_first),
        space_before: not_zero(rp.space_before),
        space_after: not_zero(rp.space_after),
        line_spacing: match &rp.line_spacing {
            wordcraft_doc::props::LineSpacing::Multiple(v) => Some(*v),
            _ => None,
        },
        keep_with_next: rp.keep_next,
        numbering: rp.numbering.as_ref().map(|n| (n.num, u32::from(n.level))),
    }
}

fn char_props(c: &ResolvedChar) -> CharProps {
    CharProps {
        bold: c.bold,
        italic: c.italic,
        strike: c.strike || c.double_strike,
        underline: !matches!(c.underline, Underline::None),
        code: false,
        hidden: c.hidden,
        colour: colour(&c.color),
        background: c.shading.map(rgb),
        size_pt: (c.size > 0.0).then_some(c.size),
        font: (!c.font.is_empty()).then(|| c.font.clone()),
        baseline: match c.vert_align {
            VertAlign::Baseline => Baseline::Normal,
            VertAlign::Superscript => Baseline::Super,
            VertAlign::Subscript => Baseline::Sub,
        },
    }
}

/// What a style says directly, before anything is resolved over it.
fn direct_char_props(c: &WcCharProps) -> CharProps {
    CharProps {
        bold: c.bold.unwrap_or(false),
        italic: c.italic.unwrap_or(false),
        strike: c.strike.unwrap_or(false) || c.double_strike.unwrap_or(false),
        underline: c.underline.is_some_and(|u| !matches!(u, Underline::None)),
        code: false,
        hidden: c.hidden.unwrap_or(false),
        colour: c.color.as_ref().and_then(colour),
        background: c.shading.map(rgb),
        size_pt: c.size.filter(|s| *s > 0.0),
        font: c.font.clone(),
        baseline: Baseline::Normal,
    }
}

fn colour(color: &TextColor) -> Option<Colour> {
    match color {
        TextColor::Auto => None,
        TextColor::Rgb(rgb) => Some(Colour::rgb(rgb.0, rgb.1, rgb.2)),
    }
}

fn rgb(rgb: wordcraft_doc::props::Rgb) -> Colour {
    Colour::rgb(rgb.0, rgb.1, rgb.2)
}

fn cell_props(props: &wordcraft_doc::props::CellProps) -> CellProps {
    let border = |b: &wordcraft_doc::props::Border| {
        (b.style != BorderStyle::None).then(|| Border {
            style: format!("{:?}", b.style).to_ascii_lowercase(),
            width: b.width,
            colour: b.color.map(rgb),
        })
    };
    let none = Borders::default();
    let borders = props.borders.as_ref().unwrap_or(&none);
    CellProps {
        fill: props.shading.map(rgb),
        borders: vec![
            borders.top.as_ref().and_then(border),
            borders.right.as_ref().and_then(border),
            borders.bottom.as_ref().and_then(border),
            borders.left.as_ref().and_then(border),
        ],
        valign: match props.valign {
            None | Some(WcVAlign::Top) => VAlign::Top,
            Some(WcVAlign::Center) => VAlign::Middle,
            Some(WcVAlign::Bottom) => VAlign::Bottom,
        },
    }
}

/// A column no wider than this, in points, cannot hold a character beside
/// its cell margins (0.1 inch).
const MARGIN_COLUMN: f32 = 7.2;

/// The edges of one cell as the source spells them out.
#[derive(Debug)]
struct Seam {
    /// Columns the cell starts at and ends before.
    start: usize,
    end: usize,
    /// The source says "no line" on this side (not merely nothing).
    left_nil: bool,
    right_nil: bool,
    /// The source draws a line above or below the cell.
    lined: bool,
}

impl Seam {
    fn of(props: &wordcraft_doc::props::CellProps, start: usize, span: usize) -> Seam {
        let nil = |side: Option<wordcraft_doc::props::Border>| side.is_some_and(|border| border.style == BorderStyle::None);
        let line = |side: Option<wordcraft_doc::props::Border>| side.is_some_and(|border| border.is_visible());
        let borders = props.borders.unwrap_or_default();
        Seam {
            start,
            end: start + span,
            left_nil: nil(borders.left),
            right_nil: nil(borders.right),
            lined: line(borders.top) || line(borders.bottom),
        }
    }
}

/// Joins the cells of a row that read as one: the source draws no line
/// between them. A header band often comes out of a conversion from .doc as
/// an empty cell beside its label.
fn join_unbordered(row: &mut TableRow, seams: &mut Vec<Seam>) {
    let mut i = 0;
    while i + 1 < row.cells.len() {
        let (a, b) = (&seams[i], &seams[i + 1]);
        if !(a.right_nil && b.left_nil && a.lined && b.lined && a.end == b.start) {
            i += 1;
            continue;
        }
        let mut right = row.cells.remove(i + 1);
        let left = &mut row.cells[i];
        left.col_span += right.col_span;
        left.row_span = left.row_span.max(right.row_span);
        let empty = |cell: &TableCell| super::plain_text(&cell.blocks).trim().is_empty();
        if empty(left) {
            left.blocks = right.blocks;
        } else if !empty(&right) {
            left.blocks.append(&mut right.blocks);
        }
        // The joined cell takes the right cell's right edge.
        let right_edge = std::mem::take(&mut right.props.borders[1]);
        let bottom = std::mem::take(&mut right.props.borders[2]);
        left.props.borders[1] = right_edge;
        if left.props.borders[2].is_none() {
            left.props.borders[2] = bottom;
        }
        if left.props.fill.is_none() {
            left.props.fill = right.props.fill;
        }
        if left.props.valign == VAlign::Top {
            left.props.valign = right.props.valign;
        }
        let seam = seams.remove(i + 1);
        seams[i].end = seam.end;
        seams[i].right_nil = seam.right_nil;
    }
}

/// Takes out the columns that are too narrow for a word and empty in every
/// row: they are margin. Without this a header band sits over a column of
/// its own that never holds anything.
fn drop_margin_columns(table: &mut Table) {
    let cols = table.col_count as usize;
    let mut margin: Vec<bool> = (0..cols)
        .map(|c| table.widths.get(c).and_then(|width| *width).is_some_and(|width| width <= MARGIN_COLUMN))
        .collect();
    // A cell with words that lies wholly in narrow columns makes them columns.
    for row in &table.rows {
        let mut col = row.grid_before as usize;
        for cell in &row.cells {
            let over = (col + cell.col_span as usize).min(cols);
            if !super::plain_text(&cell.blocks).trim().is_empty() && !margin[col..over].iter().any(|m| !*m) {
                margin[col..over].fill(false);
            }
            col += cell.col_span.max(1) as usize;
        }
    }
    let gone = margin.iter().filter(|m| **m).count();
    if gone == 0 {
        return;
    }
    // Columns before `c` that go.
    let before = |c: usize| margin.iter().take(c).filter(|m| **m).count();
    for row in &mut table.rows {
        // Cells are found by their place on the old grid.
        let old_before = row.grid_before as usize;
        row.grid_before = (old_before - before(old_before)) as u32;
        let mut col = old_before;
        row.cells.retain_mut(|cell| {
            let span = cell.col_span as usize;
            let kept = span - margin.iter().take((col + span).min(cols)).skip(col).filter(|m| **m).count();
            col += span;
            cell.col_span = kept as u32;
            kept > 0
        });
    }
    let mut kept = 0;
    table.widths.retain(|_| {
        let keep = !margin[kept];
        kept += 1;
        keep
    });
    table.col_count -= gone as u32;
}

/// Where each cell of a row sits on the grid: (column, span) per cell. The
/// declared spans count when they add up to the grid. A row that falls short
/// of it or runs past it (as after a conversion from .doc) is placed by the
/// width of its cells, which is how Word lays it out.
fn place(grid: &[f32], row: &wordcraft_doc::Row) -> Vec<(usize, usize)> {
    let spans: Vec<usize> = row.cells.iter().map(|cell| cell.props.span.max(1) as usize).collect();
    let before = row.props.grid_before as usize;
    let total = before + spans.iter().sum::<usize>() + row.props.grid_after as usize;
    let widths: Option<Vec<f32>> = row.cells.iter().map(|cell| cell.props.width).collect();
    let Some(widths) = widths.filter(|_| !grid.is_empty() && total != grid.len()) else {
        let mut col = before;
        return spans
            .into_iter()
            .map(|span| {
                let at = col;
                col += span;
                (at, span)
            })
            .collect();
    };
    // The ends of the grid columns and of the row's cells, from the left edge.
    let mut edges = vec![0.0];
    edges.extend(grid.iter().scan(0.0, |x, width| {
        *x += *width;
        Some(*x)
    }));
    let nearest = |x: f32| {
        edges.iter().copied().enumerate().min_by(|(_, a), (_, b)| (a - x).abs().total_cmp(&(b - x).abs())).map_or(0, |(i, _)| i)
    };
    let mut out = Vec::new();
    let mut x = 0.0;
    for width in widths {
        let start = nearest(x).min(edges.len() - 1);
        x += width.max(0.0);
        let end = nearest(x).max(start + 1);
        out.push((start, end - start));
    }
    out
}

/// The numbering system of a list level, `None` for bullets.
fn marker_of(format: NumFormat) -> Option<Marker> {
    match format {
        NumFormat::Bullet | NumFormat::None => None,
        NumFormat::Decimal | NumFormat::DecimalZero => Some(Marker::Decimal),
        NumFormat::LowerLetter => Some(Marker::LowerAlpha),
        NumFormat::UpperLetter => Some(Marker::UpperAlpha),
        NumFormat::LowerRoman => Some(Marker::LowerRoman),
        NumFormat::UpperRoman => Some(Marker::UpperRoman),
        // Every other system counts: Chinese, Japanese, Korean, Thai, Hindi…
        _ => Some(Marker::Ideograph),
    }
}

/// Where the text of a numbered paragraph starts, in points from the margin.
/// The list level's indent applies unless the paragraph sets its own or, for
/// a list that comes from a style, the style chain does (as Word does).
fn list_indent(rp: &ResolvedPara, p: &Paragraph, level: &Level, styles: &StyleSheet) -> f32 {
    let own = |value: Option<f32>, chars: Option<f32>| value.is_some() || chars.is_some_and(|c| c != 0.0);
    let (style_left, _) =
        if p.props.numbering.is_some() { (false, false) } else { styles.indents_over_list(&rp.style) };
    if own(p.props.indent_left, p.props.indent_left_chars) || style_left { rp.indent_left } else { level.indent }
}

/// Media type of a picture, by the extension of its name.
fn media_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        Some("tif" | "tiff") => "image/tiff",
        Some("emf") => "image/x-emf",
        Some("wmf") => "image/x-wmf",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wordcraft_doc::props::{Border as WcBorder, CellProps as WcCellProps, RowProps};
    use wordcraft_doc::{Cell, ControlWrap, Row};

    /// Cell edges as the source spells them: `t r b l` is a line, `.` is
    /// "no line", a space says nothing.
    fn edges(spec: &str) -> Option<Borders> {
        let side = |c: u8| match c {
            b't' | b'r' | b'b' | b'l' => Some(WcBorder::single(0.5)),
            b'.' => Some(WcBorder { style: BorderStyle::None, ..WcBorder::default() }),
            _ => None,
        };
        let bytes = spec.as_bytes();
        let [top, right, bottom, left] = [side(bytes[0]), side(bytes[1]), side(bytes[2]), side(bytes[3])];
        (top.is_some() || right.is_some() || bottom.is_some() || left.is_some())
            .then_some(Borders { top, right, bottom, left, between: None, inside_v: None })
    }

    /// An IR cell beside its seam, from what the source says of it.
    fn cell(text: &str, span: u32, start: usize, spec: &str) -> (TableCell, Seam) {
        let props = WcCellProps { span, borders: edges(spec), ..WcCellProps::default() };
        let runs = vec![Inline::Text { text: text.into(), props: CharProps::default() }];
        let mut ids = Ids::default();
        let blocks = text_block(&mut ids, runs, ParaProps::default(), "", CharProps::default()).into_iter().collect();
        (TableCell { blocks, col_span: span, row_span: 1, props: cell_props(&props) }, Seam::of(&props, start, span as usize))
    }

    fn source_cell(width: Option<f32>, span: u32) -> Cell {
        let mut cell = Cell::with_text("x");
        cell.props.width = width;
        cell.props.span = span;
        cell
    }

    fn source_row(cells: Vec<Cell>, before: u32, after: u32) -> Row {
        Row { props: RowProps { grid_before: before, grid_after: after, ..RowProps::default() }, cells, controls: ControlWrap::default() }
    }

    #[test]
    fn cells_sit_where_their_spans_say_when_they_add_up() {
        let row = source_row(vec![source_cell(Some(200.0), 2), source_cell(Some(100.0), 1)], 0, 0);
        assert_eq!(place(&[50.0, 50.0, 100.0], &row), vec![(0, 2), (2, 1)]);
        let shifted = source_row(vec![source_cell(Some(50.0), 1), source_cell(Some(150.0), 2)], 1, 0);
        assert_eq!(place(&[10.0, 50.0, 50.0, 100.0], &shifted), vec![(1, 1), (2, 2)]);
        // Without a width to go by, the spans count even when they fall short.
        let bare = source_row(vec![source_cell(None, 1), source_cell(None, 1)], 0, 0);
        assert_eq!(place(&[50.0, 50.0, 100.0], &bare), vec![(0, 1), (1, 1)]);
    }

    #[test]
    fn a_row_that_falls_short_of_the_grid_is_placed_by_the_width_of_its_cells() {
        // A narrow first column: the row's first cell lies over it and the next.
        let sliver = source_row(vec![source_cell(Some(60.0), 1), source_cell(Some(35.0), 1)], 0, 0);
        assert_eq!(place(&[5.0, 60.0, 35.0], &sliver), vec![(0, 2), (2, 1)]);
        // Two cells as wide as three columns.
        let wide = source_row(vec![source_cell(Some(50.0), 1), source_cell(Some(50.0), 1)], 0, 0);
        assert_eq!(place(&[40.0, 40.0, 20.0], &wide), vec![(0, 1), (1, 2)]);
    }

    #[test]
    fn cells_with_no_line_between_them_read_as_one() {
        // An empty cell whose right edge is "no line", then the label whose
        // left edge is: how a conversion from .doc splits a header band.
        let (empty, a) = cell("", 1, 0, "t.bl");
        let (label, b) = cell("Region", 1, 1, "trb.");
        let mut row = TableRow { cells: vec![empty, label], height: None, grid_before: 0 };
        let mut seams = vec![a, b];
        assert!(seams[0].right_nil && seams[0].lined && seams[1].left_nil && seams[1].lined, "{seams:?}");
        join_unbordered(&mut row, &mut seams);
        assert_eq!(row.cells.len(), 1);
        assert_eq!(row.cells[0].col_span, 2);
        assert_eq!(super::super::plain_text(&row.cells[0].blocks).trim(), "Region");
        assert_eq!((seams[0].start, seams[0].end), (0, 2));
        // The joined cell keeps its left edge and takes the right cell's right edge.
        assert_eq!(row.cells[0].props.borders.iter().map(Option::is_some).collect::<Vec<_>>(), [true, true, true, true]);
    }

    #[test]
    fn a_line_or_silence_between_cells_keeps_them_apart() {
        let (a, sa) = cell("a", 1, 0, "trbl");
        let (b, sb) = cell("b", 1, 1, "trbl");
        let mut row = TableRow { cells: vec![a, b], height: None, grid_before: 0 };
        join_unbordered(&mut row, &mut vec![sa, sb]);
        assert_eq!(row.cells.len(), 2, "a drawn line separates");
        // A table that says nothing of borders has none of its own: every
        // cell would join, so none does.
        let (a, sa) = cell("a", 1, 0, "  ..");
        let (b, sb) = cell("b", 1, 1, "  ..");
        let mut row = TableRow { cells: vec![a, b], height: None, grid_before: 0 };
        join_unbordered(&mut row, &mut vec![sa, sb]);
        assert_eq!(row.cells.len(), 2);
    }

    #[test]
    fn a_narrow_column_nothing_sits_in_is_margin() {
        let (band, _) = cell("Region", 3, 0, "trbl");
        let names = vec![cell("North", 1, 1, "trbl").0, cell("South", 1, 2, "trbl").0, cell("Total", 1, 3, "trbl").0];
        let mut table = Table {
            rows: vec![
                TableRow { cells: vec![band], height: None, grid_before: 0 },
                TableRow { cells: names, height: None, grid_before: 1 },
            ],
            col_count: 4,
            header_rows: 0,
            widths: vec![Some(5.6), Some(70.0), Some(70.0), Some(40.0)],
            caption: None,
        };
        drop_margin_columns(&mut table);
        assert_eq!(table.col_count, 3);
        assert_eq!(table.widths, [Some(70.0), Some(70.0), Some(40.0)]);
        assert_eq!(table.rows[0].cells[0].col_span, 2);
        assert_eq!(table.rows[1].grid_before, 0);
        assert_eq!(table.rows[1].cells.iter().map(|cell| cell.col_span).collect::<Vec<_>>(), [1, 1, 1]);
        // With the band over the names row, the table has a two-row header.
        assert_eq!(table.infer_header_rows(), 2);
    }

    fn note(mark: Option<&str>, text: &str) -> Vec<Block> {
        let mut runs = Vec::new();
        if let Some(mark) = mark {
            runs.push(Inline::NoteRef { id: mark.into() });
        }
        runs.push(Inline::Text { text: text.into(), props: CharProps::default() });
        text_block(&mut Ids::default(), runs, ParaProps::default(), "", CharProps::default()).into_iter().collect()
    }

    #[test]
    fn a_note_does_not_repeat_its_own_reference_mark() {
        let mut blocks = note(Some("7"), " The note body.");
        drop_own_mark(&mut blocks, 7);
        assert_eq!(blocks.len(), 1);
        assert_eq!(super::super::plain_text(&blocks), "The note body.\n");
        // Another note's mark, met inside this one, is a reference: it stays.
        let mut blocks = note(Some("8"), " The note body.");
        drop_own_mark(&mut blocks, 7);
        assert_eq!(super::super::plain_text(&blocks), " The note body.\n");
        // Only whitespace left: no block at all.
        let mut blocks = note(Some("7"), "  ");
        drop_own_mark(&mut blocks, 7);
        assert!(blocks.is_empty());
    }

    #[test]
    fn a_narrow_column_with_words_of_its_own_is_a_column() {
        let (number, _) = cell("1", 1, 0, "trbl");
        let (name, _) = cell("name", 1, 1, "trbl");
        let mut table = Table {
            rows: vec![TableRow { cells: vec![number, name], height: None, grid_before: 0 }],
            col_count: 2,
            header_rows: 0,
            widths: vec![Some(6.0), Some(80.0)],
            caption: None,
        };
        drop_margin_columns(&mut table);
        assert_eq!(table.col_count, 2);
        assert_eq!(table.rows[0].cells.len(), 2);
    }
}
