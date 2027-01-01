use crate::{common::*, latest::Latest, media};
use gtk::{gio, glib, prelude::*};
use image::{Rgba, RgbaImage};
use qrcode::{Color, QrCode};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
const LIMIT: usize = 1024;
const BORDER: usize = 4;

struct Code {
    size: usize,
    data: Vec<Color>,
}
impl Code {
    fn new(input: &str) -> Option<Self> {
        if input.is_empty() || input.len() > LIMIT {
            return None;
        }
        let qr = QrCode::new(input.as_bytes()).ok()?;
        Some(Self {
            size: qr.width(),
            data: qr.to_colors(),
        })
    }
    fn modules(&self) -> usize {
        self.size + 2 * BORDER
    }
    fn render(&self) -> RgbaImage {
        let width = self.modules() * 8;
        RgbaImage::from_fn(width as u32, width as u32, |x, y| {
            let (x, y) = (x as usize / 8, y as usize / 8);
            let inner = BORDER..self.size + BORDER;
            if inner.contains(&x)
                && inner.contains(&y)
                && self.data[(y - BORDER) * self.size + x - BORDER] == Color::Dark
            {
                Rgba([0, 0, 0, 255])
            } else {
                Rgba([255; 4])
            }
        })
    }
}

fn read_code(image: RgbaImage) -> Result<String, &'static str> {
    let gray = image::DynamicImage::ImageRgba8(image).into_luma8();
    let mut reader = rqrr::PreparedImage::prepare(gray);
    let codes = reader.detect_grids();
    match codes.as_slice() {
        [] => Err("No QR code found. Try a clear image with a white margin."),
        [code] => {
            let (_, text) = code
                .decode()
                .map_err(|_| "Could not decode the QR as text.")?;
            if text.contains('\0') || text.is_empty() || text.len() > LIMIT {
                return Err("Choose a text QR with up to 1,024 bytes and no null characters.");
            }
            Ok(text)
        }
        _ => Err("More than one code found. Crop to one code and try again."),
    }
}
pub fn page(note: &Notice) -> BoxUi {
    let (p, _) = crate::common::page(
        "QR transfer",
        "Move text between screens with a scan. Generate or read a code locally.",
    );
    let top = row(16);
    top.set_homogeneous(true);
    let editor = col(12);
    let code_display = section("");
    let (panel, source) = text_area(true, 210);
    source.update_property(&[gtk::accessible::Property::Label("QR text or link")]);
    let header = row(6);
    header.append(&label("Text or link", "heading"));
    header.append(&spacer());
    let clear = button("Clear", "quiet");
    header.append(&clear);
    header.append(&paste_button(&source, note));
    editor.append(&header);
    editor.append(&panel);
    let foot = row(6);
    let size = line("", "detail");
    let copy_text = action("Copy text", "edit-copy", "");
    foot.append(&size);
    foot.append(&copy_text);
    editor.append(&foot);
    top.append(&editor);
    let preview = gtk::DrawingArea::new();
    preview.set_content_height(286);
    preview.set_vexpand(true);
    preview.set_hexpand(true);
    let canvas = gtk::Overlay::new();
    canvas.set_child(Some(&preview));
    let empty = col(9);
    empty.set_valign(gtk::Align::Center);
    empty.set_halign(gtk::Align::Center);
    let qr = icon("view-app-grid", 43);
    qr.add_css_class("icon");
    empty.append(&qr);
    let prompt = label("Paste text to make a code", "muted");
    empty.append(&prompt);
    canvas.add_overlay(&empty);
    code_display.append(&canvas);
    let save_bar = row(8);
    save_bar.set_halign(gtk::Align::Center);
    let copy = action("Copy QR", "edit-copy", "");
    let save = action("Save PNG", "document-save", "primary");
    save_bar.append(&copy);
    save_bar.append(&save);
    code_display.append(&save_bar);
    top.append(&code_display);
    p.append(&top);
    let data = Rc::new(RefCell::new(None::<Code>));
    preview.set_draw_func(glib::clone!(
        #[strong]
        data,
        move |_, cr, w, h| {
            let store = data.borrow();
            let Some(code) = store.as_ref() else { return };
            let step = w.min(h) / code.modules() as i32;
            if step < 1 {
                return;
            }
            let side = step * code.modules() as i32;
            cr.translate(f64::from((w - side) / 2), f64::from((h - side) / 2));
            cr.set_source_rgb(1., 1., 1.);
            cr.rectangle(0., 0., side.into(), side.into());
            let _ = cr.fill();
            cr.set_source_rgb(0., 0., 0.);
            for (i, c) in code.data.iter().enumerate() {
                if *c == Color::Dark {
                    let x = i % code.size + BORDER;
                    let y = i / code.size + BORDER;
                    cr.rectangle(
                        f64::from(x as i32 * step),
                        f64::from(y as i32 * step),
                        step.into(),
                        step.into(),
                    );
                }
            }
            let _ = cr.fill();
        }
    ));
    let generation = Rc::new(Cell::new(0_u64));
    let latest = Latest::default();
    let update = glib::clone!(
        #[strong]
        generation,
        #[weak]
        size,
        #[weak]
        save_bar,
        #[weak]
        empty,
        #[weak]
        copy_text,
        #[weak]
        preview,
        #[weak]
        prompt,
        #[strong]
        data,
        move |b: &gtk::TextBuffer| {
            latest.cancel();
            generation.set(generation.get().wrapping_add(1));
            let content = if b.char_count() as usize <= LIMIT {
                Some(buffer_text(b))
            } else {
                None
            };
            let bytes = content
                .as_ref()
                .map(String::len)
                .unwrap_or_else(|| b.char_count() as usize);
            size.set_text(&if bytes > LIMIT {
                "Over 1,024 bytes".into()
            } else {
                format!("{bytes} of 1,024 bytes")
            });
            toggle_style(&size, "warn", bytes > LIMIT);
            let ok = (1..=LIMIT).contains(&bytes);
            copy_text.set_sensitive(ok);
            data.take();
            preview.queue_draw();
            save_bar.set_sensitive(false);
            empty.set_visible(true);
            prompt.set_text(if bytes == 0 {
                "Paste text to make a code"
            } else if !ok {
                "Shorten the text"
            } else {
                "Encoding…"
            });
            if !ok {
                return;
            }
            let content = content.unwrap_or_default();
            let data = data.clone();
            latest.run(
                100,
                move || Code::new(&content),
                move |code| {
                    if let Ok(Some(code)) = code {
                        data.replace(Some(code));
                        empty.set_visible(false);
                        save_bar.set_sensitive(true);
                        preview.queue_draw();
                    } else {
                        prompt.set_text("Could not create this code.");
                    }
                },
            );
        }
    );
    update(&source.buffer());
    source.buffer().connect_changed(update);
    clear.connect_clicked(glib::clone!(
        #[weak]
        source,
        move |_| {
            let b = source.buffer();
            b.begin_irreversible_action();
            b.set_text("");
            b.end_irreversible_action();
            source.grab_focus();
        }
    ));
    copy_text.connect_clicked(glib::clone!(
        #[strong]
        note,
        #[weak]
        source,
        move |_| note.copy(&buffer_text(&source.buffer()))
    ));
    copy.connect_clicked(glib::clone!(
        #[strong]
        note,
        #[strong]
        data,
        move |_| {
            if let Some(code) = data.borrow().as_ref() {
                media::copy_image(&note, &code.render());
            }
        }
    ));
    save.connect_clicked(glib::clone!(
        #[strong]
        note,
        move |_| {
            let Some(pixels) = data.borrow().as_ref().map(Code::render) else {
                return;
            };
            let note = note.clone();
            glib::spawn_future_local(async move {
                match gio::spawn_blocking(move || pixel_lab::encode_png(&pixels)).await {
                    Ok(Ok(bytes)) => note.export_png(bytes, "transfer.png"),
                    _ => note.show("Could not encode the image."),
                }
            });
        }
    ));
    let decode = section("Read a QR image");
    let info = body(
        "Drop a PNG, JPEG or WebP here. The decoded text replaces the input above. Links stay closed.",
    );
    info.set_max_width_chars(88);
    decode.append(&info);
    let reader = Latest::default();
    let controls = media::controls(
        &p,
        note,
        "Open image",
        "Paste image",
        false,
        glib::clone!(
            #[weak]
            source,
            #[strong]
            note,
            move |image| {
                let current = generation.get();
                let watch = generation.clone();
                let note = note.clone();
                reader.run(
                    0,
                    move || read_code(image),
                    move |result| {
                        if current != watch.get() {
                            note.show("Input changed. Scan again to replace it.");
                            return;
                        }
                        match result {
                            Ok(Ok(s)) => {
                                source.buffer().set_text(&s);
                                note.show("QR text decoded");
                            }
                            Ok(Err(e)) => note.show(e),
                            Err(_) => note.show("Could not read the QR code."),
                        }
                    },
                );
            }
        ),
    );
    decode.append(&controls);
    p.append(&decode);
    wrapped(&p)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exported_qr_can_be_read_without_network() {
        for s in [
            "https://example.org/a?b=12&c=test#docs",
            "toolbox\n東京 • café",
        ] {
            let code = Code::new(s).unwrap();
            let image = code.render();
            for x in 0..image.width() {
                for y in 0..32 {
                    assert_eq!(*image.get_pixel(x, y), Rgba([255; 4]));
                }
            }
            let bytes = pixel_lab::encode_png(&image).unwrap();
            assert_eq!(
                read_code(pixel_lab::decode(&bytes, pixel_lab::Limits::default()).unwrap())
                    .unwrap(),
                s
            );
        }
        assert!(Code::new("").is_none());
        assert!(Code::new(&"x".repeat(1025)).is_none());
        assert!(read_code(RgbaImage::new(128, 128)).is_err());
    }
}
