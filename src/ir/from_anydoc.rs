//! anydoc's model to the IR.
//!
//! anydoc reads twelve formats into one Markdown-shaped model: text,
//! headings, lists, tables with spans, notes, images, code and math, with
//! bold, italic, strike and code as the only hints. It is the reader for
//! everything outside docx, xlsx and pptx, where the storytold readers hold
//! more.

use anydoc::model::{Block, CellSlot, ImageSource, Inline as AdInline, LinkTarget, NoteKind, TableKind};

use super::{BlockKind, Bundle, CharProps, Converted, Ids, Inline, Ir, Kind, Losses, Marker, MediaTable,
            Note, ParaProps, Source, Table, TextDoc, VAlign};

/// Convert anydoc's model into a bundle. `source` says where it came from.
/// Takes the model by value: the picture bytes move into the media table.
pub fn from_anydoc(doc: anydoc::model::Document, source: Source) -> Converted {
    let anydoc::model::Document { blocks, notes, assets } = doc;
    let mut media = MediaTable::default();
    for asset in assets {
        media.register(&asset.origin_part, &asset.media_type, asset.bytes);
    }
    let mut ctx = Ctx { ids: Ids::default(), losses: Losses::default() };
    let body = ctx.blocks(&blocks, &media);
    let notes = notes
        .into_iter()
        .map(|note| Note {
            id: note.id.clone(),
            kind: match note.kind {
                NoteKind::Footnote => super::NoteKind::Footnote,
                NoteKind::Endnote => super::NoteKind::Endnote,
            },
            blocks: ctx.blocks(&note.blocks, &media),
        })
        .collect();
    Converted {
        bundle: Bundle {
            ir: Ir {
                kind: Kind::Text(TextDoc { body, sections: Vec::new(), notes, comments: Vec::new() }),
                resources: media.resources,
                styles: Default::default(),
                names: Vec::new(),
                losses: ctx.losses.into_list(),
            },
            source,
        },
        media: media.bytes,
    }
}

struct Ctx {
    ids: Ids,
    losses: Losses,
}

impl Ctx {
    fn blocks(&mut self, blocks: &[Block], media: &MediaTable) -> Vec<super::Block> {
        blocks.iter().filter_map(|b| self.block(b, media)).collect()
    }

    fn block(&mut self, block: &Block, media: &MediaTable) -> Option<super::Block> {
        use super::Block as IrBlock;
        let id = self.ids.next("b");
        let kind = match block {
            Block::Heading { level, content, .. } => BlockKind::Heading(super::Heading {
                level: *level,
                number: None,
                runs: self.inlines(content),
                props: ParaProps::default(),
                base: CharProps::default(),
            }),
            Block::Paragraph(inlines) => BlockKind::Paragraph(super::Paragraph {
                runs: self.inlines(inlines),
                props: ParaProps::default(),
                base: CharProps::default(),
            }),
            Block::List(list) => BlockKind::List(self.list(list, media)),
            Block::Table(table) => match self.table(table, media)? {
                TableOrBlocks::Table(t) => BlockKind::Table(t),
                // A table used for layout is not a table to a reader: its
                // cells follow one another.
                TableOrBlocks::Blocks(blocks) => return Some(IrBlock::new(id, BlockKind::Group { children: blocks })),
            },
            Block::BlockQuote(inner) => BlockKind::Quote { children: self.blocks(inner, media) },
            Block::CodeBlock { lang, text } => {
                BlockKind::Code { language: lang.clone(), text: text.clone() }
            }
            Block::Rule => BlockKind::Rule,
            Block::Math(tex) => BlockKind::Math { latex: tex.clone() },
        };
        Some(IrBlock::new(id, kind))
    }

    fn list(&mut self, list: &anydoc::model::List, media: &MediaTable) -> super::List {
        use anydoc::model::MarkerKind;
        super::List {
            ordered: list.marker.ordered(),
            start: list.start,
            marker: Some(match list.marker {
                MarkerKind::Bullet => Marker::Bullet,
                MarkerKind::Decimal => Marker::Decimal,
                MarkerKind::LowerAlpha => Marker::LowerAlpha,
                MarkerKind::UpperAlpha => Marker::UpperAlpha,
                MarkerKind::LowerRoman => Marker::LowerRoman,
                MarkerKind::UpperRoman => Marker::UpperRoman,
            }),
            items: list
                .items
                .iter()
                .map(|item| super::ListItem {
                    blocks: self.blocks(&item.blocks, media),
                    marker_label: item.marker_label.clone(),
                })
                .collect(),
        }
    }

    fn table(&mut self, table: &anydoc::model::Table, media: &MediaTable) -> Option<TableOrBlocks> {
        if matches!(table.kind, TableKind::Layout) {
            let mut blocks = Vec::new();
            for row in &table.grid {
                for slot in row {
                    if let CellSlot::Origin(cell) = slot {
                        blocks.extend(self.blocks(&cell.blocks, media));
                    }
                }
            }
            return Some(TableOrBlocks::Blocks(blocks));
        }
        let mut rows = Vec::new();
        let mut cols = 0;
        for row in &table.grid {
            let mut cells = Vec::new();
            let mut col = 0;
            for slot in row {
                match slot {
                    CellSlot::Origin(cell) => {
                        col += cell.col_span.max(1);
                        cells.push(super::TableCell {
                            blocks: self.blocks(&cell.blocks, media),
                            col_span: cell.col_span.max(1),
                            row_span: cell.row_span.max(1),
                            props: cell_props(),
                        });
                    }
                    // The slot a spanned cell covers: not a cell of its own.
                    CellSlot::Covered { .. } => {}
                }
            }
            cols = cols.max(col);
            rows.push(super::TableRow { cells, height: None, grid_before: 0 });
        }
        if rows.is_empty() || cols == 0 {
            return None;
        }
        Some(TableOrBlocks::Table(Table {
            rows,
            col_count: cols,
            header_rows: table.header_rows as u32,
            widths: Vec::new(),
            caption: None,
        }))
    }

    fn inlines(&mut self, inlines: &[AdInline]) -> Vec<Inline> {
        let mut out = Vec::new();
        for inline in inlines {
            match inline {
                AdInline::Text { text, style } => out.push(Inline::Text {
                    text: text.clone(),
                    props: CharProps {
                        bold: style.bold,
                        italic: style.italic,
                        strike: style.strike,
                        code: style.code,
                        ..CharProps::default()
                    },
                }),
                AdInline::Link { content, target } => out.push(Inline::Link {
                    target: link_target(target),
                    runs: self.inlines(content),
                }),
                AdInline::Image { alt, source } => {
                    let (resource, src) = match source {
                        ImageSource::Asset(id) => (Some(id.0 as super::ResourceId), None),
                        ImageSource::External(url) => (None, Some(url.clone())),
                        ImageSource::Unavailable => {
                            self.losses.add("image that could not be extracted", 1);
                            (None, None)
                        }
                    };
                    out.push(Inline::Image { resource, src, alt: alt.clone() });
                }
                AdInline::Anchor(id) => out.push(Inline::Bookmark { id: id.clone() }),
                AdInline::NoteRef(id) => out.push(Inline::NoteRef { id: id.clone() }),
                AdInline::LineBreak => out.push(Inline::LineBreak),
                AdInline::Math(tex) => out.push(Inline::Math { latex: tex.clone(), display: false }),
                AdInline::Checkbox(checked) => out.push(Inline::Checkbox { checked: *checked }),
            }
        }
        out
    }
}

enum TableOrBlocks {
    Table(super::Table),
    Blocks(Vec<super::Block>),
}

fn link_target(target: &LinkTarget) -> super::LinkTarget {
    match target {
        LinkTarget::External(url) => super::LinkTarget::External(url.clone()),
        LinkTarget::Relative(url) => super::LinkTarget::Relative(url.clone()),
        LinkTarget::Anchor(a) => super::LinkTarget::Anchor(a.clone()),
    }
}

fn cell_props() -> super::CellProps {
    super::CellProps { fill: None, borders: Vec::new(), valign: VAlign::Top }
}
