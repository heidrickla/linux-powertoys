//! One active worker and at most one pending preview per editor.
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

type Start = Box<dyn FnOnce()>;
#[derive(Default, Clone)]
pub struct Latest(Rc<State>);

#[derive(Default)]
struct State {
    generation: Cell<u64>,
    running: Cell<bool>,
    pending: RefCell<Option<Start>>,
    timer: RefCell<Option<glib::SourceId>>,
}
impl Latest {
    pub fn cancel(&self) {
        self.0
            .generation
            .set(self.0.generation.get().wrapping_add(1));
        self.0.pending.take();
        if let Some(timer) = self.0.timer.take() {
            timer.remove();
        }
    }
    pub fn run<T: Send + 'static>(
        &self,
        delay: u64,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(Result<T, ()>) + 'static,
    ) {
        self.cancel();
        let serial = self.0.generation.get();
        let weak = Rc::downgrade(&self.0);
        let timer = glib::timeout_add_local_once(Duration::from_millis(delay), move || {
            let Some(state) = weak.upgrade() else { return };
            state.timer.take();
            let launch: Start = Box::new(move || {
                glib::spawn_future_local(async move {
                    let value = gio::spawn_blocking(work).await;
                    let Some(state) = weak.upgrade() else { return };
                    if state.generation.get() == serial {
                        done(value.map_err(|_| ()));
                    }
                    let pending = state.pending.take();
                    if let Some(launch) = pending {
                        launch()
                    } else {
                        state.running.set(false);
                    }
                });
            });
            if state.running.replace(true) {
                state.pending.replace(Some(launch));
            } else {
                launch()
            }
        });
        self.0.timer.replace(Some(timer));
    }
}
