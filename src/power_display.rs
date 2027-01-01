//! GNOME monitor information and compositor-advertised backlight controls.
//! A connector or EDID alone is not proof of DDC/CI capability.
use crate::common::*;
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

const BUS: &str = "org.gnome.Mutter.DisplayConfig";
const PATH: &str = "/org/gnome/Mutter/DisplayConfig";
#[derive(Clone, Debug, PartialEq, Eq)]
struct Backlight {
    serial: u32,
    connector: String,
    min: i32,
    max: i32,
    value: i32,
}
impl Backlight {
    fn floor(&self) -> i32 {
        self.min + ((self.max - self.min) / 20).max(1)
    }
}
fn parse_backlights(raw: &glib::Variant) -> Result<Vec<Backlight>, String> {
    let (serial, entries) = raw
        .get::<(u32, Vec<HashMap<String, glib::Variant>>)>()
        .ok_or("Unexpected GNOME Backlight property.")?;
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for entry in entries {
        let (Some(connector), Some(true)) = (
            entry.get("connector").and_then(|v| v.get::<String>()),
            entry.get("active").and_then(|v| v.get::<bool>()),
        ) else {
            continue;
        };
        if !seen.insert(connector.clone()) {
            return Err("Ambiguous monitor connector in GNOME backlight property.".into());
        }
        let read = |k: &str| entry.get(k).and_then(|v| v.get::<i32>());
        let (Some(min), Some(max), Some(value)) = (read("min"), read("max"), read("value")) else {
            continue;
        };
        if min < 0 || max <= min || !(min..=max).contains(&value) {
            continue;
        }
        result.push(Backlight {
            serial,
            connector,
            min,
            max,
            value,
        });
    }
    Ok(result)
}
async fn read() -> Result<Vec<Backlight>, String> {
    let bus = gio::bus_get_future(gio::BusType::Session)
        .await
        .map_err(|e| e.to_string())?;
    let result = bus
        .call_future(
            Some(BUS),
            PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&(BUS, "Backlight").to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            2000,
        )
        .await
        .map_err(|e| e.to_string())?;
    let (raw,) = result
        .get::<(glib::Variant,)>()
        .ok_or("GNOME did not return a Backlight variant.")?;
    parse_backlights(&raw)
}
fn exact_current(expected: &Backlight, entries: Vec<Backlight>) -> Result<Backlight, String> {
    let current = entries
        .into_iter()
        .find(|item| item.connector == expected.connector)
        .ok_or("Monitor backlight no longer available.")?;
    if &current != expected {
        return Err("Display or brightness changed elsewhere. Refresh before changing it.".into());
    }
    Ok(current)
}
async fn set(expected: &Backlight, value: i32, restore: bool) -> Result<Backlight, String> {
    let current = exact_current(expected, read().await?)?;
    let floor = if restore {
        current.min
    } else {
        current.floor()
    };
    if !(floor..=current.max).contains(&value) {
        return Err("Requested brightness is outside the safe displayed range.".into());
    }
    let bus = gio::bus_get_future(gio::BusType::Session)
        .await
        .map_err(|e| e.to_string())?;
    bus.call_future(
        Some(BUS),
        PATH,
        BUS,
        "SetBacklight",
        Some(&(current.serial, &current.connector, value).to_variant()),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        2000,
    )
    .await
    .map_err(|e| e.to_string())?;
    let actual = read()
        .await?
        .into_iter()
        .find(|item| item.connector == current.connector)
        .ok_or("Brightness command returned, but monitor readback is unavailable.")?;
    if actual.serial != current.serial || actual.min != current.min || actual.max != current.max {
        return Err("Monitor capability changed during the operation; refresh.".into());
    }
    Ok(actual)
}

fn brightness_controls(info: Backlight, rows: &BoxUi, refresh: &gtk::Button) -> BoxUi {
    let controls = col(6);
    let text = body(&format!(
        "Compositor-reported backlight: {} (hardware range {}–{}).",
        info.value, info.min, info.max
    ));
    controls.append(&text);
    let bar = row(8);
    let slider = gtk::SpinButton::with_range(info.floor() as f64, info.max as f64, 1.);
    slider.set_value(info.value.max(info.floor()) as f64);
    let apply = button("Apply brightness", "");
    let restore = button("Restore prior", "");
    restore.set_sensitive(false);
    bar.append(&slider);
    bar.append(&apply);
    bar.append(&restore);
    controls.append(&bar);
    let expected = Rc::new(RefCell::new(info));
    let prior = Rc::new(RefCell::new(None::<i32>));
    let run = Rc::new(glib::clone!(
        #[weak]
        rows,
        #[weak]
        refresh,
        #[weak]
        slider,
        #[weak]
        apply,
        #[weak]
        restore,
        #[weak]
        text,
        #[strong]
        expected,
        #[strong]
        prior,
        move |revert: bool| {
            let value = if revert {
                let Some(v) = *prior.borrow() else {
                    return;
                };
                v
            } else {
                slider.value_as_int()
            };
            let before = expected.borrow().clone();
            rows.set_sensitive(false);
            refresh.set_sensitive(false);
            apply.set_sensitive(false);
            restore.set_sensitive(false);
            slider.set_sensitive(false);
            text.set_text("Verifying live backlight and applying request…");
            glib::spawn_future_local(glib::clone!(
                #[weak]
                rows,
                #[weak]
                refresh,
                #[weak]
                slider,
                #[weak]
                apply,
                #[weak]
                restore,
                #[weak]
                text,
                #[strong]
                expected,
                #[strong]
                prior,
                async move {
                    match set(&before,value,revert).await{
                    Ok(actual)=>{
                        text.set_text(&format!("Backlight readback: {} (requested {}).",actual.value,value));
                        if revert && actual.value==value{prior.take();}else if !revert && prior.borrow().is_none(){prior.replace(Some(before.value));}
                        slider.set_value(actual.value.max(actual.floor()) as f64);
                        expected.replace(actual);
                        apply.set_sensitive(true);slider.set_sensitive(true);restore.set_sensitive(prior.borrow().is_some());
                    }
                    Err(e)=>text.set_text(&format!("{e} Readback may be uncertain; refresh the display list before another change.")),
                }
                    rows.set_sensitive(true);
                    refresh.set_sensitive(true);
                }
            ));
        }
    ));
    apply.connect_clicked(glib::clone!(
        #[strong]
        run,
        move |_| run(false)
    ));
    restore.connect_clicked(move |_| run(true));
    controls
}
fn render(rows: &BoxUi, refresh: &gtk::Button, backlights: Result<Vec<Backlight>, String>) {
    while let Some(child) = rows.first_child() {
        rows.remove(&child);
    }
    let available = backlights.as_ref().ok();
    let Some(display) = gdk::Display::default() else {
        rows.append(&body("No desktop display available."));
        return;
    };
    for (idx, monitor) in display
        .monitors()
        .iter::<gdk::Monitor>()
        .filter_map(Result::ok)
        .enumerate()
    {
        let connector = monitor
            .connector()
            .map(|v| v.to_string())
            .unwrap_or_else(|| format!("Display {}", idx + 1));
        let group = section(&connector);
        let rect = monitor.geometry();
        let rate = monitor.refresh_rate();
        let maker = monitor.manufacturer().unwrap_or_default();
        let model = monitor.model().unwrap_or_default();
        group.append(&body(&format!(
            "{maker} {model} · logical {} × {} at ({}, {}) · scale {} · {}",
            rect.width(),
            rect.height(),
            rect.x(),
            rect.y(),
            monitor.scale_factor(),
            if rate > 0 {
                format!("{:.2} Hz", f64::from(rate) / 1000.)
            } else {
                "refresh unknown".into()
            }
        )));
        if let Some(backlight) =
            available.and_then(|entries| entries.iter().find(|entry| entry.connector == connector))
        {
            group.append(&brightness_controls(backlight.clone(), rows, refresh));
        } else {
            group.append(&body("Brightness not exposed through the compositor for this connector. Physical DDC/CI capability is not verified."));
        }
        rows.append(&group);
    }
    if let Err(e) = backlights {
        rows.append(&body(&format!("GNOME backlight service unavailable: {e}")));
    }
}
pub fn page() -> BoxUi {
    let (p, top) = crate::common::page(
        "Power Display",
        "Inspect visible monitor topology and adjust brightness only when GNOME advertises a supported backlight. Restore prior is available until you refresh. No input, power or mode switching.",
    );
    let refresh = button("Refresh displays", "primary");
    top.append(&refresh);
    let rows = col(10);
    p.append(&rows);
    let load = Rc::new(glib::clone!(
        #[weak]
        rows,
        #[weak]
        refresh,
        move || {
            refresh.set_sensitive(false);
            glib::spawn_future_local(glib::clone!(
                #[weak]
                rows,
                #[weak]
                refresh,
                async move {
                    let result = read().await;
                    render(&rows, &refresh, result);
                    refresh.set_sensitive(true);
                }
            ));
        }
    ));
    refresh.connect_clicked(glib::clone!(
        #[strong]
        load,
        move |_| load()
    ));
    load();
    wrapped(&p)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backlight_requires_real_active_connector_and_valid_bounds() {
        let good = HashMap::from([
            ("connector".to_owned(), "eDP-1".to_variant()),
            ("active".into(), true.to_variant()),
            ("min".into(), 0_i32.to_variant()),
            ("max".into(), 100_i32.to_variant()),
            ("value".into(), 55_i32.to_variant()),
        ]);
        let absent = HashMap::from([
            ("connector".to_owned(), "HDMI-1".to_variant()),
            ("active".into(), true.to_variant()),
        ]);
        let entries = parse_backlights(&(4_u32, vec![good, absent]).to_variant()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].floor(), 5);
        assert!(exact_current(&entries[0], entries.clone()).is_ok());
        let mut changed = entries.clone();
        changed[0].value = 54;
        assert!(exact_current(&entries[0], changed).is_err());
    }
}
