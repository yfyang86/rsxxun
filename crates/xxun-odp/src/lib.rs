//! OpenDocument presentation (`.odp`) import, content level, into the
//! DeckCraft model: every `draw:page` a slide of its page layout's size, its
//! frames text boxes, pictures (the bytes as the package holds them), shapes
//! with their fill and line, groups and tables; a slide's notes its speaker
//! notes.
//!
//! What a slide does not hold itself is not read: the shapes of its master
//! page (only its page size and its background), animations and transitions,
//! charts and other embedded objects, gradients, filters. [`import`] returns
//! what it left out, in words, for the note.
//!
//! Namespaces are matched by their prefix as LibreOffice and OpenOffice
//! write them (`draw`, `svg`, `text`, `style`, `fo`, `table`, `presentation`,
//! `xlink`, `office`), not by URI: a file whose prefixes differ is read
//! without its styles.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::io::Read;

use deckcraft_model::style::{Fill, PictureFill, PictureMode};
use deckcraft_model::text::{Anchor, TextBody};
use deckcraft_model::{CustomPath, Geom, PhType, Placeholder, Presentation, Shape, ShapeId, ShapeKind, Slide, Size, Xfrm};
use roxmltree::Node;

mod styles;
mod table;
mod text;

use styles::{Props, at, is, length};

#[derive(Debug, thiserror::Error)]
pub enum OdpError {
    #[error("not an OpenDocument presentation")]
    NotOdp,
    #[error("the presentation is password-protected")]
    Encrypted,
    #[error("the presentation is damaged: {0}")]
    Damaged(String),
}

const PRESENTATION_MIME: &[u8] = b"application/vnd.oasis.opendocument.presentation";
/// LibreOffice's page for a new presentation: 28 × 15.75 cm, in points.
const DEFAULT_PAGE: (f64, f64) = (793.7, 445.0);

/// Bounds: a file that says more is read up to them.
const MAX_PAGES: usize = 5_000;
const MAX_SHAPES: usize = 50_000;
const MAX_TEXT: usize = 32 * 1024 * 1024;

/// Does this look like an OpenDocument presentation (a zip package whose
/// `mimetype` is the presentation's)?
pub fn sniff(bytes: &[u8]) -> bool {
    let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else { return false };
    let Ok(mut entry) = zip.by_name("mimetype") else { return false };
    let mut said = Vec::new();
    entry.read_to_end(&mut said).is_ok() && said == PRESENTATION_MIME
}

/// Read an `.odp`. Returns the presentation and what was left out, in words.
pub fn import(bytes: &[u8]) -> Result<(Presentation, Vec<String>), OdpError> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| OdpError::NotOdp)?;
    let content = read_part(&mut zip, "content.xml")?.ok_or_else(|| OdpError::Damaged("no content.xml".into()))?;
    if read_part(&mut zip, "META-INF/manifest.xml")?.is_some_and(|m| m.as_bytes().windows(b"encryption-data".len()).any(|w| w == b"encryption-data")) {
        return Err(OdpError::Encrypted);
    }
    let styles_xml = read_part(&mut zip, "styles.xml")?;
    let mut pictures = HashMap::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|e| OdpError::Damaged(e.to_string()))?;
        let name = String::from_utf8_lossy(file.name_raw()).into_owned();
        // `Pictures/` holds a slide's pictures; `ObjectReplacements/` the picture
        // LibreOffice keeps of an embedded object, for readers without the object.
        if !file.is_dir() && (name.contains("Pictures/") || name.contains("ObjectReplacements/")) && file.size() <= 256 << 20 {
            let mut data = Vec::new();
            if file.read_to_end(&mut data).is_ok() {
                pictures.insert(name, data);
            }
        }
    }
    let content = parse(&content, "content.xml")?;
    let styles_doc = match &styles_xml {
        Some(xml) => Some(parse(xml, "styles.xml")?),
        None => None,
    };
    let (mut pres, left) = Reader::read(styles_doc.as_ref().map(roxmltree::Document::root_element), content.root_element(), pictures)?;
    pres.fix_next_id();
    let mut notes = vec![NOTICE.to_string()];
    notes.extend(left.say());
    Ok((pres, notes))
}

/// A part of the package as a tree; a damaged one is said so.
fn parse<'a>(xml: &'a str, part: &str) -> Result<roxmltree::Document<'a>, OdpError> {
    // The parser takes a level of its stack for each element inside another:
    // a part nested past any document's depth is refused before it is parsed.
    if nesting(xml) > MAX_NESTING {
        return Err(OdpError::Damaged(format!("{part}: elements nested deeper than {MAX_NESTING}")));
    }
    roxmltree::Document::parse_with_options(xml, roxmltree::ParsingOptions { nodes_limit: 4_000_000, ..Default::default() })
        .map_err(|e| OdpError::Damaged(format!("{part}: {e}")))
}

/// How deep the elements of a part may lie in one another. LibreOffice's
/// own files stay under thirty.
const MAX_NESTING: usize = 256;

/// The deepest an element of `xml` lies inside others, by its tags alone.
fn nesting(xml: &str) -> usize {
    let b = xml.as_bytes();
    let skip_to = |from: usize, end: &[u8]| b[from..].windows(end.len()).position(|w| w == end).map_or(b.len(), |at| from + at + end.len());
    let (mut i, mut depth, mut deepest) = (0usize, 0usize, 0usize);
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
        } else if b[i..].starts_with(b"<!--") {
            i = skip_to(i, b"-->");
        } else if b[i..].starts_with(b"<![CDATA[") {
            i = skip_to(i, b"]]>");
        } else if b[i..].starts_with(b"<?") {
            i = skip_to(i, b"?>");
        } else if b[i..].starts_with(b"<!") {
            i = skip_to(i, b">");
        } else if b[i..].starts_with(b"</") {
            depth = depth.saturating_sub(1);
            i = skip_to(i, b">");
        } else {
            // A start tag, to its `>` outside a quoted value.
            let mut quote = 0u8;
            let mut j = i + 1;
            while j < b.len() && (quote != 0 || b[j] != b'>') {
                if quote == 0 && (b[j] == b'"' || b[j] == b'\'') {
                    quote = b[j];
                } else if b[j] == quote {
                    quote = 0;
                }
                j += 1;
            }
            if j > 0 && b.get(j - 1) != Some(&b'/') {
                depth += 1;
                deepest = deepest.max(depth);
            }
            i = j + 1;
        }
    }
    deepest
}

/// Said in the note of every OpenDocument presentation.
const NOTICE: &str = "Imported from an OpenDocument presentation at the content level: master pages, animations and transitions are not carried.";

fn read_part(zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>, name: &str) -> Result<Option<String>, OdpError> {
    let Ok(mut entry) = zip.by_name(name) else { return Ok(None) };
    if entry.size() > 512 << 20 {
        return Err(OdpError::Damaged(format!("{name} is {} bytes", entry.size())));
    }
    let mut data = Vec::new();
    entry.read_to_end(&mut data).map_err(|e| OdpError::Damaged(format!("{name}: {e}")))?;
    Ok(Some(String::from_utf8_lossy(&data).into_owned()))
}

/// The file, at the level of its slides.
struct Reader {
    st: styles::Styles,
    pictures: HashMap<String, Vec<u8>>,
    pres: Presentation,
    layout: deckcraft_model::LayoutId,
    pages: usize,
    /// The master page of the page being read.
    master: String,
    shapes: usize,
    text_bytes: usize,
    left: Left,
}

/// What was not read.
#[derive(Default)]
struct Left {
    objects: usize,
    links: usize,
    gradients: usize,
    pictures_unread: usize,
    shapes_cut: usize,
    pages_cut: usize,
}

impl Left {
    fn say(self) -> Vec<String> {
        let mut v = Vec::new();
        let mut n = |count: usize, what: &str| {
            if count > 0 {
                v.push(format!("{count} {what}"));
            }
        };
        n(self.links, "link(s) not carried");
        n(self.objects, "embedded object(s) (chart, formula, OLE) and media left empty");
        n(self.gradients, "shape(s) with a gradient or picture fill, left unfilled");
        n(self.pictures_unread, "picture(s) not held in the package or of a format not carried, left empty");
        n(self.shapes_cut, "shape(s) past the reader's limit, not read");
        n(self.pages_cut, "page(s) past the reader's limit, not read");
        v
    }
}

impl Reader {
    fn read(styles_root: Option<Node<'_, '_>>, content: Node<'_, '_>, pictures: HashMap<String, Vec<u8>>) -> Result<(Presentation, Left), OdpError> {
        let st = styles::Styles::read(styles_root, content);
        let mut pres = Presentation::default();
        // The default presentation is a new one, with a title slide of its own: the file's pages are the deck.
        pres.slides.clear();
        let layout = deckcraft_model::defaults::layout_of_kind(&pres, deckcraft_model::LayoutType::Blank).unwrap_or_default();
        let mut r = Reader { st, pictures, pres, layout, pages: 0, master: String::new(), shapes: 0, text_bytes: 0, left: Left::default() };
        let body = content
            .descendants()
            .find(|n| is(n, "office:presentation"))
            .ok_or_else(|| OdpError::Damaged("no office:presentation in content.xml".into()))?;
        for page in body.children().filter(|n| is(n, "draw:page")) {
            r.page(page);
        }
        let left = std::mem::take(&mut r.left);
        Ok((r.pres, left))
    }

    fn alloc(&mut self) -> Option<ShapeId> {
        self.pres.alloc_id().map(ShapeId)
    }

    fn page(&mut self, page: Node<'_, '_>) {
        if self.pages >= MAX_PAGES {
            self.left.pages_cut += 1;
            return;
        }
        let Some(id) = self.pres.alloc_id() else { return };
        self.pages += 1;
        let master = at(page, "draw:master-page-name").and_then(|n| self.st.master_page(n));
        if self.pages == 1 {
            let (w, h) = master.and_then(|m| m.size(self.st.layouts())).or_else(|| self.st.layouts().values().next().copied()).unwrap_or(DEFAULT_PAGE);
            self.pres.slide_size = Size::new(w, h);
        }
        self.master = at(page, "draw:master-page-name").unwrap_or_default().to_string();
        let mut slide = Slide { id: deckcraft_model::SlideId(id), layout: self.layout, name: at(page, "draw:name").unwrap_or_default().to_string(), ..Default::default() };
        slide.background = master.and_then(styles::MasterPage::background);
        // A page is hidden by its drawing-page style, not by an attribute of its own.
        slide.hidden = self.st.resolve(at(page, "draw:style-name").or_else(|| at(page, "presentation:style-name")), styles::Family::DrawingPage).get("presentation:visibility") == Some("hidden");
        let mut notes = TextBody::default();
        let mut shapes = Vec::new();
        for child in page.children() {
            if is(child, "presentation:notes") {
                for frame in child.children().filter(|n| is(n, "draw:frame") && at(n, "presentation:class") != Some("page")) {
                    let run = text::run_props(&self.st.resolve(at(frame, "draw:text-style-name"), styles::Family::Text), &self.st);
                    notes.paragraphs.extend(self.paragraphs(frame, &text::TextCtx::new(run)).paragraphs);
                }
                continue;
            }
            self.shape(child, &mut shapes, 0);
        }
        slide.notes = notes;
        slide.has_notes_slide = !slide.notes.is_empty();
        slide.shapes = shapes;
        self.pres.slides.push(std::sync::Arc::new(slide));
    }

    /// The shape `node` draws, into `out`.
    fn shape(&mut self, node: Node<'_, '_>, out: &mut Vec<Shape>, depth: usize) {
        if depth > 16 || self.shapes >= MAX_SHAPES {
            if self.shapes >= MAX_SHAPES {
                self.left.shapes_cut += 1;
            }
            return;
        }
        if is(node, "draw:g") {
            let mut children = Vec::new();
            for child in node.children().filter(|n| n.is_element()) {
                self.shape(child, &mut children, depth + 1);
            }
            let Some(xfrm) = group_xfrm(&children) else { return };
            let Some(id) = self.alloc() else { return };
            self.shapes += 1;
            out.push(Shape {
                id,
                name: at(node, "draw:name").unwrap_or_default().to_string(),
                xfrm: Some(xfrm),
                kind: ShapeKind::Group { children, child: Xfrm::new(xfrm.x, xfrm.y, xfrm.w.max(1.0), xfrm.h.max(1.0)) },
                ..Default::default()
            });
        } else if is(node, "draw:frame") {
            self.frame(node, out);
        } else if SHAPES.iter().any(|t| is(node, t)) {
            self.shape_one(node, out);
        }
    }

    /// A `draw:frame`: a text box, a picture, a table, or an object.
    fn frame(&mut self, node: Node<'_, '_>, out: &mut Vec<Shape>) {
        let xfrm = self.xfrm_of(node);
        let style = self.st.resolve(shape_style(node), styles::Family::Graphic);
        let mut s = Shape { name: at(node, "draw:name").unwrap_or_default().to_string(), xfrm: Some(xfrm), ..Default::default() };
        let table = node.children().find(|c| is(c, "table:table"));
        let object = node.children().find(|c| OBJECTS.iter().any(|t| is(c, t)));
        // A frame may hold one picture in several formats (a vector one, then
        // a PNG of it): the first the reader can carry.
        let images: Vec<&str> = node.children().filter(|c| is(c, "draw:image")).map(|image| at(image, "xlink:href").unwrap_or_default()).collect();
        if let Some(table) = table {
            // A table's frame holds the table; the picture beside it is
            // LibreOffice's preview of the table, for readers without one.
            s.kind = ShapeKind::Table(self.table(table, xfrm.w, xfrm.h));
        } else if object.is_some() || !images.is_empty() {
            // A picture; or an embedded object: the picture the file keeps
            // of it, where the reader can draw that, else an empty box.
            match images.iter().find_map(|href| self.picture(href)) {
                Some(media) => s.kind = ShapeKind::Picture { fill: PictureFill { media, ..Default::default() } },
                None if object.is_some() => self.left.objects += 1,
                None => self.left.pictures_unread += 1,
            }
        }
        let class = at(node, "presentation:class");
        s.ph = ph_of(class);
        self.text_and_paint(&style, node, &mut s);
        let Some(id) = self.alloc() else { return };
        s.id = id;
        self.shapes += 1;
        out.push(s);
    }

    /// A shape `node` draws itself: a custom shape, a rectangle, an ellipse,
    /// a line.
    fn shape_one(&mut self, node: Node<'_, '_>, out: &mut Vec<Shape>) {
        let style = self.st.resolve(shape_style(node), styles::Family::Graphic);
        let mut s = Shape { name: at(node, "draw:name").unwrap_or_default().to_string(), ..Default::default() };
        let line = is(node, "draw:line") || is(node, "draw:connector");
        if line {
            let (x1, y1, x2, y2) = (num_at(node, "svg:x1"), num_at(node, "svg:y1"), num_at(node, "svg:x2"), num_at(node, "svg:y2"));
            s.xfrm = Some(Xfrm::new(x1.min(x2), y1.min(y2), (x2 - x1).abs().max(0.1), (y2 - y1).abs().max(0.1)));
            s.kind = ShapeKind::Connector { start: None, end: None };
            s.geom = Geom::Custom { paths: vec![CustomPath { w: 1.0, h: 1.0, d: if (x2 - x1) * (y2 - y1) >= 0.0 { "M 0 0 L 1 1".into() } else { "M 1 0 L 0 1".into() }, fill: deckcraft_geom::preset::FillMode::None, stroke: true }] };
        } else {
            s.xfrm = Some(self.xfrm_of(node));
            s.geom = geom_of(node);
            s.kind = ShapeKind::Shape;
        }
        s.ph = ph_of(at(node, "presentation:class"));
        self.text_and_paint(&style, node, &mut s);
        let Some(id) = self.alloc() else { return };
        s.id = id;
        self.shapes += 1;
        out.push(s);
    }

    /// The text a frame or a shape holds, and what its style paints.
    fn text_and_paint(&mut self, style: &Props, node: Node<'_, '_>, s: &mut Shape) {
        // What a run says before its paragraph does: its frame's text style,
        // else what the master says of a frame of this class, else a shape's default.
        let own = self.st.resolve(at(node, "draw:text-style-name"), styles::Family::Text);
        let master = self.st.master_text(&self.master, at(node, "presentation:class").unwrap_or_default());
        let mut run = text::run_props(&own, &self.st);
        // The shape's own style and the styles above it, before the master's
        // frame of its class: a style's text properties are its text's.
        run.inherit(&text::run_props(&self.st.own(shape_style(node)), &self.st));
        run.inherit(&text::run_props(&master, &self.st));
        run.inherit(&text::run_props(&self.st.resolve(None, styles::Family::Graphic), &self.st));
        let body = self.paragraphs(node, &text::TextCtx::new(run));
        if !body.is_empty() {
            let align = text::body_align(style);
            let mut body = body;
            for p in &mut body.paragraphs {
                if p.props.align.is_none() {
                    p.props.align = align;
                }
            }
            let b = &mut body.body;
            *b = text::body_props(style);
            // The text of a shape in OpenDocument lies at its top, as
            // LibreOffice draws it, where the style says nothing.
            b.anchor = Some(b.anchor.unwrap_or(Anchor::Top));
            s.text = Some(body);
        }
        s.fill = self.fill(style);
        s.line = Some(styles::line_of(style));
    }

    /// The fill a shape's properties name; a gradient is left unfilled and counted.
    fn fill(&mut self, props: &Props) -> Option<Fill> {
        match styles::fill_ask(props) {
            styles::FillAsk::None => Some(Fill::None),
            styles::FillAsk::Solid(c) => Some(Fill::solid(c)),
            styles::FillAsk::Gradient => {
                self.left.gradients += 1;
                None
            }
            styles::FillAsk::Bitmap(name) => {
                let href = self.st.fill_image(&name).map(str::to_string);
                let media = href.as_deref().and_then(|href| self.picture(href));
                match media {
                    Some(media) => Some(Fill::Picture(PictureFill { media, mode: PictureMode::default(), ..Default::default() })),
                    None => {
                        self.left.gradients += 1;
                        None
                    }
                }
            }
        }
    }

    /// A picture of the package by its `xlink:href`: its media id.
    fn picture(&mut self, href: &str) -> Option<deckcraft_model::MediaId> {
        let path = href.split('#').next().unwrap_or_default().trim_start_matches("./").trim_start_matches("/");
        let data = self.pictures.get(path).or_else(|| self.pictures.get(&format!("Pictures/{path}"))).cloned()?;
        let (content_type, ext) = image_kind(&data)?;
        let media = self.pres.add_media(&format!("image.{ext}"), content_type, data)?;
        Some(media)
    }

    /// Where a shape lies: `svg:x`…, else `svg:x1`…, else its `draw:transform`.
    fn xfrm_of(&self, node: Node<'_, '_>) -> Xfrm {
        let mut x = Xfrm::new(num_at(node, "svg:x"), num_at(node, "svg:y"), num_at(node, "svg:width"), num_at(node, "svg:height"));
        if let Some((x0, y0, rot)) = at(node, "draw:transform").and_then(|t| transform(t, x.w, x.h)) {
            x.x = x0;
            x.y = y0;
            x.rot = rot;
        }
        x.w = x.w.max(0.0);
        x.h = x.h.max(0.0);
        x
    }
}

/// The tags of the shapes a page draws besides frames and groups.
const SHAPES: [&str; 10] = ["draw:custom-shape", "draw:rect", "draw:ellipse", "draw:line", "draw:connector", "draw:path", "draw:polygon", "draw:polyline", "draw:circle", "draw:measure"];
/// The children of a frame that hold something other than text, a picture or a table.
const OBJECTS: [&str; 5] = ["draw:object", "draw:object-ole", "draw:applet", "draw:plugin", "draw:floating-frame"];

/// The style a frame or a shape names: `draw:style-name`, or — a frame on a
/// slide — `presentation:style-name`.
fn shape_style<'a, 'd: 'a>(node: Node<'a, 'd>) -> Option<&'a str> {
    at(node, "draw:style-name").or_else(|| at(node, "presentation:style-name"))
}

/// A number of the file as points (`svg:x="3cm"`), else 0.
fn num_at(node: Node, key: &str) -> f64 {
    at(node, key).and_then(length).unwrap_or(0.0)
}

/// `draw:transform` as LibreOffice writes it for a turned shape — `rotate (r)`
/// then `translate (x y)`, the turn about the shape's corner — as where the
/// shape's corner lies with the turn about its centre, and the turn in degrees.
fn transform(t: &str, w: f64, h: f64) -> Option<(f64, f64, f64)> {
    let mut rot = 0.0;
    let mut x = 0.0;
    let mut y = 0.0;
    let mut said = false;
    for op in t.split(") ") {
        let (name, args) = op.trim().trim_end_matches(')').split_once('(')?;
        let nums: Vec<f64> = args.split_whitespace().map(|n| n.parse::<f64>().unwrap_or(0.0)).collect();
        match name.trim() {
            "rotate" if !nums.is_empty() => {
                let a = nums[0];
                rot = if a.abs() > 6.5 { a } else { a * 180.0 / std::f64::consts::PI };
                said = true;
            }
            "translate" => {
                x = args.split_whitespace().next().and_then(length).unwrap_or(0.0);
                y = args.split_whitespace().nth(1).and_then(length).unwrap_or(0.0);
                said = true;
            }
            _ => {}
        }
    }
    if !said {
        return None;
    }
    // The file's angle is counter-clockwise (LibreOffice writes a shape turned
    // 30 degrees clockwise as `rotate (-0.5236)`); the model's is clockwise.
    let (c, s) = (rot.to_radians().cos(), rot.to_radians().sin());
    let (cx, cy) = (x + c * w / 2.0 + s * h / 2.0, y - s * w / 2.0 + c * h / 2.0);
    Some((cx - w / 2.0, cy - h / 2.0, (-rot).rem_euclid(360.0)))
}

/// The box a group's children lie in.
fn group_xfrm(children: &[Shape]) -> Option<Xfrm> {
    let mut it = children.iter().filter_map(|s| s.xfrm.as_ref());
    let first = it.next()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x + first.w, first.y + first.h);
    for x in it {
        x0 = x0.min(x.x);
        y0 = y0.min(x.y);
        x1 = x1.max(x.x + x.w);
        y1 = y1.max(x.y + x.h);
    }
    Some(Xfrm::new(x0, y0, x1 - x0, y1 - y0))
}

/// The placeholder a `presentation:class` names.
fn ph_of(class: Option<&str>) -> Option<Placeholder> {
    // The body of an outline is `outline`, or `outline1`…`outline9` by level.
    let kind = match class? {
        "title" => PhType::Title,
        "subtitle" => PhType::SubTitle,
        "outline" => PhType::Body,
        other => other.strip_prefix("outline").filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map(|_| PhType::Body)?,
    };
    Some(Placeholder { kind, ..Default::default() })
}

/// A shape's geometry: the preset its `draw:enhanced-geometry` names, a
/// path's own, else a rectangle.
fn geom_of(node: Node<'_, '_>) -> Geom {
    if let Some(d) = at(node, "svg:d").filter(|_| is(node, "draw:path")) {
        let (w, h) = view_box(node);
        return Geom::Custom { paths: vec![CustomPath { w, h, d: d.to_string(), fill: deckcraft_geom::preset::FillMode::None, stroke: true }] };
    }
    if let Some(points) = at(node, "draw:points").filter(|_| is(node, "draw:polygon") || is(node, "draw:polyline")) {
        let (w, h) = view_box(node);
        let mut d = String::new();
        for p in points.split_whitespace().take(10_000) {
            d.push_str(if d.is_empty() { "M " } else { " L " });
            d.push_str(p.replace(',', " ").as_str());
        }
        if is(node, "draw:polygon") && !d.is_empty() {
            d.push_str(" Z");
        }
        return Geom::Custom { paths: vec![CustomPath { w, h, d, fill: deckcraft_geom::preset::FillMode::None, stroke: true }] };
    }
    let kind = node.children().find(|c| is(c, "draw:enhanced-geometry")).and_then(|g| at(g, "draw:type")).unwrap_or("");
    let (name, adj) = match (kind, is(node, "draw:ellipse") || is(node, "draw:circle"), is(node, "draw:rect")) {
        (_, true, _) => ("ellipse", vec![]),
        ("round-rectangle" | "", false, true) if at(node, "draw:corner-radius").and_then(length).is_some_and(|r| r > 0.0) => {
            let r = at(node, "draw:corner-radius").and_then(length).unwrap_or(0.0);
            let x = Xfrm::new(0.0, 0.0, num_at(node, "svg:width"), num_at(node, "svg:height"));
            ("roundRect", vec![(r / x.h.min(x.w).max(0.01) * 100_000.0).clamp(0.0, 50_000.0)])
        }
        ("", false, true) => ("rect", vec![]),
        ("", _, _) => ("rect", vec![]),
        (kind, _, _) => (PRESETS.iter().find(|(k, _)| *k == kind).map(|(_, v)| *v).unwrap_or("rect"), vec![]),
    };
    Geom::Preset { name: name.into(), adj }
}

/// `svg:viewBox` as a path's own width and height.
fn view_box(node: Node) -> (f64, f64) {
    let nums: Vec<f64> = at(node, "svg:viewBox").unwrap_or("").split_whitespace().filter_map(|n| n.parse().ok()).collect();
    (nums.get(2).copied().unwrap_or(1.0).max(1.0), nums.get(3).copied().unwrap_or(1.0).max(1.0))
}

/// The custom shapes LibreOffice names, as PowerPoint's presets.
const PRESETS: [(&str, &str); 8] = [
    ("rectangle", "rect"),
    ("ellipse", "ellipse"),
    ("round-rectangle", "roundRect"),
    ("triangle", "triangle"),
    ("diamond", "diamond"),
    ("right-arrow", "rightArrow"),
    ("left-arrow", "leftArrow"),
    ("down-arrow", "downArrow"),
];

/// A picture's MIME type and its extension, by its bytes.
fn image_kind(data: &[u8]) -> Option<(&'static str, &'static str)> {
    let head = data.get(..12)?;
    let kind = if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        ("image/png", "png")
    } else if head.starts_with(b"\xFF\xD8\xFF") {
        ("image/jpeg", "jpg")
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        ("image/gif", "gif")
    } else if head.starts_with(b"BM") {
        ("image/bmp", "bmp")
    } else if head.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        ("image/webp", "webp")
    } else if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") {
        ("image/tiff", "tif")
    } else if data.get(40..44) == Some(b" EMF") {
        ("image/x-emf", "emf")
    } else if head.starts_with(b"\xD7\xCD\xC6\x9A") || head.starts_with(b"\x9A\xCD\xC6\xD7") {
        ("image/x-wmf", "wmf")
    } else {
        return None;
    };
    Some(kind)
}

#[cfg(test)]
mod tests;
