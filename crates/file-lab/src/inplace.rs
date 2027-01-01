//! Controlled same-directory rename. Atomic no-replace for each entry, with a
//! durable intent journal and validated in-session undo. The batch is not atomic.
use crate::{
    CancellationToken, FileLabError, RenamePlan,
    filesystem::{Source, io_error, open_path},
};
use rustix::{
    fs::{AtFlags, Mode, OFlags, RenameFlags, fstat, openat, renameat_with, statat},
    io::Errno,
};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::fd::OwnedFd,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
struct Move {
    old: PathBuf,
    before: Source,
    new: Source,
}
#[derive(Debug)]
pub struct RenameReceipt {
    parent: PathBuf,
    parent_id: (u64, u64),
    moves: Vec<Move>,
    journal: File,
    journal_path: PathBuf,
}
impl RenameReceipt {
    pub fn count(&self) -> usize {
        self.moves.len()
    }
    pub fn journal_path(&self) -> &Path {
        &self.journal_path
    }
}
#[derive(Debug)]
pub struct RenameOutcome {
    pub receipt: RenameReceipt,
    pub issue: Option<String>,
    restored: Vec<(Source, Source)>,
}
impl RenameOutcome {
    /// Refresh older receipts only when their complete recorded source version
    /// is exactly the one that the later operation originally verified. This
    /// accounts for ctime changes during our own moves without accepting any
    /// intervening external edits.
    pub fn refresh_older(&self, older: &mut [RenameReceipt]) {
        for (before, restored) in &self.restored {
            for receipt in older.iter_mut() {
                for mv in &mut receipt.moves {
                    if &mv.new == before {
                        mv.new = restored.clone();
                    }
                }
            }
        }
    }
}
fn readable_parent(path: &Path) -> Result<OwnedFd, FileLabError> {
    let fd = open_path(path, OFlags::DIRECTORY)?;
    openat(
        &fd,
        ".",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| io_error("open rename directory", path, e))
}
fn parent_id(fd: &OwnedFd, path: &Path) -> Result<(u64, u64), FileLabError> {
    let stat = fstat(fd).map_err(|e| io_error("inspect rename directory", path, e))?;
    if stat.st_mode & 0o022 != 0 {
        return Err(io_error(
            "rename in shared writable directory",
            path,
            io::Error::other("group/world-writable folders are not supported for in-place moves"),
        ));
    }
    Ok((stat.st_dev as u64, stat.st_ino as u64))
}
fn verify_parent(id: (u64, u64), path: &Path) -> Result<OwnedFd, FileLabError> {
    let fd = readable_parent(path)?;
    if parent_id(&fd, path)? != id {
        return Err(FileLabError::SourceChanged(path.to_owned()));
    }
    Ok(fd)
}
fn stat_name(dir: &OwnedFd, path: &Path) -> Result<rustix::fs::Stat, FileLabError> {
    let name = path
        .file_name()
        .ok_or_else(|| FileLabError::InvalidPath(path.to_owned()))?;
    statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|e| io_error("inspect selected file", path, e))
}
fn absent(dir: &OwnedFd, path: &Path) -> Result<(), FileLabError> {
    let name = path
        .file_name()
        .ok_or_else(|| FileLabError::InvalidPath(path.to_owned()))?;
    match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => Err(FileLabError::OutputExists(path.to_owned())),
        Err(Errno::NOENT) => Ok(()),
        Err(e) => Err(io_error("inspect target", path, e)),
    }
}
fn move_one(dir: &OwnedFd, source: &Source, target: &Path) -> Result<Source, FileLabError> {
    source.verify_stat(stat_name(dir, &source.path)?)?;
    absent(dir, target)?;
    renameat_with(
        dir,
        source.path.file_name().unwrap(),
        dir,
        target.file_name().unwrap(),
        RenameFlags::NOREPLACE,
    )
    .map_err(|e| {
        if e == Errno::EXIST {
            FileLabError::OutputExists(target.to_owned())
        } else {
            io_error("rename without overwrite", target, e)
        }
    })?;
    // A concurrent same-user process can still alter names. Never promise a
    // transaction across multiple entries; stop on uncertain postconditions.
    source.renamed(target.to_owned(), stat_name(dir, target)?)
}
fn sync_dir(dir: &OwnedFd, path: &Path) -> Result<(), FileLabError> {
    rustix::fs::fsync(dir).map_err(|e| io_error("sync rename directory", path, e))
}
fn journal_line(file: &mut File, path: &Path, line: &str) -> Result<(), FileLabError> {
    writeln!(file, "{line}")
        .and_then(|_| file.sync_all())
        .map_err(|e| io_error("sync rename journal", path, e))
}

/// For one user-selected, non-shared directory, verify every target and source
/// before taking any action. Existing destination names (including other
/// selected sources) are refused. Before the first rename, publish a private
/// journal containing all intended old/new paths and inode identities. Once
/// moves begin, return completed receipts plus any error instead of hiding
/// partial results. An interrupted journal is a manual recovery record.
pub fn rename_in_place(
    plan: &RenamePlan,
    journal_dir: &Path,
    cancel: &CancellationToken,
) -> Result<RenameOutcome, FileLabError> {
    cancel.check()?;
    let entries = plan.entries();
    let parent = entries
        .first()
        .and_then(|entry| entry.source.parent())
        .ok_or(FileLabError::EmptySelection)?
        .to_owned();
    let fd = readable_parent(&parent)?;
    let id = parent_id(&fd, &parent)?;
    let mut intended = Vec::new();
    let mut inodes = std::collections::HashSet::new();
    for entry in entries {
        cancel.check()?;
        if entry.source.parent() != Some(parent.as_path()) {
            return Err(io_error(
                "rename batch",
                &entry.source,
                io::Error::other("select files from one directory"),
            ));
        }
        let stat = stat_name(&fd, &entry.source)?;
        entry.snapshot.verify_stat(stat)?;
        if !inodes.insert((stat.st_dev, stat.st_ino)) {
            return Err(io_error(
                "rename hard-linked selection",
                &entry.source,
                io::Error::other("select only one name per inode"),
            ));
        }
        let target = parent.join(&entry.target_name);
        if target == entry.source {
            continue;
        }
        absent(&fd, &target)?;
        intended.push((entry, target, stat));
    }
    if intended.is_empty() {
        return Err(io_error(
            "rename batch",
            &parent,
            io::Error::other("all names are unchanged"),
        ));
    }
    fs::create_dir_all(journal_dir)
        .map_err(|e| io_error("create journal directory", journal_dir, e))?;
    let mut staged = tempfile::Builder::new()
        .prefix("rename-")
        .suffix(".log")
        .tempfile_in(journal_dir)
        .map_err(|e| io_error("create rename journal", journal_dir, e))?;
    writeln!(
        staged,
        "Linux PowerToys rename intent v1; directory={parent:?} dev={} ino={}",
        id.0, id.1
    )
    .map_err(|e| io_error("write rename journal", journal_dir, e))?;
    for (entry, target, stat) in &intended {
        writeln!(
            staged,
            "PLAN {:?} -> {:?} dev={} ino={} bytes={} mtime={}.{} ctime={}.{}",
            entry.source,
            target,
            stat.st_dev,
            stat.st_ino,
            stat.st_size,
            stat.st_mtime,
            stat.st_mtime_nsec,
            stat.st_ctime,
            stat.st_ctime_nsec
        )
        .map_err(|e| io_error("write rename journal", journal_dir, e))?;
    }
    staged
        .as_file()
        .sync_all()
        .map_err(|e| io_error("sync rename journal", journal_dir, e))?;
    let (journal, journal_path) = staged
        .keep()
        .map_err(|e| io_error("publish rename journal", journal_dir, e.error))?;
    File::open(journal_dir)
        .and_then(|f| f.sync_all())
        .map_err(|e| io_error("sync journal directory", journal_dir, e))?;
    let mut receipt = RenameReceipt {
        parent,
        parent_id: id,
        moves: Vec::new(),
        journal,
        journal_path,
    };
    let mut issue = None;
    for (entry, target, _) in intended {
        let result = (|| {
            cancel.check()?;
            // Reopen the selected directory path without following symlinks; the
            // originally checked directory must still be at that path.
            let dir = verify_parent(receipt.parent_id, &receipt.parent)?;
            let renamed = move_one(&dir, &entry.snapshot, &target)?;
            receipt.moves.push(Move {
                old: entry.source.clone(),
                before: entry.snapshot.clone(),
                new: renamed,
            });
            sync_dir(&dir, &receipt.parent)?;
            journal_line(
                &mut receipt.journal,
                &receipt.journal_path,
                &format!("DONE {:?} -> {:?}", entry.source, target),
            )
        })();
        if let Err(e) = result {
            issue = Some(format!(
                "{e}. The batch stopped; inspect its journal before retrying if a move is uncertain."
            ));
            break;
        }
    }
    Ok(RenameOutcome {
        receipt,
        issue,
        restored: Vec::new(),
    })
}

/// Restore only verified completed moves, reverse order, no overwrite.
/// Return remaining receipt on failure so the caller can retry.
pub fn undo_rename(mut receipt: RenameReceipt, cancel: &CancellationToken) -> RenameOutcome {
    let mut issue = None;
    let mut restored = Vec::new();
    while let Some(m) = receipt.moves.last().cloned() {
        let result = (|| {
            cancel.check()?;
            let dir = verify_parent(receipt.parent_id, &receipt.parent)?;
            let old = m.old.clone();
            let new = m.new.path.clone();
            // Durable intent before attempting the reverse move.
            journal_line(
                &mut receipt.journal,
                &receipt.journal_path,
                &format!("UNDO PLAN {new:?} -> {old:?}"),
            )?;
            let verified = move_one(&dir, &m.new, &old)?;
            restored.push((m.before.clone(), verified));
            receipt.moves.pop();
            sync_dir(&dir, &receipt.parent)?;
            journal_line(
                &mut receipt.journal,
                &receipt.journal_path,
                &format!("UNDONE {new:?} -> {old:?}"),
            )
        })();
        if let Err(e) = result {
            issue = Some(format!(
                "{e}. Undo stopped; inspect the journal before retrying if a move is uncertain."
            ));
            break;
        }
    }
    RenameOutcome {
        receipt,
        issue,
        restored,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RenameRules, preview_rename};
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn rename_and_undo_preserve_bytes_and_journal() {
        let dir = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let journal = tempfile::tempdir().unwrap();
        let source = dir.path().join("old.txt");
        let target = dir.path().join("new-old.txt");
        fs::write(&source, b"contents").unwrap();
        let plan = preview_rename(
            std::slice::from_ref(&source),
            &RenameRules {
                prefix: "new-".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let out = rename_in_place(&plan, journal.path(), &CancellationToken::new()).unwrap();
        assert!(out.issue.is_none());
        assert_eq!(out.receipt.count(), 1);
        assert!(!source.exists());
        assert_eq!(fs::read(&target).unwrap(), b"contents");
        let path = out.receipt.journal_path().to_owned();
        assert!(fs::read_to_string(&path).unwrap().contains("DONE"));
        let undo = undo_rename(out.receipt, &CancellationToken::new());
        assert!(undo.issue.is_none());
        assert_eq!(undo.receipt.count(), 0);
        assert_eq!(fs::read(&source).unwrap(), b"contents");
        assert!(!target.exists());
        assert!(fs::read_to_string(path).unwrap().contains("UNDONE"));
    }
    #[test]
    fn consecutive_undos_refresh_only_exact_prior_receipts() {
        let dir = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let journal = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b-a");
        let c = dir.path().join("c-b-a");
        fs::write(&a, b"original").unwrap();
        let token = CancellationToken::new();
        let rename = |path: &PathBuf, prefix: &str| {
            let plan = preview_rename(
                std::slice::from_ref(path),
                &RenameRules {
                    prefix: prefix.into(),
                    ..Default::default()
                },
            )
            .unwrap();
            let out = rename_in_place(&plan, journal.path(), &token).unwrap();
            assert!(out.issue.is_none());
            out.receipt
        };
        let mut older = vec![rename(&a, "b-")];
        let later = rename(&b, "c-");
        assert!(c.exists());
        let undo = undo_rename(later, &token);
        assert!(undo.issue.is_none());
        undo.refresh_older(&mut older);
        let undo = undo_rename(older.pop().unwrap(), &token);
        assert!(undo.issue.is_none());
        assert_eq!(fs::read(&a).unwrap(), b"original");
        // A real change between the two forward operations must not be forgiven.
        let mut older = vec![rename(&a, "b-")];
        fs::write(&b, b"edited content").unwrap();
        let later = rename(&b, "c-");
        let undo = undo_rename(later, &token);
        assert!(undo.issue.is_none());
        undo.refresh_older(&mut older);
        let undo = undo_rename(older.pop().unwrap(), &token);
        assert!(undo.issue.is_some());
        assert_eq!(fs::read(&b).unwrap(), b"edited content");
        assert!(!a.exists());
    }
    #[test]
    fn collision_and_changed_source_refused_before_any_move() {
        let dir = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let journal = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();
        let plan = preview_rename(
            &[a.clone(), b.clone()],
            &RenameRules {
                prefix: "new-".into(),
                ..Default::default()
            },
        )
        .unwrap();
        fs::write(dir.path().join("new-b"), b"collision").unwrap();
        assert!(rename_in_place(&plan, journal.path(), &CancellationToken::new()).is_err());
        assert!(a.exists() && b.exists());
        fs::remove_file(dir.path().join("new-b")).unwrap();
        fs::write(&b, b"changed").unwrap();
        assert!(rename_in_place(&plan, journal.path(), &CancellationToken::new()).is_err());
        assert!(a.exists() && b.exists());
    }
    #[test]
    fn undo_refuses_replacement_or_occupied_old_name() {
        let dir = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let journal = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let new = dir.path().join("new-a");
        fs::write(&a, b"original").unwrap();
        let plan = preview_rename(
            std::slice::from_ref(&a),
            &RenameRules {
                prefix: "new-".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let out = rename_in_place(&plan, journal.path(), &CancellationToken::new()).unwrap();
        fs::write(&a, b"unrelated").unwrap();
        let undo = undo_rename(out.receipt, &CancellationToken::new());
        assert!(undo.issue.is_some());
        assert_eq!(undo.receipt.count(), 1);
        assert_eq!(fs::read(&a).unwrap(), b"unrelated");
        assert_eq!(fs::read(&new).unwrap(), b"original");
        fs::remove_file(&a).unwrap();
        fs::write(&new, b"edited").unwrap();
        let undo = undo_rename(undo.receipt, &CancellationToken::new());
        assert!(undo.issue.is_some());
        assert!(!a.exists());
        assert_eq!(fs::read(&new).unwrap(), b"edited");
    }
}
