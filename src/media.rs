//! The only image ingress shared by QR transfer and Screenshot studio.
use crate::common::*;
use futures_util::future::Either;
use gtk::{gdk, gio, glib, prelude::*};
use image::RgbaImage;
use pixel_lab::Limits;
use std::{
    cell::Cell,
    io::Read,
    path::{Path, PathBuf},
    rc::Rc,
};

const TYPES: &[&str] = &["image/png", "image/jpeg", "image/webp"];
type Response = Result<RgbaImage, String>;

fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    use rustix::fs::{Mode, OFlags, open};
    // Inspect the opened descriptor; a named pipe or device must never stall a worker.
    let fd = open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .map_err(|e| format!("Could not open the image. {e}"))?;
    let f = std::fs::File::from(fd);
    let meta = f.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Select a regular local image.".into());
    }
    let max = Limits::default().max_input_bytes as u64;
    if meta.len() > max {
        return Err("Choose an image up to 32 MiB.".into());
    }
    let mut bytes = Vec::new();
    f.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

async fn decode(input: Input) -> Response {
    let load = match input {
        Input::File(path) => Either::Left(path),
        Input::Capture => match crate::screenshot::capture().await? {
            Some(path) => Either::Left(path),
            None => return Err("Screenshot cancelled.".into()),
        },
        Input::Clipboard(c) => Either::Right(
            clipboard_bytes(
                &c,
                TYPES,
                Limits::default().max_input_bytes,
                "Copy a PNG, JPEG or WebP image first.",
                "Paste an image up to 32 MiB.",
            )
            .await?,
        ),
    };
    gio::spawn_blocking(move || {
        let bytes = match load {
            Either::Left(path) => read_file(&path)?,
            Either::Right(bytes) => bytes,
        };
        pixel_lab::decode(&bytes, Limits::default()).map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Could not read this image.")?
}
enum Input {
    Capture,
    File(PathBuf),
    Clipboard(gdk::Clipboard),
}
pub fn controls(
    drop: &BoxUi,
    note: &Notice,
    open_caption: &str,
    paste_caption: &str,
    capture: bool,
    ready: impl Fn(RgbaImage) + 'static,
) -> BoxUi {
    let busy = Rc::new(Cell::new(false));
    let ready = Rc::new(ready);
    let controls = row(7);
    let choose = action(open_caption, "document-open", "");
    let paste = action(paste_caption, "edit-paste", "");
    controls.append(&choose);
    controls.append(&paste);
    let handle = Rc::new(glib::clone!(
        #[strong]
        note,
        #[weak]
        controls,
        move |input: Input| {
            if busy.replace(true) {
                note.show("Finish opening the current image first.");
                return;
            }
            controls.set_sensitive(false);
            let guard = busy.clone();
            let ready = ready.clone();
            let note = note.clone();
            glib::spawn_future_local(async move {
                match decode(input).await {
                    Ok(image) => ready(image),
                    Err(e) => note.show(e),
                }
                guard.set(false);
                controls.set_sensitive(true);
            });
        }
    ));
    paste.connect_clicked(glib::clone!(
        #[strong]
        handle,
        move |b| handle(Input::Clipboard(b.clipboard()))
    ));
    if capture {
        let screenshot = action("Capture screen…", "camera-photo", "");
        screenshot.set_tooltip_text(Some(
            "Open the desktop screenshot dialog; area selection depends on the desktop.",
        ));
        screenshot.connect_clicked(glib::clone!(
            #[strong]
            handle,
            move |_| handle(Input::Capture)
        ));
        controls.append(&screenshot);
    }
    choose.connect_clicked(glib::clone!(
        #[strong]
        handle,
        #[strong]
        note,
        move |b| {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("PNG, JPEG or WebP"));
            for mime in TYPES {
                filter.add_mime_type(mime);
            }
            let list = gio::ListStore::new::<gtk::FileFilter>();
            list.append(&filter);
            let dialog = gtk::FileDialog::builder()
                .title("Choose an image")
                .filters(&list)
                .default_filter(&filter)
                .build();
            let parent = b.root().and_downcast::<gtk::Window>();
            let handle = handle.clone();
            let note = note.clone();
            glib::spawn_future_local(async move {
                match dialog.open_future(parent.as_ref()).await {
                    Ok(file) => {
                        if let Some(p) = file.path() {
                            handle(Input::File(p))
                        } else {
                            note.show("Choose a local file.");
                        }
                    }
                    Err(e) if e.matches(gtk::DialogError::Dismissed) => (),
                    Err(e) => note.show(e.message()),
                }
            });
        }
    ));
    drop_files(
        drop,
        glib::clone!(
            #[strong]
            note,
            move |mut files| {
                if files.len() != 1 {
                    note.show("Drop one image at a time.");
                    return;
                }
                handle(Input::File(files.remove(0)));
            }
        ),
    );
    controls
}

pub fn copy_image(note: &Notice, image: &RgbaImage) {
    note.widget.clipboard().set_texture(&texture(image));
    note.show("Image copied");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_links_pipes_and_oversize_before_decode() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("f.png");
        let g = d.path().join("g.png");
        let normal = std::fs::File::create(&f).unwrap();
        std::os::unix::fs::symlink(&f, &g).unwrap();
        assert!(read_file(&f).is_ok());
        assert!(read_file(&g).is_err());
        normal
            .set_len(Limits::default().max_input_bytes as u64 + 1)
            .unwrap();
        assert!(read_file(&f).is_err());
        assert!(read_file(d.path()).is_err());
        let pipe = d.path().join("pipe");
        rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, rustix::fs::Mode::RUSR).unwrap();
        assert!(read_file(&pipe).is_err());
    }
}
