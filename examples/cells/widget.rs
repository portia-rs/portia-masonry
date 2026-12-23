//! The widget for one cell of the grid.

use masonry::accesskit::{self, Node, Role};
use masonry::core::{
    AccessCtx, AccessEvent, ChildrenIds, EventCtx, LayoutCtx, MeasureCtx, NewWidget, PaintCtx,
    PointerButton, PointerButtonEvent, PointerEvent, PropertiesMut, PropertiesRef, RegisterCtx,
    Widget, WidgetMut, WidgetPod,
};
use masonry::imaging::Painter;
use masonry::kurbo::{Axis, Point, Size, Stroke};
use masonry::layout::{LenReq, Length, SizeDef};
use masonry::properties::LineBreaking;
use masonry::theme::{ACCENT_COLOR, ZYNC_700};
use masonry::widgets::Label;

pub const WIDTH: Length = Length::const_px(80.0);
pub const HEIGHT: Length = Length::const_px(24.0);
const PADDING: f64 = 4.0;

/// Shows a line of text, cut off at its edge, with an outline that says
/// whether it's selected.
pub struct CellWidget {
    label: WidgetPod<Label>,
    selected: bool,
}

/// Someone has clicked the cell.
#[derive(Debug)]
pub struct CellPress;

impl CellWidget {
    pub fn new(text: String, selected: bool) -> Self {
        let label = NewWidget::new(Label::new(text)).with_props(LineBreaking::Clip);
        CellWidget {
            label: label.to_pod(),
            selected,
        }
    }

    pub fn set_text(this: &mut WidgetMut<'_, Self>, text: String) {
        Label::set_text(&mut this.ctx.get_mut(&mut this.widget.label), text);
    }

    pub fn set_selected(this: &mut WidgetMut<'_, Self>, selected: bool) {
        this.widget.selected = selected;
        this.ctx.request_render();
    }
}

impl Widget for CellWidget {
    type Action = CellPress;

    fn on_pointer_event(
        &mut self,
        ctx: &mut EventCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        event: &PointerEvent,
    ) {
        // On the way down, so that the press doesn't take the focus from the
        // formula bar after it's been given it.
        if let PointerEvent::Down(PointerButtonEvent {
            button: Some(PointerButton::Primary) | None,
            ..
        }) = event
        {
            ctx.submit_action::<CellPress>(CellPress);
            ctx.set_handled();
        }
    }

    fn on_access_event(
        &mut self,
        ctx: &mut EventCtx<'_>,
        _props: &mut PropertiesMut<'_>,
        event: &AccessEvent,
    ) {
        if event.action == accesskit::Action::Click {
            ctx.submit_action::<CellPress>(CellPress);
        }
    }

    fn register_children(&mut self, ctx: &mut RegisterCtx<'_>) {
        ctx.register_child(&mut self.label);
    }

    fn measure(
        &mut self,
        _ctx: &mut MeasureCtx<'_>,
        _props: &PropertiesRef<'_>,
        axis: Axis,
        _len_req: LenReq,
        _cross_length: Option<Length>,
    ) -> Length {
        match axis {
            Axis::Horizontal => WIDTH,
            Axis::Vertical => HEIGHT,
        }
    }

    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, _props: &PropertiesRef<'_>, size: Size) {
        let room = Size::new((size.width - 2.0 * PADDING).max(0.0), size.height);
        let label = ctx.compute_size(&mut self.label, SizeDef::fit(room), room.into());
        ctx.run_layout(&mut self.label, label);
        let top = (size.height - label.height) / 2.0;
        ctx.place_child(&mut self.label, Point::new(PADDING, top));
        ctx.set_clip_path(size.to_rect());
    }

    fn paint(
        &mut self,
        ctx: &mut PaintCtx<'_>,
        _props: &PropertiesRef<'_>,
        painter: &mut Painter<'_>,
    ) {
        let (color, width) = if self.selected {
            (ACCENT_COLOR, 2.0)
        } else {
            (ZYNC_700, 1.0)
        };
        let outline = ctx.content_box().inset(-width / 2.0);
        painter.stroke(outline, &Stroke::new(width), color).draw();
    }

    fn accessibility_role(&self) -> Role {
        Role::Cell
    }

    fn accessibility(
        &mut self,
        _ctx: &mut AccessCtx<'_>,
        _props: &PropertiesRef<'_>,
        node: &mut Node,
    ) {
        node.add_action(accesskit::Action::Click);
        node.set_selected(self.selected);
    }

    fn children_ids(&self) -> ChildrenIds {
        ChildrenIds::from_slice(&[self.label.id()])
    }

    fn propagates_pointer_interaction(&self) -> bool {
        false
    }
}
