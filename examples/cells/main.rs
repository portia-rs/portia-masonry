//! 7GUIs 7, Cells: a spreadsheet.
//!
//! Click a cell and type a number, some text, or a formula such as
//! `=A1 + 2 * SUM(B0:B9)`. Enter or clicking another cell keeps it, and
//! Escape doesn't.

mod formula;
mod sheet;
mod spreadsheet;
mod view;
mod widget;

use masonry::dpi::LogicalSize;
use masonry_winit::winit::error::EventLoopError;
use masonry_winit::winit::window::Window;

use sheet::Size;

const SIZE: Size = Size {
    columns: 26,
    rows: 100,
};

fn main() -> Result<(), EventLoopError> {
    let window = Window::default_attributes()
        .with_title("Cells")
        .with_inner_size(LogicalSize::new(1000.0, 700.0));
    portia_masonry::run(
        window,
        |b| spreadsheet::spreadsheet(b, SIZE),
        |v, inputs, outputs| view::view(v, SIZE, view::cell_tags(SIZE), inputs, outputs),
    )
}
