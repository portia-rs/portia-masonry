//! 7GUIs 1, Counter: a number, and a button that adds one to it.

use masonry::core::{NewWidget, WidgetTag};
use masonry::dpi::LogicalSize;
use masonry::widgets::{Button, Flex, Label};
use masonry_winit::winit::window::Window;
use portia::*;
use portia_masonry::View;

// --- The graph, with no GUI.

/// Where I/O code sends what happens, whether that's a widget or anything
/// else.
#[derive(Clone, Copy, Trace)]
struct Inputs {
    press: Input<()>,
}

#[derive(Clone, Copy, Trace)]
struct Outputs {
    count: Cell<i32>,
}

fn counter(b: &mut Portable) -> (Inputs, Outputs) {
    let (press, press_in) = b.input::<()>();
    let (count, count_loop) = b.cell_loop::<i32>();
    let next = press.snapshot(count, |(), n| n + 1).hold(b, 0);
    count_loop.close(b, next);
    (Inputs { press: press_in }, Outputs { count })
}

// --- The view: widgets joined to the inputs and outputs.

const COUNT: WidgetTag<Label> = WidgetTag::named("count");
const PRESS: WidgetTag<Button> = WidgetTag::named("press");

fn view(view: &mut View, inputs: Inputs, outputs: Outputs) -> NewWidget<Flex> {
    let label = Label::new(view.sample(outputs.count).to_string());
    view.show(outputs.count, |root, count| {
        root.edit_widget_with_tag(COUNT, |mut label| {
            Label::set_text(&mut label, count.to_string());
        });
    });
    let button = view.button(PRESS, "Count", inputs.press);
    NewWidget::new(
        Flex::row()
            .with_fixed(NewWidget::new(label).with_tag(COUNT))
            .with_fixed(button),
    )
}

fn main() {
    let window = Window::default_attributes()
        .with_title("Counter")
        .with_inner_size(LogicalSize::new(240.0, 80.0));
    portia_masonry::run(window, counter, view)
        .expect("the event loop runs until the window closes");
}

#[cfg(test)]
mod tests {
    use masonry::core::PointerButton;
    use masonry::theme::default_property_set;
    use masonry_testing::TestHarness;
    use portia_masonry::App;

    use super::*;

    #[test]
    fn each_press_adds_one() {
        let mut runtime = Runtime::local();
        runtime.set_collect_after_every_unit(true);
        let (inputs, outputs) = runtime.build(|b| counter(&mut b.portable()));
        assert_eq!(*runtime.sample(outputs.count), 0);
        runtime.send(inputs.press, ());
        runtime.send(inputs.press, ());
        assert_eq!(*runtime.sample(outputs.count), 2);
    }

    #[test]
    fn clicking_the_button_updates_the_label() {
        let mut runtime = Runtime::local();
        let (inputs, outputs) = runtime.build(|b| counter(&mut b.portable()));
        let (mut app, root) = App::new(runtime, |v| view(v, inputs, outputs));
        let mut harness = TestHarness::create(default_property_set(), root);
        assert_eq!(&**harness.get_widget(COUNT).text(), "0");
        for expected in ["1", "2"] {
            harness.mouse_click_on(PRESS, Some(PointerButton::Primary));
            while let Some((action, widget)) = harness.pop_action_erased() {
                app.handle_action(harness.render_root(), widget, action);
            }
            assert_eq!(&**harness.get_widget(COUNT).text(), expected);
        }
    }
}
