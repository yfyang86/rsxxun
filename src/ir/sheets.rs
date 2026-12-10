//! Workbooks as the writers see them: sheet by sheet, row by row.
//!
//! A sheet may hold a million rows, and nothing here holds one whole. A
//! [`SheetSource`] hands a sheet's cells over in batches — cheap
//! slices of what it read — and each batch carries the step that makes
//! its cells show what the application shows, which runs on a pool
//! thread. The writers (`render::sheets`) take the batches back in order
//! and write them.

use serde::{Deserialize, Serialize};

use super::{Block, Cell, ColSpec, Comment, DefinedName, ElemId, Loss, NamedRange, PrintSetup, Range, RowSpec, Validation, ConditionalFormat, Visibility};

/// A sheet without its cells: what a writer needs before the first row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SheetHead {
    pub id: ElemId,
    pub name: String,
    pub visibility: Visibility,
    pub merged: Vec<Range>,
    pub cols: Vec<ColSpec>,
    pub rows: Vec<RowSpec>,
    pub freeze: Option<(u32, u32)>,
    /// Pictures, charts and text boxes with their frames.
    pub drawings: Vec<Block>,
    pub tables: Vec<NamedRange>,
    pub validations: Vec<Validation>,
    pub conditional_formats: Vec<ConditionalFormat>,
    pub print: PrintSetup,
    /// The smallest range around every cell with a value or a formula;
    /// `None` for a sheet without any.
    pub used: Option<Range>,
}

impl SheetHead {
    /// The heading of the sheet's section: its name, a hidden sheet marked.
    pub fn heading(&self) -> String {
        match self.visibility {
            Visibility::Visible => self.name.clone(),
            Visibility::Hidden | Visibility::VeryHidden => format!("{} (hidden)", self.name),
        }
    }
}

/// The step a batch carries: gives every cell what it shows (its value
/// through its number format). Runs where the batch is rendered, on a pool
/// thread.
pub type Show = Box<dyn FnOnce(&mut [(u32, u32, Cell)]) + Send>;

/// Cells of one batch, as the source read them, with the step that makes
/// them show what the application shows.
pub struct Batch {
    /// The last row of the sheet the batch covers, 0-based, inclusive.
    /// Batches cover the used range end to end, one after the other, so
    /// that rows with nothing in them are written where they lie.
    pub through: u32,
    /// (row, column, cell). `shown` is still empty: `show` fills it.
    pub cells: Vec<(u32, u32, Cell)>,
    pub show: Show,
}

/// A workbook, one sheet at a time.
pub trait SheetSource {
    fn sheets(&self) -> &[SheetHead];
    fn names(&self) -> &[DefinedName];
    fn losses(&self) -> &[Loss];
    /// The next batch of sheet `sheet` (an index into `sheets`): the
    /// cells of its rows from `from` (0-based), through the last row the
    /// batch covers — at most `rows` rows on, or fewer when `cells` cells
    /// are reached. A row is never split. `None` when `from` is past the
    /// used range.
    fn next_batch(&mut self, sheet: usize, from: u32, rows: usize, cells: usize) -> Option<Batch>;
}

/// A batch as rendered: ready to be written.
#[derive(Debug, Default)]
pub struct Rendered {
    /// Its cells for the IR's JSON: a line each, in order.
    pub json: Vec<String>,
    /// Its rows for the Markdown: a line each, in order.
    pub markdown: Vec<String>,
    /// The comments met in it.
    pub comments: Vec<CellComment>,
}

/// A cell's comment, by the cell's place.
#[derive(Debug, Clone, PartialEq)]
pub struct CellComment {
    pub row: u32,
    pub col: u32,
    pub comment: Comment,
}

/// A cell of the IR's JSON, compact on one line: `[row, column, cell]`.
pub fn cell_json(row: u32, col: u32, cell: &Cell) -> String {
    serde_json::to_string(&(row, col, cell)).unwrap_or_else(|_| "null".to_string())
}

/// What a writer wrote, for the report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkbookStats {
    pub sheets: usize,
    pub rows: u64,
    pub cells: u64,
    pub formulas: u64,
    pub comments: usize,
}
