//! The graph: the circles and how they've changed, and what the pointer and
//! the popups are doing to them.

use portia::*;

#[derive(Clone, Copy, Debug, PartialEq, Trace)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Trace)]
pub struct Circle {
    pub center: Point,
    pub diameter: f64,
}

/// What a new circle gets.
pub const DIAMETER: f64 = 40.0;
pub const SMALLEST: f64 = 10.0;
pub const LARGEST: f64 = 200.0;

/// What the pointer does over the drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointer {
    Moved(Point),
    Left,
    Press(Point),
    /// A press of the button that opens menus.
    MenuPress(Point),
}

#[derive(Clone, Copy, Trace)]
pub struct Inputs {
    pub pointer: Input<Pointer>,
    /// The menu's one entry was chosen.
    pub adjust: Input<()>,
    pub diameter: Input<f64>,
    /// The popup was dismissed.
    pub close: Input<()>,
    pub undo: Input<()>,
    pub redo: Input<()>,
}

#[derive(Clone, Copy, Trace)]
pub struct Outputs {
    /// What to draw, with any adjustment so far.
    pub circles: Cell<Vec<Circle>>,
    pub highlighted: Cell<Option<usize>>,
    pub popup: Cell<Popup>,
    pub can_undo: Cell<bool>,
    pub can_redo: Cell<bool>,
}

/// What to show over the drawing, and where in it.
#[derive(Clone, Copy, Debug, PartialEq, Trace)]
pub enum Popup {
    Closed,
    Menu {
        at: Point,
    },
    /// A slider for a circle's diameter, and the circle as it was.
    Adjuster {
        at: Point,
        circle: Circle,
    },
}

/// The popup, and which circle it's for.
#[derive(Clone, Copy, Trace)]
enum Doing {
    Nothing,
    Choosing {
        index: usize,
        at: Point,
    },
    Adjusting {
        index: usize,
        at: Point,
        before: Circle,
        diameter: f64,
    },
}

/// The circles at each step that Undo and Redo go through. The nearest steps
/// are last.
#[derive(Clone, Default, Trace)]
struct History {
    past: Vec<Vec<Circle>>,
    present: Vec<Circle>,
    future: Vec<Vec<Circle>>,
}

enum Change {
    To(Vec<Circle>),
    Undo,
    Redo,
}

impl History {
    fn after(&self, change: Change) -> History {
        let mut next = self.clone();
        match change {
            Change::To(circles) => {
                next.past
                    .push(std::mem::replace(&mut next.present, circles));
                next.future.clear();
            }
            Change::Undo => {
                if let Some(circles) = next.past.pop() {
                    next.future
                        .push(std::mem::replace(&mut next.present, circles));
                }
            }
            Change::Redo => {
                if let Some(circles) = next.future.pop() {
                    next.past
                        .push(std::mem::replace(&mut next.present, circles));
                }
            }
        }
        next
    }
}

/// The circle that `point` is inside, or the one with the nearest center if
/// it's in several.
fn circle_at(circles: &[Circle], point: Point) -> Option<usize> {
    let distance = |circle: &Circle| {
        let (x, y) = (circle.center.x - point.x, circle.center.y - point.y);
        x.hypot(y)
    };
    let inside = circles.iter().enumerate().filter_map(|(index, circle)| {
        let distance = distance(circle);
        (distance < circle.diameter / 2.0).then_some((index, distance))
    });
    inside
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(index, _)| index)
}

/// Pressing anywhere in the drawing with a popup open only closes it.
pub fn drawing(b: &mut Portable) -> (Inputs, Outputs) {
    let (pointer, pointer_in) = b.input::<Pointer>();
    let (adjust, adjust_in) = b.input::<()>();
    let (diameter, diameter_in) = b.input::<f64>();
    let (close, close_in) = b.input::<()>();
    let (undo, undo_in) = b.input::<()>();
    let (redo, redo_in) = b.input::<()>();
    let pointer = pointer.share(b);

    let (doing, doing_loop) = b.cell_loop::<Doing>();
    let (history, history_loop) = b.cell_loop::<History>();
    let is_idle = doing.map_cell(b, |doing| matches!(doing, Doing::Nothing));
    let may_step = doing.map_cell(b, |doing| !matches!(doing, Doing::Adjusting { .. }));

    let press = pointer
        .filter_map(|pointer| match pointer {
            Pointer::Press(at) => Some(at),
            _ => None,
        })
        .share(b);
    let menu_press = pointer
        .filter_map(|pointer| match pointer {
            Pointer::MenuPress(at) => Some(at),
            _ => None,
        })
        .share(b);
    let dismiss = close
        .or_else(b, press.map(|_| ()))
        .or_else(b, menu_press.map(|_| ()))
        .gate(is_idle.map_cell(b, |idle| !idle))
        .share(b);

    // What changes the circles for good.
    let created = press
        .gate(is_idle)
        .snapshot(history, |center, history: &History| {
            let circles = &history.present;
            circle_at(circles, center).is_none().then(|| {
                let diameter = DIAMETER;
                let mut circles = circles.clone();
                circles.push(Circle { center, diameter });
                Change::To(circles)
            })
        })
        .filter_map(|change| change);
    let adjusted = dismiss
        .snapshot(doing, |(), doing| *doing)
        .snapshot(history, |doing, history| match doing {
            Doing::Adjusting {
                before, diameter, ..
            } if diameter != before.diameter => {
                Some(Change::To(overlaid(&history.present, &doing)))
            }
            _ => None,
        })
        .filter_map(|change| change);
    let undo = undo.gate(may_step).share(b);
    let redo = redo.gate(may_step).share(b);
    let next_history = created
        .or_else(b, adjusted)
        .or_else(b, undo.map(|()| Change::Undo))
        .or_else(b, redo.map(|()| Change::Redo))
        .accumulate(b, History::default(), |change, history: &History| {
            history.after(change)
        });
    history_loop.close(b, next_history);

    // What opens, changes and closes a popup.
    let opened = menu_press
        .gate(is_idle)
        .snapshot(history, |at, history| {
            circle_at(&history.present, at).map(|index| Doing::Choosing { index, at })
        })
        .filter_map(|doing| doing);
    let adjusting = adjust
        .snapshot(doing, |(), doing| *doing)
        .snapshot(history, |doing, history| match doing {
            Doing::Choosing { index, at } => {
                history.present.get(index).map(|&before| Doing::Adjusting {
                    index,
                    at,
                    before,
                    diameter: before.diameter,
                })
            }
            _ => None,
        })
        .filter_map(|doing| doing);
    let resized = diameter
        .snapshot(doing, |new, doing| match *doing {
            Doing::Adjusting {
                index, at, before, ..
            } => Some(Doing::Adjusting {
                index,
                at,
                before,
                diameter: new.clamp(SMALLEST, LARGEST),
            }),
            _ => None,
        })
        .filter_map(|doing| doing);
    // The circle a menu is for may not be there after a step.
    let closed = dismiss.or_else(b, undo).or_else(b, redo);
    let next_doing = opened
        .or_else(b, adjusting)
        .or_else(b, resized)
        .or_else(b, closed.map(|()| Doing::Nothing))
        .hold(b, Doing::Nothing);
    doing_loop.close(b, next_doing);

    let pointing_at = pointer
        .map(|pointer| match pointer {
            Pointer::Moved(at) | Pointer::Press(at) | Pointer::MenuPress(at) => Some(at),
            Pointer::Left => None,
        })
        .hold(b, None);
    let highlighted =
        (next_doing, pointing_at, next_history).lift(b, |doing, at, history| match (doing, at) {
            (Doing::Choosing { index, .. } | Doing::Adjusting { index, .. }, _) => Some(*index),
            (Doing::Nothing, Some(at)) => circle_at(&history.present, *at),
            (Doing::Nothing, None) => None,
        });
    let popup = next_doing.map_cell(b, |doing| match *doing {
        Doing::Nothing => Popup::Closed,
        Doing::Choosing { at, .. } => Popup::Menu { at },
        Doing::Adjusting {
            at, before: circle, ..
        } => Popup::Adjuster { at, circle },
    });
    let may_step = next_doing.map_cell(b, |doing| !matches!(doing, Doing::Adjusting { .. }));

    let inputs = Inputs {
        pointer: pointer_in,
        adjust: adjust_in,
        diameter: diameter_in,
        close: close_in,
        undo: undo_in,
        redo: redo_in,
    };
    let outputs = Outputs {
        circles: (next_history, next_doing)
            .lift(b, |history, doing| overlaid(&history.present, doing))
            .calm(b),
        highlighted: highlighted.calm(b),
        popup: popup.calm(b),
        can_undo: (next_history, may_step)
            .lift(b, |history, may| *may && !history.past.is_empty())
            .calm(b),
        can_redo: (next_history, may_step)
            .lift(b, |history, may| *may && !history.future.is_empty())
            .calm(b),
    };
    (inputs, outputs)
}

/// The circles with an adjustment that's under way.
fn overlaid(circles: &[Circle], doing: &Doing) -> Vec<Circle> {
    let mut circles = circles.to_vec();
    if let Doing::Adjusting {
        index, diameter, ..
    } = *doing
        && let Some(circle) = circles.get_mut(index)
    {
        circle.diameter = diameter;
    }
    circles
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Drawing {
        runtime: Runtime,
        inputs: Inputs,
        outputs: Outputs,
    }

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    impl Drawing {
        fn new() -> Self {
            let mut runtime = Runtime::local();
            runtime.set_collect_after_every_unit(true);
            let (inputs, outputs) = runtime.build(|b| drawing(&mut b.portable()));
            Drawing {
                runtime,
                inputs,
                outputs,
            }
        }

        /// One circle, at 100, 100.
        fn with_a_circle() -> Self {
            let mut drawing = Drawing::new();
            drawing.press(100.0, 100.0);
            drawing
        }

        fn pointer(&mut self, pointer: Pointer) {
            self.runtime.send(self.inputs.pointer, pointer);
        }

        fn press(&mut self, x: f64, y: f64) {
            self.pointer(Pointer::Press(at(x, y)));
        }

        fn menu_press(&mut self, x: f64, y: f64) {
            self.pointer(Pointer::MenuPress(at(x, y)));
        }

        fn adjust(&mut self, x: f64, y: f64, diameters: &[f64]) {
            self.menu_press(x, y);
            self.runtime.send(self.inputs.adjust, ());
            for &diameter in diameters {
                self.runtime.send(self.inputs.diameter, diameter);
            }
        }

        fn close(&mut self) {
            self.runtime.send(self.inputs.close, ());
        }

        fn undo(&mut self) {
            self.runtime.send(self.inputs.undo, ());
        }

        fn redo(&mut self) {
            self.runtime.send(self.inputs.redo, ());
        }

        fn diameters(&self) -> Vec<f64> {
            let circles = self.runtime.sample(self.outputs.circles);
            circles.iter().map(|circle| circle.diameter).collect()
        }

        fn highlighted(&self) -> Option<usize> {
            *self.runtime.sample(self.outputs.highlighted)
        }

        fn popup(&self) -> Popup {
            *self.runtime.sample(self.outputs.popup)
        }

        /// Whether Undo and Redo are enabled.
        fn can_step(&self) -> (bool, bool) {
            (
                *self.runtime.sample(self.outputs.can_undo),
                *self.runtime.sample(self.outputs.can_redo),
            )
        }
    }

    #[test]
    fn pressing_an_empty_spot_draws_a_circle() {
        let mut drawing = Drawing::with_a_circle();
        drawing.press(110.0, 100.0);
        assert_eq!(drawing.diameters(), [DIAMETER]);
        // The edge isn't inside.
        drawing.press(120.0, 100.0);
        assert_eq!(drawing.diameters(), [DIAMETER; 2]);
    }

    #[test]
    fn the_circle_with_the_nearest_center_is_highlighted() {
        let mut drawing = Drawing::with_a_circle();
        drawing.press(130.0, 100.0);
        for (x, expected) in [
            (90.0, Some(0)),
            (112.0, Some(0)),
            (118.0, Some(1)),
            (200.0, None),
        ] {
            drawing.pointer(Pointer::Moved(at(x, 100.0)));
            assert_eq!(drawing.highlighted(), expected, "at {x}");
        }
        drawing.pointer(Pointer::Moved(at(100.0, 100.0)));
        drawing.pointer(Pointer::Left);
        assert_eq!(drawing.highlighted(), None);
    }

    #[test]
    fn a_new_circle_is_highlighted_under_the_pointer() {
        assert_eq!(Drawing::with_a_circle().highlighted(), Some(0));
    }

    #[test]
    fn the_menu_opens_on_a_circle_and_keeps_it_highlighted() {
        let mut drawing = Drawing::with_a_circle();
        drawing.menu_press(200.0, 200.0);
        assert_eq!(drawing.popup(), Popup::Closed);
        drawing.menu_press(105.0, 100.0);
        assert_eq!(
            drawing.popup(),
            Popup::Menu {
                at: at(105.0, 100.0)
            }
        );
        drawing.pointer(Pointer::Moved(at(300.0, 300.0)));
        assert_eq!(drawing.highlighted(), Some(0));
    }

    #[test]
    fn pressing_outside_a_popup_only_closes_it() {
        let mut drawing = Drawing::with_a_circle();
        drawing.menu_press(100.0, 100.0);
        drawing.press(300.0, 300.0);
        assert_eq!(
            (drawing.popup(), drawing.diameters().len()),
            (Popup::Closed, 1)
        );
        drawing.menu_press(100.0, 100.0);
        drawing.menu_press(100.0, 100.0);
        assert_eq!(drawing.popup(), Popup::Closed);

        drawing.adjust(100.0, 100.0, &[60.0]);
        drawing.press(300.0, 300.0);
        assert_eq!(
            (drawing.popup(), drawing.diameters()),
            (Popup::Closed, vec![60.0])
        );
    }

    #[test]
    fn an_adjustment_shows_as_it_happens_and_undoes_as_one_step() {
        let mut drawing = Drawing::with_a_circle();
        drawing.adjust(100.0, 100.0, &[50.0]);
        let popup = drawing.popup();
        assert!(matches!(popup, Popup::Adjuster { circle, .. } if circle.diameter == DIAMETER));
        assert_eq!(drawing.diameters(), [50.0]);
        drawing.runtime.send(drawing.inputs.diameter, 80.0);
        assert_eq!(drawing.diameters(), [80.0]);
        // The view would have to build the slider again.
        assert_eq!(drawing.popup(), popup);
        drawing.close();
        assert_eq!(drawing.diameters(), [80.0]);
        drawing.undo();
        assert_eq!(drawing.diameters(), [DIAMETER]);
        drawing.redo();
        assert_eq!(drawing.diameters(), [80.0]);
    }

    #[test]
    fn an_adjustment_that_changes_nothing_is_not_a_step() {
        let mut drawing = Drawing::with_a_circle();
        drawing.adjust(100.0, 100.0, &[50.0, DIAMETER]);
        drawing.close();
        drawing.undo();
        assert!(drawing.diameters().is_empty());
    }

    #[test]
    fn a_diameter_stays_in_range_and_needs_the_slider_open() {
        let mut drawing = Drawing::with_a_circle();
        drawing.runtime.send(drawing.inputs.diameter, 60.0);
        drawing.runtime.send(drawing.inputs.adjust, ());
        assert_eq!(
            (drawing.popup(), drawing.diameters()),
            (Popup::Closed, vec![DIAMETER])
        );
        drawing.adjust(100.0, 100.0, &[-5.0]);
        assert_eq!(drawing.diameters(), [SMALLEST]);
        drawing.runtime.send(drawing.inputs.diameter, 1e9);
        assert_eq!(drawing.diameters(), [LARGEST]);
    }

    #[test]
    fn undo_and_redo_go_through_the_steps() {
        let mut drawing = Drawing::new();
        assert_eq!(drawing.can_step(), (false, false));
        for x in [100.0, 200.0, 300.0] {
            drawing.press(x, 100.0);
        }
        drawing.undo();
        drawing.undo();
        assert_eq!(
            (drawing.diameters().len(), drawing.can_step()),
            (1, (true, true))
        );
        drawing.redo();
        assert_eq!(drawing.diameters().len(), 2);
        // A new change leaves nothing to redo.
        drawing.press(400.0, 100.0);
        assert_eq!(
            (drawing.diameters().len(), drawing.can_step()),
            (3, (true, false))
        );
        drawing.redo();
        assert_eq!(drawing.diameters().len(), 3);
        for _ in 0..5 {
            drawing.undo();
        }
        assert_eq!(
            (drawing.diameters().len(), drawing.can_step()),
            (0, (false, true))
        );
    }

    #[test]
    fn stepping_waits_for_the_slider_and_closes_the_menu() {
        let mut drawing = Drawing::with_a_circle();
        drawing.adjust(100.0, 100.0, &[60.0]);
        assert_eq!(drawing.can_step(), (false, false));
        drawing.undo();
        assert_eq!(drawing.diameters(), [60.0]);
        drawing.close();
        assert_eq!(drawing.can_step(), (true, false));

        drawing.menu_press(100.0, 100.0);
        drawing.undo();
        drawing.undo();
        assert_eq!(
            (drawing.popup(), drawing.highlighted()),
            (Popup::Closed, None)
        );
    }
}
