#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::io::Write;

use deckcraft_model::text::{Bullet, RunKind};

use super::*;

/// The namespaces of the small documents the tests write.
const NS: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\"";
const MANIFEST_NS: &str = "xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\"";

fn fixture() -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/odf/deck.odp")).unwrap()
}

fn texts(body: &TextBody) -> Vec<String> {
    body.paragraphs.iter().map(|p| p.runs.iter().map(|r| r.text.as_str()).collect()).collect()
}

/// A package of the given entries, its `mimetype` first and stored.
fn package(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("mimetype", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
    zip.write_all(PRESENTATION_MIME).unwrap();
    for (name, data) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A presentation of one page whose body is `body`, with `styles` in its automatic styles.
fn deck(body: &str, styles: &str) -> Vec<u8> {
    package(&[("content.xml", &format!("<office:document-content {NS}><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:presentation><draw:page draw:master-page-name=\"Default\">{body}</draw:page></office:presentation></office:body></office:document-content>"))])
}

#[test]
fn a_page_is_a_slide_with_its_shapes_text_picture_table_and_notes() {
    let (pres, notes) = import(&fixture()).unwrap();
    assert_eq!(notes, vec![NOTICE], "nothing of the fixture is left out: {notes:?}");
    // 28 × 15.75 cm, in points.
    assert!((pres.slide_size.width - 793.7).abs() < 0.1 && (pres.slide_size.height - 446.46).abs() < 0.1, "{:?}", pres.slide_size);
    assert_eq!(pres.slides.iter().map(|s| s.hidden).collect::<Vec<_>>(), vec![false, true, false]);
    let slide = &pres.slides[0];
    let names: Vec<&str> = slide.shapes.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["Title", "", "", "", "", ""], "the title, the text box, the shape, the picture, the table, the line");
    assert_eq!(pres.slides[2].shapes[0].name, "Group");
    assert!(matches!(pres.slides[2].shapes[0].kind, ShapeKind::Group { ref children, .. } if children.len() == 2));

    // The title: a placeholder; the master's 32 pt bold under the slide's 20 pt; the span red and bold.
    let title = &slide.shapes[0];
    assert_eq!(title.ph.as_ref().map(|p| p.kind), Some(PhType::Title));
    let body = title.text.as_ref().unwrap();
    assert_eq!(body.text(), "OpenDocument deck");
    assert_eq!(body.paragraphs[0].runs.len(), 2);
    assert_eq!((body.paragraphs[0].runs[0].props.size, body.paragraphs[0].runs[0].props.bold), (Some(20.0), Some(true)));
    assert!(format!("{:?}", body.paragraphs[0].runs[1].props.fill).contains("r: 255, g: 0, b: 0"));

    // The text box: a list of one level, a break inside a paragraph, an entity decoded; the text
    // at the top of the box; the box's fill and its line.
    let text = slide.shapes[1].text.as_ref().unwrap();
    assert_eq!(texts(text), vec!["First pointsecond line", "Nested", "A plain paragraph & an entity"]);
    assert_eq!(text.paragraphs[0].runs.len(), 3);
    assert_eq!(text.paragraphs[0].runs[1].kind, RunKind::Break);
    let bullets: Vec<Option<char>> = text.paragraphs.iter().map(|p| match &p.props.bullet {
        Some(Bullet::Char { char }) => Some(char.chars().next().unwrap()),
        _ => None,
    }).collect();
    assert_eq!(bullets, vec![Some('•'), Some('•'), None]);
    assert_eq!(text.body.anchor, Some(Anchor::Top));
    assert_eq!(slide.shapes[1].line.as_ref().and_then(|l| l.width), Some(0.05 * 72.0 / 2.54));

    // A shape with its preset and its text; a picture by its bytes.
    assert_eq!(slide.shapes[2].geom, Geom::Preset { name: "ellipse".into(), adj: vec![] });
    assert_eq!(texts(slide.shapes[2].text.as_ref().unwrap()), vec!["Shapes hold text"]);
    let ShapeKind::Picture { fill } = &slide.shapes[3].kind else { panic!("not a picture: {:?}", slide.shapes[3].kind) };
    assert!(pres.media.iter().any(|m| m.id == fill.media && m.data.starts_with(b"\x89PNG") && m.content_type == "image/png"), "{:?}", pres.media.len());

    // The table: its cells, the row a span covers, a cell's fill and border.
    let ShapeKind::Table(table) = &slide.shapes[4].kind else { panic!("not a table") };
    assert_eq!((table.rows.len(), table.cols.len()), (2, 2));
    assert_eq!(table.cell(0, 0).map(|c| c.text.text()), Some("Region".to_string()));
    assert_eq!(table.cell(1, 0).map(|c| (c.text.text(), c.grid_span)), Some(("One wide cell".to_string(), 2)));
    assert!(table.cell(1, 1).is_none_or(|c| c.is_covered()), "the cell the span covers");
    assert_eq!(table.cell(0, 0).unwrap().borders[0].as_ref().map(|l| l.width), Some(Some(0.5)));

    // Speaker notes; the page's thumbnail is not a note.
    assert!(slide.has_notes_slide && slide.notes.text() == "Speaker notes of the first slide.");
}

#[test]
fn it_is_told_by_its_bytes_and_a_damaged_or_encrypted_file_is_said_so() {
    assert!(sniff(&fixture()));
    assert!(!sniff(b"PK\x03\x04nope"));
    assert_eq!(import(b"not a zip").unwrap_err().to_string(), "not an OpenDocument presentation");
    let no_content = package(&[]);
    assert!(sniff(&no_content));
    assert_eq!(import(&no_content).unwrap_err().to_string(), "the presentation is damaged: no content.xml");
    let encrypted = package(&[
        ("content.xml", &format!("<office:document-content {NS}/>")),
        ("META-INF/manifest.xml", &format!("<manifest:file-entry {MANIFEST_NS}><manifest:encryption-data/></manifest:file-entry>")),
    ]);
    assert_eq!(import(&encrypted).unwrap_err().to_string(), "the presentation is password-protected");
    let damaged = package(&[("content.xml", &format!("<office:document-content {NS}><office:body>"))]);
    assert!(import(&damaged).unwrap_err().to_string().starts_with("the presentation is damaged: content.xml: "));
    let no_pages = package(&[("content.xml", &format!("<office:document-content {NS}><office:body><office:presentation/></office:body></office:document-content>"))]);
    assert_eq!(import(&no_pages).unwrap().0.slides.len(), 0);
}

/// What is left out is said in the note, each thing once.
#[test]
fn what_is_left_out_is_said() {
    let page = deck(
        r#"<draw:frame svg:width="4cm" svg:height="4cm"><draw:object xlink:href="./Object 1"/></draw:frame><draw:frame svg:width="2cm" svg:height="2cm"><draw:image xlink:href="Pictures/missing.png"/></draw:frame><draw:rect draw:style-name="gr1" svg:width="1cm" svg:height="1cm"/><draw:frame svg:width="3cm" svg:height="1cm"><draw:text-box><text:p><text:a xlink:href="https://example.org/">a link</text:a></text:p></draw:text-box></draw:frame>"#,
        r#"<style:style style:name="gr1" style:family="graphic"><style:graphic-properties draw:fill="gradient"/></style:style>"#,
    );
    let (pres, notes) = import(&page).unwrap();
    assert_eq!(pres.slides.len(), 1);
    assert_eq!(notes[0], NOTICE);
    assert_eq!(
        &notes[1..],
        &[
            "1 link(s) not carried",
            "1 embedded object(s) (chart, formula, OLE) and media left empty",
            "1 shape(s) with a gradient or picture fill, left unfilled",
            "1 picture(s) not held in the package or of a format not carried, left empty",
        ]
    );
}
