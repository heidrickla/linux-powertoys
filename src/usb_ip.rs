//! Explicit USB/IP device management. Kernel connections outlive this window:
//! never background-connect, automatically export, install policy, or open a listener.
use crate::{common::*, usb_ip_backend as backend};
use gtk::{gio, glib, prelude::*};
use std::{cell::Cell, rc::Rc};

struct View {
    controls: BoxUi,
    status: gtk::Label,
    setup: gtk::Label,
    local: BoxUi,
    remote: BoxUi,
    imports: BoxUi,
    address: gtk::Entry,
    port: gtk::Entry,
    trust: gtk::CheckButton,
    protected: gtk::CheckButton,
    busy: Cell<bool>,
    host_button: gtk::Button,
    client_button: gtk::Button,
}
fn clear(box_: &BoxUi) {
    while let Some(c) = box_.first_child() {
        box_.remove(&c);
    }
}
fn caption(parent: &BoxUi, text: &str) {
    let l = body(text);
    l.set_max_width_chars(100);
    parent.append(&l);
}
fn confirm(parent: &gtk::Widget, title: &str, detail: &str, operation: impl FnOnce() + 'static) {
    confirm_labeled(parent, title, detail, "Continue", operation);
}
fn confirm_labeled(
    parent: &gtk::Widget,
    title: &str,
    detail: &str,
    accept: &str,
    operation: impl FnOnce() + 'static,
) {
    let root = parent.root().and_downcast::<gtk::Window>();
    gtk::AlertDialog::builder()
        .message(title)
        .detail(detail)
        .buttons(["Cancel", accept])
        .cancel_button(0)
        .default_button(0)
        .build()
        .choose(root.as_ref(), gio::Cancellable::NONE, move |answer| {
            if answer.is_ok_and(|n| n == 1) {
                operation();
            }
        });
}
impl View {
    fn peer(&self) -> Result<backend::Peer, String> {
        if !self.trust.is_active() {
            return Err(
                "Confirm that this peer and its network or authenticated tunnel are trusted."
                    .into(),
            );
        }
        backend::Peer::parse(self.address.text().as_str(), self.port.text().as_str())
    }
    fn job<T: Send + 'static>(
        self: &Rc<Self>,
        message: &str,
        task: impl FnOnce() -> Result<T, String> + Send + 'static,
        finish: impl FnOnce(&Rc<Self>, Result<T, String>) + 'static,
    ) {
        if self.busy.replace(true) {
            return;
        }
        self.controls.set_sensitive(false);
        self.status.set_text(message);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(task).await.unwrap_or_else(|_| {
                Err("USB/IP worker failed. Refresh to see actual device state.".into())
            });
            if let Some(view) = weak.upgrade() {
                view.busy.set(false);
                view.controls.set_sensitive(true);
                finish(&view, result);
            }
        });
    }
    fn refresh(self: &Rc<Self>, message: Option<String>) {
        self.job(
            "Reading local USB devices and virtual ports…",
            || {
                Ok((
                    backend::tools_available(),
                    backend::host_loaded(),
                    backend::client_loaded(),
                    backend::local_devices(),
                    backend::ports(),
                ))
            },
            move |v, result| match result {
                Ok((tools, host, client, local, ports)) => {
                    v.setup.set_text(&format!(
                        "System tools: {}   |   Host driver: {}   |   Receiver driver: {}",
                        if tools { "available" } else { "missing" },
                        if host { "loaded" } else { "not loaded" },
                        if client { "loaded" } else { "not loaded" }
                    ));
                    v.host_button.set_sensitive(tools && !host);
                    v.client_button.set_sensitive(tools && !client);
                    v.local_rows(local, tools, host);
                    v.import_rows(ports, tools);
                    v.status.set_text(message.as_deref().unwrap_or(
                        "Local inventory refreshed. No device or network state was changed.",
                    ));
                }
                Err(e) => v.status.set_text(&e),
            },
        );
    }
    fn mutation(self: &Rc<Self>, task: impl FnOnce() -> Result<String, String> + Send + 'static) {
        self.job(
            "Waiting for individual administrator authorization and kernel readback…",
            task,
            |v, result| {
                let message = match result {
                    Ok(s) => s,
                    Err(e) => e,
                };
                clear(&v.remote);
                caption(
                    &v.remote,
                    "Refresh the remote catalog before another attach.",
                );
                v.refresh(Some(message));
            },
        );
    }
    fn local_rows(
        self: &Rc<Self>,
        result: Result<Vec<backend::LocalDevice>, String>,
        tools: bool,
        host: bool,
    ) {
        clear(&self.local);
        match result {
            Err(e) => caption(&self.local, &e),
            Ok(devices) if devices.is_empty() => {
                caption(&self.local, "No physical USB peripherals found.")
            }
            Ok(devices) => {
                for device in devices {
                    let r = row(10);
                    let left = col(4);
                    left.set_hexpand(true);
                    left.append(&line(&device.description(), "heading"));
                    left.append(&line(device.state(), "muted"));
                    r.append(&left);
                    let shared = device.shared();
                    let action = button(
                        if shared {
                            "Stop sharing"
                        } else {
                            "Share device"
                        },
                        "",
                    );
                    action.set_sensitive(tools && host && (shared || device.eligible));
                    let weak = Rc::downgrade(self);
                    action.connect_clicked(move |b|{
                    let Some(v)=weak.upgrade() else {return;};
                    if !shared && !v.protected.is_active() {
                        v.status.set_text("Confirm that the administrator has restricted the USB/IP listener to trusted peers first.");
                        return;
                    }
                    let item=device.clone();
                    let title=if shared {"Stop sharing this device?"} else {"Share this physical USB device?"};
                    let detail=format!("{}\n\n{}",item.description(),if shared {
                        "This can interrupt a connected remote computer. Stop its applications and safely release the device first."
                    } else {
                        "The entire device leaves local control and can be imported by anyone reaching the native server. Restrict access first, close local applications and keep the device connected and unchanged during authorization."
                    });
                    confirm(b.upcast_ref(),title,&detail,move||{
                        if !shared && !v.protected.is_active() {v.status.set_text("Listener protection must be confirmed."); return;}
                        v.mutation(move||{
                            if shared {backend::unshare(&item)?;Ok("Verified: device is no longer bound to USB/IP.".into())}
                            else {backend::share(&item)?;Ok("Verified: device is bound to USB/IP. Server reachability and firewall policy are administrator-managed.".into())}
                        });
                    });
                });
                    r.append(&action);
                    self.local.append(&r);
                }
            }
        }
    }
    fn remote_rows(
        self: &Rc<Self>,
        peer: backend::Peer,
        result: Result<Vec<backend::RemoteDevice>, String>,
    ) {
        clear(&self.remote);
        match result {
            Err(e) => {
                caption(&self.remote, &e);
                self.status
                    .set_text("Could not retrieve a valid device catalog.");
            }
            Ok(devices) => {
                self.status.set_text(&format!(
                    "{} device(s) advertised by {}. USB/IP does not authenticate this peer.",
                    devices.len(),
                    peer.address()
                ));
                if devices.is_empty() {
                    caption(
                        &self.remote,
                        "No devices are currently offered by this server.",
                    );
                }
                for device in devices {
                    let r = row(10);
                    let left = col(4);
                    left.set_hexpand(true);
                    left.append(&line(&device.description(), "heading"));
                    left.append(&line(
                        if device.eligible && device.interfaces_unknown() {
                            "Interfaces not reported; verify device at sender"
                        } else if device.eligible {
                            "Advertised peripheral"
                        } else {
                            "Protected or unknown class; not attachable"
                        },
                        "muted",
                    ));
                    r.append(&left);
                    let action = button("Attach", "");
                    action.set_sensitive(
                        device.eligible && backend::tools_available() && backend::client_loaded(),
                    );
                    let weak = Rc::downgrade(self);
                    action.connect_clicked(move|b|{
                        let Some(v)=weak.upgrade() else{return;};
                        if v.peer().ok()!=Some(peer){
                            v.status.set_text("Peer or trust selection changed; list devices again.");return;
                        }
                        let item=device.clone();
                        let unknown=item.interfaces_unknown();
                        let caution=if unknown {"\n\nThe server did not report interface classes (common for unconfigured USB/IP exports). Verify the physical device at the sender is a noncritical peripheral, not storage, input, a hub, a smart-card reader or networking hardware. Only continue if you have verified it."} else {""};
                        let detail=format!("{} from {}.\n\nA remote USB device can expose hardware interfaces to this computer. Only attach devices you own or have permission to use from a trusted, restricted peer. The connection persists after closing PowerToys.{caution}",item.description(),peer.address());
                        confirm_labeled(b.upcast_ref(),"Attach this remote USB device?",&detail,if unknown {"Verified at sender, attach"} else {"Attach device"},move||{
                            if v.peer().ok()!=Some(peer) {v.status.set_text("Peer changed; refresh first.");return;}
                            v.mutation(move||backend::attach(peer,&item,unknown).map(|p|format!("Verified: remote device enumerated on virtual port {p}. Detach explicitly when finished.")));
                        });
                    });
                    r.append(&action);
                    self.remote.append(&r);
                }
            }
        }
    }
    fn import_rows(self: &Rc<Self>, result: Result<Vec<backend::Port>, String>, tools: bool) {
        clear(&self.imports);
        match result {
            Err(e) => caption(&self.imports, &e),
            Ok(ports) => {
                let mut count = 0;
                for p in ports.into_iter().filter(|p| p.status != 4) {
                    count += 1;
                    let r = row(10);
                    r.append(&line(&p.description(), "heading"));
                    let action = button("Detach", "");
                    action.set_sensitive(tools && backend::detachable(&p));
                    let weak = Rc::downgrade(self);
                    action.connect_clicked(move|b|{
                        let Some(v)=weak.upgrade() else{return;};
                        let p=p.clone();
                        let detail=format!("{}\n\nClose applications using the imported USB device first. Detaching disconnects the hardware.",p.description());
                        confirm(b.upcast_ref(),"Detach this virtual USB port?",&detail,move||{
                            v.mutation(move||{backend::detach(&p)?;Ok(format!("Verified: virtual port {} is empty.",p.number))});
                        });
                    });
                    r.append(&action);
                    self.imports.append(&r);
                }
                if count == 0 {
                    caption(&self.imports, "No USB/IP devices attached.");
                }
            }
        }
    }
}
pub fn page() -> BoxUi {
    let (p, _) = crate::common::page(
        "USB over IP",
        "Share selected USB peripherals across Linux computers using the native USB/IP kernel drivers. Connections remain until explicitly released.",
    );
    let status = body("Reading local inventory…");
    status.set_max_width_chars(100);
    p.append(&status);
    let controls = col(16);
    p.append(&controls);
    let prerequisites = section("System setup");
    let setup = body("");
    setup.set_max_width_chars(100);
    prerequisites.append(&setup);
    caption(
        &prerequisites,
        "Install your distribution's USB/IP tools and matching kernel modules. The sender's administrator must configure and restrict usbipd (typically TCP 3240). It is not started by this app. USB/IP itself has no authentication or encryption.",
    );
    let actions = row(8);
    let host = button("Load host driver", "");
    let client = button("Load receiver driver", "");
    let refresh = button("Refresh local state", "primary");
    actions.append(&host);
    actions.append(&client);
    actions.append(&refresh);
    prerequisites.append(&actions);
    controls.append(&prerequisites);
    let panes = gtk::Stack::new();
    panes.set_hhomogeneous(false);
    panes.set_vhomogeneous(false);
    let tabs = gtk::StackSwitcher::builder()
        .stack(&panes)
        .halign(gtk::Align::Start)
        .build();
    controls.append(&tabs);
    let sender = section("Share a local device");
    let protected = gtk::CheckButton::with_label(
        "The administrator has restricted the USB/IP listener to trusted peers.",
    );
    sender.append(&protected);
    caption(
        &sender,
        "Hubs, HID, storage, smart-card and detected network interfaces are not shareable here. A shared device is removed from local control. No automatic export or daemon startup.",
    );
    let local = col(8);
    sender.append(&local);
    panes.add_titled(&sender, Some("local"), "Share devices");
    let receiver = section("Connect to a remote server");
    let fields = row(8);
    let address = entry("Private IPv4 or local tunnel");
    let port = entry("TCP port");
    port.set_text("3240");
    fields.append(&field("Server address", &address));
    fields.append(&field("TCP port", &port));
    receiver.append(&fields);
    let trust = gtk::CheckButton::with_label(
        "I trust this peer and its restricted network, VPN or authenticated tunnel.",
    );
    receiver.append(&trust);
    let list = button("List exported devices", "primary");
    receiver.append(&list);
    let remote = col(8);
    caption(&remote, "No remote server queried.");
    receiver.append(&remote);
    panes.add_titled(&receiver, Some("remote"), "Connect to server");
    let connected = section("Attached devices on this computer");
    caption(
        &connected,
        "Kernel connections may outlive PowerToys. Close applications and explicitly detach here. Protected storage attached by other tools must be released by those tools.",
    );
    let imports = col(8);
    connected.append(&imports);
    panes.add_titled(&connected, Some("attached"), "Attached ports");
    controls.append(&panes);
    let v = Rc::new(View {
        controls,
        status,
        setup,
        local,
        remote,
        imports,
        address,
        port,
        trust,
        protected,
        busy: Cell::new(false),
        host_button: host.clone(),
        client_button: client.clone(),
    });
    // Retain state for exactly the page lifetime, without a reference cycle.
    let keep = v.clone();
    p.connect_destroy(move |_| {
        let _ = &keep;
    });
    for (b, module) in [(host, "usbip_host"), (client, "vhci_hcd")] {
        let weak = Rc::downgrade(&v);
        b.connect_clicked(move|b|{
            let Some(v)=weak.upgrade() else{return;};
            confirm(b.upcast_ref(),"Load kernel USB/IP driver?", &format!("Authorize loading {module} through the system administrator prompt. No USB devices are shared or attached by loading it."),move||{
                v.mutation(move||{
                    if module=="usbip_host"{backend::load_host()?;}else{backend::load_client()?;}
                    Ok(format!("Verified: {module} is loaded."))
                });
            });
        });
    }
    let weak = Rc::downgrade(&v);
    refresh.connect_clicked(move |_| {
        if let Some(v) = weak.upgrade() {
            v.refresh(None);
        }
    });
    let weak = Rc::downgrade(&v);
    list.connect_clicked(move |_| {
        let Some(v) = weak.upgrade() else {
            return;
        };
        match v.peer() {
            Ok(peer) => {
                clear(&v.remote);
                v.job(
                    "Querying the selected USB/IP server…",
                    move || backend::catalog(peer),
                    move |v, result| v.remote_rows(peer, result),
                );
            }
            Err(e) => v.status.set_text(&e),
        }
    });
    for e in [&v.address, &v.port] {
        let weak = Rc::downgrade(&v);
        e.connect_changed(move |_| {
            if let Some(v) = weak.upgrade() {
                v.trust.set_active(false);
                clear(&v.remote);
                caption(&v.remote, "Address changed; confirm trust and list again.");
            }
        });
    }
    let weak = Rc::downgrade(&v);
    v.trust.connect_toggled(move |_| {
        if let Some(v) = weak.upgrade() {
            clear(&v.remote);
            caption(
                &v.remote,
                "Trust selection changed; list exported devices again.",
            );
        }
    });
    v.refresh(None);
    wrapped(&p)
}
