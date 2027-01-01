//! Inspect visible open file descriptors without opening the selected file's contents.
use crate::{
    CancellationToken, FileLabError,
    filesystem::{absolute_path, io_error, open_path},
};
use rustix::fs::{FileType, OFlags, fstat};
use std::{
    fs,
    io::{ErrorKind, Read},
    os::unix::fs::MetadataExt,
    path::Path,
};

const MAX_FDS: usize = 200_000;
const MAX_PROCESSES: usize = 32_768;
const MAX_MATCHES: usize = 500;
#[derive(Debug, Default)]
pub struct HolderReport {
    pub holders: Vec<Holder>,
    pub locks: Vec<KernelLock>,
    pub locks_unavailable: bool,
    pub inaccessible: usize,
    pub examined: usize,
    pub limited: bool,
}
#[derive(Debug)]
pub struct Holder {
    pub pid: u32,
    pub name: String,
    pub handles: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct KernelLock {
    pub pid: Option<u32>,
    pub kind: String,
    pub access: String,
    pub waiting: bool,
}

fn matching_lock(line: &str, device: u64, inode: u64) -> Option<KernelLock> {
    let mut parts = line.split_whitespace();
    parts.next()?; // record number
    let first = parts.next()?;
    let waiting = first == "->";
    let kind = if waiting { parts.next()? } else { first };
    if !matches!(kind, "POSIX" | "FLOCK" | "OFDLCK" | "LEASE") {
        return None;
    }
    parts.next()?; // ADVISORY, MANDATORY or lease state
    let access = parts.next()?;
    if !matches!(access, "READ" | "WRITE") {
        return None;
    }
    let pid = parts.next()?.parse::<i64>().ok()?;
    let mut identity = parts.next()?.split(':');
    let major = u32::from_str_radix(identity.next()?, 16).ok()?;
    let minor = u32::from_str_radix(identity.next()?, 16).ok()?;
    let entry_inode = identity.next()?.parse::<u64>().ok()?;
    if identity.next().is_some()
        || entry_inode != inode
        || major != rustix::fs::major(device)
        || minor != rustix::fs::minor(device)
    {
        return None;
    }
    Some(KernelLock {
        pid: u32::try_from(pid).ok(),
        kind: kind.into(),
        access: access.into(),
        waiting,
    })
}

/// Report exact inode/device matches in the visible Linux /proc namespace. This
/// finds open handles, not necessarily locks. Directory selection matches the
/// directory itself, not its descendants. Inaccessible processes may hold files.
/// No file contents, command arguments, environment or credentials are read.
pub fn find_holders(path: &Path, cancel: &CancellationToken) -> Result<HolderReport, FileLabError> {
    cancel.check()?;
    let path = absolute_path(path)?;
    let fd = open_path(&path, OFlags::empty())?;
    let stat = fstat(&fd).map_err(|e| io_error("inspect selected object", &path, e))?;
    let kind = FileType::from_raw_mode(stat.st_mode);
    if !matches!(kind, FileType::RegularFile | FileType::Directory) {
        return Err(FileLabError::NotRegularFile(path));
    }
    let mut report = HolderReport::default();
    let proc = Path::new("/proc");
    let entries = fs::read_dir(proc).map_err(|e| io_error("inspect processes", proc, e))?;
    let mut processes = 0;
    'process: for entry in entries {
        cancel.check()?;
        let Ok(entry) = entry else {
            report.inaccessible += 1;
            continue;
        };
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        // Do not count the descriptor we opened to keep the selection identity stable.
        let own_fd = if pid == std::process::id() {
            Some(std::os::fd::AsRawFd::as_raw_fd(&fd).to_string())
        } else {
            None
        };
        processes += 1;
        if processes > MAX_PROCESSES || report.holders.len() >= MAX_MATCHES {
            report.limited = true;
            break;
        }
        let dir = entry.path();
        let handles = match fs::read_dir(dir.join("fd")) {
            Ok(handles) => handles,
            Err(e) => {
                if e.kind() != ErrorKind::NotFound {
                    report.inaccessible += 1;
                }
                continue;
            }
        };
        let mut count = 0;
        let mut unavailable = false;
        for handle in handles {
            cancel.check()?;
            if report.examined >= MAX_FDS {
                report.limited = true;
                break 'process;
            }
            report.examined += 1;
            let Ok(handle) = handle else {
                unavailable = true;
                continue;
            };
            if own_fd
                .as_deref()
                .is_some_and(|own| handle.file_name() == own)
            {
                continue;
            }
            match fs::metadata(handle.path()) {
                Ok(m) if m.dev() == stat.st_dev as u64 && m.ino() == stat.st_ino as u64 => {
                    count += 1
                }
                Ok(_) => (),
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                Err(_) => unavailable = true,
            }
        }
        if unavailable {
            report.inaccessible += 1;
        }
        if count > 0 {
            let mut raw = Vec::new();
            let name = fs::File::open(dir.join("comm"))
                .and_then(|file| file.take(256).read_to_end(&mut raw))
                .map(|_| {
                    String::from_utf8_lossy(&raw)
                        .trim_end_matches('\n')
                        .replace(char::is_control, "�")
                })
                .unwrap_or_else(|_| "(name unavailable)".into());
            report.holders.push(Holder {
                pid,
                name,
                handles: count,
            });
        }
    }
    report.holders.sort_by_key(|h| h.pid);
    cancel.check()?;
    let mut locks = String::new();
    const LOCK_LIMIT: u64 = 8 * 1024 * 1024;
    match fs::File::open("/proc/locks")
        .and_then(|file| file.take(LOCK_LIMIT + 1).read_to_string(&mut locks))
    {
        Ok(_) if locks.len() as u64 <= LOCK_LIMIT => {
            for line in locks.lines() {
                cancel.check()?;
                if let Some(lock) = matching_lock(line, stat.st_dev as u64, stat.st_ino as u64) {
                    if report.locks.len() == MAX_MATCHES {
                        report.limited = true;
                        break;
                    }
                    report.locks.push(lock);
                }
            }
        }
        _ => report.locks_unavailable = true,
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_same_inode_in_subprocess_and_not_same_name() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        let alias = dir.path().join("alias");
        fs::write(&file, b"fixture").unwrap();
        fs::hard_link(&file, &alias).unwrap();
        let held = fs::File::open(&alias).unwrap();
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .stdin(std::process::Stdio::from(held))
            .spawn()
            .unwrap();
        let pid = child.id();
        let report = find_holders(&file, &CancellationToken::new());
        let _ = child.kill();
        child.wait().unwrap();
        assert!(
            report
                .unwrap()
                .holders
                .iter()
                .any(|h| h.pid == pid && h.handles >= 1)
        );
        let other = tempfile::tempdir().unwrap();
        let same_name = other.path().join("file");
        fs::write(&same_name, b"fixture").unwrap();
        let _unrelated = fs::File::open(same_name).unwrap();
        let report = find_holders(&file, &CancellationToken::new()).unwrap();
        assert!(!report.holders.iter().any(|h| h.pid == std::process::id()));
    }
    #[test]
    fn kernel_lock_parser_matches_exact_identity_and_waiters() {
        let device = rustix::fs::makedev(0x103, 7);
        let held =
            matching_lock("1: POSIX ADVISORY WRITE 55 103:07:812 0 EOF", device, 812).unwrap();
        assert_eq!(held.pid, Some(55));
        assert!(!held.waiting);
        let waiter = matching_lock(
            "2: -> OFDLCK ADVISORY READ -1 103:07:812 0 EOF",
            device,
            812,
        )
        .unwrap();
        assert_eq!(waiter.pid, None);
        assert!(waiter.waiting);
        assert!(
            matching_lock("1: POSIX ADVISORY WRITE 55 103:08:812 0 EOF", device, 812).is_none()
        );
        assert!(
            matching_lock("1: POSIX ADVISORY WRITE 55 103:07:813 0 EOF", device, 812).is_none()
        );
    }
    #[test]
    fn cancelled_or_symlink_selection_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        assert!(find_holders(&link, &CancellationToken::new()).is_err());
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(matches!(
            find_holders(dir.path(), &cancel),
            Err(FileLabError::Cancelled)
        ));
    }
}
