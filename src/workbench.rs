use crate::{common::*, latest::Latest};
use gtk::{glib, prelude::*};
use quick_tools::{TextOperation as Op, calculate, transform};
use std::{rc::Rc, time::Duration};

fn text_help(op: Op) -> &'static str {
    match op {
        Op::RemoveTracking => {
            "Paste a link to strip common marketing tags. Recognized signed links stay intact."
        }
        Op::UnwrapUrl => "Reveal the destination of a redirect link without opening it.",
        Op::PrettyJson | Op::MinifyJson => {
            "Validate and reformat JSON. All processing happens on this computer."
        }
        Op::UniqueLines => "Keep the first copy of each line in its original position.",
        Op::SortLines => "Sort lines by their exact text, including spaces and punctuation.",
        _ => "Try a phrase or identifier. Choose Use result to apply another change.",
    }
}

pub fn text(note: &Notice) -> BoxUi {
    let (p, head) = page(
        "Text workbench",
        "Clean links, reformat JSON and reshape text. Nothing is sent or saved.",
    );
    let clean = button("Clear", "");
    head.append(&clean);
    let transform_bar = row(9);
    let names: Vec<_> = Op::ALL.iter().map(|x| x.label()).collect();
    let mode = choice(&names, 0);
    mode.update_property(&[gtk::accessible::Property::Label("Text operation")]);
    transform_bar.append(&mode);
    for (op, caption) in [
        (Op::RemoveTracking, "Clean link"),
        (Op::PrettyJson, "Format JSON"),
        (Op::UniqueLines, "Unique lines"),
        (Op::SnakeCase, "snake_case"),
    ] {
        let chip = button(caption, "chip");
        chip.connect_clicked(glib::clone!(
            #[weak]
            mode,
            move |_| mode.set_selected(Op::ALL.iter().position(|x| *x == op).unwrap() as u32)
        ));
        transform_bar.append(&chip);
    }
    p.append(&transform_bar);
    let hint = body("");
    hint.set_max_width_chars(97);
    p.append(&hint);
    let side = row(15);
    side.set_homogeneous(true);
    let left = col(9);
    let right = col(9);
    let (input_area, input) = text_area(true, 280);
    let (output_area, output) = text_area(false, 280);
    input.update_property(&[gtk::accessible::Property::Label("Input text")]);
    output.update_property(&[gtk::accessible::Property::Label("Transformed result")]);
    let src = row(7);
    src.append(&label("Input", "heading"));
    src.append(&spacer());
    src.append(&paste_button(&input, note));
    left.append(&src);
    left.append(&input_area);
    let stat = line("", "detail");
    left.append(&stat);
    let dst = row(7);
    dst.append(&label("Result", "heading"));
    dst.append(&spacer());
    let chain = button("Use result", "");
    let copy = action("Copy", "edit-copy", "primary");
    dst.append(&chain);
    dst.append(&copy);
    right.append(&dst);
    right.append(&output_area);
    let msg = line("", "detail");
    right.append(&msg);
    side.append(&left);
    side.append(&right);
    p.append(&side);
    let latest = Latest::default();
    let update = Rc::new(glib::clone!(
        #[weak]
        mode,
        #[weak]
        input,
        #[weak]
        output,
        #[weak]
        copy,
        #[weak]
        chain,
        #[weak]
        stat,
        #[weak]
        msg,
        #[weak]
        hint,
        move || {
            latest.cancel();
            let op = Op::ALL[mode.selected() as usize];
            hint.set_text(text_help(op));
            let buffer = input.buffer();
            let size = buffer.char_count();
            let count = if size > 0 { buffer.line_count() } else { 0 };
            stat.set_text(&format!(
                "{size} character{}    ·    {count} line{}",
                if size == 1 { "" } else { "s" },
                if count == 1 { "" } else { "s" }
            ));
            output.buffer().set_text("");
            copy.set_sensitive(false);
            chain.set_sensitive(false);
            toggle_style(&msg, "warn", false);
            msg.set_tooltip_text(None);
            if size == 0 {
                msg.set_text("Waiting for input");
                return;
            }
            if size as usize > quick_tools::MAX_TEXT_INPUT_BYTES {
                msg.set_text("Text exceeds 1 MiB");
                toggle_style(&msg, "warn", true);
                return;
            }
            msg.set_text("Updating…");
            let text = buffer_text(&buffer);
            latest.run(
                90,
                move || {
                    transform(op, &text).map(|out| {
                        let same = out == text;
                        (out, same)
                    })
                },
                move |res| match res {
                    Ok(Ok((out, same))) => {
                        output.buffer().set_text(&out);
                        copy.set_sensitive(!out.is_empty());
                        chain.set_sensitive(!same && !out.is_empty());
                        msg.set_text(&if same {
                            "No changes needed".into()
                        } else {
                            format!(
                                "{} characters    ·    {} bytes",
                                out.chars().count(),
                                out.len()
                            )
                        });
                    }
                    other => {
                        let error = if let Ok(Err(e)) = other {
                            e.to_string()
                        } else {
                            "Could not process this text".into()
                        };
                        msg.set_text(&error);
                        msg.set_tooltip_text(Some(&error));
                        toggle_style(&msg, "warn", true);
                    }
                },
            );
        }
    ));
    update();
    input.buffer().connect_changed(glib::clone!(
        #[strong]
        update,
        move |_| update()
    ));
    mode.connect_selected_notify(move |_| update());
    copy.connect_clicked(glib::clone!(
        #[weak]
        output,
        #[strong]
        note,
        move |_| note.copy(&buffer_text(&output.buffer()))
    ));
    chain.connect_clicked(glib::clone!(
        #[weak]
        input,
        #[weak]
        output,
        move |_| {
            let buffer = input.buffer();
            buffer.begin_user_action();
            let (mut start, mut end) = buffer.bounds();
            buffer.delete(&mut start, &mut end);
            buffer.insert(&mut start, &buffer_text(&output.buffer()));
            buffer.end_user_action();
        }
    ));
    clean.connect_clicked(glib::clone!(
        #[weak]
        input,
        move |_| {
            let b = input.buffer();
            b.begin_irreversible_action();
            b.set_text("");
            b.end_irreversible_action();
            input.grab_focus();
        }
    ));
    wrapped(&p)
}

fn eta(size: &str, rate: &str, efficiency: u32) -> Option<Duration> {
    let bytes = calculate(&format!("{} to B", size.trim())).ok()?.value;
    let speed = calculate(&format!("{} to B/s", rate.trim())).ok()?.value;
    if bytes <= 0. || speed <= 0. || !(1..=100).contains(&efficiency) {
        return None;
    }
    Duration::try_from_secs_f64((bytes / speed * 100. / f64::from(efficiency)).ceil()).ok()
}

pub fn duration_display(duration: Duration) -> String {
    let t = duration.as_secs();
    let d = t / 86400;
    let h = t / 3600 % 24;
    let m = t / 60 % 60;
    let s = t % 60;
    if d > 0 {
        format!("{d}d {h}h {m}m {s}s")
    } else if h > 0 {
        format!("{h}h {m}m {s}s")
    } else if m > 0 {
        format!("{m}m {s}s")
    } else {
        format!("{s}s")
    }
}
pub fn calculator(note: &Notice) -> BoxUi {
    let (p, header) = page(
        "Calculator",
        "Evaluate an expression, convert units or estimate how long a transfer will take.",
    );
    let shortcut = key("Ctrl K");
    header.append(&shortcut);
    let upper = section("");
    let expr = entry("Try (980 + 44) * 2 or 72 F to C");
    expr.add_css_class("expression");
    expr.set_max_length(4096);
    upper.append(&expr);
    let ans = row(10);
    let out = line("", "value");
    out.add_css_class("accent");
    out.set_selectable(true);
    let copy = action("Copy answer", "edit-copy", "primary");
    copy.connect_clicked(glib::clone!(
        #[weak]
        out,
        #[strong]
        note,
        move |_| note.copy(&out.text())
    ));
    ans.append(&out);
    ans.append(&copy);
    upper.append(&ans);
    let chips = row(8);
    for ex in [
        "2.5 Gbps to MB/s",
        "512 MiB to GB",
        "72 F to C",
        "3 h to min",
        "2 ^ 10",
    ] {
        let b = button(ex, "chip");
        b.connect_clicked(glib::clone!(
            #[weak]
            expr,
            move |_| {
                expr.set_text(ex);
                expr.grab_focus();
                expr.select_region(0, -1);
            }
        ));
        chips.append(&b);
    }
    upper.append(&chips);
    expr.connect_changed(glib::clone!(
        #[weak]
        out,
        #[weak]
        copy,
        move |e| {
            let input = e.text();
            let result = calculate(input.trim().strip_prefix('=').unwrap_or(&input));
            copy.set_sensitive(result.is_ok());
            toggle_style(&out, "value", result.is_ok());
            toggle_style(&out, "accent", result.is_ok());
            let v = match result {
                Ok(a) => a.to_string(),
                Err(_) if input.trim().is_empty() => "Enter an expression".into(),
                Err(e) => e.to_string(),
            };
            out.set_tooltip_text(Some(&v));
            out.set_text(&v);
        }
    ));
    expr.set_text("2.5 Gbps to MB/s");
    expr.connect_activate(glib::clone!(
        #[weak]
        copy,
        move |_| if copy.is_sensitive() {
            copy.emit_clicked();
        }
    ));
    p.append(&upper);
    let lower = section("Transfer time");
    let fields = row(12);
    let amount = entry("1 TiB");
    let rate = entry("2 Gbps");
    let efficiency = gtk::SpinButton::with_range(1., 100., 1.);
    efficiency.set_value(90.);
    amount.set_text("1 TiB");
    rate.set_text("2 Gbps");
    fields.append(&field("Data to transfer", &amount));
    fields.append(&field("Link speed", &rate));
    fields.append(&field("Throughput (%)", &efficiency));
    lower.append(&fields);
    let estimate = row(12);
    let time = line("", "big");
    let copy = copy_button(&time, note);
    time.set_selectable(true);
    estimate.append(&time);
    estimate.append(&copy);
    lower.append(&estimate);
    let change = Rc::new(glib::clone!(
        #[weak]
        amount,
        #[weak]
        rate,
        #[weak]
        efficiency,
        #[weak]
        time,
        #[weak]
        copy,
        move || {
            let result = eta(
                &amount.text(),
                &rate.text(),
                efficiency.value_as_int() as u32,
            );
            copy.set_sensitive(result.is_some());
            toggle_style(&time, "big", result.is_some());
            time.set_text(
                &result
                    .map(duration_display)
                    .unwrap_or_else(|| "Enter a positive size and a speed with units.".into()),
            );
        }
    ));
    change();
    amount.connect_changed(glib::clone!(
        #[strong]
        change,
        move |_| change()
    ));
    rate.connect_changed(glib::clone!(
        #[strong]
        change,
        move |_| change()
    ));
    efficiency.connect_value_changed(move |_| change());
    let help = body(
        "Use Mbps for megabits per second or MB/s for megabytes per second. Throughput is the fraction of link speed available to this transfer.",
    );
    help.set_max_width_chars(90);
    lower.append(&help);
    p.append(&lower);
    wrapped(&p)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_distinguishes_bytes_bits_and_binary_sizes() {
        for (size, speed, pct, secs) in [
            ("1 GiB", "1 MiB/s", 100, 1024),
            ("100 GB", "1 Gbps", 80, 1000),
            ("1 GB", "1 MB/s", 100, 1000),
            ("1 TB", "2 Gbps", 90, 4445),
        ] {
            assert_eq!(eta(size, speed, pct).unwrap().as_secs(), secs);
        }
        assert_eq!(duration_display(Duration::from_secs(90061)), "1d 1h 1m 1s");
    }
    #[test]
    fn a_transfer_needs_dimensions_and_valid_limits() {
        for (size, rate, pct) in [
            ("1", "2 MB/s", 90),
            ("1 GB", "1 ms", 80),
            ("10 MB", "0 B/s", 100),
            ("1 GiB", "1 MB/s", 0),
            ("-10 TiB", "1 B/s", 100),
        ] {
            assert!(eta(size, rate, pct).is_none());
        }
    }
}
