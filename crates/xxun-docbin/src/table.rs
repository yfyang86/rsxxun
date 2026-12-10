//! Tables: the table sprms (sgc 5) carried by a row-end (TTP) mark's grpprl, and the
//! assembly of cell-ended paragraphs into [`Table`] blocks ([MS-DOC] §2.6.3, §2.4.3).

use std::sync::Arc;

use craft_wordmodel::Rgb;
use craft_wordmodel::para::Paragraph;
use craft_wordmodel::props::{Align, Borders, CellProps, HeightRule, RowProps, TableProps, VAlign, VMerge};
use craft_wordmodel::table::{Cell, Row, Table};
use craft_wordmodel::{Block, Blocks, para_block};

use crate::fmt;
use crate::sprm::{self, Prl};

// Paragraph sprms for table membership.
const P_IN_TABLE: u16 = 0x2416;
const P_TTP: u16 = 0x2417;
/// `sprmPItap`: table depth (we only model depth 1; deeper rows fall back to paragraphs).
const P_ITAP: u16 = 0x6649;
// LOCAL CHANGE (xxun S08).
/// `sprmPFInnerTableCell` and `sprmPFInnerTtp`: in a table inside a cell, the paragraph mark
/// that ends a cell and the one that ends a row. (Only the outermost table has cell marks of
/// its own, U+0007; a nested one borrows ordinary paragraph marks and flags them.)
const P_INNER_CELL: u16 = 0x244B;
const P_INNER_TTP: u16 = 0x244C;
/// Deepest table in a table that is rebuilt; past it the text is kept as paragraphs.
const MAX_TABLE_DEPTH: u32 = 16;

// Table sprms ([MS-DOC] §2.6.3).
const T_JC: u16 = 0x5400;
const T_JC_90: u16 = 0x548A;
const T_DXA_LEFT: u16 = 0x9601;
const T_DXA_GAP_HALF: u16 = 0x9602;
const T_TABLE_HEADER: u16 = 0x3404;
const T_TABLE_BORDERS_80: u16 = 0xD605;
const T_ROW_HEIGHT: u16 = 0x9407;
const T_DEF_TABLE: u16 = 0xD608;
const T_DEF_TABLE_SHD_80: u16 = 0xD609;
/// `sprmTDefTableShd` / `Shd2nd` / `Shd3rd`: 10-byte `Shd`s for cells 0-21, 22-43, 44-62.
const T_DEF_TABLE_SHD: u16 = 0xD612;
const T_DEF_TABLE_SHD_2ND: u16 = 0xD616;
const T_DEF_TABLE_SHD_3RD: u16 = 0xD60C;
/// `sprmTDefTableShdRaw` / `Raw2nd` / `Raw3rd`: the same `Shd` arrays over the same cell
/// ranges, which Word 2007+ writes next to the above.
const T_DEF_TABLE_SHD_RAW: u16 = 0xD670;
const T_DEF_TABLE_SHD_RAW_2ND: u16 = 0xD671;
const T_DEF_TABLE_SHD_RAW_3RD: u16 = 0xD672;
const T_CANT_SPLIT_90: u16 = 0x3403;
const T_MERGE: u16 = 0x5624;
const T_VERT_MERGE: u16 = 0xD62B;
const T_VERT_ALIGN: u16 = 0xD62C;
const T_SET_SHD: u16 = 0xD62D;
const T_CANT_SPLIT: u16 = 0x3466;
const T_CELL_WIDTH: u16 = 0xD635;
// LOCAL CHANGE (xxun S30): the default margins of a table's cells, and its indent.
const T_CELL_PADDING_DEFAULT: u16 = 0xD634;
const T_WIDTH_INDENT: u16 = 0xF661;

/// Most grid columns we build from a `sprmTDefTable` (the model's own cap is 63; one more
/// edge is fine but merged rows can sum spans slightly over, so clamp when assembling).
const MAX_COLS: usize = 63;

/// What a paragraph mark says about its table context, from its PAPX.
#[derive(Default)]
pub(crate) struct RowInfo {
    pub(crate) in_table: bool,
    pub(crate) ttp: bool,
    /// The mark itself was 0x07 (a cell end), set by the walker.
    pub(crate) cell_mark: bool,
    // LOCAL CHANGE (xxun S08): the marks of a table inside a cell.
    inner_cell: bool,
    inner_ttp: bool,
    /// Table depth from `sprmPItap` (0 or 1 supported; deeper tables degrade to paragraphs).
    pub(crate) depth: u32,
    /// Cell-edge positions (points) from `sprmTDefTable` — [MS-DOC] defines them per row,
    /// so each row keeps its own; ascending in well-formed rows, the first edge usually 0
    /// (the row origin). Rows without a `sprmTDefTable` keep this empty.
    pub(crate) edges: Vec<f32>,
    height: Option<f32>,
    height_rule: HeightRule,
    header: bool,
    cant_split: bool,
    align: Option<Align>,
    indent: Option<f32>,
    // LOCAL CHANGE (xxun S30): the cells' default margins (top, left, bottom, right), points.
    cell_margins: Option<[f32; 4]>,
    borders: Option<Borders>,
    /// Horizontal merges: (itcFirst, itcLim) cell-index ranges.
    merges: Vec<(u8, u8)>,
    /// Per-cell overrides keyed by (pre-merge) cell index.
    vmerge: Vec<(u8, VMerge)>,
    /// Later entries win: the `Shd` arrays override the `Shd80` fallback before them, and an
    /// automatic `Shd` (`None`) clears it.
    shading: Vec<(u8, Option<Rgb>)>,
    widths: Vec<(u8, f32)>,
    width_pcts: Vec<(u8, f32)>,
    valign: Vec<(u8, VAlign)>,
    // LOCAL CHANGE (xxun S01): each cell's own borders, from its TC80.
    cell_borders: Vec<(u8, Borders)>,
}

/// Read the table context out of a paragraph mark's PAPX grpprl.
impl RowInfo {
    /// Does the mark belong to a table: inside one, ending a row, or ending a cell?
    pub(crate) fn is_table(&self) -> bool {
        self.in_table || self.ttp || self.cell_mark
    }

    /// The row height from `sprmTDyaRowHeight`, for tests.
    #[cfg(test)]
    pub(crate) fn height(&self) -> Option<f32> {
        self.height
    }

    /// The fill cell `i` ends up with (the last shading entry for it wins), for tests.
    #[cfg(test)]
    pub(crate) fn shading_of(&self, i: u8) -> Option<Rgb> {
        self.shading.iter().rfind(|(k, _)| *k == i).and_then(|(_, s)| *s)
    }

    /// The width cell `i` ends up with, for tests.
    #[cfg(test)]
    pub(crate) fn width_of(&self, i: u8) -> Option<f32> {
        self.widths.iter().rfind(|(k, _)| *k == i).map(|(_, w)| *w)
    }

    /// How many per-cell overrides the row keeps, for tests.
    #[cfg(test)]
    pub(crate) fn overrides(&self) -> usize {
        self.vmerge.len() + self.shading.len() + self.widths.len() + self.width_pcts.len() + self.valign.len() + self.merges.len()
    }

    /// The width percentage cell `i` ends up with, for tests.
    #[cfg(test)]
    pub(crate) fn width_pct_of(&self, i: u8) -> Option<f32> {
        self.width_pcts.iter().rfind(|(k, _)| *k == i).map(|(_, w)| *w)
    }
}

/// Set cell `c`'s override to `v`, replacing an earlier one: one slot per cell, however often
/// a PAPX repeats the sprm, so a shared PAPX can't pile up copies on every paragraph mark.
fn set<T>(slots: &mut Vec<(u8, T)>, c: u8, v: T) {
    match slots.iter_mut().find(|(k, _)| *k == c) {
        Some(slot) => slot.1 = v,
        None => slots.push((c, v)),
    }
}

pub(crate) fn decode(papx: &[u8]) -> RowInfo {
    let mut r = RowInfo::default();
    let mut gap_half: Option<i16> = None;
    let mut dxa_left: Option<i16> = None;
    // LOCAL CHANGE (xxun S30)
    let mut width_indent: Option<f32> = None;
    let mut padding: [Option<f32>; 4] = [None; 4];
    for prl in sprm::iter(papx) {
        // The membership sprms are paragraph sprms (sgc 1); the rest here are table sprms
        // (sgc 5), so match opcodes directly.
        match prl.op {
            P_IN_TABLE => r.in_table = prl.operand.first().copied().unwrap_or(0) != 0,
            P_TTP => r.ttp = prl.operand.first().copied().unwrap_or(0) != 0,
            P_ITAP => r.depth = i32_of(&prl).unwrap_or(0).max(0) as u32,
            // LOCAL CHANGE (xxun S08).
            P_INNER_CELL => r.inner_cell = prl.operand.first().copied().unwrap_or(0) != 0,
            P_INNER_TTP => r.inner_ttp = prl.operand.first().copied().unwrap_or(0) != 0,
            T_DEF_TABLE => {
                r.edges = def_table_edges(prl.operand);
                // LOCAL CHANGE (xxun S01): the cells' own descriptors.
                def_table_cells(prl.operand, &mut r);
            }
            T_TABLE_HEADER => r.header = prl.operand.first().copied().unwrap_or(0) != 0,
            T_CANT_SPLIT | T_CANT_SPLIT_90 => r.cant_split = prl.operand.first().copied().unwrap_or(0) != 0,
            T_ROW_HEIGHT => {
                if let Some(v) = s16(&prl) {
                    if v < 0 {
                        r.height_rule = HeightRule::Exact;
                        r.height = Some((-(v as f32) / 20.0).clamp(0.0, 1584.0));
                    } else {
                        r.height_rule = HeightRule::AtLeast;
                        r.height = Some((v as f32 / 20.0).clamp(0.0, 1584.0));
                    }
                }
            }
            T_JC | T_JC_90 => {
                r.align = match u16_of(&prl).unwrap_or(0) {
                    1 => Some(Align::Center),
                    2 => Some(Align::Right),
                    _ => Some(Align::Left),
                };
            }
            T_DXA_LEFT => dxa_left = s16(&prl),
            T_DXA_GAP_HALF => gap_half = s16(&prl),
            T_TABLE_BORDERS_80 => r.borders = table_borders(prl.operand),
            T_MERGE => {
                // Rows apply only the first MAX_COLS merges.
                if let [a, b, ..] = prl.operand
                    && b > a
                    && r.merges.len() < MAX_COLS
                {
                    r.merges.push((*a, *b));
                }
            }
            T_VERT_MERGE => {
                // cb, itc, flag: 1 = continues the merge from above, 3 = restarts it.
                if let [_, itc, flag, ..] = prl.operand {
                    let m = match flag {
                        3 => VMerge::Restart,
                        1 => VMerge::Continue,
                        _ => VMerge::None,
                    };
                    // The first override for a cell wins.
                    if m != VMerge::None && !r.vmerge.iter().any(|(k, _)| k == itc) {
                        r.vmerge.push((*itc, m));
                    }
                }
            }
            T_SET_SHD => {
                if let Some(rgb) = prl.operand.get(3..).and_then(shd_rgb)
                    && let [a, b, ..] = prl.operand.get(1..3).unwrap_or(&[])
                {
                    for c in *a..(*b).min(MAX_COLS as u8) {
                        set(&mut r.shading, c, Some(rgb));
                    }
                }
            }
            T_DEF_TABLE_SHD_80 => {
                let cells = prl.operand.get(1..).unwrap_or(&[]);
                for (i, b) in cells.as_chunks::<2>().0.iter().take(MAX_COLS).enumerate() {
                    if let Some(rgb) = shd80_rgb(b) {
                        set(&mut r.shading, i as u8, Some(rgb));
                    }
                }
            }
            T_DEF_TABLE_SHD | T_DEF_TABLE_SHD_RAW | T_DEF_TABLE_SHD_2ND | T_DEF_TABLE_SHD_RAW_2ND | T_DEF_TABLE_SHD_3RD | T_DEF_TABLE_SHD_RAW_3RD => {
                // Each array covers its own cell range (0-21, 22-43, 44-62); extra entries
                // are ignored so an over-long array can't override the next range.
                let (first, lim) = match prl.op {
                    T_DEF_TABLE_SHD_2ND | T_DEF_TABLE_SHD_RAW_2ND => (22, 44),
                    T_DEF_TABLE_SHD_3RD | T_DEF_TABLE_SHD_RAW_3RD => (44, MAX_COLS),
                    _ => (0, 22),
                };
                let cells = prl.operand.get(1..).unwrap_or(&[]);
                let raw = matches!(prl.op, T_DEF_TABLE_SHD_RAW | T_DEF_TABLE_SHD_RAW_2ND | T_DEF_TABLE_SHD_RAW_3RD);
                for (i, b) in cells.as_chunks::<10>().0.iter().take(lim - first).enumerate() {
                    // In the Raw arrays a nil Shd (ipat 0xFFFF) means "as the table style
                    // shades it", so it leaves any earlier fill alone.
                    if raw && b.get(8..10) == Some(&[0xFF, 0xFF]) {
                        continue;
                    }
                    set(&mut r.shading, (first + i) as u8, shd_rgb(b));
                }
            }
            // LOCAL CHANGE (xxun S30): [MS-DOC] sprmTCellPaddingDefault — cb, itcFirst, itcLim,
            // the sides (1 top, 2 left, 4 bottom, 8 right), ftsWidth (3 = twips), wWidth.
            // Word writes it in every row of a table whose cells have margins of their own
            // (two entries: left and right, top and bottom); unread, every such table got the
            // format's default of 5.4 pt a side, and a cell that was nearly full wrapped.
            T_CELL_PADDING_DEFAULT => {
                if let [_, _, _, sides, 3, w0, w1, ..] = prl.operand {
                    let width = (i16::from_le_bytes([*w0, *w1]) as f32 / 20.0).clamp(0.0, 1584.0);
                    for (bit, slot) in [(1u8, 0usize), (2, 1), (4, 2), (8, 3)] {
                        if sides & bit != 0 {
                            padding[slot] = Some(width);
                        }
                    }
                }
            }
            // sprmTWidthIndent: ftsWidth, wWidth — the table's indent as the newer Words state it.
            T_WIDTH_INDENT => {
                if let [3, w0, w1, ..] = prl.operand {
                    width_indent = Some((i16::from_le_bytes([*w0, *w1]) as f32 / 20.0).clamp(-1584.0, 1584.0));
                }
            }
            T_CELL_WIDTH => {
                // Operand: cb (1 byte), itcFirst (1 byte), itcLim (1 byte), ftsWidth (1 byte), wWidth (2 bytes).
                // [MS-DOC] §2.9.290 sprmTCellWidth (0xD635).
                // ftsWidth: 3 = twips (dxa), 2 = percentage (50ths of a percent).
                if let [_, a, b, fts, w0, w1, ..] = prl.operand {
                    if *fts == 3 {
                        let w = (i16::from_le_bytes([*w0, *w1]) as f32 / 20.0).clamp(0.0, 1584.0);
                        for c in *a..(*b).min(MAX_COLS as u8) {
                            set(&mut r.widths, c, w);
                        }
                    } else if *fts == 2 {
                        let pct = (u16::from_le_bytes([*w0, *w1]) as f32 / 50.0).clamp(0.0, 100.0);
                        for c in *a..(*b).min(MAX_COLS as u8) {
                            set(&mut r.width_pcts, c, pct);
                        }
                    }
                }
            }
            T_VERT_ALIGN => {
                if let [_, a, b, va, ..] = prl.operand {
                    let v = match va {
                        1 => VAlign::Center,
                        2 => VAlign::Bottom,
                        _ => VAlign::Top,
                    };
                    for c in *a..(*b).min(MAX_COLS as u8) {
                        set(&mut r.valign, c, v);
                    }
                }
            }
            _ => {}
        }
    }
    // The table indent is the row origin minus half the cell gap.
    if let Some(l) = dxa_left {
        let gap = gap_half.unwrap_or(0) as f32 / 20.0;
        r.indent = Some(((l as f32 / 20.0) - gap).clamp(-1584.0, 1584.0));
    }
    // LOCAL CHANGE (xxun S30): the indent the row states outright wins over the one worked
    // out from its origin; the margins are the stated ones, a side left unsaid taking the
    // half gap (left, right) or nothing (top, bottom), as Word reads the same row.
    if width_indent.is_some() {
        r.indent = width_indent;
    }
    if padding.iter().any(Option::is_some) {
        let gap = gap_half.map_or(5.4, |g| (g as f32 / 20.0).clamp(0.0, 1584.0));
        r.cell_margins = Some([padding[0].unwrap_or(0.0), padding[1].unwrap_or(gap), padding[2].unwrap_or(0.0), padding[3].unwrap_or(gap)]);
    }
    r
}

/// A finished paragraph plus the bookkeeping the block assembly needs.
pub(crate) struct ParaOut {
    pub(crate) para: Paragraph,
    /// CP just past the terminating mark.
    pub(crate) end_cp: u32,
    /// Table context from the mark's PAPX; `None` for a paragraph outside a table.
    pub(crate) row: Option<Box<RowInfo>>,
}

/// Group consecutive in-table paragraphs into [`Table`] blocks; the rest pass through.
/// Rows that never close degrade to paragraphs so no text is lost.
pub(crate) fn assemble(paras: Vec<ParaOut>) -> Blocks {
    assemble_at(paras, 1)
}

// LOCAL CHANGE (xxun S08).
/// How deep in tables a paragraph is: 0 outside any, 1 in a table of the body, 2 in a table
/// inside a cell of that one. `sprmPItap` says so; a file that predates it (Word 97) has only
/// tables of depth 1, marked by `sprmPFInTable` or the cell mark.
fn depth_of(p: &ParaOut) -> u32 {
    p.row.as_ref().map_or(0, |info| info.depth.max(1))
}

// LOCAL CHANGE (xxun S08): `assemble` for the tables at `depth`. It was one loop for depth 1
// that, on meeting a deeper paragraph, gave up on the whole table and returned its text as
// paragraphs. A paragraph deeper than `depth` now belongs to a table inside the cell being
// filled: the run of such paragraphs is assembled the same way one level down, and what it
// makes goes into the cell. At depth 1 a cell ends with the cell mark and a row with
// `sprmPFTtp`; deeper, with a paragraph mark flagged `sprmPFInnerTableCell` or
// `sprmPFInnerTtp`.
fn assemble_at(paras: Vec<ParaOut>, depth: u32) -> Blocks {
    let mut out: Blocks = Vec::new();
    // Paragraphs of a table inside the current cell, until one of this depth follows them.
    let mut deeper: Vec<ParaOut> = Vec::new();
    fn close_deeper(cell: &mut Blocks, deeper: &mut Vec<ParaOut>, depth: u32) {
        if deeper.is_empty() {
            return;
        }
        let inside = std::mem::take(deeper);
        if depth < MAX_TABLE_DEPTH {
            cell.extend(assemble_at(inside, depth + 1));
        } else {
            cell.extend(inside.into_iter().map(|p| para_block(p.para)));
        }
    }
    let mut rows: Vec<Row> = Vec::new();
    // LOCAL CHANGE (xxun S01): the cell edges of each row of `rows`, for `regrid`.
    let mut row_edges: Vec<Vec<f32>> = Vec::new();
    let mut cells: Vec<Cell> = Vec::new();
    let mut cell: Blocks = Vec::new();
    let mut grid: Vec<f32> = Vec::new();
    let mut props = TableProps::default();
    let mut open = false;

    fn flush_cell(cells: &mut Vec<Cell>, cell: &mut Blocks) {
        let mut blocks = std::mem::take(cell);
        if blocks.is_empty() {
            blocks.push(para_block(Paragraph::new()));
        }
        cells.push(Cell { props: CellProps { span: 1, ..Default::default() }, blocks, controls: Default::default() });
    }
    fn build_row(mut cells: Vec<Cell>, info: &RowInfo) -> Row {
        // Per-cell overrides first (sprm cell indices count pre-merge cells), then merges.
        for (i, c) in cells.iter_mut().enumerate() {
            let i = i as u8;
            if let Some((_, m)) = info.vmerge.iter().find(|(k, _)| *k == i) {
                c.props.vmerge = *m;
            }
            if let Some((_, w)) = info.widths.iter().rfind(|(k, _)| *k == i) {
                c.props.width = Some(*w);
            }
            if let Some((_, pct)) = info.width_pcts.iter().rfind(|(k, _)| *k == i) {
                c.props.width_pct = Some(*pct);
            }
            if let Some((_, s)) = info.shading.iter().rfind(|(k, _)| *k == i) {
                c.props.shading = *s;
            }
            if let Some((_, v)) = info.valign.iter().rfind(|(k, _)| *k == i) {
                c.props.valign = Some(*v);
            }
            // LOCAL CHANGE (xxun S01).
            if let Some((_, b)) = info.cell_borders.iter().rfind(|(k, _)| *k == i) {
                c.props.borders = Some(b.clone());
            }
        }
        for &(a, b) in info.merges.iter().take(MAX_COLS) {
            let a = a as usize;
            let b = (b as usize).min(cells.len());
            if a < b && b <= cells.len() && b - a > 1 {
                let removed: Vec<Cell> = cells.drain(a + 1..b).collect();
                if let Some(first) = cells.get_mut(a) {
                    first.props.span = ((b - a) as u32).min(63);
                    for c in removed {
                        first.blocks.extend(c.blocks.into_iter().filter(|x| x.as_para().is_none_or(|p| !p.is_empty())));
                    }
                    if first.blocks.len() > 1 && first.blocks.first().and_then(|x| x.as_para()).is_some_and(Paragraph::is_empty) {
                        first.blocks.remove(0);
                    }
                }
            }
        }
        Row {
            props: RowProps {
                height: info.height,
                height_rule: info.height_rule,
                header: info.header,
                cant_split: info.cant_split,
                ..Default::default()
            },
            cells,
            controls: Default::default(),
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn flush_table(out: &mut Blocks, rows: &mut Vec<Row>, row_edges: &mut Vec<Vec<f32>>, cells: &mut Vec<Cell>, cell: &mut Blocks, grid: &[f32], props: &TableProps, nested: bool) {
        if !cells.is_empty() || !cell.is_empty() {
            flush_cell(cells, cell);
            // A stray trailing row (no TTP of its own): size its cells from the grid.
            let mut stray = build_row(std::mem::take(cells), &RowInfo::default());
            for (i, c) in stray.cells.iter_mut().enumerate() {
                if c.props.width.is_none() && c.props.span == 1 {
                    c.props.width = grid.get(i).copied();
                }
            }
            rows.push(stray);
        }
        // LOCAL CHANGE (xxun S01): one grid over the edges of every row.
        row_edges.resize(rows.len(), Vec::new());
        let regridded = if nested { None } else { regrid(rows, row_edges) };
        let grid: &[f32] = regridded.as_deref().unwrap_or(grid);
        row_edges.clear();
        if rows.is_empty() {
            return;
        }
        if nested {
            // Unclosed or nested deeper than we model: keep the text, drop the table shape.
            for r in rows.iter() {
                for c in &r.cells {
                    out.extend(c.blocks.iter().cloned());
                }
            }
        } else {
            out.push(Arc::new(Block::Table(Table {
                props: props.clone(),
                grid: grid.to_vec(),
                rows: std::mem::take(rows),
                controls: Default::default(),
            })));
        }
        rows.clear();
    }

    for p in paras {
        // LOCAL CHANGE (xxun S08): a paragraph of a table inside this cell waits for its run.
        if depth_of(&p) > depth {
            // (A cell may open on a table: the outer table is then open too.)
            open = true;
            deeper.push(p);
            continue;
        }
        close_deeper(&mut cell, &mut deeper, depth);
        let Some(info) = p.row.filter(|info| info.depth.max(1) >= depth) else {
            if open {
                flush_table(&mut out, &mut rows, &mut row_edges, &mut cells, &mut cell, &grid, &props, false);
                grid.clear();
                // Table props are per-table (first row carrying the sprm wins within the
                // table): reset the accumulator so one table's borders, align, indent and
                // cell margins never leak into the next (the repro's first table wrote
                // Word's default 108-twip gap, and every later table — including the
                // change history with its own 40-twip gap — inherited 5.4 pt margins).
                props = TableProps::default();
                open = false;
            }
            out.push(para_block(p.para));
            continue;
        };
        if !open {
            open = true;
        }
        // LOCAL CHANGE (xxun S08): what ends a cell and a row at this depth.
        let (cell_end, row_end) = if depth == 1 { (info.cell_mark, info.ttp) } else { (info.inner_cell || info.inner_ttp, info.inner_ttp) };
        if grid.is_empty() {
            // Column widths from the table's first `sprmTDefTable`.
            grid = info.edges.windows(2).take(MAX_COLS).map(|w| (w[1] - w[0]).max(0.0)).collect();
        }
        if info.borders.is_some() && props.borders.is_none() {
            props.borders = info.borders;
        }
        if props.align.is_none() {
            props.align = info.align;
        }
        if props.indent.is_none() {
            props.indent = info.indent;
        }
        // LOCAL CHANGE (xxun S30)
        if props.cell_margins.is_none() {
            props.cell_margins = info.cell_margins;
        }
        if cell_end {
            // A row-end (TTP) mark terminates the row. Word writes rows as N content
            // cells each ended by their own cell mark, followed by an empty row-end mark
            // that carries the row's TDefTable (the 3GPP change history: 8 content marks
            // + an empty TTP whose TDefTable defines itcMac = 8). When that mark ends no
            // content of its own and the TDefTable already has a column per flushed cell,
            // it is a pure row terminator, not the end of a phantom (N+1)th cell — such a
            // cell has no column (width None) and shifts every real cell's span one grid
            // column over. A TTP mark with content, or one short of the TDefTable's
            // columns, still ends a real cell (rows without a TDefTable keep today's
            // shape: the count is unknowable, so the mark always flushes).
            let row_end_only = row_end && p.para.text.is_empty() && cell.is_empty() && !info.edges.is_empty() && cells.len() + 1 >= info.edges.len();
            // ...but a row-end mark with no cells before it still makes a (one-cell) row.
            let row_end_only = row_end_only && !cells.is_empty();
            if !p.para.text.is_empty() {
                cell.push(para_block(p.para));
            }
            if !row_end_only {
                flush_cell(&mut cells, &mut cell);
            }
            if row_end {
                let row = build_row(std::mem::take(&mut cells), &info);
                rows.push(row);
                row_edges.resize(rows.len() - 1, Vec::new());
                row_edges.push(info.edges.clone());
            }
        } else {
            cell.push(para_block(p.para));
        }
    }
    close_deeper(&mut cell, &mut deeper, depth);
    if open {
        flush_table(&mut out, &mut rows, &mut row_edges, &mut cells, &mut cell, &grid, &props, false);
    }
    out
}

/// Cell-edge positions (points) from a `sprmTDefTable` operand: cb u16, itcMac u8, then
/// itcMac+1 twip boundaries followed by the TC80s (skipped). Edges are returned as stored:
/// per-row, in operand order; sorting and capping happen when the table grid is assembled.
fn def_table_edges(operand: &[u8]) -> Vec<f32> {
    let itc = operand.get(2).copied().unwrap_or(0) as usize;
    if itc == 0 {
        return Vec::new();
    }
    // itcMac is a u8, so this allocation stays tiny; the loop stops at the operand's end.
    let mut edges = Vec::with_capacity((itc + 1).min(256));
    for i in 0..=itc {
        match operand.get(3 + i * 2..3 + i * 2 + 2) {
            Some(b) => edges.push(i16::from_le_bytes([b[0], b[1]]) as f32 / 20.0),
            None => break,
        }
    }
    edges
}

// LOCAL CHANGE (xxun S01).
/// What the TC80s of a `sprmTDefTable` say of each cell ([MS-DOC] §2.9.321, TC80): the
/// operand is cb u16, itcMac u8, itcMac+1 edges, then up to itcMac TC80s of 20 bytes —
/// flags u16, wWidth u16, and the top, left, bottom and right borders as Brc80s. The flags
/// carry the merges Word 97-2003 writes: `fFirstMerged`/`fMerged` for a run of cells merged
/// across, `fVertRestart`/`fVertMerge` for a cell merged down, and the vertical alignment.
/// An explicit sprm for the same cell (`sprmTVertMerge`, `sprmTVertAlign`) keeps the word.
fn def_table_cells(operand: &[u8], r: &mut RowInfo) {
    const F_FIRST_MERGED: u16 = 0x0001;
    const F_MERGED: u16 = 0x0002;
    const F_VERT_MERGE: u16 = 0x0020;
    const F_VERT_RESTART: u16 = 0x0040;
    let itc = (operand.get(2).copied().unwrap_or(0) as usize).min(MAX_COLS);
    let cells = operand.get(3 + (itc + 1) * 2..).unwrap_or(&[]);
    let mut run: Option<u8> = None;
    for (i, tc) in cells.as_chunks::<20>().0.iter().take(itc).enumerate() {
        let i = i as u8;
        let flags = u16::from_le_bytes([tc[0], tc[1]]);
        if flags & F_MERGED != 0 && run.is_some() {
            // the run goes on: its end is pushed when it stops
        } else {
            if let Some(first) = run.take()
                && i > first + 1
                && r.merges.len() < MAX_COLS
            {
                r.merges.push((first, i));
            }
            if flags & F_FIRST_MERGED != 0 {
                run = Some(i);
            }
        }
        let vmerge = if flags & F_VERT_RESTART != 0 {
            VMerge::Restart
        } else if flags & F_VERT_MERGE != 0 {
            VMerge::Continue
        } else {
            VMerge::None
        };
        if vmerge != VMerge::None && !r.vmerge.iter().any(|(k, _)| *k == i) {
            r.vmerge.push((i, vmerge));
        }
        let valign = match (flags >> 7) & 3 {
            1 => Some(VAlign::Center),
            2 => Some(VAlign::Bottom),
            _ => None,
        };
        if let Some(v) = valign
            && !r.valign.iter().any(|(k, _)| *k == i)
        {
            r.valign.push((i, v));
        }
        // A Brc80 of zeros is "no border of the cell's own": the table's borders show.
        let side = |n: usize| tc.get(4 + n * 4..8 + n * 4).filter(|b| b.iter().any(|x| *x != 0)).and_then(fmt::brc80);
        let (top, left, bottom, right) = (side(0), side(1), side(2), side(3));
        if top.is_some() || left.is_some() || bottom.is_some() || right.is_some() {
            set(&mut r.cell_borders, i, Borders { top, left, bottom, right, ..Default::default() });
        }
    }
    if let Some(first) = run
        && (itc as u8) > first + 1
        && r.merges.len() < MAX_COLS
    {
        r.merges.push((first, itc as u8));
    }
}

// LOCAL CHANGE (xxun S01).
/// One grid for a table whose rows each bring their own cell edges.
///
/// [MS-DOC] gives every row its own `sprmTDefTable`, and Word writes a merged cell as one
/// wide cell: a row of three cells under a row of five has three pairs of edges, not five
/// with a merge flag. The table's grid is then the union of every row's edges, and a cell
/// spans the grid columns between its own two. Taking the first row's edges for the grid,
/// and one column per cell, puts the cells of every other row in the wrong columns.
///
/// `row_edges[i]` are the edges of `rows[i]` (empty when the row brought none). Returns the
/// new column widths, or `None` when the rows do not say enough to build a grid.
fn regrid(rows: &mut [Row], row_edges: &[Vec<f32>]) -> Option<Vec<f32>> {
    /// Edges closer than this (points) are one edge: rows of one table differ by a twip or two.
    const SAME_EDGE: f32 = 0.75;
    let mut all: Vec<f32> = row_edges.iter().flatten().copied().filter(|e| e.is_finite()).collect();
    all.sort_by(f32::total_cmp);
    let mut stops: Vec<f32> = Vec::new();
    for e in all {
        if stops.last().is_none_or(|last| e - *last > SAME_EDGE) {
            stops.push(e);
        }
    }
    if stops.len() < 2 || stops.len() - 1 > MAX_COLS {
        return None;
    }
    let column_of = |edge: f32| stops.iter().position(|s| (edge - *s).abs() <= SAME_EDGE).or_else(|| stops.iter().rposition(|s| *s <= edge));
    for (row, edges) in rows.iter_mut().zip(row_edges) {
        // Cells before any merge: what the row's edges count.
        let mut at = 0usize;
        for cell in &mut row.cells {
            let cells_merged = cell.props.span.max(1) as usize;
            let (Some(left), Some(right)) = (edges.get(at), edges.get(at + cells_merged)) else { break };
            if let (Some(a), Some(b)) = (column_of(*left), column_of(*right)) {
                cell.props.span = (b.saturating_sub(a).max(1) as u32).min(MAX_COLS as u32);
                if cell.props.width.is_none() && cell.props.width_pct.is_none() && right > left {
                    cell.props.width = Some(right - left);
                }
            }
            at += cells_merged;
        }
    }
    Some(stops.windows(2).map(|w| (w[1] - w[0]).max(0.0)).collect())
}

/// Table borders from `sprmTTableBorders80`: cb (0x18) then six Brc80s in the order top,
/// left, bottom, right, inside-horizontal, inside-vertical, read as paragraph borders are.
fn table_borders(operand: &[u8]) -> Option<Borders> {
    let b = |i: usize| operand.get(1 + i * 4..1 + i * 4 + 4).and_then(fmt::brc80);
    Some(Borders { top: b(0), left: b(1), bottom: b(2), right: b(3), between: b(4), inside_v: b(5) })
}

/// Background colour from a 10-byte `Shd`: cvFore, cvBack (COLORREFs), ipat. Solid patterns
/// show the foreground; clear (0) and the other patterns show the background (Word writes a
/// plain cell fill as clear with cvBack); nil (0xFFFF) and automatic colours are no fill.
fn shd_rgb(b: &[u8]) -> Option<Rgb> {
    let cv = |b: &[u8]| -> Option<Rgb> {
        match b {
            [_, _, _, 0xFF] => None, // fAuto
            [r, g, bl, _] => Some(Rgb(*r, *g, *bl)),
            _ => None,
        }
    };
    let ipat = b.get(8..10).map(|x| u16::from_le_bytes([x[0], x[1]]))?;
    match ipat {
        0xFFFF => None,
        1 => cv(b.get(0..4)?),
        _ => cv(b.get(4..8)?),
    }
}

/// Background colour from a 2-byte `Shd80` (icoFore, icoBack, ipat bit-fields). As in
/// [`shd_rgb`], solid shows the foreground and clear (0) the background, which is how Word
/// 97 writes a plain fill; ico 0 is automatic (no fill).
fn shd80_rgb(b: &[u8]) -> Option<Rgb> {
    let v = u16::from_le_bytes([*b.first()?, *b.get(1)?]);
    let fore = v & 0x1F;
    let back = (v >> 5) & 0x1F;
    let ipat = v >> 10;
    if fore == 0x1F && back == 0x1F {
        return None;
    }
    fmt::ico(if ipat == 1 { fore as u8 } else { back as u8 })
}

fn u16_of(p: &Prl) -> Option<u16> {
    match p.operand {
        [b0, b1, ..] => Some(u16::from_le_bytes([*b0, *b1])),
        _ => None,
    }
}

fn s16(p: &Prl) -> Option<i16> {
    u16_of(p).map(|v| v as i16)
}

fn i32_of(p: &Prl) -> Option<i32> {
    match p.operand {
        [b0, b1, b2, b3, ..] => Some(i32::from_le_bytes([*b0, *b1, *b2, *b3])),
        _ => None,
    }
}
