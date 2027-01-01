//! Batch rename previews, copy exports, and duplicate detection for manually selected Linux files.
//!
//! The filesystem operations require Linux 5.6 or newer, a mounted procfs, and destination
//! filesystem support for atomic no-replace renames.

#![forbid(unsafe_code)]

mod cleanup;
mod duplicates;
mod filesystem;
mod inplace;
mod locksmith;
mod rename;
#[cfg(test)]
mod tests;
mod usage;

use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub use cleanup::{CleanupCandidate, CleanupReport, scan_cleanup};
pub use duplicates::{DuplicateOptions, DuplicateReport, Fingerprint, find_duplicates};
pub use inplace::{RenameOutcome, RenameReceipt, rename_in_place, undo_rename};
pub use locksmith::{Holder, HolderReport, KernelLock, find_holders};
pub use rename::{
    ExportReport, LiteralReplacement, NameCase, Numbering, RenameEntry, RenamePlan, RenameRules,
    export_copies, preview_rename,
};
pub use usage::{UsageReport, UsageRow, scan_usage};

/// A one-way, shareable cancellation signal for blocking work on a background thread.
#[derive(Clone, Debug, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    fn check(&self) -> Result<(), FileLabError> {
        if self.is_cancelled() {
            Err(FileLabError::Cancelled)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug)]
pub enum FileLabError {
    Cancelled,
    EmptySelection,
    EmptySearch,
    InvalidRegex(String),
    NumberingOverflow,
    InvalidPath(PathBuf),
    NonUtf8Name(PathBuf),
    InvalidTargetName {
        source: PathBuf,
        name: String,
    },
    NameCollision {
        name: String,
        first: PathBuf,
        second: PathBuf,
    },
    SymbolicLink(PathBuf),
    NotRegularFile(PathBuf),
    SourceChanged(PathBuf),
    OutputExists(PathBuf),
    Io {
        operation: &'static str,
        path: PathBuf,
        error: io::Error,
    },
}

impl fmt::Display for FileLabError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Operation cancelled"),
            Self::EmptySelection => f.write_str("Select at least one file"),
            Self::EmptySearch => f.write_str("Enter text to find"),
            Self::InvalidRegex(error) => write!(f, "Invalid regular expression: {error}"),
            Self::NumberingOverflow => {
                f.write_str("The selected numbering exceeds the allowed range")
            }
            Self::InvalidPath(path) => write!(f, "Invalid path {}", path.display()),
            Self::NonUtf8Name(path) => write!(f, "Filename is not valid UTF-8: {}", path.display()),
            Self::InvalidTargetName { source, name } => {
                write!(f, "Invalid output name {name:?} for {}", source.display())
            }
            Self::NameCollision {
                name,
                first,
                second,
            } => {
                write!(
                    f,
                    "{} and {} both produce {name:?}",
                    first.display(),
                    second.display()
                )
            }
            Self::SymbolicLink(path) => {
                write!(f, "Path contains a symbolic link: {}", path.display())
            }
            Self::NotRegularFile(path) => write!(f, "Select a regular file: {}", path.display()),
            Self::SourceChanged(path) => write!(f, "Source changed: {}", path.display()),
            Self::OutputExists(path) => write!(f, "Output already exists: {}", path.display()),
            Self::Io {
                operation,
                path,
                error,
            } => {
                write!(f, "Could not {operation} {}: {error}", path.display())
            }
        }
    }
}

impl std::error::Error for FileLabError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { error, .. } => Some(error),
            _ => None,
        }
    }
}
