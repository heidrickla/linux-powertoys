//! Explicit, short-lived sessions with a reviewed, separately installed backend.
use crate::mouse_pair::{Edge, Pair, Role};
use gtk::{gio, glib, prelude::*};
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{Read, Seek, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

const BACKEND: &str = "/usr/bin/deskflow-core";
const OPENSSL: &str = "/usr/bin/openssl";
const PREFIX: &str = "pt-mouse-";
const LOGIN: &str = "org.freedesktop.login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
const SESSION_LIMIT: Duration = Duration::from_secs(30 * 60);
const POLL: Duration = Duration::from_millis(250);
type Properties = HashMap<String, glib::Variant>;

fn allowed_session(p: &Properties, uid: u32, display: &str) -> bool {
    let b = |k| p.get(k).and_then(|v| v.get::<bool>());
    let s = |k| p.get(k).and_then(|v| v.get::<String>());
    let user = p
        .get("User")
        .and_then(|v| v.get::<(u32, glib::variant::ObjectPath)>());
    user.is_some_and(|u| u.0 == uid)
        && b("Remote") == Some(false)
        && b("Active") == Some(true)
        && b("CanLock") == Some(true)
        && b("LockedHint") == Some(false)
        && s("State").as_deref() == Some("active")
        && s("Class").as_deref() == Some("user")
        && s("Type").as_deref() == Some("x11")
        && s("Display").is_some_and(|d| !d.is_empty() && d == display.trim_end_matches(".0"))
}

struct Guard {
    bus: gio::DBusConnection,
    path: glib::variant::ObjectPath,
    display: String,
}
impl Guard {
    fn open() -> Result<Self, &'static str> {
        if std::env::var("XDG_SESSION_TYPE").as_deref() != Ok("x11")
            || std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var_os("DISPLAY").is_none()
        {
            return Err(
                "This backend is enabled only on a local X11 desktop. Wayland is pending a session-only portal backend.",
            );
        }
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
        let display = std::env::var("DISPLAY").map_err(|_| "Unknown local display.")?;
        let guard = Self { bus, path, display };
        if !guard.allowed() {
            return Err("The local desktop must be active, unlocked and owned by you.");
        }
        Ok(guard)
    }
    fn allowed(&self) -> bool {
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
                allowed_session(&p.0, rustix::process::geteuid().as_raw(), &self.display)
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
fn verified_version(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.lines().next())
        .is_some_and(|s| s == "deskflow-core v1.27.0, protocol v1.8")
}
fn packaged_binary(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|m| {
        m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0 && m.mode() & 0o111 != 0
    })
}
fn check_backend(dir: &Path) -> Result<(), &'static str> {
    if !packaged_binary(BACKEND) {
        return Err("A distribution-installed Deskflow backend is required.");
    }
    let mut command = Command::new(BACKEND);
    isolated(&mut command, dir)
        .env_remove("DISPLAY")
        .env_remove("XAUTHORITY")
        .env("QT_QPA_PLATFORM", "offscreen")
        .arg("--version");
    if !verified_version(&bounded(&mut command)?) {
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
}
impl Identity {
    pub fn prepare() -> Result<Self, &'static str> {
        let _ = Guard::open()?;
        if !packaged_binary(BACKEND) || !packaged_binary(OPENSSL) {
            return Err(
                "Install the optional distribution Deskflow 1.27.0 and OpenSSL packages first.",
            );
        }
        Self::generate(check_backend)
    }
    fn generate(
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
fn supervise(dir: &Path, pair: &Pair) -> Result<(), &'static str> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read(&mut [0u8; 1]);
        let _ = tx.send(());
    });
    let guard = Guard::open()?;
    check_backend(dir)?;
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
    let mut command = Command::new(BACKEND);
    isolated(&mut command, dir)
        .env("QT_QPA_PLATFORM", "xcb")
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
    if args.len() != 11 {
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
    let result = supervise(&dir, &pair);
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
        assert!(allowed_session(&properties(), 1234, ":42"));
        assert!(!allowed_session(&properties(), 2222, ":42"));
        assert!(!allowed_session(&properties(), 1234, ":43"));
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
            assert!(!allowed_session(&p, 1234, ":42"), "{k}");
        }
        let mut p = properties();
        p.remove("LockedHint");
        assert!(!allowed_session(&p, 1234, ":42"));
    }
    #[test]
    fn temporary_identity_has_exact_public_fingerprint_and_private_storage() {
        let identity = Identity::generate(|_| Ok(())).unwrap();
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
    fn exact_backend_version() {
        assert!(verified_version(b"deskflow-core v1.27.0, protocol v1.8\n"));
        assert!(!verified_version(b"deskflow-core v1.27.1, protocol v1.8\n"));
        assert!(!verified_version(b"deskflow-core v1.26.0, protocol v1.8\n"));
    }
}
