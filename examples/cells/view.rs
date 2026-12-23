//! The view: a formula bar over a grid of [`CellWidget`]s.

use masonry::core::{NewWidget, WidgetTag};
use masonry::layout::Length;
use masonry::properties::Gap;
use masonry::properties::types::CrossAxisAlignment;
use masonry::widgets::{Flex, Label, Portal, SizedBox, TextAction, TextArea};
use portia_masonry::View;

use crate::formula::CellId;
use crate::sheet::Size;
use crate::spreadsheet::{Inputs, Outputs, Typed};
use crate::widget::{self, CellPress, CellWidget};

pub const BAR: WidgetTag<TextArea<true>> = WidgetTag::named("bar");
pub const SELECTED: WidgetTag<Label> = WidgetTag::named("selected");

/// A tag for each cell, in the order [`Size::index`] gives.
pub type CellTags = Vec<WidgetTag<CellWidget>>;

pub fn cell_tags(size: Size) -> CellTags {
    size.ids().map(|_| WidgetTag::unique()).collect()
}

pub fn view(
    view: &mut View,
    size: Size,
    tags: CellTags,
    inputs: Inputs,
    outputs: Outputs,
) -> NewWidget<Flex> {
    let selected = view.label(SELECTED, outputs.selected, |id| id.to_string());
    let bar = view.text_field_with(BAR, outputs.bar, inputs.bar, |action| {
        Some(match action {
            TextAction::Changed(text) => Typed::Text(text),
            TextAction::Entered(_) => Typed::Commit,
            TextAction::Cancelled => Typed::Cancel,
        })
    });
    let bar = Flex::row().with_fixed(sized(selected)).with(bar, 1.0);

    let mut headings = Flex::row().with_fixed(heading(String::new()));
    for column in 0..size.columns {
        let name = CellId { column, row: 0 }.to_string();
        headings = headings.with_fixed(heading(name[..1].to_owned()));
    }
    let mut rows = Flex::column()
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .with_fixed(closed_up(headings));
    for number in 0..size.rows {
        let mut cells = Flex::row().with_fixed(heading(number.to_string()));
        for column in 0..size.columns {
            let id = CellId {
                column,
                row: number,
            };
            cells = cells.with_fixed(cell(view, size, &tags, id, inputs, &outputs));
        }
        rows = rows.with_fixed(closed_up(cells));
    }

    let mut last = *view.sample(outputs.selected);
    view.show(outputs.selected, move |root, id| {
        for (id, selected) in [(last, false), (*id, true)] {
            let tag = tags[size
                .index(id)
                .expect("only cells in the sheet are selected")];
            root.edit_widget_with_tag(tag, |mut cell| {
                CellWidget::set_selected(&mut cell, selected);
            });
        }
        last = *id;
        // So that you can click a cell and type.
        let bar = root.get_widget_with_tag(BAR).map(|bar| bar.id());
        root.focus_on(bar);
    });

    NewWidget::new(
        Flex::column()
            .cross_axis_alignment(CrossAxisAlignment::Start)
            .with_fixed(NewWidget::new(bar))
            .with(NewWidget::new(Portal::new(closed_up(rows))), 1.0),
    )
}

fn cell(
    view: &mut View,
    size: Size,
    tags: &CellTags,
    id: CellId,
    inputs: Inputs,
    outputs: &Outputs,
) -> NewWidget<CellWidget> {
    let index = size
        .index(id)
        .expect("the view only makes cells in the sheet");
    let (tag, value) = (tags[index], outputs.cells[index].value);
    let selected = *view.sample(outputs.selected) == id;
    let text = view.sample(value).to_string();
    let cell = NewWidget::new(CellWidget::new(text, selected)).with_tag(tag);
    view.route(&cell, inputs.select, move |CellPress| Some(id));
    view.show_in(tag, value, |cell, value| {
        CellWidget::set_text(cell, value.to_string());
    });
    cell
}

fn heading(text: String) -> NewWidget<SizedBox> {
    sized(NewWidget::new(Label::new(text)))
}

/// The label in a box as big as a cell.
fn sized(label: NewWidget<Label>) -> NewWidget<SizedBox> {
    NewWidget::new(SizedBox::new(label).size(widget::WIDTH, widget::HEIGHT))
}

/// With no gaps between its children.
fn closed_up(flex: Flex) -> NewWidget<Flex> {
    NewWidget::new(flex).with_props(Gap::new(Length::ZERO))
}

#[cfg(test)]
mod tests {
    use masonry::core::keyboard::{Key, NamedKey};
    use masonry::core::{PointerButton, TextEvent};
    use masonry::theme::default_property_set;
    use masonry_testing::TestHarness;
    use portia::Runtime;
    use portia_masonry::App;

    use super::*;
    use crate::spreadsheet::spreadsheet;

    struct Ui {
        app: App,
        harness: TestHarness<Flex>,
        size: Size,
        tags: CellTags,
    }

    impl Ui {
        fn new() -> Self {
            let size = Size {
                columns: 3,
                rows: 4,
            };
            let mut runtime = Runtime::local();
            let (inputs, outputs) = runtime.build(|b| spreadsheet(&mut b.portable(), size));
            let tags = cell_tags(size);
            let (app, root) = App::new(runtime, |v| view(v, size, tags.clone(), inputs, outputs));
            let harness = TestHarness::create_with_size(default_property_set(), root, (400, 200));
            Ui {
                app,
                harness,
                size,
                tags,
            }
        }

        fn handle_actions(&mut self) {
            while let Some((action, widget)) = self.harness.pop_action_erased() {
                self.app
                    .handle_action(self.harness.render_root(), widget, action);
            }
        }

        fn tag(&self, name: &str) -> WidgetTag<CellWidget> {
            self.tags[self.size.index(CellId::parse(name).unwrap()).unwrap()]
        }

        fn click(&mut self, name: &str) {
            let tag = self.tag(name);
            self.harness
                .mouse_click_on(tag, Some(PointerButton::Primary));
            self.handle_actions();
        }

        /// Types into whatever has the focus.
        fn type_text(&mut self, text: &str) {
            for c in text.chars() {
                self.harness.keyboard_type_chars(&c.to_string());
                self.handle_actions();
            }
        }

        fn press(&mut self, key: NamedKey) {
            self.harness
                .process_text_event(TextEvent::key_down(Key::Named(key)));
            self.handle_actions();
        }

        fn shows(&self, name: &str) -> String {
            let label = self.harness.get_widget(self.tag(name)).children()[0];
            label.downcast::<Label>().unwrap().text().to_string()
        }

        /// The selected cell and its text, as the top of the window has them.
        fn bar(&self) -> (String, String) {
            (
                self.harness.get_widget(SELECTED).text().to_string(),
                self.harness.get_widget(BAR).text().to_string(),
            )
        }

        fn highlighted(&mut self) -> Vec<String> {
            self.harness.redraw();
            let is_selected = |tag| self.harness.access_node(tag).unwrap().is_selected();
            let ids = self.size.ids().zip(&self.tags);
            ids.filter(|(_, tag)| is_selected(**tag) == Some(true))
                .map(|(id, _)| id.to_string())
                .collect()
        }
    }

    #[test]
    fn clicking_a_cell_and_typing_fills_it_in() {
        let mut ui = Ui::new();
        ui.click("A1");
        ui.type_text("5");
        ui.press(NamedKey::Enter);
        assert_eq!(ui.shows("A1"), "5");
        ui.click("B2");
        ui.type_text("=A1*2");
        assert_eq!(ui.shows("B2"), "");
        ui.click("A1");
        assert_eq!(ui.shows("B2"), "10");
        ui.type_text("0");
        ui.press(NamedKey::Enter);
        assert_eq!(
            (ui.shows("A1"), ui.shows("B2")),
            ("50".into(), "100".into())
        );
    }

    #[test]
    fn the_bar_and_the_highlight_follow_the_selection() {
        let mut ui = Ui::new();
        assert_eq!(ui.highlighted(), ["A0"]);
        ui.click("C3");
        ui.type_text("=1/0");
        ui.press(NamedKey::Enter);
        assert_eq!(ui.bar(), ("C3".into(), "=1/0".into()));
        assert_eq!(ui.shows("C3"), "#DIV/0");
        ui.click("B0");
        assert_eq!(ui.bar(), ("B0".into(), "".into()));
        assert_eq!(ui.highlighted(), ["B0"]);
    }

    #[test]
    fn escape_undoes_what_was_typed() {
        let mut ui = Ui::new();
        ui.click("A0");
        ui.type_text("5");
        ui.press(NamedKey::Enter);
        ui.type_text("6");
        ui.press(NamedKey::Escape);
        assert_eq!(ui.bar(), ("A0".into(), "5".into()));
        assert_eq!(ui.shows("A0"), "5");
    }
}
