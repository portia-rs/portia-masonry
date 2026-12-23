//! CRUD again, with its list loaded from a file and saved back to it after
//! every change.
//!
//! The graph decides when to save and a thread does the writing, so this
//! builds its own `Runtime` and uses `run_with`. Name a file to use, or it
//! keeps one in `target`:
//!
//! ```text
//! cargo run --example crud_saved -- people.json
//! ```

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::{env, fs, io};

use masonry::core::{NewWidget, WidgetTag};
use masonry::dpi::LogicalSize;
use masonry::properties::types::CrossAxisAlignment;
use masonry::widgets::{Flex, Label};
use masonry_winit::winit::window::Window;
use portia::*;
use portia_masonry::View;

#[expect(dead_code, reason = "its `main` is for running it alone")]
#[path = "crud.rs"]
mod crud;

use crud::People;

// --- The graph, with no GUI and no files.

#[derive(Trace)]
struct Inputs {
    crud: crud::Inputs,
    /// How the save asked for last went.
    saved: Input<SaveResult>,
}

#[derive(Trace)]
struct Outputs {
    crud: crud::Outputs,
    /// A list to save. There won't be another until `saved` answers.
    save: Stream<People>,
    status: Cell<Status>,
}

/// The error is what to tell the user.
type SaveResult = Result<(), String>;

#[derive(Clone, Debug, PartialEq, Trace)]
enum Status {
    Saved,
    Saving,
    Failed(String),
}

fn crud_saved(b: &mut Portable, start: People) -> (Inputs, Outputs) {
    let (crud_in, crud_out) = crud::crud(b, start);
    let (saved, saved_in) = b.input::<SaveResult>();
    let (save, status) = save_latest(b, crud_out.people, saved);
    let inputs = Inputs {
        crud: crud_in,
        saved: saved_in,
    };
    let outputs = Outputs {
        crud: crud_out,
        save,
        status,
    };
    (inputs, outputs)
}

/// Something for [`Saves`] to react to: a new list, an answer, or both.
#[derive(Default)]
struct Event {
    changed: Option<People>,
    saved: Option<SaveResult>,
}

#[derive(Clone, Trace)]
struct Saves {
    status: Status,
    /// The latest list, if it changed during the save that's running.
    waiting: Option<People>,
}

impl Saves {
    /// What comes next, and the list to start saving now, if any.
    fn after(&self, event: Event) -> (Saves, Option<People>) {
        let mut next = self.clone();
        if let Some(result) = event.saved {
            next.status = result.map_or_else(Status::Failed, |()| Status::Saved);
        }
        if event.changed.is_some() {
            next.waiting = event.changed;
        }
        let save = match next.status {
            Status::Saving => None,
            _ => next.waiting.take(),
        };
        if save.is_some() {
            next.status = Status::Saving;
        }
        (next, save)
    }
}

/// Saves the list each time it changes, one save at a time. Changes made
/// during a save go together in the next. A failed save isn't tried again
/// until the list changes, unless it already has.
fn save_latest(
    b: &mut Portable,
    people: Cell<People>,
    saved: Stream<SaveResult>,
) -> (Stream<People>, Cell<Status>) {
    let changed = people.steps(b).map(|people| Event {
        changed: Some(people),
        saved: None,
    });
    let saved = saved.map(|result| Event {
        changed: None,
        saved: Some(result),
    });
    let events = changed.merge(b, saved, |change, answer| Event {
        changed: change.changed,
        saved: answer.saved,
    });

    let (saves, saves_loop) = b.cell_loop::<Saves>();
    let (next, save) = events
        .snapshot(saves, |event, saves| saves.after(event))
        .unzip(b);
    let start = Saves {
        status: Status::Saved,
        waiting: None,
    };
    let next = next.hold(b, start);
    saves_loop.close(b, next);

    let save = save.filter_map(|save| save).node(b);
    (save, next.map_cell(b, |saves| saves.status.clone()))
}

// --- The view: CRUD's, with a line underneath for the status.

const STATUS: WidgetTag<Label> = WidgetTag::named("status");

fn view(
    view: &mut View,
    crud: (crud::Inputs, crud::Outputs),
    status: Cell<Status>,
) -> NewWidget<Flex> {
    view.show(status, |root, status| {
        root.edit_widget_with_tag(STATUS, |mut label| {
            Label::set_text(&mut label, status_text(status));
        });
    });
    let label = Label::new(status_text(view.sample(status)));
    let crud = crud::view(view, crud.0, crud.1);
    NewWidget::new(
        Flex::column()
            .cross_axis_alignment(CrossAxisAlignment::Start)
            .with(crud, 1.0)
            .with_fixed(NewWidget::new(label).with_tag(STATUS)),
    )
}

fn status_text(status: &Status) -> String {
    match status {
        Status::Saved => "Saved".to_owned(),
        Status::Saving => "Saving…".to_owned(),
        Status::Failed(error) => format!("Couldn't save: {error}"),
    }
}

// --- The file, and the thread that writes it.

/// A name and a surname for each person, which is what's in the file.
type Names = Vec<(String, String)>;

fn names(people: &People) -> Names {
    let names = |person: &crud::Person| (person.name.clone(), person.surname.clone());
    people.list.iter().map(names).collect()
}

/// The people in the file, or nobody if there isn't one yet.
fn load(file: &Path) -> io::Result<People> {
    let json = match fs::read(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(People::default()),
        json => json?,
    };
    let mut people = People::default();
    for (name, surname) in serde_json::from_slice::<Names>(&json)? {
        people.add(name, surname);
    }
    Ok(people)
}

/// Writes beside the file, then renames over it, so a write that's cut off
/// can't damage the list that was there.
fn write(file: &Path, names: &Names) -> io::Result<()> {
    let mut beside = file.as_os_str().to_owned();
    beside.push(".new");
    fs::write(&beside, serde_json::to_vec_pretty(names)?)?;
    fs::rename(&beside, file)
}

struct Saver {
    file: PathBuf,
    people: Cell<People>,
    /// Returns what it last wrote, or what was there to start with.
    thread: JoinHandle<Names>,
    listener: Listener,
}

impl Saver {
    /// Writes each list from `save` to the file on a thread, and answers to
    /// `saved`. The file has the list as it is now.
    fn start(
        runtime: &mut Runtime,
        file: PathBuf,
        people: Cell<People>,
        save: Stream<People>,
        saved: Input<SaveResult>,
    ) -> Self {
        let (to_thread, lists) = mpsc::channel();
        let listener = runtime.listen(save, move |people| {
            // It fails if the thread has panicked, which `finish` reports.
            let _ = to_thread.send(names(&people));
        });
        let remote = runtime.remote_io();
        let mut written = names(runtime.sample(people));
        let path = file.clone();
        let thread = thread::spawn(move || {
            for names in lists {
                let result = write(&path, &names);
                if result.is_ok() {
                    written = names;
                }
                // It fails if the app has ended. `finish` does the rest.
                let _ = remote.send(saved, result.map_err(|error| error.to_string()));
            }
            written
        });
        Saver {
            file,
            people,
            thread,
            listener,
        }
    }

    /// Waits for the thread, then writes the graph's last list if it never
    /// did, because the window closed first or because the last save failed.
    fn finish(self, runtime: Runtime) -> io::Result<()> {
        let latest = names(runtime.sample(self.people));
        // The thread ends when the listener does, and its end of the channel.
        drop(self.listener);
        runtime.shutdown();
        let written = self.thread.join().expect("the saving thread doesn't panic");
        if latest == written {
            return Ok(());
        }
        write(&self.file, &latest)
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let default = concat!(env!("CARGO_MANIFEST_DIR"), "/target/crud_saved.json");
    let file = PathBuf::from(env::args_os().nth(1).unwrap_or_else(|| default.into()));
    let people = load(&file).map_err(|error| format!("{}: {error}", file.display()))?;

    let mut runtime = Runtime::local();
    let (inputs, outputs) = runtime.build(|b| crud_saved(&mut b.portable(), people));
    let saver = Saver::start(
        &mut runtime,
        file,
        outputs.crud.people,
        outputs.save,
        inputs.saved,
    );

    let window = Window::default_attributes()
        .with_title("CRUD, saved")
        .with_inner_size(LogicalSize::new(520.0, 340.0));
    let (runtime, result) = portia_masonry::run_with(window, runtime, |v| {
        view(v, (inputs.crud, outputs.crud), outputs.status)
    });
    // Even if the window ended in an error, the list is worth saving.
    saver.finish(runtime)?;
    Ok(result?)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use masonry::core::PointerButton;
    use masonry::theme::default_property_set;
    use masonry_testing::TestHarness;
    use portia_masonry::App;

    use super::*;

    /// The graph, with a saver that only notes what it's asked to save.
    struct Graph {
        runtime: Runtime,
        inputs: Inputs,
        status: Cell<Status>,
        asked: Rc<RefCell<Vec<usize>>>,
        _listener: Listener,
    }

    impl Graph {
        fn new() -> Self {
            let mut runtime = Runtime::local();
            runtime.set_collect_after_every_unit(true);
            let (inputs, outputs) =
                runtime.build(|b| crud_saved(&mut b.portable(), People::default()));
            let asked = Rc::new(RefCell::new(Vec::new()));
            let log = asked.clone();
            let _listener = runtime.listen(outputs.save, move |people: People| {
                log.borrow_mut().push(people.list.len());
            });
            Graph {
                runtime,
                inputs,
                status: outputs.status,
                asked,
                _listener,
            }
        }

        fn create(&mut self) {
            self.runtime.send(self.inputs.crud.create, ());
        }

        fn answer(&mut self, result: Result<(), &str>) {
            let result = result.map_err(str::to_owned);
            self.runtime.send(self.inputs.saved, result);
        }

        /// How many people were in each list it's asked to save since the
        /// last call.
        fn asked(&self) -> Vec<usize> {
            self.asked.take()
        }

        fn status(&self) -> Status {
            self.runtime.sample(self.status).clone()
        }
    }

    fn failed(error: &str) -> Status {
        Status::Failed(error.to_owned())
    }

    #[test]
    fn a_change_is_saved() {
        let mut graph = Graph::new();
        assert_eq!((graph.asked(), graph.status()), (vec![], Status::Saved));
        graph.create();
        assert_eq!((graph.asked(), graph.status()), (vec![1], Status::Saving));
        graph.answer(Ok(()));
        assert_eq!((graph.asked(), graph.status()), (vec![], Status::Saved));
    }

    #[test]
    fn changes_during_a_save_are_saved_together_after_it() {
        let mut graph = Graph::new();
        for _ in 0..3 {
            graph.create();
        }
        assert_eq!(graph.asked(), [1]);
        graph.answer(Ok(()));
        assert_eq!((graph.asked(), graph.status()), (vec![3], Status::Saving));
        graph.answer(Ok(()));
        assert_eq!((graph.asked(), graph.status()), (vec![], Status::Saved));
    }

    #[test]
    fn a_failed_save_waits_for_the_next_change() {
        let mut graph = Graph::new();
        graph.create();
        graph.answer(Err("disk full"));
        assert_eq!(graph.asked(), [1]);
        assert_eq!(graph.status(), failed("disk full"));
        graph.create();
        assert_eq!((graph.asked(), graph.status()), (vec![2], Status::Saving));
    }

    #[test]
    fn a_change_during_a_save_that_fails_is_saved_at_once() {
        let mut graph = Graph::new();
        graph.create();
        graph.create();
        graph.answer(Err("disk full"));
        assert_eq!(
            (graph.asked(), graph.status()),
            (vec![1, 2], Status::Saving)
        );
    }

    #[test]
    fn a_change_and_an_answer_in_one_transaction_both_count() {
        let mut graph = Graph::new();
        graph.create();
        graph.runtime.transaction(|tx| {
            tx.send(graph.inputs.crud.create, ());
            tx.send(graph.inputs.saved, Ok(()));
        });
        assert_eq!(
            (graph.asked(), graph.status()),
            (vec![1, 2], Status::Saving)
        );
    }

    #[test]
    fn a_file_loads_as_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("people.json");
        assert!(load(&file).unwrap().list.is_empty());
        let odd = vec![
            ("Ada \"Countess\"".to_owned(), "Love\tlace\n".to_owned()),
            (String::new(), "Þór".to_owned()),
        ];
        write(&file, &odd).unwrap();
        assert_eq!(names(&load(&file).unwrap()), odd);
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("people.json");
        fs::write(&file, "[[\"Ada\"").unwrap();
        assert!(load(&file).is_err());
    }

    /// The whole app but the window, saving to a real file.
    struct Ui {
        app: App,
        harness: TestHarness<Flex>,
        saver: Saver,
        io: Io,
        create: Input<()>,
    }

    impl Ui {
        fn new(file: &Path) -> Self {
            let mut runtime = Runtime::local();
            let people = load(file).unwrap();
            let (inputs, outputs) = runtime.build(|b| crud_saved(&mut b.portable(), people));
            let saver = Saver::start(
                &mut runtime,
                file.to_owned(),
                outputs.crud.people,
                outputs.save,
                inputs.saved,
            );
            let io = runtime.io();
            let (app, root) = App::new(runtime, |v| {
                view(v, (inputs.crud, outputs.crud), outputs.status)
            });
            let harness = TestHarness::create_with_size(default_property_set(), root, (520, 340));
            Ui {
                app,
                harness,
                saver,
                io,
                create: inputs.crud.create,
            }
        }

        fn click_create(&mut self) {
            self.harness
                .mouse_click_on(crud::CREATE, Some(PointerButton::Primary));
            while let Some((action, widget)) = self.harness.pop_action_erased() {
                self.app
                    .handle_action(self.harness.render_root(), widget, action);
            }
        }

        fn status(&self) -> String {
            self.harness.get_widget(STATUS).text().to_string()
        }

        /// Settles until the thread has answered.
        fn wait_for_save(&mut self) {
            let start = Instant::now();
            while self.status() == "Saving…" {
                assert!(start.elapsed() < Duration::from_secs(10), "no answer");
                thread::sleep(Duration::from_millis(1));
                self.app.settle(self.harness.render_root());
            }
        }

        fn close(self) -> io::Result<()> {
            self.saver.finish(self.app.into_runtime())
        }
    }

    #[test]
    fn a_change_reaches_the_file_and_the_status() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("people.json");
        let mut ui = Ui::new(&file);
        assert_eq!(ui.status(), "Saved");
        ui.click_create();
        ui.wait_for_save();
        assert_eq!(ui.status(), "Saved");
        assert_eq!(load(&file).unwrap().list.len(), 1);
    }

    #[test]
    fn closing_during_a_save_still_writes_the_latest_list() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("people.json");
        let mut ui = Ui::new(&file);
        // All three run in one settle, before it can hear an answer, so the
        // graph asks for the first to be saved and is left holding the rest.
        for _ in 0..3 {
            ui.io.send(ui.create, ()).unwrap();
        }
        ui.app.settle(ui.harness.render_root());
        assert_eq!(ui.status(), "Saving…");
        ui.close().unwrap();
        assert_eq!(load(&file).unwrap().list.len(), 3);
    }

    #[test]
    fn a_failed_save_is_shown_and_tried_again_on_closing() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let file = missing.join("people.json");
        let mut ui = Ui::new(&file);
        ui.click_create();
        ui.wait_for_save();
        assert!(ui.status().starts_with("Couldn't save: "));
        fs::create_dir(&missing).unwrap();
        ui.close().unwrap();
        assert_eq!(load(&file).unwrap().list.len(), 1);
    }
}
