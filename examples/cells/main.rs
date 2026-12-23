//! 7GUIs 7, Cells: a spreadsheet.
//!
//! There's no grid yet, just the graph and a prompt. Type a cell and what
//! goes in it, and it prints each cell that changes:
//!
//! ```text
//! A0 5
//! B0 =A0*2
//! ```

mod formula;
mod sheet;

use std::io::{self, Write};

use portia::*;

use formula::{CellId, Value};
use sheet::{Size, sheet};

fn main() -> io::Result<()> {
    let size = Size {
        columns: 26,
        rows: 100,
    };
    let mut runtime = Runtime::local();
    let (inputs, outputs) = runtime.build(|b| sheet(&mut b.portable(), size));
    for (id, cell) in size.ids().zip(&outputs.cells) {
        let print = move |value: &Value| println!("  {id} = {value}");
        runtime.listen_steps(cell.value, print).keep();
    }

    let mut line = String::new();
    loop {
        print!("> ");
        io::stdout().flush()?;
        line.clear();
        if io::stdin().read_line(&mut line)? == 0 {
            return Ok(());
        }
        let typed = line.trim();
        let (name, text) = typed.split_once(' ').unwrap_or((typed, ""));
        match CellId::parse(name) {
            Some(id) if size.index(id).is_some() => {
                runtime.send(inputs.edit, (id, text.to_owned()));
            }
            _ => println!("  Type a cell from A0 to Z99, then what goes in it"),
        }
    }
}
