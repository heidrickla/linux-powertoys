//! Compare ephemeral clipboard snippets. The displayed patch is exactly what Copy returns.
use crate::{common::*, latest::Latest};
use gtk::{gdk, glib, prelude::*};
use similar::{ChangeTag, TextDiff};
use std::{rc::Rc, time::Duration};

const MAX_BYTES: usize = 256 * 1024;
const MAX_LINES: usize = 5000;
const LIMIT: &str = "Compare up to 5,000 lines and 256 KiB per side.";
struct Patch {
    text: String,
    removed: usize,
    added: usize,
}
fn compare(before: &str, after: &str, context: bool) -> Result<Patch, &'static str> {
    if [before, after]
        .iter()
        .any(|s| s.len() > MAX_BYTES || s.split_terminator('\n').count() > MAX_LINES)
    {
        return Err(LIMIT);
    }
    let diff = TextDiff::configure()
        .timeout(Duration::from_millis(200))
        .diff_lines(before, after);
    let (mut removed, mut added) = (0, 0);
    for change in diff.iter_all_changes() {
        match change.tag() {
            ChangeTag::Delete => removed += 1,
            ChangeTag::Insert => added += 1,
            ChangeTag::Equal => (),
        }
    }
    let text = diff
        .unified_diff()
        .context_radius(if context { 3 } else { 0 })
        .header("before", "after")
        .to_string();
    Ok(Patch {
        text,
        removed,
        added,
    })
}

fn editor(title: &str, pair: &BoxUi, note: &Notice) -> gtk::TextView {
    let panel = col(8);
    let head = row(8);
    let (area, input) = text_area(true, 145);
    input.update_property(&[gtk::accessible::Property::Label(title)]);
    head.append(&label(title, "heading"));
    head.append(&spacer());
    head.append(&paste_button(&input, note));
    panel.append(&head);
    panel.append(&area);
    pair.append(&panel);
    input
}

// Signs and hunk headers retain the meaning without color. Low-opacity
// paragraph fills work over either theme without setting a foreground.
fn tags(buffer: &gtk::TextBuffer) -> [gtk::TextTag; 3] {
    [(0.14, 0.76, 0.54), (0.96, 0.36, 0.25), (0.29, 0.55, 0.94)].map(|(r, g, b)| {
        let tag = gtk::TextTag::builder()
            .paragraph_background_rgba(&gdk::RGBA::new(r, g, b, 0.16))
            .build();
        buffer.tag_table().add(&tag);
        tag
    })
}
fn paint(buffer: &gtk::TextBuffer, patch: &str, colors: &[gtk::TextTag; 3]) {
    buffer.set_text(patch);
    for (index, line) in patch.lines().enumerate() {
        let n = match line.as_bytes().first() {
            _ if index < 2 => continue,
            Some(b'+') => 0,
            Some(b'-') => 1,
            Some(b'@' | b'\\') => 2,
            _ => continue,
        };
        let Some(start) = buffer.iter_at_line(index as i32) else {
            break;
        };
        let mut end = start;
        end.forward_to_line_end();
        buffer.apply_tag(&colors[n], &start, &end);
    }
    buffer.place_cursor(&buffer.start_iter());
}

pub fn page(note: &Notice) -> BoxUi {
    let (root, head) = crate::common::page(
        "Text compare",
        "Paste two versions to see added and removed lines. Both inputs stay in this window.",
    );
    let swap = action("Swap", "object-flip-horizontal", "");
    let clear = button("Clear", "quiet");
    head.append(&clear);
    head.append(&swap);
    let pair = row(14);
    pair.set_homogeneous(true);
    let before = editor("Before", &pair, note);
    let after = editor("After", &pair, note);
    root.append(&pair);
    let lower = col(8);
    let details = row(12);
    let status = line("", "caption");
    let context = gtk::CheckButton::with_label("Show context");
    context.set_active(true);
    context.set_tooltip_text(Some("Include three unchanged lines around each change"));
    let copy = action("Copy patch", "edit-copy", "primary");
    details.append(&status);
    details.append(&context);
    details.append(&copy);
    let (area, result) = text_area(false, 184);
    result.update_property(&[gtk::accessible::Property::Label("Unified diff")]);
    result.buffer().set_enable_undo(false);
    let colors = tags(&result.buffer());
    lower.append(&details);
    lower.append(&area);
    root.append(&lower);
    let pending = Latest::default();
    let update = Rc::new(glib::clone!(
        #[weak]
        before,
        #[weak]
        after,
        #[weak]
        status,
        #[weak]
        result,
        #[weak]
        copy,
        #[weak]
        context,
        move || {
            pending.cancel();
            let a = before.buffer();
            let b = after.buffer();
            copy.set_sensitive(false);
            result.buffer().set_text("");
            if [a.clone(), b.clone()]
                .iter()
                .any(|t| t.char_count() > MAX_BYTES as i32 || t.line_count() > MAX_LINES as i32 + 1)
            {
                status.set_label(LIMIT);
                return;
            }
            if a.char_count() == 0 && b.char_count() == 0 {
                status.set_label("Waiting for text");
                return;
            }
            status.set_label("Comparing…");
            let (a, b) = (buffer_text(&a), buffer_text(&b));
            let show = context.is_active();
            let colors = colors.clone();
            pending.run(
                100,
                move || compare(&a, &b, show),
                move |answer| match answer {
                    Ok(Ok(patch)) if patch.text.is_empty() => status.set_label("Identical text"),
                    Ok(Ok(patch)) => {
                        status.set_label(&format!(
                            "{} added    ·    {} removed",
                            patch.added, patch.removed
                        ));
                        paint(&result.buffer(), &patch.text, &colors);
                        result.scroll_to_iter(&mut result.buffer().start_iter(), 0., true, 0., 0.);
                        copy.set_sensitive(true);
                    }
                    Ok(Err(e)) => status.set_label(e),
                    Err(_) => status.set_label("Comparison failed"),
                },
            );
        }
    ));
    update();
    for view in [&before, &after] {
        let changed = update.clone();
        view.buffer().connect_changed(move |_| changed());
    }
    context.connect_toggled(move |_| update());
    swap.connect_clicked(glib::clone!(
        #[weak]
        before,
        #[weak]
        after,
        move |_| {
            let a = before.buffer();
            let b = after.buffer();
            let old = buffer_text(&a);
            a.set_text(&buffer_text(&b));
            b.set_text(&old);
        }
    ));
    clear.connect_clicked(glib::clone!(
        #[weak]
        before,
        #[weak]
        after,
        move |_| {
            for buffer in [before.buffer(), after.buffer()] {
                buffer.begin_irreversible_action();
                buffer.set_text("");
                buffer.end_irreversible_action();
            }
            before.grab_focus();
        }
    ));
    copy.connect_clicked(glib::clone!(
        #[weak]
        result,
        #[strong]
        note,
        move |_| note.copy(&buffer_text(&result.buffer()))
    ));
    wrapped(&root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    #[test]
    fn preserve_newlines_and_context_in_plain_patch() {
        let p = compare("work\none\nend\n", "work\ntwo\nend\n", true).unwrap();
        assert_eq!((p.added, p.removed), (1, 1));
        assert_eq!(
            p.text,
            "--- before\n+++ after\n@@ -1,3 +1,3 @@\n work\n-one\n+two\n end\n"
        );
        let no_context = compare("work\none\nend\n", "work\ntwo\nend\n", false)
            .unwrap()
            .text;
        assert!(!no_context.contains("work"));
        assert!(no_context.contains("-one\n+two\n"));
        let newline = compare("x", "x\n", true).unwrap();
        assert!(newline.text.contains("\\ No newline at end of file"));
        assert!(
            compare("x\r\n", "x\n", true)
                .unwrap()
                .text
                .contains("-x\r\n")
        );
    }
    #[test]
    fn reject_oversize_without_truncating() {
        assert!(compare("hello", &"é".repeat(MAX_BYTES / 2 + 1), true).is_err());
        assert!(compare(&"\n".repeat(MAX_LINES + 1), "", false).is_err());
    }
    proptest! {
        #![proptest_config(ProptestConfig{cases: 100,rng_seed:proptest::test_runner::RngSeed::Fixed(7731),..ProptestConfig::default()})]
        #[test]
        fn report_counts_agree_with_each_side(a in "[A-Za-z \n±-]{0,98}",b in "[A-Za-z \n±-]{0,98}", ctx in any::<bool>()) {
            let p = compare(&a,&b,ctx).unwrap();
            prop_assert_eq!(p.text.is_empty(), a == b);
            prop_assert_eq!(a.lines().count() + p.added, b.lines().count() + p.removed);
            prop_assert_eq!(p.added,p.text.lines().skip(2).filter(|s| s.starts_with('+')).count());
            prop_assert_eq!(p.removed,p.text.lines().skip(2).filter(|s| s.starts_with('-')).count());
        }
    }
}
