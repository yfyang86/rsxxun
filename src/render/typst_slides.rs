//! Deck (`.ppt`/`.pptx`) IR → Typst source for slide-shaped PDF pages.
//!
//! Consumes office_oxide's format-agnostic `DocumentIR`, in which every
//! slide is one [`office_oxide::ir::Section`]: `title`, content `elements`,
//! `speaker_notes` (kept private, never rendered), `background_rgb`,
//! `hidden`, and a `page_setup` carrying the slide geometry in twips.
//!
//! Layout is content-level: title at the top, body elements in vertical
//! flow, tables and images sized from the source geometry. Speaker notes
//! are not audience-visible and are skipped; hidden slides are skipped.

use office_oxide::ir::{DocumentIR, Element, ImageFormat, InlineContent, TextSpan};

/// Images collected while rendering, for the virtual filesystem.
pub type ImageFiles = Vec<(String, Vec<u8>)>;

/// Per-document counters surfaced in the conversion report.
#[derive(Debug, Default, Clone)]
pub struct DeckStats {
    pub slides: usize,
    pub hidden_slides: usize,
    /// Picture elements seen.
    pub images: usize,
    /// Pictures actually embedded (extractable, typst-decodable format).
    pub images_embedded: usize,
    pub tables: usize,
    pub text_boxes: usize,
    pub skipped_notes_slides: usize,
}

/// Typst string escaping for markup text.
fn esc_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\\' | '#' | '$' | '%' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '@' | '~'
            | '"' | '\'' => {
                out.push('\\');
                out.push(c);
            }
            '/' => {
                // comment openers `//` and `/*`
                out.push_str("\\/");
            }
            _ => out.push(c),
        }
    }
    out
}

fn esc_attr(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Render a whole deck: one page per visible slide.
pub fn deck_to_typst(ir: &DocumentIR) -> (String, ImageFiles, DeckStats) {
    let mut st = DeckStats::default();
    let mut out = String::from(
        "#set text(size: 20pt)\n\
         #set list(indent: 18pt, tight: false)\n\
         #set enum(indent: 18pt, tight: false)\n\
         #set par(justify: false)\n\
         #show heading.where(level: 1): it => { set text(size: 30pt, fill: rgb(\"#1a3c6e\")); it }\n",
    );
    let mut images: ImageFiles = Vec::new();
    let mut first_slide = true;

    for (si, section) in ir.sections.iter().enumerate() {
        if section.hidden {
            st.hidden_slides += 1;
            continue;
        }
        st.slides += 1;
        // Page geometry: twips → mm (1 twip = 1/1440 in; 1 in = 25.4 mm),
        // and slide width in EMU (1 twip = 635 EMU) for picture sizing.
        let (w_mm, h_mm, w_emu) = match &section.page_setup {
            Some(ps) if ps.width_twips > 0 && ps.height_twips > 0 => (
                ps.width_twips as f64 / 1440.0 * 25.4,
                ps.height_twips as f64 / 1440.0 * 25.4,
                ps.width_twips as f64 * 635.0,
            ),
            _ => (338.67, 190.5, 12_192_000.0), // default 16:9 (13.33 in)
        };
        // A page set rule does not affect the page currently being built;
        // it takes effect from the next page onwards. So the rule goes
        // *before* the pagebreak for every slide after the first.
        let mut pg =
            format!("#set page(width: {w_mm:.1}mm, height: {h_mm:.1}mm, margin: (x: 9%, y: 7%)");
        if let Some(rgb) = section.background_rgb {
            pg.push_str(&format!(", fill: rgb(\"#{:02x}{:02x}{:02x}\")", rgb[0], rgb[1], rgb[2]));
        }
        pg.push_str(")\n");
        out.push_str(&pg);
        if first_slide {
            first_slide = false;
        } else {
            out.push_str("#pagebreak()\n");
        }

        if let Some(title) = &section.title {
            let t = esc_text(title);
            if !t.trim().is_empty() {
                out.push_str(&format!("= {t}\n\n"));
            }
        }
        for el in &section.elements {
            render_element(el, &mut out, &mut images, &mut st, si, w_emu, 0);
        }
    }
    (out, images, st)
}

fn render_element(
    el: &Element,
    out: &mut String,
    images: &mut ImageFiles,
    st: &mut DeckStats,
    slide: usize,
    slide_w_emu: f64,
    depth: usize,
) {
    match el {
        Element::Heading(h) => {
            let text = inline_plain(&h.content);
            let text = esc_text(&text);
            if text.trim().is_empty() {
                return;
            }
            let eqs = "=".repeat((h.level as usize).clamp(1, 5));
            let _ = depth;
            out.push_str(&format!("{eqs} {text}\n\n"));
        }
        Element::Paragraph(p) => {
            let text = inline_typst(&p.content);
            if text.trim().is_empty() {
                return;
            }
            out.push_str(&text);
            out.push_str("\n\n");
        }
        Element::List(l) => {
            render_list(l, out, images, st, slide, slide_w_emu, depth);
            out.push('\n');
        }
        Element::Table(t) => {
            st.tables += 1;
            out.push_str(&render_table(t, images, st, slide, slide_w_emu, depth));
            out.push('\n');
        }
        Element::Image(img) => {
            st.images += 1;
            let Some(bytes) = &img.data else {
                out.push_str("#text(size: 12pt, fill: rgb(\"#999\"))[image not extractable]\n\n");
                return;
            };
            // The legacy reader mislabels some payloads (Mac PICT chunks
            // arrive as "PNG", GIF bytes under a PNG name) and typst
            // aborts the whole compile on mismatched bytes. Trust magic
            // bytes over the claimed format: embed only what sniffs as a
            // typst-decodable raster, named by its real format; anything
            // else leaves a visible note instead of failing the deck.
            let Some(ext) = crate::imgsize::typst_format(bytes).map(|fmt| match fmt {
                "image/png" => "png",
                "image/jpeg" => "jpg",
                "image/gif" => "gif",
                "image/webp" => "webp",
                _ => "svg",
            }) else {
                let label = match &img.format {
                    Some(ImageFormat::Tiff) => "TIFF".to_string(),
                    Some(ImageFormat::Bmp) => "BMP".to_string(),
                    Some(ImageFormat::Emf) => "EMF".to_string(),
                    Some(ImageFormat::Wmf) => "WMF".to_string(),
                    Some(ImageFormat::Png) => "invalid PNG payload".to_string(),
                    Some(ImageFormat::Jpeg) => "invalid JPEG payload".to_string(),
                    Some(_) => "undecodable picture bytes".to_string(),
                    None => "picture omitted".to_string(),
                };
                out.push_str(&format!(
                    "#text(size: 12pt, fill: rgb(\"#999\"))[picture omitted ({label})]\n\n"
                ));
                return;
            };
            st.images_embedded += 1;
            let name = format!("img-s{slide}-{:02}.{ext}", images.len());
            // Width: the stored display width relative to the slide when
            // the reader kept one; otherwise natural size, but capped at
            // the text column for pictures wider than the slide (mirrors
            // the document renderer) — Mac-authored decks often store no
            // display geometry at all.
            let col_px = (slide_w_emu / 914_400.0 * 96.0 * 0.82).round() as u32;
            let w = match img.display_width_emu {
                Some(e) => {
                    Some(format!("{:.1}%", ((e as f64 / slide_w_emu) * 100.0).clamp(2.0, 92.0)))
                }
                None => crate::imgsize::probe(bytes)
                    .is_some_and(|(pw, _)| pw > col_px)
                    .then(|| "100%".to_string()),
            };
            match w {
                Some(pct) => out.push_str(&format!("#image(\"/{name}\", width: {pct})\n\n")),
                None => out.push_str(&format!("#image(\"/{name}\")\n\n")),
            }
            images.push((format!("/{name}"), bytes.clone()));
        }
        Element::TextBox(tb) => {
            st.text_boxes += 1;
            out.push_str(
                "#block(width: 100%, inset: 10pt, radius: 4pt, stroke: 0.5pt + luma(200))[\n",
            );
            for inner in &tb.content {
                render_element(inner, out, images, st, slide, slide_w_emu, depth + 1);
            }
            out.push_str("]\n\n");
        }
        Element::CodeBlock(c) => {
            let fence = "`".repeat(3);
            let lang = c.language.as_deref().unwrap_or("");
            let body = esc_text(&c.content);
            out.push_str(&format!("{fence}{lang}\n{body}\n{fence}\n"));
        }
        Element::ThematicBreak => {
            out.push_str("#line(length: 60%)\n\n");
        }
        Element::PageBreak => {
            out.push_str("#pagebreak()\n");
        }
        Element::ColumnBreak | Element::Shape(_) | Element::Footnote(_) | Element::Endnote(_) => {}
        // Element is #[non_exhaustive]; unknown variants carry nothing a
        // slide surface needs.
        _ => {}
    }
}

fn render_list(
    l: &office_oxide::ir::List,
    out: &mut String,
    images: &mut ImageFiles,
    st: &mut DeckStats,
    slide: usize,
    slide_w_emu: f64,
    depth: usize,
) {
    let indent = "  ".repeat(depth);
    for item in &l.items {
        out.push_str(&indent);
        out.push_str(if l.ordered { "+ " } else { "- " });
        for inner in &item.content {
            match inner {
                Element::Paragraph(p) => {
                    out.push_str(&inline_typst(&p.content));
                }
                other => render_element(other, out, images, st, slide, slide_w_emu, depth + 1),
            }
        }
        out.push('\n');
        if let Some(nested) = &item.nested {
            render_list(nested, out, images, st, slide, slide_w_emu, depth + 1);
        }
    }
}

fn inline_typst(inlines: &[InlineContent]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            InlineContent::Text(span) => out.push_str(&span_typst(span)),
            InlineContent::LineBreak => out.push_str("\\\n"),
            // Footnote/endnote marks and comment anchors have no place on
            // a slide surface; the enum is #[non_exhaustive], so keep a
            // catch-all arm for future variants.
            _ => {}
        }
    }
    out
}

fn span_typst(span: &TextSpan) -> String {
    let text = esc_text(&span.text);
    if text.is_empty() {
        return String::new();
    }
    let text = match span.font_size_half_pt {
        Some(h) => format!("#text(size: {}pt)[{text}]", h as f64 / 2.0),
        None => text,
    };
    let text = if let Some(c) = span.color {
        format!("#text(fill: rgb(\"#{:02x}{:02x}{:02x}\"))[{text}]", c[0], c[1], c[2])
    } else {
        text
    };
    let mut s = text;
    if span.underline.is_some() {
        s = format!("#underline[{s}]");
    }
    if span.strikethrough {
        s = format!("#strike[{s}]");
    }
    if span.italic {
        s = format!("#emph[{s}]");
    }
    if span.bold {
        s = format!("#strong[{s}]");
    }
    match &span.hyperlink {
        Some(url) => format!("#link(\"{}\")[{s}]", esc_attr(url)),
        None => s,
    }
}

fn inline_plain(inlines: &[InlineContent]) -> String {
    let mut s = String::new();
    for i in inlines {
        match i {
            InlineContent::Text(t) => s.push_str(&t.text),
            InlineContent::LineBreak => s.push(' '),
            _ => {}
        }
    }
    s
}

fn render_table(
    t: &office_oxide::ir::Table,
    images: &mut ImageFiles,
    st: &mut DeckStats,
    slide: usize,
    slide_w_emu: f64,
    depth: usize,
) -> String {
    let cols = t.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
    if cols == 0 {
        return String::new();
    }
    let mut out = format!("#table(columns: {cols}, inset: 6pt, stroke: 0.5pt + luma(180))[\n");
    for (ri, row) in t.rows.iter().enumerate() {
        out.push_str("  ");
        if row.is_header && ri == 0 {
            out.push_str("table.header(");
        }
        let mut cells = Vec::new();
        for cell in &row.cells {
            let mut body = String::new();
            for blk in &cell.content {
                render_element(blk, &mut body, images, st, slide, slide_w_emu, depth + 1);
            }
            if body.trim().is_empty() {
                body.push(' ');
            }
            cells.push(body.trim_end().to_string());
        }
        out.push_str(&cells.join(", "));
        if row.is_header && ri == 0 {
            out.push(')');
        }
        out.push_str(",\n");
    }
    out.push_str("]\n");
    out
}
