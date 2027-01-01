use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
};

pub const ID: &str = "com.heidrickla.LinuxPowerToys";
pub type BoxUi = gtk::Box;

pub fn row(space: i32) -> BoxUi {
    gtk::Box::new(gtk::Orientation::Horizontal, space)
}
pub fn col(space: i32) -> BoxUi {
    gtk::Box::new(gtk::Orientation::Vertical, space)
}

pub fn label(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.);
    if !class.is_empty() {
        l.add_css_class(class);
    }
    l
}
pub fn line(text: &str, class: &str) -> gtk::Label {
    let l = label(text, class);
    l.set_hexpand(true);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l.set_width_chars(1);
    l
}
pub fn body(text: &str) -> gtk::Label {
    let l = label(text, "muted");
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_max_width_chars(54);
    l
}
pub fn button(text: &str, class: &str) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    if !class.is_empty() {
        b.add_css_class(class);
    }
    b.set_valign(gtk::Align::Center);
    b.set_cursor_from_name(Some("pointer"));
    b
}
pub fn icon(name: &str, size: i32) -> gtk::Image {
    let i = gtk::Image::from_icon_name(&format!("{name}-symbolic"));
    i.set_pixel_size(size);
    i
}
pub fn icon_button(name: &str, hint: &str) -> gtk::Button {
    let b = button("", "quiet");
    b.set_child(Some(&icon(name, 17)));
    b.set_tooltip_text(Some(hint));
    b.update_property(&[gtk::accessible::Property::Label(hint)]);
    b
}
pub fn action(text: &str, name: &str, class: &str) -> gtk::Button {
    let b = button("", class);
    let content = row(7);
    content.set_halign(gtk::Align::Center);
    content.append(&icon(name, 16));
    content.append(&label(text, ""));
    b.set_child(Some(&content));
    b
}
pub fn spacer() -> BoxUi {
    let s = row(0);
    s.set_hexpand(true);
    s
}
pub fn key(text: &str) -> gtk::Label {
    let l = label(text, "key");
    l.set_valign(gtk::Align::Center);
    l
}
pub fn divider() -> gtk::Separator {
    gtk::Separator::new(gtk::Orientation::Horizontal)
}
pub fn entry(hint: &str) -> gtk::Entry {
    let field = gtk::Entry::new();
    field.set_placeholder_text(Some(hint));
    field.set_hexpand(true);
    field.set_width_chars(6);
    field.update_property(&[gtk::accessible::Property::Label(hint)]);
    field
}
pub fn field(name: &str, widget: &impl IsA<gtk::Widget>) -> BoxUi {
    let box_ = col(7);
    let title = label(name, "caption");
    title.set_mnemonic_widget(Some(widget));
    widget
        .as_ref()
        .update_property(&[gtk::accessible::Property::Label(name)]);
    box_.append(&title);
    box_.append(widget);
    box_
}
pub fn section(title: &str) -> BoxUi {
    let group = col(12);
    group.add_css_class("sheet");
    if !title.is_empty() {
        group.append(&label(title, "heading"));
    }
    group
}
pub fn scroll(widget: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(widget)
        .vexpand(true)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build()
}
pub fn page(title: &str, subtitle: &str) -> (BoxUi, BoxUi) {
    let p = col(18);
    p.add_css_class("page");
    let top = row(12);
    let info = col(4);
    info.set_hexpand(true);
    info.append(&label(title, "title"));
    let desc = body(subtitle);
    desc.set_max_width_chars(73);
    info.append(&desc);
    top.append(&info);
    p.append(&top);
    (p, top)
}
pub fn wrapped(page: &BoxUi) -> BoxUi {
    let view = col(0);
    view.append(&scroll(page));
    view
}
pub fn choice(choices: &[&str], index: u32) -> gtk::DropDown {
    let widget = gtk::DropDown::from_strings(choices);
    widget.set_selected(index);
    widget.set_valign(gtk::Align::Center);
    widget
}
pub fn copy_button(text: &gtk::Label, notice: &Notice) -> gtk::Button {
    let copy = icon_button("edit-copy", "Copy value");
    copy.connect_clicked(glib::clone!(
        #[weak]
        text,
        #[strong]
        notice,
        move |_| notice.copy(&text.text())
    ));
    copy
}
pub async fn clipboard_bytes(
    clipboard: &gdk::Clipboard,
    types: &[&str],
    limit: usize,
    missing: &str,
    too_big: &str,
) -> Result<Vec<u8>, String> {
    use futures_util::future::{Either, select};
    let read = async {
        let (stream, _) = clipboard
            .read_future(types, glib::Priority::DEFAULT)
            .await
            .map_err(|_| missing.to_owned())?;
        let mut bytes = Vec::new();
        loop {
            let remaining = limit - bytes.len();
            let chunk = stream
                .read_bytes_future((remaining + 1).min(65536), glib::Priority::DEFAULT)
                .await
                .map_err(|_| "Clipboard transfer interrupted.".to_string())?;
            if chunk.is_empty() {
                return Ok(bytes);
            }
            if chunk.len() > remaining {
                return Err(too_big.into());
            }
            bytes.extend_from_slice(&chunk);
        }
    };
    match select(
        Box::pin(read),
        glib::timeout_future(std::time::Duration::from_secs(12)),
    )
    .await
    {
        Either::Left((bytes, _)) => bytes,
        Either::Right(_) => Err("The clipboard owner did not respond.".into()),
    }
}

pub async fn clipboard_text(clipboard: &gdk::Clipboard) -> Result<String, String> {
    let bytes = clipboard_bytes(
        clipboard,
        &["text/plain;charset=utf-8", "text/plain"],
        quick_tools::MAX_TEXT_INPUT_BYTES,
        "Copy some text first.",
        "Paste up to 1 MiB of text at a time.",
    )
    .await?;
    if bytes.is_empty() {
        return Err("Copy some text first.".into());
    }
    if bytes.contains(&0) {
        return Err("Text contains a null character.".into());
    }
    String::from_utf8(bytes).map_err(|_| "The clipboard is not UTF-8 text.".into())
}
pub fn paste_button(view: &gtk::TextView, notice: &Notice) -> gtk::Button {
    let paste = action("Paste", "edit-paste", "");
    paste.connect_clicked(glib::clone!(
        #[weak]
        view,
        #[strong]
        notice,
        move |_| {
            notice.paste(move |s| {
                view.buffer().set_text(&s);
                view.grab_focus();
            });
        }
    ));
    paste
}
pub fn clear(b: &BoxUi) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}
pub fn text_area(editable: bool, min: i32) -> (gtk::ScrolledWindow, gtk::TextView) {
    let v = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .editable(editable)
        .monospace(true)
        .top_margin(15)
        .bottom_margin(15)
        .left_margin(15)
        .right_margin(15)
        .accepts_tab(false)
        .build();
    v.add_css_class("editor");
    let panel = scroll(&v);
    panel.set_min_content_height(min);
    panel.add_css_class("well");
    (panel, v)
}
pub fn buffer_text(buffer: &gtk::TextBuffer) -> String {
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), false)
        .to_string()
}
pub fn drop_files(w: &impl IsA<gtk::Widget>, handler: impl Fn(Vec<PathBuf>) + 'static) {
    let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    drop.connect_drop(move |_, value, _, _| {
        let Ok(files) = value.get::<gdk::FileList>() else {
            return false;
        };
        let Some(paths) = local_paths(files.files()) else {
            return false;
        };
        handler(paths);
        true
    });
    w.add_controller(drop);
}

pub fn local_paths(files: Vec<gio::File>) -> Option<Vec<PathBuf>> {
    if files.is_empty() {
        return None;
    }
    files.into_iter().map(|f| f.path()).collect()
}
pub fn choose_files(
    parent: &impl IsA<gtk::Window>,
    note: &Notice,
    add: impl FnOnce(Vec<PathBuf>) + 'static,
) {
    let dialog = gtk::FileDialog::builder()
        .title("Choose local files")
        .accept_label("Add files")
        .build();
    let request = dialog.open_multiple_future(Some(parent));
    let note = note.clone();
    glib::spawn_future_local(async move {
        match request.await {
            Ok(files) => {
                let paths = files
                    .iter::<gio::File>()
                    .collect::<Result<Vec<_>, _>>()
                    .ok()
                    .and_then(local_paths);
                if let Some(paths) = paths {
                    add(paths)
                } else {
                    note.show("Choose only local files.")
                }
            }
            Err(e) if e.matches(gtk::DialogError::Dismissed) => (),
            Err(e) => note.show(e.message()),
        }
    });
}

pub fn config(name: &str) -> PathBuf {
    glib::user_config_dir().join("linux-powertoys").join(name)
}

#[derive(Clone)]
pub struct Notice {
    pub widget: gtk::Label,
    revision: Rc<Cell<u64>>,
}
impl Notice {
    pub fn new() -> Self {
        let widget = label("", "toast");
        widget.set_visible(false);
        widget.set_halign(gtk::Align::Center);
        widget.set_valign(gtk::Align::End);
        widget.set_can_target(false);
        widget.set_wrap(true);
        widget.set_max_width_chars(60);
        Self {
            widget,
            revision: Default::default(),
        }
    }
    pub fn show(&self, text: impl AsRef<str>) {
        let serial = self.revision.get().wrapping_add(1);
        self.revision.set(serial);
        self.widget.set_label(text.as_ref());
        self.widget.set_visible(true);
        let n = self.clone();
        glib::timeout_add_seconds_local_once(4, move || {
            if n.revision.get() == serial {
                n.widget.set_visible(false);
            }
        });
    }
    pub fn copy(&self, text: &str) {
        if !text.is_empty() {
            self.widget.clipboard().set_text(text);
            self.show("Copied to the clipboard");
        }
    }
    pub fn open(&self, path: &Path) {
        let uri = gio::File::for_path(path).uri();
        if let Err(e) = gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE) {
            self.show(format!("Could not open the folder. {e}"));
        }
    }
    pub fn paste(&self, callback: impl FnOnce(String) + 'static) {
        let n = self.clone();
        let clipboard = self.widget.clipboard();
        glib::spawn_future_local(async move {
            match clipboard_text(&clipboard).await {
                Ok(text) => callback(text),
                Err(e) => n.show(e),
            }
        });
    }
    pub fn export_png(&self, bytes: Vec<u8>, suggested: &str) {
        let dialog = gtk::FileDialog::builder()
            .title("Save a new PNG")
            .accept_label("Save copy")
            .initial_name(suggested)
            .build();
        let owner = self.widget.root().and_downcast::<gtk::Window>();
        let n = self.clone();
        glib::spawn_future_local(async move {
            match dialog.save_future(owner.as_ref()).await {
                Ok(file) => {
                    let Some(path) = file.path() else {
                        n.show("Choose a local folder.");
                        return;
                    };
                    if !path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                    {
                        n.show("Use a filename ending in .png.");
                        return;
                    }
                    match gio::spawn_blocking(move || write_new(&path, &bytes)).await {
                        Ok(Ok(())) => n.show("PNG saved"),
                        Ok(Err(e)) => n.show(format!("Could not save a new file. {e}")),
                        Err(_) => n.show("Could not save the image."),
                    }
                }
                Err(e) if e.matches(gtk::DialogError::Dismissed) => (),
                Err(e) => n.show(e.message()),
            }
        });
    }
}
pub fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn texture(image: &image::RgbaImage) -> gdk::MemoryTexture {
    gdk::MemoryTexture::new(
        image.width() as i32,
        image.height() as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from(image.as_raw()),
        4 * image.width() as usize,
    )
}

pub fn toggle_style(w: &impl IsA<gtk::Widget>, class: &str, active: bool) {
    if active {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}
pub fn shortcuts(
    owner: &impl IsA<gtk::Widget>,
    handler: impl Fn(gdk::Key, gdk::ModifierType) -> bool + 'static,
) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, mods| {
        if handler(key, mods) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    owner.add_controller(keys);
}
#[cfg(test)]
mod tests {
    #[test]
    fn no_overwrite_even_on_repeat() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("private.png");
        super::write_new(&file, b"first").unwrap();
        assert!(super::write_new(&file, b"second").is_err());
        assert_eq!(std::fs::read(file).unwrap(), b"first");
    }
}
