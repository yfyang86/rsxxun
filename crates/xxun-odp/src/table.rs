//! A `table:table` of a frame into a table shape: its columns and rows as
//! the file sizes them, a cell's text, its fill, its borders, and the cells
//! it spans.

use deckcraft_model::style::{ColorRef, Line};
use deckcraft_model::text::Anchor;
use deckcraft_model::{Cell, Table};
use roxmltree::Node;

use super::styles::{self, Family, Props, at, is, length};
use super::text;
use super::Reader;

/// A row as the file lists it.
#[derive(Clone)]
struct Row<'a, 'd> {
    height: f64,
    cells: Vec<CellNode<'a, 'd>>,
    /// `table:default-cell-style-name`: the style of a cell that names none.
    default_style: Option<&'a str>,
}

/// A cell as a row lists it.
#[derive(Clone, Copy)]
enum CellNode<'a, 'd> {
    Cell(Node<'a, 'd>),
    /// A cell a span before it covers.
    Covered,
}

impl Reader {
    /// The table `node` draws, `w` × `h` in points.
    pub fn table(&mut self, node: Node, w: f64, h: f64) -> Table {
        let mut cols: Vec<f64> = Vec::new();
        for col in node.children().filter(|c| is(c, "table:table-column")) {
            let n = at(col, "table:number-columns-repeated").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).min(1000);
            let style = at(col, "table:style-name").map(|s| self.st.resolve(Some(s), Family::Graphic)).unwrap_or_default();
            let width = style.get("style:column-width").and_then(length).unwrap_or(0.0);
            for _ in 0..n {
                cols.push(width);
            }
        }
        let mut rows: Vec<Row> = Vec::new();
        self.rows(node, &mut rows, 0);
        let n_rows = rows.len().clamp(1, 1000);
        let n_cols = cols.len().clamp(1, 1000);
        cols.truncate(n_cols);
        cols.resize(n_cols, 0.0);
        let given: f64 = cols.iter().sum();
        // The columns as wide as the frame, in the proportions the file gives.
        if given > 0.0 && w > 0.0 {
            for c in &mut cols {
                *c *= w / given;
            }
        } else {
            cols = vec![w.max(0.0) / n_cols as f64; n_cols];
        }
        let mut table = Table::new(n_rows, n_cols, w.max(0.0), (h.max(0.0) / n_rows as f64).max(1.0));
        table.cols = cols;
        for (r, row) in rows.iter().take(n_rows).enumerate() {
            if row.height > 0.0 {
                table.rows[r].height = row.height;
            }
            let mut c = 0usize;
            for cell in &row.cells {
                match cell {
                    CellNode::Cell(node) => {
                        while c < n_cols && table.cell(r, c).is_some_and(Cell::is_covered) {
                            c += 1;
                        }
                        let span = at(*node, "table:number-columns-spanned").and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).min(64);
                        let rspan = at(*node, "table:number-rows-spanned").and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).min(64);
                        if c < n_cols && let Some(slot) = table.cell_mut(r, c) {
                            self.cell(*node, row.default_style, slot);
                        }
                        if (span > 1 || rspan > 1) && c < n_cols {
                            table.merge(r, c, (r + rspan as usize - 1).min(n_rows - 1), (c + span as usize - 1).min(n_cols - 1));
                        }
                        c += 1;
                    }
                    CellNode::Covered => c += 1,
                }
                if c >= n_cols {
                    break;
                }
            }
        }
        table
    }

    /// The rows of a table, those of its header groups and row groups
    /// among them.
    fn rows<'a, 'd: 'a>(&self, node: Node<'a, 'd>, out: &mut Vec<Row<'a, 'd>>, depth: usize) {
        if depth > 8 || out.len() >= 1000 {
            return;
        }
        for child in node.children().filter(|c| c.is_element()) {
            if is(child, "table:table-row") {
                let n = at(child, "table:number-rows-repeated").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).min(1000 - out.len());
                let style = at(child, "table:style-name").map(|s| self.st.resolve(Some(s), Family::Graphic)).unwrap_or_default();
                let height = style.get("style:row-height").or_else(|| style.get("style:min-row-height")).and_then(length).unwrap_or(0.0);
                let mut cells = Vec::new();
                for cell in child.children().filter(|c| c.is_element()) {
                    // A row is read up to the columns a table is given.
                    if cells.len() >= 1000 {
                        break;
                    }
                    let n = at(cell, "table:number-columns-repeated").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).min(1000 - cells.len());
                    let one = if is(cell, "table:table-cell") { CellNode::Cell(cell) } else if is(cell, "table:covered-table-cell") { CellNode::Covered } else { continue };
                    cells.extend(std::iter::repeat_n(one, n));
                }
                let row = Row { height, cells, default_style: at(child, "table:default-cell-style-name") };
                out.extend(std::iter::repeat_n(row, n));
            } else if is(child, "table:table-rows") || is(child, "table:table-header-rows") || is(child, "table:table-row-group") {
                self.rows(child, out, depth + 1);
            }
        }
    }

    /// One cell: its text, and what its style — its own, else its row's
    /// default — says of it.
    fn cell(&mut self, node: Node, default_style: Option<&str>, slot: &mut Cell) {
        let style = self.st.resolve(at(node, "table:style-name").or(default_style), Family::TableCell);
        let run = text::run_props(&style, &self.st);
        let mut body = self.paragraphs(node, &text::TextCtx::new(run));
        for p in &mut body.paragraphs {
            if p.props.margin_left.is_none() {
                p.props.margin_left = Some(0.0);
                p.props.indent = p.props.indent.or(Some(0.0));
            }
        }
        slot.text = body;
        slot.fill = self.fill(&style);
        slot.borders = [border(&style, "top"), border(&style, "left"), border(&style, "bottom"), border(&style, "right")];
        let padding = style.get("fo:padding").and_then(length).unwrap_or(5.0);
        slot.margins = Some([
            style.get("fo:padding-left").and_then(length).unwrap_or(padding),
            style.get("fo:padding-top").and_then(length).unwrap_or(padding),
            style.get("fo:padding-right").and_then(length).unwrap_or(padding),
            style.get("fo:padding-bottom").and_then(length).unwrap_or(padding),
        ]);
        slot.anchor = style.get("style:vertical-align").map(|v| match v {
            "middle" => Anchor::Middle,
            "bottom" => Anchor::Bottom,
            _ => Anchor::Top,
        });
    }
}

/// A cell's border: `0.5pt solid #000000`, or `none`.
fn border(style: &Props, side: &str) -> Option<Line> {
    let value = style.get(&format!("fo:border-{side}")).or_else(|| style.get("fo:border"))?;
    let mut width = 0.75;
    let mut color = ColorRef::rgb(deckcraft_color::Rgba::rgb(0, 0, 0));
    for token in value.split_whitespace() {
        if token == "none" || token == "hidden" {
            return Some(Line::none());
        } else if let Some(w) = length(token) {
            width = w.max(0.0);
        } else if let Some(c) = styles::colour(token) {
            color = ColorRef::rgb(c);
        }
    }
    Some(Line::solid(color, width))
}
