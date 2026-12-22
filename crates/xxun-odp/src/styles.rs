//! The styles of a presentation: `styles.xml` (the named styles, the
//! defaults, the page layouts, the master pages, the outline) and the
//! automatic styles of `content.xml`, resolved into one set of properties
//! for whatever a shape names.

use std::collections::HashMap;

use deckcraft_color::Rgba;
use deckcraft_model::style::{ColorRef, Dash, Fill, Line, LineCap, LineJoin};
use roxmltree::Node;

/// What the functions here take: a node, or a reference to one.
pub trait NodeRef<'a, 'd> {
    fn node(&self) -> Node<'a, 'd>;
}
impl<'a, 'd> NodeRef<'a, 'd> for Node<'a, 'd> {
    fn node(&self) -> Node<'a, 'd> {
        *self
    }
}
impl<'a, 'd> NodeRef<'a, 'd> for &Node<'a, 'd> {
    fn node(&self) -> Node<'a, 'd> {
        **self
    }
}

/// The first child of `root` that carries the tag.
fn child<'a, 'd>(root: Node<'a, 'd>, tag: &str) -> Option<Node<'a, 'd>> {
    root.children().find(|n| is(n, tag))
}


/// A set of properties, by their names as written (`fo:font-size`).
#[derive(Clone, Debug, Default)]
pub struct Props(HashMap<String, String>);

impl Props {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// What `other` has and this leaves out.
    pub fn add(&mut self, other: &Props) {
        for (k, v) in &other.0 {
            self.0.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }

    /// This over `under`: every property of this, the rest of `under`.
    pub fn over(mut self, under: &Props) -> Props {
        self.add(under);
        self
    }
}

/// The properties of a style: its own, then those of every property
/// element it holds (`style:graphic-properties`, `style:paragraph-properties`,
/// `style:text-properties`, `style:drawing-page-properties`, a list level's).
pub fn props_of<'a, 'd: 'a>(style: impl NodeRef<'a, 'd>) -> Props {
    let style = style.node();
    let mut p = attrs(style);
    // A property element's children (a list level's bullet, a text style's
    // tab stops) add theirs.
    for child in style.children().filter(|c| c.is_element()) {
        p.add(&attrs(child));
    }
    p
}

/// An element's attributes, as properties.
pub fn attrs<'a, 'd: 'a>(node: impl NodeRef<'a, 'd>) -> Props {
    let node = node.node();
    let mut p = Props::default();
    for a in node.attributes() {
        if let Some(ns) = a.namespace() {
            p.0.insert(format!("{}:{}", prefix(ns), a.name()), a.value().to_string());
        }
    }
    p
}

/// The prefix LibreOffice and OpenOffice write a namespace with.
fn prefix(uri: &str) -> &'static str {
    match uri {
        "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" => "draw",
        "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" => "svg",
        "urn:oasis:names:tc:opendocument:xmlns:text:1.0" => "text",
        "urn:oasis:names:tc:opendocument:xmlns:style:1.0" => "style",
        "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" => "fo",
        "urn:oasis:names:tc:opendocument:xmlns:table:1.0" => "table",
        "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" => "presentation",
        "http://www.w3.org/1999/xlink" => "xlink",
        "urn:oasis:names:tc:opendocument:xmlns:office:1.0" => "office",
        _ => "other",
    }
}

/// Does `node` carry the tag `prefix:name`?
pub fn is<'a, 'd: 'a>(node: impl NodeRef<'a, 'd>, tag: &str) -> bool {
    let node = node.node();
    let name = node.tag_name();
    tag == format!("{}:{}", prefix(name.namespace().unwrap_or("")), name.name())
}

/// The element's attribute `prefix:name`, if it carries it.
pub fn at<'a, 'd: 'a>(node: impl NodeRef<'a, 'd>, key: &str) -> Option<&'a str> {
    let node = node.node();
    let (p, n) = key.split_once(':')?;
    node.attributes().find(|a| a.name() == n && a.namespace().is_some_and(|ns| prefix(ns) == p)).map(|a| a.value())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Graphic,
    DrawingPage,
    Paragraph,
    Text,
    TableCell,
}

impl Family {
    fn of(value: &str) -> Option<Family> {
        match value {
            "graphic" => Some(Family::Graphic),
            "drawing-page" => Some(Family::DrawingPage),
            "paragraph" => Some(Family::Paragraph),
            "text" => Some(Family::Text),
            "table-cell" => Some(Family::TableCell),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Style {
    parent: Option<String>,
    props: Props,
}

/// One level of a list style.
#[derive(Clone, Debug)]
struct ListLevel {
    pub props: Props,
}

/// A master page: the page layout it draws on, and its background.
#[derive(Clone, Debug, Default)]
pub struct MasterPage {
    layout: Option<String>,
    background: Option<deckcraft_model::Background>,
    /// What the master's own frames of a class (`title`, `subtitle`,
    /// `outline1`…) say of their text: a slide's frame of that class takes
    /// it where the slide says nothing.
    text: HashMap<String, Props>,
}

/// What a shape's properties ask for its fill.
#[derive(Clone, Debug, PartialEq)]
pub enum FillAsk {
    None,
    Solid(ColorRef),
    Gradient,
    /// A picture fill, by the name of its `draw:fill-image`.
    Bitmap(String),
}

impl MasterPage {
    /// The page size of the master page's layout, in points.
    pub fn size(&self, layouts: &HashMap<String, (f64, f64)>) -> Option<(f64, f64)> {
        self.layout.as_deref().and_then(|l| layouts.get(l)).copied()
    }

    pub fn background(&self) -> Option<deckcraft_model::Background> {
        self.background.clone()
    }
}

pub struct Styles {
    defaults: HashMap<Family, Props>,
    /// The named styles of `styles.xml`, by name.
    named: HashMap<String, Style>,
    /// The automatic styles of `content.xml`, by name.
    automatic: HashMap<String, Style>,
    lists: HashMap<String, Vec<Option<ListLevel>>>,
    /// The text properties of each outline level, from 1.
    outline: Vec<Props>,
    fonts: HashMap<String, String>,
    layouts: HashMap<String, (f64, f64)>,
    masters: HashMap<String, MasterPage>,
    fill_images: HashMap<String, String>,
}

impl Styles {
    pub fn read(styles: Option<Node>, content: Node) -> Styles {
        let mut st = Styles {
            defaults: HashMap::new(),
            named: HashMap::new(),
            automatic: HashMap::new(),
            lists: HashMap::new(),
            outline: Vec::new(),
            fonts: HashMap::new(),
            layouts: HashMap::new(),
            masters: HashMap::new(),
            fill_images: HashMap::new(),
        };
        let mut root_styles: Vec<Node> = Vec::new();
        if let Some(root) = styles {
            for n in root.descendants().filter(|n| n.is_element()) {
                if is(n, "style:font-face") {
                    st.font_face(n);
                } else if is(n, "draw:fill-image") {
                    if let (Some(name), Some(href)) = (at(n, "draw:name"), at(n, "xlink:href")) {
                        st.fill_images.insert(name.to_string(), href.to_string());
                    }
                } else if is(n, "style:page-layout") {
                    st.page_layout(n);
                } else if is(n, "style:master-page") {
                    root_styles.push(n);
                } else if is(n, "style:default-style") {
                    if let Some(family) = at(n, "style:family").and_then(Family::of) {
                        st.defaults.entry(family).or_insert_with(|| props_of(n));
                    }
                } else if is(n, "text:outline-style") {
                    st.outline(n);
                } else if is(n, "style:style") || is(n, "text:list-style") {
                    st.collect(n, false);
                }
            }
        }
        for n in root_styles {
            if let Some(name) = at(n, "style:name") {
                st.masters.insert(name.to_string(), st.master_of(n));
            }
        }
        if let Some(auto) = child(content, "office:automatic-styles") {
            for n in auto.children().filter(|c| c.is_element()) {
                st.collect(n, true);
            }
        }
        if let Some(faces) = child(content, "office:font-face-decls") {
            for n in faces.children().filter(|c| is(c, "style:font-face")) {
                st.font_face(n);
            }
        }
        st
    }

    fn font_face(&mut self, n: Node) {
        if let (Some(name), Some(family)) = (at(n, "style:name"), at(n, "svg:font-family")) {
            let family = family.split(',').next().unwrap_or_default().trim().trim_matches(['\'', '"']).to_string();
            st_entry(&mut self.fonts, name, family);
        }
    }

    fn page_layout(&mut self, n: Node) {
        let props = props_of(n);
        let size = (props.get("fo:page-width").and_then(length), props.get("fo:page-height").and_then(length));
        if let (Some(name), Some(w), Some(h)) = (at(n, "style:name"), size.0, size.1)
            && w.is_finite()
            && h.is_finite()
            && (1.0..100_000.0).contains(&w)
            && (1.0..100_000.0).contains(&h)
        {
            self.layouts.insert(name.to_string(), (w, h));
        }
    }

    fn master_of(&self, n: Node) -> MasterPage {
        let mut props = Props::default();
        if let Some(s) = at(n, "draw:style-name").and_then(|name| self.named.get(name).or_else(|| self.automatic.get(name))) {
            props = s.props.clone();
        }
        props = props.over(&props_of(n));
        let mut text = HashMap::new();
        for frame in n.descendants().filter(|f| is(f, "draw:frame") && at(f, "presentation:class").is_some()) {
            let own = self.resolve(shape_style(frame), Family::Graphic);
            let ctx = self.resolve(at(frame, "draw:text-style-name"), Family::Text).over(&self.resolve(at(frame, "draw:text-style-name"), Family::Paragraph));
            text.insert(at(frame, "presentation:class").unwrap_or_default().to_string(), own.over(&ctx));
        }
        MasterPage { text, layout: at(n, "style:page-layout-name").map(str::to_string), background: match fill_ask(&props) {
            FillAsk::None => None,
            FillAsk::Solid(c) => Some(deckcraft_model::Background::Fill { fill: Fill::solid(c) }),
            _ => None,
        } }
    }

    fn outline(&mut self, n: Node) {
        for level in n.children().filter(|c| is(c, "text:outline-level-style")) {
            let l = at(level, "text:level").and_then(|v| v.parse::<usize>().ok()).unwrap_or(self.outline.len() + 1);
            if l == 0 || l > 10 {
                continue;
            }
            let mut props = props_of(level);
            if let Some(style) = at(level, "text:style-name").and_then(|s| self.named.get(s)) {
                props = props.over(&style.props);
            }
            while self.outline.len() < l {
                self.outline.push(Props::default());
            }
            self.outline[l - 1] = props;
        }
    }

    fn collect(&mut self, n: Node, automatic: bool) {
        let Some(name) = at(n, "style:name") else { return };
        if is(n, "text:list-style") {
            let mut levels: Vec<Option<ListLevel>> = Vec::new();
            for level in n.children().filter(|c| c.is_element()) {
                let l = at(level, "text:level").and_then(|v| v.parse::<usize>().ok()).unwrap_or(levels.len() + 1);
                if l == 0 || l > 10 {
                    continue;
                }
                while levels.len() < l {
                    levels.push(None);
                }
                levels[l - 1] = Some(ListLevel { props: props_of(level) });
            }
            self.lists.insert(name.to_string(), levels);
            return;
        }
        let style = Style { parent: at(n, "style:parent-style-name").map(str::to_string), props: props_of(n) };
        if automatic {
            self.automatic.insert(name.to_string(), style);
        } else {
            self.named.insert(name.to_string(), style);
        }
    }

    /// The properties of the style `name` names, over the default of its
    /// family: the automatic style, then the named styles above it.
    pub fn resolve(&self, name: Option<&str>, family: Family) -> Props {
        self.own(name).over(&self.defaults.get(&family).cloned().unwrap_or_default())
    }

    /// The properties of the style `name` names and of the styles above
    /// it, without the default of a family.
    pub fn own(&self, name: Option<&str>) -> Props {
        let mut out = Props::default();
        if let Some(name) = name {
            let mut layers: Vec<Props> = Vec::new();
            let mut next = self.automatic.get(name).or_else(|| self.named.get(name));
            for _ in 0..32 {
                let Some(style) = next else { break };
                layers.push(style.props.clone());
                next = style.parent.as_deref().and_then(|p| self.named.get(p).or_else(|| self.automatic.get(p)));
            }
            for layer in layers.into_iter().rev() {
                out = layer.over(&out);
            }
        }
        out
    }

    /// The properties of the outline level `level` (from 1), where the
    /// file has them.
    pub fn outline_level(&self, level: u8) -> Props {
        self.outline.get(level.saturating_sub(1) as usize).cloned().unwrap_or_default()
    }

    /// The properties of a list style's level (from 1); `None` where the
    /// style does not name it.
    pub fn list(&self, name: &str, level: u8) -> Option<&Props> {
        Some(&self.lists.get(name)?.get(level.saturating_sub(1) as usize)?.as_ref()?.props)
    }

    pub fn master_page(&self, name: &str) -> Option<&MasterPage> {
        self.masters.get(name)
    }

    /// What the master page `master` says of the text of a frame of `class`.
    pub fn master_text(&self, master: &str, class: &str) -> Props {
        // A frame of no class — a text box — takes nothing from the master.
        let Some(page) = self.masters.get(master).filter(|_| class.starts_with("outline") || class == "title" || class == "subtitle") else { return Props::default() };
        // A level of the outline (`outline3`) takes the master's own level, else its first.
        let first = class.starts_with("outline").then_some("outline1").or(Some("outline"));
        page.text.get(class).or_else(|| first.and_then(|f| page.text.get(f))).cloned().unwrap_or_default()
    }

    pub fn layouts(&self) -> &HashMap<String, (f64, f64)> {
        &self.layouts
    }

    /// The family a font name of the file names (`style:font-name`), else
    /// the name itself.
    pub fn font(&self, name: &str) -> String {
        self.fonts.get(name).cloned().unwrap_or_else(|| name.trim().trim_matches(['\'', '"']).split(',').next().unwrap_or_default().trim_matches(['\'', '"']).to_string())
    }

    /// The package path of a fill image, by its name.
    pub fn fill_image(&self, name: &str) -> Option<&str> {
        self.fill_images.get(name).map(String::as_str)
    }
}

/// The style a frame names: `draw:style-name`, or — a frame on a slide —
/// `presentation:style-name`.
fn shape_style<'a, 'd: 'a>(node: Node<'a, 'd>) -> Option<&'a str> {
    at(node, "draw:style-name").or_else(|| at(node, "presentation:style-name"))
}

fn st_entry(map: &mut HashMap<String, String>, name: &str, family: String) {
    map.entry(name.to_string()).or_insert(family);
}

pub fn fill_ask(props: &Props) -> FillAsk {
    let solid = || props.get("draw:fill-color").and_then(colour).map(ColorRef::rgb);
    match props.get("draw:fill").unwrap_or("solid") {
        "none" => FillAsk::None,
        "bitmap" => FillAsk::Bitmap(props.get("draw:fill-image-name").unwrap_or_default().to_string()),
        "gradient" => FillAsk::Gradient,
        _ => match solid() {
            Some(c) => FillAsk::Solid(c),
            None => FillAsk::None,
        },
    }
}

/// What a shape's properties ask for its line.
pub fn line_of(props: &Props) -> Line {
    let width = props.get("svg:stroke-width").and_then(length).filter(|w| w.is_finite() && *w >= 0.0).unwrap_or(0.75).min(500.0);
    let color = props.get("draw:stroke-color").or_else(|| props.get("svg:stroke-color")).and_then(colour).map(ColorRef::rgb);
    let mut line = match (props.get("draw:stroke").or_else(|| props.get("svg:stroke")), color) {
        (Some("none"), _) | (None, None) => Line::none(),
        (Some("dash"), Some(c)) => Line { fill: Some(Fill::solid(c)), width: Some(width), dash: Some(Dash::Preset { name: "dash".into() }), ..Default::default() },
        (_, Some(c)) => Line::solid(c, width),
        _ => Line::none(),
    };
    line.cap = props.get("svg:stroke-linecap").map(|v| match v {
        "round" => LineCap::Round,
        "square" => LineCap::Square,
        _ => LineCap::Flat,
    });
    line.join = props.get("svg:stroke-linejoin").map(|v| match v {
        "round" => LineJoin::Round,
        "bevel" => LineJoin::Bevel,
        _ => LineJoin::Miter,
    });
    line
}

/// A length as the file writes it, in points: `cm`, `mm`, `in`, `pt`, `pc`,
/// `px` (a pixel is a 96th of an inch) and a bare number, a pixel.
pub fn length(value: &str) -> Option<f64> {
    let v = value.trim();
    let end = v.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+')).unwrap_or(v.len());
    let (number, unit) = v.split_at(end);
    let n: f64 = number.parse().ok()?;
    let pt = match unit.trim() {
        "" | "px" => n * 0.75,
        "cm" => n * 72.0 / 2.54,
        "mm" => n * 72.0 / 25.4,
        "in" => n * 72.0,
        "pt" => n,
        "pc" => n * 12.0,
        _ => return None,
    };
    pt.is_finite().then_some(pt)
}

/// A percentage as the file writes it (`115%`).
pub fn percent(value: &str) -> Option<f64> {
    let n = value.trim().strip_suffix('%')?.trim().parse::<f64>().ok()?;
    (n.is_finite() && (0.0..=10.0).contains(&(n / 100.0))).then_some(n / 100.0)
}

/// A colour as the file writes it: `#rrggbb` or `#rrggbbaa`.
pub fn colour(value: &str) -> Option<Rgba> {
    let hex = value.trim().strip_prefix('#')?;
    let (rgb, a) = match hex.len() {
        6 => (&hex[..6], 255),
        8 => (&hex[..6], u8::from_str_radix(&hex[6..8], 16).ok()?),
        _ => return None,
    };
    if a == 0 {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&rgb[i..i + 2], 16).ok();
    Some(Rgba::rgba(part(0)?, part(2)?, part(4)?, a))
}
