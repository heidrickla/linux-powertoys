//! A temporary tray of local paths. We never claim MOVE or delete the drag source.
use crate::{bridge, common::*, ui::App};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

const LIMIT: usize = 100;
#[derive(Default)]
struct Items(Vec<PathBuf>);
impl Items {
    fn add(&mut self, incoming: Vec<PathBuf>) -> Result<(), &'static str> {
        let mut merged = self.0.clone();
        for path in incoming {
            if !path.is_absolute() {
                return Err("Choose local paths.");
            }
            if !merged.contains(&path) {
                if merged.len() == LIMIT {
                    return Err("A shelf holds up to 100 items. Remove some and try again.");
                }
                merged.push(path);
            }
        }
        self.0 = merged;
        Ok(())
    }
    fn lines(&self) -> Option<String> {
        let rows = self
            .0
            .iter()
            .map(|p| p.to_str())
            .collect::<Option<Vec<_>>>()?;
        if rows.iter().any(|s| s.contains(['\n', '\r'])) {
            return None;
        }
        Some(rows.join("\n"))
    }
}

fn content(paths: &[PathBuf]) -> Option<gdk::ContentProvider> {
    if paths.is_empty() {
        return None;
    }
    let files = paths.iter().map(gio::File::for_path).collect::<Vec<_>>();
    let urls = files
        .iter()
        .map(|f| f.uri().to_string())
        .collect::<Vec<_>>();
    let uris = format!("{}\r\n", urls.join("\r\n"));
    let copies = format!("copy\n{}", urls.join("\n"));
    Some(gdk::ContentProvider::new_union(&[
        gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value()),
        gdk::ContentProvider::for_bytes(
            "text/uri-list",
            &glib::Bytes::from_owned(uris.into_bytes()),
        ),
        gdk::ContentProvider::for_bytes(
            "x-special/gnome-copied-files",
            &glib::Bytes::from_owned(copies.into_bytes()),
        ),
    ]))
}

fn drag(widget: &impl IsA<gtk::Widget>, paths: impl Fn() -> Vec<PathBuf> + 'static) {
    let source = gtk::DragSource::new();
    source.set_actions(gdk::DragAction::COPY);
    source.connect_prepare(move |_, _, _| content(&paths()));
    source.connect_drag_begin(|_, drag| {
        let icon = gtk::DragIcon::for_drag(drag);
        if let Some(icon) = icon.downcast_ref::<gtk::DragIcon>() {
            let badge = self::icon("folder-drag-accept", 36);
            icon.set_child(Some(&badge));
        }
    });
    widget.add_controller(source);
}
pub struct Shelf {
    win: gtk::ApplicationWindow,
    items: RefCell<Items>,
    list: BoxUi,
    count: gtk::Label,
    note: Notice,
    controls: BoxUi,
    bundle: gtk::Button,
}

impl Shelf {
    pub fn show(app: &Rc<App>, paths: Vec<PathBuf>) {
        if app.shelf.borrow().is_none() {
            let shelf = Self::new(app);
            app.shelf.replace(Some(shelf));
        }
        let shelf = app.shelf.borrow().as_ref().unwrap().clone();
        if !paths.is_empty() {
            shelf.add(paths);
        }
        shelf.win.present();
    }
    fn new(app: &Rc<App>) -> Rc<Self> {
        let win = gtk::ApplicationWindow::builder()
            .application(&app.gtk)
            .title("File shelf")
            .icon_name(ID)
            .default_width(470)
            .default_height(440)
            .build();
        win.add_css_class("pt");
        let bar = row(9);
        bar.add_css_class("pt-header");
        let title = row(9);
        title.append(&icon("folder-drag-accept", 19));
        title.append(&label("File shelf", "brand"));
        let count = label("", "pill");
        count.set_valign(gtk::Align::Center);
        title.append(&count);
        let handle = gtk::WindowHandle::new();
        handle.set_hexpand(true);
        handle.set_child(Some(&title));
        bar.append(&handle);
        let pin = icon_button("view-pin", "Keep the shelf on top");
        bar.append(&pin);
        bar.append(&gtk::WindowControls::new(gtk::PackType::End));
        win.set_titlebar(Some(&bar));
        let note = Notice::new();
        let panel = gtk::Overlay::new();
        let body = col(12);
        body.add_css_class("palette");
        let top = row(7);
        let add = action("Add files", "list-add", "");
        let paste = action("Paste", "edit-paste", "");
        paste.set_tooltip_text(Some("Paste files copied in a file manager"));
        let empty = button("Clear", "quiet");
        top.append(&add);
        top.append(&paste);
        top.append(&spacer());
        top.append(&empty);
        body.append(&top);
        let list = col(3);
        let view = scroll(&list);
        view.add_css_class("well");
        view.set_min_content_height(140);
        body.append(&view);
        let controls = row(8);
        let send = icon_button("folder-projects", "Add to File workshop");
        let paths = button("Copy paths", "");
        let bundle = action("Drag or copy all", "edit-copy", "primary");
        bundle.set_hexpand(true);
        bundle.set_cursor_from_name(Some("grab"));
        controls.append(&send);
        controls.append(&paths);
        controls.append(&bundle);
        body.append(&controls);
        body.append(&crate::common::body("Drag an item or the whole set to another app. Closing clears this list and leaves the originals in place."));
        panel.set_child(Some(&body));
        panel.add_overlay(&note.widget);
        win.set_child(Some(&panel));
        let shelf = Rc::new(Self {
            win,
            items: Default::default(),
            list,
            count,
            note,
            controls,
            bundle,
        });
        shelf.win.connect_close_request(glib::clone!(
            #[weak]
            app,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                app.shelf.take();
                glib::Propagation::Proceed
            }
        ));
        shortcuts(
            &shelf.win,
            glib::clone!(
                #[weak]
                shelf,
                #[upgrade_or]
                false,
                move |key, mods| {
                    if !mods.contains(gdk::ModifierType::CONTROL_MASK) {
                        return false;
                    }
                    match key {
                        gdk::Key::w => shelf.win.close(),
                        gdk::Key::v => shelf.paste(),
                        gdk::Key::c => shelf.copy_all(),
                        _ => return false,
                    }
                    true
                }
            ),
        );
        drop_files(
            &body,
            glib::clone!(
                #[weak]
                shelf,
                move |files| shelf.add(files)
            ),
        );
        add.connect_clicked(glib::clone!(
            #[weak]
            shelf,
            move |_| {
                let weak = Rc::downgrade(&shelf);
                choose_files(&shelf.win, &shelf.note, move |files| {
                    if let Some(shelf) = weak.upgrade() {
                        shelf.add(files);
                    }
                });
            }
        ));
        send.connect_clicked(glib::clone!(
            #[weak]
            shelf,
            #[weak]
            app,
            move |_| app.files(shelf.items.borrow().0.clone())
        ));
        empty.connect_clicked(glib::clone!(
            #[weak]
            shelf,
            move |_| {
                shelf.items.take();
                shelf.render();
            }
        ));
        paste.connect_clicked(glib::clone!(
            #[weak]
            shelf,
            move |_| shelf.paste()
        ));
        paths.connect_clicked(glib::clone!(
            #[weak]
            shelf,
            move |_| {
                if let Some(lines) = shelf.items.borrow().lines() {
                    shelf.note.copy(&lines);
                } else {
                    shelf.note.show(
                        "Some names cannot be copied as lines of text. Drag the files instead.",
                    );
                }
            }
        ));
        drag(
            &shelf.bundle,
            glib::clone!(
                #[weak]
                shelf,
                #[upgrade_or_default]
                move || shelf.items.borrow().0.clone()
            ),
        );
        shelf.bundle.connect_clicked(glib::clone!(
            #[weak]
            shelf,
            move |_| shelf.copy_all()
        ));
        // Disabling the widget mid-click discards the next press at a stationary pointer.
        let pin_busy = Rc::new(std::cell::Cell::new(false));
        pin.connect_clicked(glib::clone!(
            #[weak] shelf,
            move |pin| {
                if pin_busy.replace(true) { return; }
                let pin_busy = pin_busy.clone();
                let pin = pin.clone();
                let note = shelf.note.clone();
                glib::spawn_future_local(async move {
                    let res = bridge::command::<bool>(serde_json::json!({"op":"shelf"})).await;
                    match res {
                        Ok(above) => {
                            toggle_style(&pin, "selected", above);
                            let text = if above {"Unpin the shelf"} else {"Keep the shelf on top"};
                            pin.set_tooltip_text(Some(text));
                            pin.update_property(&[gtk::accessible::Property::Label(text)]);
                        }
                        Err(_) => note.show("Pinning uses the GNOME companion. You can also use the title bar menu."),
                    }
                    pin_busy.set(false);
                });
            }
        ));
        shelf.render();
        shelf
    }

    fn add(self: &Rc<Self>, paths: Vec<PathBuf>) {
        let result = self.items.borrow_mut().add(paths);
        match result {
            Ok(()) => self.render(),
            Err(e) => self.note.show(e),
        }
    }
    fn paste(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let clipboard = self.win.clipboard();
        glib::spawn_future_local(async move {
            let paths = clipboard
                .read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT)
                .await
                .ok()
                .and_then(|v| v.get::<gdk::FileList>().ok())
                .and_then(|list| local_paths(list.files()));
            let Some(shelf) = weak.upgrade() else { return };
            match paths {
                Some(paths) => shelf.add(paths),
                None => shelf
                    .note
                    .show("Copy local files in your file manager first."),
            }
        });
    }
    fn copy_all(&self) {
        let Some(data) = content(&self.items.borrow().0) else {
            return;
        };
        if self.win.clipboard().set_content(Some(&data)).is_ok() {
            self.note.show("Copied files. Paste them in a folder.");
        } else {
            self.note.show("Could not offer files to the clipboard.");
        }
    }
    fn render(self: &Rc<Self>) {
        clear(&self.list);
        let files = self.items.borrow();
        let count = files.0.len();
        self.count.set_text(&count.to_string());
        self.controls.set_sensitive(count > 0);
        if count == 0 {
            let hint = col(8);
            hint.set_vexpand(true);
            hint.set_halign(gtk::Align::Center);
            hint.set_valign(gtk::Align::Center);
            let image = icon("folder-drag-accept", 42);
            image.add_css_class("accent");
            hint.append(&image);
            hint.append(&label("Drop files or folders here", "heading"));
            let info = label("Collect items from different places", "detail");
            info.set_xalign(0.5);
            hint.append(&info);
            self.list.append(&hint);
        }
        for path in &files.0 {
            self.list.append(&self.item(path));
        }
    }
    fn item(self: &Rc<Self>, path: &Path) -> BoxUi {
        let group = row(9);
        group.add_css_class("shelf-row");
        let handle = row(9);
        handle.set_hexpand(true);
        handle.set_cursor_from_name(Some("grab"));
        handle.append(&icon("document-send", 18));
        let details = col(3);
        let caption = |s: &Path| s.to_string_lossy().replace(char::is_control, "�");
        let name = path.file_name().map(Path::new).unwrap_or(path);
        let location = line(&caption(path.parent().unwrap_or(path)), "detail");
        location.set_ellipsize(gtk::pango::EllipsizeMode::Start);
        let title = line(&caption(name), "caption");
        title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        details.append(&title);
        details.append(&location);
        handle.append(&details);
        handle.set_tooltip_text(Some(&caption(path)));
        let copy = path.to_owned();
        drag(&handle, move || vec![copy.clone()]);
        let path = path.to_owned();
        let remove = icon_button("window-close", "Remove from the shelf");
        remove.connect_clicked(glib::clone!(
            #[weak(rename_to=shelf)]
            self,
            move |_| {
                shelf.items.borrow_mut().0.retain(|p| *p != path);
                shelf.render();
            }
        ));
        group.append(&handle);
        group.append(&remove);
        group
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_remain_in_drop_order_and_a_failed_batch_adds_nothing() {
        let mut list = Items::default();
        list.add(vec!["/tmp/a b".into(), "/tmp/z".into(), "/tmp/a b".into()])
            .unwrap();
        assert!(list.add(vec!["relative".into()]).is_err());
        assert!(
            list.add((0..LIMIT).map(|i| format!("/tmp/{i}").into()).collect())
                .is_err()
        );
        assert_eq!(list.lines().as_deref(), Some("/tmp/a b\n/tmp/z"));
        list.add(vec!["/tmp/new\nline".into()]).unwrap();
        assert!(list.lines().is_none());
    }
}
