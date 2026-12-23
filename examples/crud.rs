//! 7GUIs 5, CRUD: a list of names to filter, add to, change and delete
//! from.

use std::cell::RefCell;
use std::rc::Rc;

use masonry::core::{CollectionWidget, NewWidget, WidgetId, WidgetMut, WidgetTag};
use masonry::dpi::LogicalSize;
use masonry::properties::types::CrossAxisAlignment;
use masonry::widgets::{
    Button, Checkbox, CheckboxToggled, Flex, Label, Portal, TextArea, TextInput,
};
use masonry_winit::winit::window::Window;
use portia::*;
use portia_masonry::{Routes, View};

// --- The graph, with no GUI.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Trace)]
pub struct PersonId(u32);

#[derive(Clone, Trace)]
pub struct Person {
    id: PersonId,
    pub name: String,
    pub surname: String,
}

#[derive(Clone, Default, Trace)]
pub struct People {
    pub list: Vec<Person>,
    /// Only goes up, even when the newest person is deleted, so an id never
    /// comes to mean someone else.
    next_id: u32,
}

impl People {
    pub fn add(&mut self, name: String, surname: String) {
        let id = PersonId(self.next_id);
        self.next_id += 1;
        self.list.push(Person { id, name, surname });
    }

    fn get(&self, id: PersonId) -> Option<&Person> {
        self.list.iter().find(|person| person.id == id)
    }

    fn changed_by(&self, change: Change) -> People {
        let mut people = self.clone();
        match change {
            Change::Create(name, surname) => people.add(name, surname),
            Change::Update(id, name, surname) => {
                for person in people.list.iter_mut().filter(|person| person.id == id) {
                    person.name = name.clone();
                    person.surname = surname.clone();
                }
            }
            Change::Delete(id) => people.list.retain(|person| person.id != id),
        }
        people
    }
}

/// What to do to the list of people. The strings are a name and a surname.
enum Change {
    Create(String, String),
    Update(PersonId, String, String),
    Delete(PersonId),
}

#[derive(Clone, Copy, Trace)]
pub struct Inputs {
    /// The whole text of each field, each time someone edits it.
    filter: Input<String>,
    name: Input<String>,
    surname: Input<String>,
    /// Who to select, or `None` for nobody.
    select: Input<Option<PersonId>>,
    pub create: Input<()>,
    update: Input<()>,
    delete: Input<()>,
}

#[derive(Clone, Copy, Trace)]
pub struct Outputs {
    /// Everyone, whatever the filter.
    pub people: Cell<People>,
    pub filter: Cell<String>,
    pub name: Cell<String>,
    pub surname: Cell<String>,
    /// Who the filter lets through, and how the list shows them.
    pub visible: Cell<Visible>,
    pub selected: Cell<Option<PersonId>>,
    /// Whether there's anyone to update or delete.
    pub can_edit: Cell<bool>,
}

pub type Visible = Vec<(PersonId, String)>;

fn shows(visible: &Visible, id: PersonId) -> bool {
    visible.iter().any(|(person, _)| *person == id)
}

/// Selecting someone fills in the name fields. Whatever takes the selected
/// person out of the list, the filter, an update or a delete, clears the
/// selection for good, and clearing it empties the fields.
pub fn crud(b: &mut Portable, people_at_start: People) -> (Inputs, Outputs) {
    let (filter, filter_in) = b.input_cell(String::new());
    let (name_edits, name_in) = b.input::<String>();
    let (surname_edits, surname_in) = b.input::<String>();
    let (select, select_in) = b.input::<Option<PersonId>>();
    let (create, create_in) = b.input::<()>();
    let (update, update_in) = b.input::<()>();
    let (delete, delete_in) = b.input::<()>();

    let (people, people_loop) = b.cell_loop::<People>();
    let visible = (people, filter).lift(b, |people, prefix| {
        people
            .list
            .iter()
            .filter(|person| person.surname.starts_with(prefix.as_str()))
            .map(|person| (person.id, format!("{}, {}", person.surname, person.name)))
            .collect::<Visible>()
    });

    let (selected, selected_loop) = b.cell_loop::<Option<PersonId>>();
    let picked = select
        .snapshot(visible, |choice, visible| match choice {
            Some(id) => shows(visible, id).then_some(choice),
            None => Some(None),
        })
        .filter_map(|choice| choice);
    let hidden = visible
        .steps(b)
        .snapshot(selected, |visible, selected| {
            selected.is_some_and(|id| !shows(&visible, id))
        })
        .filter(|hidden| *hidden)
        .map(|_| None);
    let selection = picked.or_else(b, hidden).share(b);
    let next_selected = selection.hold(b, None);
    selected_loop.close(b, next_selected);

    let fields = selection
        .snapshot(people, |choice, people| {
            let person = choice.and_then(|id| people.get(id));
            person.map_or_else(Default::default, |person| {
                (person.name.clone(), person.surname.clone())
            })
        })
        .share(b);
    let name = name_edits
        .or_else(b, fields.map(|(name, _)| name))
        .hold(b, String::new());
    let surname = surname_edits
        .or_else(b, fields.map(|(_, surname)| surname))
        .hold(b, String::new());
    let full_name = (name, surname).lift(b, |name, surname| (name.clone(), surname.clone()));

    let create = create.snapshot(full_name, |(), (name, surname)| {
        Change::Create(name.clone(), surname.clone())
    });
    let update = update
        .snapshot(selected, |(), selected| *selected)
        .filter_map(|id| id)
        .snapshot(full_name, |id, (name, surname)| {
            Change::Update(id, name.clone(), surname.clone())
        });
    let delete = delete
        .snapshot(selected, |(), selected| *selected)
        .filter_map(|id| id)
        .map(Change::Delete);
    let changes = create.or_else(b, update).or_else(b, delete);

    let next_people = changes.accumulate(b, people_at_start, |change, people: &People| {
        people.changed_by(change)
    });
    people_loop.close(b, next_people);

    let can_edit = next_selected.map_cell(b, |selected| selected.is_some());
    let inputs = Inputs {
        filter: filter_in,
        name: name_in,
        surname: surname_in,
        select: select_in,
        create: create_in,
        update: update_in,
        delete: delete_in,
    };
    let outputs = Outputs {
        people,
        filter,
        name,
        surname,
        visible,
        selected,
        can_edit,
    };
    (inputs, outputs)
}

// --- The view: widgets joined to the inputs and outputs.

pub type Field = TextArea<true>;

pub const FILTER: WidgetTag<Field> = WidgetTag::named("filter");
pub const NAME: WidgetTag<Field> = WidgetTag::named("name");
pub const SURNAME: WidgetTag<Field> = WidgetTag::named("surname");
pub const LIST: WidgetTag<Flex> = WidgetTag::named("list");
pub const CREATE: WidgetTag<Button> = WidgetTag::named("create");
pub const UPDATE: WidgetTag<Button> = WidgetTag::named("update");
pub const DELETE: WidgetTag<Button> = WidgetTag::named("delete");

pub fn view(view: &mut View, inputs: Inputs, outputs: Outputs) -> NewWidget<Flex> {
    let filter = view.text_field(FILTER, outputs.filter, inputs.filter);
    let name = view.text_field(NAME, outputs.name, inputs.name);
    let surname = view.text_field(SURNAME, outputs.surname, inputs.surname);
    let list = list(view, outputs.visible, outputs.selected, inputs.select);
    let create = view.button(CREATE, "Create", inputs.create);
    let update = view.button(UPDATE, "Update", inputs.update);
    let delete = view.button(DELETE, "Delete", inputs.delete);
    let update = view.enabled_when(UPDATE, update, outputs.can_edit);
    let delete = view.enabled_when(DELETE, delete, outputs.can_edit);

    let fields = Flex::column()
        .with_fixed(labelled("Name:", name))
        .with_fixed(labelled("Surname:", surname));
    let middle = Flex::row()
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .with(NewWidget::new(Portal::new(list)), 1.0)
        .with(NewWidget::new(fields), 1.0);
    let buttons = Flex::row()
        .with_fixed(create)
        .with_fixed(update)
        .with_fixed(delete);
    NewWidget::new(
        Flex::column()
            .cross_axis_alignment(CrossAxisAlignment::Start)
            .with_fixed(labelled("Filter prefix:", filter))
            .with(NewWidget::new(middle), 1.0)
            .with_fixed(NewWidget::new(buttons)),
    )
}

fn labelled(text: &'static str, field: NewWidget<TextInput>) -> NewWidget<Flex> {
    NewWidget::new(
        Flex::row()
            .with_fixed(NewWidget::new(Label::new(text)))
            .with(field, 1.0),
    )
}

/// The rows are checkboxes, at most one of them checked, since a radio
/// button can't be turned off.
fn list(
    view: &mut View,
    visible: Cell<Visible>,
    selected: Cell<Option<PersonId>>,
    select: Input<Option<PersonId>>,
) -> NewWidget<Flex> {
    let mut rows = Rows {
        shown: Vec::new(),
        select,
        routes: view.routes(),
    };
    let mut column = Flex::column().cross_axis_alignment(CrossAxisAlignment::Start);
    for (person, text) in view.sample(visible) {
        column = column.with_fixed(rows.add(rows.shown.len(), *person, text));
    }

    // The rows are brought up to date before the selection is, so whoever is
    // selected has a row by then.
    let rows = Rc::new(RefCell::new(rows));
    let updated = rows.clone();
    view.show(visible, move |root, visible| {
        root.edit_widget_with_tag(LIST, |mut list| {
            updated.borrow_mut().update(&mut list, visible);
        });
    });
    view.show(selected, move |root, selected| {
        root.edit_widget_with_tag(LIST, |mut list| {
            rows.borrow().select(&mut list, *selected);
        });
    });
    NewWidget::new(column).with_tag(LIST)
}

/// The list's rows, in the same order as its widgets.
struct Rows {
    shown: Vec<Row>,
    select: Input<Option<PersonId>>,
    routes: Routes,
}

struct Row {
    person: PersonId,
    text: String,
    widget: WidgetId,
}

impl Rows {
    /// Makes the row for `person`, to go in the list at `index`.
    fn add(&mut self, index: usize, person: PersonId, text: &str) -> NewWidget<Checkbox> {
        let row = NewWidget::new(Checkbox::new(false, text));
        let widget = row.id();
        self.routes
            .add(&row, self.select, move |CheckboxToggled(on)| {
                Some(on.then_some(person))
            });
        let text = text.to_owned();
        self.shown.insert(
            index,
            Row {
                person,
                text,
                widget,
            },
        );
        row
    }

    /// Changes only the rows that differ, so the rest keep their focus and
    /// selection. People stay in the order they were created, so rows never
    /// swap.
    fn update(&mut self, list: &mut WidgetMut<'_, Flex>, visible: &Visible) {
        for index in (0..self.shown.len()).rev() {
            if !shows(visible, self.shown[index].person) {
                let row = self.shown.remove(index);
                self.routes.remove(row.widget);
                Flex::remove(list, index);
            }
        }
        for (index, (person, text)) in visible.iter().enumerate() {
            match self.shown.get_mut(index) {
                Some(row) if row.person == *person => {
                    if row.text != *text {
                        row.text = text.clone();
                        let mut button = Flex::get_mut(list, index);
                        Checkbox::set_text(&mut button.downcast(), text.as_str().into());
                    }
                }
                _ => {
                    let button = self.add(index, *person, text);
                    Flex::insert_fixed(list, index, button);
                }
            }
        }
    }

    fn select(&self, list: &mut WidgetMut<'_, Flex>, selected: Option<PersonId>) {
        for (index, row) in self.shown.iter().enumerate() {
            let mut button = Flex::get_mut(list, index);
            Checkbox::set_checked(&mut button.downcast(), selected == Some(row.person));
        }
    }
}

/// The people in the 7GUIs task's own picture.
fn example_people() -> People {
    let mut people = People::default();
    for (name, surname) in [("Hans", "Emil"), ("Max", "Mustermann"), ("Roman", "Tisch")] {
        people.add(name.to_owned(), surname.to_owned());
    }
    people
}

fn main() {
    let window = Window::default_attributes()
        .with_title("CRUD")
        .with_inner_size(LogicalSize::new(520.0, 320.0));
    portia_masonry::run(window, |b| crud(b, example_people()), view)
        .expect("the event loop runs until the window closes");
}

#[cfg(test)]
mod tests {
    use masonry::accesskit::Toggled;
    use masonry::core::keyboard::{Key, NamedKey};
    use masonry::core::{PointerButton, TextEvent};
    use masonry::theme::default_property_set;
    use masonry_testing::TestHarness;
    use portia_masonry::App;

    use super::*;

    const EMIL: PersonId = PersonId(0);
    const MUSTERMANN: PersonId = PersonId(1);

    struct Graph {
        runtime: Runtime,
        inputs: Inputs,
        outputs: Outputs,
    }

    impl Graph {
        fn new() -> Self {
            let mut runtime = Runtime::local();
            runtime.set_collect_after_every_unit(true);
            let (inputs, outputs) = runtime.build(|b| crud(&mut b.portable(), example_people()));
            Graph {
                runtime,
                inputs,
                outputs,
            }
        }

        fn type_name(&mut self, name: &str, surname: &str) {
            self.runtime.send(self.inputs.name, name.to_owned());
            self.runtime.send(self.inputs.surname, surname.to_owned());
        }

        fn filter(&mut self, prefix: &str) {
            self.runtime.send(self.inputs.filter, prefix.to_owned());
        }

        fn visible(&self) -> Vec<&str> {
            let visible = self.runtime.sample(self.outputs.visible);
            visible.iter().map(|(_, text)| text.as_str()).collect()
        }

        fn selected(&self) -> Option<PersonId> {
            let selected = *self.runtime.sample(self.outputs.selected);
            assert_eq!(
                *self.runtime.sample(self.outputs.can_edit),
                selected.is_some()
            );
            selected
        }

        fn name(&self) -> (&str, &str) {
            (
                self.runtime.sample(self.outputs.name),
                self.runtime.sample(self.outputs.surname),
            )
        }
    }

    #[test]
    fn the_filter_matches_the_start_of_the_surname() {
        let mut graph = Graph::new();
        assert_eq!(
            graph.visible(),
            ["Emil, Hans", "Mustermann, Max", "Tisch, Roman"]
        );
        graph.filter("M");
        assert_eq!(graph.visible(), ["Mustermann, Max"]);
        graph.filter("Ma");
        assert!(graph.visible().is_empty());
        graph.filter("");
        assert_eq!(graph.visible().len(), 3);
    }

    #[test]
    fn create_adds_the_typed_name() {
        let mut graph = Graph::new();
        graph.type_name("Ada", "Lovelace");
        graph.runtime.send(graph.inputs.create, ());
        assert_eq!(graph.visible().last(), Some(&"Lovelace, Ada"));
        assert_eq!(graph.selected(), None);
    }

    #[test]
    fn update_changes_only_the_selected_person() {
        let mut graph = Graph::new();
        graph.runtime.send(graph.inputs.select, Some(MUSTERMANN));
        assert_eq!(graph.name(), ("Max", "Mustermann"));
        graph.type_name("Erika", "Mustermann");
        graph.runtime.send(graph.inputs.update, ());
        assert_eq!(
            graph.visible(),
            ["Emil, Hans", "Mustermann, Erika", "Tisch, Roman"]
        );
        assert_eq!(graph.selected(), Some(MUSTERMANN));
    }

    #[test]
    fn delete_removes_the_selected_person_and_never_reuses_their_id() {
        let mut graph = Graph::new();
        let tisch = PersonId(2);
        graph.runtime.send(graph.inputs.select, Some(tisch));
        graph.runtime.send(graph.inputs.delete, ());
        assert_eq!(graph.visible(), ["Emil, Hans", "Mustermann, Max"]);
        assert_eq!(graph.selected(), None);
        graph.runtime.send(graph.inputs.create, ());
        graph.runtime.send(graph.inputs.select, Some(tisch));
        assert_eq!(graph.selected(), None);
    }

    #[test]
    fn update_and_delete_do_nothing_with_nobody_selected() {
        let mut graph = Graph::new();
        graph.type_name("Ada", "Lovelace");
        graph.runtime.send(graph.inputs.update, ());
        graph.runtime.send(graph.inputs.delete, ());
        assert_eq!(
            graph.visible(),
            ["Emil, Hans", "Mustermann, Max", "Tisch, Roman"]
        );
    }

    #[test]
    fn deselecting_empties_the_name_fields() {
        let mut graph = Graph::new();
        graph.runtime.send(graph.inputs.select, Some(EMIL));
        graph.runtime.send(graph.inputs.select, None);
        assert_eq!(graph.selected(), None);
        assert_eq!(graph.name(), ("", ""));
    }

    #[test]
    fn filtering_out_the_selected_person_clears_the_selection_for_good() {
        let mut graph = Graph::new();
        graph.runtime.send(graph.inputs.select, Some(EMIL));
        graph.filter("E");
        assert_eq!(graph.selected(), Some(EMIL));
        graph.filter("M");
        assert_eq!(graph.selected(), None);
        assert_eq!(graph.name(), ("", ""));
        graph.filter("");
        assert_eq!(graph.selected(), None);
    }

    #[test]
    fn updating_someone_out_of_the_filter_clears_the_selection() {
        let mut graph = Graph::new();
        graph.filter("E");
        graph.runtime.send(graph.inputs.select, Some(EMIL));
        graph.type_name("Hans", "Zimmer");
        graph.runtime.send(graph.inputs.update, ());
        assert!(graph.visible().is_empty());
        assert_eq!(graph.selected(), None);
    }

    struct Ui {
        app: App,
        io: Io,
        inputs: Inputs,
        harness: TestHarness<Flex>,
    }

    impl Ui {
        fn new() -> Self {
            let mut runtime = Runtime::local();
            let (inputs, outputs) = runtime.build(|b| crud(&mut b.portable(), example_people()));
            let io = runtime.io();
            let (app, root) = App::new(runtime, |v| view(v, inputs, outputs));
            let harness = TestHarness::create_with_size(default_property_set(), root, (520, 320));
            Ui {
                app,
                harness,
                io,
                inputs,
            }
        }

        fn handle_actions(&mut self) {
            while let Some((action, widget)) = self.harness.pop_action_erased() {
                self.app
                    .handle_action(self.harness.render_root(), widget, action);
            }
        }

        fn type_into(&mut self, field: WidgetTag<Field>, text: &str) {
            self.harness.focus_on(field);
            for c in text.chars() {
                self.harness.keyboard_type_chars(&c.to_string());
                self.handle_actions();
            }
        }

        fn click(&mut self, button: WidgetTag<Button>) {
            self.harness
                .mouse_click_on(button, Some(PointerButton::Primary));
            self.handle_actions();
        }

        fn click_row(&mut self, index: usize) {
            let row = self.harness.get_widget(LIST).children()[index].id();
            let row = self.harness.make_dyn_tag_for_widget(row);
            self.harness
                .mouse_click_on(row, Some(PointerButton::Primary));
            self.handle_actions();
        }

        /// The text of each row's label, with a star on a selected row.
        fn rows(&mut self) -> Vec<String> {
            self.harness.redraw();
            let rows = self.harness.get_widget(LIST).children();
            let mut shown = Vec::new();
            for row in rows {
                let label = row.children()[0].downcast::<Label>().unwrap();
                shown.push((row.id(), label.text().to_string()));
            }
            let mut texts = Vec::new();
            for (id, mut text) in shown {
                let tag = self.harness.make_dyn_tag_for_widget(id);
                if self.harness.access_node(tag).unwrap().toggled() == Some(Toggled::True) {
                    text.push('*');
                }
                texts.push(text);
            }
            texts
        }

        fn is_disabled(&self, button: WidgetTag<Button>) -> bool {
            self.harness.get_widget(button).ctx().is_disabled()
        }
    }

    #[test]
    fn the_list_follows_the_filter_and_every_change() {
        let mut ui = Ui::new();
        assert_eq!(ui.rows(), ["Emil, Hans", "Mustermann, Max", "Tisch, Roman"]);

        ui.click_row(1);
        assert_eq!(
            ui.rows(),
            ["Emil, Hans", "Mustermann, Max*", "Tisch, Roman"]
        );
        ui.type_into(NAME, "i");
        ui.click(UPDATE);
        assert_eq!(
            ui.rows(),
            ["Emil, Hans", "Mustermann, Maxi*", "Tisch, Roman"]
        );

        ui.type_into(FILTER, "T");
        assert_eq!(ui.rows(), ["Tisch, Roman"]);
        ui.click_row(0);
        ui.click(DELETE);
        assert!(ui.rows().is_empty());
        assert_eq!(&*ui.harness.get_widget(NAME).text().to_string(), "");
        ui.type_into(NAME, "Roman");
        ui.type_into(SURNAME, "Tisch");
        ui.click(CREATE);
        assert_eq!(ui.rows(), ["Tisch, Roman"]);
    }

    #[test]
    fn rows_come_back_in_place_and_still_select() {
        let mut ui = Ui::new();
        ui.type_into(FILTER, "M");
        assert_eq!(ui.rows(), ["Mustermann, Max"]);
        ui.harness
            .process_text_event(TextEvent::key_down(Key::Named(NamedKey::Backspace)));
        ui.handle_actions();
        assert_eq!(ui.rows(), ["Emil, Hans", "Mustermann, Max", "Tisch, Roman"]);
        ui.click_row(0);
        ui.click_row(2);
        assert_eq!(
            ui.rows(),
            ["Emil, Hans", "Mustermann, Max", "Tisch, Roman*"]
        );
    }

    #[test]
    fn clicking_the_selected_row_deselects_it() {
        let mut ui = Ui::new();
        ui.click_row(1);
        ui.click_row(1);
        assert_eq!(ui.rows(), ["Emil, Hans", "Mustermann, Max", "Tisch, Roman"]);
        assert!(ui.is_disabled(DELETE));
    }

    #[test]
    fn a_selection_from_outside_the_gui_moves_the_highlight() {
        let mut ui = Ui::new();
        ui.click_row(0);
        ui.io.send(ui.inputs.select, Some(MUSTERMANN)).unwrap();
        ui.app.settle(ui.harness.render_root());
        assert_eq!(
            ui.rows(),
            ["Emil, Hans", "Mustermann, Max*", "Tisch, Roman"]
        );
    }

    #[test]
    fn update_and_delete_are_enabled_while_someone_is_selected() {
        let mut ui = Ui::new();
        assert!(ui.is_disabled(UPDATE) && ui.is_disabled(DELETE));
        assert!(!ui.is_disabled(CREATE));
        ui.click_row(0);
        assert!(!ui.is_disabled(UPDATE) && !ui.is_disabled(DELETE));
        ui.type_into(FILTER, "M");
        assert!(ui.is_disabled(UPDATE) && ui.is_disabled(DELETE));
    }
}
