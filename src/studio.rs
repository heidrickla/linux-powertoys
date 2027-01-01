use crate::{color, common::*, latest::Latest, media};
use gtk::{gdk, gio, glib, prelude::*};
use pixel_lab::{FrameOptions, Rect, RgbaImage, Swatch};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

#[derive(Clone, Copy)]
enum Edit {
    Mask(Rect),
    Crop(Rect),
}
#[derive(Clone, Debug)]
struct Recipe {
    region: Rect,
    masks: Vec<Rect>,
    fit: Option<u32>,
    frame: Option<FrameOptions>,
}
impl Recipe {
    fn from(
        original: &RgbaImage,
        edits: &[Edit],
        fit: Option<u32>,
        frame: Option<FrameOptions>,
    ) -> Self {
        let mut region = Rect {
            x: 0,
            y: 0,
            width: original.width(),
            height: original.height(),
        };
        let mut masks = vec![];
        for edit in edits {
            match *edit {
                Edit::Mask(r) => masks.push(r),
                Edit::Crop(r) => region = r,
            }
        }
        Self {
            region,
            masks,
            fit,
            frame,
        }
    }
    fn render(&self, source: &RgbaImage) -> Result<Rendered, pixel_lab::Error> {
        let Rect {
            x,
            y,
            width,
            height,
        } = self.region;
        let mut cropped =
            image::imageops::crop_imm(source, x as u32, y as u32, width, height).to_image();
        let masks = self
            .masks
            .iter()
            .map(|r| Rect {
                x: r.x - x,
                y: r.y - y,
                ..*r
            })
            .collect::<Vec<_>>();
        pixel_lab::redact(&mut cropped, &masks);
        // Transparent pixels are scrubbed before *either* the clipboard or PNG export.
        for pixel in cropped.pixels_mut() {
            if pixel[3] == 0 {
                pixel.0 = [0; 4];
            }
        }
        let screenshot = if let Some(max) = self.fit {
            pixel_lab::resize_to_fit(&cropped, max, max)?
        } else {
            cropped
        };
        let palette = pixel_lab::palette(&screenshot, 5);
        let image = if let Some(opt) = self.frame {
            pixel_lab::frame(&screenshot, &opt)?
        } else {
            screenshot
        };
        let mapping = Mapping {
            output: image.dimensions(),
            border: self.frame.map_or(0, |f| f.padding),
            region: self.region,
        };
        Ok(Rendered {
            image,
            palette,
            mapping,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Mapping {
    output: (u32, u32),
    border: u32,
    region: Rect,
}

#[derive(Clone, Copy)]
struct Placement {
    region: Rect,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}
impl Mapping {
    fn place(self, w: i32, h: i32) -> Placement {
        let ow = f64::from(self.output.0);
        let oh = f64::from(self.output.1);
        let scale = (f64::from(w) / ow).min(f64::from(h) / oh);
        let inset = f64::from(self.border) * scale;
        let width = ow * scale - inset * 2.;
        let height = oh * scale - inset * 2.;
        Placement {
            region: self.region,
            left: (f64::from(w) - width) / 2.,
            top: (f64::from(h) - height) / 2.,
            width,
            height,
        }
    }
}
#[derive(Clone, Copy)]
struct Drag {
    x: f64,
    y: f64,
    dx: f64,
    dy: f64,
}
impl Placement {
    fn select(self, drag: Drag) -> Option<Rect> {
        let Drag { x, y, dx, dy } = drag;
        if self.width <= 0. || self.height <= 0. || dx.abs() < 2. || dy.abs() < 2. {
            return None;
        }
        let project = |a: f64, b: f64, start: f64, span: f64, count: u32| {
            let scale = |value: f64| ((value - start) / span).clamp(0., 1.) * f64::from(count);
            let low = scale(a.min(b)).floor() as u32;
            let high = scale(a.max(b)).ceil() as u32;
            (low, high.saturating_sub(low))
        };
        let (left, width) = project(x, x + dx, self.left, self.width, self.region.width);
        let (top, height) = project(y, y + dy, self.top, self.height, self.region.height);
        if width == 0 || height == 0 {
            return None;
        }
        Some(Rect {
            x: self.region.x + left as i32,
            y: self.region.y + top as i32,
            width,
            height,
        })
    }
}

struct Rendered {
    image: RgbaImage,
    palette: Vec<Swatch>,
    mapping: Mapping,
}
struct Output {
    texture: gdk::MemoryTexture,
    image: Arc<RgbaImage>,
    mapping: Mapping,
}

pub struct Studio {
    page: BoxUi,
    note: Notice,
    picture: gtk::Picture,
    canvas: gtk::DrawingArea,
    placeholder: BoxUi,
    info: gtk::Label,
    palette: BoxUi,
    frame: gtk::DropDown,
    fit: gtk::DropDown,
    mode: gtk::DropDown,
    undo: gtk::Button,
    clear: gtk::Button,
    copy: gtk::Button,
    save: gtk::Button,
    edits: RefCell<Vec<Edit>>,
    original: RefCell<Option<Arc<RgbaImage>>>,
    rendered: RefCell<Option<Output>>,
    drag: Cell<Option<Drag>>,
    work: Latest,
}
impl Studio {
    pub fn new(note: &Notice) -> Rc<Self> {
        let (page, head) = page(
            "Screenshot studio",
            "Drag over the image to cover private details or crop. Every export is a flattened copy.",
        );
        let clear = button("Clear", "quiet");
        head.append(&clear);
        let controls = row(7);
        let mode = choice(&["Blackout", "Crop"], 0);
        let frame = choice(&["No frame", "Midnight", "Sea glass", "Ember"], 0);
        let fit = choice(&["Original", "2560 px", "1920 px", "1280 px", "800 px"], 0);
        let undo = icon_button("edit-undo", "Undo last edit");
        let copy = action("Copy", "edit-copy", "");
        let save = action("Save PNG", "document-save", "primary");
        for (v, k) in [
            (&mode, "Drag action"),
            (&frame, "Frame style"),
            (&fit, "Fit longest edge before framing"),
        ] {
            v.update_property(&[gtk::accessible::Property::Label(k)]);
            v.set_tooltip_text(Some(k));
            controls.append(v);
        }
        controls.append(&undo);
        controls.append(&spacer());
        controls.append(&copy);
        controls.append(&save);
        page.append(&controls);
        let view = gtk::Overlay::new();
        view.set_vexpand(true);
        view.add_css_class("photo");
        let area = gtk::DrawingArea::new();
        area.set_content_height(315);
        view.set_child(Some(&area));
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_can_shrink(true);
        picture.set_can_target(false);
        view.add_overlay(&picture);
        let canvas = gtk::DrawingArea::new();
        canvas.set_cursor_from_name(Some("crosshair"));
        canvas.set_hexpand(true);
        canvas.set_vexpand(true);
        view.add_overlay(&canvas);
        let placeholder = col(12);
        placeholder.set_valign(gtk::Align::Center);
        placeholder.set_halign(gtk::Align::Center);
        placeholder.add_css_class("photo-message");
        placeholder.set_can_target(false);
        let mark = icon("camera-photo", 46);
        placeholder.append(&mark);
        let welcome = label("Drop a screenshot here", "heading");
        welcome.set_halign(gtk::Align::Center);
        placeholder.append(&welcome);
        placeholder.append(&label(
            "PNG, JPEG or WebP    ·    Up to 32 MiB and 16 megapixels",
            "",
        ));
        view.add_overlay(&placeholder);
        page.append(&view);
        let info = line("", "muted");
        page.append(&info);
        let palette = row(8);
        palette.set_homogeneous(true);
        page.append(&palette);
        let studio = Rc::new(Self {
            page: wrapped(&page),
            note: note.clone(),
            picture,
            canvas,
            placeholder,
            info,
            palette,
            frame,
            fit,
            mode,
            undo,
            clear,
            copy,
            save,
            edits: Default::default(),
            original: Default::default(),
            rendered: Default::default(),
            drag: Default::default(),
            work: Default::default(),
        });
        let input = media::controls(
            &page,
            note,
            "Open",
            "Paste",
            false,
            glib::clone!(
                #[weak]
                studio,
                move |image| studio.load(image)
            ),
        );
        head.append(&input);
        studio.frame.connect_selected_notify(glib::clone!(
            #[weak]
            studio,
            move |_| studio.render()
        ));
        studio.fit.connect_selected_notify(glib::clone!(
            #[weak]
            studio,
            move |_| studio.render()
        ));
        studio.undo.connect_clicked(glib::clone!(
            #[weak]
            studio,
            move |_| {
                studio.edits.borrow_mut().pop();
                studio.render();
            }
        ));
        studio.clear.connect_clicked(glib::clone!(
            #[weak]
            studio,
            move |_| {
                studio.edits.borrow_mut().clear();
                studio.original.take();
                studio.render();
            }
        ));
        studio.copy.connect_clicked(glib::clone!(
            #[weak]
            studio,
            move |_| {
                if let Some(out) = studio.rendered.borrow().as_ref() {
                    studio.copy.clipboard().set_texture(&out.texture);
                    studio.note.show("Edited image copied");
                }
            }
        ));
        studio.save.connect_clicked(glib::clone!(
            #[weak]
            studio,
            move |_| studio.save_png()
        ));
        let drag = gtk::GestureDrag::new();
        drag.set_button(1);
        drag.connect_drag_begin(glib::clone!(
            #[weak]
            studio,
            move |_, x, y| {
                if studio.rendered.borrow().is_some() {
                    studio.drag.set(Some(Drag {
                        x,
                        y,
                        dx: 0.,
                        dy: 0.,
                    }));
                    studio.actions();
                }
            }
        ));
        drag.connect_drag_update(glib::clone!(
            #[weak]
            studio,
            move |_, dx, dy| {
                if let Some(start) = studio.drag.get() {
                    studio.drag.set(Some(Drag { dx, dy, ..start }));
                    studio.canvas.queue_draw();
                }
            }
        ));
        drag.connect_drag_end(glib::clone!(
            #[weak]
            studio,
            move |_, dx, dy| {
                let Some(start) = studio.drag.take() else {
                    return;
                };
                studio.canvas.queue_draw();
                let area = studio.rendered.borrow().as_ref().and_then(|output| {
                    output
                        .mapping
                        .place(studio.canvas.width(), studio.canvas.height())
                        .select(Drag { dx, dy, ..start })
                });
                if let Some(area) = area {
                    let edit = if studio.mode.selected() == 1 {
                        Edit::Crop(area)
                    } else {
                        Edit::Mask(area)
                    };
                    studio.edits.borrow_mut().push(edit);
                    studio.mode.set_selected(0);
                    studio.render();
                } else {
                    studio.actions();
                }
            }
        ));
        drag.connect_cancel(glib::clone!(
            #[weak]
            studio,
            move |_, _| {
                studio.drag.take();
                studio.canvas.queue_draw();
                studio.actions();
            }
        ));
        studio.canvas.add_controller(drag);
        studio.canvas.set_draw_func(glib::clone!(
            #[weak]
            studio,
            move |_, cr, _, _| {
                let Some(Drag { x, y, dx, dy }) = studio.drag.get() else {
                    return;
                };
                if studio.mode.selected() == 0 {
                    cr.set_source_rgb(0., 0., 0.);
                } else {
                    cr.set_source_rgba(0.23, 0.76, 0.72, 0.23);
                }
                cr.rectangle(x, y, dx, dy);
                let _ = cr.fill_preserve();
                cr.set_line_width(1.5);
                cr.set_source_rgb(0.46, 0.9, 0.83);
                let _ = cr.stroke();
            }
        ));
        studio.render();
        studio
    }
    pub fn page(&self) -> BoxUi {
        self.page.clone()
    }
    pub fn undo(&self) {
        if self.undo.is_sensitive() {
            self.undo.emit_clicked();
        }
    }
    fn load(self: &Rc<Self>, image: RgbaImage) {
        self.edits.borrow_mut().clear();
        self.mode.set_selected(0);
        self.original.replace(Some(Arc::new(image)));
        self.render();
    }
    fn actions(&self) {
        let ready = self.rendered.borrow().is_some() && self.drag.get().is_none();
        self.copy.set_sensitive(ready);
        self.save.set_sensitive(ready);
        self.clear.set_sensitive(self.original.borrow().is_some());
        self.undo.set_sensitive(!self.edits.borrow().is_empty());
    }
    fn render(self: &Rc<Self>) {
        self.work.cancel();
        // Invalidate the preview and both export actions together before processing any edit.
        self.rendered.take();
        self.drag.take();
        self.canvas.queue_draw();
        self.actions();
        self.picture.set_paintable(gdk::Paintable::NONE);
        clear(&self.palette);
        self.palette.set_visible(false);
        self.info.remove_css_class("warn");
        let source = self.original.borrow().clone();
        self.placeholder.set_visible(source.is_none());
        let Some(source) = source else {
            self.info
                .set_text("Use Shift + Super + S to take a snip on GNOME, then choose Paste.");
            return;
        };
        self.info.set_text("Preparing a new preview…");
        let fit = match self.fit.selected() {
            1 => Some(2560),
            2 => Some(1920),
            3 => Some(1280),
            4 => Some(800),
            _ => None,
        };
        let frame = match self.frame.selected() {
            1 => Some(FrameOptions::default()),
            2 => Some(FrameOptions {
                gradient_start: [27, 144, 143],
                gradient_end: [35, 54, 106],
                ..Default::default()
            }),
            3 => Some(FrameOptions {
                gradient_start: [246, 124, 84],
                gradient_end: [90, 39, 89],
                ..Default::default()
            }),
            _ => None,
        };
        let recipe = Recipe::from(&source, &self.edits.borrow(), fit, frame);
        let callback = glib::clone!(
            #[weak(rename_to=this)]
            self,
            move |result: Result<Result<Rendered, pixel_lab::Error>, ()>| {
                match result {
                    Ok(Ok(out)) => this.finish(out),
                    Ok(Err(e)) => {
                        this.info
                            .set_text(&format!("{e}. Try a smaller size or remove the frame."));
                        this.info.add_css_class("warn");
                    }
                    Err(_) => this.info.set_text("Could not render this image."),
                }
            }
        );
        self.work.run(20, move || recipe.render(&source), callback);
    }
    fn finish(&self, rendered: Rendered) {
        let Rendered {
            image,
            palette,
            mapping,
        } = rendered;
        let tex = texture(&image);
        self.picture.set_paintable(Some(&tex));
        let count = self.edits.borrow().len();
        self.info.set_text(&format!(
            "{} × {} px    ·    {count} edit{}    ·    Select a swatch to copy its hex color",
            image.width(),
            image.height(),
            if count == 1 { "" } else { "s" }
        ));
        for c in palette {
            let btn = button("", "wellbutton");
            let content = col(7);
            let swatch = color::swatch(c.rgb);
            swatch.set_content_height(26);
            let text = color::hex(c.rgb);
            content.append(&swatch);
            let code = label(&text, "mono");
            code.set_halign(gtk::Align::Center);
            content.append(&code);
            btn.set_child(Some(&content));
            btn.set_tooltip_text(Some("Copy hex color"));
            btn.update_property(&[gtk::accessible::Property::Label(&format!("Copy {text}"))]);
            btn.connect_clicked(glib::clone!(
                #[strong(rename_to=note)]
                self.note,
                move |_| note.copy(&text)
            ));
            self.palette.append(&btn);
        }
        self.palette
            .set_visible(self.palette.first_child().is_some());
        self.rendered.replace(Some(Output {
            texture: tex,
            image: Arc::new(image),
            mapping,
        }));
        self.actions();
    }
    fn save_png(self: &Rc<Self>) {
        let Some(image) = self.rendered.borrow().as_ref().map(|out| out.image.clone()) else {
            return;
        };
        let weak = Rc::downgrade(self);
        self.save.set_sensitive(false);
        glib::spawn_future_local(async move {
            let job = image.clone();
            let result = gio::spawn_blocking(move || pixel_lab::encode_png(&job)).await;
            let Some(studio) = weak.upgrade() else { return };
            // A user can draw another blackout while PNG compression is in progress.
            if studio
                .rendered
                .borrow()
                .as_ref()
                .is_none_or(|out| !Arc::ptr_eq(&out.image, &image))
                || studio.drag.get().is_some()
            {
                studio
                    .note
                    .show("The image changed. Save the new preview when ready.");
                return;
            }
            studio.actions();
            match result {
                Ok(Ok(bytes)) => studio.note.export_png(bytes, "screenshot.png"),
                _ => studio.note.show("Could not encode the image."),
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn select(x: f64, y: f64, dx: f64, dy: f64) -> Drag {
        Drag { x, y, dx, dy }
    }
    #[test]
    fn translated_drag_is_outward_rounded_and_respects_frame_and_letterbox() {
        let map = Mapping {
            output: (240, 140),
            border: 20,
            region: Rect {
                x: 250,
                y: 50,
                width: 400,
                height: 200,
            },
        };
        let p = map.place(480, 400);
        assert_eq!(
            p.select(select(40., 100., 40.2, 20.1)),
            Some(Rect {
                x: 250,
                y: 50,
                width: 41,
                height: 21
            })
        );
        assert_eq!(
            p.select(select(80.2, 120.1, -40.2, -20.1)),
            Some(Rect {
                x: 250,
                y: 50,
                width: 41,
                height: 21
            })
        );
        assert_eq!(p.select(select(0., 0., 12., 60.)), None);
        assert_eq!(p.select(select(0., 0., 480., 400.)), Some(map.region));
    }
    #[test]
    fn mask_survives_multiple_crops_frame_and_copy() {
        let source = RgbaImage::from_pixel(200, 150, image::Rgba([218, 20, 15, 255]));
        let changes = [
            Edit::Crop(Rect {
                x: 10,
                y: 10,
                width: 160,
                height: 120,
            }),
            Edit::Mask(Rect {
                x: 27,
                y: 41,
                width: 40,
                height: 40,
            }),
            Edit::Crop(Rect {
                x: 30,
                y: 40,
                width: 60,
                height: 60,
            }),
        ];
        let out = Recipe::from(&source, &changes, None, None)
            .render(&source)
            .unwrap();
        assert_eq!(out.image.dimensions(), (60, 60));
        assert_eq!(out.image.get_pixel(4, 8).0, [0, 0, 0, 255]);
        assert_eq!(out.image.get_pixel(48, 48).0, [218, 20, 15, 255]);
        let frame = Recipe::from(&source, &changes, Some(30), Some(FrameOptions::default()))
            .render(&source)
            .unwrap();
        assert_eq!(frame.image.dimensions(), (126, 126));
        assert_eq!(frame.image.get_pixel(58, 62).0, [0, 0, 0, 255]);
        assert_eq!(source.get_pixel(34, 48).0, [218, 20, 15, 255]);
    }
}
