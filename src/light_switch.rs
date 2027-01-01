//! Explicit GNOME appearance changes with an opt-in, session-scoped schedule.
use crate::common::*;
use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, rc::Rc, time::Duration};

const SCHEMA: &str = "org.gnome.desktop.interface";
const KEY: &str = "color-scheme";
const DEFAULT: &str = "default";
const LIGHT: &str = "prefer-light";
const DARK: &str = "prefer-dark";

fn scheduled(minute: u32, light: u32, dark: u32) -> Option<&'static str> {
    if [minute, light, dark].iter().any(|&m| m >= 1440) || light == dark {
        return None;
    }
    let is_light = if light < dark {
        minute >= light && minute < dark
    } else {
        minute >= light || minute < dark
    };
    Some(if is_light { LIGHT } else { DARK })
}
#[derive(Debug)]
struct Active {
    original: Option<glib::Variant>,
    last: Option<String>,
    schedule: Option<(u32, u32)>,
}
struct State {
    settings: gio::Settings,
    active: RefCell<Option<Active>>,
    timer: RefCell<Option<glib::SourceId>>,
    status: gtk::Label,
    restore: gtk::Button,
    start: gtk::Button,
    controls: BoxUi,
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        // Closing restores only an active schedule; manual changes are explicit.
        if self
            .active
            .borrow()
            .as_ref()
            .is_some_and(|a| a.schedule.is_some())
        {
            let _ = self.restore_original();
        }
    }
}
fn settings() -> Option<gio::Settings> {
    let schema = gio::SettingsSchemaSource::default()?.lookup(SCHEMA, true)?;
    if !schema.has_key(KEY) {
        return None;
    }
    let key = schema.key(KEY);
    if [DEFAULT, LIGHT, DARK]
        .iter()
        .any(|v| !key.range_check(&v.to_variant()))
    {
        return None;
    }
    Some(gio::Settings::new_full(
        &schema,
        gio::SettingsBackend::NONE,
        None,
    ))
}
fn write_checked(settings: &gio::Settings, value: &str) -> Result<(), String> {
    if !matches!(value, DEFAULT | LIGHT | DARK) || !settings.is_writable(KEY) {
        return Err("The desktop appearance setting is unavailable or locked.".into());
    }
    settings.set_string(KEY, value).map_err(|e| e.to_string())?;
    if settings.string(KEY).as_str() != value {
        return Err("The desktop did not confirm the requested appearance.".into());
    }
    Ok(())
}
fn restore_checked(settings: &gio::Settings, active: Active) -> Result<(), String> {
    if let Some(last) = active.last.as_deref() {
        if settings.string(KEY).as_str() != last {
            return Err("Appearance changed elsewhere; that newer setting was left alone.".into());
        }
        if !settings.is_writable(KEY) {
            return Err("Appearance is locked and could not be restored.".into());
        }
        match active.original.as_ref() {
            Some(value) => settings.set_value(KEY, value).map_err(|e| e.to_string())?,
            None => settings.reset(KEY),
        }
        if settings.user_value(KEY) != active.original {
            return Err("Desktop did not confirm restoration.".into());
        }
    }
    Ok(())
}
impl State {
    fn baseline(&self, schedule: Option<(u32, u32)>) -> Active {
        Active {
            original: self.settings.user_value(KEY),
            last: None,
            schedule,
        }
    }
    fn apply(&self, value: &str) -> Result<(), String> {
        write_checked(&self.settings, value)?;
        if let Some(active) = self.active.borrow_mut().as_mut() {
            active.last = Some(value.into());
        }
        Ok(())
    }
    fn unchanged(&self) -> bool {
        self.active
            .borrow()
            .as_ref()
            .and_then(|a| a.last.as_deref())
            .is_none_or(|last| self.settings.string(KEY).as_str() == last)
    }
    fn restore_original(&self) -> Result<(), String> {
        let Some(active) = self.active.borrow_mut().take() else {
            return Ok(());
        };
        restore_checked(&self.settings, active)
    }
    fn stop(&self, restore: bool) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        let result = if restore {
            self.restore_original()
        } else {
            self.active.borrow_mut().take();
            Ok(())
        };
        self.controls.set_sensitive(true);
        self.start.set_sensitive(true);
        self.restore.set_sensitive(false);
        self.status.set_text(&result.err().unwrap_or_else(|| {
            format!("Current desktop preference: {}", self.settings.string(KEY))
        }));
    }
    fn tick(&self) -> bool {
        if !self.unchanged() {
            self.active.borrow_mut().take();
            self.status.set_text("Appearance changed elsewhere. Schedule stopped without overwriting the newer setting.");
            self.controls.set_sensitive(true);
            self.start.set_sensitive(true);
            self.restore.set_sensitive(false);
            return false;
        }
        let Some((light, dark)) = self.active.borrow().as_ref().and_then(|a| a.schedule) else {
            return false;
        };
        let Ok(now) = glib::DateTime::now_local() else {
            self.status.set_text("Could not read local time.");
            return true;
        };
        let minute = (now.hour() * 60 + now.minute()) as u32;
        let Some(value) = scheduled(minute, light, dark) else {
            return false;
        };
        if (self.settings.string(KEY).as_str() != value
            || self
                .active
                .borrow()
                .as_ref()
                .is_some_and(|a| a.last.is_none()))
            && let Err(e) = self.apply(value)
        {
            self.status.set_text(&e);
            return false;
        }
        self.status.set_text(&format!(
            "Schedule active · {value}. Keep this app open or minimized."
        ));
        true
    }
}
pub fn page() -> BoxUi {
    let (p, _) = crate::common::page(
        "Light Switch",
        "Switch GNOME's desktop appearance or use a daily local-time schedule while this app is open. The app's own theme remains independent.",
    );
    let Some(settings) = settings() else {
        p.append(&body("This desktop does not expose the GNOME color-scheme setting. Light Switch is unavailable here."));
        return wrapped(&p);
    };
    let status = body(&format!(
        "Current desktop preference: {}",
        settings.string(KEY)
    ));
    let controls = section("Manual appearance");
    let buttons = row(8);
    let light = button("Light", "");
    let dark = button("Dark", "");
    let default = button("Desktop default", "");
    for b in [&light, &dark, &default] {
        buttons.append(b);
    }
    controls.append(&buttons);
    let times = row(8);
    let light_h = gtk::SpinButton::with_range(0., 23., 1.);
    light_h.set_value(7.);
    let light_m = gtk::SpinButton::with_range(0., 59., 1.);
    let dark_h = gtk::SpinButton::with_range(0., 23., 1.);
    dark_h.set_value(19.);
    let dark_m = gtk::SpinButton::with_range(0., 59., 1.);
    times.append(&field("Light hour", &light_h));
    times.append(&field("Minute", &light_m));
    times.append(&field("Dark hour", &dark_h));
    times.append(&field("Minute", &dark_m));
    controls.append(&times);
    p.append(&controls);
    let actions = row(8);
    let start = button("Start daily schedule", "primary");
    let restore = button("Stop / restore prior setting", "");
    restore.set_sensitive(false);
    actions.append(&start);
    actions.append(&restore);
    p.append(&actions);
    p.append(&status);
    let state = Rc::new(State {
        settings,
        active: Default::default(),
        timer: Default::default(),
        status,
        restore,
        start,
        controls,
    });
    for (b, value) in [(light, LIGHT), (dark, DARK), (default, DEFAULT)] {
        b.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| {
                if !state.unchanged() {
                    state.active.borrow_mut().take();
                }
                if state.active.borrow().is_none() {
                    state.active.replace(Some(state.baseline(None)));
                }
                match state.apply(value) {
                    Ok(()) => {
                        state.restore.set_sensitive(true);
                        state
                            .status
                            .set_text(&format!("Desktop confirmed: {value}."));
                    }
                    Err(e) => state.status.set_text(&e),
                }
            }
        ));
    }
    state.start.connect_clicked(glib::clone!(
        #[weak]
        state,
        move |_| {
            let l = (light_h.value_as_int() * 60 + light_m.value_as_int()) as u32;
            let d = (dark_h.value_as_int() * 60 + dark_m.value_as_int()) as u32;
            if scheduled(0, l, d).is_none() {
                state.status.set_text("Choose distinct transition times.");
                return;
            }
            if state.active.borrow().is_some() {
                state.stop(true);
            }
            state.active.replace(Some(state.baseline(Some((l, d)))));
            if !state.tick() {
                state.stop(true);
                return;
            }
            state.controls.set_sensitive(false);
            state.start.set_sensitive(false);
            state.restore.set_sensitive(true);
            let id = glib::timeout_add_local(
                Duration::from_secs(15),
                glib::clone!(
                    #[weak]
                    state,
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        if state.tick() {
                            glib::ControlFlow::Continue
                        } else {
                            // Do not try to remove the source currently executing.
                            state.timer.take();
                            if state.active.borrow().is_some() {
                                state.stop(true);
                            }
                            glib::ControlFlow::Break
                        }
                    }
                ),
            );
            state.timer.replace(Some(id));
        }
    ));
    state.restore.connect_clicked(glib::clone!(
        #[weak]
        state,
        move |_| state.stop(true)
    ));
    // Keep the state alive with the page; weak button and timer bindings avoid a cycle.
    p.connect_unrealize(glib::clone!(
        #[strong]
        state,
        move |_| {
            if state
                .active
                .borrow()
                .as_ref()
                .is_some_and(|a| a.schedule.is_some())
            {
                state.stop(true);
            }
        }
    ));
    wrapped(&p)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_memory_settings_restore_and_external_change() {
        let Some(schema) =
            gio::SettingsSchemaSource::default().and_then(|s| s.lookup(SCHEMA, true))
        else {
            assert!(
                std::env::var_os("PT_REQUIRE_GNOME_SCHEMA").is_none(),
                "GNOME schema required"
            );
            return;
        };
        let backend = gio::memory_settings_backend_new();
        let settings = gio::Settings::new_full(&schema, Some(&backend), None);
        let original = settings.user_value(KEY);
        write_checked(&settings, DARK).unwrap();
        restore_checked(
            &settings,
            Active {
                original: original.clone(),
                last: Some(DARK.into()),
                schedule: None,
            },
        )
        .unwrap();
        assert_eq!(settings.user_value(KEY), original);
        write_checked(&settings, DARK).unwrap();
        write_checked(&settings, LIGHT).unwrap();
        assert!(
            restore_checked(
                &settings,
                Active {
                    original,
                    last: Some(DARK.into()),
                    schedule: None
                }
            )
            .is_err()
        );
        assert_eq!(settings.string(KEY).as_str(), LIGHT);
        assert!(write_checked(&settings, "invalid").is_err());
    }
    #[test]
    fn schedule_covers_boundaries_and_midnight() {
        assert_eq!(scheduled(419, 420, 1140), Some(DARK));
        assert_eq!(scheduled(420, 420, 1140), Some(LIGHT));
        assert_eq!(scheduled(1140, 420, 1140), Some(DARK));
        assert_eq!(scheduled(0, 1320, 360), Some(LIGHT));
        assert_eq!(scheduled(360, 1320, 360), Some(DARK));
        assert_eq!(scheduled(0, 360, 360), None);
        assert_eq!(scheduled(1440, 360, 720), None);
    }
}
