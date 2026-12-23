//! 7GUIs 4, Timer: time passing up to a duration that you can change while
//! it runs.
//!
//! The graph never reads a clock. A thread sends it the time that has passed,
//! and sleeps while the graph says the timer isn't running.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use masonry::core::{NewWidget, Widget, WidgetTag};
use masonry::dpi::LogicalSize;
use masonry::properties::types::CrossAxisAlignment;
use masonry::widgets::{Button, Flex, Label, ProgressBar, Slider, SliderMoved};
use masonry_winit::winit::error::EventLoopError;
use masonry_winit::winit::window::Window;
use portia::*;
use portia_masonry::View;

// --- The graph, with no GUI and no clock.

#[derive(Clone, Copy, Trace)]
struct Inputs {
    /// How long it's been since the last tick.
    tick: Input<Duration>,
    duration: Input<Duration>,
    reset: Input<()>,
}

#[derive(Clone, Copy, Trace)]
struct Outputs {
    /// Never more than the duration.
    elapsed: Cell<Duration>,
    duration: Cell<Duration>,
    /// How much of the duration has elapsed, from 0 to 1.
    progress: Cell<f64>,
    /// Whether there's time left, so whether it needs ticks.
    running: Cell<bool>,
}

/// What happened in one transaction.
#[derive(Default)]
struct Event {
    tick: Duration,
    duration: Option<Duration>,
    reset: bool,
}

#[derive(Clone, Copy, Trace)]
struct Time {
    elapsed: Duration,
    duration: Duration,
}

impl Time {
    fn after(self, event: Event) -> Time {
        let duration = event.duration.unwrap_or(self.duration);
        let elapsed = if event.reset {
            Duration::ZERO
        } else {
            self.elapsed + event.tick
        };
        Time {
            elapsed: elapsed.min(duration),
            duration,
        }
    }

    fn progress(self) -> f64 {
        if self.duration.is_zero() {
            return 1.0;
        }
        self.elapsed.as_secs_f64() / self.duration.as_secs_f64()
    }
}

fn timer(b: &mut Portable, duration: Duration) -> (Inputs, Outputs) {
    let (tick, tick_in) = b.input::<Duration>();
    let (new_duration, duration_in) = b.input::<Duration>();
    let (reset, reset_in) = b.input::<()>();

    let ticks = tick.map(|tick| Event {
        tick,
        ..Event::default()
    });
    let durations = new_duration.map(|duration| Event {
        duration: Some(duration),
        ..Event::default()
    });
    let resets = reset.map(|()| Event {
        reset: true,
        ..Event::default()
    });
    let events = ticks
        .merge(b, durations, |tick, duration| Event {
            duration: duration.duration,
            ..tick
        })
        .merge(b, resets, |event, reset| Event {
            reset: reset.reset,
            ..event
        });

    let start = Time {
        elapsed: Duration::ZERO,
        duration,
    };
    let time = events.accumulate(b, start, |event, time: &Time| time.after(event));

    let inputs = Inputs {
        tick: tick_in,
        duration: duration_in,
        reset: reset_in,
    };
    let outputs = Outputs {
        elapsed: time.map_cell(b, |time| time.elapsed),
        duration: time.map_cell(b, |time| time.duration).calm(b),
        progress: time.map_cell(b, |time| time.progress()),
        running: time
            .map_cell(b, |time| time.elapsed < time.duration)
            .calm(b),
    };
    (inputs, outputs)
}

// --- The view: widgets joined to the inputs and outputs.

const PROGRESS: WidgetTag<ProgressBar> = WidgetTag::named("progress");
const ELAPSED: WidgetTag<Label> = WidgetTag::named("elapsed");
const DURATION: WidgetTag<Slider> = WidgetTag::named("duration");
const RESET: WidgetTag<Button> = WidgetTag::named("reset");

const LONGEST: Duration = Duration::from_secs(30);

fn view(view: &mut View, inputs: Inputs, outputs: Outputs) -> NewWidget<Flex> {
    let progress = ProgressBar::new(Some(*view.sample(outputs.progress)));
    view.show(outputs.progress, |root, progress| {
        root.edit_widget_with_tag(PROGRESS, |mut bar| {
            ProgressBar::set_progress(&mut bar, Some(*progress));
        });
    });

    let elapsed = Label::new(seconds(view.sample(outputs.elapsed)));
    view.show(outputs.elapsed, |root, elapsed| {
        root.edit_widget_with_tag(ELAPSED, |mut label| {
            Label::set_text(&mut label, seconds(elapsed));
        });
    });

    let duration = view.sample(outputs.duration).as_secs_f64();
    let slider = NewWidget::new(Slider::new(0.0, LONGEST.as_secs_f64(), duration));
    view.route(&slider, inputs.duration, |SliderMoved { value }| {
        Some(Duration::from_secs_f64(value))
    });
    view.show(outputs.duration, |root, duration| {
        root.edit_widget_with_tag(DURATION, |mut slider| {
            Slider::set_value(&mut slider, duration.as_secs_f64());
        });
    });

    NewWidget::new(
        Flex::column()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_fixed(labelled(
                "Elapsed:",
                NewWidget::new(progress).with_tag(PROGRESS).erased(),
            ))
            .with_fixed(NewWidget::new(elapsed).with_tag(ELAPSED))
            .with_fixed(labelled("Duration:", slider.with_tag(DURATION).erased()))
            .with_fixed(view.button(RESET, "Reset", inputs.reset)),
    )
}

fn labelled(text: &'static str, widget: NewWidget<dyn Widget>) -> NewWidget<Flex> {
    NewWidget::new(
        Flex::row()
            .with_fixed(NewWidget::new(Label::new(text)))
            .with(widget, 1.0),
    )
}

fn seconds(time: &Duration) -> String {
    format!("{:.1}s", time.as_secs_f64())
}

// --- The clock.

/// How long the clock waits between ticks.
const TICK: Duration = Duration::from_millis(33);

/// Starts a thread that sends `tick` the time since the last one while
/// `running` is true, and sleeps while it's false. It ends when the listener
/// does.
fn start_clock(runtime: &mut Runtime, running: Cell<bool>, tick: Input<Duration>) -> Listener {
    let (to_clock, changes) = mpsc::channel::<bool>();
    let remote = runtime.remote_io();
    thread::spawn(move || {
        while let Ok(running) = changes.recv() {
            if !running {
                continue;
            }
            let mut last = Instant::now();
            loop {
                match changes.recv_timeout(TICK) {
                    Err(RecvTimeoutError::Timeout) => {
                        let now = Instant::now();
                        if remote.send(tick, now - last).is_err() {
                            return;
                        }
                        last = now;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                    Ok(true) => {}
                    Ok(false) => break,
                }
            }
        }
    });
    runtime.listen_cell(running, move |running: &bool| {
        // It fails if the clock has stopped, once the app has ended.
        let _ = to_clock.send(*running);
    })
}

fn main() -> Result<(), EventLoopError> {
    let mut runtime = Runtime::local();
    let (inputs, outputs) = runtime.build(|b| timer(&mut b.portable(), Duration::from_secs(15)));
    let _clock = start_clock(&mut runtime, outputs.running, inputs.tick);

    let window = Window::default_attributes()
        .with_title("Timer")
        .with_inner_size(LogicalSize::new(360.0, 150.0));
    let (_runtime, result) =
        portia_masonry::run_with(window, runtime, |v| view(v, inputs, outputs));
    result
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Wake, Waker};

    use masonry::core::PointerButton;
    use masonry::theme::default_property_set;
    use masonry_testing::TestHarness;
    use portia_masonry::App;

    use super::*;

    const fn secs(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    struct Graph {
        runtime: Runtime,
        inputs: Inputs,
        outputs: Outputs,
    }

    impl Graph {
        /// A timer that lasts ten seconds.
        fn new() -> Self {
            let mut runtime = Runtime::local();
            runtime.set_collect_after_every_unit(true);
            let (inputs, outputs) = runtime.build(|b| timer(&mut b.portable(), secs(10)));
            Graph {
                runtime,
                inputs,
                outputs,
            }
        }

        fn tick(&mut self, time: Duration) {
            self.runtime.send(self.inputs.tick, time);
        }

        fn set_duration(&mut self, duration: Duration) {
            self.runtime.send(self.inputs.duration, duration);
        }

        fn elapsed(&self) -> Duration {
            *self.runtime.sample(self.outputs.elapsed)
        }

        fn progress(&self) -> f64 {
            *self.runtime.sample(self.outputs.progress)
        }

        fn running(&self) -> bool {
            *self.runtime.sample(self.outputs.running)
        }
    }

    #[test]
    fn ticks_add_up_to_the_duration_and_no_further() {
        let mut graph = Graph::new();
        graph.tick(secs(1));
        graph.tick(secs(4));
        assert_eq!((graph.elapsed(), graph.progress()), (secs(5), 0.5));
        assert!(graph.running());
        graph.tick(secs(60));
        assert_eq!((graph.elapsed(), graph.progress()), (secs(10), 1.0));
        assert!(!graph.running());
    }

    #[test]
    fn a_longer_duration_carries_on_from_where_it_stopped() {
        let mut graph = Graph::new();
        graph.tick(secs(10));
        graph.set_duration(secs(20));
        assert_eq!((graph.elapsed(), graph.progress()), (secs(10), 0.5));
        assert!(graph.running());
    }

    #[test]
    fn a_duration_below_the_elapsed_time_fills_the_timer() {
        let mut graph = Graph::new();
        graph.tick(secs(8));
        graph.set_duration(secs(4));
        assert_eq!((graph.elapsed(), graph.progress()), (secs(4), 1.0));
        assert!(!graph.running());
        graph.set_duration(secs(8));
        assert_eq!(graph.elapsed(), secs(4));
    }

    #[test]
    fn no_duration_at_all_is_a_full_timer() {
        let mut graph = Graph::new();
        graph.set_duration(Duration::ZERO);
        assert_eq!(graph.progress(), 1.0);
        assert!(!graph.running());
    }

    #[test]
    fn reset_starts_it_again() {
        let mut graph = Graph::new();
        graph.tick(secs(10));
        graph.runtime.send(graph.inputs.reset, ());
        assert_eq!(graph.elapsed(), Duration::ZERO);
        assert!(graph.running());
    }

    #[test]
    fn events_in_one_transaction_all_count() {
        let mut graph = Graph::new();
        let inputs = graph.inputs;
        graph.runtime.transaction(|tx| {
            tx.send(inputs.tick, secs(15));
            tx.send(inputs.duration, secs(20));
        });
        assert_eq!(graph.elapsed(), secs(15));
        graph.runtime.transaction(|tx| {
            tx.send(inputs.tick, secs(1));
            tx.send(inputs.duration, secs(30));
            tx.send(inputs.reset, ());
        });
        assert_eq!(graph.elapsed(), Duration::ZERO);
        assert_eq!(*graph.runtime.sample(graph.outputs.duration), secs(30));
    }

    #[derive(Default)]
    struct Wakes(AtomicUsize);

    impl Wake for Wakes {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Pumps until `done`, as a window would.
    fn pump_until(graph: &mut Graph, done: impl Fn(&Graph) -> bool) {
        let start = Instant::now();
        while !done(graph) {
            assert!(start.elapsed() < secs(10), "the clock isn't ticking");
            thread::sleep(Duration::from_millis(1));
            graph.runtime.pump();
        }
    }

    #[test]
    fn the_clock_sleeps_while_the_timer_is_full() {
        let mut graph = Graph::new();
        let full = TICK * 3;
        graph.set_duration(full);
        let wakes = Arc::new(Wakes::default());
        graph.runtime.set_waker(Waker::from(wakes.clone()));
        let started = Instant::now();
        let _clock = start_clock(&mut graph.runtime, graph.outputs.running, graph.inputs.tick);
        pump_until(&mut graph, |graph| !graph.running());
        assert!(started.elapsed() >= full);

        // One tick may have been on its way when the timer filled.
        thread::sleep(TICK * 2);
        graph.runtime.pump();
        wakes.0.store(0, Ordering::SeqCst);
        thread::sleep(TICK * 5);
        assert_eq!(wakes.0.load(Ordering::SeqCst), 0);

        // The time it slept through doesn't count.
        let woken = Instant::now();
        graph.set_duration(secs(10));
        pump_until(&mut graph, |graph| graph.elapsed() > full);
        assert!(graph.elapsed() - full <= woken.elapsed());
    }

    struct Ui {
        app: App,
        harness: TestHarness<Flex>,
        io: Io,
        inputs: Inputs,
    }

    impl Ui {
        fn new() -> Self {
            let mut runtime = Runtime::local();
            let (inputs, outputs) = runtime.build(|b| timer(&mut b.portable(), secs(10)));
            let io = runtime.io();
            let (app, root) = App::new(runtime, |v| view(v, inputs, outputs));
            let harness = TestHarness::create_with_size(default_property_set(), root, (360, 150));
            Ui {
                app,
                harness,
                io,
                inputs,
            }
        }

        fn tick(&mut self, time: Duration) {
            self.io.send(self.inputs.tick, time).unwrap();
            self.app.settle(self.harness.render_root());
        }

        fn handle_actions(&mut self) {
            while let Some((action, widget)) = self.harness.pop_action_erased() {
                self.app
                    .handle_action(self.harness.render_root(), widget, action);
            }
        }

        /// The time as text, and the text on the progress bar.
        fn shows(&self) -> (String, String) {
            let elapsed = self.harness.get_widget(ELAPSED).text().to_string();
            let bar = self.harness.get_widget(PROGRESS).children()[0];
            let percent = bar.downcast::<Label>().unwrap().text().to_string();
            (elapsed, percent)
        }
    }

    fn showing(elapsed: &str, percent: &str) -> (String, String) {
        (elapsed.to_owned(), percent.to_owned())
    }

    #[test]
    fn the_widgets_follow_the_time_the_slider_and_reset() {
        let mut ui = Ui::new();
        assert_eq!(ui.shows(), showing("0.0s", "0%"));
        ui.tick(Duration::from_millis(7500));
        assert_eq!(ui.shows(), showing("7.5s", "75%"));

        // The middle of the slider is 15 seconds.
        ui.harness
            .mouse_click_on(DURATION, Some(PointerButton::Primary));
        ui.handle_actions();
        assert_eq!(ui.shows(), showing("7.5s", "50%"));

        ui.harness
            .mouse_click_on(RESET, Some(PointerButton::Primary));
        ui.handle_actions();
        assert_eq!(ui.shows(), showing("0.0s", "0%"));
    }
}
