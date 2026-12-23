use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use masonry::app::RenderRoot;
use masonry::core::{
    ErasedAction, FromDynWidget, NewWidget, Widget, WidgetId, WidgetMut, WidgetTag,
};
use masonry::widgets::{Button, ButtonPress, Label, TextAction, TextArea, TextInput};
use portia::{Cell, CellRef, Input, Io, Listener, RemoteIo, Runtime};

use crate::app::{Change, Stale, Update};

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

    /// Runs `update` on the widget tagged `tag`, with the cell's value,
    /// whenever it has stepped.
    ///
    /// It doesn't run for the value the cell has now, which
    /// [`sample`](View::sample) gives. If the cell steps several times before
    /// the widgets are next updated, `update` runs once, with the last value.
    /// Updates that are due together run in the order they were shown, and
    /// the window is laid out once after them all.
    ///
    /// The widget must be in the tree by the time the cell steps, and still
    /// be there whenever it does.
    pub fn show_in<W: Widget + FromDynWidget, C: CellRef>(
        &mut self,
        tag: WidgetTag<W>,
        cell: C,
        update: impl Fn(&mut WidgetMut<'_, W>, &C::Value) + Send + Sync + 'static,
    ) where
        C::Value: Clone + Send,
    {
        let update = Arc::new(update);
        let make_change = move |runtime: &Runtime, root: &RenderRoot| {
            let Some(widget) = root.get_widget_with_tag(tag) else {
                panic!("there's no widget with the tag '{tag}' to show a cell in");
            };
            let (update, value) = (update.clone(), runtime.sample(cell).clone());
            Change {
                widget: widget.id(),
                change: Box::new(move |mut widget| update(&mut widget.downcast(), &value)),
            }
        };
        self.update_with(cell, Update::Widget(Box::new(make_change)));
    }

    /// [`show_in`](View::show_in) for an update that needs more than one
    /// widget, such as adding and removing a list's rows.
    ///
    /// The window is laid out after each of these, so where there are a lot,
    /// `show_in` is much quicker.
    pub fn show<C: CellRef>(
        &mut self,
        cell: C,
        mut update: impl FnMut(&mut RenderRoot, &C::Value) + 'static,
    ) {
        let update = move |runtime: &Runtime, root: &mut RenderRoot| {
            update(root, runtime.sample(cell));
        };
        self.update_with(cell, Update::Tree(Box::new(update)));
    }

    fn update_with<C: CellRef>(&mut self, cell: C, update: Update) {
        let index = self.updates.len();
        self.updates.push(update);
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

    /// The routes, for an update that adds and removes widgets. Each lot that
    /// comes and goes together takes a [`group`](Routes::group).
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
        text: impl Fn(&C::Value) -> String + Send + Sync + 'static,
    ) -> NewWidget<Label>
    where
        C::Value: Clone + Send,
    {
        let label = NewWidget::new(Label::new(text(self.sample(cell)))).with_tag(tag);
        self.show_in(tag, cell, move |label, value| {
            Label::set_text(label, text(value));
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
        self.text_field_with(tag, text, edit, |action| match action {
            TextAction::Changed(text) => Some(text),
            _ => None,
        })
    }

    /// A field that shows `text`, and sends what `event` makes of each of its
    /// actions to `input`. Besides edits, those are the Enter and Escape
    /// keys.
    pub fn text_field_with<A: 'static>(
        &mut self,
        tag: WidgetTag<TextArea<true>>,
        text: Cell<String>,
        input: Input<A>,
        event: impl Fn(TextAction) -> Option<A> + 'static,
    ) -> NewWidget<TextInput> {
        let area = NewWidget::new(TextArea::new_editable(self.sample(text))).with_tag(tag);
        self.route(&area, input, event);
        self.show_in(tag, text, |area, text| {
            // The field being typed in shows this text already, and setting
            // it again would move the cursor to the end.
            if area.widget.text() != text.as_str() {
                TextArea::reset_text(area, text);
            }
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
        self.show_in(tag, enabled, |widget, enabled| {
            widget.ctx.set_disabled(!enabled);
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

    /// An empty group, for widgets that will leave the tree together.
    pub fn group(&self) -> RouteGroup {
        RouteGroup {
            routes: self.clone(),
            widgets: Vec::new(),
        }
    }

    pub(crate) fn get(&self, widget: WidgetId) -> Option<Route> {
        self.0.borrow().get(&widget).cloned()
    }
}

/// Routes for widgets that come and go together, such as a list's row or a
/// popup. Dropping the group removes them, so keep it for as long as the
/// widgets are in the tree.
#[must_use = "dropping a group removes its routes"]
pub struct RouteGroup {
    routes: Routes,
    widgets: Vec<WidgetId>,
}

impl RouteGroup {
    /// Adds a route to the group, as [`Routes::add`] does.
    pub fn add<W: Widget, A: 'static>(
        &mut self,
        widget: &NewWidget<W>,
        input: Input<A>,
        event: impl Fn(W::Action) -> Option<A> + 'static,
    ) {
        self.routes.add(widget, input, event);
        self.widgets.push(widget.id());
    }
}

impl Drop for RouteGroup {
    fn drop(&mut self) {
        let mut routes = self.routes.0.borrow_mut();
        for widget in &self.widgets {
            routes.remove(widget);
        }
    }
}
