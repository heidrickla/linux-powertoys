//! Native Linux USB/IP discovery and explicit, authenticated administrator actions.
//! USB/IP itself has no peer authentication or encryption. Network access is
//! limited to a user-selected private IPv4 endpoint or local tunnel.
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const USB: &str = "/sys/bus/usb/devices";
const VHCI: &str = "/sys/devices/platform/vhci_hcd.0";
const MAX_DEVICES: usize = 128;
const MAX_INTERFACES: usize = 64;
const MAX_ATTRIBUTE: u64 = 4096;
const VERSION: u16 = 0x0111;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Peer {
    pub ip: Ipv4Addr,
    pub port: u16,
}
impl Peer {
    pub fn parse(ip: &str, port: &str) -> Result<Self> {
        let ip: Ipv4Addr = ip.trim().parse().map_err(|_| {
            "Enter an explicit private IPv4 address or 127.0.0.1 for a local tunnel.".to_owned()
        })?;
        let [a, b, _, _] = ip.octets();
        // RFC 1918, shared address space used by private overlays, or loopback.
        if !(ip.is_private() || (a == 100 && (64..=127).contains(&b)) || ip == Ipv4Addr::LOCALHOST)
            || ip.octets()[3] == 255
        {
            return Err("Public, broadcast and unsupported addresses are refused.".into());
        }
        let port = port
            .trim()
            .parse::<u16>()
            .map_err(|_| "Enter a TCP port from 1024 to 65535.")?;
        if port < 1024 {
            return Err("Enter a TCP port from 1024 to 65535.".into());
        }
        Ok(Self { ip, port })
    }
    pub fn address(self) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(self.ip, self.port))
    }
}

fn error(context: &str, e: impl std::fmt::Display) -> String {
    format!("{context}: {e}")
}
fn clean(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(160)
        .collect()
}
fn attr(path: &Path) -> io::Result<String> {
    let data = File::open(path)?;
    let mut out = Vec::new();
    data.take(MAX_ATTRIBUTE + 1).read_to_end(&mut out)?;
    if out.len() as u64 > MAX_ATTRIBUTE {
        return Err(io::Error::other("attribute exceeds limit"));
    }
    Ok(String::from_utf8_lossy(&out).trim().to_owned())
}
fn number(path: &Path, radix: u32) -> Option<u32> {
    u32::from_str_radix(&attr(path).ok()?, radix).ok()
}
pub fn busid_valid(id: &str) -> bool {
    if id.is_empty() || id.len() >= 32 {
        return false;
    }
    let Some((bus, hops)) = id.split_once('-') else {
        return false;
    };
    let valid_part = |s: &str| {
        !s.is_empty()
            && s.len() <= 5
            && s.bytes().all(|b| b.is_ascii_digit())
            && s.parse::<u16>().is_ok_and(|n| n != 0)
    };
    valid_part(bus) && hops.split('.').all(valid_part)
}
fn restricted_class(class: u8) -> bool {
    // Avoid moving the host's input, disks, hubs and smart-card readers.
    matches!(class, 0x03 | 0x08 | 0x09 | 0x0b)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalDevice {
    pub id: String,
    pub vendor: u16,
    pub product: u16,
    pub name: String,
    pub driver: String,
    pub eligible: bool,
    pub sharing_status: Option<u32>,
    path: PathBuf,
    inode: u64,
    dev: u64,
    devnum: u32,
}
impl LocalDevice {
    pub fn shared(&self) -> bool {
        self.driver == "usbip-host"
    }
    pub fn same_device(&self, other: &Self) -> bool {
        self.id == other.id
            && self.vendor == other.vendor
            && self.product == other.product
            && self.path == other.path
            && self.inode == other.inode
            && self.dev == other.dev
            && self.devnum == other.devnum
    }
    pub fn description(&self) -> String {
        format!(
            "{}  •  {:04x}:{:04x}  •  {}",
            self.id, self.vendor, self.product, self.name
        )
    }
    pub fn state(&self) -> &'static str {
        if self.shared() {
            match self.sharing_status {
                Some(1) => "Shared / available",
                Some(2) => "Shared / connected",
                Some(3) => "Shared / error",
                _ => "Bound to USB/IP; connection unknown",
            }
        } else if self.eligible {
            "Local peripheral"
        } else {
            "Protected or unknown interface; not shareable"
        }
    }
}

fn local_at(root: &Path, id: &str) -> Option<LocalDevice> {
    if !busid_valid(id) {
        return None;
    }
    let path = root.join(id).canonicalize().ok()?;
    // Imported USB devices cannot be re-exported.
    if path
        .components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with("vhci_hcd."))
    {
        return None;
    }
    let meta = fs::metadata(&path).ok()?;
    let vendor = u16::try_from(number(&path.join("idVendor"), 16)?).ok()?;
    let product = u16::try_from(number(&path.join("idProduct"), 16)?).ok()?;
    let devnum = number(&path.join("devnum"), 10)?;
    let class = u8::try_from(number(&path.join("bDeviceClass"), 16)?).ok()?;
    if class == 9 {
        return None;
    }
    let expected = number(&path.join("bNumInterfaces"), 10).unwrap_or(0);
    let mut classes = Vec::new();
    let prefix = format!("{id}:");
    for e in fs::read_dir(&path).ok()?.take(512).flatten() {
        if e.file_name().to_string_lossy().starts_with(&prefix) {
            let n = number(&e.path().join("bInterfaceClass"), 16)?;
            classes.push(u8::try_from(n).ok()?);
        }
    }
    // Unknown/unconfigured descriptors are fail-closed. USB network devices
    // can change host connectivity, so refuse existing network interfaces too.
    let network = fs::read_dir("/sys/class/net")
        .ok()?
        .take(512)
        .flatten()
        .any(|e| e.path().canonicalize().is_ok_and(|p| p.starts_with(&path)));
    let eligible = expected > 0
        && expected as usize == classes.len()
        && !restricted_class(class)
        && !classes.iter().any(|c| restricted_class(*c))
        && !network;
    let name = clean(&attr(&path.join("product")).unwrap_or_else(|_| "USB device".into()));
    let driver = fs::read_link(path.join("driver"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let sharing_status = number(&path.join("usbip_status"), 10);
    Some(LocalDevice {
        id: id.into(),
        vendor,
        product,
        name,
        driver,
        eligible,
        sharing_status,
        path,
        inode: meta.ino(),
        dev: meta.dev(),
        devnum,
    })
}
pub fn local_devices() -> Result<Vec<LocalDevice>> {
    let entries = fs::read_dir(USB).map_err(|e| error("Read local USB inventory", e))?;
    let mut devices: Vec<_> = entries
        .take(1024)
        .flatten()
        .filter_map(|e| local_at(Path::new(USB), e.file_name().to_str()?))
        .collect();
    devices.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(devices)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteDevice {
    pub id: String,
    pub vendor: u16,
    pub product: u16,
    pub busnum: u16,
    pub devnum: u16,
    pub speed: u32,
    pub eligible: bool,
    class: u8,
    interfaces: Vec<[u8; 3]>,
}
impl RemoteDevice {
    pub fn interfaces_unknown(&self) -> bool {
        self.interfaces.is_empty()
    }
    pub fn devid(&self) -> u32 {
        (u32::from(self.busnum) << 16) | u32::from(self.devnum)
    }
    pub fn description(&self) -> String {
        let speed = match self.speed {
            1 => "1.5 Mb/s",
            2 => "12 Mb/s",
            3 => "480 Mb/s",
            5 => "5 Gb/s",
            6 => "10+ Gb/s",
            _ => "Speed unknown",
        };
        format!(
            "{}  •  {:04x}:{:04x}  •  {speed}",
            self.id, self.vendor, self.product
        )
    }
}

fn parse_catalog(mut read: impl FnMut(&mut [u8]) -> io::Result<()>) -> Result<Vec<RemoteDevice>> {
    let mut header = [0_u8; 12];
    read(&mut header).map_err(|e| error("Read USB/IP reply", e))?;
    if u16::from_be_bytes([header[0], header[1]]) != VERSION
        || u16::from_be_bytes([header[2], header[3]]) != 0x0005
        || header[4..8] != [0; 4]
    {
        return Err("USB/IP server returned an incompatible or unsuccessful reply.".into());
    }
    let count = u32::from_be_bytes(header[8..12].try_into().unwrap()) as usize;
    if count > MAX_DEVICES {
        return Err("Remote device count exceeds the supported limit.".into());
    }
    let mut devices = Vec::with_capacity(count);
    let mut ids = BTreeSet::new();
    for _ in 0..count {
        let mut raw = [0_u8; 312];
        read(&mut raw).map_err(|e| error("Read USB/IP device", e))?;
        let end = raw[256..288]
            .iter()
            .position(|b| *b == 0)
            .ok_or("Remote bus ID is not terminated.")?;
        let id =
            std::str::from_utf8(&raw[256..256 + end]).map_err(|_| "Remote bus ID is invalid.")?;
        if !busid_valid(id) || !ids.insert(id.to_owned()) {
            return Err("Remote catalog contains an invalid or duplicate bus ID.".into());
        }
        let busnum = u16::try_from(u32::from_be_bytes(raw[288..292].try_into().unwrap()))
            .map_err(|_| "Remote bus number is invalid.")?;
        let devnum = u16::try_from(u32::from_be_bytes(raw[292..296].try_into().unwrap()))
            .map_err(|_| "Remote device number is invalid.")?;
        if busnum == 0
            || devnum == 0
            || id.split_once('-').and_then(|(v, _)| v.parse::<u16>().ok()) != Some(busnum)
        {
            return Err("Remote device identity is inconsistent.".into());
        }
        let speed = u32::from_be_bytes(raw[296..300].try_into().unwrap());
        let vendor = u16::from_be_bytes(raw[300..302].try_into().unwrap());
        let product = u16::from_be_bytes(raw[302..304].try_into().unwrap());
        let class = raw[306];
        let n = usize::from(raw[311]);
        if n > MAX_INTERFACES {
            return Err("Remote interface count exceeds the supported limit.".into());
        }
        let mut interfaces = Vec::with_capacity(n);
        for _ in 0..n {
            let mut iface = [0_u8; 4];
            read(&mut iface).map_err(|e| error("Read USB/IP interface", e))?;
            interfaces.push([iface[0], iface[1], iface[2]]);
        }
        let eligible =
            !restricted_class(class) && !interfaces.iter().any(|i| restricted_class(i[0]));
        devices.push(RemoteDevice {
            id: id.into(),
            vendor,
            product,
            busnum,
            devnum,
            speed,
            eligible,
            class,
            interfaces,
        });
    }
    Ok(devices)
}
pub fn catalog(peer: Peer) -> Result<Vec<RemoteDevice>> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut stream = TcpStream::connect_timeout(&peer.address(), Duration::from_secs(3))
        .map_err(|e| error("Connect to USB/IP server", e))?;
    stream
        .set_write_timeout(Some(Duration::from_secs(1)))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(&[0x01, 0x11, 0x80, 0x05, 0, 0, 0, 0])
        .map_err(|e| error("Request device list", e))?;
    parse_catalog(|mut buf| {
        while !buf.is_empty() {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
                .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "catalog deadline"))?;
            stream.set_read_timeout(Some(remaining))?;
            let n = stream.read(buf)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            buf = &mut buf[n..];
        }
        Ok(())
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Port {
    pub number: u16,
    pub status: u8,
    pub speed: u32,
    pub devid: u32,
    local: String,
    socket: String,
}
impl Port {
    pub fn description(&self) -> String {
        let state = match self.status {
            5 => "Enumerating",
            6 => "Attached",
            7 => "Error",
            _ => "Unknown",
        };
        format!(
            "Port {}  •  {state}  •  local {}  •  remote {:08x}",
            self.number,
            if self.local.is_empty() {
                "unassigned"
            } else {
                &self.local
            },
            self.devid
        )
    }
}
fn parse_ports(text: &str) -> Result<Vec<Port>> {
    let mut lines = text.lines();
    let header = lines
        .next()
        .ok_or("Missing virtual host controller status.")?;
    if !header.starts_with("hub") || !header.contains("local_busid") {
        return Err("Unrecognized virtual host controller status format.".into());
    }
    let mut rows = Vec::new();
    let mut ids = BTreeSet::new();
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let f: Vec<_> = line.split_whitespace().collect();
        if f.len() < 6 || f.len() > 7 || !matches!(f[0], "hs" | "ss") || rows.len() >= 1024 {
            return Err("Malformed virtual host controller row.".into());
        }
        let number = f[1].parse::<u16>().map_err(|_| "Invalid USB/IP port.")?;
        let status = f[2]
            .parse::<u8>()
            .map_err(|_| "Invalid USB/IP port status.")?;
        let speed = f[3].parse::<u32>().map_err(|_| "Invalid USB/IP speed.")?;
        let devid = u32::from_str_radix(f[4], 16).map_err(|_| "Invalid USB/IP device ID.")?;
        if !ids.insert(number)
            || !(4..=7).contains(&status)
            || f[5].len() > 32
            || !f[5].bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err("Unrecognized USB/IP port identity or state.".into());
        }
        let local = f.get(6).copied().unwrap_or("");
        if !local.is_empty() && local != "0-0" && !busid_valid(local) {
            return Err("Unrecognized local USB bus ID.".into());
        }
        rows.push(Port {
            number,
            status,
            speed,
            devid,
            local: local.into(),
            socket: f[5].into(),
        });
    }
    Ok(rows)
}
fn read_ports_at(dir: &Path) -> Result<Vec<Port>> {
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    let entries =
        fs::read_dir(dir).map_err(|e| error("Read virtual controller (load vhci_hcd)", e))?;
    let mut status_files = 0;
    for entry in entries.take(1024).flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name != "status"
            && !(name.starts_with("status.") && name[7..].bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        status_files += 1;
        let file = File::open(entry.path()).map_err(|e| error("Read controller status", e))?;
        let mut data = String::new();
        file.take(256 * 1024 + 1)
            .read_to_string(&mut data)
            .map_err(|e| error("Read controller status", e))?;
        if data.len() > 256 * 1024 {
            return Err("Controller status exceeds limit.".into());
        }
        for p in parse_ports(&data)? {
            if !seen.insert(p.number) {
                return Err("Duplicate virtual port; refresh unavailable.".into());
            }
            rows.push(p);
        }
    }
    if status_files == 0 {
        return Err("No virtual host controller status; load vhci_hcd.".into());
    }
    rows.sort_by_key(|p| p.number);
    Ok(rows)
}
pub fn ports() -> Result<Vec<Port>> {
    read_ports_at(Path::new(VHCI))
}
pub fn host_loaded() -> bool {
    Path::new("/sys/bus/usb/drivers/usbip-host").is_dir()
}
pub fn client_loaded() -> bool {
    Path::new(VHCI).is_dir()
}

fn trusted(path: &str) -> Option<PathBuf> {
    let original = PathBuf::from(path);
    if !original.is_absolute() {
        return None;
    }
    let resolved = original.canonicalize().ok()?;
    // Verify original and resolved ancestors. Keep the original invocation
    // name: distro multi-call binaries such as modprobe rely on argv[0].
    for p in original.ancestors().chain(resolved.ancestors()) {
        let link = fs::symlink_metadata(p).ok()?;
        let m = fs::metadata(p).ok()?;
        if link.uid() != 0 || m.uid() != 0 || m.mode() & 0o022 != 0 {
            return None;
        }
    }
    let m = fs::metadata(&resolved).ok()?;
    (m.is_file() && m.mode() & 0o111 != 0).then_some(original)
}
fn program(names: &[&str]) -> Result<PathBuf> {
    names.iter().find_map(|p| trusted(p)).ok_or_else(|| {
        format!(
            "Trusted system executable unavailable: {}",
            names.join(" or ")
        )
    })
}
pub fn tools_available() -> bool {
    program(&["/usr/bin/usbip", "/usr/sbin/usbip"]).is_ok()
        && program(&["/usr/bin/pkexec"]).is_ok()
        && program(&["/usr/bin/timeout"]).is_ok()
}
// The only root operation is an individual PolicyKit-authorized native tool
// invocation. No command shell, arbitrary arguments, broad policy or service
// installation. The timeout runs under the same authorization to bound
// a potentially stalled native operation; a timeout may still change state.
fn admin(path: PathBuf, args: &[String]) -> Result<()> {
    let pkexec = program(&["/usr/bin/pkexec"])?;
    let timeout = program(&["/usr/bin/timeout"])?;
    let status = Command::new(pkexec)
        .arg(timeout)
        .args(["--kill-after=2s", "--", "30s"])
        .arg(path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| error("Start administrator authorization", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "Administrator command ended with {status}. Authorization may have been cancelled or the operation may have partly succeeded; refresh the actual device state."
        ))
    }
}
fn native(args: &[String]) -> Result<()> {
    admin(program(&["/usr/bin/usbip", "/usr/sbin/usbip"])?, args)
}
pub fn load_host() -> Result<()> {
    load_module("usbip_host", host_loaded)
}
pub fn load_client() -> Result<()> {
    load_module("vhci_hcd", client_loaded)
}
fn load_module(module: &str, check: fn() -> bool) -> Result<()> {
    if check() {
        return Ok(());
    }
    admin(
        program(&["/usr/sbin/modprobe", "/sbin/modprobe"])?,
        &[module.into()],
    )?;
    if check() {
        Ok(())
    } else {
        Err("Module command completed but the expected kernel interface is not present.".into())
    }
}
fn fresh_local(selected: &LocalDevice) -> Result<LocalDevice> {
    let current = local_at(Path::new(USB), &selected.id)
        .ok_or("Device disappeared; refresh and select again.")?;
    if !selected.same_device(&current) || selected.driver != current.driver {
        return Err("The selected USB device or its driver changed; refresh first.".into());
    }
    Ok(current)
}
pub fn share(selected: &LocalDevice) -> Result<()> {
    let current = fresh_local(selected)?;
    if !host_loaded() || current.shared() || !current.eligible {
        return Err("Device is not eligible to share, or the host driver is not loaded.".into());
    }
    native(&["bind".into(), "--busid".into(), current.id.clone()])?;
    let after = local_at(Path::new(USB), &current.id)
        .ok_or("USB device disappeared after bind; refresh.")?;
    if current.same_device(&after) && after.shared() {
        Ok(())
    } else {
        Err(
            "Bind command returned success but the intended device is not verified as shared."
                .into(),
        )
    }
}
pub fn unshare(selected: &LocalDevice) -> Result<()> {
    let current = fresh_local(selected)?;
    if !current.shared() {
        return Err("Device is not bound to USB/IP; refresh.".into());
    }
    native(&["unbind".into(), "--busid".into(), current.id.clone()])?;
    let after = local_at(Path::new(USB), &current.id)
        .ok_or("USB device disappeared after unbind; refresh.")?;
    if current.same_device(&after) && !after.shared() {
        Ok(())
    } else {
        Err(
            "Unbind command returned success but the intended device is not verified as returned."
                .into(),
        )
    }
}
pub fn attach(peer: Peer, selected: &RemoteDevice, verified_at_sender: bool) -> Result<u16> {
    if !client_loaded()
        || !selected.eligible
        || (selected.interfaces_unknown() && !verified_at_sender)
    {
        return Err("The receiver driver is not loaded, the device class is protected, or the unreported interfaces were not verified at the sender.".into());
    }
    let before = ports()?;
    let current = catalog(peer)?;
    if !current.contains(selected) {
        return Err(
            "The remote device changed or is no longer offered; refresh the catalog.".into(),
        );
    }
    native(&[
        "--tcp-port".into(),
        peer.port.to_string(),
        "attach".into(),
        "--remote".into(),
        peer.ip.to_string(),
        "--busid".into(),
        selected.id.clone(),
    ])?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let after = ports()?;
        let new: Vec<_> = after
            .iter()
            .filter(|p| {
                p.status == 6
                    && p.devid == selected.devid()
                    && !before
                        .iter()
                        .any(|old| old.number == p.number && old.status != 4)
            })
            .collect();
        if new.len() == 1 {
            let p = new[0];
            // Actual enumerated descriptor readback, not merely native command success.
            if busid_valid(&p.local)
                && number(&Path::new(USB).join(&p.local).join("idVendor"), 16)
                    == Some(u32::from(selected.vendor))
                && number(&Path::new(USB).join(&p.local).join("idProduct"), 16)
                    == Some(u32::from(selected.product))
            {
                return Ok(p.number);
            }
        }
        if Instant::now() >= deadline {
            return Err("Attach returned success, but the intended new port could not be verified. Refresh attached devices.".into());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}
pub fn detachable(p: &Port) -> bool {
    if !matches!(p.status, 6 | 7) {
        return false;
    }
    if !busid_valid(&p.local) {
        return p.status == 7 && (p.local.is_empty() || p.local == "0-0");
    }
    let path = Path::new(USB).join(&p.local);
    // Storage imported by another tool is not detached by this app.
    let Some(class) = number(&path.join("bDeviceClass"), 16) else {
        return false;
    };
    if class == 8 {
        return false;
    }
    let Ok(entries) = fs::read_dir(&path) else {
        return false;
    };
    let Some(expected) = number(&path.join("bNumInterfaces"), 10) else {
        return false;
    };
    let prefix = format!("{}:", p.local);
    let interfaces: Vec<_> = entries
        .take(512)
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .collect();
    expected > 0
        && interfaces.len() == expected as usize
        && !interfaces
            .iter()
            .any(|e| number(&e.path().join("bInterfaceClass"), 16).is_none_or(|c| c == 8))
}
fn wait_for_empty_port(
    selected: &Port,
    mut read: impl FnMut() -> Result<Vec<Port>>,
    timeout: Duration,
    interval: Duration,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        let snapshot = read()?;
        let current = snapshot
            .iter()
            .find(|p| p.number == selected.number)
            .ok_or("Virtual port disappeared during detach; refresh actual state.")?;
        if current.status == 4 {
            return Ok(());
        }
        // Do not confuse an unrelated reattachment on the same port with
        // completion of this request. Transient teardown can clear identifiers.
        if (current.devid != 0 && current.devid != selected.devid)
            || (current.socket.bytes().any(|b| b != b'0') && current.socket != selected.socket)
        {
            return Err(
                "Virtual port changed or was reused during detach; refresh actual state.".into(),
            );
        }
        let Some(remaining) = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
        else {
            return Err("Detach command completed but the port did not become empty before the readback deadline. Refresh actual state.".into());
        };
        std::thread::sleep(remaining.min(interval));
    }
}
pub fn detach(selected: &Port) -> Result<()> {
    let fresh = ports()?;
    if !fresh.contains(selected) || !detachable(selected) {
        return Err(
            "The port changed or cannot be safely detached by this tool; refresh first.".into(),
        );
    }
    native(&[
        "detach".into(),
        "--port".into(),
        selected.number.to_string(),
    ])?;
    // usbip detach queues a kernel event; the sysfs port can still be
    // occupied when the userspace command exits. Verify asynchronous teardown.
    wait_for_empty_port(
        selected,
        ports,
        Duration::from_secs(5),
        Duration::from_millis(150),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn rejects_option_injection_and_nonphysical_bus_ids() {
        for x in [
            "-1",
            "--help",
            "1-",
            "0-1",
            "1-0",
            "usb1",
            "1-1:1.0",
            "1-1/../../x",
            "1-1\n",
            "1-1..2",
            "1-65536",
        ] {
            assert!(!busid_valid(x), "{x}");
        }
        for x in ["1-1", "1-1.2", "12-2.3.4"] {
            assert!(busid_valid(x));
        }
    }
    #[test]
    fn endpoint_is_explicit_and_private() {
        for x in [
            "8.8.8.8",
            "localhost",
            "127.0.0.2",
            "0.0.0.0",
            "169.254.1.2",
            "192.168.0.255",
            "::1",
        ] {
            assert!(Peer::parse(x, "3240").is_err(), "{x}");
        }
        for x in [
            "192.168.1.2",
            "10.0.0.2",
            "172.31.0.1",
            "100.64.5.2",
            "127.0.0.1",
        ] {
            assert!(Peer::parse(x, "3240").is_ok());
        }
        assert!(Peer::parse("10.0.0.2", "--help").is_err());
        assert!(Peer::parse("10.0.0.2", "0").is_err());
    }
    fn packet(class: u8) -> Vec<u8> {
        let mut bytes = vec![1, 0x11, 0, 5, 0, 0, 0, 0, 0, 0, 0, 1];
        let mut d = [0_u8; 312];
        d[256..259].copy_from_slice(b"1-2");
        d[288..292].copy_from_slice(&1_u32.to_be_bytes());
        d[292..296].copy_from_slice(&4_u32.to_be_bytes());
        d[296..300].copy_from_slice(&3_u32.to_be_bytes());
        d[300..302].copy_from_slice(&0x0403_u16.to_be_bytes());
        d[302..304].copy_from_slice(&0x6001_u16.to_be_bytes());
        d[311] = 1;
        bytes.extend(d);
        bytes.extend([class, 0, 0, 0]);
        bytes
    }
    fn parse(b: &[u8]) -> Result<Vec<RemoteDevice>> {
        let mut c = Cursor::new(b);
        parse_catalog(|buf| c.read_exact(buf))
    }
    #[test]
    fn catalog_parses_and_filters_real_wire_fields() {
        let b = packet(0xff);
        let r = parse(&b).unwrap();
        assert_eq!(r[0].id, "1-2");
        assert_eq!(r[0].vendor, 0x0403);
        assert_eq!(r[0].devid(), 0x10004);
        assert!(r[0].eligible);
        for c in [3, 8, 9, 0xb] {
            assert!(!parse(&packet(c)).unwrap()[0].eligible);
        }
        for n in 0..b.len() {
            assert!(parse(&b[..n]).is_err());
        }
        let mut excess = b.clone();
        excess[8..12].copy_from_slice(&129_u32.to_be_bytes());
        assert!(parse(&excess).is_err());
        let mut invalid = b;
        invalid[12 + 256] = b'-';
        assert!(parse(&invalid).is_err());
    }
    #[test]
    fn virtual_ports_require_unique_explicit_kernel_state() {
        let data = "hub port sta spd dev sockfd local_busid\nhs 0000 004 000 00000000 0000000000000000 0-0\nss 0001 006 005 00010004 0000000011111111 2-1\n";
        let p = parse_ports(data).unwrap();
        assert_eq!(p[0].status, 4);
        assert_eq!(p[1].devid, 0x10004);
        assert_eq!(p[1].local, "2-1");
        assert!(
            parse_ports(&format!(
                "{data}ss 0001 006 005 00010004 0000000011111111 2-1\n"
            ))
            .is_err()
        );
        assert!(parse_ports("bad\nhs 0 4 0 0 0 0-0").is_err());
    }
    #[test]
    fn catalog_round_trips_real_loopback_socket() {
        use std::net::TcpListener;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut req = [0; 8];
            c.read_exact(&mut req).unwrap();
            assert_eq!(req, [1, 0x11, 0x80, 5, 0, 0, 0, 0]);
            let packet = packet(0xff);
            for part in packet.chunks(7) {
                c.write_all(part).unwrap();
            }
        });
        let peer = Peer::parse("127.0.0.1", &port.to_string()).unwrap();
        let found = catalog(peer).unwrap();
        assert_eq!(found[0].id, "1-2");
        t.join().unwrap();
    }
    #[test]
    fn unconfigured_export_can_have_no_interface_descriptors() {
        let mut b = packet(0xff);
        b[12 + 311] = 0;
        b.truncate(12 + 312);
        let d = parse(&b).unwrap();
        assert!(d[0].eligible);
        assert!(d[0].interfaces_unknown());
        b[12 + 306] = 8;
        let d = parse(&b).unwrap();
        assert!(!d[0].eligible);
    }
    #[test]
    fn local_inventory_requires_complete_interfaces_and_tracks_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("1-2");
        fs::create_dir(&d).unwrap();
        for (name, value) in [
            ("idVendor", "0403"),
            ("idProduct", "6001"),
            ("devnum", "3"),
            ("bDeviceClass", "00"),
            ("bNumInterfaces", "1"),
            ("product", "Synthetic serial"),
        ] {
            fs::write(d.join(name), value).unwrap();
        }
        let iface = d.join("1-2:1.0");
        fs::create_dir(&iface).unwrap();
        fs::write(iface.join("bInterfaceClass"), "ff").unwrap();
        let original = local_at(tmp.path(), "1-2").unwrap();
        assert!(original.eligible);
        assert!(!original.shared());
        fs::write(iface.join("bInterfaceClass"), "03").unwrap();
        assert!(!local_at(tmp.path(), "1-2").unwrap().eligible);
        fs::write(iface.join("bInterfaceClass"), "08").unwrap();
        assert!(!local_at(tmp.path(), "1-2").unwrap().eligible);
        fs::write(iface.join("bInterfaceClass"), "ff").unwrap();
        fs::write(d.join("bNumInterfaces"), "2").unwrap();
        assert!(!local_at(tmp.path(), "1-2").unwrap().eligible);
        fs::write(d.join("bNumInterfaces"), "1").unwrap();
        std::os::unix::fs::symlink("../drivers/usbip-host", d.join("driver")).unwrap();
        fs::write(d.join("usbip_status"), "2").unwrap();
        let bound = local_at(tmp.path(), "1-2").unwrap();
        assert!(bound.shared());
        assert!(original.same_device(&bound));
        assert_eq!(bound.state(), "Shared / connected");
        fs::write(d.join("devnum"), "4").unwrap();
        assert!(!original.same_device(&local_at(tmp.path(), "1-2").unwrap()));
    }
    #[test]
    fn status_files_aggregate_without_duplicate_ports() {
        let tmp = tempfile::tempdir().unwrap();
        let header = "hub port sta spd dev sockfd local_busid\n";
        fs::write(
            tmp.path().join("status"),
            format!("{header}hs 0000 004 000 00000000 000000 0-0\n"),
        )
        .unwrap();
        fs::write(
            tmp.path().join("status.1"),
            format!("{header}ss 0001 006 005 00010004 000003 2-1\n"),
        )
        .unwrap();
        let p = read_ports_at(tmp.path()).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].number, 1);
        fs::write(
            tmp.path().join("status.1"),
            format!("{header}ss 0000 006 005 00010004 000003 2-1\n"),
        )
        .unwrap();
        assert!(read_ports_at(tmp.path()).is_err());
    }
    #[test]
    fn detach_readback_waits_for_async_kernel_teardown_and_rejects_reuse() {
        let selected = Port {
            number: 0,
            status: 6,
            speed: 2,
            devid: 0x10003,
            local: "3-1".into(),
            socket: "000003".into(),
        };
        let mut empty = selected.clone();
        empty.status = 4;
        empty.devid = 0;
        empty.socket = "000000".into();
        empty.local = "0-0".into();
        let mut calls = 0;
        assert!(
            wait_for_empty_port(
                &selected,
                || {
                    calls += 1;
                    Ok(vec![if calls < 3 {
                        selected.clone()
                    } else {
                        empty.clone()
                    }])
                },
                Duration::from_secs(1),
                Duration::from_millis(1)
            )
            .is_ok()
        );
        assert_eq!(calls, 3);
        assert!(
            wait_for_empty_port(
                &selected,
                || Ok(vec![selected.clone()]),
                Duration::ZERO,
                Duration::ZERO
            )
            .is_err()
        );
        let mut reused = selected.clone();
        reused.devid = 0x10004;
        reused.socket = "000004".into();
        let mut calls = 0;
        assert!(
            wait_for_empty_port(
                &selected,
                || {
                    calls += 1;
                    Ok(vec![reused.clone()])
                },
                Duration::from_secs(1),
                Duration::ZERO
            )
            .is_err()
        );
        assert_eq!(calls, 1);
    }
}
