//! 7GUIs 6, Circle Drawer: click to draw a circle, and right-click one to
//! change its size. Undo and Redo go through every change.

mod canvas;
mod drawing;
mod view;

use masonry::dpi::LogicalSize;
use masonry_winit::winit::error::EventLoopError;
use masonry_winit::winit::window::Window;

fn main() -> Result<(), EventLoopError> {
    let window = Window::default_attributes()
        .with_title("Circle Drawer")
        .with_inner_size(LogicalSize::new(640.0, 480.0));
    portia_masonry::run(window, drawing::drawing, view::view)
}
