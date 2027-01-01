//! Only request a screenshot after an explicit click; the desktop owns consent.
use futures_channel::oneshot;
use futures_util::future::{Either, select};
use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, collections::HashMap, path::PathBuf};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const ROOT: &str = "/org/freedesktop/portal/desktop";
const REQUEST: &str = "org.freedesktop.portal.Request";
const SCREENSHOT: &str = "org.freedesktop.portal.Screenshot";
type Options = HashMap<String, glib::Variant>;

fn response(value: &glib::Variant) -> Result<Option<PathBuf>, &'static str> {
    let (code, result) = value
        .get::<(u32, Options)>()
        .ok_or("Invalid screenshot response.")?;
    if code == 1 {
        return Ok(None);
    }
    if code != 0 {
        return Err("The desktop declined the screenshot.");
    }
    let uri = result
        .get("uri")
        .and_then(|v| v.get::<String>())
        .ok_or("The desktop did not return a screenshot.")?;
    if !uri.starts_with("file:") {
        return Err("Only local screenshot files are supported.");
    }
    let (path, host) = glib::filename_from_uri(&uri).map_err(|_| "Invalid screenshot URI.")?;
    if host
        .as_ref()
        .is_some_and(|h| !h.is_empty() && h.as_str() != "localhost")
        || !path.is_absolute()
    {
        return Err("Only local screenshot files are supported.");
    }
    Ok(Some(path))
}

pub async fn capture() -> Result<Option<PathBuf>, &'static str> {
    let bus = gio::bus_get_future(gio::BusType::Session)
        .await
        .map_err(|_| "No desktop bus.")?;
    let query = bus
        .call_future(
            Some(PORTAL),
            ROOT,
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&(SCREENSHOT, "version").to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            4000,
        )
        .await
        .map_err(|_| "Interactive screenshots are unavailable. Open or paste an image instead.")?;
    let version = query
        .get::<(glib::Variant,)>()
        .and_then(|v| v.0.get::<u32>())
        .unwrap_or(0);
    if version < 2 {
        return Err("This desktop does not support interactive screenshot requests.");
    }
    let token = format!("powertoys_{}", glib::uuid_string_random().replace('-', "_"));
    let unique = bus.unique_name().ok_or("No desktop identity.")?;
    let sender = unique.trim_start_matches(':').replace('.', "_");
    let path = format!("{ROOT}/request/{sender}/{token}");
    let options = Options::from([
        ("handle_token".to_string(), token.to_variant()),
        ("interactive".to_string(), true.to_variant()),
    ]);
    let (tx, rx) = oneshot::channel();
    let tx = RefCell::new(Some(tx));
    let _subscription = bus.subscribe_to_signal(
        Some(PORTAL),
        Some(REQUEST),
        Some("Response"),
        Some(&path),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            if let Some(channel) = tx.take() {
                let _ = channel.send(response(signal.parameters));
            }
        },
    );
    let handle = bus
        .call_future(
            Some(PORTAL),
            ROOT,
            SCREENSHOT,
            "Screenshot",
            Some(&("", options).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            4000,
        )
        .await
        .ok()
        .and_then(|v| v.get::<(glib::variant::ObjectPath,)>())
        .map(|v| v.0);
    if !handle.as_ref().is_some_and(|h| h.as_str() == path) {
        close(&bus, &path).await;
        return Err("The desktop could not start an interactive screenshot.");
    }
    match select(rx, glib::timeout_future_seconds(90)).await {
        Either::Left((Ok(value), _)) => value,
        _ => {
            close(&bus, &path).await;
            Err("No screenshot selected within 90 seconds.")
        }
    }
}
async fn close(bus: &gio::DBusConnection, path: &str) {
    let _ = bus
        .call_future(
            Some(PORTAL),
            path,
            REQUEST,
            "Close",
            None,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            1000,
        )
        .await;
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accept_only_successful_local_file_results() {
        let result = |code, uri: &str| {
            response(&(code, Options::from([("uri".into(), uri.to_variant())])).to_variant())
        };
        assert_eq!(
            result(0u32, "file:///tmp/a%20b.png").unwrap(),
            Some(PathBuf::from("/tmp/a b.png"))
        );
        assert_eq!(result(1u32, "https://example.org/image").unwrap(), None);
        for uri in [
            "https://example.org/image",
            "file://other.example/tmp/foo",
            "file:relative",
            "file:///tmp/a%00b",
        ] {
            assert!(result(0u32, uri).is_err(), "{uri}");
        }
        assert!(result(2u32, "file:///tmp/foo").is_err());
        assert!(response(&"bad".to_variant()).is_err());
        assert!(response(&(0u32, Options::new()).to_variant()).is_err());
    }
}
