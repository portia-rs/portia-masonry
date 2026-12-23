//! The rest of the graph: which cell is selected, and the formula bar that
//! edits it.

use std::sync::Arc;

use portia::*;

use crate::formula::CellId;
use crate::sheet::{SheetCell, Size, sheet};

#[derive(Clone, Copy, Trace)]
pub struct Inputs {
    pub select: Input<CellId>,
    pub bar: Input<Typed>,
}

/// What someone does in the formula bar.
#[derive(Clone)]
pub enum Typed {
    /// Its whole text, after an edit.
    Text(String),
    /// Put the text in the selected cell.
    Commit,
    /// Go back to the text the selected cell has.
    Cancel,
}

#[derive(Clone, Trace)]
pub struct Outputs {
    /// In the order [`Size::index`] gives.
    pub cells: Vec<SheetCell>,
    pub selected: Cell<CellId>,
    pub bar: Cell<String>,
}

/// Selecting a cell shows its text in the bar. What was in the bar before
/// goes in the cell that was selected, as it does on a commit.
pub fn spreadsheet(b: &mut Portable, size: Size) -> (Inputs, Outputs) {
    let (select, select_in) = b.input::<CellId>();
    let (typed, typed_in) = b.input::<Typed>();
    let select = select.filter(move |id| size.index(*id).is_some()).share(b);
    let typed = typed.share(b);
    let selected = select.hold(b, CellId { column: 0, row: 0 });

    let (bar, bar_loop) = b.cell_loop::<String>();
    let (saved, saved_loop) = b.cell_loop::<String>();
    let edit = typed
        .filter(|typed| matches!(typed, Typed::Commit))
        .map(|_| ())
        .or_else(b, select.map(|_| ()))
        .snapshot(selected, |(), id| *id)
        .snapshot(bar, |id, text| (id, text.clone()))
        .snapshot(saved, |(id, text), saved| {
            (text != *saved).then_some((id, text))
        })
        .filter_map(|edit| edit)
        .node(b);
    let cells = sheet(b, size, edit);

    let texts: Arc<[Cell<String>]> = cells.iter().map(|cell| cell.text).collect();
    let selected_text = selected
        .map_cell(b, move |id| {
            texts[size
                .index(*id)
                .expect("only cells in the sheet are selected")]
        })
        .switch_cell(b);
    saved_loop.close(b, selected_text);

    let cancel = typed
        .filter(|typed| matches!(typed, Typed::Cancel))
        .snapshot(selected_text, |_, saved| saved.clone());
    let saved_steps = selected_text.steps(b);
    let bar_text = typed
        .filter_map(|typed| match typed {
            Typed::Text(text) => Some(text),
            _ => None,
        })
        .or_else(b, saved_steps)
        .or_else(b, cancel)
        .hold(b, String::new());
    bar_loop.close(b, bar_text);

    let inputs = Inputs {
        select: select_in,
        bar: typed_in,
    };
    let outputs = Outputs {
        cells,
        selected,
        bar: bar_text,
    };
    (inputs, outputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct App {
        runtime: Runtime,
        size: Size,
        inputs: Inputs,
        outputs: Outputs,
    }

    impl App {
        fn new() -> Self {
            let size = Size {
                columns: 3,
                rows: 4,
            };
            let mut runtime = Runtime::local();
            runtime.set_collect_after_every_unit(true);
            let (inputs, outputs) = runtime.build(|b| spreadsheet(&mut b.portable(), size));
            App {
                runtime,
                size,
                inputs,
                outputs,
            }
        }

        fn select(&mut self, name: &str) {
            let id = CellId::parse(name).unwrap();
            self.runtime.send(self.inputs.select, id);
        }

        fn bar(&mut self, typed: Typed) {
            self.runtime.send(self.inputs.bar, typed);
        }

        fn type_text(&mut self, text: &str) {
            self.bar(Typed::Text(text.to_owned()));
        }

        /// The selected cell, and what the bar shows.
        fn editing(&self) -> (String, &str) {
            let selected = self.runtime.sample(self.outputs.selected).to_string();
            (selected, self.runtime.sample(self.outputs.bar))
        }

        fn value(&self, name: &str) -> String {
            let index = self.size.index(CellId::parse(name).unwrap()).unwrap();
            let value = self.outputs.cells[index].value;
            self.runtime.sample(value).to_string()
        }
    }

    #[test]
    fn a_commit_puts_the_bar_in_the_selected_cell() {
        let mut app = App::new();
        app.select("B1");
        app.type_text("=1+2");
        assert_eq!(app.value("B1"), "");
        app.bar(Typed::Commit);
        assert_eq!(app.value("B1"), "3");
        assert_eq!(app.editing(), ("B1".to_owned(), "=1+2"));
    }

    #[test]
    fn selecting_shows_a_cells_text_and_keeps_what_was_typed() {
        let mut app = App::new();
        app.type_text("5");
        app.select("B0");
        assert_eq!(app.value("A0"), "5");
        assert_eq!(app.editing(), ("B0".to_owned(), ""));
        app.type_text("=A0*2");
        app.select("A0");
        assert_eq!(app.value("B0"), "10");
        assert_eq!(app.editing(), ("A0".to_owned(), "5"));
        app.select("B0");
        assert_eq!(app.editing(), ("B0".to_owned(), "=A0*2"));
    }

    #[test]
    fn selecting_the_same_cell_commits_it() {
        let mut app = App::new();
        app.type_text("5");
        app.select("A0");
        assert_eq!(app.value("A0"), "5");
        assert_eq!(app.editing(), ("A0".to_owned(), "5"));
    }

    #[test]
    fn cancelling_goes_back_to_the_cells_text() {
        let mut app = App::new();
        app.type_text("5");
        app.bar(Typed::Commit);
        app.type_text("6");
        app.bar(Typed::Cancel);
        assert_eq!(app.editing(), ("A0".to_owned(), "5"));
        app.select("B0");
        assert_eq!(app.value("A0"), "5");
    }

    #[test]
    fn a_cell_outside_the_sheet_cannot_be_selected() {
        let mut app = App::new();
        app.type_text("5");
        app.select("D0");
        assert_eq!(app.editing(), ("A0".to_owned(), "5"));
        assert_eq!(app.value("A0"), "");
    }
}
