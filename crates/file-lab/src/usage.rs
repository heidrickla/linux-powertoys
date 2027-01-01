//! Read-only bounded directory usage. Never opens file contents or follows links.
use crate::{
    CancellationToken, FileLabError,
    filesystem::{absolute_path, io_error, open_path},
};
use rustix::fs::{Dir, FileType, Mode, OFlags, ResolveFlags, fstat, openat2};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    os::{fd::OwnedFd, unix::ffi::OsStrExt},
    path::{Path, PathBuf},
};

const MAX_DEPTH: usize = 64;
const MAX_ENTRIES: usize = 250_000;
const MAX_ROWS: usize = 100;

#[derive(Clone, Debug, Default)]
pub struct UsageRow {
    pub name: OsString,
    pub directory: bool,
    pub logical: u64,
    pub allocated: u64,
}
#[derive(Clone, Debug, Default)]
pub struct UsageReport {
    pub root: PathBuf,
    pub rows: Vec<UsageRow>,
    pub logical: u64,
    pub allocated: u64,
    pub entries: usize,
    pub skipped: usize,
    pub limited: bool,
    pub hidden_rows: usize,
}

struct Scan<'a> {
    report: UsageReport,
    seen: HashSet<(u64, u64)>,
    groups: HashMap<OsString, UsageRow>,
    cancel: &'a CancellationToken,
}

impl Scan<'_> {
    fn walk(
        &mut self,
        fd: &OwnedFd,
        first: Option<&OsString>,
        depth: usize,
    ) -> Result<(), FileLabError> {
        self.cancel.check()?;
        if depth >= MAX_DEPTH {
            self.report.limited = true;
            return Ok(());
        }
        let readable = match rustix::fs::openat(
            fd,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(_) => {
                self.report.skipped += 1;
                return Ok(());
            }
        };
        let entries = match Dir::read_from(&readable) {
            Ok(entries) => entries,
            Err(_) => {
                self.report.skipped += 1;
                return Ok(());
            }
        };
        for entry in entries {
            self.cancel.check()?;
            if self.report.entries >= MAX_ENTRIES {
                self.report.limited = true;
                break;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    self.report.skipped += 1;
                    continue;
                }
            };
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            self.report.entries += 1;
            let child = match openat2(
                fd,
                name,
                OFlags::PATH | OFlags::CLOEXEC,
                Mode::empty(),
                ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV | ResolveFlags::BENEATH,
            ) {
                Ok(child) => child,
                Err(_) => {
                    self.report.skipped += 1;
                    continue;
                }
            };
            let stat = match fstat(&child) {
                Ok(stat) => stat,
                Err(_) => {
                    self.report.skipped += 1;
                    continue;
                }
            };
            let ty = FileType::from_raw_mode(stat.st_mode);
            if ty != FileType::Directory && ty != FileType::RegularFile {
                self.report.skipped += 1;
                continue;
            }
            if !self.seen.insert((stat.st_dev as u64, stat.st_ino as u64)) {
                continue;
            }
            let own = OsString::from(std::ffi::OsStr::from_bytes(name.to_bytes()));
            let group = first.unwrap_or(&own);
            let row = self
                .groups
                .entry(group.clone())
                .or_insert_with(|| UsageRow {
                    name: group.clone(),
                    directory: ty == FileType::Directory,
                    ..Default::default()
                });
            let logical = if ty == FileType::RegularFile {
                stat.st_size.max(0) as u64
            } else {
                0
            };
            let allocated = (stat.st_blocks.max(0) as u64).saturating_mul(512);
            row.logical = row.logical.saturating_add(logical);
            row.allocated = row.allocated.saturating_add(allocated);
            self.report.logical = self.report.logical.saturating_add(logical);
            self.report.allocated = self.report.allocated.saturating_add(allocated);
            if ty == FileType::Directory {
                self.walk(&child, Some(group), depth + 1)?;
            }
        }
        Ok(())
    }
}

/// Scan at most 250,000 entries and 64 nested directories. Counts an inode once,
/// attributing hard-linked files to the first encountered group; skips links and
/// mount boundaries, and reports inaccessible entries. Includes child-directory
/// allocated blocks, but not the root directory's own metadata.
pub fn scan_usage(path: &Path, cancel: &CancellationToken) -> Result<UsageReport, FileLabError> {
    cancel.check()?;
    let root = absolute_path(path)?;
    let dir = open_path(&root, OFlags::DIRECTORY)?;
    let stat = fstat(&dir).map_err(|e| io_error("inspect directory", &root, e))?;
    let mut scan = Scan {
        report: UsageReport {
            root,
            ..Default::default()
        },
        seen: HashSet::from([(stat.st_dev as u64, stat.st_ino as u64)]),
        groups: HashMap::new(),
        cancel,
    };
    scan.walk(&dir, None, 0)?;
    let mut rows: Vec<_> = scan.groups.into_values().collect();
    rows.sort_by(|a, b| {
        b.allocated
            .cmp(&a.allocated)
            .then(b.logical.cmp(&a.logical))
            .then(a.name.cmp(&b.name))
    });
    scan.report.hidden_rows = rows.len().saturating_sub(MAX_ROWS);
    rows.truncate(MAX_ROWS);
    scan.report.rows = rows;
    Ok(scan.report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accounts_for_sparse_files_and_hard_links_and_skips_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("nested")).unwrap();
        let sparse = std::fs::File::create(root.join("nested/sparse")).unwrap();
        sparse.set_len(1_000_000).unwrap();
        std::fs::write(root.join("file"), b"abc").unwrap();
        std::fs::hard_link(root.join("file"), root.join("alias")).unwrap();
        std::os::unix::fs::symlink("/etc", root.join("link")).unwrap();
        let report = scan_usage(root, &CancellationToken::new()).unwrap();
        assert_eq!(report.logical, 1_000_003);
        assert_eq!(report.rows.len(), 2);
        assert_eq!(report.skipped, 1);
        assert!(!report.limited);
        assert_eq!(
            report.allocated,
            report.rows.iter().map(|r| r.allocated).sum::<u64>()
        );
        assert!(
            report
                .rows
                .iter()
                .any(|r| r.name == "nested" && r.directory && r.logical == 1_000_000)
        );
    }
    #[test]
    fn rejects_symlink_root_and_honors_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(dir.path(), dir.path().join("link")).unwrap();
        assert!(scan_usage(&dir.path().join("link"), &CancellationToken::new()).is_err());
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(matches!(
            scan_usage(dir.path(), &cancel),
            Err(FileLabError::Cancelled)
        ));
    }
}
