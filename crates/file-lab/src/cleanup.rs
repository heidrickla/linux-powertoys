//! Read-only cleanup candidates. The GUI may explicitly send individual,
//! revalidated selections to the desktop Trash; this module never deletes.
use crate::{
    CancellationToken, FileLabError,
    filesystem::{Source, absolute_path, descriptor_path, io_error, open_path},
};
use rustix::fs::{FileType, Mode, OFlags, ResolveFlags, fstat, openat2};
use std::{
    fs, io,
    os::fd::OwnedFd,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_SCAN: usize = 20_000;
const MAX_ROWS: usize = 100;

#[derive(Clone, Debug)]
pub struct CleanupCandidate {
    pub path: PathBuf,
    pub logical: u64,
    pub allocated: u64,
    pub age_days: u64,
    source: Source,
    home: PathBuf,
    parent_id: (u64, u64),
}
#[derive(Debug, Default)]
pub struct CleanupReport {
    pub candidates: Vec<CleanupCandidate>,
    pub examined: usize,
    pub skipped: usize,
    pub limited: bool,
    pub hidden: usize,
}
fn refuse(path: &Path) -> FileLabError {
    io_error(
        "inspect cleanup folder",
        path,
        io::Error::other(
            "choose a non-hidden folder under your home, without symlinks, nested mounts or shared writable access",
        ),
    )
}
fn open_folder(home: &Path, folder: &Path) -> Result<(OwnedFd, rustix::fs::Stat), FileLabError> {
    let relative = folder.strip_prefix(home).map_err(|_| refuse(folder))?;
    if relative
        .components()
        .any(|c| !matches!(c,Component::Normal(name) if !name.as_encoded_bytes().starts_with(b".")))
    {
        return Err(refuse(folder));
    }
    let fd = open_path(home, OFlags::DIRECTORY)?;
    let owner = fstat(&fd)
        .map_err(|e| io_error("inspect home", home, e))?
        .st_uid;
    let folder_fd = openat2(
        &fd,
        if relative.as_os_str().is_empty() {
            Path::new(".")
        } else {
            relative
        },
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
    )
    .map_err(|e| io_error("open cleanup folder", folder, e))?;
    let stat = fstat(&folder_fd).map_err(|e| io_error("inspect cleanup folder", folder, e))?;
    if stat.st_uid != owner || stat.st_mode & 0o022 != 0 {
        return Err(refuse(folder));
    }
    Ok((folder_fd, stat))
}
fn file_stat(dir: &OwnedFd, name: &std::ffi::OsStr) -> rustix::io::Result<rustix::fs::Stat> {
    let fd = openat2(
        dir,
        name,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
    )?;
    fstat(&fd)
}
/// Scan only immediate, non-hidden, single-link regular files owned by the
/// home-directory owner. Minimum size is logical bytes, minimum age in days.
/// No recursion, file contents, system folders or nested mounts.
pub fn scan_cleanup(
    home: &Path,
    folder: &Path,
    min_bytes: u64,
    min_days: u64,
    cancel: &CancellationToken,
) -> Result<CleanupReport, FileLabError> {
    cancel.check()?;
    let home = absolute_path(home)?;
    let folder = absolute_path(folder)?;
    let (fd, parent) = open_folder(&home, &folder)?;
    let entries = fs::read_dir(descriptor_path(&fd))
        .map_err(|e| io_error("list cleanup folder", &folder, e))?;
    let mut report = CleanupReport::default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    for entry in entries {
        cancel.check()?;
        if report.examined >= MAX_SCAN {
            report.limited = true;
            break;
        }
        report.examined += 1;
        let Ok(entry) = entry else {
            report.skipped += 1;
            continue;
        };
        let name = entry.file_name();
        if name.as_encoded_bytes().starts_with(b".") {
            report.skipped += 1;
            continue;
        }
        let stat = match file_stat(&fd, &name) {
            Ok(stat) => stat,
            Err(_) => {
                report.skipped += 1;
                continue;
            }
        };
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
            || stat.st_uid != parent.st_uid
            || stat.st_nlink != 1
            || stat.st_dev != parent.st_dev
        {
            report.skipped += 1;
            continue;
        }
        let logical = stat.st_size.max(0) as u64;
        let modified = u64::try_from(stat.st_mtime).unwrap_or(0);
        let age = now.saturating_sub(modified) / 86400;
        if logical < min_bytes || age < min_days {
            continue;
        }
        let path = folder.join(name);
        let source = match Source::snapshot(path.clone()).and_then(|source| {
            source.verify_stat(stat)?;
            Ok(source)
        }) {
            Ok(source) => source,
            Err(_) => {
                report.skipped += 1;
                continue;
            }
        };
        report.candidates.push(CleanupCandidate {
            path,
            logical,
            allocated: (stat.st_blocks.max(0) as u64).saturating_mul(512),
            age_days: age,
            source,
            home: home.clone(),
            parent_id: (parent.st_dev, parent.st_ino),
        });
    }
    report.candidates.sort_by(|a, b| {
        b.allocated
            .cmp(&a.allocated)
            .then(b.logical.cmp(&a.logical))
            .then(a.path.cmp(&b.path))
    });
    report.hidden = report.candidates.len().saturating_sub(MAX_ROWS);
    report.candidates.truncate(MAX_ROWS);
    Ok(report)
}
impl CleanupCandidate {
    /// Revalidate exact inode/version and home/folder restrictions just before
    /// an explicit caller-initiated Trash action. This is not a delete API.
    pub fn verify(&self) -> Result<(), FileLabError> {
        let parent = self.path.parent().ok_or_else(|| refuse(&self.path))?;
        let (fd, stat) = open_folder(&self.home, parent)?;
        if (stat.st_dev, stat.st_ino) != self.parent_id {
            return Err(FileLabError::SourceChanged(self.path.clone()));
        }
        let current = file_stat(&fd, self.path.file_name().unwrap())
            .map_err(|e| io_error("revalidate cleanup file", &self.path, e))?;
        if current.st_uid != stat.st_uid || current.st_nlink != 1 || current.st_dev != stat.st_dev {
            return Err(FileLabError::SourceChanged(self.path.clone()));
        }
        self.source.verify_stat(current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn preview_ignores_hidden_symlinks_hardlinks_and_nested_files() {
        let home = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let dir = home.path().join("Downloads");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join("large"), b"large file").unwrap();
        fs::write(dir.join(".hidden"), b"hidden file").unwrap();
        fs::write(dir.join("hard"), b"hard link").unwrap();
        fs::hard_link(dir.join("hard"), dir.join("alias")).unwrap();
        fs::create_dir(dir.join("nested")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", dir.join("symlink")).unwrap();
        let report = scan_cleanup(home.path(), &dir, 1, 0, &CancellationToken::new()).unwrap();
        assert_eq!(report.candidates.len(), 1);
        let candidate = &report.candidates[0];
        assert_eq!(candidate.path, dir.join("large"));
        assert!(candidate.verify().is_ok());
        fs::write(&candidate.path, b"changed").unwrap();
        assert!(candidate.verify().is_err());
        assert!(
            scan_cleanup(
                home.path(),
                Path::new("/etc"),
                0,
                0,
                &CancellationToken::new()
            )
            .is_err()
        );
        assert!(
            scan_cleanup(
                home.path(),
                &dir.join("..").join(".."),
                0,
                0,
                &CancellationToken::new()
            )
            .is_err()
        );
    }
}
