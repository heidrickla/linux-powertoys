//! A session-scoped power inhibitor, independent of the focus timer.
use crate::common::*;
use gtk::{glib, prelude::*};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

struct Session {
    app: gtk::Application,
    cookie: u32,
    deadline: Option<Instant>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.app.uninhibit(self.cookie);
    }
}

fn remaining(deadline: Option<Instant>, now: Instant) -> Option<Duration> {
    deadline.map(|end| end.saturating_duration_since(now))
}

pub fn page() -> BoxUi {
    let (p, _) = crate::common::page(
        "Awake",
        "Temporarily prevent automatic suspend without changing your system power settings.",
    );
    let controls = section("Keep this computer awake");
    let mode = choice(
        &[
            "Until stopped",
            "15 minutes",
            "30 minutes",
            "1 hour",
            "2 hours",
        ],
        0,
    );
    controls.append(&field("Duration", &mode));
    let idle = gtk::CheckButton::with_label("Also request that the display stay awake");
    controls.append(&idle);
    let buttons = row(8);
    let start = button("Start", "primary");
    let stop = button("Stop", "");
    stop.set_sensitive(false);
    buttons.append(&start);
    buttons.append(&stop);
    controls.append(&buttons);
    let status =
        body("Normal power settings apply. Closing Linux PowerToys releases this request.");
    controls.append(&status);
    p.append(&controls);
    let session = Rc::new(RefCell::new(None::<Session>));
    let tick = Rc::new(RefCell::new(None::<glib::SourceId>));
    let finish = Rc::new(glib::clone!(
        #[strong]
        session,
        #[weak]
        start,
        #[weak]
        stop,
        #[weak]
        mode,
        #[weak]
        idle,
        #[weak]
        status,
        move |message: &str| {
            session.borrow_mut().take();
            start.set_sensitive(true);
            stop.set_sensitive(false);
            mode.set_sensitive(true);
            idle.set_sensitive(true);
            status.set_text(message);
        }
    ));
    start.connect_clicked(glib::clone!(
        #[strong]
        session,
        #[strong]
        tick,
        #[strong]
        finish,
        #[weak]
        mode,
        #[weak]
        idle,
        #[weak]
        stop,
        #[weak]
        status,
        move |start| {
            let Some(win) = start.root().and_downcast::<gtk::Window>() else {
                return;
            };
            let Some(app) = win.application() else {
                return;
            };
            let mut flags = gtk::ApplicationInhibitFlags::SUSPEND;
            if idle.is_active() {
                flags |= gtk::ApplicationInhibitFlags::IDLE;
            }
            let cookie = app.inhibit(Some(&win), flags, Some("Linux PowerToys Awake"));
            if cookie == 0 {
                status.set_text(
                    "The desktop did not grant the request. Normal power settings apply.",
                );
                return;
            }
            let minutes = match mode.selected() {
                1 => Some(15),
                2 => Some(30),
                3 => Some(60),
                4 => Some(120),
                _ => None,
            };
            let deadline = minutes.map(|m| Instant::now() + Duration::from_secs(m * 60));
            session.borrow_mut().replace(Session {
                app,
                cookie,
                deadline,
            });
            start.set_sensitive(false);
            stop.set_sensitive(true);
            mode.set_sensitive(false);
            idle.set_sensitive(false);
            status.set_text("Awake request active.");
            if deadline.is_some() {
                let id = glib::timeout_add_local(
                    Duration::from_secs(1),
                    glib::clone!(
                        #[weak]
                        session,
                        #[weak]
                        tick,
                        #[weak]
                        status,
                        #[weak]
                        finish,
                        #[upgrade_or]
                        glib::ControlFlow::Break,
                        move || {
                            let left = session
                                .borrow()
                                .as_ref()
                                .and_then(|s| remaining(s.deadline, Instant::now()));
                            match left {
                                Some(d) if !d.is_zero() => {
                                    let seconds = d
                                        .as_secs()
                                        .saturating_add(u64::from(d.subsec_nanos() != 0));
                                    status.set_text(&format!(
                                        "Awake request active: {}:{:02} remaining.",
                                        seconds / 60,
                                        seconds % 60
                                    ));
                                    glib::ControlFlow::Continue
                                }
                                _ => {
                                    tick.borrow_mut().take();
                                    finish("Awake session ended. Normal power settings apply.");
                                    glib::ControlFlow::Break
                                }
                            }
                        }
                    ),
                );
                tick.borrow_mut().replace(id);
            }
        }
    ));
    stop.connect_clicked(glib::clone!(
        #[strong]
        tick,
        #[strong]
        finish,
        move |_| {
            if let Some(id) = tick.borrow_mut().take() {
                id.remove();
            }
            finish("Awake session stopped. Normal power settings apply.");
        }
    ));
    // The page owns this signal; no session survives removal or closing its window.
    p.connect_unrealize(move |_| {
        session.borrow_mut().take();
        if let Some(id) = tick.borrow_mut().take() {
            id.remove();
        }
        finish("Normal power settings apply.");
    });
    wrapped(&p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deadline_is_monotonic_and_saturates() {
        let now = Instant::now();
        assert_eq!(remaining(None, now), None);
        let end = now + Duration::from_secs(15);
        assert_eq!(remaining(Some(end), now), Some(Duration::from_secs(15)));
        assert_eq!(
            remaining(Some(end), end + Duration::from_secs(1)),
            Some(Duration::ZERO)
        );
    }
}
