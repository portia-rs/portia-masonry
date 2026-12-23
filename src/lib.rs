//! A GUI toolkit with Masonry's widgets and Portia's reactive engine.
//!
//! An app is two functions. The graph is Portia code with no GUI: it returns
//! its inputs and its outputs. The view builds Masonry widgets, and uses a
//! [`View`] to send their actions to the inputs and keep them showing the
//! outputs. [`run`] puts the two in a window.
//!
//! ```no_run
//! use masonry::core::{NewWidget, WidgetTag};
//! use masonry::widgets::{Flex, Label};
//! use masonry_winit::winit::window::Window;
//! use portia::*;
//!
//! const COUNT: WidgetTag<Label> = WidgetTag::named("count");
//! const PRESS: WidgetTag<masonry::widgets::Button> = WidgetTag::named("press");
//!
//! portia_masonry::run(
//!     Window::default_attributes().with_title("Counter"),
//!     |b| {
//!         let (press, press_in) = b.input::<()>();
//!         (press_in, press.accumulate(b, 0, |(), n: &i32| n + 1))
//!     },
//!     |view, press, count| {
//!         view.show(count, |root, n| {
//!             root.edit_widget_with_tag(COUNT, |mut label| {
//!                 Label::set_text(&mut label, n.to_string());
//!             });
//!         });
//!         let label = Label::new(view.sample(count).to_string());
//!         let button = view.button(PRESS, "Count", press);
//!         NewWidget::new(
//!             Flex::row()
//!                 .with_fixed(NewWidget::new(label).with_tag(COUNT))
//!                 .with_fixed(button),
//!         )
//!     },
//! )
//! .unwrap();
//! ```
//!
//! # Other I/O
//!
//! For anything besides widgets, build the `Runtime` yourself, join your own
//! listeners and threads to it, then hand it to [`run_with`]. The app owns it
//! from there, and other code reaches the graph through a handle: an `Io` on
//! the UI thread, or a `RemoteIo` on any other. Take them from the runtime
//! first, or from the [`View`]. A call through either wakes the event loop,
//! so the widgets follow it straight away. When the window closes you get the
//! runtime back, to read what the graph ended with.
//!
//! # Without a window
//!
//! [`App`] is everything [`run_with`] does apart from the window, for tests
//! and for apps with an event loop of their own.

mod app;
mod view;
mod window;

pub use app::App;
pub use view::{Routes, View};
pub use window::{run, run_with};
