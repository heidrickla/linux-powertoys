use crate::{
    common::*,
    ui::{App, TOOLS, Tool},
};
use gtk::{gdk, gio, glib, prelude::*};
use quick_tools::TextOperation as Op;
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::{Rc, Weak},
};

#[derive(Clone)]
enum Item {
    Page(Tool),
    App(gio::AppInfo),
    Folder(PathBuf),
    Answer(String),
    Clipboard(Op),
    Instrument(&'static str),
}
struct Hit {
    name: String,
    terms: String,
    item: Item,
}
impl Hit {
    fn new(name: String, terms: &str, item: Item) -> Self {
        Self {
            name,
            terms: terms.to_lowercase(),
            item,
        }
    }
    fn score(&self, query: &str) -> Option<i64> {
        let name = self.name.to_lowercase();
        if query == name {
            return Some(10000);
        }
        if name.starts_with(query) {
            return Some(5000 - name.chars().count() as i64);
        }
        if let Some(index) = name.find(query) {
            return Some(4000 - index as i64);
        }
        if self.terms.contains(query) {
            return Some(3000);
        }
        if query
            .split_whitespace()
            .all(|part| name.contains(part) || self.terms.contains(part))
        {
            return Some(2500);
        }
        if query.chars().count() < 2 {
            return None;
        }
        let mut chars = name.chars();
        let mut cost = 0;
        for needle in query.chars().filter(|c| !c.is_whitespace()) {
            cost += chars.position(|c| c == needle)? as i64;
        }
        Some(1000 - cost)
    }
}

pub fn answer(input: &str) -> Option<String> {
    let q = input.trim().strip_prefix('=').unwrap_or(input).trim();
    if !q.starts_with(|c: char| c.is_ascii_digit() || "+-.(".contains(c)) {
        return None;
    }
    let calc = quick_tools::calculate(q).ok()?;
    Some(calc.to_string())
}

fn same_item(a: &Item, b: &Item) -> bool {
    match (a, b) {
        (Item::Page(l), Item::Page(r)) => l.id == r.id,
        (Item::App(l), Item::App(r)) => l == r,
        (Item::Folder(l), Item::Folder(r)) => l == r,
        (Item::Instrument(l), Item::Instrument(r)) => l == r,
        (Item::Answer(l), Item::Answer(r)) => l == r,
        (Item::Clipboard(l), Item::Clipboard(r)) => l == r,
        _ => false,
    }
}
fn clipboard_actions() -> impl Iterator<Item = Hit> {
    Op::ALL.iter().map(|&op| {
        let label = match op {
            Op::RemoveTracking => "Clean link",
            Op::PrettyJson => "Format JSON",
            Op::UniqueLines => "Unique lines",
            _ => op.label(),
        };
        Hit::new(
            label.into(),
            &format!("clipboard {}", op.label()),
            Item::Clipboard(op),
        )
    })
}

fn catalog() -> Vec<Hit> {
    let mut items = TOOLS
        .iter()
        .filter(|t| t.id != "run")
        .map(|t| Hit::new(t.name.into(), t.terms, Item::Page(*t)))
        .collect::<Vec<_>>();
    for (name, id, terms) in [
        (
            "Screen ruler",
            "ruler",
            "measure screen pixels rectangle size",
        ),
        (
            "Pointer beacon",
            "pointer",
            "find mouse cursor locate display",
        ),
    ] {
        items.push(Hit::new(name.into(), terms, Item::Instrument(id)));
    }
    items.extend(clipboard_actions());
    let mut apps: Vec<_> = gio::AppInfo::all()
        .into_iter()
        .filter(|a| {
            a.should_show()
                && a.id()
                    .is_none_or(|id| id != "com.heidrickla.LinuxPowerToys.desktop")
        })
        .collect();
    apps.sort_by_cached_key(|a| a.display_name().to_lowercase());
    items.extend(
        apps.into_iter()
            .map(|a| Hit::new(a.display_name().to_string(), "application", Item::App(a))),
    );
    items
}

fn projects() -> Vec<PathBuf> {
    let dir = glib::home_dir().join("PersonalProjects");
    let mut dirs = vec![];
    if let Ok(entries) = std::fs::read_dir(dir) {
        for f in entries.flatten().take(4096) {
            if f.file_type().is_ok_and(|t| t.is_dir())
                && !f.file_name().as_encoded_bytes().starts_with(b".")
            {
                dirs.push(f.path());
            }
        }
    }
    dirs.sort();
    dirs
}

fn query(items: &[Hit], q: &str) -> Vec<(String, Item)> {
    let s = q.trim().to_lowercase();
    let mut matches = vec![];
    if let Some(a) = answer(q) {
        matches.push((a.clone(), Item::Answer(a)));
    }
    let (s, subset) = match s.strip_prefix('/') {
        Some(q) => (q.trim(), Some("folders")),
        None => match s.strip_prefix('>') {
            Some(q) => (q.trim(), Some("apps")),
            None => match s.strip_prefix(':') {
                Some(q) => (q.trim(), Some("clipboard")),
                None => (s.as_str(), None),
            },
        },
    };
    let mut ranked = items
        .iter()
        .filter(|h| match subset {
            Some("folders") => matches!(h.item, Item::Folder(_)),
            Some("apps") => matches!(h.item, Item::App(_)),
            Some("clipboard") => matches!(h.item, Item::Clipboard(_)),
            _ => true,
        })
        .filter_map(|h| {
            if s.is_empty() {
                Some((0, h))
            } else {
                h.score(s).map(|score| (score, h))
            }
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|&(rank, _)| std::cmp::Reverse(rank));
    matches.extend(
        ranked
            .into_iter()
            .take(30)
            .map(|(_, hit)| (hit.name.clone(), hit.item.clone())),
    );
    matches
}

pub struct Launcher {
    app: Weak<App>,
    window: gtk::ApplicationWindow,
    field: gtk::Entry,
    results: gtk::ListBox,
    items: RefCell<Vec<Hit>>,
    matches: RefCell<Vec<Item>>,
    foot: gtk::Label,
    scroll: gtk::ScrolledWindow,
    preview: BoxUi,
    copy: RefCell<Option<gtk::Button>>,
}

const HINT: &str = "Arrow keys select    ·    Enter opens or copies    ·    Esc closes";
impl Launcher {
    pub fn show(app: &Rc<App>) {
        if let Some(l) = app.launcher.borrow().as_ref() {
            l.window.present();
            l.field.grab_focus();
            l.field.select_region(0, -1);
            return;
        }
        let window = gtk::ApplicationWindow::builder()
            .application(&app.gtk)
            .title("PowerToys Run")
            .default_width(650)
            .default_height(476)
            .resizable(true)
            .build();
        window.add_css_class("pt");
        let wrapper = col(10);
        wrapper.add_css_class("palette");
        let field = entry("Search tools, >apps, /projects, :clipboard or calculate…");
        field.set_icon_from_icon_name(gtk::EntryIconPosition::Primary, Some("edit-find-symbolic"));
        field.set_max_length(4096);
        let title = gtk::WindowHandle::new();
        title.set_hexpand(true);
        title.set_child(Some(&field));
        let titlebar = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        titlebar.append(&title);
        let close = icon_button("window-close", "Close launcher");
        close.connect_clicked(glib::clone!(
            #[weak]
            window,
            move |_| window.close()
        ));
        titlebar.append(&close);
        titlebar.add_css_class("pt-header");
        window.set_titlebar(Some(&titlebar));
        let results = gtk::ListBox::new();
        results.add_css_class("flatlist");
        results.set_selection_mode(gtk::SelectionMode::Single);
        results.set_activate_on_single_click(true);
        let scroll = scroll(&results);
        wrapper.append(&scroll);
        let preview = col(10);
        wrapper.append(&preview);
        wrapper.append(&divider());
        let foot = line(HINT, "detail");
        foot.add_css_class("foot");
        wrapper.append(&foot);
        window.set_child(Some(&wrapper));
        let l = Rc::new(Launcher {
            app: Rc::downgrade(app),
            window,
            field,
            foot,
            results,
            items: RefCell::new(catalog()),
            matches: RefCell::new(vec![]),
            scroll,
            preview,
            copy: Default::default(),
        });
        l.window.connect_close_request(glib::clone!(
            #[weak]
            app,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                app.launcher.borrow_mut().take();
                glib::Propagation::Proceed
            }
        ));
        l.field.connect_changed(glib::clone!(
            #[weak]
            l,
            move |_| l.render()
        ));
        l.field.connect_activate(glib::clone!(
            #[weak]
            l,
            move |_| {
                if !l.preview.is_visible()
                    && let Some(r) = l.results.selected_row()
                {
                    l.run(r.index());
                }
            }
        ));
        l.results.connect_row_activated(glib::clone!(
            #[weak]
            l,
            move |_, r| l.run(r.index())
        ));
        shortcuts(
            &l.window,
            glib::clone!(
                #[weak]
                l,
                #[upgrade_or]
                false,
                move |key, modifier| {
                    match key {
                        gdk::Key::Escape => l.window.close(),
                        gdk::Key::w | gdk::Key::W
                            if modifier.contains(gdk::ModifierType::CONTROL_MASK) =>
                        {
                            l.window.close()
                        }
                        gdk::Key::Return | gdk::Key::KP_Enter
                            if modifier.contains(gdk::ModifierType::CONTROL_MASK)
                                && l.preview.is_visible() =>
                        {
                            if let Some(button) =
                                l.copy.borrow().as_ref().filter(|b| b.is_sensitive())
                            {
                                button.emit_clicked()
                            }
                        }
                        gdk::Key::Up | gdk::Key::Down if !l.preview.is_visible() => {
                            let n = l.matches.borrow().len() as i32;
                            if n > 0 {
                                let i = l.results.selected_row().map(|r| r.index()).unwrap_or(0);
                                let index =
                                    (i + if key == gdk::Key::Up { -1 } else { 1 }).rem_euclid(n);
                                if let Some(row) = l.results.row_at_index(index) {
                                    l.results.select_row(Some(&row));
                                    if let Some(r) = row.compute_bounds(&l.results) {
                                        l.scroll
                                            .vadjustment()
                                            .clamp_page(r.y() as f64, (r.y() + r.height()) as f64);
                                    }
                                }
                            }
                        }
                        _ => return false,
                    }
                    true
                }
            ),
        );
        l.render();
        l.window.present();
        l.field.grab_focus();
        app.launcher.replace(Some(l.clone()));
        glib::spawn_future_local(glib::clone!(
            #[weak]
            l,
            async move {
                if let Ok(dirs) = gio::spawn_blocking(projects).await {
                    l.items.borrow_mut().extend(dirs.into_iter().map(|p| {
                        let name = p
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        Hit::new(name, "project folder", Item::Folder(p))
                    }));
                    if !l.field.text().is_empty() && !l.preview.is_visible() {
                        let selected = l.results.selected_row().and_then(|row| {
                            let at = row.index() as usize;
                            if at == 0 {
                                None
                            } else {
                                l.matches.borrow().get(at).cloned()
                            }
                        });
                        l.render();
                        if let Some(prev) = selected {
                            let position = l
                                .matches
                                .borrow()
                                .iter()
                                .position(|item| same_item(&prev, item));
                            if let Some(row) =
                                position.and_then(|n| l.results.row_at_index(n as i32))
                            {
                                l.results.select_row(Some(&row));
                            }
                        }
                    }
                }
            }
        ));
    }
    fn preview_clipboard(self: &Rc<Self>, op: Op) {
        self.scroll.set_visible(false);
        self.preview.set_visible(true);
        self.field.select_region(0, -1);
        let heading = row(12);
        let back = action("Back", "go-previous", "quiet");
        back.connect_clicked(glib::clone!(
            #[weak(rename_to=l)]
            self,
            move |_| {
                l.render();
                l.field.grab_focus();
            }
        ));
        let copy = action("Copy result", "edit-copy", "primary");
        copy.set_sensitive(false);
        heading.append(&back);
        heading.append(&line(op.label(), "heading"));
        heading.append(&copy);
        self.preview.append(&heading);
        let (panel, output) = text_area(false, 100);
        output.update_property(&[gtk::accessible::Property::Label("Clipboard preview")]);
        self.preview.append(&panel);
        self.foot.set_text("Reading clipboard…");
        self.copy.replace(Some(copy.clone()));
        copy.connect_clicked(glib::clone!(
            #[weak(rename_to=l)]
            self,
            #[weak]
            output,
            move |_| {
                l.window
                    .clipboard()
                    .set_text(&buffer_text(&output.buffer()));
                l.foot.set_text("Copied result    ·    Esc closes");
            }
        ));
        let clipboard = self.window.clipboard();
        let weak = Rc::downgrade(self);
        let button = copy.downgrade();
        glib::spawn_future_local(async move {
            let result = match clipboard_text(&clipboard).await {
                Ok(text) => gio::spawn_blocking(move || {
                    quick_tools::transform(op, &text).map_err(|err| err.to_string())
                })
                .await
                .unwrap_or_else(|_| Err("Could not process this text.".into())),
                Err(e) => Err(e),
            };
            // A later query may already have replaced the preview.
            let (Some(l), Some(copy)) = (weak.upgrade(), button.upgrade()) else {
                return;
            };
            if l.copy.borrow().as_ref() != Some(&copy) {
                return;
            }
            match result {
                Ok(value) if !value.is_empty() => {
                    output.buffer().set_text(&value);
                    copy.set_sensitive(true);
                    l.foot
                        .set_text("Preview only    ·    Ctrl Enter copies    ·    Esc closes");
                }
                value => {
                    let message = value.err().unwrap_or_else(|| "The result is empty.".into());
                    output.buffer().set_text(&message);
                    l.foot
                        .set_text("Clipboard unchanged    ·    Back to try another tool");
                }
            }
        });
    }
    fn render(&self) {
        self.copy.take();
        clear(&self.preview);
        self.preview.set_visible(false);
        self.scroll.set_visible(true);
        let s = self.field.text();
        let entries = query(&self.items.borrow(), &s);
        while let Some(child) = self.results.first_child() {
            self.results.remove(&child);
        }
        self.matches.borrow_mut().clear();
        self.foot.set_text(if entries.is_empty() {
            "Try 2.5 Gbps to MB/s, a tool name, >apps or /projects"
        } else {
            HINT
        });
        if entries.is_empty() {
            let p = col(9);
            p.add_css_class("empty");
            if s.starts_with('=') {
                p.append(&label("Check the expression", "heading"));
                if let Err(e) = quick_tools::calculate(s.trim_start_matches('=').trim()) {
                    p.append(&body(&e.to_string()));
                }
            } else {
                p.append(&label("No matching items", "heading"));
                p.append(&body("Try a shorter name. Start with / for a project folder or > for an application."));
            }
            let r = gtk::ListBoxRow::new();
            r.set_selectable(false);
            r.set_activatable(false);
            r.set_child(Some(&p));
            self.results.append(&r);
        }
        for (name, item) in entries {
            let r = row(14);
            r.add_css_class("resultrow");
            let (image, kind) = match &item {
                Item::Instrument("ruler") => (icon("edit-select-all", 21), "GNOME"),
                Item::Instrument(_) => (icon("find-location", 21), "GNOME"),
                Item::Answer(_) => (icon("accessories-calculator", 21), "Copy result"),
                Item::Clipboard(_) => (icon("edit-paste", 21), "Preview clipboard"),
                Item::Folder(_) => (icon("folder-projects", 21), "Open folder"),
                Item::Page(t) => (icon(t.icon, 21), "PowerToy"),
                Item::App(a) => (
                    a.icon()
                        .map(|i| gtk::Image::from_gicon(&i))
                        .unwrap_or_else(|| icon("view-app-grid", 21)),
                    "Launch",
                ),
            };
            image.set_pixel_size(21);
            r.append(&image);
            r.append(&line(&name, "caption"));
            r.append(&label(kind, "detail"));
            self.results.append(&r);
            self.matches.borrow_mut().push(item);
        }
        self.results
            .select_row(self.results.row_at_index(0).as_ref());
        self.scroll.vadjustment().set_value(0.);
    }
    fn run(self: &Rc<Self>, index: i32) {
        let Some(item) = self.matches.borrow().get(index as usize).cloned() else {
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        match item {
            Item::Page(t) => app.open(t.id),
            Item::Clipboard(op) => return self.preview_clipboard(op),
            Item::Instrument(id) => app.open(id),
            Item::Folder(p) => {
                if let Err(e) = gio::AppInfo::launch_default_for_uri(
                    &gio::File::for_path(p).uri(),
                    gio::AppLaunchContext::NONE,
                ) {
                    self.foot.set_text(e.message());
                    return;
                }
            }
            Item::App(a) => {
                let ctx = gtk::prelude::WidgetExt::display(&self.window).app_launch_context();
                if let Err(e) = a.launch(&[], Some(&ctx)) {
                    self.foot.set_text(e.message());
                    return;
                }
            }
            Item::Answer(a) => {
                self.window.clipboard().set_text(&a);
                self.foot
                    .set_text("Copied result    ·    Esc closes    ·    Enter another calculation");
                self.field.select_region(0, -1);
                return;
            }
        }
        self.window.close();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_has_its_own_scope_and_every_transform_is_reachable() {
        let mut list: Vec<_> = clipboard_actions().collect();
        list.push(folder("format"));
        assert_eq!(query(&list, ":").len(), Op::ALL.len());
        for (query_text, op) in [
            (":clean", Op::RemoveTracking),
            ("format json", Op::PrettyJson),
            (":unique", Op::UniqueLines),
            (":snake", Op::SnakeCase),
        ] {
            assert!(
                matches!(query(&list,query_text)[0].1,Item::Clipboard(selected) if selected==op)
            )
        }
        assert!(matches!(query(&list, "/format")[0].1, Item::Folder(_)));
    }
    fn folder(s: &str) -> Hit {
        Hit::new(s.into(), "folder", Item::Folder(PathBuf::from(s)))
    }
    #[test]
    fn project_jump_ranks_direct_names_and_never_executes_input() {
        let list = vec![
            folder("quick-ham"),
            folder("quick-tools"),
            folder("quick"),
            folder("alpha-beta"),
        ];
        assert_eq!(query(&list, "/quick")[0].0, "quick");
        assert_eq!(query(&list, "/abt")[0].0, "alpha-beta");
        assert!(query(&list, ">quick").is_empty());
        assert!(query(&list, "rm -rf /").is_empty());
        assert_eq!(answer("2.5 Gbps to MB/s").as_deref(), Some("312.5 MB/s"));
        assert_eq!(answer("=(1+3)^2").as_deref(), Some("16"));
        assert_eq!(answer("100/0"), None);
    }
}
