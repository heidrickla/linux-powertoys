use crate::{
    common::*,
    mouse_pair::{Edge, Pair, Role},
    mouse_session::{Identity, Running},
};
use gtk::{gdk, gio, glib, prelude::*};
use std::{cell::RefCell, rc::Rc, time::Duration};

#[derive(Default)]
struct State {
    identity: Option<Identity>,
    running: Option<Running>,
    generation: u64,
    preparing: bool,
}

fn minimized(state: gdk::ToplevelState) -> bool {
    state.contains(gdk::ToplevelState::MINIMIZED)
}

pub fn page(note: &Notice) -> BoxUi {
    let (p, _) = crate::common::page(
        "Mouse without Borders",
        "Share your keyboard and mouse with one explicitly paired computer on your private LAN. Requires an active, unlocked local desktop and an optional reviewed backend.",
    );
    p.append(&body("X11 uses distribution Deskflow 1.27.0. Experimental Wayland requires the separate session-only build and normal desktop portal consent. Input transfer was tested in two isolated GNOME 51 Wayland guests; other compositors remain experimental. No service or background startup is installed."));
    let group = section("1 · Prepare this computer");
    let wayland_opt =
        gtk::CheckButton::with_label("Opt in to the experimental, session-only Wayland backend.");
    group.append(&wayland_opt);
    let prepare = button("Prepare temporary pairing", "primary");
    let fingerprint = gtk::Entry::new();
    fingerprint.set_editable(false);
    fingerprint.set_placeholder_text(Some("Temporary public fingerprint"));
    fingerprint.set_hexpand(true);
    let copy = button("Copy fingerprint", "");
    copy.set_sensitive(false);
    let row1 = row(6);
    row1.append(&fingerprint);
    row1.append(&copy);
    group.append(&prepare);
    group.append(&row1);
    group.append(&body("Compare the complete fingerprints with the other computer in person or over a trusted channel. A new identity is required for each session."));
    p.append(&group);

    let fields = section("2 · Pair and start");
    let role = choice(
        &["Control another computer", "Receive keyboard and mouse"],
        0,
    );
    let edge = choice(&["Right", "Left", "Above", "Below"], 0);
    let own = entry("This computer's name");
    let peer = entry("Other computer's name");
    let bind = entry("192.168.1.10");
    let address = entry("192.168.1.11");
    let pin = entry("Peer's complete SHA-256 fingerprint");
    for (label, widget) in [
        ("Role", role.upcast_ref::<gtk::Widget>()),
        ("Receiver's edge on controller", edge.upcast_ref()),
        ("This computer", own.upcast_ref()),
        ("Other computer", peer.upcast_ref()),
        ("This computer's private IPv4", bind.upcast_ref()),
        ("Other computer's private IPv4", address.upcast_ref()),
        ("Verified peer fingerprint", pin.upcast_ref()),
    ] {
        fields.append(&field(label, widget));
    }
    let consent = gtk::CheckButton::with_label(
        "I verified the peer fingerprint and allow this 30-minute session.",
    );
    let warning = gtk::CheckButton::with_label(
        "I understand the receiving computer's clipboard may be cleared.",
    );
    fields.append(&body("Clipboard transfer is disabled. The receiving computer may still lose its current clipboard. Use only devices you own or have permission to control. Stop locally at either computer; Ctrl+Alt+Escape returns to the controller. Keep this page visible; leaving or minimizing it stops sharing."));
    fields.append(&consent);
    fields.append(&warning);
    let buttons = row(8);
    let start = button("Start sharing", "primary");
    start.set_sensitive(false);
    let stop = button("Stop / discard pairing", "");
    stop.set_sensitive(false);
    buttons.append(&start);
    buttons.append(&stop);
    p.append(&fields);
    p.append(&buttons);
    let status = body("Sharing is off. Nothing is started automatically.");
    p.append(&status);
    let state = Rc::new(RefCell::new(State::default()));

    copy.connect_clicked(glib::clone!(
        #[weak]
        fingerprint,
        #[strong]
        note,
        move |_| note.copy(&fingerprint.text())
    ));
    prepare.connect_clicked(glib::clone!(
        #[strong] state, #[weak] fingerprint, #[weak] copy, #[weak] start, #[weak] stop, #[weak] status, #[weak] wayland_opt,
        move |prepare| {
            let current = {
                let mut s = state.borrow_mut();
                if s.preparing || s.running.is_some() { return; }
                s.generation += 1; s.preparing = true; s.identity.take(); s.generation
            };
            fingerprint.set_text(""); copy.set_sensitive(false);
            start.set_sensitive(false); prepare.set_sensitive(false); stop.set_sensitive(true);
            let allow_wayland = wayland_opt.is_active();
            wayland_opt.set_sensitive(false);
            status.set_text("Checking the desktop and preparing a private session identity…");
            glib::spawn_future_local(glib::clone!(
                #[strong] state, #[weak] prepare, #[weak] fingerprint, #[weak] copy, #[weak] start, #[weak] stop, #[weak] status, #[weak] wayland_opt,
                async move {
                    let result = gio::spawn_blocking(move || Identity::prepare(allow_wayland)).await;
                    let mut s = state.borrow_mut();
                    if s.generation != current { return; }
                    s.preparing = false;
                    prepare.set_sensitive(true);
                    match result {
                        Ok(Ok(identity)) => {
                            fingerprint.set_text(&identity.fingerprint);
                            s.identity = Some(identity);
                            copy.set_sensitive(true); start.set_sensitive(true); stop.set_sensitive(true);
                            status.set_text("Temporary identity ready. Verify both fingerprints before starting.");
                        }
                        Ok(Err(e)) => { stop.set_sensitive(false); wayland_opt.set_sensitive(true); status.set_text(e); }
                        Err(_) => { stop.set_sensitive(false); wayland_opt.set_sensitive(true); status.set_text("Pairing preparation failed."); }
                    }
                }
            ));
        }
    ));
    start.connect_clicked(glib::clone!(
        #[strong] state, #[weak] prepare, #[weak] fingerprint, #[weak] copy, #[weak] stop, #[weak] status,
        #[weak] role, #[weak] edge, #[weak] own, #[weak] peer, #[weak] bind, #[weak] address, #[weak] pin, #[weak] consent, #[weak] warning, #[weak] fields, #[weak] wayland_opt,
        move |start| {
            let r = if role.selected() == 0 { Role::Controller } else { Role::Receiver };
            if !consent.is_active() || (r == Role::Receiver && !warning.is_active()) {
                status.set_text("Verify the peer fingerprint and acknowledge this session and clipboard notice.");
                return;
            }
            let e = [Edge::Right, Edge::Left, Edge::Above, Edge::Below][edge.selected().min(3) as usize];
            let pair = match Pair::validate(r,e,&own.text(),&peer.text(),&bind.text(),&address.text(),&pin.text()) {
                Ok(pair) => pair, Err(e) => { status.set_text(e); return; }
            };
            let mut s = state.borrow_mut();
            let Some(identity) = s.identity.take() else { return; };
            if identity.fingerprint == pair.peer_fingerprint {
                s.identity = Some(identity);
                status.set_text("The peer must have a different verified fingerprint.");
                return;
            }
            match Running::start(identity, &pair) {
                Ok(running) => { s.running = Some(running); fields.set_sensitive(false); prepare.set_sensitive(false);
                    start.set_sensitive(false); stop.set_sensitive(true);
                    status.set_text("Session supervisor started. Await the other computer; connection is not independently confirmed. Stop at either computer.");
                }
                Err(e) => { start.set_sensitive(false); stop.set_sensitive(false); fingerprint.set_text(""); copy.set_sensitive(false); wayland_opt.set_sensitive(true); status.set_text(e); }
            }
        }
    ));
    stop.connect_clicked(glib::clone!(
        #[strong]
        state,
        #[weak]
        prepare,
        #[weak]
        wayland_opt,
        #[weak]
        fingerprint,
        #[weak]
        copy,
        #[weak]
        start,
        #[weak]
        status,
        #[weak]
        fields,
        #[weak]
        consent,
        #[weak]
        warning,
        move |stop| {
            let mut s = state.borrow_mut();
            s.generation += 1;
            s.preparing = false;
            s.identity.take();
            fingerprint.set_text("");
            copy.set_sensitive(false);
            start.set_sensitive(false);
            consent.set_active(false);
            warning.set_active(false);
            if let Some(running) = s.running.as_mut() {
                running.stop();
                stop.set_sensitive(false);
                status.set_text("Stopping the supervised session…");
            } else {
                prepare.set_sensitive(true);
                wayland_opt.set_sensitive(true);
                fields.set_sensitive(true);
                stop.set_sensitive(false);
                status.set_text("Sharing is off. Temporary pairing discarded.");
            }
        }
    ));
    let tick = glib::timeout_add_local(
        Duration::from_millis(300),
        glib::clone!(
            #[weak]
            state,
            #[weak]
            status,
            #[weak]
            prepare,
            #[weak]
            wayland_opt,
            #[weak]
            fingerprint,
            #[weak]
            copy,
            #[weak]
            start,
            #[weak]
            stop,
            #[weak]
            fields,
            #[weak]
            consent,
            #[weak]
            warning,
            #[upgrade_or]
            glib::ControlFlow::Break,
            move || {
                let mut s = state.borrow_mut();
                if let Some(running) = s.running.as_mut()
                    && let Some(result) = running.finished()
                {
                    let intentional = !running.waiting();
                    s.running.take();
                    prepare.set_sensitive(true);
                    wayland_opt.set_sensitive(true);
                    fields.set_sensitive(true);
                    fingerprint.set_text("");
                    copy.set_sensitive(false);
                    start.set_sensitive(false);
                    stop.set_sensitive(false);
                    consent.set_active(false);
                    warning.set_active(false);
                    status.set_text(match (intentional, result) {
                        (true, _) | (_, Ok(())) => "Sharing is off. Temporary pairing discarded.",
                        (false, Err(error)) => error,
                    });
                }
                glib::ControlFlow::Continue
            }
        ),
    );
    // A single stop path serves widget hiding and native toplevel minimization.
    let stop_hidden = Rc::new(glib::clone!(
        #[weak]
        state,
        #[weak]
        prepare,
        #[weak]
        wayland_opt,
        #[weak]
        fingerprint,
        #[weak]
        copy,
        #[weak]
        start,
        #[weak]
        stop,
        #[weak]
        status,
        #[weak]
        fields,
        #[weak]
        consent,
        #[weak]
        warning,
        move || {
            let mut s = state.borrow_mut();
            if !s.preparing && s.identity.is_none() && s.running.is_none() {
                return;
            }
            s.generation += 1;
            s.preparing = false;
            s.identity.take();
            fingerprint.set_text("");
            copy.set_sensitive(false);
            start.set_sensitive(false);
            consent.set_active(false);
            warning.set_active(false);
            stop.set_sensitive(false);
            if let Some(running) = s.running.as_mut() {
                running.stop();
                status.set_text("Stopping: the sharing page was hidden or minimized.");
            } else {
                prepare.set_sensitive(true);
                wayland_opt.set_sensitive(true);
                fields.set_sensitive(true);
                status.set_text("Sharing is off. Temporary pairing discarded.");
            }
        }
    ));
    p.connect_unmap({
        let stop_hidden = stop_hidden.clone();
        move |_| stop_hidden()
    });
    let surface_handler = Rc::new(RefCell::new(None::<(gdk::Toplevel, glib::SignalHandlerId)>));
    p.connect_realize({
        let stop_hidden = stop_hidden.clone();
        let surface_handler = surface_handler.clone();
        move |page| {
            if let Some((surface, id)) = surface_handler.borrow_mut().take() {
                surface.disconnect(id);
            }
            if let Some(surface) = page
                .native()
                .and_then(|n| n.surface())
                .and_downcast::<gdk::Toplevel>()
            {
                let callback = stop_hidden.clone();
                let id = surface.connect_state_notify(move |surface| {
                    if minimized(surface.state()) {
                        callback();
                    }
                });
                if minimized(surface.state()) {
                    stop_hidden();
                }
                *surface_handler.borrow_mut() = Some((surface, id));
            }
        }
    });
    let timer = Rc::new(RefCell::new(Some(tick)));
    p.connect_unrealize(move |_| {
        if let Some((surface, id)) = surface_handler.borrow_mut().take() {
            surface.disconnect(id);
        }
        if let Some(tick) = timer.borrow_mut().take() {
            tick.remove();
        }
        let mut s = state.borrow_mut();
        s.generation += 1;
        s.preparing = false;
        s.identity.take();
        s.running.take();
    });
    wrapped(&p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minimization_stops_sharing_even_with_other_native_states() {
        assert!(minimized(gdk::ToplevelState::MINIMIZED));
        assert!(minimized(
            gdk::ToplevelState::MINIMIZED | gdk::ToplevelState::MAXIMIZED
        ));
        assert!(!minimized(gdk::ToplevelState::MAXIMIZED));
        assert!(!minimized(gdk::ToplevelState::empty()));
    }
}
