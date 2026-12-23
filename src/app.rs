use std::cell::RefCell;
use std::collections::BTreeSet;
use std::mem;
use std::rc::Rc;
use std::task::Waker;

use masonry::app::RenderRoot;
use masonry::core::{ErasedAction, NewWidget, Widget, WidgetId, WidgetMut};
use portia::{Listener, Runtime};

use crate::{Routes, View};

/// Brings the widgets up to date with one cell.
pub(crate) enum Update {
    /// Changes whatever it likes, and Masonry lays everything out after it.
    Tree(TreeUpdate),
    /// Makes a change to one widget, which can wait to be laid out with
    /// others.
    Widget(WidgetUpdate),
}

type TreeUpdate = Box<dyn FnMut(&Runtime, &mut RenderRoot)>;
type WidgetUpdate = Box<dyn FnMut(&Runtime, &RenderRoot) -> Change>;

pub(crate) struct Change {
    pub(crate) widget: WidgetId,
    pub(crate) change: WidgetChange,
}

type WidgetChange = Box<dyn FnOnce(WidgetMut<'_, dyn Widget>) + Send>;

/// Makes the changes in order, with one layout after them all.
fn make_changes(root: &mut RenderRoot, changes: &mut Vec<Change>) {
    if changes.is_empty() {
        return;
    }
    root.edit_main_subwindow(|mut main| {
        for Change { widget, change } in changes.drain(..) {
            main.ctx.mutate_later(widget, change);
        }
    });
}

/// The updates whose cells have stepped since they last ran, by index.
pub(crate) type Stale = Rc<RefCell<BTreeSet<usize>>>;

/// A graph joined to a tree of widgets, with no window.
///
/// Whoever hosts the widgets passes each action to
/// [`handle_action`](App::handle_action), and calls [`settle`](App::settle)
/// when the waker is woken.
pub struct App {
    runtime: Runtime,
    routes: Routes,
    updates: Vec<Update>,
    stale: Stale,
    _listeners: Vec<Listener>,
}

impl App {
    /// Takes over a runtime whose graph is built, and builds the view. The
    /// widgets come back for the host to put in a window.
    ///
    /// I/O handles taken from the runtime before this go on working.
    pub fn new<W: Widget + ?Sized>(
        mut runtime: Runtime,
        view: impl FnOnce(&mut View<'_>) -> NewWidget<W>,
    ) -> (App, NewWidget<W>) {
        let mut context = View::new(&mut runtime);
        let root = view(&mut context);
        let (routes, updates, stale, _listeners) = context.into_parts();
        let app = App {
            runtime,
            routes,
            updates,
            stale,
            _listeners,
        };
        (app, root)
    }

    /// Sends a widget's action to the input it's routed to, if any, then
    /// [settles](App::settle).
    pub fn handle_action(&mut self, root: &mut RenderRoot, widget: WidgetId, action: ErasedAction) {
        if let Some(route) = self.routes.get(widget) {
            route(&mut self.runtime, action);
        }
        self.settle(root);
    }

    /// Runs what's waiting from the I/O handles, then updates the widgets
    /// that show a cell that has stepped.
    pub fn settle(&mut self, root: &mut RenderRoot) {
        self.runtime.pump();
        let stale = mem::take(&mut *self.stale.borrow_mut());
        let mut changes = Vec::new();
        for index in stale {
            match &mut self.updates[index] {
                Update::Widget(update) => changes.push(update(&self.runtime, root)),
                Update::Tree(update) => {
                    make_changes(root, &mut changes);
                    update(&self.runtime, root);
                }
            }
        }
        make_changes(root, &mut changes);
    }

    /// Sets what to wake when a call through an I/O handle is waiting for
    /// [`settle`](App::settle). It replaces the runtime's waker for every
    /// handle, whenever the handle was taken.
    ///
    /// It's woken once now, for any calls made already, and then once for all
    /// the calls until the next `settle`. So a host that loses a wake may not
    /// hear of another.
    pub fn set_waker(&mut self, waker: Waker) {
        self.runtime.set_waker(waker.clone());
        waker.wake();
    }

    /// Ends the app and gives its runtime back, with the graph as it was
    /// left. The view's own listeners end with the app.
    pub fn into_runtime(self) -> Runtime {
        self.runtime
    }
}
