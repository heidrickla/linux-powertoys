use crate::common::*;
use gtk::{glib, prelude::*};
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use std::rc::Rc;

fn parse_stamp(input: &str, unit: u32, zone: &TimeZone) -> Result<Timestamp, &'static str> {
    let s = input.trim();
    if s.is_empty() {
        return Err("Paste a timestamp or choose Now.");
    }
    if let Ok(i) = s.parse::<i64>() {
        let digits = s.trim_start_matches(['-', '+']).len();
        return match (unit, digits) {
            (1, _) | (0, 1..=10) => Timestamp::from_second(i),
            (2, _) | (0, 13) => Timestamp::from_millisecond(i),
            (3, _) | (0, 16) => Timestamp::from_microsecond(i),
            (4, _) | (0, 19) => Timestamp::from_nanosecond(i128::from(i)),
            _ => return Err("Choose the Unix unit for this number."),
        }
        .map_err(|_| "That date is outside the supported range.");
    }
    if let Ok(t) = s.parse::<Timestamp>() {
        return Ok(t);
    }
    let dt = s.parse::<DateTime>().map_err(
        |_| "Use a Unix number or an ISO date and time, for example 2026-12-24 14:00:00.",
    )?;
    // A civil parser can drop an explicit zone. Require a plain wall clock here.
    if s.get(10..).is_none_or(|clock| {
        !clock
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, 'T' | 't' | ' ' | ':' | '.' | ','))
    }) {
        return Err("Use a UTC offset like -06:00 or a plain date and time.");
    }
    zone.to_ambiguous_timestamp(dt)
        .unambiguous()
        .map_err(|_| "This clock time is skipped or occurs twice. Supply an explicit UTC offset.")
}

fn rows(t: Timestamp, local: &TimeZone, other: &TimeZone) -> [String; 6] {
    let show = |z: &TimeZone| {
        t.to_zoned_datetime(z.clone())
            .strftime("%a, %d %b %Y  %H:%M:%S%.f  %Z  (%:z)")
            .to_string()
    };
    [
        show(local),
        t.to_string(),
        show(other),
        t.as_second().to_string(),
        t.as_millisecond().to_string(),
        t.as_nanosecond().to_string(),
    ]
}

pub fn page(note: &Notice) -> BoxUi {
    let local = TimeZone::system();
    let (p, head) = crate::common::page(
        "Time translator",
        "Match a log entry to your clock, UTC and another time zone.",
    );
    let now = action("Now", "appointment-new", "primary");
    head.append(&now);
    let editor = section("");
    let instant = entry("2026-12-24T18:00:00Z or 1798135200");
    instant.set_max_length(120);
    instant.add_css_class("tape");
    let instant_row = row(8);
    let paste = action("Paste", "edit-paste", "");
    instant_row.append(&instant);
    instant_row.append(&paste);
    editor.append(&field("Timestamp", &instant_row));
    let options = row(12);
    let from = choice(&["Local time", "UTC", "Other zone"], 0);
    let unit = choice(
        &[
            "Auto",
            "Seconds",
            "Milliseconds",
            "Microseconds",
            "Nanoseconds",
        ],
        0,
    );
    let zone = entry("Europe/London");
    zone.set_text("Europe/London");
    zone.set_max_length(80);
    options.append(&field("If no offset", &from));
    options.append(&field("Unix unit", &unit));
    options.append(&field("Other time zone", &zone));
    editor.append(&options);
    let message = body("Choose Now to use the current time.");
    message.set_max_width_chars(88);
    editor.append(&message);
    p.append(&editor);
    let values = section("");
    let mut labels = vec![];
    let mut names = vec![];
    for title in [
        "Local",
        "UTC (ISO 8601)",
        "Other zone",
        "Unix seconds",
        "Unix milliseconds",
        "Unix nanoseconds",
    ] {
        if !labels.is_empty() {
            values.append(&divider());
        }
        let r = row(14);
        let k = label(title, "muted");
        k.set_width_chars(18);
        k.set_ellipsize(gtk::pango::EllipsizeMode::End);
        r.append(&k);
        names.push(k);
        let v = line("", "tape");
        v.set_selectable(true);
        r.append(&v);
        r.append(&copy_button(&v, note));
        values.append(&r);
        labels.push(v);
    }
    p.append(&values);
    let update = Rc::new(glib::clone!(
        #[weak]
        instant,
        #[weak]
        from,
        #[weak]
        zone,
        #[weak]
        unit,
        #[weak]
        values,
        #[weak]
        message,
        move || {
            let result = (|| {
                let other = TimeZone::get(zone.text().trim())
                    .map_err(|_| "Enter a time zone such as Europe/London or Asia/Tokyo.")?;
                let input_zone = match from.selected() {
                    0 => &local,
                    1 => &TimeZone::UTC,
                    _ => &other,
                };
                let stamp = parse_stamp(&instant.text(), unit.selected(), input_zone)?;
                let display = rows(stamp, &local, &other);
                let name = other.iana_name().unwrap_or("Other zone");
                names[2].set_text(name);
                names[2].set_tooltip_text(Some(name));
                for (v, s) in labels.iter().zip(display) {
                    v.set_text(&s);
                    v.set_tooltip_text(Some(&s));
                }
                Ok::<(), &'static str>(())
            })();
            values.set_visible(result.is_ok());
            toggle_style(&message, "warn", result.is_err());
            message.set_text(&result.err().map(str::to_string).unwrap_or_else(|| {
                format!(
                    "Local zone is {}. An explicit UTC offset always takes priority.",
                    local.iana_name().unwrap_or("the system default")
                )
            }));
        }
    ));
    instant.connect_changed(glib::clone!(
        #[strong]
        update,
        move |_| update()
    ));
    zone.connect_changed(glib::clone!(
        #[strong]
        update,
        move |_| update()
    ));
    from.connect_selected_notify(glib::clone!(
        #[strong]
        update,
        move |_| update()
    ));
    unit.connect_selected_notify(move |_| update());
    now.connect_clicked(glib::clone!(
        #[weak]
        instant,
        move |_| {
            instant.set_text(&format!("{:.0}", Timestamp::now()));
            instant.grab_focus();
            instant.select_region(0, -1);
        }
    ));
    paste.connect_clicked(glib::clone!(
        #[weak]
        instant,
        #[strong]
        note,
        move |_| {
            let n = note.clone();
            note.paste(move |s| {
                if s.trim().len() > 120 {
                    n.show("Paste one timestamp at a time.");
                    return;
                }
                instant.set_text(s.trim());
            });
        }
    ));
    now.emit_clicked();
    wrapped(&p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn different_encodings_name_one_instant() {
        let local = TimeZone::get("America/Chicago").unwrap();
        for input in [
            "1970-01-01T00:00:01Z",
            "1969-12-31 18:00:01",
            "1970-01-01T02:00:01+02:00",
            "1",
        ] {
            assert_eq!(parse_stamp(input, 0, &local).unwrap().as_second(), 1);
        }
        for (u, s) in [
            (0, "1000000000"),
            (0, "1000000000000"),
            (0, "1000000000000000"),
            (0, "1000000000000000000"),
            (2, "1000000000000"),
        ] {
            assert_eq!(
                parse_stamp(s, u, &local).unwrap().as_second(),
                1_000_000_000
            );
        }
        assert!(parse_stamp("10000000000", 0, &local).is_err());
        assert_eq!(
            parse_stamp("-500", 2, &local).unwrap().as_millisecond(),
            -500
        );
        let result = rows(Timestamp::from_second(1).unwrap(), &local, &TimeZone::UTC);
        assert!(
            result[0].contains("18:00:01") && result[0].contains("-06:00"),
            "{result:?}"
        );
        assert_eq!(result[1], "1970-01-01T00:00:01Z");
    }
    #[test]
    fn spring_gap_and_autumn_repeat_are_not_guessed() {
        let zone = TimeZone::get("America/Chicago").unwrap();
        assert!(parse_stamp("2026-03-08 02:15:00", 0, &zone).is_err());
        assert!(parse_stamp("2026-11-01 01:30:00", 0, &zone).is_err());
        assert_ne!(
            parse_stamp("2026-11-01T01:30:00-05:00", 0, &zone).unwrap(),
            parse_stamp("2026-11-01T01:30:00-06:00", 0, &zone).unwrap()
        );
    }
}
