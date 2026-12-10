//! Renderer unit tests over hand-built document models.

use std::collections::HashMap;

use anydoc::model::{
    Asset, AssetId, Block, Cell, CellSlot, Document, ImageSource, Inline, LinkTarget, List,
    ListItem, MarkerKind, Style, Table,
};
use xxun::naming;
use xxun::render::{gfm, typst_gen};

fn text(s: &str) -> Inline {
    Inline::Text { text: s.into(), style: Style::PLAIN }
}

fn styled(s: &str, style: Style) -> Inline {
    Inline::Text { text: s.into(), style }
}

fn para(items: Vec<Inline>) -> Block {
    Block::Paragraph(items)
}

#[test]
fn gfm_headings_emphasis_and_links() {
    let doc = Document {
        blocks: vec![
            Block::heading(1, vec![text("Title")]),
            para(vec![
                text("plain "),
                styled("bold", Style { bold: true, ..Style::PLAIN }),
                text(" and "),
                styled("it", Style { italic: true, ..Style::PLAIN }),
                text(" and code-free"),
            ]),
            para(vec![Inline::Link {
                content: vec![text("click")],
                target: LinkTarget::External("https://example.com/a(b)".into()),
            }]),
        ],
        ..Default::default()
    };
    let md = gfm::render(&doc, &HashMap::new());
    assert!(md.contains("# Title"), "{md}");
    assert!(md.contains("plain **bold** and *it*"), "{md}");
    assert!(md.contains("[click](https://example.com/a%28b%29)"), "{md}");
}

#[test]
fn gfm_escapes_line_start_markers() {
    let doc = Document {
        blocks: vec![para(vec![text("# not a heading")]), para(vec![text("1. not a list")])],
        ..Default::default()
    };
    let md = gfm::render(&doc, &HashMap::new());
    let lines: Vec<&str> = md.lines().collect();
    assert_eq!(lines[0], "\\# not a heading");
    assert_eq!(lines[2], "\\1. not a list");
}

#[test]
fn gfm_table_with_header_and_span_shadows() {
    let doc = Document {
        blocks: vec![Block::Table(Table {
            grid: vec![
                vec![
                    CellSlot::Origin(Cell::from_inlines(vec![text("H1")])),
                    CellSlot::Origin(Cell::from_inlines(vec![text("H2")])),
                ],
                vec![
                    CellSlot::Origin(Cell {
                        blocks: vec![para(vec![text("wide")])],
                        col_span: 2,
                        row_span: 1,
                    }),
                    CellSlot::Covered { origin_row: 1, origin_col: 0 },
                ],
            ],
            header_rows: 1,
            ..Default::default()
        })],
        ..Default::default()
    };
    let md = gfm::render(&doc, &HashMap::new());
    let lines: Vec<&str> = md.lines().collect();
    assert_eq!(lines[0], "| H1 | H2 |");
    assert_eq!(lines[1], "|---|---|");
    assert_eq!(lines[2], "| wide |"); // covered slot adds no cell
}

#[test]
fn gfm_image_links_use_caller_urls_in_first_use_order() {
    let doc = Document {
        blocks: vec![
            para(vec![Inline::Image {
                alt: "second".into(),
                source: ImageSource::Asset(AssetId(1)),
            }]),
            para(vec![Inline::Image {
                alt: "first".into(),
                source: ImageSource::Asset(AssetId(0)),
            }]),
        ],
        assets: vec![
            Asset { id: AssetId(0), media_type: "image/png".into(), origin_part: String::new(), bytes: vec![1] },
            Asset { id: AssetId(1), media_type: "image/jpeg".into(), origin_part: String::new(), bytes: vec![2] },
        ],
        ..Default::default()
    };
    let used = gfm::collect_assets(&doc);
    assert_eq!(used, vec![AssetId(1), AssetId(0)], "first-use order");
    let mut links = HashMap::new();
    links.insert(AssetId(1), "media/x/img-001.jpg".to_string());
    links.insert(AssetId(0), "media/x/img-002.png".to_string());
    let md = gfm::render(&doc, &links);
    assert!(md.contains("![second](media/x/img-001.jpg)"), "{md}");
    assert!(md.contains("![first](media/x/img-002.png)"), "{md}");
}

#[test]
fn gfm_notes_render_as_footnotes() {
    let doc = Document {
        blocks: vec![para(vec![text("claim"), Inline::NoteRef("n1".into())])],
        notes: vec![anydoc::model::Note {
            id: "n1".into(),
            kind: anydoc::model::NoteKind::Footnote,
            blocks: vec![para(vec![text("the evidence")])],
        }],
        ..Default::default()
    };
    let md = gfm::render(&doc, &HashMap::new());
    assert!(md.contains("claim[^1]"), "{md}");
    assert!(md.contains("[^1]: the evidence"), "{md}");
}

#[test]
fn typst_lists_and_table_shape() {
    let doc = Document {
        blocks: vec![
            Block::List(List {
                marker: MarkerKind::Bullet,
                start: 1,
                items: vec![
                    ListItem { blocks: vec![para(vec![text("one")])], marker_label: None },
                    ListItem {
                        blocks: vec![
                            para(vec![text("two")]),
                            Block::List(List {
                                marker: MarkerKind::Decimal,
                                start: 1,
                                items: vec![ListItem {
                                    blocks: vec![para(vec![text("inner")])],
                                    marker_label: None,
                                }],
                            }),
                        ],
                        marker_label: None,
                    },
                ],
            }),
            Block::Table(Table {
                grid: vec![vec![
                    CellSlot::Origin(Cell::from_inlines(vec![text("a")])),
                    CellSlot::Origin(Cell {
                        blocks: vec![para(vec![text("spans two")])],
                        col_span: 2,
                        row_span: 1,
                    }),
                ]],
                header_rows: 1,
                ..Default::default()
            }),
        ],
        ..Default::default()
    };
    let out = typst_gen::render(&doc, &HashMap::new(), false);
    let s = out.source;
    assert!(s.contains("- one\n- two\n  + inner"), "list shape:\n{s}");
    assert!(s.contains("table.header([a], table.cell(colspan: 2, rowspan: 1)[spans two])"), "{s}");
}

#[test]
fn typst_verbatim_math_flag() {
    let doc = Document { blocks: vec![Block::Math("x^2".into())], ..Default::default() };
    let translated = typst_gen::render(&doc, &HashMap::new(), false).source;
    assert!(translated.contains("$ x^2 $"), "{translated}");
    let verbatim = typst_gen::render(&doc, &HashMap::new(), true).source;
    assert!(verbatim.contains("[x^2]"), "kept verbatim:\n{verbatim}");
}

#[test]
fn latex_translation_cases() {
    use typst_gen::latex_to_typst as t;
    assert_eq!(t(r"\frac{1}{3}").unwrap(), "(1)/(3)");
    assert_eq!(t(r"\sqrt{x+1}").unwrap(), "sqrt(x+1)");
    assert_eq!(t(r"e^{i\pi}").unwrap(), "e^(i pi)");
    assert_eq!(t(r"\int_0^1 x^2 \, dx").unwrap(), "integral_0^1 x^2   d x");
    assert_eq!(t(r"a\le b").unwrap(), "a<= b"); // operator may glue; identifiers may not
    assert_eq!(t(r"\left(x\right)").unwrap(), "(x)");
    assert_eq!(t(r"\unknownmacro").unwrap(), "upright(\"unknownmacro\")");
    assert_eq!(t(r"\mathrm{kg}").unwrap(), "upright(\"kg\")");
    assert!(t(r"\frac{1}{3").is_none(), "unbalanced input refuses translation");
    assert_eq!(t("mc").unwrap(), "m c");
    // letter-digit glue would form unknown identifiers (k6, 6k) in typst
    assert_eq!(t("k6").unwrap(), "k 6");
    assert_eq!(t("6k").unwrap(), "6 k");
    assert_eq!(t("x_2 + y1").unwrap(), "x_2 + y 1");
}

#[test]
fn media_naming_scheme_is_deterministic() {
    // Same content -> same subfolder; different content -> different folder.
    let h1 = naming::hash8(b"doc-bytes");
    let h2 = naming::hash8(b"other");
    assert_eq!(naming::media_subdir("Report 2026", &h1), format!("Report_2026_{h1}"));
    assert_ne!(naming::media_subdir("Report 2026", &h1), naming::media_subdir("Report 2026", &h2));
    assert_eq!(naming::media_file_name(1, "image/png"), "img-001.png");
    assert_eq!(naming::media_file_name(23, "image/x-emf"), "img-023.emf");
}
