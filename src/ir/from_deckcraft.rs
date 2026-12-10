//! deckcraft's model to the IR.
//!
//! deckcraft reads a legacy `.ppt` and an OOXML deck into one model, and
//! resolves every shape's position and text style through its layout, its
//! master and the theme. A slide becomes its shapes in natural reading
//! order, each with its frame; speaker notes stay apart; the text a master
//! or a layout carries is written once, after the slides. What the slide
//! looks like is a picture of it, which the caller renders and hands over
//! ([`from_deckcraft`]'s `picture`).

use deckcraft_model::chart::{Chart as DcChart, ChartType};
use deckcraft_model::resolve::{self, Ctx};
use deckcraft_model::style::{ColorBase, ColorRef, Dash, Fill, Line};
use deckcraft_model::table::Table as DcTable;
use deckcraft_model::text::{Action, Align as DcAlign, Anchor as DcAnchor, Bullet, Paragraph, RunKind, RunProps, Spacing, Strike, TextBody};
use deckcraft_model::{Comment as DcComment, Diagram, MediaId, PhType, Placeholder, Presentation, Shape, ShapeKind, Slide, Xfrm};

use super::{
    Align, Backdrop, BackdropKind, Baseline, Block, BlockKind, Border, Bundle, CellValue, CellProps, CharProps, Chart, Colour, Comment, Converted, DeckSection, Figure,
    ElemId, Frame, Ids, Inline, Ir, Kind, LinkTarget, List, ListItem, Losses, Marker, Media, MediaTable, ParaProps, Paragraph as IrParagraph, ShapeLook, Size,
    Slide as IrSlide, SlideDoc, Source, Table, TableCell, TableRow, VAlign,
};

/// A shape's box on the slide, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Natural reading order: top to bottom, then left to right. Shapes go in
/// rows, read from the top: a shape joins the row being read when its top
/// lies within half of the shorter height of the top of the shape before
/// it, and never further down than `reach` (a twentieth of the slide's
/// height); a row reads by its left edge. Two text boxes side by side read
/// left, then right, although the right one sits a few points higher; a title
/// above both comes first; a box a step lower starts a new row. Each shape is
/// measured against the one before it, not against the row's first: a short
/// box at the top right must not split the taller boxes under it in two rows.
/// The reach keeps a tall shape — a ring behind a label — from pulling what
/// is far below it into its row.
pub fn reading_order<T>(items: Vec<(Place, T)>, reach: f32) -> Vec<T> {
    fn top_then_left<T>(a: &(Place, T), b: &(Place, T)) -> std::cmp::Ordering {
        (a.0.y, a.0.x).partial_cmp(&(b.0.y, b.0.x)).unwrap_or(std::cmp::Ordering::Equal)
    }
    fn left_then_top<T>(a: &(Place, T), b: &(Place, T)) -> std::cmp::Ordering {
        (a.0.x, a.0.y).partial_cmp(&(b.0.x, b.0.y)).unwrap_or(std::cmp::Ordering::Equal)
    }
    let mut items = items;
    items.sort_by(top_then_left);
    let mut rows: Vec<Vec<(Place, T)>> = Vec::new();
    for item in items {
        let step_down = rows.last().and_then(|row| row.last()).is_none_or(|(before, _)| {
            let step = item.0.y - before.y;
            step * 2.0 >= before.h.min(item.0.h) || step >= reach
        });
        match rows.last_mut().filter(|_| !step_down) {
            Some(row) => row.push(item),
            None => rows.push(vec![item]),
        }
    }
    let mut out = Vec::new();
    for mut row in rows {
        row.sort_by(left_then_top);
        out.extend(row.into_iter().map(|(_, item)| item));
    }
    out
}

/// How a child's coordinates map into the slide's:
/// `slide = offset + scale × child`.
#[derive(Debug, Clone, Copy)]
struct Map {
    scale: (f32, f32),
    offset: (f32, f32),
}

impl Map {
    const SLIDE: Map = Map { scale: (1.0, 1.0), offset: (0.0, 0.0) };

    fn place(self, at: &Xfrm) -> Place {
        Place {
            x: self.offset.0 + self.scale.0 * at.x as f32,
            y: self.offset.1 + self.scale.1 * at.y as f32,
            w: (self.scale.0 * at.w as f32).abs(),
            h: (self.scale.1 * at.h as f32).abs(),
        }
    }

    /// The map for the children of a group: `group` is the group's frame in
    /// this space, `child` the coordinate space its children are written in.
    fn into(self, group: &Xfrm, child: &Xfrm) -> Map {
        let ratio = |outer: f64, inner: f64| if inner.abs() > f64::EPSILON { outer / inner } else { 1.0 };
        let (sx, sy) = (ratio(group.w, child.w), ratio(group.h, child.h));
        Map {
            scale: (self.scale.0 * sx as f32, self.scale.1 * sy as f32),
            offset: (
                self.offset.0 + self.scale.0 * (group.x - sx * child.x) as f32,
                self.offset.1 + self.scale.1 * (group.y - sy * child.y) as f32,
            ),
        }
    }
}

/// What a slide is while its shapes are read.
struct Scope<'a> {
    /// The inheritance of the slide: its layout, its master, the theme.
    /// `None` in a deck without a master.
    ctx: Option<&'a Ctx<'a>>,
    /// The slide's index.
    index: usize,
    /// The slide's number as the deck shows it.
    number: u32,
}

/// Reads a deckcraft presentation into the IR. `picture` renders a slide, by
/// index, and returns its bytes as PNG (`None`: no picture). `unreadable`
/// are the slides the reader could not read and `notices` what it repaired
/// or does not read. `embedded` is the data of the charts and sheets a
/// legacy deck embeds, by the shape that shows the picture of each: it
/// follows that picture as a chart of its own.
pub fn from_deckcraft(
    pres: &Presentation,
    unreadable: &[String],
    notices: &[String],
    picture: &dyn Fn(usize) -> Option<Vec<u8>>,
    embedded: &std::collections::HashMap<deckcraft_model::ShapeId, Chart>,
    source: Source,
) -> Converted {
    let mut deck = Deck { pres, ids: Ids::default(), losses: Losses::default(), media: MediaTable::default(), embedded };
    let mut slides = Vec::with_capacity(pres.slides.len());
    let mut ids = Vec::with_capacity(pres.slides.len());
    let size = Size { width: finite(pres.slide_size.width), height: finite(pres.slide_size.height) };
    // How far down a row reaches: a twentieth of the slide's height (none is known: any distance).
    let reach = if size.height > 0.0 { size.height / 20.0 } else { f32::INFINITY };
    let (mut animations, mut transitions) = (0usize, 0usize);
    for (index, slide) in pres.slides.iter().enumerate() {
        animations += slide.animations.len();
        transitions += usize::from(slide.transition.is_some());
        let ctx = Ctx::for_slide(pres, slide);
        let scope = Scope { ctx: ctx.as_ref(), index, number: pres.slide_number(index) };
        let (placed, title) = shapes(&mut deck, &scope, &slide.shapes, Map::SLIDE, true, reach);
        // What shows on the slide reads first; what is parked outside it follows.
        let (shown, parked): (Vec<_>, Vec<_>) = placed.into_iter().partition(|(place, _)| !super::outside(place.x, place.y, place.w, place.h, &size));
        let picture = picture(index).map(|bytes| deck.media.register(&format!("slide-{:03}.png", index + 1), "image/png", bytes));
        let mut comments = Vec::with_capacity(slide.comments.len());
        for comment in &slide.comments {
            comments.push(comment_of(&mut deck, comment));
        }
        let id = deck.ids.next("s");
        ids.push((slide.id, id.clone()));
        slides.push(IrSlide {
            id,
            number: scope.number,
            name: slide.name.clone(),
            hidden: slide.hidden,
            layout: pres.layout(slide.layout).map(|(_, layout)| layout.name.clone()),
            background: background(ctx.as_ref(), slide),
            picture,
            title,
            blocks: reading_order(shown, reach).into_iter().chain(reading_order(parked, reach)).collect(),
            notes: notes(&mut deck, &slide.notes),
            comments,
        });
    }
    deck.losses.add("animation", animations as u32);
    deck.losses.add("slide transition", transitions as u32);
    if !unreadable.is_empty() {
        deck.losses.note("unreadable slide", unreadable.join("; "));
    }
    if !notices.is_empty() {
        deck.losses.note("the reader's notice", notices.join("; "));
    }
    let backdrops = backdrops(&mut deck);
    let sections = pres
        .sections
        .iter()
        .map(|section| DeckSection {
            name: section.name.clone(),
            slides: section.slides.iter().filter_map(|slide| ids.iter().find(|(of, _)| of == slide).map(|(_, id)| id.clone())).collect(),
        })
        .collect();
    let resources = std::mem::take(&mut deck.media.resources);
    Converted {
        bundle: Bundle {
            ir: Ir {
                kind: Kind::Slides(SlideDoc {
                    size,
                    slides,
                    backdrops,
                    sections,
                }),
                resources,
                styles: Default::default(),
                names: Vec::new(),
                losses: deck.losses.into_list(),
            },
            source,
        },
        media: deck.media.bytes,
    }
}

/// A size the file gives as missing or null: 0, not NaN.
fn finite(value: f64) -> f32 {
    if value.is_finite() { value as f32 } else { 0.0 }
}

struct Deck<'a> {
    pres: &'a Presentation,
    ids: Ids,
    losses: Losses,
    media: MediaTable,
    embedded: &'a std::collections::HashMap<deckcraft_model::ShapeId, Chart>,
}

/// What one shape became: its blocks, where it sits, and the first of its
/// paragraphs when it is a paragraph (the title's).
#[derive(Default)]
struct Built {
    blocks: Vec<Block>,
    place: Option<Place>,
    frame: Option<Frame>,
    look: Option<ShapeLook>,
    first_paragraph: Option<ElemId>,
}

/// The shapes of a slide or of a group, each as one block at its place, and
/// the block whose text is the slide's title (top-level shapes only).
fn shapes(deck: &mut Deck, scope: &Scope, list: &[Shape], map: Map, top: bool, reach: f32) -> (Vec<(Place, Block)>, Option<ElemId>) {
    let mut placed = Vec::new();
    let mut title = None;
    for shape in list {
        let built = shape_blocks(deck, scope, shape, map, reach);
        let Some(place) = built.place else { continue };
        if built.blocks.is_empty() {
            continue;
        }
        if top && title.is_none() && shape.ph_type().is_some_and(PhType::is_title) {
            title = built.first_paragraph.clone();
        }
        let block = match built.blocks.len() {
            // A picture or a chart takes the shape's frame.
            1 => built.blocks.into_iter().next().map(|mut block| {
                block.frame = block.frame.or(built.frame);
                block
            }).expect("one block"),
            _ => {
                let mut group = Block::new(deck.ids.next("b"), BlockKind::Group { children: built.blocks });
                group.frame = built.frame;
                group
            }
        };
        placed.push((place, block));
    }
    (placed, title)
}

fn shape_blocks(deck: &mut Deck, scope: &Scope, shape: &Shape, map: Map, reach: f32) -> Built {
    if shape.hidden {
        deck.losses.add("shape hidden on the slide (its text is in the file)", 1);
        return Built::default();
    }
    let ctx = scope.ctx;
    let at = xfrm(ctx, shape, deck.pres);
    let place = map.place(&at);
    let frame = Some(Frame { x: place.x, y: place.y, size: Size { width: place.w, height: place.h }, rotation_deg: at.rot as f32, floating: false });
    let look = look_of(ctx, shape);
    let alt = alt_of(shape);
    let mut built = Built { place: Some(place), frame, look: look.clone(), ..Default::default() };

    // The shape's own text, whatever else it holds.
    if let Some(body) = shape.text.as_ref().filter(|body| !body.is_empty()) {
        let blocks = text(deck, scope, shape, body, frame, look.clone(), Story::Slide);
        built.first_paragraph = blocks.first().filter(|b| matches!(b.kind, BlockKind::Paragraph(_))).map(|b| b.id.clone());
        built.blocks.extend(blocks);
    }
    match &shape.kind {
        ShapeKind::Picture { fill } => built.blocks.push(picture(deck, &fill.media, alt, Some(fill.crop))),
        ShapeKind::Table(table) => built.blocks.extend(table_block(deck, scope, frame, look.clone(), table)),
        ShapeKind::Chart(chart) => built.blocks.push(chart_block(deck, chart, frame, alt)),
        ShapeKind::Media(clip) => {
            if let Some(poster) = clip.poster {
                built.blocks.push(plain_picture(deck, &poster, alt));
            }
            built.blocks.push(media_clip(deck, &clip.media, clip.video, alt));
        }
        ShapeKind::Ink { strokes } => deck.losses.add("ink stroke (the picture shows it)", strokes.len() as u32),
        ShapeKind::Model3d { poster, .. } => {
            if let Some(poster) = poster {
                built.blocks.push(plain_picture(deck, poster, alt));
            }
            deck.losses.add("3-D model (its poster picture is carried)", 1);
        }
        ShapeKind::Opaque { preview, label, .. } => {
            if let Some(preview) = preview {
                built.blocks.push(plain_picture(deck, preview, label));
            }
            deck.losses.add(&format!("{label} (its preview picture is carried)"), 1);
        }
        ShapeKind::Connector { .. } => {}
        ShapeKind::Group { children, child } => {
            if let Some(diagram) = shape.diagram.as_ref().filter(|diagram| !diagram.nodes.is_empty()) {
                // A SmartArt drawing: its text outline is its reading.
                built.blocks.push(diagram_block(deck, diagram, frame));
            } else {
                let (placed, _) = shapes(deck, scope, children, map.into(&at, child), false, reach);
                let mut children = reading_order(placed, reach);
                if !children.is_empty() {
                    built.blocks.push(if children.len() == 1 { children.pop().expect("one block") } else { Block::new(deck.ids.next("b"), BlockKind::Group { children }) });
                }
            }
        }
        ShapeKind::Shape => {
            // A shape filled with a picture is a picture.
            let fill = ctx.map(|ctx| resolve::fill(ctx, shape).0).unwrap_or_else(|| shape.fill.clone());
            if let Some(Fill::Picture(fill)) = fill {
                built.blocks.push(picture(deck, &fill.media, alt, Some(fill.crop)));
            }
        }
    }
    // An embedded chart or sheet of a legacy deck: after the picture the
    // file draws for it (when it has one that can be shown), its numbers.
    if let Some(chart) = deck.embedded.get(&shape.id) {
        built.blocks.push(Block::new(
            deck.ids.next("b"),
            BlockKind::Figure(Figure { media: Media::Chart(Box::new(chart.clone())), resource: None, src: None, alt: alt.to_string(), crop: None, caption: Vec::new() }),
        ));
    }
    // A link on the whole shape (its click action): a picture becomes a
    // linked picture; anything else keeps what it holds, and the action is said.
    if let Some(action) = shape.click.as_ref().map(|link| &link.action).or(shape.hover.as_ref().map(|link| &link.action)) {
        let target = match action {
            Action::Url { url } => Some(LinkTarget::External(url.clone())),
            other => slide_anchor(deck, scope, other).map(LinkTarget::Anchor),
        };
        let linked = (built.blocks.len() == 1)
            .then(|| built.blocks.first())
            .flatten()
            .and_then(|block| match &block.kind {
                BlockKind::Figure(figure) if figure.media == Media::Image && (figure.resource.is_some() || figure.src.is_some()) => {
                    Some(Inline::Image { resource: figure.resource, src: figure.src.clone(), alt: figure.alt.clone() })
                }
                _ => None,
            });
        match (target, linked) {
            (Some(target), Some(image)) => {
                let mut block = Block::new(deck.ids.next("b"), BlockKind::Paragraph(IrParagraph { runs: vec![Inline::Link { target, runs: vec![image] }], props: ParaProps::default(), base: CharProps::default() }));
                block.frame = built.frame;
                block.look = built.look.clone();
                built.blocks = vec![block];
            }
            _ => deck.losses.add("link or action on a shape (what the shape holds is kept)", 1),
        }
    }
    built
}

/// Where a shape sits, in points: its own frame, else what it inherits from
/// its layout and master.
fn xfrm(ctx: Option<&Ctx<'_>>, shape: &Shape, pres: &Presentation) -> Xfrm {
    match ctx {
        Some(ctx) => resolve::xfrm(ctx, shape),
        None => shape.xfrm.unwrap_or_else(|| {
            let (w, h) = (finite(pres.slide_size.width), finite(pres.slide_size.height));
            Xfrm::new(f64::from(w * 0.1), f64::from(h * 0.1), f64::from(w * 0.8), f64::from(h * 0.2))
        }),
    }
}

fn alt_of(shape: &Shape) -> &str {
    if !shape.descr.trim().is_empty() { shape.descr.as_str() } else { shape.title.as_str() }
}

/// How a shape looks, when there is something to say: a geometry that is not
/// a plain rectangle, or a fill, or a line.
fn look_of(ctx: Option<&Ctx<'_>>, shape: &Shape) -> Option<ShapeLook> {
    let fill = ctx.map(|ctx| resolve::fill(ctx, shape).0).unwrap_or_else(|| shape.fill.clone());
    let line = ctx.map(|ctx| resolve::line(ctx, shape).0).or(shape.line.clone());
    let fill = fill.as_ref().and_then(|fill| fill_colour(ctx, fill));
    let line = line.as_ref().and_then(|line| border_of(ctx, line));
    let geometry = shape.geom.preset_name().unwrap_or("custom").to_string();
    (geometry != "rect" || fill.is_some() || line.is_some()).then_some(ShapeLook { geometry, fill, line })
}

fn fill_colour(ctx: Option<&Ctx<'_>>, fill: &Fill) -> Option<Colour> {
    match fill {
        Fill::Solid { color } => colour_ref(ctx, color),
        Fill::Gradient(gradient) => gradient.stops.first().and_then(|stop| colour_ref(ctx, &stop.color)),
        _ => None,
    }
}

fn border_of(ctx: Option<&Ctx<'_>>, line: &Line) -> Option<Border> {
    if matches!(line.fill, None | Some(Fill::None)) {
        return None;
    }
    let style = match &line.dash {
        Some(Dash::Preset { name }) => name.clone(),
        Some(Dash::Custom { .. }) => "custom".to_string(),
        None => "solid".to_string(),
    };
    let colour = line.fill.as_ref().and_then(|fill| fill_colour(ctx, fill));
    Some(Border { style, width: line.width.filter(|w| w.is_finite() && *w > 0.0).unwrap_or(0.75) as f32, colour })
}

fn background(ctx: Option<&Ctx<'_>>, slide: &Slide) -> Option<Colour> {
    ctx.and_then(|ctx| fill_colour(Some(ctx), &resolve::background(ctx, Some(slide)).0))
}

/// A colour as the theme and the colour map resolve it; `None` when it is
/// invisible, or a reference no theme resolves.
fn colour_ref(ctx: Option<&Ctx<'_>>, color: &ColorRef) -> Option<Colour> {
    let rgba = match ctx {
        Some(ctx) => ctx.color(color, None),
        None => match &color.base {
            ColorBase::Rgb { rgb } => *rgb,
            _ => return None,
        },
    };
    (rgba.a > 0).then(|| Colour::rgb(rgba.r, rgba.g, rgba.b))
}

// ── text ────────────────────────────────────────────────────────────────────

/// A paragraph of a text body as a list item: its outline level, its
/// marker, its block.
struct Item {
    level: u8,
    marker: MarkerOf,
    item: ListItem,
}

#[derive(Clone, Copy)]
struct MarkerOf {
    ordered: bool,
    marker: Option<Marker>,
    start: u64,
}

/// Where a text body sits. On a slide, a field shows the slide's number and
/// the value the file saved; on a master or a layout, a paragraph made only
/// of fields is the editor's sample (a date), not text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Story {
    Slide,
    Notes,
    Backdrop,
}

/// The text body of a shape as blocks: paragraphs, and a run of bulleted
/// paragraphs as a list nested by outline level. A paragraph at a deeper
/// outline level is an item of the list even where the slide shows no bullet
/// glyph of its own (a text box indents by level alone): the outline is
/// worth more than the glyph. `stand_in` is the shape whose style the
/// paragraphs take (a table cell's or the notes' stand-in).
fn text(deck: &mut Deck, scope: &Scope, stand_in: &Shape, body: &TextBody, frame: Option<Frame>, look: Option<ShapeLook>, story: Story) -> Vec<Block> {
    let (on_slide, backdrop) = (story == Story::Slide, story == Story::Backdrop);
    let ctx = scope.ctx;
    let mut out: Vec<Block> = Vec::new();
    let mut items: Vec<Item> = Vec::new();
    // The number the next counted paragraph at each level shows.
    let mut counted = [0u64; 9];
    let mut last_level: Option<usize> = None;
    for para in &body.paragraphs {
        if para.runs.is_empty() || is_prompt(para, backdrop) {
            continue;
        }
        let props = para_props(ctx, stand_in, para);
        let runs = inlines(deck, scope, stand_in, para, on_slide);
        let bullet = props.bullet.as_ref().filter(|bullet| !matches!(bullet, Bullet::None));
        let level = (para.level as usize).min(8);
        let mut block = Block::new(
            deck.ids.next("b"),
            BlockKind::Paragraph(IrParagraph { runs, props: paragraph_props(&props), base: char_props(ctx, &level_run(ctx, stand_in, para.level), false) }),
        );
        block.frame = frame;
        block.look = look.clone();
        if bullet.is_none() && level == 0 {
            // A paragraph between the items of a list ends it; the count goes on.
            out.extend(finish_list(&mut items, &mut deck.ids, frame, &look));
            if !plain_of(&block).is_empty() {
                out.push(block);
            }
            continue;
        }
        let mut marker = match bullet {
            None => MarkerOf { ordered: false, marker: Some(Marker::Bullet), start: 1 },
            Some(bullet) => marker_of(deck, bullet),
        };
        if let Some(Bullet::AutoNum { start_at, .. }) = bullet {
            // A deeper level restarts; the same level counts on; the file may start it elsewhere.
            counted[level] = if last_level.is_some_and(|last| level > last) { 1 } else { counted[level].saturating_add(1) };
            if *start_at > 1 {
                counted[level] = u64::from(*start_at);
            }
            marker.start = counted[level];
        }
        last_level = Some(level);
        items.push(Item { level: level as u8, marker, item: ListItem { blocks: vec![block], marker_label: None } });
    }
    out.extend(finish_list(&mut items, &mut deck.ids, frame, &look));
    out
}

/// A paragraph that holds no text: only a field's prompt (`‹#›`), or on a
/// master or a layout only fields (the editor's sample date).
fn is_prompt(para: &Paragraph, backdrop: bool) -> bool {
    !para.runs.is_empty()
        && para.runs.iter().all(|run| match &run.kind {
            RunKind::Field { .. } => backdrop || run.text.trim().is_empty() || run.text.trim() == "‹#›",
            _ => run.text.trim().is_empty() && !matches!(run.kind, RunKind::Break),
        })
}

fn plain_of(block: &Block) -> String {
    super::plain_text(std::slice::from_ref(block))
}

fn marker_of(deck: &mut Deck, bullet: &Bullet) -> MarkerOf {
    match bullet {
        Bullet::Char { .. } => MarkerOf { ordered: false, marker: Some(Marker::Bullet), start: 1 },
        Bullet::Picture { .. } => {
            deck.losses.add("picture bullet shown as a plain bullet", 1);
            MarkerOf { ordered: false, marker: Some(Marker::Bullet), start: 1 }
        }
        Bullet::AutoNum { scheme, .. } => MarkerOf { ordered: true, marker: Some(marker_of_scheme(scheme)), start: 1 },
        Bullet::None => MarkerOf { ordered: false, marker: None, start: 1 },
    }
}

fn marker_of_scheme(scheme: &str) -> Marker {
    match scheme {
        "alphaLcPeriod" | "alphaLcParenR" | "alphaLcPlain" => Marker::LowerAlpha,
        "alphaUcPeriod" | "alphaUcParenR" | "alphaUcPlain" => Marker::UpperAlpha,
        "romanLcPeriod" | "romanLcParenR" | "romanLcPlain" => Marker::LowerRoman,
        "romanUcPeriod" | "romanUcParenR" | "romanUcPlain" => Marker::UpperRoman,
        scheme if scheme.ends_with("ChnPeriod") || scheme.ends_with("ChnPlain") => Marker::Ideograph,
        _ => Marker::Decimal,
    }
}

/// The paragraphs gathered as list items, as list blocks: one block per run
/// of items at the top level, nested by outline level.
fn finish_list(items: &mut Vec<Item>, ids: &mut Ids, frame: Option<Frame>, look: &Option<ShapeLook>) -> Vec<Block> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut items = std::mem::take(items);
    let mut out = Vec::new();
    let mut at = 0;
    while at < items.len() {
        let list = build_list(&mut items, &mut at, ids);
        let mut block = Block::new(ids.next("b"), BlockKind::List(list));
        block.frame = frame;
        block.look = look.clone();
        out.push(block);
    }
    out
}

/// The list that starts at `*at`: its items, each followed by the lists
/// nested in it. A level may jump by more than one (the file says so): the
/// nested list is the level its first item names.
fn build_list(items: &mut [Item], at: &mut usize, ids: &mut Ids) -> List {
    let first = items[*at].marker;
    let level = items[*at].level;
    let mut list = List { ordered: first.ordered, start: first.start, marker: first.marker, items: Vec::new() };
    while let Some(item) = items.get(*at).filter(|item| item.level >= level) {
        if item.level > level {
            let inner = build_list(items, at, ids);
            let nested = Block::new(ids.next("b"), BlockKind::List(inner));
            // Inside the item above it; an item of its own when there is none yet.
            match list.items.last_mut() {
                Some(last) => last.blocks.push(nested),
                None => list.items.push(ListItem { blocks: vec![nested], marker_label: None }),
            }
            continue;
        }
        let item = std::mem::replace(&mut items[*at].item, ListItem { blocks: Vec::new(), marker_label: None });
        *at += 1;
        list.items.push(item);
    }
    list
}

fn inlines(deck: &mut Deck, scope: &Scope, stand_in: &Shape, para: &Paragraph, on_slide: bool) -> Vec<Inline> {
    let ctx = scope.ctx;
    let mut out: Vec<Inline> = Vec::new();
    for run in &para.runs {
        let props = run_props(ctx, stand_in, para, &run.props);
        if props.shadow.is_some() || props.inner_shadow.is_some() || props.glow.is_some() || props.reflection.is_some() || props.outline.is_some() {
            deck.losses.add("text effect (shadow, glow, outline) not carried", 1);
        }
        let linked = props.link.is_some();
        let shown = char_props(ctx, &props, linked);
        let text_of = |text: String| (!text.is_empty()).then_some(Inline::Text { text, props: shown.clone() }).into_iter().collect();
        let mut pieces: Vec<Inline> = match &run.kind {
            RunKind::Text => split_tabs(&run.text, shown.clone()),
            RunKind::Break => vec![Inline::LineBreak],
            // A field shows the value the file saved; a slide number, the slide's own.
            RunKind::Field { field } => text_of(if field == "slidenum" && on_slide { scope.number.to_string() } else { run.text.clone() }),
            // An equation: the linear form of it that the file keeps beside its markup.
            RunKind::Math { .. } => {
                if !run.text.is_empty() {
                    deck.losses.add("equation shown as its linear text", 1);
                }
                text_of(run.text.clone())
            }
        };
        if pieces.is_empty() {
            continue;
        }
        // Two runs the file split, with the same look and no link between them, are one.
        if !linked
            && let (Some(Inline::Text { text: last, props: before }), Some(Inline::Text { text, .. })) = (out.last_mut(), pieces.first())
            && *before == shown
        {
            last.push_str(text);
            pieces.remove(0);
            if pieces.is_empty() {
                continue;
            }
        }
        match props.link.as_ref().map(|link| &link.action) {
            Some(Action::Url { url }) => out.push(Inline::Link { target: LinkTarget::External(url.clone()), runs: pieces }),
            Some(action) => match slide_anchor(deck, scope, action) {
                Some(anchor) => out.push(Inline::Link { target: LinkTarget::Anchor(anchor), runs: pieces }),
                None => {
                    deck.losses.add("link to a program, a media clip or a custom show (its text is kept)", 1);
                    out.append(&mut pieces);
                }
            },
            None => out.append(&mut pieces),
        }
    }
    out
}

fn split_tabs(text: &str, props: CharProps) -> Vec<Inline> {
    let mut out = Vec::new();
    for (i, part) in text.split('\t').enumerate() {
        if i > 0 {
            out.push(Inline::Tab);
        }
        if !part.is_empty() {
            out.push(Inline::Text { text: part.to_string(), props: props.clone() });
        }
    }
    out
}

/// Where a link to another slide leads: the slide's anchor.
fn slide_anchor(deck: &Deck, scope: &Scope, action: &Action) -> Option<String> {
    let last = deck.pres.slides.len();
    let target = match action {
        Action::Slide { slide } => deck.pres.slides.iter().position(|s| s.id == *slide).map(|at| at + 1),
        Action::NextSlide => Some(scope.index + 2),
        Action::PreviousSlide => Some(scope.index),
        Action::FirstSlide => Some(1),
        Action::LastSlide => Some(last),
        _ => None,
    }?;
    (1..=last).contains(&target).then(|| format!("slide-{target}"))
}

fn run_props(ctx: Option<&Ctx<'_>>, stand_in: &Shape, para: &Paragraph, props: &RunProps) -> RunProps {
    match ctx {
        Some(ctx) => resolve::run(ctx, stand_in, para, props),
        None => {
            let mut out = props.clone();
            out.inherit(&para.def_props);
            out
        }
    }
}

fn para_props(ctx: Option<&Ctx<'_>>, stand_in: &Shape, para: &Paragraph) -> deckcraft_model::text::ParaProps {
    match ctx {
        Some(ctx) => resolve::para(ctx, stand_in, para),
        None => para.props.clone(),
    }
}

fn level_run(ctx: Option<&Ctx<'_>>, stand_in: &Shape, level: u8) -> RunProps {
    match ctx {
        Some(ctx) => resolve::level_style(ctx, stand_in, level).run,
        None => RunProps::default(),
    }
}

fn char_props(ctx: Option<&Ctx<'_>>, props: &RunProps, linked: bool) -> CharProps {
    CharProps {
        bold: props.bold.unwrap_or(false),
        italic: props.italic.unwrap_or(false),
        strike: matches!(props.strike, Some(Strike::Single | Strike::Double)),
        // A link is underlined by being a link.
        underline: !linked && props.underline.as_deref().is_some_and(|u| u != "none"),
        code: false,
        hidden: false,
        colour: props.fill.as_ref().and_then(|fill| fill_colour(ctx, fill)),
        background: props.highlight.as_ref().and_then(|color| colour_ref(ctx, color)),
        size_pt: props.size.filter(|size| size.is_finite() && *size > 0.0).map(|size| size as f32),
        font: props.font.as_ref().map(|font| match ctx {
            Some(ctx) => resolve::font_family(ctx, props),
            None => font.clone(),
        }),
        baseline: match props.baseline {
            Some(baseline) if baseline > 0.15 => Baseline::Super,
            Some(baseline) if baseline < -0.15 => Baseline::Sub,
            _ => Baseline::Normal,
        },
    }
}

fn paragraph_props(props: &deckcraft_model::text::ParaProps) -> ParaProps {
    let points = |spacing: &Option<Spacing>| match spacing {
        Some(Spacing::Pts(points)) if points.is_finite() => Some(*points as f32),
        _ => None,
    };
    ParaProps {
        align: match props.align {
            Some(DcAlign::Center) => Align::Center,
            Some(DcAlign::Right) => Align::Right,
            Some(DcAlign::Justify | DcAlign::JustLow | DcAlign::Distributed | DcAlign::ThaiDistributed) => Align::Justify,
            _ => Align::Left,
        },
        indent_left: props.margin_left.filter(|value| value.is_finite()).map(|value| value as f32),
        indent_first: props.indent.filter(|value| value.is_finite()).map(|value| value as f32),
        space_before: points(&props.space_before),
        space_after: points(&props.space_after),
        line_spacing: match props.line_spacing {
            Some(Spacing::Pct(ratio)) if ratio.is_finite() => Some(ratio as f32),
            _ => None,
        },
        keep_with_next: false,
        numbering: None,
    }
}

// ── what else a shape holds ─────────────────────────────────────────────────

/// A picture shape. The bytes are written whole: a crop the shape applies is
/// said, not cut out.
fn picture(deck: &mut Deck, media: &MediaId, alt: &str, crop: Option<[f64; 4]>) -> Block {
    let (resource, src, name) = match deck.pres.media(*media) {
        Some(item) => match &item.link {
            Some(link) if item.data.is_empty() => (None, Some(link.clone()), item.name.clone()),
            _ => (Some(deck.media.register(&item.name, &item.content_type, item.data.to_vec())), None, item.name.clone()),
        },
        None => {
            deck.losses.add("picture that is not in the file", 1);
            (None, None, String::new())
        }
    };
    if crop.is_some_and(|crop| crop.iter().any(|part| part.abs() > 1.0e-6)) {
        deck.losses.add("cropped picture (written whole, its crop is in the JSON)", 1);
    }
    // No alt text in the file: the picture's own name.
    let alt = if alt.trim().is_empty() { name } else { alt.to_string() };
    let crop = crop.filter(|crop| crop.iter().any(|part| part.abs() > 1.0e-6)).map(|crop| crop.map(|part| part as f32));
    Block::new(deck.ids.next("b"), BlockKind::Figure(Figure { media: Media::Image, resource, src, alt, crop, caption: Vec::new() }))
}

/// A picture with no crop passed (a poster, a preview).
fn plain_picture(deck: &mut Deck, media: &MediaId, alt: &str) -> Block {
    picture(deck, media, alt, None)
}

fn media_clip(deck: &mut Deck, media: &MediaId, video: bool, alt: &str) -> Block {
    let (resource, src) = match deck.pres.media(*media) {
        Some(item) => (Some(deck.media.register(&item.name, &item.content_type, item.data.to_vec())), None),
        None => {
            deck.losses.add("media clip that is not in the file", 1);
            (None, None)
        }
    };
    let media = if video { Media::Video } else { Media::Audio };
    Block::new(deck.ids.next("b"), BlockKind::Figure(Figure { media, resource, src, alt: alt.to_string(), crop: None, caption: Vec::new() }))
}

fn chart_block(deck: &mut Deck, chart: &DcChart, frame: Option<Frame>, alt: &str) -> Block {
    let scatter = matches!(chart.kind, ChartType::Scatter | ChartType::Bubble);
    let series = chart
        .series
        .iter()
        .map(|series| {
            if scatter && series.x_values.iter().any(|value| value.is_some()) {
                deck.losses.add("x value of a scatter chart (its y values are carried)", series.x_values.iter().filter(|value| value.is_some()).count() as u32);
            }
            super::Series { name: series.name.clone(), points: series.values.iter().map(|value| value.map(CellValue::Number).unwrap_or(CellValue::Empty)).collect() }
        })
        .collect();
    let mut block = Block::new(
        deck.ids.next("b"),
        BlockKind::Figure(Figure {
            media: Media::Chart(Box::new(Chart { kind: format!("{:?}", chart.kind), title: chart.title.clone().filter(|title| !title.trim().is_empty()), categories: chart.categories.clone(), series })),
            resource: None,
            src: None,
            alt: alt.to_string(),
            crop: None,
            caption: Vec::new(),
        }),
    );
    block.frame = frame;
    block
}

fn table_block(deck: &mut Deck, scope: &Scope, frame: Option<Frame>, look: Option<ShapeLook>, table: &DcTable) -> Option<Block> {
    let ctx = scope.ctx;
    let mut rows = Vec::with_capacity(table.rows.len());
    for row in &table.rows {
        let mut cells = Vec::with_capacity(row.cells.len());
        for cell in &row.cells {
            // The slot a spanned cell covers is not a cell of its own.
            if cell.is_covered() {
                continue;
            }
            let stand_in = Shape::table_cell(TextBody { list_style: cell.text.list_style.clone(), ..Default::default() });
            cells.push(TableCell {
                blocks: text(deck, scope, &stand_in, &cell.text, None, None, Story::Slide),
                col_span: cell.grid_span.max(1),
                row_span: cell.row_span.max(1),
                props: CellProps {
                    fill: cell.fill.as_ref().and_then(|fill| fill_colour(ctx, fill)),
                    // Left, right, top, bottom in the file; clockwise from the top here.
                    borders: [2, 1, 3, 0].map(|side| cell.borders[side].as_ref().and_then(|line| border_of(ctx, line))).to_vec(),
                    valign: match cell.anchor {
                        Some(DcAnchor::Middle) => VAlign::Middle,
                        Some(DcAnchor::Bottom) => VAlign::Bottom,
                        _ => VAlign::Top,
                    },
                },
            });
        }
        rows.push(TableRow { cells, height: (row.height.is_finite() && row.height > 0.0).then_some(row.height as f32), grid_before: 0 });
    }
    if rows.is_empty() {
        return None;
    }
    let mut out = Table {
        rows,
        col_count: table.n_cols().max(1) as u32,
        // The table's own setting names its header row; without it, the header is found.
        header_rows: u32::from(table.first_row),
        widths: table.cols.iter().map(|width| Some(*width as f32)).collect(),
        caption: None,
    };
    if !table.first_row {
        out.header_rows = out.infer_header_rows();
    }
    let mut block = Block::new(deck.ids.next("b"), BlockKind::Table(out));
    block.frame = frame;
    block.look = look;
    Some(block)
}

/// A SmartArt drawing's text outline: a list by node level.
fn diagram_block(deck: &mut Deck, diagram: &Diagram, frame: Option<Frame>) -> Block {
    let mut items: Vec<Item> = Vec::new();
    for node in &diagram.nodes {
        let mut blocks = Vec::new();
        if !node.text.trim().is_empty() {
            blocks.push(super::text_paragraph(&mut deck.ids, node.text.trim()));
        }
        if !node.title.trim().is_empty() {
            blocks.push(super::text_paragraph(&mut deck.ids, &format!("({})", node.title.trim())));
        }
        if let Some(media) = node.picture {
            blocks.push(plain_picture(deck, &media, &node.text));
        }
        if blocks.is_empty() {
            continue;
        }
        items.push(Item { level: node.level, marker: MarkerOf { ordered: false, marker: Some(Marker::Bullet), start: 1 }, item: ListItem { blocks, marker_label: None } });
    }
    let mut list = List { ordered: false, start: 1, marker: Some(Marker::Bullet), items: Vec::new() };
    if !items.is_empty() {
        let mut at = 0;
        list = build_list(&mut items, &mut at, &mut deck.ids);
    }
    let mut block = Block::new(deck.ids.next("b"), BlockKind::List(list));
    block.frame = frame;
    block
}

// ── notes, comments, masters ────────────────────────────────────────────────

/// Speaker notes, read against the notes master's body style.
fn notes(deck: &mut Deck, body: &TextBody) -> Vec<Block> {
    if body.is_empty() {
        return Vec::new();
    }
    let pres = deck.pres;
    let ctx = pres.notes_master.as_ref().map(|master| Ctx::for_master(pres, master));
    let scope = Scope { ctx: ctx.as_ref(), index: 0, number: 0 };
    let stand_in = Shape {
        ph: Some(Placeholder { kind: PhType::Body, idx: 1, ..Default::default() }),
        text: Some(TextBody { list_style: body.list_style.clone(), ..Default::default() }),
        ..Default::default()
    };
    text(deck, &scope, &stand_in, body, None, None, Story::Notes)
}

fn comment_of(deck: &mut Deck, comment: &DcComment) -> Comment {
    let mut replies = Vec::with_capacity(comment.replies.len());
    for reply in &comment.replies {
        replies.push(comment_of(deck, reply));
    }
    Comment {
        id: deck.ids.next("c"),
        author: comment.author.clone(),
        date: (!comment.date.is_empty()).then(|| comment.date.clone()),
        blocks: comment.text.lines().map(|line| super::text_paragraph(&mut deck.ids, line)).collect(),
        replies,
    }
}

/// The masters and their layouts that carry text, and the deck's footer.
fn backdrops(deck: &mut Deck) -> Vec<Backdrop> {
    let pres = deck.pres;
    let mut out: Vec<Backdrop> = Vec::new();
    for master in &pres.masters {
        let ctx = Ctx::for_master(pres, master);
        let scope = Scope { ctx: Some(&ctx), index: 0, number: 0 };
        let master_id = deck.ids.next("m");
        let blocks = backdrop_blocks(deck, &scope, &master.shapes, Map::SLIDE);
        if !blocks.is_empty() {
            out.push(Backdrop { id: master_id.clone(), name: master.name.clone(), kind: BackdropKind::Master, of: None, blocks });
        }
        for layout in &master.layouts {
            let ctx = Ctx::for_layout(pres, master, layout);
            let scope = Scope { ctx: Some(&ctx), index: 0, number: 0 };
            let blocks = backdrop_blocks(deck, &scope, &layout.shapes, Map::SLIDE);
            if !blocks.is_empty() {
                out.push(Backdrop { id: deck.ids.next("m"), name: layout.name.clone(), kind: BackdropKind::Layout, of: Some(master_id.clone()), blocks });
            }
        }
    }
    let settings = &pres.header_footer;
    let mut blocks = Vec::new();
    if !settings.footer_text.trim().is_empty() {
        blocks.push(super::text_paragraph(&mut deck.ids, &format!("Footer: {}", settings.footer_text.trim())));
    }
    if !settings.date_text.trim().is_empty() {
        blocks.push(super::text_paragraph(&mut deck.ids, &format!("Date: {}", settings.date_text.trim())));
    }
    if !blocks.is_empty() {
        out.push(Backdrop { id: deck.ids.next("m"), name: "Header and footer".into(), kind: BackdropKind::Settings, of: None, blocks });
    }
    out
}

/// The text of a master's or a layout's shapes, each with its frame.
fn backdrop_blocks(deck: &mut Deck, scope: &Scope, list: &[Shape], map: Map) -> Vec<Block> {
    let mut out = Vec::new();
    for shape in list {
        if shape.hidden {
            continue;
        }
        let at = xfrm(scope.ctx, shape, deck.pres);
        let place = map.place(&at);
        let frame = Some(Frame { x: place.x, y: place.y, size: Size { width: place.w, height: place.h }, rotation_deg: at.rot as f32, floating: false });
        // The text of a master's or a layout's placeholder is the prompt the
        // editor shows ("Click to edit Master title style"); a show never
        // displays it. A footer's text is shown, so it stays.
        let prompt = shape.ph.as_ref().is_some_and(|ph| !ph.kind.is_footer_kind());
        if let Some(body) = shape.text.as_ref().filter(|body| !body.is_empty() && !prompt) {
            out.extend(text(deck, scope, shape, body, frame, None, Story::Backdrop));
        }
        if let ShapeKind::Group { children, child } = &shape.kind {
            out.extend(backdrop_blocks(deck, scope, children, map.into(&at, child)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(x: f32, y: f32, w: f32, h: f32) -> Place {
        Place { x, y, w, h }
    }

    /// The reach of a row on a 540-point slide.
    const REACH: f32 = 27.0;

    #[test]
    fn reading_order_goes_top_to_bottom_then_left_to_right() {
        // Two boxes side by side: the right one sits four points higher.
        let items = vec![
            (place(520.0, 96.0, 380.0, 300.0), "right"),
            (place(50.0, 100.0, 450.0, 300.0), "left"),
            (place(0.0, 20.0, 960.0, 60.0), "title"),
            (place(0.0, 510.0, 960.0, 24.0), "footer"),
        ];
        assert_eq!(reading_order(items, REACH), ["title", "left", "right", "footer"]);
    }

    #[test]
    fn a_tall_shape_beside_a_column_does_not_merge_the_rows_of_the_column() {
        // A tall sidebar beside a column: the column reads top to bottom, after the sidebar.
        let items = vec![
            (place(520.0, 100.0, 380.0, 400.0), "body"),
            (place(520.0, 20.0, 380.0, 60.0), "title"),
            (place(0.0, 0.0, 480.0, 540.0), "sidebar"),
        ];
        assert_eq!(reading_order(items, REACH), ["sidebar", "title", "body"]);
        // Boxes that only touch, edge to edge, are rows of their own.
        let items = vec![(place(0.0, 0.0, 100.0, 50.0), "top"), (place(0.0, 50.0, 100.0, 50.0), "under")];
        assert_eq!(reading_order(items, REACH), ["top", "under"]);
    }

    #[test]
    fn a_short_box_at_the_top_does_not_split_the_taller_boxes_under_it() {
        // Three boxes of a row, a few points apart at the top, under a shorter one.
        let items = vec![
            (place(837.0, 32.0, 109.0, 26.0), "note"),
            (place(85.0, 33.0, 103.0, 69.0), "bullets"),
            (place(434.0, 45.0, 153.0, 51.0), "middle"),
            (place(243.0, 47.0, 181.0, 51.0), "left"),
            (place(785.0, 101.0, 36.0, 34.0), "lower"),
        ];
        assert_eq!(reading_order(items, REACH), ["bullets", "left", "middle", "note", "lower"]);
    }

    #[test]
    fn a_tall_shape_does_not_pull_what_is_far_below_it_into_its_row() {
        // Boxes along the top and a tall list at the far left, read as one row;
        // lower down, a ring with a label inside it. The ring's top is within
        // half of its own height of the list's top, but it is another line.
        let items = || {
            vec![
                (place(837.0, 32.0, 109.0, 26.0), "note"),
                (place(85.0, 33.0, 103.0, 69.0), "bullets"),
                (place(243.0, 47.0, 181.0, 51.0), "left"),
                (place(434.0, 45.0, 153.0, 51.0), "middle"),
                (place(597.0, 47.0, 139.0, 51.0), "right"),
                (place(-23.0, 59.0, 88.0, 111.0), "tall list"),
                (place(758.0, 91.0, 98.0, 98.0), "ring"),
                (place(785.0, 101.0, 36.0, 34.0), "label"),
            ]
        };
        assert_eq!(reading_order(items(), REACH), ["tall list", "bullets", "left", "middle", "right", "note", "ring", "label"]);
        // Without a limit the ring joins the row of the tall list, and takes the label along.
        assert_eq!(reading_order(items(), f32::INFINITY), ["tall list", "bullets", "left", "middle", "right", "ring", "label", "note"]);
    }

    #[test]
    fn a_box_whole_outside_the_page_is_not_on_it() {
        let page = Size { width: 960.0, height: 540.0 };
        assert!(!super::super::outside(10.0, 10.0, 100.0, 50.0, &page));
        // Runs past the right edge: it shows in part.
        assert!(!super::super::outside(930.0, 10.0, 100.0, 50.0, &page));
        assert!(super::super::outside(-120.0, 10.0, 100.0, 50.0, &page));
        assert!(super::super::outside(10.0, 560.0, 100.0, 50.0, &page));
        assert!(super::super::outside(1000.0, 10.0, 100.0, 50.0, &page));
        // A page of no size known: nothing is outside it.
        assert!(!super::super::outside(1000.0, 10.0, 100.0, 50.0, &Size { width: 0.0, height: 0.0 }));
    }
}
