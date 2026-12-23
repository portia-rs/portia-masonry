//! The widget that draws the circles and says what the pointer does.

use masonry::accesskit::{Node, Role};
use masonry::core::{
    AccessCtx, ChildrenIds, EventCtx, LayoutCtx, MeasureCtx, PaintCtx, PointerButton,
    PointerButtonEvent, PointerEvent, PointerUpdate, PropertiesMut, PropertiesRef, RegisterCtx,
    Widget, WidgetMut,
};
use masonry::imaging::Painter;
use masonry::kurbo::{self, Axis, Size, Stroke};
use masonry::layout::{LenReq, Length};
use masonry::theme::{TEXT_BACKGROUND_COLOR, TEXT_COLOR, ZYNC_500};

use crate::drawing::{Circle, Point, Pointer};

pub struct Canvas {
    circles: Vec<Circle>,
    highlighted: Option<usize>,
}

impl Canvas {
    pub fn new(circles: Vec<Circle>, highlighted: Option<usize>) -> Self {
        Canvas {
            circles,
            highlighted,
        }
    }

    #[cfg(test)]
    pub fn diameters(&self) -> Vec<f64> {
        self.circles.iter().map(|circle| circle.diameter).collect()
    }

    pub fn set_circles(this: &mut WidgetMut<'_, Self>, circles: Vec<Circle>) {
        this.widget.circles = circles;
        this.ctx.request_render();
    }

    pub fn set_highlighted(this: &mut WidgetMut<'_, Self>, highlighted: Option<usize>) {
        this.widget.highlighted = highlighted;
        this.ctx.request_render();
    }
}

impl Widget for Canvas {
    type Action = Pointer;

    fn on_pointer_event(
        &mut self,
        ctx: &mut EventCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        event: &PointerEvent,
    ) {
        let pointer = match event {
            PointerEvent::Down(PointerButtonEvent { button, state, .. }) => {
                let at = point(ctx.local_position(state.position));
                match button {
                    Some(PointerButton::Primary) | None => Pointer::Press(at),
                    Some(PointerButton::Secondary) => Pointer::MenuPress(at),
                    _ => return,
                }
            }
            PointerEvent::Move(PointerUpdate { current, .. }) => {
                Pointer::Moved(point(ctx.local_position(current.position)))
            }
            PointerEvent::Leave(_) | PointerEvent::Cancel(_) => Pointer::Left,
            _ => return,
        };
        ctx.submit_action::<Pointer>(pointer);
    }

    fn register_children(&mut self, _ctx: &mut RegisterCtx<'_>) {}

    /// Takes whatever room there is.
    fn measure(
        &mut self,
        _ctx: &mut MeasureCtx<'_>,
        _props: &PropertiesRef<'_>,
        _axis: Axis,
        len_req: LenReq,
        _cross_length: Option<Length>,
    ) -> Length {
        match len_req {
            LenReq::FitContent(space) => space,
            _ => Length::const_px(100.0),
        }
    }

    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, _props: &PropertiesRef<'_>, size: Size) {
        ctx.set_clip_path(size.to_rect());
    }

    fn paint(
        &mut self,
        ctx: &mut PaintCtx<'_>,
        _props: &PropertiesRef<'_>,
        painter: &mut Painter<'_>,
    ) {
        painter
            .fill(ctx.content_box(), TEXT_BACKGROUND_COLOR)
            .draw();
        for (index, circle) in self.circles.iter().enumerate() {
            let center = (circle.center.x, circle.center.y);
            let shape = kurbo::Circle::new(center, circle.diameter / 2.0);
            if self.highlighted == Some(index) {
                painter.fill(shape, ZYNC_500).draw();
            }
            painter.stroke(shape, &Stroke::new(1.0), TEXT_COLOR).draw();
        }
    }

    fn accessibility_role(&self) -> Role {
        Role::Canvas
    }

    fn accessibility(
        &mut self,
        _ctx: &mut AccessCtx<'_>,
        _props: &PropertiesRef<'_>,
        node: &mut Node,
    ) {
        node.set_label(format!("{} circles", self.circles.len()));
    }

    fn children_ids(&self) -> ChildrenIds {
        ChildrenIds::new()
    }
}

fn point(point: kurbo::Point) -> Point {
    Point {
        x: point.x,
        y: point.y,
    }
}
