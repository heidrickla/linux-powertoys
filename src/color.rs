use crate::common::*;
use futures_channel::oneshot;
use futures_util::future::{Either, select};
use gtk::{gdk, gio, glib, prelude::*};
use pixel_lab::contrast_ratio;
use std::{cell::RefCell, collections::HashMap, rc::Rc};
type Rgb = [u8; 3];

pub fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}
fn parse_hex(value: &str) -> Option<Rgb> {
    let text = value.trim();
    let text = text.strip_prefix('#').unwrap_or(text);
    if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(text, 16).ok()?;
    match text.len() {
        3 => Some([
            ((n >> 8) & 15) as u8 * 17,
            ((n >> 4) & 15) as u8 * 17,
            (n & 15) as u8 * 17,
        ]),
        6 => Some([(n >> 16) as u8, (n >> 8) as u8, n as u8]),
        _ => None,
    }
}
fn hsl(rgb: Rgb) -> String {
    let [r, g, b] = rgb.map(|n| f64::from(n) / 255.);
    let top = r.max(g).max(b);
    let low = r.min(g).min(b);
    let delta = top - low;
    let l = (top + low) / 2.;
    let s = if delta == 0. {
        0.
    } else {
        delta / (1. - (2. * l - 1.).abs())
    };
    let h = if delta == 0. {
        0.
    } else if r == top {
        ((g - b) / delta).rem_euclid(6.)
    } else if g == top {
        (b - r) / delta + 2.
    } else {
        (r - g) / delta + 4.
    };
    format!(
        "hsl({} {:.1}% {:.1}%)",
        (60. * h).round() as u32 % 360,
        s * 100.,
        l * 100.
    )
}
fn from_srgb(rgb: [f64; 3]) -> Option<Rgb> {
    rgb.iter()
        .all(|x| (0.0..=1.0).contains(x))
        .then(|| rgb.map(|v| (v * 255.).round() as u8))
}

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const REQUEST: &str = "org.freedesktop.portal.Request";
type Options = HashMap<String, glib::Variant>;
fn response(v: &glib::Variant) -> Result<Option<Rgb>, &'static str> {
    let (code, map) = v
        .get::<(u32, Options)>()
        .ok_or("Invalid desktop response.")?;
    if code == 1 {
        return Ok(None);
    }
    if code != 0 {
        return Err("The desktop declined the request.");
    }
    let (r, g, b) = map
        .get("color")
        .and_then(|v| v.get::<(f64, f64, f64)>())
        .ok_or("The desktop did not return a color.")?;
    from_srgb([r, g, b])
        .map(Some)
        .ok_or("The desktop returned an invalid color.")
}

async fn pick() -> Result<Option<Rgb>, &'static str> {
    // Only request the one pixel explicitly selected in the system overlay.
    let bus = gio::bus_get_future(gio::BusType::Session)
        .await
        .map_err(|_| "No desktop bus.")?;
    let token = format!("powertoys_{}", glib::uuid_string_random().replace('-', "_"));
    let unique = bus.unique_name().ok_or("No desktop identity.")?;
    let sender = unique.trim_start_matches(':').replace('.', "_");
    let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let options = Options::from([("handle_token".to_string(), token.to_variant())]);
    let (tx, rx) = oneshot::channel();
    let tx = RefCell::new(Some(tx));
    // A fast backend can send Response even before PickColor returns the handle.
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
    let result = bus
        .call_future(
            Some(PORTAL),
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Screenshot",
            "PickColor",
            Some(&("", options).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            4000,
        )
        .await
        .map_err(|_| "Screen sampling is unavailable. Select a swatch or enter a hex color.")?;
    let handle = result
        .get::<(glib::variant::ObjectPath,)>()
        .ok_or("Invalid desktop handle.")?
        .0;
    if handle.as_str() != path {
        return Err("Desktop portal cannot match this request.");
    }
    match select(rx, glib::timeout_future_seconds(90)).await {
        Either::Left((Ok(v), _)) => v,
        _ => {
            let _ = bus
                .call_future(
                    Some(PORTAL),
                    &path,
                    REQUEST,
                    "Close",
                    None,
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    1000,
                )
                .await;
            Err("No pixel selected within 90 seconds.")
        }
    }
}

fn swatch_color(area: &gtk::DrawingArea, rgb: Rgb) {
    let [r, g, b] = rgb.map(|v| f64::from(v) / 255.);
    area.set_draw_func(move |_, cr, w, h| {
        let w = f64::from(w);
        let h = f64::from(h);
        let radius = 9_f64.min(h / 2.).min(w / 2.);
        cr.set_source_rgb(r, g, b);
        for (x, y, start) in [
            (w - radius, radius, -90.),
            (w - radius, h - radius, 0.),
            (radius, h - radius, 90.),
            (radius, radius, 180.),
        ] {
            cr.arc(
                x,
                y,
                radius,
                f64::to_radians(start),
                f64::to_radians(start + 90.),
            );
        }
        cr.close_path();
        let _ = cr.fill();
    });
}
pub fn swatch(rgb: Rgb) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_height(36);
    area.set_content_width(45);
    area.set_hexpand(true);
    swatch_color(&area, rgb);
    area
}

struct Well {
    panel: BoxUi,
    value: gtk::Entry,
}
fn well(title: &str, initial: Rgb, note: &Notice) -> Well {
    let panel = section("");
    let cap = row(4);
    cap.append(&label(title, "heading"));
    cap.append(&spacer());
    let screen = action("Pick pixel", "color-select", "");
    screen.update_property(&[gtk::accessible::Property::Label(&format!(
        "Pick {title} on screen"
    ))]);
    cap.append(&screen);
    panel.append(&cap);
    let current = button("", "wellbutton");
    current.set_tooltip_text(Some("Choose a color"));
    current.update_property(&[gtk::accessible::Property::Label(&format!("Choose {title}"))]);
    let area = swatch(initial);
    area.set_content_height(88);
    current.set_child(Some(&area));
    panel.append(&current);
    let hex_row = row(5);
    let value = entry("#RGB or #RRGGBB");
    value.add_css_class("tape");
    value.update_property(&[gtk::accessible::Property::Label(&format!("{title} hex"))]);
    let copy = icon_button("edit-copy", "Copy hex color");
    copy.connect_clicked(glib::clone!(
        #[strong]
        note,
        #[weak]
        value,
        move |_| if let Some(c) = parse_hex(&value.text()) {
            note.copy(&hex(c));
        }
    ));
    hex_row.append(&value);
    hex_row.append(&copy);
    panel.append(&hex_row);
    let rgb = line("", "mono");
    let hsl_text = line("", "mono");
    let mut copy_buttons = vec![];
    for v in [&rgb, &hsl_text] {
        let info = row(6);
        info.append(v);
        v.set_selectable(true);
        let b = copy_button(v, note);
        info.append(&b);
        copy_buttons.push(b);
        panel.append(&info);
    }
    value.connect_changed(glib::clone!(
        #[weak]
        area,
        #[weak]
        copy,
        #[weak]
        rgb,
        #[weak]
        hsl_text,
        move |entry| {
            let color = parse_hex(&entry.text());
            area.set_visible(color.is_some());
            copy.set_sensitive(color.is_some());
            for b in &copy_buttons {
                b.set_sensitive(color.is_some());
            }
            if let Some(c @ [r, g, b]) = color {
                swatch_color(&area, c);
                rgb.set_text(&format!("rgb({r} {g} {b})"));
                hsl_text.set_text(&hsl(c));
            } else {
                rgb.set_text("Use #RGB or #RRGGBB");
                hsl_text.set_text("");
            }
        }
    ));
    value.set_text(&hex(initial));
    screen.connect_clicked(glib::clone!(
        #[weak]
        value,
        #[strong]
        note,
        move |button| {
            let button = button.clone();
            button.set_sensitive(false);
            let note = note.clone();
            glib::spawn_future_local(async move {
                match pick().await {
                    Ok(Some(c)) => value.set_text(&hex(c)),
                    Ok(None) => (),
                    Err(e) => note.show(e),
                }
                button.set_sensitive(true);
            });
        }
    ));
    current.connect_clicked(glib::clone!(
        #[weak]
        value,
        move |b| {
            let parent = b.root().and_downcast::<gtk::Window>();
            let dialog = gtk::ColorDialog::builder()
                .with_alpha(false)
                .title("Choose color")
                .build();
            let [r, g, b] = parse_hex(&value.text())
                .unwrap_or(initial)
                .map(|c| f32::from(c) / 255.);
            glib::spawn_future_local(async move {
                if let Ok(chosen) = dialog
                    .choose_rgba_future(parent.as_ref(), Some(&gdk::RGBA::new(r, g, b, 1.)))
                    .await
                    && let Some(rgb) =
                        from_srgb([chosen.red(), chosen.green(), chosen.blue()].map(f64::from))
                {
                    value.set_text(&hex(rgb));
                }
            });
        }
    ));
    Well { panel, value }
}

pub fn page(note: &Notice) -> BoxUi {
    let (p, head) = crate::common::page(
        "Color picker",
        "Sample a pixel, choose a swatch or enter a hex code. Check the pair for readability.",
    );
    let swap = action("Swap", "object-flip-horizontal", "");
    head.append(&swap);
    let pair = row(14);
    pair.set_homogeneous(true);
    let first = well("Foreground", [118, 225, 212], note);
    let second = well("Background", [20, 29, 46], note);
    pair.append(&first.panel);
    pair.append(&second.panel);
    p.append(&pair);
    let result = section("");
    let content = row(15);
    let sample = gtk::Overlay::new();
    let face = swatch([0; 3]);
    face.set_content_height(108);
    sample.set_child(Some(&face));
    let large = label("", "clock");
    sample.add_overlay(&large);
    large.set_halign(gtk::Align::Center);
    let text = col(6);
    let ratio = label("", "big");
    let grade = label("", "caption");
    let tip = body("Tested against the WCAG 2 text contrast thresholds.");
    text.append(&ratio);
    text.append(&grade);
    text.append(&tip);
    content.append(&sample);
    content.append(&text);
    content.set_homogeneous(true);
    result.append(&content);
    p.append(&result);
    let foreground = first.value;
    let background = second.value;
    let update = Rc::new(glib::clone!(
        #[weak]
        foreground,
        #[weak]
        background,
        #[weak]
        face,
        #[weak]
        ratio,
        #[weak]
        grade,
        #[weak]
        large,
        #[weak]
        tip,
        move || {
            let pair = parse_hex(&foreground.text()).zip(parse_hex(&background.text()));
            face.set_visible(pair.is_some());
            large.set_visible(pair.is_some());
            if let Some((a, b)) = pair {
                let score = contrast_ratio(a, b);
                ratio.set_text(&format!("{score:.2} : 1"));
                grade.set_text(if score >= 7. {
                    "AAA for normal text"
                } else if score >= 4.5 {
                    "AA for normal text"
                } else if score >= 3. {
                    "AA for large text only"
                } else {
                    "Too little contrast"
                });
                tip.set_text("WCAG 2 uses 4.5 : 1 for normal text and 3 : 1 for large text.");
                toggle_style(&grade, "good", score >= 4.5);
                toggle_style(&grade, "warn", score < 4.5);
                large.set_markup(&format!("<span foreground=\"{}\">Aa</span>", hex(a)));
                swatch_color(&face, b);
            } else {
                ratio.set_text("Check both colors");
                grade.set_text("");
                tip.set_text("Enter three or six hexadecimal digits.");
            }
        }
    ));
    update();
    foreground.connect_changed(glib::clone!(
        #[strong]
        update,
        move |_| update()
    ));
    background.connect_changed(move |_| update());
    swap.connect_clicked(glib::clone!(
        #[weak]
        foreground,
        #[weak]
        background,
        move |_| {
            let old = foreground.text();
            let new = background.text();
            foreground.set_text(&new);
            background.set_text(&old);
        }
    ));
    wrapped(&p)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn syntax_channels_and_hue() {
        assert_eq!(parse_hex("#Fa9"), Some([255, 170, 153]));
        assert_eq!(parse_hex("  fFaA99  "), Some([255, 170, 153]));
        for s in ["#F", "#4444", "…", "##ABC", "00ff0000", "+44"] {
            assert_eq!(parse_hex(s), None);
        }
        assert_eq!(hsl([255, 0, 255]), "hsl(300 100.0% 50.0%)");
        assert_eq!(hsl([0; 3]), "hsl(0 0.0% 0.0%)");
    }
    #[test]
    fn screen_requires_a_valid_pixel_and_permission() {
        let test = |status: u32, r: f64| {
            response(
                &(
                    status,
                    Options::from([("color".into(), (r, 0.5_f64, 1.0_f64).to_variant())]),
                )
                    .to_variant(),
            )
        };
        assert_eq!(test(0, 0.).unwrap(), Some([0, 128, 255]));
        assert_eq!(test(1, 0.).unwrap(), None);
        assert!(test(2, 0.).is_err());
        assert!(test(0, 1.1).is_err());
        assert!(test(0, f64::NAN).is_err());
        assert!(response(&"bad".to_variant()).is_err());
    }
}
