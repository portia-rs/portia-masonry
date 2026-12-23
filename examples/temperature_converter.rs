//! 7GUIs 2, Temperature Converter: a Celsius and a Fahrenheit field, each
//! updating the other as you type.

use masonry::core::{NewWidget, WidgetTag};
use masonry::dpi::LogicalSize;
use masonry::widgets::{Flex, Label, TextArea};
use masonry_winit::winit::window::Window;
use portia::*;
use portia_masonry::View;

// --- The graph, with no GUI.

/// The whole text of a field, each time someone edits it.
#[derive(Clone, Copy, Trace)]
struct Inputs {
    celsius: Input<String>,
    fahrenheit: Input<String>,
}

/// The text in each field.
#[derive(Clone, Copy, Trace)]
struct Outputs {
    celsius: Cell<String>,
    fahrenheit: Cell<String>,
}

/// An edit sets its own field's text as it is, and the other's to the
/// conversion. If it isn't a number, the other field keeps what it had.
fn temperature_converter(b: &mut Portable) -> (Inputs, Outputs) {
    let (celsius, celsius_in) = b.input::<String>();
    let (fahrenheit, fahrenheit_in) = b.input::<String>();
    let celsius = celsius.share(b);
    let fahrenheit = fahrenheit.share(b);

    let to_celsius = fahrenheit.filter_map(|text| convert(&text, |f| (f - 32.0) * 5.0 / 9.0));
    let to_fahrenheit = celsius.filter_map(|text| convert(&text, |c| c * 9.0 / 5.0 + 32.0));

    let outputs = Outputs {
        celsius: celsius.or_else(b, to_celsius).hold(b, String::new()),
        fahrenheit: fahrenheit.or_else(b, to_fahrenheit).hold(b, String::new()),
    };
    let inputs = Inputs {
        celsius: celsius_in,
        fahrenheit: fahrenheit_in,
    };
    (inputs, outputs)
}

/// Converts the number in `text`, to two decimal places at most.
fn convert(text: &str, formula: impl Fn(f64) -> f64) -> Option<String> {
    let degrees: f64 = text.trim().parse().ok()?;
    let converted = (formula(degrees) * 100.0).round() / 100.0;
    // Adding zero turns -0 into 0.
    converted.is_finite().then(|| (converted + 0.0).to_string())
}

// --- The view: widgets joined to the inputs and outputs.

type Field = TextArea<true>;

const CELSIUS: WidgetTag<Field> = WidgetTag::named("celsius");
const FAHRENHEIT: WidgetTag<Field> = WidgetTag::named("fahrenheit");

fn view(view: &mut View, inputs: Inputs, outputs: Outputs) -> NewWidget<Flex> {
    let celsius = view.text_field(CELSIUS, outputs.celsius, inputs.celsius);
    let fahrenheit = view.text_field(FAHRENHEIT, outputs.fahrenheit, inputs.fahrenheit);
    NewWidget::new(
        Flex::row()
            .with(celsius, 1.0)
            .with_fixed(NewWidget::new(Label::new("Celsius =")))
            .with(fahrenheit, 1.0)
            .with_fixed(NewWidget::new(Label::new("Fahrenheit"))),
    )
}

fn main() {
    let window = Window::default_attributes()
        .with_title("Temperature Converter")
        .with_inner_size(LogicalSize::new(480.0, 80.0));
    portia_masonry::run(window, temperature_converter, view)
        .expect("the event loop runs until the window closes");
}

#[cfg(test)]
mod tests {
    use masonry::core::TextEvent;
    use masonry::core::keyboard::{Key, NamedKey};
    use masonry::theme::default_property_set;
    use masonry_testing::TestHarness;
    use portia_masonry::App;

    use super::*;

    struct Graph {
        runtime: Runtime,
        inputs: Inputs,
        outputs: Outputs,
    }

    impl Graph {
        fn new() -> Self {
            let mut runtime = Runtime::local();
            runtime.set_collect_after_every_unit(true);
            let (inputs, outputs) = runtime.build(|b| temperature_converter(&mut b.portable()));
            Graph {
                runtime,
                inputs,
                outputs,
            }
        }

        /// The Celsius text, then the Fahrenheit.
        fn texts(&self) -> (&str, &str) {
            (
                self.runtime.sample(self.outputs.celsius),
                self.runtime.sample(self.outputs.fahrenheit),
            )
        }
    }

    #[test]
    fn each_field_converts_to_the_other() {
        let mut graph = Graph::new();
        assert_eq!(graph.texts(), ("", ""));
        graph.runtime.send(graph.inputs.celsius, "100".to_owned());
        assert_eq!(graph.texts(), ("100", "212"));
        graph
            .runtime
            .send(graph.inputs.fahrenheit, "100".to_owned());
        assert_eq!(graph.texts(), ("37.78", "100"));
        graph.runtime.send(graph.inputs.fahrenheit, "32".to_owned());
        assert_eq!(graph.texts(), ("0", "32"));
    }

    #[test]
    fn text_that_is_not_a_number_leaves_the_other_field_alone() {
        let mut graph = Graph::new();
        graph.runtime.send(graph.inputs.celsius, "5".to_owned());
        for text in ["5x", "", "-", "inf", "NaN"] {
            graph.runtime.send(graph.inputs.celsius, text.to_owned());
            assert_eq!(graph.texts(), (text, "41"));
        }
    }

    struct Ui {
        app: App,
        harness: TestHarness<Flex>,
    }

    impl Ui {
        fn new() -> Self {
            let mut runtime = Runtime::local();
            let (inputs, outputs) = runtime.build(|b| temperature_converter(&mut b.portable()));
            let (app, root) = App::new(runtime, |v| view(v, inputs, outputs));
            let harness = TestHarness::create(default_property_set(), root);
            Ui { app, harness }
        }

        fn type_into(&mut self, field: WidgetTag<Field>, text: &str) {
            self.harness.focus_on(field);
            self.harness.keyboard_type_chars(text);
            self.handle_actions();
        }

        fn handle_actions(&mut self) {
            while let Some((action, widget)) = self.harness.pop_action_erased() {
                self.app
                    .handle_action(self.harness.render_root(), widget, action);
            }
        }

        fn shows(&self, field: WidgetTag<Field>) -> String {
            self.harness.get_widget(field).text().to_string()
        }
    }

    #[test]
    fn typing_in_a_field_updates_the_other() {
        let mut ui = Ui::new();
        ui.type_into(CELSIUS, "5");
        assert_eq!(ui.shows(FAHRENHEIT), "41");
        ui.type_into(FAHRENHEIT, "0");
        assert_eq!(ui.shows(FAHRENHEIT), "410");
        assert_eq!(ui.shows(CELSIUS), "210");
    }

    #[test]
    fn typing_mid_text_keeps_the_cursor_there() {
        let mut ui = Ui::new();
        ui.type_into(CELSIUS, "1");
        ui.type_into(CELSIUS, "4");
        ui.harness
            .process_text_event(TextEvent::key_down(Key::Named(NamedKey::ArrowLeft)));
        ui.type_into(CELSIUS, "2");
        ui.type_into(CELSIUS, "3");
        assert_eq!(ui.shows(CELSIUS), "1234");
        assert_eq!(ui.shows(FAHRENHEIT), "2253.2");
    }
}
