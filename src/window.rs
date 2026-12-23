use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Wake, Waker};

use imaging_vello::VelloRenderer;
use masonry::core::{ErasedAction, NewWidget, Widget, WidgetId};
use masonry::theme::default_property_set;
use masonry_winit::app::{
    AppDriver, DriverCtx, EventLoop, EventLoopProxy, MasonryUserEvent, NewWindow, WindowId,
};
use masonry_winit::winit::error::EventLoopError;
use masonry_winit::winit::window::WindowAttributes;
use portia::{Portable, Runtime, Trace};

use crate::{App, View};

/// Runs an app in a window until the window is closed.
///
/// `graph` returns the graph's inputs and outputs, and `view` makes the
/// widgets from them. For an app with other I/O to set up, see
/// [`run_with`].
pub fn run<I: Trace, O: Trace, W: Widget + ?Sized>(
    window: WindowAttributes,
    graph: impl FnOnce(&mut Portable<'_>) -> (I, O),
    view: impl FnOnce(&mut View<'_>, I, O) -> NewWidget<W>,
) -> Result<(), EventLoopError> {
    let mut runtime = Runtime::local();
    let (inputs, outputs) = runtime.build(|b| graph(&mut b.portable()));
    let (runtime, result) = run_with(window, runtime, |context| view(context, inputs, outputs));
    runtime.shutdown();
    result
}

/// Runs an app in a window until the window is closed, on a runtime you've
/// built the graph in and joined to any other I/O.
///
/// Your listeners run on the UI thread, so anything slow belongs on another,
/// which can answer through a [`RemoteIo`](portia::RemoteIo). They last as
/// long as their guards do, as ever, and a guard held by the caller lasts
/// until the window is closed.
///
/// The runtime comes back at the end, whether or not there was an error, so
/// you can read the graph's last state. Call
/// [`shutdown`](Runtime::shutdown) on it when you're done if a listener might
/// still be waiting for its one event: just dropping it panics then, in a
/// debug build.
///
/// The window sets the runtime's waker, replacing any it had. Handles taken
/// before then wake the window like any others.
pub fn run_with<W: Widget + ?Sized>(
    window: WindowAttributes,
    runtime: Runtime,
    view: impl FnOnce(&mut View<'_>) -> NewWidget<W>,
) -> (Runtime, Result<(), EventLoopError>) {
    let event_loop = match EventLoop::with_user_event().build() {
        Ok(event_loop) => event_loop,
        Err(error) => return (runtime, Err(error)),
    };
    let id = WindowId::next();
    let (mut app, root) = App::new(runtime, view);
    app.set_waker(Waker::from(Arc::new(WakeWindow {
        proxy: event_loop.create_proxy(),
        window: id,
    })));
    let ended = Rc::new(RefCell::new(None));
    let driver = Driver {
        app: Some(app),
        ended: ended.clone(),
    };
    let result = masonry_winit::app::run_with::<VelloRenderer, _>(
        event_loop,
        vec![NewWindow::new_with_id(id, window, root.erased())],
        driver,
        default_property_set(),
    );
    let runtime = ended.take().expect("the event loop has dropped its driver");
    (runtime, result)
}

/// What a wake sends through the event loop, to reach the driver there.
#[derive(Debug)]
struct Settle;

struct WakeWindow {
    proxy: EventLoopProxy,
    window: WindowId,
}

impl Wake for WakeWindow {
    fn wake(self: Arc<Self>) {
        let settle = MasonryUserEvent::AsyncAction(self.window, Box::new(Settle));
        // It fails once the event loop has ended, with nothing left to wake.
        let _ = self.proxy.send_event(settle);
    }
}

struct Driver {
    /// `None` only while dropping.
    app: Option<App>,
    /// Where the runtime goes on dropping, since Masonry keeps the driver.
    ended: Rc<RefCell<Option<Runtime>>>,
}

impl AppDriver for Driver {
    fn on_action(
        &mut self,
        window: WindowId,
        ctx: &mut DriverCtx<'_>,
        widget: WidgetId,
        action: ErasedAction,
    ) {
        if let Some(app) = &mut self.app {
            app.handle_action(ctx.render_root(window), widget, action);
        }
    }

    fn on_async_action(
        &mut self,
        window: WindowId,
        ctx: &mut DriverCtx<'_>,
        _settle: ErasedAction,
    ) {
        if let Some(app) = &mut self.app {
            app.settle(ctx.render_root(window));
        }
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        *self.ended.borrow_mut() = self.app.take().map(App::into_runtime);
    }
}
