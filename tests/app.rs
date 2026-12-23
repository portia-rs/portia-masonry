//! What an app does with calls from other I/O code, with no window.

use std::cell::{Cell as StdCell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Wake, Waker};
use std::thread;

use masonry::core::{NewWidget, PointerButton, WidgetTag};
use masonry::theme::default_property_set;
use masonry::widgets::{Button, Flex, Label};
use masonry_testing::{Record, Recorder, Recording, TestHarness};
use portia::*;
use portia_masonry::{App, Routes, View};

/// A runtime with one cell, the last number sent to its input.
fn latest() -> (Runtime, Input<i32>, Cell<i32>) {
    let mut runtime = Runtime::local();
    let (number, input) = runtime.build(|b| b.input_cell(0));
    (runtime, input, number)
}

#[derive(Default)]
struct Wakes(AtomicUsize);

impl Wake for Wakes {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Wakes {
    fn take(&self) -> usize {
        self.0.swap(0, Ordering::SeqCst)
    }
}

struct Host {
    app: App,
    harness: TestHarness<Flex>,
    wakes: Arc<Wakes>,
}

impl Host {
    fn new(runtime: Runtime, view: impl FnOnce(&mut View) -> NewWidget<Flex>) -> Self {
        let (mut app, root) = App::new(runtime, view);
        let wakes = Arc::new(Wakes::default());
        app.set_waker(Waker::from(wakes.clone()));
        let harness = TestHarness::create(default_property_set(), root);
        Host {
            app,
            harness,
            wakes,
        }
    }

    fn settle(&mut self) {
        self.app.settle(self.harness.render_root());
    }

    fn click(&mut self, button: WidgetTag<Button>) {
        self.harness
            .mouse_click_on(button, Some(PointerButton::Primary));
        while let Some((action, widget)) = self.harness.pop_action_erased() {
            self.app
                .handle_action(self.harness.render_root(), widget, action);
        }
    }
}

/// Everything a view's update has been run with.
type Shown = Rc<RefCell<Vec<i32>>>;

fn log(view: &mut View, number: Cell<i32>) -> Shown {
    let shown = Shown::default();
    let seen = shown.clone();
    view.show(number, move |_, n| seen.borrow_mut().push(*n));
    shown
}

fn empty() -> NewWidget<Flex> {
    NewWidget::new(Flex::row())
}

#[test]
fn a_send_while_the_view_is_built_is_woken_for() {
    let (runtime, input, number) = latest();
    let mut shown = Shown::default();
    let mut host = Host::new(runtime, |view| {
        shown = log(view, number);
        view.io().send(input, 1).unwrap();
        empty()
    });
    assert_eq!(host.wakes.take(), 1);
    host.settle();
    assert_eq!(*shown.borrow(), [1]);
}

#[test]
fn handles_from_before_the_app_wake_its_waker() {
    let (mut runtime, input, number) = latest();
    let earlier = Arc::new(Wakes::default());
    runtime.set_waker(Waker::from(earlier.clone()));
    let (io, remote) = (runtime.io(), runtime.remote_io());
    // Each has woken the earlier waker, and won't wake it again until a pump.
    io.send(input, 1).unwrap();
    remote.send(input, 2).unwrap();
    assert_eq!(earlier.take(), 2);

    let mut shown = Shown::default();
    let mut host = Host::new(runtime, |view| {
        shown = log(view, number);
        empty()
    });
    host.settle();
    assert_eq!(*shown.borrow(), [2]);
    host.wakes.take();

    io.send(input, 3).unwrap();
    assert_eq!(host.wakes.take(), 1);
    host.settle();
    remote.send(input, 4).unwrap();
    assert_eq!(host.wakes.take(), 1);
    host.settle();
    assert_eq!(*shown.borrow(), [2, 3, 4]);
    assert_eq!(earlier.take(), 0);
}

#[test]
fn sends_from_another_thread_wake_once_and_show_the_last_value() {
    let (runtime, input, number) = latest();
    let remote = runtime.remote_io();
    let mut shown = Shown::default();
    let mut host = Host::new(runtime, |view| {
        shown = log(view, number);
        empty()
    });
    host.settle();
    host.wakes.take();
    for round in [10, 20] {
        let remote = remote.clone();
        thread::spawn(move || {
            for n in 1..=3 {
                remote.send(input, round + n).unwrap();
            }
        })
        .join()
        .unwrap();
        assert_eq!(host.wakes.take(), 1);
        host.settle();
    }
    assert_eq!(*shown.borrow(), [13, 23]);
}

#[test]
fn updates_run_in_the_order_they_were_shown() {
    let mut runtime = Runtime::local();
    let ((first, first_in), (second, second_in)) =
        runtime.build(|b| (b.input_cell(0), b.input_cell(0)));
    let io = runtime.io();
    let order = Rc::new(RefCell::new(Vec::new()));
    let mut host = Host::new(runtime, |view| {
        for (name, cell) in [("second", second), ("first", first)] {
            let order = order.clone();
            view.show(cell, move |_, _| order.borrow_mut().push(name));
        }
        empty()
    });
    io.send(first_in, 1).unwrap();
    io.send(second_in, 1).unwrap();
    host.settle();
    assert_eq!(*order.borrow(), ["second", "first"]);
}

#[test]
fn the_runtime_comes_back_with_the_graph_as_it_was_left() {
    let (runtime, input, number) = latest();
    let io = runtime.io();
    let mut shown = Shown::default();
    let mut host = Host::new(runtime, |view| {
        shown = log(view, number);
        empty()
    });
    io.send(input, 1).unwrap();
    host.settle();
    let mut runtime = host.app.into_runtime();
    assert_eq!(*runtime.sample(number), 1);
    // The view has ended, and the graph goes on without it.
    runtime.send(input, 2);
    assert_eq!(*runtime.sample(number), 2);
    assert_eq!(*shown.borrow(), [1]);
}

const LABELS: [WidgetTag<Label>; 3] = [
    WidgetTag::named("first"),
    WidgetTag::named("second"),
    WidgetTag::named("third"),
];
const RECORDER: WidgetTag<Recorder<Flex>> = WidgetTag::named("recorder");

#[test]
fn labels_that_change_together_are_laid_out_once() {
    let (runtime, input, number) = latest();
    let io = runtime.io();
    let mut host = Host::new(runtime, |view| {
        let mut row = Flex::row();
        for tag in LABELS {
            row = row.with_fixed(view.label(tag, number, |n| n.to_string()));
        }
        let row = NewWidget::new(Recorder::new(row, &Recording::default())).with_tag(RECORDER);
        NewWidget::new(Flex::row().with_fixed(row))
    });
    host.harness.flush_records_of(RECORDER);
    io.send(input, 12345).unwrap();
    host.settle();
    for tag in LABELS {
        assert_eq!(&**host.harness.get_widget(tag).text(), "12345");
    }
    let records = host.harness.take_records_of(RECORDER);
    let layouts = records.iter().filter(|r| matches!(r, Record::Layout(_)));
    assert_eq!(layouts.count(), 1);
}

#[test]
fn updates_to_the_tree_keep_their_place_among_updates_to_widgets() {
    let (runtime, input, number) = latest();
    let io = runtime.io();
    let [label, ..] = LABELS;
    let seen = Rc::new(RefCell::new(String::new()));
    let log = seen.clone();
    let mut host = Host::new(runtime, |view| {
        let widget = view.label(label, number, |n| format!("{n} first"));
        view.show(number, move |root, _| {
            *log.borrow_mut() = root.get_widget_with_tag(label).unwrap().text().to_string();
        });
        view.show_in(label, number, |label, n| {
            Label::set_text(label, format!("{n} last"));
        });
        NewWidget::new(Flex::row().with_fixed(widget))
    });
    io.send(input, 1).unwrap();
    host.settle();
    assert_eq!(*seen.borrow(), "1 first");
    assert_eq!(&**host.harness.get_widget(label).text(), "1 last");
}

const BUTTON: WidgetTag<Button> = WidgetTag::named("button");

#[test]
fn a_route_can_ignore_an_action_or_be_removed() {
    let accept = Rc::new(StdCell::new(false));
    let (runtime, input, number) = latest();
    let mut handles = None;
    let mut host = Host::new(runtime, |view| {
        let button = NewWidget::new(Button::with_text("Send")).with_tag(BUTTON);
        let accept = accept.clone();
        view.route(&button, input, move |_| accept.get().then_some(7));
        handles = Some((log(view, number), view.routes(), button.id()));
        NewWidget::new(Flex::row().with_fixed(button))
    });
    let (shown, routes, id): (Shown, Routes, _) = handles.unwrap();
    host.click(BUTTON);
    assert!(shown.borrow().is_empty());
    accept.set(true);
    host.click(BUTTON);
    assert_eq!(*shown.borrow(), [7]);
    routes.remove(id);
    host.click(BUTTON);
    assert_eq!(*shown.borrow(), [7]);
}
