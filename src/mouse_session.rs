//! Explicit, short-lived sessions with a reviewed, separately installed backend.
use crate::mouse_pair::{Edge, Pair, Role};
use gtk::{gio, glib, prelude::*};
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{Read, Seek, Write},
    os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

const BACKEND: &str = "/usr/bin/deskflow-core";
const WAYLAND_BACKEND: &str = "/usr/local/bin/deskflow-core-session-only";
const OPENSSL: &str = "/usr/bin/openssl";
const PREFIX: &str = "pt-mouse-";
const LOGIN: &str = "org.freedesktop.login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
const SESSION_LIMIT: Duration = Duration::from_secs(30 * 60);
const POLL: Duration = Duration::from_millis(250);
type Properties = HashMap<String, glib::Variant>;

#[derive(Debug, Clone)]
enum Desktop {
    X11(String),
    Wayland(WaylandSocket),
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct WaylandSocket {
    path: PathBuf,
    device: u64,
    inode: u64,
}
impl Desktop {
    fn is_wayland(&self) -> bool {
        matches!(self, Self::Wayland(_))
    }
    fn backend(&self) -> &'static str {
        if self.is_wayland() {
            WAYLAND_BACKEND
        } else {
            BACKEND
        }
    }
}
fn wayland_name(name: &str) -> bool {
    name.strip_prefix("wayland-").is_some_and(|suffix| {
        !suffix.is_empty() && suffix.len() <= 10 && suffix.bytes().all(|b| b.is_ascii_digit())
    })
}
fn owned_socket(path: &Path, uid: u32) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket() && m.uid() == uid)
}
fn wayland_socket() -> Result<WaylandSocket, &'static str> {
    let uid = rustix::process::geteuid().as_raw();
    let runtime = PathBuf::from(format!("/run/user/{uid}"));
    if std::env::var_os("XDG_RUNTIME_DIR").as_deref() != Some(runtime.as_os_str())
        || !private_dir(&runtime)
    {
        return Err("A verified local Wayland runtime directory is required.");
    }
    let name = std::env::var("WAYLAND_DISPLAY").map_err(|_| "No local Wayland display.")?;
    if !wayland_name(&name) {
        return Err("Unrecognized local Wayland display.");
    }
    let path = runtime.join(name);
    let meta = fs::symlink_metadata(&path)
        .map_err(|_| "Could not verify the local Wayland display socket.")?;
    if !meta.file_type().is_socket() || meta.uid() != uid {
        return Err("Could not verify the local Wayland display socket.");
    }
    Ok(WaylandSocket {
        path,
        device: meta.dev(),
        inode: meta.ino(),
    })
}
fn allowed_session(p: &Properties, uid: u32, desktop: &Desktop) -> bool {
    let b = |k| p.get(k).and_then(|v| v.get::<bool>());
    let s = |k| p.get(k).and_then(|v| v.get::<String>());
    let user = p
        .get("User")
        .and_then(|v| v.get::<(u32, glib::variant::ObjectPath)>());
    let valid_desktop = match desktop {
        Desktop::X11(display) => {
            s("Type").as_deref() == Some("x11")
                && s("Display")
                    .is_some_and(|d| !d.is_empty() && d == display.trim_end_matches(".0"))
        }
        Desktop::Wayland(_) => {
            s("Type").as_deref() == Some("wayland")
                && p.get("Seat")
                    .and_then(|v| v.get::<(String, glib::variant::ObjectPath)>())
                    .is_some_and(|seat| !seat.0.is_empty())
        }
    };
    user.is_some_and(|u| u.0 == uid)
        && b("Remote") == Some(false)
        && b("Active") == Some(true)
        && b("CanLock") == Some(true)
        && b("LockedHint") == Some(false)
        && s("State").as_deref() == Some("active")
        && s("Class").as_deref() == Some("user")
        && valid_desktop
}
fn portal_capabilities(role: Role, version: u32, mask: u32) -> bool {
    let min = match role {
        Role::Controller => 1,
        Role::Receiver => 2,
    };
    version >= min && (mask & 3) == 3
}
fn portal_ready(role: Role) -> bool {
    let uid = rustix::process::geteuid().as_raw();
    let path = PathBuf::from(format!("/run/user/{uid}/bus"));
    if !owned_socket(&path, uid) {
        return false;
    }
    let address = format!("unix:path={}", path.display());
    let Ok(bus) = gio::DBusConnection::for_address_sync(
        &address,
        gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None,
        gio::Cancellable::NONE,
    ) else {
        return false;
    };
    let (iface, property) = match role {
        Role::Controller => (
            "org.freedesktop.portal.InputCapture",
            "SupportedCapabilities",
        ),
        Role::Receiver => (
            "org.freedesktop.portal.RemoteDesktop",
            "AvailableDeviceTypes",
        ),
    };
    let query = |key| {
        bus.call_sync(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&(iface, key).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            1500,
            gio::Cancellable::NONE,
        )
        .ok()
        .and_then(|v| v.get::<(glib::Variant,)>())
        .and_then(|v| v.0.get::<u32>())
    };
    query("version")
        .zip(query(property))
        .is_some_and(|(v, caps)| portal_capabilities(role, v, caps))
}

struct Guard {
    bus: gio::DBusConnection,
    path: glib::variant::ObjectPath,
    desktop: Desktop,
}
impl Guard {
    fn open(allow_wayland: bool) -> Result<Self, &'static str> {
        let desktop = match std::env::var("XDG_SESSION_TYPE").as_deref() {
            Ok("x11") if std::env::var_os("WAYLAND_DISPLAY").is_none() => {
                Desktop::X11(std::env::var("DISPLAY").map_err(|_| "Unknown local display.")?)
            }
            Ok("wayland") if allow_wayland => Desktop::Wayland(wayland_socket()?),
            Ok("wayland") => {
                return Err(
                    "Wayland requires explicit experimental opt-in and the session-only backend.",
                );
            }
            _ => {
                return Err(
                    "A verified local X11 or explicitly enabled Wayland desktop is required.",
                );
            }
        };
        let bus = gio::DBusConnection::for_address_sync(
            "unix:path=/run/dbus/system_bus_socket",
            gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None,
            gio::Cancellable::NONE,
        )
        .map_err(|_| "Could not verify the local desktop session.")?;
        // Resolve the caller's session; desktop apps launched by the user manager can
        // instead inherit a login session ID. The same ownership/type/lock checks apply.
        let query = |method, args: &glib::Variant| {
            bus.call_sync(
                Some(LOGIN),
                "/org/freedesktop/login1",
                MANAGER,
                method,
                Some(args),
                None,
                gio::DBusCallFlags::NONE,
                1000,
                gio::Cancellable::NONE,
            )
            .ok()
            .and_then(|v| v.get::<(glib::variant::ObjectPath,)>())
            .map(|p| p.0)
        };
        let path = query("GetSessionByPID", &(std::process::id(),).to_variant())
            .or_else(|| {
                std::env::var("XDG_SESSION_ID")
                    .ok()
                    .filter(|s| !s.is_empty() && s.len() <= 64)
                    .and_then(|id| query("GetSession", &(id,).to_variant()))
            })
            .ok_or("No verified local login session.")?;
        let guard = Self { bus, path, desktop };
        if !guard.allowed() {
            return Err("The local desktop must be active, unlocked and owned by you.");
        }
        Ok(guard)
    }
    fn allowed(&self) -> bool {
        if let Desktop::Wayland(path) = &self.desktop
            && wayland_socket().as_ref().ok() != Some(path)
        {
            return false;
        }
        self.bus
            .call_sync(
                Some(LOGIN),
                self.path.as_str(),
                "org.freedesktop.DBus.Properties",
                "GetAll",
                Some(&(SESSION,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                1000,
                gio::Cancellable::NONE,
            )
            .ok()
            .and_then(|v| v.get::<(Properties,)>())
            .is_some_and(|p| {
                allowed_session(&p.0, rustix::process::geteuid().as_raw(), &self.desktop)
            })
    }
}

fn private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(bytes)
}
fn private_dir(path: &Path) -> bool {
    let Ok(m) = fs::symlink_metadata(path) else {
        return false;
    };
    m.is_dir() && m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0
}
fn private_regular(path: &Path) -> bool {
    let Ok(m) = fs::symlink_metadata(path) else {
        return false;
    };
    m.is_file()
        && m.nlink() == 1
        && m.uid() == rustix::process::geteuid().as_raw()
        && m.mode() & 0o077 == 0
        && m.len() > 0
        && m.len() < 65536
}
fn session_dir(path: &Path) -> bool {
    path.parent() == Some(Path::new("/tmp"))
        && path.file_name().and_then(|s| s.to_str()).is_some_and(|s| {
            s.strip_prefix(PREFIX).is_some_and(|suffix| {
                !suffix.is_empty()
                    && suffix.len() <= 32
                    && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
            })
        })
        && private_dir(path)
        && private_dir(&path.join("tls"))
        && private_regular(&path.join("tls/deskflow.pem"))
}
fn isolated<'a>(command: &'a mut Command, dir: &Path) -> &'a mut Command {
    // Preserve only the normal desktop connection environment; never import a
    // standard Deskflow configuration, existing trust database, or restore token.
    let display = std::env::var_os("DISPLAY");
    let authority = std::env::var_os("XAUTHORITY").or_else(|| {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(".Xauthority").into_os_string())
    });
    let bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS");
    let lang = std::env::var_os("LANG");
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env("XDG_RUNTIME_DIR", dir.join("runtime"))
        .env("XDG_SESSION_TYPE", "x11");
    for (name, value) in [
        ("DISPLAY", display),
        ("XAUTHORITY", authority),
        ("DBUS_SESSION_BUS_ADDRESS", bus),
        ("LANG", lang),
    ] {
        if let Some(v) = value {
            command.env(name, v);
        }
    }
    command
}
fn desktop_command<'a>(command: &'a mut Command, dir: &Path, desktop: &Desktop) -> &'a mut Command {
    isolated(command, dir);
    match desktop {
        Desktop::X11(_) => {
            command.env("QT_QPA_PLATFORM", "xcb");
        }
        Desktop::Wayland(socket) => {
            let uid = rustix::process::geteuid().as_raw();
            command
                .env_remove("DISPLAY")
                .env_remove("XAUTHORITY")
                .env("WAYLAND_DISPLAY", &socket.path)
                .env("XDG_SESSION_TYPE", "wayland")
                .env("QT_QPA_PLATFORM", "wayland")
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    format!("unix:path=/run/user/{uid}/bus"),
                );
        }
    }
    command
}
fn bounded(command: &mut Command) -> Result<Vec<u8>, &'static str> {
    let mut out = tempfile::tempfile().map_err(|_| "Could not create temporary output.")?;
    let fd = out
        .try_clone()
        .map_err(|_| "Could not create temporary output.")?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::from(fd))
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Required local executable is unavailable.")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return Err("The local executable returned an error.");
                }
                break;
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The local executable timed out.");
            }
        }
    }
    out.rewind()
        .map_err(|_| "Could not read temporary output.")?;
    let mut bytes = Vec::new();
    out.take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read temporary output.")?;
    if bytes.len() > 65536 {
        return Err("Unexpected local executable output.");
    }
    Ok(bytes)
}
fn verified_version(bytes: &[u8], wayland: bool) -> bool {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.lines().next())
        .is_some_and(|s| {
            if wayland {
                s == "deskflow-core v1.27.0, protocol v1.8; PT_SESSION_ONLY=2"
            } else {
                s == "deskflow-core v1.27.0, protocol v1.8"
            }
        })
}
fn packaged_binary(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|m| {
        m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0 && m.mode() & 0o111 != 0
    })
}
fn check_backend(dir: &Path, desktop: &Desktop) -> Result<(), &'static str> {
    if !packaged_binary(desktop.backend()) {
        return Err(if desktop.is_wayland() {
            "The reviewed session-only Wayland backend is required at /usr/local/bin/deskflow-core-session-only."
        } else {
            "A distribution-installed Deskflow backend is required."
        });
    }
    let mut command = Command::new(desktop.backend());
    isolated(&mut command, dir)
        .env_remove("DISPLAY")
        .env_remove("XAUTHORITY")
        .env("QT_QPA_PLATFORM", "offscreen")
        .arg("--version");
    if !verified_version(&bounded(&mut command)?, desktop.is_wayland()) {
        return Err(
            "Install distribution Deskflow 1.27.0; other versions have not been validated.",
        );
    }
    Ok(())
}
pub struct Identity {
    dir: tempfile::TempDir,
    cookie: String,
    pub fingerprint: String,
    pub wayland: bool,
}
impl Identity {
    pub fn prepare(allow_wayland: bool) -> Result<Self, &'static str> {
        let guard = Guard::open(allow_wayland)?;
        if !packaged_binary(OPENSSL) {
            return Err(
                "Install the optional distribution Deskflow 1.27.0 and OpenSSL packages first.",
            );
        }
        Self::generate(guard.desktop.is_wayland(), |dir| {
            check_backend(dir, &guard.desktop)
        })
    }
    fn generate(
        wayland: bool,
        check: impl FnOnce(&Path) -> Result<(), &'static str>,
    ) -> Result<Self, &'static str> {
        let dir = tempfile::Builder::new()
            .prefix(PREFIX)
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .map_err(|_| "Could not create a private pairing directory.")?;
        let root = dir.path();
        if !private_dir(root) {
            return Err("Could not verify private pairing directory permissions.");
        }
        let cookie = glib::uuid_string_random().to_string();
        private_file(&root.join("session-cookie"), cookie.as_bytes())
            .map_err(|_| "Could not mark the private pairing directory.")?;
        for name in ["tls", "config", "data", "state", "cache", "runtime"] {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(root.join(name))
                .map_err(|_| "Could not create private pairing storage.")?;
        }
        check(root)?;
        // Explicit per-run identity. Generated key stays under a mode-0700 directory.
        let key = root.join("key.pem");
        let cert = root.join("cert.pem");
        let mut command = Command::new(OPENSSL);
        command
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=Linux-PowerToys-session",
                "-keyout",
            ])
            .arg(&key)
            .arg("-out")
            .arg(&cert);
        bounded(&mut command)?;
        let der = bounded(
            Command::new(OPENSSL)
                .args(["x509", "-in"])
                .arg(&cert)
                .args(["-outform", "DER"]),
        )?;
        if der.is_empty() {
            return Err("Could not create pairing certificate.");
        }
        let fingerprint: String = Sha256::digest(der)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if !private_regular(&key) {
            return Err("Could not verify private identity protection.");
        }
        let mut pem = fs::read(&cert).map_err(|_| "Could not read the pairing certificate.")?;
        pem.extend(fs::read(&key).map_err(|_| "Could not read the private pairing identity.")?);
        private_file(&root.join("tls/deskflow.pem"), &pem)
            .map_err(|_| "Could not create the private backend identity.")?;
        fs::remove_file(key).map_err(|_| "Could not remove the intermediate identity.")?;
        fs::remove_file(cert).map_err(|_| "Could not remove the intermediate certificate.")?;
        Ok(Self {
            dir,
            cookie,
            fingerprint,
            wayland,
        })
    }
}
pub struct Running {
    worker: Child,
    input: Option<ChildStdin>,
    // Keep the pairing identity alive until the worker has stopped.
    _identity: Identity,
}
impl Running {
    pub fn start(identity: Identity, pair: &Pair) -> Result<Self, &'static str> {
        let role = pair.role.mode();
        let edge = match pair.edge {
            Edge::Left => "left",
            Edge::Right => "right",
            Edge::Above => "above",
            Edge::Below => "below",
        };
        let executable =
            std::env::current_exe().map_err(|_| "Could not locate the session supervisor.")?;
        let mut worker = Command::new(executable)
            .arg("--mouse-session-worker")
            .arg(identity.dir.path())
            .args([role, edge, &pair.own_name, &pair.peer_name])
            .arg(pair.interface.to_string())
            .arg(pair.peer_address.to_string())
            .arg(&pair.peer_fingerprint)
            .arg(&identity.cookie)
            .arg(if identity.wayland { "wayland" } else { "x11" })
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Could not start the input-sharing supervisor.")?;
        let input = worker.stdin.take();
        Ok(Self {
            worker,
            input,
            _identity: identity,
        })
    }
    pub fn stop(&mut self) {
        self.input.take();
    }
    pub fn waiting(&self) -> bool {
        self.input.is_some()
    }
    pub fn finished(&mut self) -> Option<Result<(), &'static str>> {
        match self.worker.try_wait() {
            Ok(Some(s)) if s.success() => Some(Ok(())),
            Ok(Some(_)) | Err(_) => Some(Err(
                "Session stopped: unsupported or locked desktop, backend unavailable, or backend exited.",
            )),
            Ok(None) => None,
        }
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        // EOF wakes the supervisor even if the whole app crashes. Wait for its
        // bounded graceful shutdown before dropping the private identity.
        self.stop();
        let end = Instant::now() + Duration::from_secs(4);
        while Instant::now() < end {
            if !matches!(self.worker.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        // Do not kill the supervisor: it remains responsible for its backend.
    }
}
fn stop_child(child: &mut Child) {
    if matches!(child.try_wait(), Ok(None)) {
        if let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32) {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        }
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = child.kill();
    }
    let _ = child.wait();
}
fn supervise(dir: &Path, pair: &Pair, wayland: bool) -> Result<(), &'static str> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read(&mut [0u8; 1]);
        let _ = tx.send(());
    });
    let guard = Guard::open(wayland)?;
    if guard.desktop.is_wayland() != wayland {
        return Err("Desktop changed after pairing preparation.");
    }
    if wayland && !portal_ready(pair.role) {
        return Err("The desktop does not advertise the required keyboard and pointer portal.");
    }
    check_backend(dir, &guard.desktop)?;
    private_file(&dir.join("settings.conf"), pair.settings(dir).as_bytes())
        .map_err(|_| "Could not create session settings.")?;
    private_file(&dir.join("layout.conf"), pair.layout().as_bytes())
        .map_err(|_| "Could not create session layout.")?;
    private_file(
        &dir.join("tls").join(pair.role.trust_file()),
        pair.trust().as_bytes(),
    )
    .map_err(|_| "Could not create the explicitly verified peer trust record.")?;

    // The pipe is only a lifetime token: one byte or EOF requests termination.
    if !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
        return Ok(());
    }
    if !guard.allowed() {
        return Err("Desktop is not active and unlocked.");
    }
    let mut command = Command::new(guard.desktop.backend());
    desktop_command(&mut command, dir, &guard.desktop)
        .arg(pair.role.mode())
        .arg("--new-instance")
        .arg("--settings")
        .arg(dir.join("settings.conf"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // A lock signal terminates the session even before LockedHint is updated.
    // The property poll also detects a disappeared logind/session or seat change.
    let locked = Rc::new(Cell::new(false));
    let _lock = guard.bus.subscribe_to_signal(
        Some(LOGIN),
        Some(SESSION),
        Some("Lock"),
        Some(guard.path.as_str()),
        None,
        gio::DBusSignalFlags::NONE,
        {
            let locked = locked.clone();
            move |_| locked.set(true)
        },
    );
    let _sleep = guard.bus.subscribe_to_signal(
        Some(LOGIN),
        Some(MANAGER),
        Some("PrepareForSleep"),
        Some("/org/freedesktop/login1"),
        None,
        gio::DBusSignalFlags::NONE,
        {
            let locked = locked.clone();
            move |signal| {
                if signal.parameters.get::<(bool,)>() != Some((false,)) {
                    locked.set(true);
                }
            }
        },
    );
    let active = || {
        let context = glib::MainContext::default();
        for _ in 0..32 {
            if !context.pending() {
                break;
            }
            context.iteration(false);
        }
        !locked.get() && guard.allowed()
    };
    if !active() {
        return Err("Desktop is not active and unlocked.");
    }
    let child = command
        .spawn()
        .map_err(|_| "Could not launch the verified input-sharing backend.")?;
    run_child(child, rx, SESSION_LIMIT, active)
}
fn run_child(
    mut child: Child,
    stop: mpsc::Receiver<()>,
    duration: Duration,
    mut active: impl FnMut() -> bool,
) -> Result<(), &'static str> {
    let deadline = Instant::now() + duration;
    let result = loop {
        if !matches!(
            stop.recv_timeout(POLL.min(deadline.saturating_duration_since(Instant::now()))),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) || Instant::now() >= deadline
        {
            break Ok(());
        }
        if !active() {
            break Err("Desktop locked, changed, or became unavailable.");
        }
        match child.try_wait() {
            Ok(None) => (),
            _ => break Err("Input-sharing backend exited."),
        }
    };
    stop_child(&mut child);
    result
}
pub fn worker(args: &[std::ffi::OsString]) -> Result<(), &'static str> {
    if args.len() != 12 {
        return Err("Invalid session supervisor request.");
    }
    let dir = PathBuf::from(&args[2]);
    if !session_dir(&dir) {
        return Err("Invalid pairing directory.");
    }
    let text = |i: usize| args[i].to_str().unwrap_or("");
    let marker = dir.join("session-cookie");
    let cookie = text(10);
    if cookie.len() != 36
        || !cookie.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        || !private_regular(&marker)
        || fs::read(&marker).ok().as_deref() != Some(cookie.as_bytes())
    {
        return Err("Invalid pairing directory marker.");
    }
    let role = match text(3) {
        "server" => Role::Controller,
        "client" => Role::Receiver,
        _ => return Err("Invalid role."),
    };
    let edge = match text(4) {
        "left" => Edge::Left,
        "right" => Edge::Right,
        "above" => Edge::Above,
        "below" => Edge::Below,
        _ => return Err("Invalid edge."),
    };
    let pair = Pair::validate(role, edge, text(5), text(6), text(7), text(8), text(9))?;
    let wayland = match text(11) {
        "wayland" => true,
        "x11" => false,
        _ => return Err("Invalid desktop choice."),
    };
    let result = supervise(&dir, &pair, wayland);
    // Clean only the validated private, app-created temporary pairing directory.
    let _ = fs::remove_dir_all(&dir);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn properties() -> Properties {
        Properties::from([
            ("Remote".into(), false.to_variant()),
            ("Active".into(), true.to_variant()),
            ("CanLock".into(), true.to_variant()),
            ("LockedHint".into(), false.to_variant()),
            ("State".into(), "active".to_variant()),
            ("Class".into(), "user".to_variant()),
            ("Type".into(), "x11".to_variant()),
            ("Display".into(), ":42".to_variant()),
            (
                "User".into(),
                (
                    1234u32,
                    glib::variant::ObjectPath::try_from("/user").unwrap(),
                )
                    .to_variant(),
            ),
        ])
    }
    #[test]
    fn desktop_guard_fails_closed() {
        assert!(allowed_session(
            &properties(),
            1234,
            &Desktop::X11(":42".into())
        ));
        assert!(!allowed_session(
            &properties(),
            2222,
            &Desktop::X11(":42".into())
        ));
        assert!(!allowed_session(
            &properties(),
            1234,
            &Desktop::X11(":43".into())
        ));
        for (k, value) in [
            ("LockedHint", true.to_variant()),
            ("Remote", true.to_variant()),
            ("CanLock", false.to_variant()),
            ("Active", false.to_variant()),
            ("Type", "wayland".to_variant()),
            ("Class", "greeter".to_variant()),
            ("State", "closing".to_variant()),
        ] {
            let mut p = properties();
            p.insert(k.into(), value);
            assert!(
                !allowed_session(&p, 1234, &Desktop::X11(":42".into())),
                "{k}"
            );
        }
        let mut p = properties();
        p.remove("LockedHint");
        assert!(!allowed_session(&p, 1234, &Desktop::X11(":42".into())));
    }
    #[test]
    fn temporary_identity_has_exact_public_fingerprint_and_private_storage() {
        let identity = Identity::generate(false, |_| Ok(())).unwrap();
        let root = identity.dir.path().to_owned();
        assert!(session_dir(&root));
        assert!(private_regular(&root.join("session-cookie")));
        assert!(!root.join("key.pem").exists());
        assert!(!root.join("cert.pem").exists());
        let der = bounded(
            Command::new(OPENSSL)
                .args(["x509", "-in"])
                .arg(root.join("tls/deskflow.pem"))
                .args(["-outform", "DER"]),
        )
        .unwrap();
        let expected: String = Sha256::digest(der)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(identity.fingerprint, expected);
        drop(identity);
        assert!(!root.exists());
    }
    #[test]
    fn child_is_reaped_on_stop_lock_and_deadline() {
        let child = || Command::new("/usr/bin/sleep").arg("60").spawn().unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(()).unwrap();
        let c = child();
        let pid = c.id();
        assert!(run_child(c, rx, Duration::from_secs(5), || true).is_ok());
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
        let (_tx, rx) = mpsc::channel();
        let c = child();
        let pid = c.id();
        assert!(run_child(c, rx, Duration::from_secs(5), || false).is_err());
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
        let (_tx, rx) = mpsc::channel();
        let c = child();
        let pid = c.id();
        assert!(run_child(c, rx, Duration::from_millis(10), || true).is_ok());
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
    }
    #[test]
    fn wayland_requires_local_socket_and_both_portal_capabilities() {
        assert!(wayland_name("wayland-0"));
        for name in [
            "../wayland-0",
            "/tmp/wayland-0",
            "wayland-",
            "wayland-0/other",
            "wayland-abc",
        ] {
            assert!(!wayland_name(name));
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wayland-0");
        let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let uid = rustix::process::geteuid().as_raw();
        assert!(owned_socket(&path, uid));
        assert!(!owned_socket(&path, uid.wrapping_add(1)));
        assert!(!owned_socket(dir.path(), uid));
        assert!(portal_capabilities(Role::Controller, 1, 3));
        assert!(portal_capabilities(Role::Receiver, 2, 7));
        assert!(!portal_capabilities(Role::Receiver, 1, 3));
        assert!(!portal_capabilities(Role::Controller, 2, 1));
        assert!(!portal_capabilities(Role::Receiver, 2, 2));
        let mut p = properties();
        p.insert("Type".into(), "wayland".to_variant());
        let meta = fs::symlink_metadata(&path).unwrap();
        let desktop = Desktop::Wayland(WaylandSocket {
            path,
            device: meta.dev(),
            inode: meta.ino(),
        });
        assert!(!allowed_session(&p, 1234, &desktop));
        p.insert(
            "Seat".into(),
            (
                "seat0",
                glib::variant::ObjectPath::try_from("/seat").unwrap(),
            )
                .to_variant(),
        );
        assert!(allowed_session(&p, 1234, &desktop));
        p.insert("LockedHint".into(), true.to_variant());
        assert!(!allowed_session(&p, 1234, &desktop));
    }
    #[test]
    fn exact_backend_version() {
        assert!(verified_version(
            b"deskflow-core v1.27.0, protocol v1.8\n",
            false
        ));
        assert!(!verified_version(
            b"deskflow-core v1.27.0, protocol v1.8\n",
            true
        ));
        assert!(verified_version(
            b"deskflow-core v1.27.0, protocol v1.8; PT_SESSION_ONLY=2\n",
            true
        ));
        assert!(!verified_version(
            b"deskflow-core v1.27.0, protocol v1.8; PT_SESSION_ONLY=2\n",
            false
        ));
        assert!(!verified_version(
            b"deskflow-core v1.27.1, protocol v1.8\n",
            false
        ));
        assert!(!verified_version(
            b"deskflow-core v1.26.0, protocol v1.8\n",
            false
        ));
    }
}
