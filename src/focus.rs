use crate::common::*;
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    f64::consts::{FRAC_PI_2, TAU},
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Clock {
    Ready,
    Running(Instant),
    Paused(Duration),
    Complete,
}

impl Clock {
    fn start_pause(self, now: Instant, duration: Duration) -> Self {
        match self {
            Self::Running(end) if end <= now => Self::Complete,
            Self::Running(end) => Self::Paused(end - now),
            Self::Paused(left) => Self::Running(now + left),
            Self::Complete | Self::Ready => Self::Running(now + duration),
        }
    }
    fn tick(&mut self, now: Instant) -> bool {
        if matches!(self,Self::Running(end) if now>=*end) {
            *self = Self::Complete;
            return true;
        }
        false
    }
    fn left(self, now: Instant, total: Duration) -> Duration {
        match self {
            Self::Ready => total,
            Self::Running(end) => end.saturating_duration_since(now),
            Self::Paused(left) => left,
            Self::Complete => Duration::ZERO,
        }
    }
    fn active(self) -> bool {
        matches!(self, Self::Running(_))
    }
}
fn digits(left: Duration) -> String {
    let secs = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

struct Inhibit {
    app: gtk::Application,
    cookie: u32,
}
impl Drop for Inhibit {
    fn drop(&mut self) {
        self.app.uninhibit(self.cookie);
    }
}
pub struct Focus {
    clock: Cell<Clock>,
    ticker: RefCell<Option<glib::SourceId>>,
    inhibitor: RefCell<Option<Inhibit>>,
    nav: gtk::Label,
    minutes: gtk::SpinButton,
    display: gtk::Label,
    phase: gtk::Label,
    ring: gtk::DrawingArea,
    action: gtk::Button,
    stop: gtk::Button,
    options: BoxUi,
    suspend: gtk::CheckButton,
    alert: gtk::CheckButton,
    availability: gtk::Label,
    page: BoxUi,
    note: Notice,
}
impl Drop for Focus {
    fn drop(&mut self) {
        if let Some(timer) = self.ticker.take() {
            timer.remove();
        }
    }
}
impl Focus {
    pub fn new(nav: &gtk::Label, note: &Notice) -> Rc<Self> {
        let (p, _) = page(
            "Focus timer",
            "Set a work interval or a break. Keep the window open or minimized while timing.",
        );
        let middle = section("");
        let clock = gtk::Overlay::new();
        let ring = gtk::DrawingArea::new();
        ring.set_content_height(286);
        clock.set_child(Some(&ring));
        let face = col(1);
        face.set_halign(gtk::Align::Center);
        face.set_valign(gtk::Align::Center);
        let phase = label("Ready", "caption");
        phase.set_halign(gtk::Align::Center);
        phase.add_css_class("accent");
        let display = label("25:00", "clock");
        display.set_halign(gtk::Align::Center);
        face.append(&phase);
        face.append(&display);
        clock.add_overlay(&face);
        middle.append(&clock);
        let options = row(8);
        options.set_halign(gtk::Align::Center);
        let minutes = gtk::SpinButton::with_range(1., 180., 1.);
        minutes.set_value(25.);
        minutes.set_numeric(true);
        minutes.update_property(&[gtk::accessible::Property::Label("Minutes")]);
        for value in [5, 15, 25, 50, 90] {
            let btn = button(&format!("{value} min"), "chip");
            btn.connect_clicked(glib::clone!(
                #[weak]
                minutes,
                move |_| minutes.set_value(value.into())
            ));
            options.append(&btn);
        }
        options.append(&minutes);
        options.append(&label("minutes", "muted"));
        middle.append(&options);
        let controls = row(10);
        controls.set_halign(gtk::Align::Center);
        let action = button("Start focus", "primary");
        action.set_width_request(150);
        let stop = button("Reset", "");
        controls.append(&action);
        controls.append(&stop);
        middle.append(&controls);
        p.append(&middle);
        let prefs = section("");
        let suspend =
            gtk::CheckButton::with_label("Prevent automatic suspend while the timer runs");
        let alert = gtk::CheckButton::with_label("Show a desktop notification at the end");
        alert.set_active(true);
        let availability = body("");
        availability.set_max_width_chars(85);
        prefs.append(&suspend);
        prefs.append(&alert);
        prefs.append(&availability);
        p.append(&prefs);
        let state = Rc::new(Self {
            clock: Cell::new(Clock::Ready),
            ticker: Default::default(),
            inhibitor: Default::default(),
            nav: nav.clone(),
            minutes,
            display,
            phase,
            ring,
            action,
            stop,
            options,
            suspend,
            alert,
            availability,
            page: wrapped(&p),
            note: note.clone(),
        });
        state.ring.set_draw_func(glib::clone!(
            #[weak]
            state,
            move |a, cr, w, h| {
                let r = f64::from(w.min(h)) / 2. - 13.;
                let fg = a.color();
                let left = state.clock.get().left(Instant::now(), state.duration());
                let fraction = left.as_secs_f64() / state.duration().as_secs_f64();
                let arc = |amount| {
                    cr.arc(
                        f64::from(w) / 2.,
                        f64::from(h) / 2.,
                        r,
                        -FRAC_PI_2,
                        TAU * amount - FRAC_PI_2,
                    );
                    let _ = cr.stroke();
                };
                cr.set_line_width(12.);
                cr.set_line_cap(gtk::cairo::LineCap::Round);
                cr.set_source_rgba(fg.red().into(), fg.green().into(), fg.blue().into(), 0.11);
                arc(1.);
                let gradient = gtk::cairo::LinearGradient::new(0., 0., 0., f64::from(h));
                gradient.add_color_stop_rgb(0., 0.4, 0.91, 0.79);
                gradient.add_color_stop_rgb(1., 0.28, 0.52, 0.87);
                let _ = cr.set_source(&gradient);
                if fraction > 0. {
                    arc(fraction.clamp(0., 1.));
                }
            }
        ));
        state.minutes.connect_value_changed(glib::clone!(
            #[weak]
            state,
            move |_| {
                if state.clock.get() == Clock::Complete {
                    state.clock.set(Clock::Ready);
                }
                state.refresh();
            }
        ));
        state.suspend.connect_toggled(glib::clone!(
            #[weak]
            state,
            move |_| state.sync_suspend()
        ));
        state.action.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| {
                state.minutes.update();
                let now = Instant::now();
                let current = state.clock.get();
                let new = current.start_pause(now, state.duration());
                state.clock.set(new);
                if new == Clock::Complete {
                    state.finished();
                }
                state.transition();
            }
        ));
        state.stop.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| {
                state.clock.set(Clock::Ready);
                state.transition();
            }
        ));
        state.transition();
        state
    }
    pub fn page(&self) -> BoxUi {
        self.page.clone()
    }
    fn duration(&self) -> Duration {
        Duration::from_secs(self.minutes.value_as_int().clamp(1, 180) as u64 * 60)
    }
    fn finished(&self) {
        self.note.show("Time is up. Your interval is complete.");
        if self.alert.is_active()
            && let Some(app) = gio::Application::default()
        {
            let message = gio::Notification::new("Focus complete");
            message.set_body(Some("Your Linux PowerToys timer has finished."));
            message.set_default_action("app.focus");
            app.send_notification(Some("powertoys-focus"), &message);
        }
    }
    fn sync_suspend(&self) {
        let enabled = self.suspend.is_active() && self.clock.get().active();
        if !enabled {
            self.inhibitor.take();
        } else if self.inhibitor.borrow().is_none()
            && let Some(win) = self.page.root().and_downcast::<gtk::Window>()
            && let Some(app) = win.application()
        {
            let cookie = app.inhibit(
                Some(&win),
                gtk::ApplicationInhibitFlags::SUSPEND,
                Some("Linux PowerToys focus interval"),
            );
            if cookie != 0 {
                self.inhibitor.replace(Some(Inhibit { app, cookie }));
            }
        }
        let active = self.inhibitor.borrow().is_some();
        toggle_style(&self.availability, "warn", enabled && !active);
        self.availability.set_text(if active{"Suspend prevention requested. Your normal display lock still applies."}
            else if enabled{"The desktop did not grant a suspend inhibitor. Your timer is still running."}
            else{"Normal power settings apply. Pausing, resetting or closing releases any suspend request."});
    }
    fn transition(self: &Rc<Self>) {
        if let Some(id) = self.ticker.take() {
            id.remove();
        }
        if self.clock.get().active() {
            let timer = glib::timeout_add_local(
                Duration::from_millis(220),
                glib::clone!(
                    #[weak(rename_to=this)]
                    self,
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        let mut c = this.clock.get();
                        if c.tick(Instant::now()) {
                            this.clock.set(c);
                            this.ticker.take();
                            this.sync_suspend();
                            this.refresh();
                            this.finished();
                            return glib::ControlFlow::Break;
                        }
                        this.update_display();
                        glib::ControlFlow::Continue
                    }
                ),
            );
            self.ticker.replace(Some(timer));
        }
        self.sync_suspend();
        self.refresh();
    }
    fn refresh(&self) {
        let clock = self.clock.get();
        self.options
            .set_sensitive(matches!(clock, Clock::Ready | Clock::Complete));
        self.stop.set_sensitive(clock != Clock::Ready);
        let (phase, action) = match clock {
            Clock::Ready => ("Ready", "Start focus"),
            Clock::Running(_) => ("In focus", "Pause"),
            Clock::Paused(_) => ("Paused", "Resume"),
            Clock::Complete => ("Complete", "Start again"),
        };
        self.phase.set_text(phase);
        self.action.set_label(action);
        self.update_display();
    }
    fn update_display(&self) {
        let state = self.clock.get();
        let left = state.left(Instant::now(), self.duration());
        let time = digits(left);
        self.display.set_text(&time);
        self.nav.set_visible(!matches!(state, Clock::Ready));
        self.nav.set_text(if state == Clock::Complete {
            "Done"
        } else {
            &time
        });
        self.ring.queue_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pause_resume_uses_monotonic_deadline_without_losing_partial_seconds() {
        let start = Instant::now();
        let interval = Duration::from_secs(90);
        let mut state = Clock::Ready.start_pause(start, interval);
        let then = start + Duration::from_millis(30_500);
        assert_eq!(digits(state.left(then, interval)), "01:00");
        state = state.start_pause(then, interval);
        assert!(!state.active());
        let later = then + Duration::from_secs(600);
        assert!(!state.tick(later));
        state = state.start_pause(later, interval);
        assert!(state.active());
        assert_eq!(state.left(later, interval), Duration::from_millis(59500));
        assert!(state.tick(later + Duration::from_secs(60)));
        assert!(!state.tick(later + Duration::from_secs(61)));
        assert_eq!(digits(Duration::from_secs(7201)), "2:00:01");
    }
}
