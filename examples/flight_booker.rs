//! 7GUIs 3, Flight Booker: one date or two, and a button that's enabled only
//! while they make sense.

use std::fmt;

use masonry::core::{NewWidget, WidgetTag};
use masonry::dpi::LogicalSize;
use masonry::peniko::Color;
use masonry::properties::Background;
use masonry::properties::types::CrossAxisAlignment;
use masonry::widgets::{Button, Flex, Label, SelectionChanged, Selector, TextArea, TextInput};
use masonry_winit::winit::error::EventLoopError;
use masonry_winit::winit::window::Window;
use portia::*;
use portia_masonry::View;

// --- The graph, with no GUI.

/// A day that's in the calendar. The field order makes earlier days less.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Trace)]
struct Date {
    year: u32,
    month: u32,
    day: u32,
}

impl Date {
    /// Reads a date such as `27.03.2014`.
    fn parse(text: &str) -> Option<Date> {
        let mut parts = text.trim().split('.');
        let mut number = |longest| {
            let part = parts.next()?;
            let digits = part.bytes().all(|byte| byte.is_ascii_digit());
            (digits && part.len() <= longest)
                .then(|| part.parse().ok())
                .flatten()
        };
        let (day, month, year) = (number(2)?, number(2)?, number(4)?);
        let is_date = year > 0
            && (1..=12).contains(&month)
            && (1..=days_in(month, year)).contains(&day)
            && parts.next().is_none();
        is_date.then_some(Date { year, month, day })
    }
}

fn days_in(month: u32, year: u32) -> u32 {
    let is_leap = year.is_multiple_of(4) && !year.is_multiple_of(100) || year.is_multiple_of(400);
    match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}.{:02}.{:04}", self.day, self.month, self.year)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Trace)]
enum Kind {
    OneWay,
    Return,
}

#[derive(Clone, Copy, Trace)]
struct Inputs {
    kind: Input<Kind>,
    /// The whole text of each field, each time someone edits it.
    departure: Input<String>,
    homecoming: Input<String>,
    book: Input<()>,
}

#[derive(Clone, Copy, Trace)]
struct Outputs {
    kind: Cell<Kind>,
    departure: Field,
    homecoming: Field,
    can_book: Cell<bool>,
    /// What was booked, until something changes.
    message: Cell<String>,
}

#[derive(Clone, Copy, Trace)]
struct Field {
    text: Cell<String>,
    enabled: Cell<bool>,
    /// It's enabled, and isn't a date.
    wrong: Cell<bool>,
}

/// A flight that can be booked.
#[derive(Clone, Copy, Debug, PartialEq, Trace)]
enum Flight {
    OneWay(Date),
    Return(Date, Date),
}

impl fmt::Display for Flight {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Flight::OneWay(date) => write!(f, "a one-way flight on {date}"),
            Flight::Return(out, back) => write!(f, "a return flight, {out} to {back}"),
        }
    }
}

fn flight_booker(b: &mut Portable, start: Date) -> (Inputs, Outputs) {
    let (kind, kind_in) = b.input_cell(Kind::OneWay);
    let (departure, departure_in) = b.input_cell(start.to_string());
    let (homecoming, homecoming_in) = b.input_cell(start.to_string());
    let (book, book_in) = b.input::<()>();

    let out = departure.map_cell(b, |text| Date::parse(text));
    let back = homecoming.map_cell(b, |text| Date::parse(text));
    // `None` while the form doesn't make sense.
    let flight = (kind, out, back).lift(b, |kind, out, back| match kind {
        Kind::OneWay => out.map(Flight::OneWay),
        Kind::Return => out
            .zip(*back)
            .filter(|(out, back)| out <= back)
            .map(|(out, back)| Flight::Return(out, back)),
    });

    let booked = book
        .snapshot(flight, |(), flight| *flight)
        .filter_map(|flight| flight)
        .map(|flight| format!("You've booked {flight}."));
    let form = (kind, departure, homecoming).lift(b, |_, _, _| ());
    let edited = form.steps(b);
    let message = booked
        .or_else(b, edited.map(|()| String::new()))
        .hold(b, String::new());

    let is_return = kind.map_cell(b, |kind| *kind == Kind::Return);
    let departure = Field {
        text: departure,
        enabled: b.constant(true),
        wrong: out.map_cell(b, |date| date.is_none()).calm(b),
    };
    let homecoming = Field {
        text: homecoming,
        enabled: is_return.calm(b),
        wrong: (is_return, back)
            .lift(b, |is_return, date| *is_return && date.is_none())
            .calm(b),
    };
    let inputs = Inputs {
        kind: kind_in,
        departure: departure_in,
        homecoming: homecoming_in,
        book: book_in,
    };
    let outputs = Outputs {
        kind,
        departure,
        homecoming,
        can_book: flight.map_cell(b, |flight| flight.is_some()).calm(b),
        message,
    };
    (inputs, outputs)
}

// --- The view: widgets joined to the inputs and outputs.

const KIND: WidgetTag<Selector> = WidgetTag::named("kind");
const DEPARTURE: FieldTags = FieldTags {
    text: WidgetTag::named("departure text"),
    field: WidgetTag::named("departure"),
};
const HOMECOMING: FieldTags = FieldTags {
    text: WidgetTag::named("homecoming text"),
    field: WidgetTag::named("homecoming"),
};
const BOOK: WidgetTag<Button> = WidgetTag::named("book");
const MESSAGE: WidgetTag<Label> = WidgetTag::named("message");

#[derive(Clone, Copy)]
struct FieldTags {
    text: WidgetTag<TextArea<true>>,
    field: WidgetTag<TextInput>,
}

/// In the order the selector lists them.
const KINDS: [(Kind, &str); 2] = [
    (Kind::OneWay, "One-way flight"),
    (Kind::Return, "Return flight"),
];

const WRONG: Color = Color::from_rgb8(0x8b, 0x1e, 0x1e);

fn view(view: &mut View, inputs: Inputs, outputs: Outputs) -> NewWidget<Flex> {
    let position = |kind: Kind| KINDS.iter().position(|(other, _)| *other == kind);
    let names = KINDS.map(|(_, name)| name.to_owned()).to_vec();
    let chosen = position(*view.sample(outputs.kind)).unwrap_or(0);
    let kind = NewWidget::new(Selector::new(names).with_selected_option(chosen)).with_tag(KIND);
    view.route(&kind, inputs.kind, |chosen: SelectionChanged| {
        KINDS.get(chosen.index).map(|(kind, _)| *kind)
    });
    view.show_in(KIND, outputs.kind, move |selector, kind| {
        Selector::select_option(selector, position(*kind).unwrap_or(0));
    });

    let departure = date_field(view, DEPARTURE, outputs.departure, inputs.departure);
    let homecoming = date_field(view, HOMECOMING, outputs.homecoming, inputs.homecoming);
    let book = view.button(BOOK, "Book", inputs.book);
    let book = view.enabled_when(BOOK, book, outputs.can_book);
    let message = view.label(MESSAGE, outputs.message, String::clone);
    NewWidget::new(
        Flex::column()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_fixed(kind)
            .with_fixed(departure)
            .with_fixed(homecoming)
            .with_fixed(book)
            .with_fixed(message),
    )
}

/// A text field that turns red when what's in it is wrong.
fn date_field(
    view: &mut View,
    tags: FieldTags,
    field: Field,
    edit: Input<String>,
) -> NewWidget<TextInput> {
    let input = view.text_field(tags.text, field.text, edit);
    let input = view.enabled_when(tags.field, input, field.enabled);
    view.show_in(tags.field, field.wrong, |input, wrong| {
        if *wrong {
            input.insert_prop(Background::Color(WRONG));
        } else {
            input.remove_prop::<Background>();
        }
    });
    if *view.sample(field.wrong) {
        return input.with_props(Background::Color(WRONG));
    }
    input
}

fn main() -> Result<(), EventLoopError> {
    let window = Window::default_attributes()
        .with_title("Flight Booker")
        .with_inner_size(LogicalSize::new(360.0, 220.0));
    let start = Date {
        year: 2014,
        month: 3,
        day: 27,
    };
    portia_masonry::run(window, |b| flight_booker(b, start), view)
}

#[cfg(test)]
mod tests {
    use masonry::core::{FromDynWidget, PointerButton, Widget};
    use masonry::kurbo::Point;
    use masonry::theme::default_property_set;
    use masonry_testing::TestHarness;
    use portia_masonry::App;

    use super::*;

    fn date(text: &str) -> Date {
        Date::parse(text).unwrap()
    }

    #[test]
    fn only_days_in_the_calendar_are_dates() {
        for text in [
            "27.03.2014",
            "1.1.1",
            "29.02.2024",
            "29.2.2000",
            " 31.12.9999 ",
        ] {
            assert!(Date::parse(text).is_some(), "{text}");
        }
        for text in [
            "",
            "27.03",
            "27.03.2014.",
            "27.03.2014.1",
            "0.1.2014",
            "1.0.2014",
            "1.13.2014",
            "31.04.2014",
            "29.02.2023",
            "29.02.1900",
            "1.1.0",
            "+1.1.2014",
            "001.1.2014",
            "1.1.20144",
            "27/03/2014",
            "a.b.c",
        ] {
            assert_eq!(Date::parse(text), None, "{text}");
        }
        assert!(date("31.12.2013") < date("01.01.2014"));
        assert!(date("28.02.2014") < date("01.03.2014"));
    }

    struct Form {
        runtime: Runtime,
        inputs: Inputs,
        outputs: Outputs,
    }

    impl Form {
        fn new() -> Self {
            let mut runtime = Runtime::local();
            runtime.set_collect_after_every_unit(true);
            let (inputs, outputs) =
                runtime.build(|b| flight_booker(&mut b.portable(), date("27.03.2014")));
            Form {
                runtime,
                inputs,
                outputs,
            }
        }

        fn returning(departure: &str, homecoming: &str) -> Self {
            let mut form = Form::new();
            let inputs = form.inputs;
            form.runtime.send(inputs.kind, Kind::Return);
            form.runtime.send(inputs.departure, departure.to_owned());
            form.runtime.send(inputs.homecoming, homecoming.to_owned());
            form
        }

        fn is(&self, cell: Cell<bool>) -> bool {
            *self.runtime.sample(cell)
        }

        /// Whether each field is marked wrong, and whether it can be booked.
        fn state(&self) -> (bool, bool, bool) {
            let outputs = self.outputs;
            (
                self.is(outputs.departure.wrong),
                self.is(outputs.homecoming.wrong),
                self.is(outputs.can_book),
            )
        }

        fn book(&mut self) -> &str {
            self.runtime.send(self.inputs.book, ());
            self.runtime.sample(self.outputs.message)
        }
    }

    #[test]
    fn it_starts_as_a_one_way_flight_that_can_be_booked() {
        let mut form = Form::new();
        assert_eq!(form.state(), (false, false, true));
        assert!(!form.is(form.outputs.homecoming.enabled));
        assert_eq!(form.book(), "You've booked a one-way flight on 27.03.2014.");
    }

    #[test]
    fn a_return_cannot_be_before_the_departure() {
        for (homecoming, can_book) in [
            ("26.03.2014", false),
            ("27.03.2014", true),
            ("28.03.2014", true),
        ] {
            let form = Form::returning("27.03.2014", homecoming);
            assert_eq!(form.state(), (false, false, can_book), "{homecoming}");
        }
        let mut form = Form::returning("27.03.2014", "01.04.2014");
        assert_eq!(
            form.book(),
            "You've booked a return flight, 27.03.2014 to 01.04.2014."
        );
    }

    #[test]
    fn a_field_that_is_not_a_date_is_wrong_only_while_it_counts() {
        let mut form = Form::returning("27.03", "x");
        assert_eq!(form.state(), (true, true, false));
        assert_eq!(form.book(), "");
        form.runtime.send(form.inputs.kind, Kind::OneWay);
        assert_eq!(form.state(), (true, false, false));
        let departure = "27.03.2014".to_owned();
        form.runtime.send(form.inputs.departure, departure);
        assert_eq!(form.state(), (false, false, true));
    }

    #[test]
    fn the_message_goes_when_the_form_changes() {
        let mut form = Form::new();
        assert!(!form.book().is_empty());
        form.runtime.send(form.inputs.kind, Kind::Return);
        assert_eq!(form.runtime.sample(form.outputs.message), "");
    }

    struct Ui {
        app: App,
        harness: TestHarness<Flex>,
    }

    impl Ui {
        fn new() -> Self {
            let mut runtime = Runtime::local();
            let (inputs, outputs) =
                runtime.build(|b| flight_booker(&mut b.portable(), date("27.03.2014")));
            let (app, root) = App::new(runtime, |v| view(v, inputs, outputs));
            let harness = TestHarness::create_with_size(default_property_set(), root, (360, 220));
            Ui { app, harness }
        }

        fn handle_actions(&mut self) {
            while let Some((action, widget)) = self.harness.pop_action_erased() {
                self.app
                    .handle_action(self.harness.render_root(), widget, action);
            }
        }

        fn click_at(&mut self, at: Point) {
            self.harness.mouse_move(at);
            self.harness
                .mouse_button_press(Some(PointerButton::Primary));
            self.harness
                .mouse_button_release(Some(PointerButton::Primary));
            self.handle_actions();
        }

        fn click<W: Widget + FromDynWidget>(&mut self, tag: WidgetTag<W>) {
            let widget = self.harness.get_widget(tag);
            let at = widget.ctx().border_box().center();
            let at = widget.ctx().to_window(at);
            self.click_at(at);
        }

        /// Opens the selector and picks from its menu, which is in a layer
        /// of its own.
        fn choose(&mut self, name: &str) {
            self.click(KIND);
            let menu = self.harness.render_root().get_subwindow_root(1);
            let item = menu
                .children()
                .into_iter()
                .find(|item| {
                    let label = item.children()[0].downcast::<Label>();
                    label.is_some_and(|label| &**label.text() == name)
                })
                .expect("the menu has that name");
            let at = item.ctx().to_window(item.ctx().border_box().center());
            self.click_at(at);
        }

        fn type_into(&mut self, tags: FieldTags, text: &str) {
            self.harness.focus_on(tags.text);
            self.harness.edit_widget(tags.text, |mut area| {
                let old = area.widget.text().to_string();
                TextArea::select_text(&mut area, &old);
            });
            self.harness.keyboard_type_chars(text);
            self.handle_actions();
        }

        fn is_red(&self, tags: FieldTags) -> bool {
            *self.harness.get_widget(tags.field).get_prop::<Background>()
                == Background::Color(WRONG)
        }

        fn is_disabled<W: Widget + FromDynWidget>(&self, tag: WidgetTag<W>) -> bool {
            self.harness.get_widget(tag).ctx().is_disabled()
        }
    }

    #[test]
    fn a_return_flight_can_be_booked_with_the_widgets() {
        let mut ui = Ui::new();
        assert!(ui.is_disabled(HOMECOMING.field));
        ui.choose("Return flight");
        assert!(!ui.is_disabled(HOMECOMING.field));

        ui.type_into(HOMECOMING, "1");
        assert!(ui.is_red(HOMECOMING) && !ui.is_red(DEPARTURE));
        assert!(ui.is_disabled(BOOK));
        ui.type_into(HOMECOMING, "01.04.2014");
        assert!(!ui.is_red(HOMECOMING) && !ui.is_disabled(BOOK));

        ui.click(BOOK);
        let message = ui.harness.get_widget(MESSAGE).text().to_string();
        assert_eq!(
            message,
            "You've booked a return flight, 27.03.2014 to 01.04.2014."
        );
    }
}
