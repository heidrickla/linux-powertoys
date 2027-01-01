use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, FileType, Mode, OFlags, ResolveFlags, fstat, open, openat2};
use rustix::io::Errno;

use crate::{CancellationToken, FileLabError};

const CHUNK: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Source {
    pub(crate) path: PathBuf,
    version: Version,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Version {
    device: u64,
    inode: u64,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Source {
    pub(crate) fn snapshot(path: PathBuf) -> Result<Self, FileLabError> {
        let (_, version) = source_fd(&path)?;
        Ok(Self { path, version })
    }

    pub(crate) fn len(&self) -> u64 {
        self.version.len
    }

    pub(crate) fn open(&self) -> Result<File, FileLabError> {
        let (path_fd, version) = source_fd(&self.path)?;
        self.check_version(&version)?;

        // Reopen the checked inode by descriptor so a pathname replacement cannot change its type.
        let fd = open(
            descriptor_path(&path_fd),
            OFlags::RDONLY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|error| io_error("read source", &self.path, error))?;
        Ok(File::from(fd))
    }

    pub(crate) fn verify(&self, file: &File) -> Result<(), FileLabError> {
        self.check_version(&version_of(file, &self.path)?)
    }

    pub(crate) fn verify_stat(&self, stat: rustix::fs::Stat) -> Result<(), FileLabError> {
        self.check_version(&version_from_stat(stat, &self.path)?)
    }

    pub(crate) fn renamed(
        &self,
        path: PathBuf,
        stat: rustix::fs::Stat,
    ) -> Result<Self, FileLabError> {
        let version = version_from_stat(stat, &path)?;
        // rename changes ctime; the inode, size and mtime must remain the same.
        if version.device != self.version.device
            || version.inode != self.version.inode
            || version.len != self.version.len
            || version.modified != self.version.modified
        {
            return Err(FileLabError::SourceChanged(path));
        }
        Ok(Self { path, version })
    }

    pub(crate) fn chunks(
        &self,
        cancel: &CancellationToken,
        mut on_chunk: impl FnMut(&[u8]) -> Result<(), FileLabError>,
    ) -> Result<(), FileLabError> {
        let mut file = self.open()?;
        let mut remaining = self.len();
        let mut buffer = vec![0; CHUNK];
        loop {
            cancel.check()?;
            let count = read_chunk(&mut file, &mut buffer)
                .map_err(|error| io_error("read source", &self.path, error))?;
            if count == 0 {
                break;
            }
            remaining = remaining
                .checked_sub(count as u64)
                .ok_or_else(|| FileLabError::SourceChanged(self.path.clone()))?;
            on_chunk(&buffer[..count])?;
        }

        if remaining != 0 {
            return Err(FileLabError::SourceChanged(self.path.clone()));
        }
        self.verify(&file)
    }

    fn check_version(&self, version: &Version) -> Result<(), FileLabError> {
        if &self.version == version {
            Ok(())
        } else {
            Err(FileLabError::SourceChanged(self.path.clone()))
        }
    }
}

pub(crate) fn exact_equal(
    first: &Source,
    second: &Source,
    cancel: &CancellationToken,
) -> Result<bool, FileLabError> {
    cancel.check()?;
    let mut left = first.open()?;
    let mut right = second.open()?;
    let mut left_buffer = vec![0; CHUNK];
    let mut right_buffer = vec![0; CHUNK];
    let mut remaining = first.len();
    let mut equal = first.len() == second.len();
    while equal && remaining > 0 {
        cancel.check()?;
        let size = remaining.min(CHUNK as u64) as usize;
        let left_chunk = &mut left_buffer[..size];
        let right_chunk = &mut right_buffer[..size];
        left.read_exact(left_chunk)
            .map_err(|error| io_error("compare source", &first.path, error))?;
        right
            .read_exact(right_chunk)
            .map_err(|error| io_error("compare source", &second.path, error))?;
        equal = left_chunk == right_chunk;
        remaining -= size as u64;
    }
    first.verify(&left)?;
    second.verify(&right)?;
    Ok(equal)
}

fn read_chunk(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    loop {
        match file.read(buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => return result,
        }
    }
}

pub(crate) fn absolute_path(path: &Path) -> Result<PathBuf, FileLabError> {
    if path.as_os_str().is_empty() {
        return Err(FileLabError::InvalidPath(path.to_path_buf()));
    }
    std::path::absolute(path).map_err(|error| io_error("resolve path", path, error))
}

pub(crate) fn descriptor_path(fd: &OwnedFd) -> PathBuf {
    Path::new("/proc/self/fd").join(fd.as_raw_fd().to_string())
}

pub(crate) fn open_path(path: &Path, flags: OFlags) -> Result<OwnedFd, FileLabError> {
    openat2(
        CWD,
        path,
        flags | OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
    .map_err(|error| match error {
        Errno::LOOP => FileLabError::SymbolicLink(path.to_path_buf()),
        error => io_error("open path", path, error),
    })
}

fn source_fd(path: &Path) -> Result<(OwnedFd, Version), FileLabError> {
    let fd = open_path(path, OFlags::empty())?;
    let version = version_of(&fd, path)?;
    Ok((fd, version))
}

fn version_of(fd: impl rustix::fd::AsFd, path: &Path) -> Result<Version, FileLabError> {
    let stat = fstat(fd).map_err(|error| io_error("inspect source", path, error))?;
    version_from_stat(stat, path)
}

fn version_from_stat(stat: rustix::fs::Stat, path: &Path) -> Result<Version, FileLabError> {
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(FileLabError::NotRegularFile(path.to_path_buf()));
    }
    Ok(Version {
        device: stat.st_dev as _,
        inode: stat.st_ino as _,
        len: stat.st_size as u64,
        modified: (stat.st_mtime as _, stat.st_mtime_nsec as _),
        changed: (stat.st_ctime as _, stat.st_ctime_nsec as _),
    })
}

pub(crate) fn io_error(
    operation: &'static str,
    path: &Path,
    error: impl Into<io::Error>,
) -> FileLabError {
    FileLabError::Io {
        operation,
        path: path.to_path_buf(),
        error: error.into(),
    }
}
