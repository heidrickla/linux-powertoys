use crate::{common::*, desk::Desk, launcher::Launcher, theme::Theme};
use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy)]
pub struct Tool {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub terms: &'static str,
    pub group: &'static str,
}

pub const TOOLS: &[Tool] = &[
    Tool {
        id: "desk",
        name: "Desk layouts",
        icon: "video-joined-displays",
        terms: "zones tile windows monitor arrange snap pin three across both columns",
        group: "Workspace",
    },
    Tool {
        id: "run",
        name: "PowerToys Run",
        icon: "edit-find",
        terms: "launcher find search apps folders projects",
        group: "",
    },
    Tool {
        id: "shelf",
        name: "File shelf",
        icon: "folder-drag-accept",
        terms: "drop tray collect drag copy files paths clipboard basket",
        group: "",
    },
    Tool {
        id: "focus",
        name: "Focus timer",
        icon: "alarm",
        terms: "pomodoro timer work break",
        group: "",
    },
    Tool {
        id: "awake",
        name: "Awake",
        icon: "display-brightness",
        terms: "power caffeine suspend idle display sleep keep awake",
        group: "",
    },
    Tool {
        id: "text",
        name: "Text workbench",
        icon: "accessories-text-editor",
        terms: "paste clipboard url json pretty unwrap links clean case sort duplicate lines",
        group: "Create",
    },
    Tool {
        id: "diff",
        name: "Text compare",
        icon: "view-dual",
        terms: "compare two texts differences patch unified diff clipboard changes",
        group: "",
    },
    Tool {
        id: "image",
        name: "Screenshot studio",
        icon: "camera-photo",
        terms: "redact mask censor photo image resize palette frame snip",
        group: "",
    },
    Tool {
        id: "color",
        name: "Color picker",
        icon: "color-select",
        terms: "eyedropper hex contrast rgb palette accessible wcag",
        group: "",
    },
    Tool {
        id: "ocr",
        name: "Text extractor",
        icon: "edit-select-all",
        terms: "ocr screenshot text recognition image extract tesseract",
        group: "",
    },
    Tool {
        id: "qr",
        name: "QR transfer",
        icon: "view-app-grid",
        terms: "share phone qr code link wifi",
        group: "",
    },
    Tool {
        id: "files",
        name: "File workshop",
        icon: "folder-projects",
        terms: "powerrename power rename batch checksum sha256 hash duplicates copies",
        group: "Utilities",
    },
    Tool {
        id: "locksmith",
        name: "File Locksmith",
        icon: "system-search",
        terms: "process handles open files locked inode",
        group: "",
    },
    Tool {
        id: "cleanup",
        name: "Cleanup review",
        icon: "user-trash",
        terms: "cleanup trash storage stale large old files",
        group: "",
    },
    Tool {
        id: "disk",
        name: "Disk usage",
        icon: "drive-harddisk",
        terms: "storage disk usage visualizer space largest directories cleanup",
        group: "",
    },
    Tool {
        id: "calc",
        name: "Calculator",
        icon: "accessories-calculator",
        terms: "convert number length bandwidth network units math how long",
        group: "",
    },
    Tool {
        id: "time",
        name: "Time translator",
        icon: "document-open-recent",
        terms: "utc local cst logs unix epoch zone timestamp date time",
        group: "",
    },
    Tool {
        id: "keys",
        name: "Keyboard shortcuts",
        icon: "input-keyboard",
        terms: "shortcut guide help settings companion key bindings",
        group: "Help",
    },
];

pub struct App {
    pub gtk: gtk::Application,
    pub launcher: RefCell<Option<Rc<Launcher>>>,
    pub main: RefCell<Option<Rc<Main>>>,
    pub shelf: RefCell<Option<Rc<crate::shelf::Shelf>>>,
    theme: Theme,
}

impl App {
    pub fn new(gtk: &gtk::Application) -> Rc<Self> {
        Rc::new(Self {
            gtk: gtk.clone(),
            main: Default::default(),
            shelf: Default::default(),
            launcher: Default::default(),
            theme: Theme::new(),
        })
    }
    pub fn open(self: &Rc<Self>, id: &str) {
        if id == "shelf" {
            crate::shelf::Shelf::show(self, vec![]);
            return;
        }
        if id == "run" {
            Launcher::show(self);
            return;
        }
        if matches!(id, "ruler" | "pointer") {
            let cmd = id.to_string();
            let app = self.clone();
            let hold = self.gtk.hold();
            glib::spawn_future_local(async move {
                // Let the launcher close before the shell takes focus.
                glib::timeout_future(std::time::Duration::from_millis(90)).await;
                if crate::bridge::action(serde_json::json!({"op":cmd}))
                    .await
                    .is_err()
                {
                    app.open("keys");
                    if let Some(m) = app.main.borrow().as_ref() {
                        m.note.show(crate::bridge::companion_note());
                    }
                }
                drop(hold);
            });
            return;
        }
        if self.main.borrow().is_none() {
            let main = Main::new(self);
            self.main.replace(Some(main));
        }
        let view = self.main.borrow().as_ref().unwrap().clone();
        view.page(id);
        view.win.present();
    }
    pub fn files(self: &Rc<Self>, paths: Vec<std::path::PathBuf>) {
        self.open("files");
        if let Some(page) = self.main.borrow().as_ref().and_then(|m| m.files.get()) {
            page.add(paths);
        }
    }
    pub fn command(self: &Rc<Self>, line: &gio::ApplicationCommandLine) -> glib::ExitCode {
        let args = line.arguments();
        let arg = args.get(1).and_then(|s| s.to_str()).unwrap_or("desk");
        if matches!(arg, "files" | "shelf") && args.len() > 2 {
            let paths = args[2..]
                .iter()
                .filter_map(|a| line.create_file_for_arg(a).path())
                .collect::<Vec<_>>();
            if paths.len() != args.len() - 2 {
                return glib::ExitCode::FAILURE;
            }
            if arg == "shelf" {
                crate::shelf::Shelf::show(self, paths);
            } else {
                self.files(paths);
            }
            return glib::ExitCode::SUCCESS;
        }
        if (!matches!(arg, "pointer" | "ruler") && !TOOLS.iter().any(|t| t.id == arg))
            || args.len() > 2
        {
            eprintln!("Choose a tool from linux-powertoys --help.");
            return glib::ExitCode::FAILURE;
        }
        self.open(arg);
        glib::ExitCode::SUCCESS
    }
}

pub struct Main {
    win: gtk::ApplicationWindow,
    nav: Vec<gtk::Button>,
    pages: gtk::Stack,
    desk: Rc<Desk>,
    _display_changes: Option<gio::SignalSubscription>,
    focus: Rc<crate::focus::Focus>,
    disk: std::cell::OnceCell<Rc<crate::disk::Disk>>,
    cleanup: std::cell::OnceCell<Rc<crate::cleanup::Cleanup>>,
    locksmith: std::cell::OnceCell<Rc<crate::locksmith::Locksmith>>,
    files: std::cell::OnceCell<Rc<crate::files::Workshop>>,
    studio: std::cell::OnceCell<Rc<crate::studio::Studio>>,
    note: Notice,
}

impl Main {
    fn new(app: &Rc<App>) -> Rc<Self> {
        let win = gtk::ApplicationWindow::builder()
            .application(&app.gtk)
            .title("Linux PowerToys")
            .icon_name(ID)
            .default_width(1140)
            .default_height(810)
            .build();
        win.add_css_class("pt");
        let top = row(12);
        top.add_css_class("pt-header");
        let logo = gtk::gdk_pixbuf::Pixbuf::from_read(
            &include_bytes!("../assets/com.heidrickla.LinuxPowerToys.svg")[..],
        )
        .ok()
        .and_then(|pix| pix.scale_simple(31, 31, gtk::gdk_pixbuf::InterpType::Bilinear));
        let mark = logo
            .map(|p| gtk::Image::from_paintable(Some(&gtk::gdk::Texture::for_pixbuf(&p))))
            .unwrap_or_else(|| icon("applications-utilities", 28));
        mark.set_pixel_size(31);
        mark.set_margin_start(4);
        top.append(&mark);
        top.append(&label("Linux PowerToys", "brand"));
        top.append(&spacer());
        let launch = button("", "launcher");
        let search = row(9);
        search.append(&icon("edit-find", 17));
        search.append(&line("Find a tool or calculate…", "muted"));
        search.append(&key("Ctrl K"));
        launch.set_child(Some(&search));
        launch.set_tooltip_text(Some("Search tools, apps and projects"));
        launch.connect_clicked(glib::clone!(
            #[weak]
            app,
            move |_| app.open("run")
        ));
        top.append(&launch);
        top.append(&spacer());
        let theme = icon_button("display-brightness", "Switch theme");
        app.theme.update(&theme);
        let note = Notice::new();
        theme.connect_clicked(glib::clone!(
            #[weak]
            app,
            #[strong]
            note,
            move |b| app.theme.toggle(b, &note)
        ));
        top.append(&theme);
        top.append(&gtk::WindowControls::new(gtk::PackType::End));
        let move_handle = gtk::WindowHandle::new();
        move_handle.set_child(Some(&top));
        win.set_titlebar(Some(&move_handle));
        let full = row(0);
        let rail = col(4);
        rail.add_css_class("rail");
        let mut nav = Vec::new();
        let countdown = label("", "small");
        countdown.add_css_class("accent");
        for t in TOOLS {
            if !t.group.is_empty() {
                if t.group == "Help" {
                    let fill = col(0);
                    fill.set_vexpand(true);
                    rail.append(&fill);
                    rail.append(&divider());
                } else {
                    rail.append(&label(t.group, "rail-name"));
                }
            }
            let b = button("", "nav");
            let content = row(12);
            content.append(&icon(t.icon, 18));
            let caption = label(t.name, "");
            caption.set_hexpand(true);
            content.append(&caption);
            if t.id == "focus" {
                content.append(&countdown);
            }
            if matches!(t.id, "run" | "shelf") {
                content.append(&icon("go-next", 13))
            }
            b.set_child(Some(&content));
            b.update_property(&[gtk::accessible::Property::Label(t.name)]);
            b.connect_clicked(glib::clone!(
                #[weak]
                app,
                move |_| app.open(t.id)
            ));
            rail.append(&b);
            nav.push(b);
        }
        let rail_scroll = scroll(&rail);
        rail_scroll.set_width_request(225);
        rail_scroll.set_propagate_natural_width(true);
        rail_scroll.set_hexpand(false);
        full.append(&rail_scroll);
        let overlay = gtk::Overlay::new();
        let pages = gtk::Stack::new();
        pages.set_hhomogeneous(false);
        pages.set_vhomogeneous(false);
        pages.set_hexpand(true);
        pages.set_vexpand(true);
        overlay.set_child(Some(&pages));
        overlay.add_overlay(&note.widget);
        full.append(&overlay);
        win.set_child(Some(&full));
        let desk = Desk::new(&note);
        pages.add_named(&desk.page(), Some("desk"));
        let focus = crate::focus::Focus::new(&countdown, &note);
        let main = Rc::new(Self {
            win,
            nav,
            pages,
            _display_changes: app
                .gtk
                .dbus_connection()
                .map(|bus| desk.watch_displays(&bus)),
            desk,
            focus,
            disk: Default::default(),
            cleanup: Default::default(),
            locksmith: Default::default(),
            note,
            files: Default::default(),
            studio: Default::default(),
        });
        main.win.connect_close_request(glib::clone!(
            #[weak]
            app,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                app.main.borrow_mut().take();
                glib::Propagation::Proceed
            }
        ));
        shortcuts(
            &main.win,
            glib::clone!(
                #[weak]
                app,
                #[weak]
                main,
                #[upgrade_or]
                false,
                move |k, mods| {
                    use gtk::gdk::{Key, ModifierType as M};
                    if !mods.contains(M::CONTROL_MASK) {
                        return false;
                    }
                    match k {
                        Key::k | Key::K => app.open("run"),
                        Key::w | Key::W => main.win.close(),
                        Key::j | Key::J => app.open("shelf"),
                        Key::comma => app.open("keys"),
                        Key::z if main.pages.visible_child_name().as_deref() == Some("desk") => {
                            main.desk.undo()
                        }
                        Key::z if main.pages.visible_child_name().as_deref() == Some("image") => {
                            if let Some(studio) = main.studio.get() {
                                studio.undo();
                            }
                        }
                        _ => return false,
                    }
                    true
                }
            ),
        );
        main
    }
    fn page(&self, id: &str) {
        for (b, t) in self.nav.iter().zip(TOOLS) {
            toggle_style(b, "selected", id == t.id);
        }
        if id == "desk" {
            self.desk.activate();
        }
        if id == "keys"
            && let Some(old) = self.pages.child_by_name(id)
        {
            self.pages.remove(&old);
        }
        if self.pages.child_by_name(id).is_none() {
            let page = match id {
                "keys" => self.keys(),
                "text" => crate::workbench::text(&self.note),
                "diff" => crate::compare::page(&self.note),
                "calc" => crate::workbench::calculator(&self.note),
                "time" => crate::clocks::page(&self.note),
                "qr" => crate::qr::page(&self.note),
                "ocr" => crate::ocr::page(&self.note),
                "color" => crate::color::page(&self.note),
                "focus" => self.focus.page(),
                "awake" => crate::awake::page(),
                "disk" => self.disk.get_or_init(crate::disk::Disk::new).page(),
                "cleanup" => self
                    .cleanup
                    .get_or_init(crate::cleanup::Cleanup::new)
                    .page(),
                "locksmith" => self
                    .locksmith
                    .get_or_init(crate::locksmith::Locksmith::new)
                    .page(),
                "files" => self
                    .files
                    .get_or_init(|| crate::files::Workshop::new(&self.note))
                    .page(),
                "image" => self
                    .studio
                    .get_or_init(|| crate::studio::Studio::new(&self.note))
                    .page(),
                _ => return,
            };
            self.pages.add_named(&page, Some(id));
        }
        self.pages.set_visible_child_name(id);
    }

    fn keys(&self) -> BoxUi {
        let (p, _) = page(
            "Keyboard shortcuts",
            "A few ways to get around without leaving the keyboard.",
        );
        let launcher = crate::install::launcher_label();
        for (title, rows) in [
            (
                "At the desktop",
                vec![
                    (
                        "Open PowerToys Run",
                        launcher.as_deref().unwrap_or("Unassigned"),
                    ),
                    ("Pick a zone for the focused window", "Super Alt Z"),
                    ("Toggle always on top", "Super Alt T"),
                    ("Undo a window change", "Super Alt U"),
                    ("Find the pointer across displays", "Super Alt P"),
                    ("Measure a rectangle, then Enter to copy", "Super Alt R"),
                ],
            ),
            (
                "In PowerToys Run",
                vec![
                    ("Show clipboard previews", ":"),
                    ("Show installed apps", ">"),
                    ("Show project folders", "/"),
                    ("Copy the preview", "Ctrl Enter"),
                ],
            ),
            (
                "In the zone editor",
                vec![
                    ("Select a zone", "1–9"),
                    ("Undo an edit", "Ctrl Z"),
                    ("Use the edited zones", "Ctrl Enter"),
                    ("Cancel", "Esc"),
                ],
            ),
            (
                "In the zone picker",
                vec![
                    ("Switch displays in separate layouts", "Tab"),
                    ("Snap to a numbered zone", "1–9"),
                    ("Cancel", "Esc"),
                ],
            ),
            (
                "In Linux PowerToys",
                vec![
                    ("Search tools, applications and projects", "Ctrl K"),
                    ("Undo a move or a screenshot edit", "Ctrl Z"),
                    ("Collect files on a shelf", "Ctrl J"),
                    ("Show these shortcuts", "Ctrl ,"),
                    ("Close the current window", "Ctrl W"),
                ],
            ),
        ] {
            let block = section(title);
            for (name, keys) in rows {
                let line = row(6);
                line.append(&label(name, ""));
                line.append(&spacer());
                for k in keys.split_whitespace() {
                    line.append(&key(k));
                }
                block.append(&line);
            }
            if title == "At the desktop" {
                block.append(&body("Window, pointer and ruler shortcuts use the GNOME companion. Change the launcher key in Settings under Keyboard, then Custom Shortcuts."));
            }
            p.append(&block);
        }
        p.append(&body(&format!(
            "Linux PowerToys {}    ·    Settings in ~/.config/linux-powertoys",
            env!("CARGO_PKG_VERSION")
        )));
        let container = col(0);
        container.append(&scroll(&p));
        container
    }
}
