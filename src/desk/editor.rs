//! Work on a copy. A drag moves only zones that share the same stretch of divider.
use super::*;

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
enum Axis {
    X,
    Y,
}
use Axis::{X, Y};
impl Axis {
    fn other(self) -> Self {
        if self == X { Y } else { X }
    }
    fn span(self, z: &Zone) -> (i32, i32) {
        if self == X {
            (z.x, z.x + z.width)
        } else {
            (z.y, z.y + z.height)
        }
    }
    fn assign(self, z: &mut Zone, lo: i32, hi: i32) {
        if self == X {
            z.x = lo;
            z.width = hi - lo
        } else {
            z.y = lo;
            z.height = hi - lo
        }
    }
    fn at(self, p: (f64, f64)) -> f64 {
        if self == X { p.0 } else { p.1 }
    }
}

#[derive(Clone, Debug)]
struct Divider {
    axis: Axis,
    line: i32,
    slots: Vec<usize>,
    low: i32,
    high: i32,
}
impl Divider {
    fn at(zones: &[Zone], n: usize, axis: Axis, line: i32) -> Option<Self> {
        let other = axis.other();
        let (mut lo, mut hi) = other.span(&zones[n]);
        let mut low = 0;
        let mut high = 10000;
        let mut slots = vec![];
        let (mut left, mut right) = (false, false);
        loop {
            let count = slots.len();
            for (k, z) in zones.iter().enumerate() {
                let (a, b) = axis.span(z);
                let (start, end) = other.span(z);
                if (a != line && b != line) || start >= hi || end <= lo || slots.contains(&k) {
                    continue;
                }
                if a == line {
                    high = high.min(b - 1000);
                    right = true;
                } else {
                    low = low.max(a + 1000);
                    left = true;
                }
                slots.push(k);
                lo = lo.min(start);
                hi = hi.max(end);
            }
            if count == slots.len() {
                break;
            }
        }
        (left && right && low < high).then_some(Self {
            axis,
            line,
            slots,
            low,
            high,
        })
    }
    fn shift(&self, zones: &mut [Zone], delta: i32) {
        let line = self.line.saturating_add(delta).clamp(self.low, self.high);
        for &k in &self.slots {
            let (a, b) = self.axis.span(&zones[k]);
            if a == self.line {
                self.axis.assign(&mut zones[k], line, b)
            } else {
                self.axis.assign(&mut zones[k], a, line)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Shape {
    zones: Vec<Zone>,
    // Original slot index, so merging a middle slot never shifts a window into an unrelated zone.
    origins: Vec<Option<usize>>,
    selected: usize,
}
impl Shape {
    fn new(zones: Vec<Zone>) -> Self {
        Self {
            origins: (0..zones.len()).map(Some).collect(),
            zones,
            selected: 0,
        }
    }
    fn split(&mut self, axis: Axis) -> bool {
        let (lo, hi) = axis.span(&self.zones[self.selected]);
        if hi - lo < 2000 || self.zones.len() >= 9 {
            return false;
        }
        let mut other = self.zones[self.selected].clone();
        let mid = (lo + hi) / 2;
        axis.assign(&mut self.zones[self.selected], lo, mid);
        axis.assign(&mut other, mid, hi);
        self.selected = self.zones.len();
        self.zones.push(other);
        self.origins.push(None);
        true
    }
    // Two zones form a rectangle only when their shared edge spans both of them.
    fn merge(&mut self, target: usize) -> bool {
        let i = self.selected;
        if target >= self.zones.len() || target == i {
            return false;
        }
        for axis in [X, Y] {
            let (a, b) = axis.span(&self.zones[i]);
            let (c, d) = axis.span(&self.zones[target]);
            let other = axis.other();
            if (a == d || b == c) && other.span(&self.zones[i]) == other.span(&self.zones[target]) {
                axis.assign(&mut self.zones[i], a.min(c), b.max(d));
                self.zones.remove(target);
                self.origins.remove(target);
                self.selected -= usize::from(target < i);
                return true;
            }
        }
        false
    }
    fn slots(&self, old: &[Option<u64>]) -> Vec<Option<u64>> {
        self.origins
            .iter()
            .map(|&id| id.and_then(|idx| old.get(idx).copied().flatten()))
            .collect()
    }
    fn index(&self, point: (f64, f64), size: (f64, f64)) -> Option<usize> {
        self.zones.iter().position(|z| {
            [X, Y].into_iter().all(|axis| {
                let position = (axis.at(point) - 9.) * 10000. / (axis.at(size) - 18.).max(1.);
                let (a, b) = axis.span(z);
                (a as f64..b as f64).contains(&position)
            })
        })
    }
    fn divider_at(&self, point: (f64, f64), size: (f64, f64)) -> Option<Divider> {
        let coordinate = |a: Axis| (a.at(point) - 9.) * 10000. / (a.at(size) - 18.).max(1.);
        let mut best = None;
        let mut distance = 9.;
        for (i, z) in self.zones.iter().enumerate() {
            let inside = |axis: Axis| {
                let (a, b) = axis.span(z);
                (a as f64..b as f64).contains(&coordinate(axis))
            };
            for axis in [X, Y] {
                if !inside(axis.other()) {
                    continue;
                }
                let (_, line) = axis.span(z);
                let d = (coordinate(axis) - line as f64).abs() * (axis.at(size) - 18.) / 10000.;
                if d < distance
                    && let Some(edge) = Divider::at(&self.zones, i, axis, line)
                {
                    distance = d;
                    best = Some(edge);
                }
            }
        }
        best
    }
}

struct Editor {
    shape: Shape,
    history: Vec<Shape>,
    drag: Option<(Divider, Shape)>,
}
impl Editor {
    fn remember(&mut self, prev: Shape) {
        if prev != self.shape {
            if self.history.len() == 50 {
                self.history.remove(0);
            }
            self.history.push(prev);
        }
    }
    fn finish_drag(&mut self) {
        if let Some((_, before)) = self.drag.take() {
            self.remember(before);
        }
    }
    fn merge(&mut self, target: usize) -> bool {
        self.finish_drag();
        let before = self.shape.clone();
        let merged = self.shape.merge(target);
        self.remember(before);
        merged
    }
    fn split(&mut self, axis: Axis) {
        self.finish_drag();
        let prev = self.shape.clone();
        self.shape.split(axis);
        self.remember(prev);
    }
}

fn size(area: &gtk::DrawingArea) -> (f64, f64) {
    (area.width().into(), area.height().into())
}

pub(super) fn open(desk: &Rc<Desk>) {
    let m = desk.model.borrow();
    let Some(plan) = m.plan.as_ref() else { return };
    let screen = plan.surfaces()[m.active].clone();
    let gap = plan.gap;
    let (display, connection, monitor) = if let Some(span) = &plan.span {
        let Some(area) = Monitor::combined(&m.status.monitors) else {
            return;
        };
        (
            "Combined desktop".to_string(),
            format!("{} + {}", screen.connector, span.right),
            area,
        )
    } else {
        (
            format!("Display {}", m.active + 1),
            screen.connector.clone(),
            m.status.monitors[m.active].clone(),
        )
    };
    drop(m);
    let editor = Rc::new(RefCell::new(Editor {
        shape: Shape::new(screen.zones.clone()),
        history: vec![],
        drag: None,
    }));
    let owner = desk.root.root().and_downcast::<gtk::Window>();
    let pop = gtk::Window::builder()
        .title("Edit zones")
        .modal(true)
        .destroy_with_parent(true)
        .default_width(790)
        .default_height(564)
        .build();
    pop.set_transient_for(owner.as_ref());
    pop.add_css_class("pt");
    let page = col(14);
    page.add_css_class("page");
    let header = row(9);
    header.append(&label(&display, "title"));
    header.append(&line(&connection, "detail"));
    let undo = action("Undo", "edit-undo", "");
    let reset = button("Start over", "");
    header.append(&undo);
    header.append(&reset);
    page.append(&header);
    let intro = body("Select a zone by number or click. Split it, then drag a divider to resize.");
    intro.set_max_width_chars(95);
    page.append(&intro);
    let area = gtk::DrawingArea::builder()
        .height_request(220)
        .vexpand(true)
        .hexpand(true)
        .build();
    area.add_css_class("canvas");
    page.append(&area);
    let actions = row(9);
    let status = line("", "caption");
    actions.append(&status);
    let columns = button("Split into columns", "");
    let rows = button("Split into rows", "");
    let merge = gtk::ToggleButton::with_label("Merge");
    merge.set_tooltip_text(Some("Keep this zone's window and absorb an adjacent zone"));
    merge.set_valign(gtk::Align::Center);
    merge.set_cursor_from_name(Some("pointer"));
    actions.append(&merge);
    actions.append(&columns);
    actions.append(&rows);
    page.append(&actions);
    page.append(&divider());
    let bottom = row(10);
    let hint = line("", "detail");
    bottom.append(&hint);
    let cancel = button("Cancel", "");
    let use_zones = button("Use zones", "primary");
    bottom.append(&cancel);
    bottom.append(&use_zones);
    page.append(&bottom);
    pop.set_child(Some(&page));
    let update = Rc::new(glib::clone!(
        #[weak]
        merge,
        #[strong]
        editor,
        #[weak]
        area,
        #[weak]
        status,
        #[weak]
        columns,
        #[weak]
        rows,
        #[weak]
        undo,
        #[weak]
        hint,
        #[weak]
        use_zones,
        move || {
            let e = editor.borrow();
            let zones = &e.shape.zones;
            let z = &zones[e.shape.selected];
            let (_, _, width, height) = z.pixel_bounds(&monitor, gap);
            status.set_text(&format!(
                "Zone {} of {}   ·   {width} × {height} px",
                e.shape.selected + 1,
                zones.len()
            ));
            let merging = merge.is_active();
            merge.set_sensitive(zones.len() > 1);
            toggle_style(&merge, "primary", merging);
            columns.set_sensitive(!merging && zones.len() < 9 && z.width >= 2000);
            rows.set_sensitive(!merging && zones.len() < 9 && z.height >= 2000);
            undo.set_sensitive(!e.history.is_empty());
            let small = zones.iter().position(|z| {
                let (_, _, w, h) = z.pixel_bounds(&monitor, gap);
                w < 100 || h < 80
            });
            use_zones.set_sensitive(!merging && small.is_none());
            toggle_style(&hint, "warn", small.is_some());
            hint.set_text(&match small {
                _ if merging => "Select an adjacent zone. Keep the first window.".into(),
                Some(i) => format!("Enlarge zone {} to at least 100 × 80 px.", i + 1),
                None => "Choose Save layout afterward to update the zone picker.".into(),
            });
            area.queue_draw();
        }
    ));
    merge.connect_toggled(glib::clone!(
        #[strong]
        update,
        move |_| update()
    ));
    let try_merge = Rc::new(glib::clone!(
        #[strong]
        editor,
        #[weak]
        merge,
        #[strong]
        update,
        #[weak]
        hint,
        move |target: usize| {
            if editor.borrow_mut().merge(target) {
                merge.set_active(false);
                update();
            } else {
                toggle_style(&hint, "warn", true);
                hint.set_text("Choose a neighbor with a full shared edge.");
            }
        }
    ));
    area.set_draw_func(glib::clone!(
        #[strong]
        editor,
        move |_, c, w, h| {
            let e = editor.borrow();
            let zones = &e.shape.zones;
            draw_map(c, w, h, zones, &[], gap, true);
            let z = &zones[e.shape.selected];
            let x = |u: i32| u as f64 * (w as f64 - 18.) / 10000.;
            let y = |u: i32| u as f64 * (h as f64 - 18.) / 10000.;
            let margin = (gap as f64 * 0.18 + 1.).min(6.);
            rounded(
                c,
                9. + x(z.x) + margin,
                9. + y(z.y) + margin,
                x(z.width) - 2. * margin,
                y(z.height) - 2. * margin,
                7.,
            );
            c.set_source_rgb(0.89, 0.99, 1.);
            c.set_line_width(3.);
            let _ = c.stroke();
        }
    ));
    let motion = gtk::EventControllerMotion::new();
    motion.connect_motion(glib::clone!(
        #[weak]
        area,
        #[strong]
        editor,
        move |_, x, y| {
            let edge = editor.borrow().shape.divider_at((x, y), size(&area));
            area.set_cursor_from_name(Some(match edge.map(|d| d.axis) {
                Some(X) => "col-resize",
                Some(Y) => "row-resize",
                None => "pointer",
            }));
        }
    ));
    area.add_controller(motion);
    let drag = gtk::GestureDrag::new();
    drag.connect_drag_begin(glib::clone!(
        #[weak]
        merge,
        #[strong]
        try_merge,
        #[weak]
        area,
        #[strong]
        editor,
        #[strong]
        update,
        move |_, x, y| {
            let mut e = editor.borrow_mut();
            if merge.is_active() {
                let target = e.shape.index((x, y), size(&area));
                drop(e);
                if let Some(t) = target {
                    try_merge(t);
                }
                return;
            }
            if let Some(n) = e.shape.index((x, y), size(&area)) {
                e.shape.selected = n;
            }
            let edge = e.shape.divider_at((x, y), size(&area));
            e.drag = edge.map(|edge| (edge, e.shape.clone()));
            drop(e);
            update();
        }
    ));
    drag.connect_drag_update(glib::clone!(
        #[weak]
        area,
        #[strong]
        editor,
        #[strong]
        update,
        move |_, dx, dy| {
            let mut e = editor.borrow_mut();
            if let Some((edge, before)) = &e.drag {
                let pixels = edge.axis.at(size(&area)) - 18.;
                let delta = (10000. * edge.axis.at((dx, dy)) / pixels).round() as i32;
                let mut zones = before.zones.clone();
                edge.shift(&mut zones, delta);
                e.shape.zones = zones;
                drop(e);
                update();
            }
        }
    ));
    drag.connect_drag_end(glib::clone!(
        #[strong]
        editor,
        #[strong]
        update,
        move |_, _, _| {
            editor.borrow_mut().finish_drag();
            update();
        }
    ));
    area.add_controller(drag);
    for (axis, btn) in [(X, columns), (Y, rows)] {
        btn.connect_clicked(glib::clone!(
            #[strong]
            editor,
            #[strong]
            update,
            move |_| {
                editor.borrow_mut().split(axis);
                update();
            }
        ));
    }
    undo.connect_clicked(glib::clone!(
        #[weak]
        merge,
        #[strong]
        editor,
        #[strong]
        update,
        move |_| {
            let mut e = editor.borrow_mut();
            e.finish_drag();
            if let Some(before) = e.history.pop() {
                e.shape = before;
            }
            drop(e);
            merge.set_active(false);
            update();
        }
    ));
    reset.connect_clicked(glib::clone!(
        #[weak]
        merge,
        #[strong]
        editor,
        #[strong]
        update,
        move |_| {
            let mut e = editor.borrow_mut();
            e.finish_drag();
            let previous = std::mem::replace(&mut e.shape, Shape::new(preset(0, 50)));
            e.remember(previous);
            drop(e);
            merge.set_active(false);
            update();
        }
    ));
    cancel.connect_clicked(glib::clone!(
        #[weak]
        pop,
        move |_| pop.close()
    ));
    use_zones.connect_clicked(glib::clone!(
        #[weak]
        pop,
        #[weak]
        desk,
        #[strong]
        editor,
        move |_| {
            let mut m = desk.model.borrow_mut();
            let mut edited = screen.clone();
            edited.zones = editor.borrow().shape.zones.clone();
            if edited.zones != screen.zones {
                edited.preset = CUSTOM;
            }
            let Some(plan) = m.plan.as_mut() else { return };
            let Some(i) = plan.surfaces().iter().position(|s| s == &screen) else {
                desk.notice
                    .show("Display changed. Select the display and edit again.");
                pop.close();
                return;
            };

            if edited != screen {
                let old = std::mem::replace(&mut plan.surfaces_mut()[i], edited);
                if !plan.validate() {
                    plan.surfaces_mut()[i] = old;
                    desk.notice
                        .show("This edit created overlapping zones. Try another layout.");
                    pop.close();
                    return;
                }
                m.modified = true;
            }
            m.selected[i] = editor.borrow().shape.slots(&m.selected[i]);
            drop(m);
            pop.close();
            desk.render();
        }
    ));
    shortcuts(
        &pop,
        glib::clone!(
            #[weak]
            pop,
            #[strong]
            editor,
            #[strong]
            update,
            #[weak]
            undo,
            #[weak]
            use_zones,
            #[weak]
            merge,
            #[strong]
            try_merge,
            #[upgrade_or]
            false,
            move |key, modifiers| {
                use gtk::gdk::{Key, ModifierType};
                match key {
                    Key::Escape if merge.is_active() => merge.set_active(false),
                    Key::Escape => pop.close(),
                    Key::z if modifiers.contains(ModifierType::CONTROL_MASK) => {
                        if undo.is_sensitive() {
                            undo.emit_clicked()
                        }
                    }
                    Key::Return if modifiers.contains(ModifierType::CONTROL_MASK) => {
                        if use_zones.is_sensitive() {
                            use_zones.emit_clicked()
                        }
                    }
                    _ => {
                        let Some(index) = key
                            .to_unicode()
                            .and_then(|k| k.to_digit(10))
                            .and_then(|k| k.checked_sub(1))
                        else {
                            return false;
                        };
                        let mut e = editor.borrow_mut();
                        if index as usize >= e.shape.zones.len() || e.drag.is_some() {
                            return false;
                        }
                        if merge.is_active() {
                            drop(e);
                            try_merge(index as usize);
                            return true;
                        }
                        e.shape.selected = index as usize;
                        drop(e);
                        update();
                    }
                }
                true
            }
        ),
    );
    update();
    pop.present();
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    fn initial() -> Editor {
        Editor {
            shape: Shape::new(preset(2, 62)),
            history: vec![],
            drag: None,
        }
    }
    #[test]
    fn merge_keeps_the_selected_window_and_all_other_assignments() {
        let mut e = initial();
        let ids = [Some(21), Some(22), Some(23)];
        assert!(!e.shape.merge(1));
        e.shape.selected = 2;
        assert!(e.shape.merge(1));
        assert_eq!(e.shape.selected, 1);
        assert_eq!(e.shape.zones, preset(1, 62));
        assert_eq!(e.shape.slots(&ids), vec![Some(21), Some(23)]);
        e.split(Y);
        assert_eq!(e.shape.slots(&ids), vec![Some(21), Some(23), None]);
        assert_eq!(e.shape.zones, preset(2, 62));
        assert!(e.shape.merge(1));
        assert_eq!(e.shape.slots(&ids), vec![Some(21), None]);
    }
    #[test]
    fn splits_keep_slot_numbers_and_undo_restores_assignments() {
        let mut e = initial();
        let old = e.shape.clone();
        e.split(Y);
        assert_eq!(e.shape.zones.len(), 4);
        assert_eq!(e.shape.zones[1..3], old.zones[1..]);
        assert_eq!(e.shape.zones[3], Zone::new(0, 5000, 6200, 5000));
        assert_eq!(e.history.pop(), Some(old));
    }
    #[test]
    fn junction_moves_both_neighbors_but_separate_rows_move_independently() {
        let mut e = initial();
        let edge = e.shape.divider_at((629., 120.), (1018., 518.)).unwrap();
        edge.shift(&mut e.shape.zones, -1000);
        assert_eq!(e.shape.zones, preset(2, 52));
        e.shape.selected = 0;
        e.split(Y);
        let edge = Divider::at(&e.shape.zones, 0, X, 5200).unwrap();
        edge.shift(&mut e.shape.zones, i32::MAX);
        assert_eq!(e.shape.zones[0].width, 9000);
        assert_eq!(e.shape.zones[1].width, 1000);
        assert_eq!(e.shape.zones[2].width, 4800);
        assert_eq!(e.shape.zones[3].width, 5200);
    }
    proptest! {
        #![proptest_config(ProptestConfig{cases:256,rng_seed:proptest::test_runner::RngSeed::Fixed(132),..ProptestConfig::default()})]
        #[test]
        fn edits_keep_all_pixels_covered_exactly_once(actions in prop::collection::vec((0..9usize,0..5u8,-10000i32..10000),1..60)){
            let mut e=initial();
            for (index,op,delta) in actions{
                let n=index%e.shape.zones.len();
                e.shape.selected=n;
                let axis=if op%2==0 {X}else{Y};
                if op<2 {e.split(axis);}
                else if op==4{e.merge(delta.unsigned_abs() as usize % e.shape.zones.len());}
                else if let Some(edge)=Divider::at(&e.shape.zones,n,axis,axis.span(&e.shape.zones[n]).1){
                    edge.shift(&mut e.shape.zones,delta);
                }
                let screen=Screen{connector:"A".into(),zones:e.shape.zones.clone(),preset:CUSTOM,split:50};
                prop_assert!(Plan{screens:vec![screen],gap:0,span:None}.validate(),"valid zones after action {}",op);
                prop_assert_eq!(e.shape.zones.iter().map(|z|z.width*z.height).sum::<i32>(),10000*10000);
            }
        }
    }
}
