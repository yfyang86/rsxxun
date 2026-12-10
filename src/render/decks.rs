//! Markdown from a deck in the common IR.
//!
//! One file per deck. A slide is a heading with its number and its title,
//! the slide as a picture, then its blocks in natural reading order; its
//! speaker notes follow under their own heading, and its comments. The text
//! of the masters and layouts closes the file, written once. The rules, with
//! their reasons, are in `design/common-ir.md`, section 5, "Slides in
//! Markdown".

use std::collections::HashMap;

use crate::ir::{plain_text, Block, Bundle, Comment, Kind, ResourceId};

use super::gfm::escape_text;
use super::markdown::{join, loss_comment, who, CommentPlacement, MarkdownOptions, Renderer};

/// Render a deck to Markdown. `links` maps each resource id to the URL the
/// Markdown references: a slide's picture, a picture of the deck.
pub fn to_markdown(bundle: &Bundle, links: &HashMap<ResourceId, String>, options: &MarkdownOptions) -> String {
    let Kind::Slides(doc) = &bundle.ir.kind else {
        return "<!-- xxun: not a deck -->\n".to_string();
    };
    let mut renderer = Renderer::new(&bundle.ir, links, options);
    let (inline, at_end) = match options.comments {
        CommentPlacement::Inline => (true, false),
        CommentPlacement::End => (false, true),
        CommentPlacement::Both => (true, true),
        CommentPlacement::Off => (false, false),
    };
    let mut parts = vec![loss_comment(&bundle.ir.losses), format!("# {}", escape_text(&bundle.source.name))];
    let mut late = Vec::new();
    for (index, slide) in doc.slides.iter().enumerate() {
        parts.push(format!("<a id=\"slide-{}\"></a>", index + 1));
        parts.push(heading(slide));
        if let Some(url) = slide.picture.and_then(|id| links.get(&id)) {
            parts.push(format!("![Slide {}]({url})", slide.number));
        }
        // The block the heading shows is not said twice. A shape parked whole
        // outside the slide is not on it: it is said apart, after the rest.
        let (on, off): (Vec<&Block>, Vec<&Block>) = slide
            .blocks
            .iter()
            .filter(|block| Some(&block.id) != slide.title.as_ref())
            .partition(|block| !block.frame.as_ref().is_some_and(|frame| frame_outside(frame, &doc.size)));
        parts.push(renderer.each_plain(on.into_iter()));
        if !off.is_empty() {
            parts.push(format!("### Off the slide\n\n{}", renderer.each_plain(off.into_iter())));
        }
        let notes = renderer.each_plain(slide.notes.iter());
        if !notes.trim().is_empty() {
            parts.push(format!("### Speaker notes\n\n{notes}"));
        }
        let comments = comment_list(&mut renderer, &slide.comments, 0);
        if inline && !comments.trim().is_empty() {
            parts.push(format!("### Comments\n\n{}", comments.trim_end()));
        }
        if at_end && !comments.trim().is_empty() {
            late.push(format!("#### Slide {}\n\n{}", slide.number, comments.trim_end()));
        }
    }
    if !late.is_empty() {
        parts.push(format!("## Comments\n\n{}", late.join("\n\n")));
    }
    let backdrops: Vec<_> = doc.backdrops.iter().filter(|backdrop| !backdrop.blocks.is_empty()).collect();
    if !backdrops.is_empty() {
        let mut section = String::from("## Masters and layouts");
        for backdrop in backdrops {
            // The deck's own settings are one thing; a master and a layout are named.
            let title = match backdrop.kind {
                crate::ir::BackdropKind::Settings => escape_text(&backdrop.name),
                _ => format!("{}: {}", kind(backdrop.kind), escape_text(&backdrop.name)),
            };
            section.push_str(&format!("\n\n### {title}\n\n"));
            section.push_str(&renderer.each_plain(backdrop.blocks.iter()));
        }
        parts.push(section);
    }
    join(parts)
}

/// `## Slide 3: Quarterly results`, ` (hidden)` for a slide the show skips.
fn heading(slide: &crate::ir::Slide) -> String {
    let mut out = format!("## Slide {}", slide.number);
    if let Some(text) = slide.title.as_ref().and_then(|id| slide.blocks.iter().find(|block| &block.id == id)).map(plain_text_of)
        && !text.trim().is_empty()
    {
        out.push_str(": ");
        out.push_str(text.trim());
    }
    if slide.hidden {
        out.push_str(" (hidden)");
    }
    out
}

fn plain_text_of(block: &Block) -> String {
    escape_text(&plain_text(std::slice::from_ref(block))).replace(['\n', '\r'], " ")
}

fn frame_outside(frame: &crate::ir::Frame, page: &crate::ir::Size) -> bool {
    crate::ir::outside(frame.x, frame.y, frame.size.width, frame.size.height, page)
}

fn kind(kind: crate::ir::BackdropKind) -> &'static str {
    match kind {
        crate::ir::BackdropKind::Master => "Master",
        crate::ir::BackdropKind::Layout => "Layout",
        crate::ir::BackdropKind::Settings => "Header and footer",
    }
}

/// Comments as a list, each answer under the comment it answers.
fn comment_list<'a>(renderer: &mut Renderer<'a>, comments: &'a [Comment], depth: usize) -> String {
    let mut lines = Vec::new();
    for comment in comments {
        let body = renderer.each_plain(comment.blocks.iter());
        if body.trim().is_empty() {
            continue;
        }
        let when = comment.date.as_deref().filter(|date| !date.is_empty()).map(|date| format!(" ({date})")).unwrap_or_default();
        lines.push(format!("{}- **{}**{when}: {}", "  ".repeat(depth), who(comment), body.replace('\n', " ")));
        lines.push(comment_list(renderer, &comment.replies, depth + 1));
    }
    lines.into_iter().filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::markdown::chart_table;
    use crate::ir::{Backdrop, BackdropKind, BlockKind, CellValue, Chart, CharProps, Figure, Inline, Loss, Media, ParaProps, Paragraph, ResourceId, Slide, SlideDoc, Source, Size};

    fn text(id: &str, value: &str) -> Block {
        Block::new(id.into(), BlockKind::Paragraph(Paragraph { runs: vec![Inline::Text { text: value.into(), props: CharProps::default() }], props: ParaProps::default(), base: CharProps::default() }))
    }

    fn slide(id: &str, number: u32, hidden: bool, title: Option<&str>, picture: Option<ResourceId>, blocks: Vec<Block>) -> Slide {
        Slide {
            id: id.into(),
            number,
            name: format!("Slide {number}"),
            hidden,
            layout: None,
            background: None,
            picture,
            title: title.map(str::to_string),
            blocks,
            notes: Vec::new(),
            comments: Vec::new(),
        }
    }

    fn bundle(doc: SlideDoc, losses: Vec<Loss>) -> Bundle {
        Bundle {
            source: Source { name: "deck.pptx".into(), format: "pptx".into(), engine: "deckcraft".into(), mode: "ir".into() },
            ir: crate::ir::Ir { kind: Kind::Slides(doc), resources: Vec::new(), styles: Default::default(), names: Vec::new(), losses },
        }
    }

    fn links(pairs: &[(ResourceId, &str)]) -> HashMap<ResourceId, String> {
        pairs.iter().map(|(id, url)| (*id, url.to_string())).collect()
    }

    #[test]
    fn a_slide_is_a_heading_its_picture_its_blocks_and_its_notes() {
        let mut first = slide("s1", 1, false, Some("b1"), Some(0), vec![text("b1", "Quarterly **results**"), text("b2", "Body text")]);
        first.notes = vec![text("b3", "Say hello.")];
        first.comments = vec![crate::ir::Comment {
            id: "c1".into(),
            author: "Ada".into(),
            date: Some("2026-11-25T10:00:00Z".into()),
            blocks: vec![text("b4", "check this")],
            replies: vec![crate::ir::Comment { id: "c2".into(), author: "Bob".into(), date: None, blocks: vec![text("b5", "done")], replies: Vec::new() }],
        }];
        let hidden = slide("s2", 5, true, None, None, vec![text("b6", "Backup")]);
        let backdrops = vec![
            Backdrop { id: "m1".into(), name: "Office Theme".into(), kind: BackdropKind::Master, of: None, blocks: vec![text("b7", "Footer text")] },
            Backdrop { id: "m2".into(), name: "Header and footer".into(), kind: BackdropKind::Settings, of: None, blocks: vec![text("b8", "Footer: Confidential")] },
        ];
        let bundle = bundle(SlideDoc { size: Size { width: 960.0, height: 540.0 }, slides: vec![first, hidden], backdrops, sections: Vec::new() }, vec![Loss { feature: "animation".into(), count: 2, detail: None }]);
        let links = links(&[(0, "media/deck_1a2b3c4d/slide-001.png")]);
        assert_eq!(
            to_markdown(&bundle, &links, &MarkdownOptions::default()),
            "<!-- xxun did not carry: animation (2) -->\n\n\
             # deck.pptx\n\n\
             <a id=\"slide-1\"></a>\n\n\
             ## Slide 1: Quarterly \\*\\*results\\*\\*\n\n\
             ![Slide 1](media/deck_1a2b3c4d/slide-001.png)\n\n\
             Body text\n\n\
             ### Speaker notes\n\n\
             Say hello.\n\n\
             ### Comments\n\n\
             - **Comment by Ada** (2026-11-25T10:00:00Z): check this\n\
             \x20 - **Comment by Bob**: done\n\n\
             <a id=\"slide-2\"></a>\n\n\
             ## Slide 5 (hidden)\n\n\
             Backup\n\n\
             ## Masters and layouts\n\n\
             ### Master: Office Theme\n\n\
             Footer text\n\n\
             ### Header and footer\n\n\
             Footer: Confidential\n"
        );
        // The same deck with its comments at the end, or with none.
        let at_end = to_markdown(&bundle, &links, &MarkdownOptions { comments: CommentPlacement::End });
        assert!(at_end.contains("## Comments\n\n#### Slide 1\n\n- **Comment by Ada** (2026-11-25T10:00:00Z): check this\n  - **Comment by Bob**: done\n\n## Masters and layouts"), "{at_end}");
        assert!(!at_end.contains("### Comments"), "{at_end}");
        let off = to_markdown(&bundle, &links, &MarkdownOptions { comments: CommentPlacement::Off });
        assert!(!off.contains("Ada") && !off.contains("Comments"), "{off}");
    }

    #[test]
    fn a_chart_is_its_data_and_a_clip_a_link() {
        let chart = crate::ir::Figure {
            media: Media::Chart(Box::new(Chart { kind: "StackedColumn".into(), title: Some("By quarter".into()), categories: vec!["Q1".into(), "Q2".into()], series: vec![crate::ir::Series { name: "Revenue".into(), points: vec![CellValue::Number(10.0), CellValue::Empty] }] })),
            resource: None,
            src: None,
            alt: String::new(),
            crop: None,
            caption: Vec::new(),
        };
        assert_eq!(
            chart_table(&crate::ir::Chart { kind: "Pie".into(), title: None, categories: Vec::new(), series: vec![] }, "untitled"),
            ""
        );
        let (clip, none) = (Figure { media: Media::Video, resource: Some(3), src: None, alt: "clip.mp4".into(), crop: None, caption: Vec::new() }, Figure { media: Media::Audio, resource: None, src: None, alt: "song.mp3".into(), crop: None, caption: Vec::new() });
        let slide = slide("s1", 1, false, None, None, vec![
            Block::new("b1".into(), BlockKind::Figure(chart)),
            Block::new("b2".into(), BlockKind::Figure(clip)),
            Block::new("b3".into(), BlockKind::Figure(none)),
        ]);
        let bundle = bundle(SlideDoc { size: Size { width: 960.0, height: 540.0 }, slides: vec![slide], backdrops: Vec::new(), sections: Vec::new() }, Vec::new());
        let links = links(&[(3, "media/deck_1a2b3c4d/img-004.mp4")]);
        assert_eq!(
            to_markdown(&bundle, &links, &MarkdownOptions::default()),
            "# deck.pptx\n\n\
             <a id=\"slide-1\"></a>\n\n\
             ## Slide 1\n\n\
             **Chart: By quarter** (StackedColumn)\n\n\
             |  | Revenue |\n|---|---|\n| Q1 | 10 |\n| Q2 |  |\n\n\
             [clip.mp4](media/deck_1a2b3c4d/img-004.mp4)\n\n\
             song.mp3\n"
        );
    }

    #[test]
    fn what_is_parked_outside_the_slide_is_said_apart() {
        let mut on = text("b1", "On the slide");
        on.frame = Some(crate::ir::Frame { x: 10.0, y: 10.0, size: Size { width: 100.0, height: 20.0 }, rotation_deg: 0.0, floating: false });
        // Runs past the edge: it shows in part.
        let mut edge = text("b2", "Cut by the edge");
        edge.frame = Some(crate::ir::Frame { x: 930.0, y: 10.0, size: Size { width: 100.0, height: 20.0 }, rotation_deg: 0.0, floating: false });
        let mut parked = text("b3", "Parked outside");
        parked.frame = Some(crate::ir::Frame { x: -120.0, y: 10.0, size: Size { width: 100.0, height: 20.0 }, rotation_deg: 0.0, floating: false });
        let slide = slide("s1", 1, false, None, None, vec![on, edge, parked]);
        let bundle = bundle(SlideDoc { size: Size { width: 960.0, height: 540.0 }, slides: vec![slide], backdrops: Vec::new(), sections: Vec::new() }, Vec::new());
        assert_eq!(
            to_markdown(&bundle, &HashMap::new(), &MarkdownOptions::default()),
            "# deck.pptx\n\n<a id=\"slide-1\"></a>\n\n## Slide 1\n\nOn the slide\n\nCut by the edge\n\n### Off the slide\n\nParked outside\n"
        );
    }
}
