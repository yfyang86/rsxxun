//! The results of formulas the file does not store.
//!
//! Excel keeps each formula's result beside the formula, and prints that. A
//! workbook written by a program has the formulas and no results, and the
//! applications calculate them when they open the file. The readers keep
//! such a cell empty, so on the printed page, and in the IR's Markdown, the
//! cell was blank — a sum no less than any other
//! (`tests/fixtures/xls-formulas/no-cached-value.xlsx`).
//!
//! Here the results are calculated with the workbook engine's calculator
//! (`gridcraft_calc`) before the sheet is laid out: only the formulas
//! without a stored result, each after the ones it reads, from the values
//! the file stores. A stored result is left as it is, as Excel leaves it.
//! An error is a result too: `#DIV/0!` is what the application would show.
//!
//! Not calculated, and counted for the note: a formula whose result is
//! wider than one cell (an array), one that is part of a circle (Excel
//! shows 0 for it), one that needs more than the calculator is given, and
//! what is left when a workbook's formulas use up their time.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gridcraft_core::{CellRef, Value};
use gridcraft_engine::calc as gridcraft_calc;
use gridcraft_model::Workbook;

/// The calculator's work one formula may use: a unit for each cell it
/// reads and each step it takes.
const WORK_PER_FORMULA: u64 = 4_000_000;
/// How long all the formulas of one workbook may take, whatever their
/// number: a sheet of formulas over whole columns must not hold the batch.
const TIME_PER_WORKBOOK: Duration = Duration::from_secs(20);

/// What [`calculate`] did, for the note and the tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Calculated {
    /// Formula cells that had no stored result and have one now.
    pub results: usize,
    /// Formula cells without a stored result that still have none.
    pub not_calculated: usize,
}

/// Calculate the formulas of `book` that have no stored result.
pub fn calculate(book: &mut Workbook) -> Calculated {
    // The formulas without a stored result, sheet by sheet, in the order
    // the sheet holds them.
    let mut uncached: Vec<Vec<(usize, CellRef)>> = vec![Vec::new(); book.sheets.len()];
    for (si, sheet) in book.sheets.iter().enumerate() {
        for (cell, stored) in sheet.cells.iter() {
            if stored.formula.is_some() && stored.value.is_empty() {
                uncached[si].push((si, cell));
            }
        }
    }
    if uncached.iter().all(Vec::is_empty) {
        return Calculated::default();
    }
    // The time is the workbook's: finding the order is part of it.
    let begun = Instant::now();
    let order = in_reading_order(book, &uncached, begun);
    let mut done = Calculated {
        not_calculated: uncached.iter().map(Vec::len).sum::<usize>() - order.len(),
        results: 0,
    };
    for &(si, cell) in &order {
        let Some(formula) = book
            .sheet(si)
            .and_then(|sheet| sheet.cell(cell))
            .and_then(|stored| stored.formula.clone())
        else {
            continue;
        };
        let value = if begun.elapsed() > TIME_PER_WORKBOOK {
            None
        } else {
            match gridcraft_calc::evaluate_bounded(book, si, cell, &formula.text, WORK_PER_FORMULA)
            {
                gridcraft_calc::Bounded::Value(
                    value @ (Value::Number(_) | Value::Text(_) | Value::Bool(_) | Value::Error(_)),
                ) => Some(value),
                // A formula that is one cell's address shows that cell's value.
                gridcraft_calc::Bounded::Areas(areas)
                    if areas.len() == 1 && areas[0].range.is_single() =>
                {
                    book.sheet(areas[0].sheet)
                        .and_then(|sheet| sheet.value_ref(areas[0].range.start))
                        .cloned()
                }
                _ => None,
            }
        };
        match value {
            Some(value) => {
                if let Some(stored) = std::sync::Arc::make_mut(&mut book.sheets[si])
                    .cells
                    .get_mut(cell)
                {
                    stored.value = value;
                }
                done.results += 1;
            }
            None => done.not_calculated += 1,
        }
    }
    done
}

/// What the pass that orders the formulas may hold at once of what they
/// read, in cells: a column of formulas that each read the whole column
/// must not take the memory of the run.
const READS_HELD: usize = 8_000_000;

/// The formulas without a stored result, each after the ones it reads: a
/// cell is listed once the cells it reads of the same kind are listed. The
/// cells of a circle are left out, and so is what was not reached when the
/// workbook's time, or what the pass may hold, was used up.
fn in_reading_order(book: &Workbook, uncached: &[Vec<(usize, CellRef)>], begun: Instant) -> Vec<(usize, CellRef)> {
    let mut calc = gridcraft_calc::Calc::new();
    calc.rebuild(book);
    // The formulas without a result of each sheet, by column, their rows in
    // order: what a range holds of them is found without visiting its cells.
    let by_column: Vec<std::collections::BTreeMap<u32, Vec<u32>>> = uncached
        .iter()
        .map(|list| {
            let mut columns: std::collections::BTreeMap<u32, Vec<u32>> = Default::default();
            for &(_, cell) in list {
                columns.entry(cell.col).or_default().push(cell.row);
            }
            columns.values_mut().for_each(|rows| rows.sort_unstable());
            columns
        })
        .collect();
    // The formulas without a result that one formula reads, by its static precedents.
    let reads = |key: (usize, CellRef)| -> Vec<(usize, CellRef)> {
        let mut out = Vec::new();
        for area in calc.graph.precedents_of(key) {
            let Some(columns) = by_column.get(area.sheet) else { continue };
            let (from, to) = (area.range.start, area.range.end);
            for (&col, rows) in columns.range(from.col..=to.col) {
                let first = rows.partition_point(|row| *row < from.row);
                let after = rows.partition_point(|row| *row <= to.row);
                out.extend(rows[first..after].iter().map(|&row| (area.sheet, CellRef::new(row, col))));
            }
        }
        out
    };
    // 1: on the stack being read; 2: listed; 3: in a circle.
    let mut state: HashMap<(usize, CellRef), u8> = HashMap::new();
    let mut on_stack: HashMap<(usize, CellRef), usize> = HashMap::new();
    let mut order = Vec::new();
    /// A formula being read: what it reads of the same kind, the next of
    /// them, and the lowest place on the stack that it, or a formula read
    /// from it, reads back to. One that reads back to its own place or
    /// below is in a circle.
    struct Frame {
        key: (usize, CellRef),
        reads: Vec<(usize, CellRef)>,
        next: usize,
        back_to: usize,
    }
    let mut frames: Vec<Frame> = Vec::new();
    let mut held = 0usize;
    let mut steps = 0u32;
    for list in uncached {
        for &start in list {
            if state.contains_key(&start) {
                continue;
            }
            state.insert(start, 1);
            on_stack.insert(start, frames.len());
            let first = reads(start);
            held += first.len();
            frames.push(Frame { key: start, reads: first, next: 0, back_to: usize::MAX });
            while let Some(frame) = frames.last_mut() {
                steps = steps.wrapping_add(1);
                if held > READS_HELD || (steps % 1024 == 0 && begun.elapsed() > TIME_PER_WORKBOOK) {
                    // What is listed is in order; the rest is not calculated.
                    return order;
                }
                if frame.next < frame.reads.len() {
                    let next = frame.reads[frame.next];
                    frame.next += 1;
                    match state.get(&next) {
                        Some(2 | 3) => {}
                        // It is being read: every formula from it to the top of the stack is in a circle.
                        Some(1) => frame.back_to = frame.back_to.min(on_stack[&next]),
                        _ => {
                            state.insert(next, 1);
                            on_stack.insert(next, frames.len());
                            let its = reads(next);
                            held += its.len();
                            frames.push(Frame { key: next, reads: its, next: 0, back_to: usize::MAX });
                        }
                    }
                } else {
                    let done = frames.pop().expect("a frame");
                    held -= done.reads.len();
                    on_stack.remove(&done.key);
                    if done.back_to <= frames.len() {
                        state.insert(done.key, 3);
                        // The formula that read it is in the same circle, as far as this one read back.
                        if let Some(reader) = frames.last_mut() {
                            reader.back_to = reader.back_to.min(done.back_to);
                        }
                    } else {
                        state.insert(done.key, 2);
                        order.push(done.key);
                    }
                }
            }
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridcraft_core::CellError;
    use gridcraft_model::{Cell, Formula};

    fn formula(text: &str) -> Cell {
        Cell::formula(Formula::new(text))
    }

    fn book_with(cells: &[(&str, Cell)]) -> Workbook {
        let mut book = Workbook::new();
        for (at, cell) in cells {
            std::sync::Arc::make_mut(&mut book.sheets[0])
                .set_cell(CellRef::parse(at).unwrap(), cell.clone());
        }
        book
    }

    fn number(book: &Workbook, at: &str) -> Option<f64> {
        match book.sheets[0].value(CellRef::parse(at).unwrap()) {
            Value::Number(n) => Some(n),
            other => panic!("{at} holds {other:?}"),
        }
    }

    #[test]
    fn a_formula_with_no_stored_result_is_calculated_and_one_with_a_result_is_left() {
        let mut stored = formula("1+1");
        stored.value = Value::Number(99.0);
        let mut book = book_with(&[
            ("A1", stored),
            ("A2", Cell::value(Value::Number(100.0))),
            ("A3", Cell::value(Value::Number(40.0))),
            ("A4", formula("SUM(A2:A3)")),
        ]);
        assert_eq!(
            calculate(&mut book),
            Calculated {
                results: 1,
                not_calculated: 0
            }
        );
        assert_eq!(number(&book, "A4"), Some(140.0));
        assert_eq!(
            number(&book, "A1"),
            Some(99.0),
            "a stored result is what the file says"
        );
    }

    /// A total listed above the cells it adds, one of which is a formula
    /// without a result too: each is calculated after the ones it reads.
    #[test]
    fn a_chain_is_calculated_in_the_order_it_reads() {
        let mut book = book_with(&[
            ("A1", formula("A3+A4")),
            ("A2", Cell::value(Value::Number(10.0))),
            ("A3", formula("A2*2")),
            ("A4", formula("A3+5")),
        ]);
        assert_eq!(
            calculate(&mut book),
            Calculated {
                results: 3,
                not_calculated: 0
            }
        );
        assert_eq!(number(&book, "A3"), Some(20.0));
        assert_eq!(number(&book, "A4"), Some(25.0));
        assert_eq!(number(&book, "A1"), Some(45.0));
    }

    /// What the application would show: the error values are results too,
    /// and so are a text and a reference to one cell.
    #[test]
    fn an_error_a_text_and_a_reference_are_results() {
        let mut book = book_with(&[
            ("A1", Cell::value(Value::Number(7.0))),
            ("B1", formula("1/0")),
            ("B2", formula("NOSUCHFUNCTION(1)")),
            ("B3", formula("NA()")),
            ("B4", formula("A1")),
            ("B5", formula("\"total: \"&A1")),
        ]);
        assert_eq!(
            calculate(&mut book),
            Calculated {
                results: 5,
                not_calculated: 0
            }
        );
        let sheet = &book.sheets[0];
        let value = |at: &str| sheet.value(CellRef::parse(at).unwrap());
        assert_eq!(value("B1"), Value::Error(CellError::Div0));
        assert_eq!(value("B2"), Value::Error(CellError::Name));
        assert_eq!(value("B3"), Value::Error(CellError::NA));
        assert_eq!(value("B4"), Value::Number(7.0));
        assert_eq!(value("B5"), Value::Text("total: 7".into()));
    }

    /// Two formulas that read each other: Excel shows nothing for the
    /// first calculation's sake; they stay empty, and are counted.
    #[test]
    fn a_circle_is_left_empty_and_counted() {
        let mut book = book_with(&[
            ("A1", formula("B1+1")),
            ("B1", formula("A1+1")),
            ("C1", formula("A1+1")),
        ]);
        assert_eq!(
            calculate(&mut book),
            Calculated {
                results: 1,
                not_calculated: 2
            }
        );
        assert!(
            book.sheets[0]
                .value(CellRef::parse("A1").unwrap())
                .is_empty()
        );
        assert!(
            book.sheets[0]
                .value(CellRef::parse("B1").unwrap())
                .is_empty()
        );
    }

    /// A workbook with a result for every formula is not calculated at all.
    #[test]
    fn nothing_is_done_for_a_workbook_that_stores_its_results() {
        let mut stored = formula("SUM(A2:A3)");
        stored.value = Value::Number(140.0);
        let mut book = book_with(&[
            ("A1", stored),
            ("A2", Cell::value(Value::Number(100.0))),
            ("A3", Cell::value(Value::Number(40.0))),
        ]);
        assert_eq!(calculate(&mut book), Calculated::default());
        assert_eq!(number(&book, "A1"), Some(140.0));
    }

    /// `tests/fixtures/xls-formulas/no-cached-value.xlsx`: thirteen results,
    /// the five error values among them, on five sheets.
    #[test]
    fn the_fixture_has_its_thirteen_results() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/xls-formulas/no-cached-value.xlsx"
        ))
        .unwrap();
        let (mut book, _) = gridcraft_xlsx::read_xlsx(&bytes).unwrap();
        assert_eq!(
            calculate(&mut book),
            Calculated {
                results: 13,
                not_calculated: 0
            }
        );
        let value = |sheet: usize, at: &str| book.sheets[sheet].value(CellRef::parse(at).unwrap());
        assert_eq!(value(0, "B4"), Value::Number(140.0));
        assert_eq!(value(0, "C2"), Value::Number(200.0));
        assert_eq!(value(0, "C3"), Value::Error(CellError::Div0));
        assert_eq!(value(0, "C4"), Value::Error(CellError::NA));
        assert_eq!(value(0, "C5"), Value::Error(CellError::Name));
        assert_eq!(value(0, "C6"), Value::Error(CellError::Value));
        assert_eq!(value(1, "A1"), Value::Number(45.0));
        assert_eq!(value(1, "A3"), Value::Number(20.0));
        assert_eq!(value(1, "A4"), Value::Number(25.0));
        assert_eq!(value(2, "A1"), Value::Number(99.0), "stored");
        assert_eq!(value(2, "A2"), Value::Number(100.0), "stored");
        assert_eq!(value(3, "A1"), Value::Number(101.0));
        assert_eq!(value(3, "A2"), Value::Number(90.0));
        assert_eq!(value(4, "A1"), Value::Text("合计: 140".into()));
        assert_eq!(value(4, "A2"), Value::Text("none".into()));
    }

    /// A column of formulas that each sum the whole column, themselves
    /// among them: every one is in the circle, found in the time a sheet
    /// takes and not in the cube of their number.
    #[test]
    fn a_column_that_sums_itself_is_a_circle_found_at_once() {
        let n = 4000;
        let cells: Vec<(String, Cell)> = (1..=n).map(|row| (format!("A{row}"), formula(&format!("SUM(A$1:A${n})")))).collect();
        let cells: Vec<(&str, Cell)> = cells.iter().map(|(at, cell)| (at.as_str(), cell.clone())).collect();
        let mut book = book_with(&cells);
        let begun = Instant::now();
        assert_eq!(calculate(&mut book), Calculated { results: 0, not_calculated: n });
        assert!(begun.elapsed() < Duration::from_secs(10), "{:?}", begun.elapsed());
    }
}
