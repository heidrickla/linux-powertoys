//! Bounded, local captured-image presentation canvas. No live screen capture.
use crate::{common::*, media};
use gtk::{gdk, gdk_pixbuf, glib, prelude::*};
use std::{cell::RefCell, rc::Rc};

const MAX_STROKES: usize = 256;
const MAX_POINTS: usize = 2048;
const MAX_EDGE: f64 = 8192.;
type Point = (f64, f64);
#[derive(Default)]
struct Canvas {
    image: Option<gdk_pixbuf::Pixbuf>,
    scale: f64,
    strokes: Vec<Vec<Point>>,
    origin: Option<Point>,
}
fn zoom_scale(width: i32, height: i32, requested: f64) -> f64 {
    requested
        .clamp(0.125, 4.)
        .min(MAX_EDGE / f64::from(width.max(height).max(1)))
}
fn point(x: f64, y: f64, scale: f64, width: i32, height: i32) -> Option<Point> {
    if !x.is_finite() || !y.is_finite() || scale <= 0. {
        return None;
    }
    let x = x / scale;
    let y = y / scale;
    (x >= 0. && y >= 0. && x < f64::from(width) && y < f64::from(height)).then_some((x, y))
}
fn resize(area: &gtk::DrawingArea, state: &Canvas) {
    let (w, h) = state
        .image
        .as_ref()
        .map(|img| {
            (
                (f64::from(img.width()) * state.scale).ceil() as i32,
                (f64::from(img.height()) * state.scale).ceil() as i32,
            )
        })
        .unwrap_or((1, 1));
    area.set_content_width(w);
    area.set_content_height(h);
    area.queue_draw();
}
pub fn page(note: &Notice) -> BoxUi {
    let (p, _) = crate::common::page(
        "ZoomIt",
        "Present a selected image or desktop screenshot. Magnify, scroll to pan and draw in red. This is a still image, not live desktop zoom.",
    );
    let state = Rc::new(RefCell::new(Canvas {
        scale: 1.,
        ..Default::default()
    }));
    let area = gtk::DrawingArea::new();
    area.set_halign(gtk::Align::Start);
    area.set_valign(gtk::Align::Start);
    area.update_property(&[gtk::accessible::Property::Label("Presentation canvas")]);
    area.set_draw_func(glib::clone!(
        #[strong]
        state,
        move |_, cr, _, _| {
            let state = state.borrow();
            if let Some(img) = &state.image {
                cr.scale(state.scale, state.scale);
                cr.set_source_pixbuf(img, 0., 0.);
                let _ = cr.paint();
                cr.set_source_rgb(1., 0.16, 0.14);
                cr.set_line_width(3. / state.scale);
                cr.set_line_cap(gtk::cairo::LineCap::Round);
                cr.set_line_join(gtk::cairo::LineJoin::Round);
                for stroke in &state.strokes {
                    if let Some(&(x, y)) = stroke.first() {
                        cr.move_to(x, y);
                        for &(x, y) in &stroke[1..] {
                            cr.line_to(x, y);
                        }
                        if stroke.len() == 1 {
                            cr.line_to(x + 0.01, y);
                        }
                        let _ = cr.stroke();
                    }
                }
            }
        }
    ));
    let viewport = gtk::ScrolledWindow::builder()
        .child(&area)
        .hexpand(true)
        .vexpand(true)
        .min_content_height(300)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .build();
    let toolbar = row(6);
    let zoom = choice(&["25%", "50%", "100%", "150%", "200%", "300%", "400%"], 2);
    let actual = label("No image selected", "caption");
    let draw = gtk::ToggleButton::with_label("Draw");
    let undo = button("Undo ink", "");
    let clear = button("Clear ink", "");
    let close = button("End presentation", "");
    for item in [
        zoom.upcast_ref::<gtk::Widget>(),
        draw.upcast_ref(),
        undo.upcast_ref(),
        clear.upcast_ref(),
        close.upcast_ref(),
    ] {
        toolbar.append(item);
    }
    let magnify = Rc::new(glib::clone!(
        #[strong]
        state,
        #[weak]
        area,
        #[weak]
        zoom,
        #[weak]
        actual,
        move || {
            let mut state = state.borrow_mut();
            if let Some(image) = &state.image {
                state.scale = zoom_scale(
                    image.width(),
                    image.height(),
                    [0.25, 0.5, 1., 1.5, 2., 3., 4.][zoom.selected().min(6) as usize],
                );
                actual.set_text(&format!(
                    "{:.0}% magnification (canvas bounded to 8192 pixels per edge)",
                    state.scale * 100.
                ));
            } else {
                actual.set_text("No image selected");
            }
            resize(&area, &state);
        }
    ));
    zoom.connect_selected_notify(glib::clone!(
        #[strong]
        magnify,
        move |_| magnify()
    ));
    let controls = media::controls(
        &p,
        note,
        "Open image",
        "Paste image",
        true,
        glib::clone!(
            #[strong]
            state,
            #[strong]
            magnify,
            move |image| {
                let width = image.width() as i32;
                let height = image.height() as i32;
                let pixels = glib::Bytes::from_owned(image.into_raw());
                let pixbuf = gdk_pixbuf::Pixbuf::from_bytes(
                    &pixels,
                    gdk_pixbuf::Colorspace::Rgb,
                    true,
                    8,
                    width,
                    height,
                    width * 4,
                );
                {
                    let mut state = state.borrow_mut();
                    state.image = Some(pixbuf);
                    state.strokes.clear();
                    state.origin = None;
                }
                magnify();
            }
        ),
    );
    let gesture = gtk::GestureDrag::new();
    gesture.set_button(gdk::BUTTON_PRIMARY);
    gesture.connect_drag_begin(glib::clone!(
        #[strong]
        state,
        #[weak]
        draw,
        #[weak]
        area,
        move |gesture, x, y| {
            let mut state = state.borrow_mut();
            state.origin = None;
            let p = state
                .image
                .as_ref()
                .and_then(|image| point(x, y, state.scale, image.width(), image.height()));
            if !draw.is_active() || state.strokes.len() >= MAX_STROKES || p.is_none() {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            if let Some(p) = p {
                state.origin = Some((x, y));
                state.strokes.push(vec![p]);
                area.queue_draw();
            }
        }
    ));
    gesture.connect_drag_update(glib::clone!(
        #[strong]
        state,
        #[weak]
        area,
        move |_, dx, dy| {
            let mut state = state.borrow_mut();
            let Some((x, y)) = state.origin else {
                return;
            };
            let p = state.image.as_ref().and_then(|image| {
                point(x + dx, y + dy, state.scale, image.width(), image.height())
            });
            if let Some(p) = p
                && let Some(stroke) = state.strokes.last_mut()
                && stroke.len() < MAX_POINTS
            {
                stroke.push(p);
                area.queue_draw();
            }
        }
    ));
    gesture.connect_drag_end(glib::clone!(
        #[strong]
        state,
        move |_, _, _| {
            state.borrow_mut().origin = None;
        }
    ));
    area.add_controller(gesture);
    undo.connect_clicked(glib::clone!(
        #[strong]
        state,
        #[weak]
        area,
        move |_| {
            let mut state = state.borrow_mut();
            state.origin = None;
            state.strokes.pop();
            area.queue_draw();
        }
    ));
    clear.connect_clicked(glib::clone!(
        #[strong]
        state,
        #[weak]
        area,
        move |_| {
            let mut state = state.borrow_mut();
            state.origin = None;
            state.strokes.clear();
            area.queue_draw();
        }
    ));
    close.connect_clicked(glib::clone!(
        #[strong]
        state,
        #[strong]
        magnify,
        move |_| {
            *state.borrow_mut() = Canvas {
                scale: 1.,
                ..Default::default()
            };
            magnify();
        }
    ));
    controls.connect_sensitive_notify(glib::clone!(
        #[weak]
        toolbar,
        move |c| toolbar.set_sensitive(c.is_sensitive())
    ));
    p.append(&controls);
    p.append(&toolbar);
    p.append(&actual);
    p.append(&body("Use scrollbars or trackpad to pan. Toggle Draw to annotate. End presentation clears the image and ink."));
    p.append(&viewport);
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_magnification_and_image_coordinates() {
        assert_eq!(zoom_scale(8192, 1024, 4.), 1.);
        assert_eq!(zoom_scale(2048, 1536, 4.), 4.);
        assert_eq!(zoom_scale(4096, 2048, 4.), 2.);
        assert_eq!(point(20., 24., 2., 100, 100), Some((10., 12.)));
        assert_eq!(point(200., 24., 2., 100, 100), None);
        assert_eq!(point(f64::NAN, 0., 2., 100, 100), None);
        assert_eq!(point(-1., 0., 2., 100, 100), None);
    }
}
