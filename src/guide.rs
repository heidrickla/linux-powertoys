use crate::common::*;
use gtk::{glib, prelude::*};
use std::{cell::RefCell, rc::Rc};

const SHELL: &[(&str, &str, &str)] = &[
    (
        "Pick a zone for the focused window",
        "Super Alt Z",
        "<Super><Alt>z",
    ),
    ("Toggle always on top", "Super Alt T", "<Super><Alt>t"),
    ("Undo a window change", "Super Alt U", "<Super><Alt>u"),
    (
        "Find the pointer across displays",
        "Super Alt P",
        "<Super><Alt>p",
    ),
    (
        "Measure rectangle, then Enter to copy",
        "Super Alt R",
        "<Super><Alt>r",
    ),
    ("Open Shortcut Guide", "Super Alt K", "<Super><Alt>k"),
];
const GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "In PowerToys Run",
        &[
            ("Show clipboard previews", ":"),
            ("Show installed apps", ">"),
            ("Show project folders", "/"),
            ("Copy the preview", "Ctrl Enter"),
        ],
    ),
    (
        "In the zone editor",
        &[
            ("Select a zone", "1–9"),
            ("Undo an edit", "Ctrl Z"),
            ("Use the edited zones", "Ctrl Enter"),
            ("Cancel", "Esc"),
        ],
    ),
    (
        "In the zone picker",
        &[
            ("Switch displays in separate layouts", "Tab"),
            ("Snap to a numbered zone", "1–9"),
            ("Cancel", "Esc"),
        ],
    ),
    (
        "In Linux PowerToys",
        &[
            ("Search tools, applications and projects", "Ctrl K"),
            ("Undo a move or screenshot edit", "Ctrl Z"),
            ("Collect files on a shelf", "Ctrl J"),
            ("Show shortcuts", "Ctrl ,"),
            ("Close the current window", "Ctrl W"),
        ],
    ),
    ("In Shortcut Guide", &[("Close the guide", "Esc")]),
];
fn matches_query(group: &str, name: &str, keys: &str, q: &str) -> bool {
    let text = format!("{group} {name} {keys}").to_lowercase();
    q.to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}
fn binding_label<'a>(label: &'a str, shortcut: &str, verified: Option<&[String]>) -> &'a str {
    match verified {
        Some(keys) if keys.iter().any(|key| key.eq_ignore_ascii_case(shortcut)) => label,
        Some(_) => "Unassigned",
        None => "Not verified",
    }
}
fn add_row(group: &BoxUi, name: &str, keys: &str) {
    let r = row(6);
    r.append(&label(name, ""));
    r.append(&spacer());
    if matches!(keys, "Unassigned" | "Not verified") {
        r.append(&label(keys, "muted"));
    } else {
        for k in keys.split_whitespace() {
            r.append(&key(k));
        }
    }
    group.append(&r);
}
fn render(list: &BoxUi, q: &str, verified: Option<&[String]>) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    let desktop = section("At the desktop");
    let launcher = crate::install::launcher_label().unwrap_or_else(|| "Unassigned".into());
    let mut count = 0;
    if matches_query("At the desktop", "Open PowerToys Run", &launcher, q) {
        add_row(&desktop, "Open PowerToys Run", &launcher);
        count += 1;
    }
    for (name, label, accelerator) in SHELL {
        let actual = binding_label(label, accelerator, verified);
        if matches_query("At the desktop", name, &format!("{label} {actual}"), q) {
            add_row(&desktop, name, actual);
            count += 1;
        }
    }
    if count > 0 {
        desktop.append(&body("Desktop bindings are reported by the active GNOME companion. For a custom guide shortcut, bind linux-powertoys guide in GNOME Keyboard → Custom Shortcuts."));
        list.append(&desktop);
    }
    for (title, rows) in GROUPS {
        let group = section(title);
        let mut found = 0;
        for (name, keys) in *rows {
            if matches_query(title, name, keys, q) {
                add_row(&group, name, keys);
                found += 1;
            }
        }
        if found > 0 {
            list.append(&group);
            count += found;
        }
    }
    if count == 0 {
        list.append(&body("No shortcuts match this search."));
    }
}
pub fn page() -> BoxUi {
    let (p, _) = crate::common::page(
        "Shortcut Guide",
        "Search application and desktop shortcuts. Desktop assignments are checked against the running companion.",
    );
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search by action or key"));
    p.append(&search);
    let rows = col(12);
    p.append(&rows);
    let verified = Rc::new(RefCell::new(None::<Vec<String>>));
    render(&rows, "", None);
    search.connect_search_changed(glib::clone!(
        #[weak]
        rows,
        #[strong]
        verified,
        move |search| render(&rows, &search.text(), verified.borrow().as_deref())
    ));
    glib::spawn_future_local(glib::clone!(
        #[weak]
        rows,
        #[weak]
        search,
        #[strong]
        verified,
        async move {
            if let Ok(status) = crate::bridge::status().await {
                verified.replace(Some(status.shortcuts));
            }
            render(&rows, &search.text(), verified.borrow().as_deref());
        }
    ));
    wrapped(&p)
}
pub fn show(app: &gtk::Application) {
    if let Some(window) = app
        .windows()
        .into_iter()
        .find(|w| w.title().as_deref() == Some("Shortcut Guide"))
    {
        window.present();
        return;
    }
    let win = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Shortcut Guide")
        .default_width(680)
        .default_height(690)
        .build();
    win.add_css_class("pt");
    win.set_child(Some(&page()));
    shortcuts(
        &win,
        glib::clone!(
            #[weak]
            win,
            #[upgrade_or]
            false,
            move |k, _| {
                if k == gtk::gdk::Key::Escape {
                    win.close();
                    true
                } else {
                    false
                }
            }
        ),
    );
    win.present();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_matches_multiple_terms_and_reports_actual_binding() {
        assert!(matches_query(
            "At the desktop",
            "Open Shortcut Guide",
            "Super Alt K",
            "guide alt"
        ));
        assert!(!matches_query(
            "At the desktop",
            "Open Shortcut Guide",
            "Super Alt K",
            "guide ctrl"
        ));
        assert_eq!(
            binding_label("Super Alt K", "<Super><Alt>k", None),
            "Not verified"
        );
        assert_eq!(
            binding_label("Super Alt K", "<Super><Alt>k", Some(&[])),
            "Unassigned"
        );
        assert_eq!(
            binding_label(
                "Super Alt K",
                "<Super><Alt>k",
                Some(&["<Super><Alt>K".into()])
            ),
            "Super Alt K"
        );
    }
}
