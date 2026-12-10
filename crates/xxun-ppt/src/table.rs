// LOCAL CHANGE (xxun S02): this module.
//! Tables. PowerPoint 97-2003 has no table object: a table is a group whose own shape carries
//! `tableProperties` ([MS-ODRAW] §2.3.4.37, property 0x039F, `fIsTable`), and whose children are
//! one rectangle per cell — a merged cell is one rectangle over several rows or columns — and
//! one line per stretch of border. The grid is not stored: it is where the cells' edges are.
//!
//! [`table_of`] turns the shapes of such a group into a [`Table`]: columns and rows from the
//! edges, each rectangle's text, fill and margins into its cell, merges from the rectangles
//! that span, borders from the lines; a slot of the grid no rectangle holds is an empty cell.
//! A group whose shapes are not cells of a grid — cells that overlap, a turned shape, anything
//! that is neither a cell nor a line — is left a group: nothing is guessed, and nothing is lost.

use deckcraft_model::table::{Cell, Row, Table};
use deckcraft_model::{Fill, Line, Shape, ShapeKind, Xfrm};

/// Edges closer than this (points) are one edge: cells are written in master units (1/8 pt)
/// and scaled through the group, so neighbours differ by rounding.
const SAME_EDGE: f64 = 0.75;
/// A shape thinner than this (points) is a border line, not a cell.
const THIN: f64 = 0.5;
/// PowerPoint's own limit is 75 rows and 75 columns.
const MAX_SIDE: usize = 256;

/// A cell rectangle: the shape and the grid lines it lies between.
struct Placed<'a> {
    shape: &'a Shape,
    c0: usize,
    c1: usize,
    r0: usize,
    r1: usize,
}

/// The sorted distinct values of `edges`, taking values within [`SAME_EDGE`] for one.
fn stops(mut edges: Vec<f64>) -> Vec<f64> {
    edges.retain(|e| e.is_finite());
    edges.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::new();
    for e in edges {
        if out.last().is_none_or(|last| e - *last > SAME_EDGE) {
            out.push(e);
        }
    }
    out
}

fn index_of(stops: &[f64], edge: f64) -> Option<usize> {
    stops.iter().position(|s| (edge - *s).abs() <= SAME_EDGE)
}

/// Whether a line is drawn: it has a fill that is not "none".
fn drawn(line: &Line) -> bool {
    line.fill.as_ref().is_some_and(|fill| !matches!(fill, Fill::None))
}

/// The table a table group's shapes make, or `None` when they are not the cells of a grid.
pub(crate) fn table_of(children: &[Shape]) -> Option<Table> {
    let mut cells: Vec<(&Shape, Xfrm)> = Vec::new();
    let mut lines: Vec<(&Shape, Xfrm)> = Vec::new();
    for shape in children {
        if shape.hidden {
            continue;
        }
        let at = shape.xfrm?;
        if at.rot != 0.0 || !(at.w.is_finite() && at.h.is_finite()) {
            return None;
        }
        match shape.kind {
            ShapeKind::Shape | ShapeKind::Connector { .. } if at.w < THIN || at.h < THIN => lines.push((shape, at)),
            ShapeKind::Shape => cells.push((shape, at)),
            _ => return None,
        }
    }
    if cells.is_empty() {
        return None;
    }
    let xs = stops(cells.iter().flat_map(|(_, at)| [at.x, at.x + at.w]).collect());
    let ys = stops(cells.iter().flat_map(|(_, at)| [at.y, at.y + at.h]).collect());
    let (n_cols, n_rows) = (xs.len().checked_sub(1)?, ys.len().checked_sub(1)?);
    if n_cols == 0 || n_rows == 0 || n_cols > MAX_SIDE || n_rows > MAX_SIDE {
        return None;
    }

    // Which rectangle holds each slot of the grid: no slot twice, or it is not a table.
    let mut owner: Vec<Option<usize>> = vec![None; n_cols * n_rows];
    let mut placed: Vec<Placed> = Vec::with_capacity(cells.len());
    for (shape, at) in &cells {
        let (c0, c1) = (index_of(&xs, at.x)?, index_of(&xs, at.x + at.w)?);
        let (r0, r1) = (index_of(&ys, at.y)?, index_of(&ys, at.y + at.h)?);
        if c1 <= c0 || r1 <= r0 {
            return None;
        }
        for r in r0..r1 {
            for c in c0..c1 {
                let slot = owner.get_mut(r * n_cols + c)?;
                if slot.is_some() {
                    return None;
                }
                *slot = Some(placed.len());
            }
        }
        placed.push(Placed { shape, c0, c1, r0, r1 });
    }

    let covered = |r: usize, c: usize, p: &Placed| Cell { grid_span: 1, row_span: 1, h_merge: c > p.c0, v_merge: r > p.r0, ..Default::default() };
    // A slot no rectangle holds (real tables have them: a cell deleted from the group) is an
    // empty cell that draws nothing, so that every other cell stays in its row and column.
    let hole = || Cell { fill: Some(Fill::None), ..Cell::new("") };
    let mut rows: Vec<Row> = (0..n_rows)
        .map(|r| Row {
            height: ys[r + 1] - ys[r],
            cells: (0..n_cols)
                .map(|c| match owner[r * n_cols + c].and_then(|i| placed.get(i)) {
                    Some(p) if (r, c) == (p.r0, p.c0) => cell_of(p),
                    Some(p) => covered(r, c, p),
                    None => hole(),
                })
                .collect(),
        })
        .collect();

    // A line along a grid line is the border of the cells on both sides of it, where that grid
    // line is a cell's own edge (not a line crossing a merged cell).
    for (shape, at) in &lines {
        let Some(line) = shape.line.as_ref().filter(|line| drawn(line)) else { continue };
        let vertical = at.w < THIN;
        if vertical {
            let Some(k) = index_of(&xs, at.x) else { continue };
            for r in (0..n_rows).filter(|r| at.y - SAME_EDGE <= ys[*r] && ys[r + 1] <= at.y + at.h + SAME_EDGE) {
                if k < n_cols {
                    set_border(&mut rows, &placed, &owner, n_cols, (r, k), 0, line);
                }
                if k > 0 {
                    set_border(&mut rows, &placed, &owner, n_cols, (r, k - 1), 1, line);
                }
            }
        } else {
            let Some(k) = index_of(&ys, at.y) else { continue };
            for c in (0..n_cols).filter(|c| at.x - SAME_EDGE <= xs[*c] && xs[c + 1] <= at.x + at.w + SAME_EDGE) {
                if k < n_rows {
                    set_border(&mut rows, &placed, &owner, n_cols, (k, c), 2, line);
                }
                if k > 0 {
                    set_border(&mut rows, &placed, &owner, n_cols, (k - 1, c), 3, line);
                }
            }
        }
    }

    Some(Table {
        cols: xs.windows(2).map(|w| w[1] - w[0]).collect(),
        rows,
        // PowerPoint 97-2003 has no table styles: what the cells carry is all there is.
        style: "none".into(),
        first_row: false,
        band_row: false,
        ..Default::default()
    })
}

/// The cell a rectangle makes: its text with the rectangle's own insets and anchor, its fill,
/// and its outline, when it has one, on all four sides.
fn cell_of(p: &Placed) -> Cell {
    let text = p.shape.text.clone().unwrap_or_default();
    let body = &text.body;
    let margins = (body.inset_l.is_some() || body.inset_r.is_some() || body.inset_t.is_some() || body.inset_b.is_some())
        .then(|| [body.inset_l.unwrap_or(7.2), body.inset_r.unwrap_or(7.2), body.inset_t.unwrap_or(3.6), body.inset_b.unwrap_or(3.6)]);
    let outline = p.shape.line.as_ref().filter(|line| drawn(line));
    Cell {
        anchor: body.anchor,
        anchor_ctr: body.anchor_ctr,
        vertical: body.vert,
        margins,
        fill: p.shape.fill.clone(),
        borders: [outline.cloned(), outline.cloned(), outline.cloned(), outline.cloned()],
        grid_span: (p.c1 - p.c0) as u32,
        row_span: (p.r1 - p.r0) as u32,
        text,
        ..Default::default()
    }
}

/// Give the cell that holds slot `(r, c)` the border `side` (0 left, 1 right, 2 top, 3 bottom)
/// when that side of the slot is the cell's own edge.
fn set_border(rows: &mut [Row], placed: &[Placed], owner: &[Option<usize>], n_cols: usize, (r, c): (usize, usize), side: usize, line: &Line) {
    let Some(p) = owner.get(r * n_cols + c).copied().flatten().and_then(|i| placed.get(i)) else { return };
    let at_edge = match side {
        0 => c == p.c0,
        1 => c + 1 == p.c1,
        2 => r == p.r0,
        _ => r + 1 == p.r1,
    };
    if at_edge && let Some(cell) = rows.get_mut(p.r0).and_then(|row| row.cells.get_mut(p.c0)) {
        cell.borders[side] = Some(line.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckcraft_color::Rgba;
    use deckcraft_model::{ColorRef, TextBody};

    fn rect(text: &str, x: f64, y: f64, w: f64, h: f64) -> Shape {
        Shape { xfrm: Some(Xfrm::new(x, y, w, h)), text: Some(TextBody::from_text(text)), fill: Some(Fill::None), ..Default::default() }
    }

    fn rule(x: f64, y: f64, w: f64, h: f64) -> Shape {
        let black = Line::solid(ColorRef::rgb(Rgba::rgb(0, 0, 0)), 1.0);
        Shape { xfrm: Some(Xfrm::new(x, y, w, h)), line: Some(black), ..Default::default() }
    }

    fn texts(table: &Table) -> Vec<Vec<String>> {
        table.rows.iter().map(|row| row.cells.iter().map(|cell| cell.text.text()).collect()).collect()
    }

    #[test]
    fn rectangles_that_tile_a_grid_are_a_table() {
        // Written in any order, with a rounding error on one edge.
        let shapes = [rect("d", 100.0, 30.0, 60.0, 20.0), rect("a", 0.0, 0.0, 100.0, 30.0), rect("b", 100.2, 0.0, 59.8, 30.0), rect("c", 0.0, 30.0, 100.0, 20.0)];
        let table = table_of(&shapes).expect("a table");
        assert_eq!(texts(&table), [["a", "b"], ["c", "d"]]);
        assert_eq!(table.cols.iter().map(|w| w.round()).collect::<Vec<_>>(), [100.0, 60.0]);
        assert_eq!(table.rows.iter().map(|r| r.height).collect::<Vec<_>>(), [30.0, 20.0]);
        assert_eq!(table.style, "none");
        assert!(!table.first_row && !table.band_row, "no style is invented for it");
    }

    #[test]
    fn a_rectangle_over_several_cells_is_a_merged_cell() {
        // A band over both columns, a tall cell over two rows, two single cells.
        let shapes = [rect("band", 0.0, 0.0, 200.0, 20.0), rect("tall", 0.0, 20.0, 100.0, 40.0), rect("x", 100.0, 20.0, 100.0, 20.0), rect("y", 100.0, 40.0, 100.0, 20.0)];
        let table = table_of(&shapes).expect("a table");
        assert_eq!(texts(&table), [["band", ""], ["tall", "x"], ["", "y"]]);
        let cell = |r, c| table.cell(r, c).expect("a cell");
        assert_eq!((cell(0, 0).grid_span, cell(0, 0).row_span), (2, 1));
        assert!(cell(0, 1).h_merge && !cell(0, 1).v_merge);
        assert_eq!((cell(1, 0).grid_span, cell(1, 0).row_span), (1, 2));
        assert!(cell(2, 0).v_merge && !cell(2, 0).h_merge);
        assert!(!cell(1, 1).is_covered() && !cell(2, 1).is_covered());
    }

    #[test]
    fn what_is_not_a_grid_of_cells_stays_a_group() {
        let overlap = [rect("a", 0.0, 0.0, 100.0, 20.0), rect("b", 50.0, 0.0, 100.0, 20.0), rect("c", 0.0, 0.0, 50.0, 20.0)];
        assert!(table_of(&overlap).is_none(), "two rectangles on one slot");
        let mut turned = rect("a", 0.0, 0.0, 100.0, 20.0);
        turned.xfrm = Some(Xfrm { rot: 30.0, ..Xfrm::new(0.0, 0.0, 100.0, 20.0) });
        assert!(table_of(&[turned]).is_none(), "a turned cell");
        let group = Shape { xfrm: Some(Xfrm::new(0.0, 0.0, 10.0, 10.0)), kind: ShapeKind::Group { children: vec![], child: Xfrm::default() }, ..Default::default() };
        assert!(table_of(&[rect("a", 0.0, 0.0, 100.0, 20.0), group]).is_none(), "something that is neither a cell nor a line");
        assert!(table_of(&[rule(0.0, 0.0, 100.0, 0.0)]).is_none(), "lines and no cell");
    }

    #[test]
    fn a_slot_no_rectangle_holds_is_an_empty_cell() {
        let shapes = [rect("a", 0.0, 0.0, 100.0, 20.0), rect("b", 100.0, 0.0, 100.0, 20.0), rect("c", 0.0, 20.0, 100.0, 20.0)];
        let table = table_of(&shapes).expect("a table");
        assert_eq!(texts(&table), [["a", "b"], ["c", ""]]);
        let hole = table.cell(1, 1).expect("a cell");
        assert!(!hole.is_covered() && matches!(hole.fill, Some(Fill::None)) && hole.borders.iter().all(Option::is_none));
    }

    #[test]
    fn lines_are_the_borders_of_the_cells_they_run_along() {
        // Two columns under a band; one line down the middle of the whole table, one under the band.
        let shapes = [
            rect("band", 0.0, 0.0, 200.0, 20.0),
            rect("a", 0.0, 20.0, 100.0, 20.0),
            rect("b", 100.0, 20.0, 100.0, 20.0),
            rule(100.0, 0.0, 0.0, 40.0),
            rule(0.0, 20.0, 200.0, 0.0),
        ];
        let table = table_of(&shapes).expect("a table");
        let borders = |r, c| table.cell(r, c).expect("a cell").borders.clone().map(|b| b.is_some());
        // left, right, top, bottom
        assert_eq!(borders(0, 0), [false, false, false, true], "the middle line crosses the band and is not its border");
        assert_eq!(borders(1, 0), [false, true, true, false]);
        assert_eq!(borders(1, 1), [true, false, true, false]);
    }

    #[test]
    fn a_cell_keeps_its_fill_and_its_own_outline() {
        let mut filled = rect("a", 0.0, 0.0, 100.0, 20.0);
        filled.fill = Some(Fill::solid(ColorRef::rgb(Rgba::rgb(0x1F, 0x4E, 0x79))));
        filled.line = Some(Line::solid(ColorRef::rgb(Rgba::rgb(0, 0, 0)), 0.75));
        let table = table_of(&[filled]).expect("a table");
        let cell = table.cell(0, 0).expect("a cell");
        assert!(matches!(cell.fill, Some(Fill::Solid { .. })));
        assert!(cell.borders.iter().all(Option::is_some));
    }
}
