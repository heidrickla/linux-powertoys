use crate::layout::{Monitor, Status};
use gtk::{gdk, gio, glib, prelude::*};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

pub const SHELL: &str = "org.gnome.Shell";
pub const INTERFACE: &str = "com.heidrickla.LinuxPowerToys.Desk";
pub const PATH: &str = "/com/heidrickla/LinuxPowerToys/Desk";

pub fn displays() -> Vec<Monitor> {
    let Some(d) = gdk::Display::default() else {
        return vec![];
    };
    let list = d
        .monitors()
        .iter::<gdk::Monitor>()
        .filter_map(Result::ok)
        .enumerate()
        .map(|(i, m)| {
            let rect = m.geometry();
            Monitor {
                index: i as i32,
                connector: m
                    .connector()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| format!("Display-{i}")),
                x: rect.x(),
                y: rect.y(),
                width: rect.width(),
                height: rect.height(),
                primary: false,
            }
        })
        .collect();
    Monitor::logical(list)
}

pub struct DisplayInfo {
    pub width: i32,
    pub height: i32,
    pub rates: String,
    pub detail: String,
}

fn rate_labels(outputs: &mut [(String, i32)]) -> (String, String) {
    outputs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut speeds = Vec::new();
    let mut lines = Vec::new();
    for (port, rate) in outputs {
        if *rate > 0 {
            let hz = format!("{} Hz", rate.saturating_add(500) / 1000);
            lines.push(format!("{port}   {hz}"));
            if speeds.last() != Some(&hz) {
                speeds.push(hz);
            }
        } else {
            lines.push(port.clone());
        }
    }
    let prefix = if lines.len() > 1 { "Mirrored   " } else { "" };
    (
        format!("{prefix}{}", speeds.join(" / ")).trim_end().into(),
        lines.join("\n"),
    )
}

pub fn display_info(connector: &str) -> Option<DisplayInfo> {
    let monitors = gdk::Display::default()?.monitors();
    let outputs = || monitors.iter::<gdk::Monitor>().filter_map(Result::ok);
    let m = outputs().find(|m| m.connector().as_deref() == Some(connector))?;
    let rect = m.geometry();
    let mut rates: Vec<_> = outputs()
        .filter(|o| o.geometry() == rect)
        .filter_map(|o| Some((o.connector()?.to_string(), o.refresh_rate())))
        .collect();
    let (rates, detail) = rate_labels(&mut rates);
    Some(DisplayInfo {
        width: rect.width() * m.scale_factor(),
        height: rect.height() * m.scale_factor(),
        rates,
        detail,
    })
}

pub async fn command<T: DeserializeOwned>(request: Value) -> Result<T, String> {
    let bus = gio::bus_get_future(gio::BusType::Session)
        .await
        .map_err(|e| e.to_string())?;
    let msg = (request.to_string(),).to_variant();
    let raw = bus
        .call_future(
            Some(SHELL),
            PATH,
            INTERFACE,
            "Command",
            Some(&msg),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            2200,
        )
        .await
        .map_err(|e| {
            if e.matches(gio::DBusError::UnknownMethod)
                || e.matches(gio::DBusError::UnknownObject)
                || e.matches(gio::DBusError::ServiceUnknown)
                || e.matches(gio::DBusError::NameHasNoOwner)
            {
                return "Window controls are offline".to_string();
            }
            e.message()
                .rsplit(": ")
                .next()
                .unwrap_or("Could not contact GNOME")
                .to_string()
        })?;
    let (data,) = raw.get::<(String,)>().ok_or("Unexpected GNOME response")?;
    serde_json::from_str(&data).map_err(|_| "The companion needs the matching app version.".into())
}

pub async fn status() -> Result<Status, String> {
    command(json!({"op":"status"})).await
}
pub async fn action(request: Value) -> Result<String, String> {
    let data: Value = command(request).await?;
    data["message"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "GNOME returned an empty response.".into())
}

pub fn companion_note() -> String {
    let path = glib::user_data_dir()
        .join("gnome-shell/extensions/linux-powertoys@heidrickla/extension.js");
    if path.is_file() {
        "You can edit and save layouts now. Sign out and back in once to load window controls, then check that Linux PowerToys is enabled in Extensions.".into()
    } else {
        "Design layouts here. Install the GNOME companion to move and pin windows.".into()
    }
}

#[cfg(test)]
mod tests {
    use super::rate_labels;

    #[test]
    fn shows_mirror_rates_independently_of_port_order() {
        let mut outputs = [("HDMI-1".into(), 59951), ("DP-1".into(), 119998)];
        let labels = rate_labels(&mut outputs);
        assert_eq!(labels.0, "Mirrored   120 Hz / 60 Hz");
        assert_eq!(labels.1, "DP-1   120 Hz\nHDMI-1   60 Hz");
        outputs.reverse();
        assert_eq!(rate_labels(&mut outputs), labels);
        outputs[0].1 = 60000;
        assert_eq!(rate_labels(&mut outputs).0, "Mirrored   60 Hz");
    }

    #[test]
    fn single_output_and_unknown_rates_remain_truthful() {
        assert_eq!(rate_labels(&mut [("DP".into(), 59951)]).0, "60 Hz");
        assert_eq!(
            rate_labels(&mut [("DP".into(), 0)]),
            ("".into(), "DP".into())
        );
    }
}
