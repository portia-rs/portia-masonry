use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use masonry::app::RenderRoot;
use masonry::core::{ErasedAction, FromDynWidget, NewWidget, Widget, WidgetId, WidgetTag};
use masonry::widgets::{Button, ButtonPress, Label, TextAction, TextArea, TextInput};
use portia::{Cell, CellRef, Input, Io, Listener, RemoteIo, Runtime};

use crate::app::{Stale, Update};

type Route = Rc<dyn Fn(&mut Runtime, ErasedAction)>;

/// What a view is built with: it joins widgets to the graph's inputs and
/// outputs.
pub struct View<'a> {
    runtime: &'a mut Runtime,
    routes: Routes,
    updates: Vec<Update>,
    stale: Stale,
    listeners: Vec<Listener>,
}

impl<'a> View<'a> {
    pub(crate) fn new(runtime: &'a mut Runtime) -> Self {
        View {
            runtime,
            routes: Routes::default(),
            updates: Vec::new(),
            stale: Stale::default(),
            listeners: Vec::new(),
        }
    }

    pub(crate) fn into_parts(self) -> (Routes, Vec<Update>, Stale, Vec<Listener>) {
        (self.routes, self.updates, self.stale, self.listeners)
    }

    /// The cell's value now, to build a widget with.
    pub fn sample<C: CellRef>(&self, cell: C) -> &C::Value {
        self.runtime.sample(cell)
    }

    /// Runs `update` with the cell's value whenever it has stepped.
    ///
    /// It doesn't run for the value the cell has now, which
    /// [`sample`](View::sample) gives. If the cell steps several times before
    /// the widgets are next updated, `update` runs once, with the last value.
    /// Updates that are due together run in the order they were shown.
    pub fn show<C: CellRef>(
        &mut self,
        cell: C,
        mut update: impl FnMut(&mut RenderRoot, &C::Value) + 'static,
    ) {
        let index = self.updates.len();
        self.updates.push(Box::new(move |runtime, root| {
            update(root, runtime.sample(cell))
        }));
        let stale = self.stale.clone();
        let listener = self.runtime.listen_steps(cell, move |_: &C::Value| {
            stale.borrow_mut().insert(index);
        });
        self.listeners.push(listener);
    }

    /// Sends the widget's actions to `input`, as [`Routes::add`] does.
    pub fn route<W: Widget, A: 'static>(
        &self,
        widget: &NewWidget<W>,
        input: Input<A>,
        event: impl Fn(W::Action) -> Option<A> + 'static,
    ) {
        self.routes.add(widget, input, event);
    }

    /// The routes, for an update that adds and removes widgets.
    pub fn routes(&self) -> Routes {
        self.routes.clone()
    }

    /// A handle for other I/O code on this thread.
    pub fn io(&self) -> Io {
        self.runtime.io()
    }

    /// A handle for I/O code on any thread.
    pub fn remote_io(&self) -> RemoteIo {
        self.runtime.remote_io()
    }

    /// A label that shows `cell`, as the text that `text` makes of it.
    pub fn label<C: CellRef>(
        &mut self,
        tag: WidgetTag<Label>,
        cell: C,
        text: impl Fn(&C::Value) -> String + 'static,
    ) -> NewWidget<Label> {
        let label = NewWidget::new(Label::new(text(self.sample(cell)))).with_tag(tag);
        self.show(cell, move |root, value| {
            root.edit_widget_with_tag(tag, |mut label| {
                Label::set_text(&mut label, text(value));
            });
        });
        label
    }

    /// A button that sends to `press` when it's pressed.
    pub fn button(
        &self,
        tag: WidgetTag<Button>,
        text: impl Into<Arc<str>>,
        press: Input<()>,
    ) -> NewWidget<Button> {
        let button = NewWidget::new(Button::with_text(text)).with_tag(tag);
        self.route(&button, press, |_: ButtonPress| Some(()));
        button
    }

    /// A field that shows `text`, and sends its whole text to `edit` each
    /// time someone edits it.
    pub fn text_field(
        &mut self,
        tag: WidgetTag<TextArea<true>>,
        text: Cell<String>,
        edit: Input<String>,
    ) -> NewWidget<TextInput> {
        let area = NewWidget::new(TextArea::new_editable(self.sample(text))).with_tag(tag);
        self.route(&area, edit, |action| match action {
            TextAction::Changed(text) => Some(text),
            _ => None,
        });
        self.show(text, move |root, text| {
            root.edit_widget_with_tag(tag, |mut area| {
                // The field being typed in shows this text already, and
                // setting it again would move the cursor to the end.
                if area.widget.text() != text.as_str() {
                    TextArea::reset_text(&mut area, text);
                }
            });
        });
        NewWidget::new(TextInput::from_text_area(area))
    }

    /// Tags `widget`, and keeps it disabled while `enabled` is false.
    pub fn enabled_when<W: Widget + FromDynWidget>(
        &mut self,
        tag: WidgetTag<W>,
        widget: NewWidget<W>,
        enabled: Cell<bool>,
    ) -> NewWidget<W> {
        self.show(enabled, move |root, enabled| {
            root.edit_widget_with_tag(tag, |mut widget| widget.ctx.set_disabled(!enabled));
        });
        widget.with_tag(tag).disabled(!*self.sample(enabled))
    }
}

/// Which input each widget's actions go to. Clones share one table.
#[derive(Clone, Default)]
pub struct Routes(Rc<RefCell<HashMap<WidgetId, Route>>>);

impl Routes {
    /// Sends the widget's actions to `input`, as the event that `event`
    /// makes of each one. An action it returns `None` for is ignored. A
    /// widget has one route, and adding another replaces it.
    pub fn add<W: Widget, A: 'static>(
        &self,
        widget: &NewWidget<W>,
        input: Input<A>,
        event: impl Fn(W::Action) -> Option<A> + 'static,
    ) {
        let route: Route = Rc::new(move |runtime, action| {
            if let Ok(action) = action.downcast::<W::Action>()
                && let Some(value) = event(*action)
            {
                runtime.send(input, value);
            }
        });
        self.0.borrow_mut().insert(widget.id(), route);
    }

    /// Forgets a widget that has left the tree.
    pub fn remove(&self, widget: WidgetId) {
        self.0.borrow_mut().remove(&widget);
    }

    pub(crate) fn get(&self, widget: WidgetId) -> Option<Route> {
        self.0.borrow().get(&widget).cloned()
    }
}
