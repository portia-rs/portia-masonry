//! The view: Undo and Redo over the drawing, and the popups over that.

use masonry::app::RenderRoot;
use masonry::core::{NewWidget, PropertySet, SubwindowId, Widget, WidgetId, WidgetTag};
use masonry::kurbo::{self, Size};
use masonry::layout::Length;
use masonry::properties::types::{CrossAxisAlignment, MainAxisAlignment};
use masonry::properties::{Background, BorderColor, BorderWidth, Padding};
use masonry::theme::{ZYNC_500, ZYNC_800};
use masonry::widgets::{Button, ButtonPress, Flex, Label, SizedBox, Slider, SliderMoved};
use portia_masonry::{Routes, View};

use crate::canvas::Canvas;
use crate::drawing::{Circle, Inputs, LARGEST, Outputs, Point, Popup, SMALLEST};

pub const CANVAS: WidgetTag<Canvas> = WidgetTag::named("canvas");
pub const UNDO: WidgetTag<Button> = WidgetTag::named("undo");
pub const REDO: WidgetTag<Button> = WidgetTag::named("redo");
pub const ADJUST: WidgetTag<Button> = WidgetTag::named("adjust");
pub const DIAMETER: WidgetTag<Slider> = WidgetTag::named("diameter");
pub const CLOSE: WidgetTag<Button> = WidgetTag::named("close");

pub fn view(view: &mut View, inputs: Inputs, outputs: Outputs) -> NewWidget<Flex> {
    let undo = view.button(UNDO, "Undo", inputs.undo);
    let undo = view.enabled_when(UNDO, undo, outputs.can_undo);
    let redo = view.button(REDO, "Redo", inputs.redo);
    let redo = view.enabled_when(REDO, redo, outputs.can_redo);
    let buttons = Flex::row()
        .main_axis_alignment(MainAxisAlignment::Center)
        .with_fixed(undo)
        .with_fixed(redo);

    let canvas = Canvas::new(
        view.sample(outputs.circles).clone(),
        *view.sample(outputs.highlighted),
    );
    let canvas = NewWidget::new(canvas).with_tag(CANVAS);
    view.route(&canvas, inputs.pointer, Some);
    view.show_in(CANVAS, outputs.circles, |canvas, circles| {
        Canvas::set_circles(canvas, circles.clone());
    });
    view.show_in(CANVAS, outputs.highlighted, |canvas, highlighted| {
        Canvas::set_highlighted(canvas, *highlighted);
    });

    let mut popups = Popups {
        inputs,
        routes: view.routes(),
        open: None,
    };
    view.show(outputs.popup, move |root, popup| popups.show(root, *popup));

    NewWidget::new(
        Flex::column()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_fixed(NewWidget::new(buttons))
            .with(canvas, 1.0),
    )
}

/// Puts up the popup the graph asks for, in a layer over the drawing.
struct Popups {
    inputs: Inputs,
    routes: Routes,
    /// The layer, and the widgets in it that have routes.
    open: Option<(SubwindowId, Vec<WidgetId>)>,
}

const MENU: Size = Size::new(150.0, 40.0);
const ADJUSTER: Size = Size::new(280.0, 110.0);

impl Popups {
    fn show(&mut self, root: &mut RenderRoot, popup: Popup) {
        if let Some((layer, routed)) = self.open.take() {
            root.remove_subwindow(layer);
            for widget in routed {
                self.routes.remove(widget);
            }
        }
        let (widget, routed, at, size) = match popup {
            Popup::Closed => return,
            Popup::Menu { at } => {
                let (menu, routed) = self.menu();
                (menu, routed, at, MENU)
            }
            Popup::Adjuster { at, circle } => {
                let (adjuster, routed) = self.adjuster(circle);
                (adjuster, routed, at, ADJUSTER)
            }
        };
        let at = place(root, at, size);
        let layer = root.add_subwindow(SubwindowId::next(), framed(widget, size), at);
        self.open = Some((layer, routed));
    }

    fn menu(&self) -> (NewWidget<Flex>, Vec<WidgetId>) {
        let adjust = NewWidget::new(Button::with_text("Adjust diameter…")).with_tag(ADJUST);
        self.routes
            .add(&adjust, self.inputs.adjust, |_: ButtonPress| Some(()));
        let routed = vec![adjust.id()];
        (NewWidget::new(Flex::column().with_fixed(adjust)), routed)
    }

    fn adjuster(&self, circle: Circle) -> (NewWidget<Flex>, Vec<WidgetId>) {
        let Point { x, y } = circle.center;
        let label = Label::new(format!("Diameter of the circle at {x:.0}, {y:.0}"));
        let slider = Slider::new(SMALLEST, LARGEST, circle.diameter);
        let slider = NewWidget::new(slider).with_tag(DIAMETER);
        self.routes
            .add(&slider, self.inputs.diameter, |moved: SliderMoved| {
                Some(moved.value)
            });
        let close = NewWidget::new(Button::with_text("Close")).with_tag(CLOSE);
        self.routes
            .add(&close, self.inputs.close, |_: ButtonPress| Some(()));
        let routed = vec![slider.id(), close.id()];
        let column = Flex::column()
            .with_fixed(NewWidget::new(label))
            .with_fixed(slider)
            .with_fixed(close);
        (NewWidget::new(column), routed)
    }
}

/// Where in the window to put a popup of this size for a point in the
/// drawing, moved to fit if it would run off the edge.
fn place(root: &RenderRoot, at: Point, size: Size) -> kurbo::Point {
    let canvas = root
        .get_widget_with_tag(CANVAS)
        .expect("the drawing is always there");
    let room = canvas.ctx().content_box().size() - size;
    let at = kurbo::Point::new(
        at.x.min(room.width).max(0.0),
        at.y.min(room.height).max(0.0),
    );
    canvas.ctx().to_window(at)
}

fn framed(widget: NewWidget<impl Widget>, size: Size) -> NewWidget<SizedBox> {
    let (width, height) = (Length::px(size.width), Length::px(size.height));
    NewWidget::new(SizedBox::new(widget).size(width, height)).with_props(
        PropertySet::new()
            .with(Background::Color(ZYNC_800))
            .with(BorderColor::new(ZYNC_500))
            .with(BorderWidth::all(Length::const_px(1.0)))
            .with(Padding::all(Length::const_px(6.0))),
    )
}

#[cfg(test)]
mod tests {
    use masonry::core::{FromDynWidget, PointerButton};
    use masonry::theme::default_property_set;
    use masonry_testing::TestHarness;
    use portia::Runtime;
    use portia_masonry::App;

    use super::*;
    use crate::drawing::{self, drawing};

    struct Ui {
        app: App,
        harness: TestHarness<Flex>,
    }

    impl Ui {
        fn new() -> Self {
            let mut runtime = Runtime::local();
            let (inputs, outputs) = runtime.build(|b| drawing(&mut b.portable()));
            let (app, root) = App::new(runtime, |v| view(v, inputs, outputs));
            let harness = TestHarness::create_with_size(default_property_set(), root, (400, 300));
            Ui { app, harness }
        }

        fn handle_actions(&mut self) {
            while let Some((action, widget)) = self.harness.pop_action_erased() {
                self.app
                    .handle_action(self.harness.render_root(), widget, action);
            }
        }

        /// Clicks a point in the drawing.
        fn press(&mut self, x: f64, y: f64, button: PointerButton) {
            let canvas = self.harness.get_widget(CANVAS);
            let at = canvas.ctx().to_window(kurbo::Point::new(x, y));
            self.click_at(at, button);
        }

        /// Clicks the middle of a widget. The harness's `mouse_click_on`
        /// can't see widgets in a popup's layer.
        fn click<W: Widget + FromDynWidget>(&mut self, tag: WidgetTag<W>) {
            let widget = self.harness.get_widget(tag);
            let at = widget.ctx().border_box().center();
            let at = widget.ctx().to_window(at);
            self.click_at(at, PointerButton::Primary);
        }

        fn click_at(&mut self, at: kurbo::Point, button: PointerButton) {
            self.harness.mouse_move(at);
            self.harness.mouse_button_press(Some(button));
            self.harness.mouse_button_release(Some(button));
            self.handle_actions();
        }

        fn is_open<W: Widget + FromDynWidget>(&mut self, tag: WidgetTag<W>) -> bool {
            self.harness
                .render_root()
                .get_widget_with_tag(tag)
                .is_some()
        }

        /// The diameters the canvas is drawing.
        fn diameters(&self) -> Vec<f64> {
            self.harness.get_widget(CANVAS).inner().diameters()
        }
    }

    #[test]
    fn a_circle_can_be_drawn_resized_and_undone() {
        let mut ui = Ui::new();
        ui.press(100.0, 100.0, PointerButton::Primary);
        assert_eq!(ui.diameters(), [drawing::DIAMETER]);

        ui.press(100.0, 100.0, PointerButton::Secondary);
        assert!(ui.is_open(ADJUST));
        ui.click(ADJUST);
        assert!(!ui.is_open(ADJUST) && ui.is_open(DIAMETER));
        assert!(ui.harness.get_widget(UNDO).ctx().is_disabled());

        // The middle of the slider.
        ui.click(DIAMETER);
        assert_eq!(ui.diameters(), [105.0]);
        assert!(ui.is_open(DIAMETER));
        ui.click(CLOSE);
        assert!(!ui.is_open(DIAMETER));
        assert_eq!(ui.diameters(), [105.0]);

        ui.click(UNDO);
        assert_eq!(ui.diameters(), [drawing::DIAMETER]);
        ui.click(UNDO);
        assert!(ui.diameters().is_empty());
        ui.click(REDO);
        ui.click(REDO);
        assert_eq!(ui.diameters(), [105.0]);
    }

    #[test]
    fn clicking_the_drawing_closes_a_popup() {
        let mut ui = Ui::new();
        ui.press(100.0, 100.0, PointerButton::Primary);
        ui.press(100.0, 100.0, PointerButton::Secondary);
        ui.press(20.0, 20.0, PointerButton::Primary);
        assert!(!ui.is_open(ADJUST));
        assert_eq!(ui.diameters().len(), 1);
    }

    #[test]
    fn a_popup_near_the_edge_is_moved_to_fit() {
        let mut ui = Ui::new();
        let size = ui.harness.get_widget(CANVAS).ctx().content_box().size();
        let (x, y) = (size.width - 2.0, size.height - 2.0);
        ui.press(x, y, PointerButton::Primary);
        ui.press(x, y, PointerButton::Secondary);
        ui.click(ADJUST);
        ui.click(CLOSE);
        assert!(!ui.is_open(CLOSE));
    }
}
