use crate::{bridge, common::*, layout::*};
mod editor;
use gtk::{gio, glib, prelude::*};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Default)]
struct Model {
    status: Status,
    online: bool,
    error: String,
    // Window indices refer only to the connected screens. Keep unplugged
    // connectors out of every move, but include their geometry in the next save.
    plan: Option<Plan>,
    unplugged: Vec<Screen>,
    suspended: Option<Span>,
    plan_error: bool,
    selected: Targets,
    active: usize,
    profiles: Vec<Profile>,
    profile_error: bool,
    modified: bool,
    busy: bool,
}
impl Model {
    fn all_connectors(&self) -> Option<Plan> {
        let mut full = self.plan.clone()?;
        full.screens.extend_from_slice(&self.unplugged);
        if full.span.is_none() {
            full.span.clone_from(&self.suspended);
        }
        Some(full)
    }
    fn ready(&self) -> bool {
        self.online
            && (self.status.supports_span || self.plan.as_ref().is_none_or(|p| p.span.is_none()))
    }
    fn write_layout(&self, path: &std::path::Path) -> Result<(), String> {
        if self.plan_error {
            return Err("Check the existing desk.json before replacing it.".into());
        }
        let full = self
            .all_connectors()
            .filter(Plan::validate)
            .ok_or("Expected a valid layout for up to 32 displays.")?;
        save_json(path, &full)
    }
    fn update(&mut self, response: Result<Status, String>, fallback: Vec<Monitor>) {
        let status = match response {
            Ok(s) if !s.monitors.is_empty() => {
                self.online = true;
                self.error.clear();
                s
            }
            other => {
                self.online = false;
                self.error = other
                    .err()
                    .unwrap_or_else(|| "No monitors available".into());
                Status {
                    monitors: fallback,
                    ..Default::default()
                }
            }
        };
        let monitors = &status.monitors;
        let previous = &self.plan;
        let plan = match self.all_connectors() {
            Some(mut full) => {
                let active = full.adapted(monitors);
                self.suspended = full.span.filter(|_| active.span.is_none());
                full.screens
                    .retain(|s| !monitors.iter().any(|m| m.connector == s.connector));
                self.unplugged = full.screens;
                active
            }
            None => Plan::for_desktop(monitors),
        };
        let mut targets = slots(&plan);
        for (i, screen) in plan.surfaces().iter().enumerate() {
            let Some(k) = previous.as_ref().and_then(|p| plan.source_index(p, screen)) else {
                continue;
            };
            for (j, slot) in targets[i].iter_mut().enumerate() {
                if let Some(&Some(id)) = self.selected.get(k).and_then(|v| v.get(j))
                    && status.windows.iter().any(|w| w.id == id)
                {
                    *slot = Some(id);
                }
            }
        }
        self.selected = targets;
        self.active = previous
            .as_ref()
            .and_then(|p| p.surfaces().get(self.active))
            .and_then(|s| {
                plan.surfaces()
                    .iter()
                    .position(|m| m.connector == s.connector)
            })
            .unwrap_or(0);
        self.plan = Some(plan);
        self.status = status;
    }
    fn toggle_span(&mut self) {
        let Some(plan) = &mut self.plan else { return };
        if plan.span.is_some() {
            plan.span = None;
        } else if !plan.join(&self.status.monitors) && self.suspended.is_none() {
            return;
        }
        self.suspended = None;
        self.active = 0;
        self.selected = slots(plan);
        self.modified = true;
    }

    fn recall(&mut self, i: usize) -> Option<usize> {
        let p = self.profiles.get(i)?;
        let plan = p.plan.adapted(&self.status.monitors);
        if p.plan.span.is_some() && plan.span.is_none() {
            return None;
        }
        self.selected = p.recall(&plan, &self.status.windows);
        let missing = p
            .apps
            .iter()
            .flatten()
            .flatten()
            .count()
            .saturating_sub(self.selected.iter().flatten().flatten().count());
        self.suspended = None;
        self.active = 0;
        self.plan = Some(plan);
        self.modified = true;
        Some(missing)
    }

    fn select(&mut self, i: usize, j: usize, id: Option<u64>) {
        if let Some(id) = id {
            for slot in self.selected.iter_mut().flatten() {
                if *slot == Some(id) {
                    *slot = None
                }
            }
        }
        self.selected[i][j] = id;
    }
    fn change(&mut self, index: usize, split: i32) {
        let i = self.active;
        if let Some(s) = self.plan.as_mut().and_then(|p| p.surfaces_mut().get_mut(i)) {
            s.set(index, split);
            self.selected[i].resize(s.zones.len(), None);
            self.modified = true;
        }
    }
    fn moves(&self) -> Vec<Placement> {
        let Some(p) = &self.plan else { return vec![] };
        self.selected
            .iter()
            .enumerate()
            .flat_map(|(i, slots)| {
                slots
                    .iter()
                    .enumerate()
                    .filter_map(move |(j, v)| p.placement(i, j, (*v)?))
            })
            .collect()
    }
}

fn slots(plan: &Plan) -> Targets {
    plan.surfaces()
        .iter()
        .map(|s| vec![None; s.zones.len()])
        .collect()
}

pub struct Desk {
    model: RefCell<Model>,
    root: BoxUi,
    top: BoxUi,
    body: BoxUi,
    notice: Notice,
    loaded: Cell<bool>,
    refresh_timer: Cell<Option<glib::SourceId>>,
    refresh_pending: Cell<bool>,
}
impl Desk {
    pub fn new(notice: &Notice) -> Rc<Self> {
        let (root, top) = page(
            "Desk layouts",
            "Choose a display, shape its zones and send windows where you want them.",
        );
        let body = col(18);
        root.append(&body);
        let profiles = read_json::<Vec<Profile>>(&config("profiles.json")).and_then(|v| {
            let list = v.unwrap_or_default();
            if list.len() > 32
                || list
                    .iter()
                    .any(|p| !p.plan.validate() || p.name.len() > 180 || p.name.is_empty())
            {
                Err("Invalid saved profiles".to_string())
            } else {
                Ok(list)
            }
        });
        let plan = Plan::read(&config("desk.json"));
        let model = Model {
            plan_error: plan.is_err(),
            plan: plan.unwrap_or_default(),
            profile_error: profiles.is_err(),
            profiles: profiles.unwrap_or_default(),
            ..Model::default()
        };
        let d = Rc::new(Self {
            model: RefCell::new(model),
            root,
            top,
            body,
            notice: notice.clone(),
            loaded: Cell::new(false),
            refresh_timer: Cell::default(),
            refresh_pending: Cell::default(),
        });
        let refresh = icon_button("view-refresh", "Refresh displays and windows");
        refresh.connect_clicked(glib::clone!(
            #[weak]
            d,
            move |_| d.refresh()
        ));
        d.top.append(&refresh);
        let save = action("Save layout", "document-save", "primary");
        save.connect_clicked(glib::clone!(
            #[weak]
            d,
            move |_| d.save()
        ));
        d.top.append(&save);
        d
    }
    pub fn page(&self) -> gtk::ScrolledWindow {
        scroll(&self.root)
    }
    pub fn activate(self: &Rc<Self>) {
        if !self.loaded.replace(true) {
            self.model
                .borrow_mut()
                .update(Err("Checking window controls".into()), bridge::displays());
            self.render();
        }
        self.refresh();
    }
    pub fn watch_displays(self: &Rc<Self>, bus: &gio::DBusConnection) -> gio::SignalSubscription {
        const CONFIG: &str = "org.gnome.Mutter.DisplayConfig";
        bus.subscribe_to_signal(
            Some(CONFIG),
            Some(CONFIG),
            Some("MonitorsChanged"),
            Some("/org/gnome/Mutter/DisplayConfig"),
            None,
            gio::DBusSignalFlags::NONE,
            glib::clone!(
                #[weak(rename_to=desk)]
                self,
                move |_| desk.displays_changed()
            ),
        )
    }
    fn displays_changed(self: &Rc<Self>) {
        if !self.loaded.get() {
            return;
        }
        // Mutter can report a series of changes before GTK sees the final outputs.
        if let Some(previous) = self.refresh_timer.take() {
            previous.remove();
        }
        let desk = Rc::downgrade(self);
        self.refresh_timer.set(Some(glib::timeout_add_local_once(
            std::time::Duration::from_millis(180),
            move || {
                if let Some(desk) = desk.upgrade() {
                    desk.refresh_timer.take();
                    desk.refresh();
                }
            },
        )));
    }
    fn update(self: &Rc<Self>, result: Result<Status, String>) {
        self.model.borrow_mut().busy = false;
        if self.refresh_pending.replace(false) {
            self.refresh();
            return;
        }
        self.model.borrow_mut().update(result, bridge::displays());
        self.render();
    }
    fn refresh(self: &Rc<Self>) {
        if self.model.borrow().busy {
            self.refresh_pending.set(true);
            return;
        }
        self.model.borrow_mut().busy = true;
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to=desk)]
            self,
            async move {
                desk.update(bridge::status().await);
            }
        ));
    }
    fn apply(self: &Rc<Self>, request: serde_json::Value, expected: Vec<Placement>) {
        if self.model.borrow().busy {
            self.notice
                .show("Wait for GNOME to finish the previous change.");
            return;
        }
        self.model.borrow_mut().busy = true;
        self.body.set_sensitive(false);
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to=desk)]
            self,
            async move {
                let response = bridge::action(request).await;
                glib::timeout_future(std::time::Duration::from_millis(360)).await;
                let mut state = bridge::status().await;
                if !expected.is_empty()
                    && state
                        .as_ref()
                        .is_ok_and(|s| expected.iter().any(|p| !p.matches(s)))
                {
                    glib::timeout_future(std::time::Duration::from_millis(320)).await;
                    state = bridge::status().await;
                }
                let hint = match (response, &state) {
                    (Err(e), _) => e,
                    (Ok(_), Err(_)) => "Refresh to verify the window position.".into(),
                    (Ok(_), Ok(s)) if !expected.is_empty() => {
                        let n = expected.iter().filter(|p| p.matches(s)).count();
                        if n == expected.len() {
                            format!("Placed {n} of {n} windows")
                        } else {
                            format!(
                                "Placed {n} of {} exactly. Check the other windows for size limits.",
                                expected.len()
                            )
                        }
                    }
                    (Ok(msg), _) => msg,
                };
                desk.body.set_sensitive(true);
                desk.update(state);
                desk.notice.show(hint);
            }
        ));
    }
    pub fn undo(self: &Rc<Self>) {
        self.apply(json!({"op":"undo"}), vec![]);
    }
    fn save(self: &Rc<Self>) {
        let mut m = self.model.borrow_mut();
        match m.write_layout(&config("desk.json")) {
            Ok(()) => {
                m.modified = false;
                self.notice.show(if m.ready() {
                    "Overlay updated. Press Super + Alt + Z in another app."
                } else {
                    "Layout saved for your next GNOME session."
                });
            }
            Err(e) => self.notice.show(format!("Could not save layout. {e}")),
        }
        drop(m);
        self.render();
    }
    fn profiles(self: &Rc<Self>, m: &Model) {
        let group = col(10);
        let heading = row(8);
        heading.append(&label("Saved desks", "heading"));
        heading.append(&spacer());
        let capture = action("Save as preset", "list-add", "quiet");
        capture.set_sensitive(!m.profile_error && m.profiles.len() < 32);
        heading.append(&capture);
        group.append(&heading);
        if m.profile_error {
            group.append(&body(
                "Could not load profiles.json. Your existing presets are untouched.",
            ));
        } else if m.profiles.is_empty() {
            group.append(&body("Keep a desk for coding, a call or a review. Each preset remembers zones and app identities. You choose when to move windows."));
        }
        for (i, profile) in m.profiles.iter().enumerate() {
            let bar = row(10);
            let choose = button("", "result");
            let text = row(12);
            text.append(&icon("video-joined-displays", 18));
            text.append(&line(&profile.name, "caption"));
            text.append(&label(&format!("{} zones", profile.plan.count()), "detail"));
            choose.set_hexpand(true);
            choose.set_child(Some(&text));
            choose.connect_clicked(glib::clone!(#[weak(rename_to=desk)] self,move |_|{
                let mut model=desk.model.borrow_mut();
                let Some(missing) = model.recall(i) else {
                    desk.notice.show("Connect the saved pair side by side, then refresh.");
                    return;
                };
                drop(model);
                desk.render();
                if let Some(scroll)=desk.root.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>(){
                    scroll.vadjustment().set_value(0.);
                }
                desk.notice.show(if missing==0{"Preset loaded. Review it before applying.".to_string()}
                    else{format!("Preset loaded. Choose {missing} missing or ambiguous window assignments.")});
            }));
            bar.append(&choose);
            let delete = icon_button("user-trash", "Remove saved desk");
            delete.connect_clicked(glib::clone!(
                #[weak(rename_to=desk)]
                self,
                move |_| desk.remove_profile(i)
            ));
            bar.append(&delete);
            group.append(&bar);
        }
        capture.connect_clicked(glib::clone!(
            #[weak(rename_to=desk)]
            self,
            move |_| desk.name_profile()
        ));
        self.body.append(&group);
    }
    fn remove_profile(self: &Rc<Self>, index: usize) {
        let profile = self.model.borrow().profiles[index].clone();
        let alert = gtk::AlertDialog::builder()
            .message(format!("Remove “{}”?", profile.name))
            .detail("This removes the saved preset. Open windows keep their positions.")
            .buttons(["Cancel", "Remove"])
            .cancel_button(0)
            .default_button(0)
            .build();
        let owner = self.root.root().and_downcast::<gtk::Window>();
        alert.choose(
            owner.as_ref(),
            gio::Cancellable::NONE,
            glib::clone!(
                #[weak(rename_to=desk)]
                self,
                move |answer| {
                    if answer != Ok(1) {
                        return;
                    }
                    let mut m = desk.model.borrow_mut();
                    if m.profiles.get(index) != Some(&profile) {
                        return;
                    }
                    let mut updated = m.profiles.clone();
                    updated.remove(index);
                    if let Err(e) = save_json(&config("profiles.json"), &updated) {
                        desk.notice.show(e);
                        return;
                    }
                    m.profiles = updated;
                    drop(m);
                    desk.render();
                }
            ),
        );
    }
    fn name_profile(self: &Rc<Self>) {
        let owner = self.root.root().and_downcast::<gtk::Window>();
        let pop = gtk::Window::builder()
            .title("Save desk")
            .modal(true)
            .default_width(410)
            .resizable(false)
            .build();
        pop.set_transient_for(owner.as_ref());
        pop.add_css_class("pt");
        let content = col(15);
        content.add_css_class("page");
        content.append(&label("Name this desk", "heading"));
        let name = entry("Example: Project review");
        name.set_max_length(44);
        name.set_activates_default(true);
        content.append(&name);
        content.append(&body(
            "Stores the layout and assigned app IDs locally. Window titles stay private.",
        ));
        let actions = row(8);
        actions.append(&spacer());
        let cancel = button("Cancel", "");
        let save = button("Save preset", "primary");
        actions.append(&cancel);
        actions.append(&save);
        content.append(&actions);
        pop.set_child(Some(&content));
        pop.set_default_widget(Some(&save));
        cancel.connect_clicked(glib::clone!(
            #[weak]
            pop,
            move |_| pop.close()
        ));
        save.set_sensitive(false);
        name.connect_changed(glib::clone!(
            #[weak]
            save,
            #[weak(rename_to=desk)]
            self,
            move |f| {
                let key = f.text().trim().to_lowercase();
                save.set_sensitive(
                    !key.is_empty()
                        && !desk
                            .model
                            .borrow()
                            .profiles
                            .iter()
                            .any(|p| p.name.to_lowercase() == key),
                );
            }
        ));
        save.connect_clicked(glib::clone!(
            #[weak]
            pop,
            #[weak]
            name,
            #[weak(rename_to=desk)]
            self,
            move |_| {
                let mut m = desk.model.borrow_mut();
                let text = name.text().trim().to_string();
                if m.profiles.len() >= 32 || text.is_empty() {
                    return;
                }
                let Some(plan) = m.plan.as_ref() else { return };
                let profile = Profile::capture(text, plan, &m.selected, &m.status.windows);
                let mut updated = m.profiles.clone();
                updated.push(profile);
                if let Err(e) = save_json(&config("profiles.json"), &updated) {
                    desk.notice.show(e);
                    return;
                }
                m.profiles = updated;
                drop(m);
                pop.close();
                desk.render();
                desk.notice.show("Desk preset saved");
            }
        ));
        pop.present();
        name.grab_focus();
    }

    fn render(self: &Rc<Self>) {
        clear(&self.body);
        let m = self.model.borrow();
        let Some(plan) = m.plan.as_ref().filter(|p| p.validate()) else {
            self.body
                .append(&body("Waiting for GNOME to report your displays."));
            return;
        };
        if m.plan_error {
            self.body.append(&body("Your saved desk could not be read. Check desk.json before saving. You can still use the layout editor."));
        }
        let panel = col(14);
        panel.add_css_class("desk");
        let meta = row(8);
        meta.append(&label(
            &format!(
                "{} {}",
                plan.screens.len(),
                if plan.screens.len() == 1 {
                    "display"
                } else {
                    "displays"
                }
            ),
            "heading",
        ));
        meta.append(&label(&format!("{} zones", plan.count()), "pill"));
        let joined = plan.span.is_some();
        let suspended = m.suspended.is_some();
        let can_join = Monitor::combined(&m.status.monitors).is_some();
        if joined || suspended || can_join {
            let (title, hint) = if joined {
                (
                    "Separate displays",
                    "Return to the individual layouts for these displays",
                )
            } else if can_join {
                (
                    "Three across both",
                    "Split the combined width into three equal columns",
                )
            } else {
                (
                    "Forget saved pair",
                    "Keep the individual layouts when both inputs reconnect",
                )
            };
            let mode = action(title, "video-joined-displays", "scope");
            mode.set_tooltip_text(Some(hint));
            mode.connect_clicked(glib::clone!(
                #[weak(rename_to=desk)]
                self,
                move |_| {
                    desk.model.borrow_mut().toggle_span();
                    desk.render();
                }
            ));
            meta.append(&mode);
        }
        meta.append(&spacer());
        let saved = label(
            if m.modified {
                "Unsaved changes"
            } else {
                "Zone picker"
            },
            "detail",
        );
        meta.append(&saved);
        for k in ["Super", "Alt", "Z"] {
            meta.append(&key(k));
        }
        panel.append(&meta);
        if suspended {
            panel.append(&body(if can_join {
                "The saved layout uses different inputs. Choose Three across both to use this pair."
            } else {
                "Using separate layouts until the saved pair is side by side again."
            }));
        }
        let grid = gtk::Grid::builder()
            .column_spacing(16)
            .row_spacing(14)
            .column_homogeneous(true)
            .build();
        let mut drawings = vec![];
        for (i, s) in plan.surfaces().iter().enumerate() {
            let display = col(9);
            let select = button("", "wellbutton");
            select.set_hexpand(true);
            select.set_halign(gtk::Align::Fill);
            select.set_valign(gtk::Align::Fill);
            let title = if joined {
                "Combined desktop".into()
            } else {
                format!("Edit {} zones", s.connector)
            };
            select.update_property(&[gtk::accessible::Property::Label(&title)]);
            let area = gtk::DrawingArea::builder()
                .height_request(181)
                .hexpand(true)
                .vexpand(true)
                .build();
            area.add_css_class("canvas");
            area.set_draw_func(glib::clone!(
                #[weak(rename_to=desk)]
                self,
                move |_, c, w, h| {
                    let model = desk.model.borrow();
                    if let Some(scr) = model.plan.as_ref().and_then(|p| p.surfaces().get(i)) {
                        let assignments = model.selected[i]
                            .iter()
                            .map(|id| {
                                model
                                    .status
                                    .windows
                                    .iter()
                                    .find(|w| Some(w.id) == *id)
                                    .map(|w| {
                                        w.app.split('.').next_back().unwrap_or_default().to_string()
                                    })
                            })
                            .collect::<Vec<_>>();
                        draw_map(
                            c,
                            w,
                            h,
                            &scr.zones,
                            &assignments,
                            model.plan.as_ref().unwrap().gap,
                            i == model.active,
                        );
                    }
                }
            ));
            drawings.push(area.clone());
            select.set_child(Some(&area));
            toggle_style(&select, "selected", i == m.active);
            select.connect_clicked(glib::clone!(
                #[weak(rename_to=desk)]
                self,
                move |_| {
                    desk.model.borrow_mut().active = i;
                    desk.render();
                }
            ));
            display.append(&select);
            let desc = row(8);
            let monitors = &m.status.monitors;
            if joined {
                desc.append(&label("Combined desktop", "accent"));
                if let Some(area) = Monitor::combined(monitors) {
                    desc.append(&line(
                        &format!("{} × {} available", area.width, area.height),
                        "detail",
                    ));
                }
                desc.append(&spacer());
            }
            let inputs = if joined {
                &monitors[..]
            } else {
                &monitors[i..=i]
            };
            for (j, monitor) in inputs.iter().enumerate() {
                let info = bridge::display_info(&monitor.connector).unwrap_or_else(|| {
                    bridge::DisplayInfo {
                        width: monitor.width,
                        height: monitor.height,
                        rates: String::new(),
                        detail: monitor.connector.clone(),
                    }
                });
                let name = if joined {
                    if j == 0 { "Left" } else { "Right" }.to_string()
                } else if monitor.primary {
                    "Primary".to_string()
                } else {
                    format!("Display {}", i + 1)
                };
                let caption = label(
                    &name,
                    if !joined && i == m.active {
                        "accent"
                    } else {
                        "caption"
                    },
                );
                caption.set_tooltip_text(Some(&info.detail));
                desc.append(&caption);
                if !joined {
                    let connection = line(&s.connector, "detail");
                    connection.set_tooltip_text(Some(&s.connector));
                    desc.append(&connection);
                }
                let spec = format!("{} × {}   {}", info.width, info.height, info.rates);
                let text = label(spec.trim_end(), "detail");
                text.set_tooltip_text(Some(&info.detail));
                text.set_ellipsize(gtk::pango::EllipsizeMode::End);
                desc.append(&text);
            }
            desc.set_margin_start(6);
            desc.set_margin_end(6);
            display.append(&desc);
            grid.attach(&display, (i % 2) as i32, (i / 2) as i32, 1, 1);
        }
        panel.append(&grid);
        panel.append(&divider());
        let options = row(18);
        let active = &plan.surfaces()[m.active];
        let mut choices = PRESETS.to_vec();
        if active.preset == CUSTOM {
            choices.push("Custom");
        }
        let list = gtk::DropDown::from_strings(&choices);
        list.set_selected(active.preset as u32);
        list.connect_selected_notify(glib::clone!(
            #[weak(rename_to=desk)]
            self,
            move |dd| {
                let n = dd.selected() as usize;
                if n < PRESETS.len() {
                    desk.model.borrow_mut().change(
                        n,
                        match n {
                            2 => 62,
                            3 => 38,
                            8 => 70,
                            _ => 50,
                        },
                    );
                    desk.render();
                }
            }
        ));
        let scope = if joined {
            "Combined layout".into()
        } else {
            format!("Display {} layout", m.active + 1)
        };
        options.append(&field(&scope, &list));
        let split = gtk::Scale::with_range(gtk::Orientation::Horizontal, 20., 80., 1.);
        split.set_draw_value(false);
        split.set_valign(gtk::Align::Center);
        split.set_value(active.split as f64);
        split.set_hexpand(true);
        split.set_sensitive(active.adjustable());
        let split_title = match active.preset {
            6 | 7 => "Top pane",
            8 => "Focus width",
            _ => "Left pane",
        };
        let slider = col(5);
        let track = row(6);
        track.append(&label(split_title, "caption"));
        track.append(&spacer());
        let value = label(
            &if active.adjustable() {
                format!("{}%", active.split)
            } else {
                "Fixed".to_string()
            },
            "accent",
        );
        track.append(&value);
        slider.append(&track);
        slider.append(&split);
        if active.preset == THIRDS {
            let hint = if joined {
                "Equal widths across both inputs"
            } else {
                "Equal widths on this display"
            };
            let description = line(hint, "detail");
            description.set_tooltip_text(Some(hint));
            description.set_valign(gtk::Align::Center);
            options.append(&description);
        } else if active.preset == CUSTOM {
            options.append(&spacer());
        } else {
            options.append(&slider);
        }
        split.update_property(&[gtk::accessible::Property::Label(split_title)]);
        let selected = drawings[m.active].clone();
        split.connect_value_changed(glib::clone!(
            #[weak(rename_to=desk)]
            self,
            #[weak]
            saved,
            move |s| {
                let part = s.value().round() as i32;
                let mut model = desk.model.borrow_mut();
                let i = model.active;
                let n = model.plan.as_ref().unwrap().surfaces()[i].preset;
                model.change(n, part);
                value.set_text(&format!("{part}%"));
                selected.queue_draw();
                saved.set_text("Unsaved changes");
            }
        ));
        let gap = gtk::SpinButton::with_range(0., 32., 1.);
        gap.set_value(plan.gap as f64);
        gap.connect_value_changed(glib::clone!(
            #[weak(rename_to=desk)]
            self,
            #[weak]
            saved,
            move |g| {
                let mut model = desk.model.borrow_mut();
                model.plan.as_mut().unwrap().gap = g.value_as_int();
                model.modified = true;
                for area in &drawings {
                    area.queue_draw();
                }
                saved.set_text("Unsaved changes");
            }
        ));
        options.append(&field("Gap in px", &gap));
        let edit = action("Edit zones", "document-edit", "");
        edit.set_valign(gtk::Align::End);
        edit.connect_clicked(glib::clone!(
            #[weak(rename_to=desk)]
            self,
            move |_| editor::open(&desk)
        ));
        options.append(&edit);
        panel.append(&options);
        self.body.append(&panel);

        if m.ready() {
            self.assignments(&m, plan);
        } else if m.online {
            self.body.append(&body(
                "Sign out and back in to load the updated GNOME controls for combined layouts.",
            ));
        } else {
            let notice = row(12);
            notice.append(&icon("dialog-information", 20));
            let info = col(3);
            info.set_hexpand(true);
            info.append(&label(&m.error, "caption"));
            let note = body(&bridge::companion_note());
            note.set_max_width_chars(82);
            info.append(&note);
            notice.append(&info);
            self.body.append(&notice);
        }
        self.profiles(&m);
        self.body.append(&divider());
        let quick = row(7);
        quick.append(&label("Pin window", "muted"));
        for k in ["Super", "Alt", "T"] {
            quick.append(&key(k))
        }
        quick.append(&spacer());
        quick.append(&label("Undo move", "muted"));
        for k in ["Super", "Alt", "U"] {
            quick.append(&key(k))
        }
        self.body.append(&quick);
        if m.online && m.status.shortcuts.len() != 5 {
            self.body.append(&body(&format!(
                "Some shortcuts were taken. Active shortcuts: {}",
                m.status.shortcuts.join(", ")
            )));
        }
    }

    fn assignments(self: &Rc<Self>, m: &Model, plan: &Plan) {
        let group = col(9);
        let header = row(8);
        header.append(&label("Window assignments", "heading"));
        header.append(&spacer());
        let fill = button("Auto-fill", "");
        fill.set_sensitive(!m.status.windows.is_empty());
        fill.set_tooltip_text(Some(
            "Fill empty zones with unassigned windows, most recent first",
        ));
        fill.connect_clicked(glib::clone!(
            #[weak(rename_to=desk)]
            self,
            move |_| {
                let mut m = desk.model.borrow_mut();
                let used: Vec<u64> = m.selected.iter().flatten().flatten().copied().collect();
                let ids: Vec<_> = m
                    .status
                    .windows
                    .iter()
                    .map(|w| w.id)
                    .filter(|id| !used.contains(id))
                    .collect();
                let mut free = ids.into_iter();
                for slot in m.selected.iter_mut().flatten() {
                    if slot.is_none() {
                        *slot = free.next();
                    }
                }
                drop(m);
                desk.render();
            }
        ));
        header.append(&fill);
        let undo = action("Undo", "edit-undo", "");
        undo.set_sensitive(m.status.undo);
        undo.connect_clicked(glib::clone!(
            #[weak(rename_to=desk)]
            self,
            move |_| desk.undo()
        ));
        header.append(&undo);
        let apply = button("Apply layout", "primary");
        apply.set_sensitive(!m.moves().is_empty());
        apply.connect_clicked(glib::clone!(
            #[weak(rename_to=desk)]
            self,
            move |_| {
                let moves = desk.model.borrow().moves();
                desk.apply(json!({"op":"place","moves":moves}), moves);
            }
        ));
        header.append(&apply);
        group.append(&header);
        if m.status.windows.is_empty() {
            group.append(&body(
                "Open an app on this workspace, then refresh to assign it to a zone.",
            ));
        } else {
            let targets = &m.selected[m.active];
            let names: Vec<_> = std::iter::once("Leave empty".to_string())
                .chain(m.status.windows.iter().map(|w| {
                    format!(
                        "{}    {}",
                        w.app.split('.').next_back().unwrap_or_default(),
                        w.title
                    )
                    .chars()
                    .take(52)
                    .collect()
                }))
                .collect();
            let labels = names.iter().map(String::as_str).collect::<Vec<_>>();
            for (j, slot) in targets.iter().enumerate() {
                let r = row(10);
                let i = m.active;
                let number = if plan.span.is_some() {
                    (j + 1).to_string()
                } else {
                    format!("{} . {}", i + 1, j + 1)
                };
                r.append(&label(&number, "badge"));
                let picker = gtk::DropDown::from_strings(&labels);
                picker.set_hexpand(true);
                picker.set_enable_search(true);
                let choice = m.status.windows.iter().position(|w| Some(w.id) == *slot);
                picker.set_selected(choice.map_or(0, |n| n as u32 + 1));
                picker.update_property(&[gtk::accessible::Property::Label(&format!(
                    "Choose a window for zone {}",
                    j + 1
                ))]);
                picker.connect_selected_notify(glib::clone!(
                    #[weak(rename_to=desk)]
                    self,
                    move |p| {
                        let mut m = desk.model.borrow_mut();
                        let id = p
                            .selected()
                            .checked_sub(1)
                            .and_then(|k| m.status.windows.get(k as usize))
                            .map(|w| w.id);
                        m.select(i, j, id);
                        drop(m);
                        desk.render();
                    }
                ));
                r.append(&picker);
                let pin = icon_button("view-pin", "Toggle always on top");
                pin.set_sensitive(choice.is_some());
                toggle_style(
                    &pin,
                    "selected",
                    choice.is_some_and(|n| m.status.windows[n].above),
                );
                let target = *slot;
                pin.connect_clicked(glib::clone!(
                    #[weak(rename_to=desk)]
                    self,
                    move |_| {
                        if let Some(id) = target {
                            desk.apply(json!({"op":"pin","id":id}), vec![]);
                        }
                    }
                ));
                r.append(&pin);
                group.append(&r);
            }
            let assigned = m.moves().len();
            group.append(&body(&format!(
                "{assigned} of {} zones assigned across all displays. Only assigned windows move.",
                plan.count()
            )));
        }
        self.body.append(&group);
    }
}

fn rounded(c: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::FRAC_PI_2 as Q;
    let r = r.min(w / 2.).min(h / 2.);
    c.new_sub_path();
    c.arc(x + w - r, y + r, r, -Q, 0.);
    c.arc(x + w - r, y + h - r, r, 0., Q);
    c.arc(x + r, y + h - r, r, Q, 2. * Q);
    c.arc(x + r, y + r, r, 2. * Q, 3. * Q);
    c.close_path();
}

fn draw_map(
    c: &gtk::cairo::Context,
    w: i32,
    h: i32,
    zones: &[Zone],
    names: &[Option<String>],
    gap: i32,
    selected: bool,
) {
    use gtk::cairo::{FontSlant, FontWeight, LinearGradient};
    let (w, h) = (w as f64, h as f64);
    c.set_source_rgba(0.55, 0.72, 0.82, 0.18);
    for i in 0..w as i32 / 13 {
        for j in 0..h as i32 / 13 {
            c.rectangle((i * 13 + 6) as f64, (j * 13 + 6) as f64, 1., 1.);
        }
    }
    let _ = c.fill();
    let colors = [
        (0.28, 0.84, 0.78),
        (0.46, 0.61, 1.),
        (0.88, 0.57, 0.41),
        (0.72, 0.54, 0.93),
    ];
    let inset = 9.;
    let margin = (gap as f64 * 0.18 + 1.).min(6.);
    for (i, z) in zones.iter().enumerate() {
        let (r, g, b) = colors[i % 4];
        let x = inset + z.x as f64 * (w - 2. * inset) / 10000. + margin;
        let y = inset + z.y as f64 * (h - 2. * inset) / 10000. + margin;
        let width = (w - 2. * inset) * z.width as f64 / 10000. - 2. * margin;
        let height = (h - 2. * inset) * z.height as f64 / 10000. - 2. * margin;
        if width < 4. || height < 4. {
            continue;
        }
        rounded(c, x, y, width, height, 7.);
        let gradient = LinearGradient::new(x, y, x + width, y + height);
        gradient.add_color_stop_rgba(0., r, g, b, if selected { 0.45 } else { 0.30 });
        gradient.add_color_stop_rgba(1., r, g, b, if selected { 0.22 } else { 0.13 });
        let _ = c.set_source(&gradient);
        let _ = c.fill_preserve();
        c.set_line_width(1.1);
        c.set_source_rgba(r, g, b, if selected { 0.92 } else { 0.64 });
        let _ = c.stroke();
        let name = names.get(i).and_then(|o| o.as_deref()).unwrap_or("");
        c.set_source_rgba(0.92, 0.98, 1., 0.94);
        c.select_font_face("Adwaita Sans", FontSlant::Normal, FontWeight::Bold);
        c.set_font_size(if height < 45. { 14. } else { 18. });
        let text = if !name.is_empty() && width > 110. {
            format!("{}  {}", i + 1, name.chars().take(12).collect::<String>())
        } else {
            format!("{}", i + 1)
        };
        if let Ok(t) = c.text_extents(&text) {
            let text = if t.width() + 12. > width {
                format!("{}", i + 1)
            } else {
                text
            };
            if let Ok(te) = c.text_extents(&text) {
                c.move_to(
                    x + (width - te.width()) / 2. - te.x_bearing(),
                    y + height / 2. + te.height() / 2.,
                );
                let _ = c.show_text(&text);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_after_unplug_keeps_unsaved_zones_and_live_display_indices() {
        let screen = |index: i32| Monitor {
            index,
            connector: format!("DP-{index}"),
            x: index * 1440,
            y: 0,
            width: 1440,
            height: 900,
            primary: index == 0,
        };
        let connected = |monitors| {
            Ok(Status {
                monitors,
                ..Status::default()
            })
        };
        let mut desk = Model::default();
        desk.update(connected(vec![screen(0), screen(1)]), vec![]);
        desk.active = 1;
        desk.change(3, 76);
        desk.update(connected(vec![screen(0)]), vec![]);
        assert_eq!(desk.plan.as_ref().unwrap().screens.len(), 1);
        desk.change(1, 44);
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("desk.json");
        desk.write_layout(&path).unwrap();
        let all = Plan::read(&path).unwrap().unwrap();
        assert_eq!(all.screens.len(), 2);
        assert_eq!(all.adapted(&[screen(1)]).screens[0].split, 76);
        assert_eq!(all.adapted(&[screen(0)]).screens[0].split, 44);
        desk.update(connected(vec![screen(1), screen(0)]), vec![]);
        let plan = desk.plan.unwrap();
        assert_eq!(plan.screens[0].split, 76);
        assert_eq!(plan.screens[0].preset, 3);
        assert_eq!(plan.screens[1].split, 44);
        assert_eq!(desk.active, 1);
    }
    #[test]
    fn shared_desks_survive_reconnect_without_reassigning_a_window_to_one_input() {
        let pair: Vec<_> = (0..2)
            .map(|n| Monitor {
                index: 1 - n,
                connector: format!("HDMI-{}", 2 - n),
                x: n * 2560,
                y: 0,
                width: 2560,
                height: 1440,
                primary: n == 1,
            })
            .collect();
        let live = |monitors| {
            Ok(Status {
                monitors,
                supports_span: true,
                windows: (1..=3)
                    .map(|id| Window {
                        id,
                        app: format!("test{id}"),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            })
        };
        let mut desk = Model::default();
        desk.update(live(pair.clone()), vec![]);
        desk.active = 1;
        desk.change(1, 76);
        let separate = desk.plan.clone();
        desk.toggle_span();
        assert_eq!(desk.active, 0);
        assert_eq!(desk.selected, vec![vec![None; 3]]);
        for n in 0..3 {
            desk.select(0, n, Some(n as u64 + 1));
        }
        let expected = desk.moves();
        assert_eq!(expected.len(), 3);
        assert!(
            expected
                .iter()
                .all(|p| p.connector == "HDMI-2" && p.right.as_deref() == Some("HDMI-1"))
        );
        let plan = desk.plan.clone().unwrap();
        desk.profiles.push(Profile::capture(
            "Across".into(),
            &plan,
            &desk.selected,
            &desk.status.windows,
        ));
        desk.update(live(pair.clone()), vec![]);
        assert_eq!(desk.moves(), expected);
        desk.update(live(pair[..1].to_vec()), vec![]);
        assert!(desk.moves().is_empty());
        assert!(desk.suspended.is_some());
        assert!(desk.recall(0).is_none());
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("desk.json");
        desk.write_layout(&path).unwrap();
        let saved = Plan::read(&path).unwrap().unwrap();
        assert_eq!(saved, plan);
        desk.update(live(pair), vec![]);
        assert_eq!(desk.plan.as_ref(), Some(&plan));
        assert!(desk.moves().is_empty());
        assert_eq!(desk.recall(0), Some(0));
        assert_eq!(desk.moves(), expected);
        desk.change(1, 45);
        assert_eq!(desk.moves().len(), 2);
        desk.toggle_span();
        assert_eq!(desk.plan, separate);
        assert!(desk.moves().is_empty());
        desk.active = 1;
        assert_eq!(desk.recall(0), Some(0));
        assert_eq!(desk.active, 0);
        assert_eq!(desk.moves(), expected);
    }

    #[test]
    fn a_replacement_input_can_use_thirds_without_discarding_individual_layouts() {
        let mut desk = Model::default();
        let mut pair: Vec<_> = (0..2)
            .map(|i| Monitor {
                x: i * 2560,
                y: 0,
                index: i,
                width: 2560,
                height: 1440,
                primary: i == 0,
                connector: format!("HDMI-{}", 2 - i),
            })
            .collect();
        desk.update(Err("offline".into()), pair.clone());
        desk.toggle_span();
        let original = desk.all_connectors().unwrap();
        pair[0].connector = "DP-1".into();
        desk.update(Err("offline".into()), pair.clone());
        assert_eq!(desk.suspended, original.span);
        desk.toggle_span();
        let replaced = desk.all_connectors().unwrap();
        assert!(desk.suspended.is_none());
        assert!(replaced.validate());
        assert_eq!(replaced.span.as_ref().unwrap().canvas.connector, "DP-1");
        assert!(
            original
                .screens
                .iter()
                .all(|s| replaced.screens.contains(s))
        );
        desk.update(Err("offline".into()), pair[..1].to_vec());
        assert_eq!(desk.suspended, replaced.span);
        desk.toggle_span();
        desk.update(Err("offline".into()), pair);
        assert!(desk.all_connectors().unwrap().span.is_none());
    }

    #[test]
    fn previous_shell_version_cannot_apply_a_shared_layout() {
        let screen = |index| Monitor {
            x: index * 2560,
            y: 0,
            index,
            width: 2560,
            height: 1440,
            primary: index == 1,
            connector: format!("port-{index}"),
        };
        let mut desk = Model::default();
        let legacy: Status = serde_json::from_value(
            json!({"monitors":[screen(0),screen(1)],"windows":[],"shortcuts":[],"undo":false}),
        )
        .unwrap();
        desk.update(Ok(legacy.clone()), vec![]);
        assert!(desk.ready());
        desk.toggle_span();
        assert!(!desk.ready());
        desk.update(
            Ok(Status {
                supports_span: true,
                ..legacy.clone()
            }),
            vec![],
        );
        assert!(desk.ready());
        desk.update(Err("offline".into()), legacy.monitors);
        assert!(!desk.ready());
    }

    #[test]
    fn window_can_only_occupy_one_zone_and_stale_ids_are_removed() {
        let mut m = Model::default();
        let mon = Monitor {
            index: 0,
            connector: "panel".into(),
            x: 0,
            y: 0,
            width: 1300,
            height: 780,
            primary: true,
        };
        let state = || Status {
            monitors: vec![mon.clone()],
            windows: vec![Window {
                id: 5,
                ..Window::default()
            }],
            ..Status::default()
        };
        m.update(Ok(state()), vec![]);
        m.select(0, 0, Some(5));
        m.select(0, 1, Some(5));
        assert_eq!(m.moves().len(), 1);
        m.update(
            Ok(Status {
                monitors: vec![mon],
                ..Default::default()
            }),
            vec![],
        );
        assert!(m.moves().is_empty());
    }
}
