use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{File, Permissions};
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, Mode, OFlags, RenameFlags, openat, renameat_with, statat};
use rustix::io::Errno;

use crate::filesystem::{Source, absolute_path, descriptor_path, io_error, open_path};
use crate::{CancellationToken, FileLabError};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LiteralReplacement {
    pub find: String,
    pub replace_with: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NameCase {
    #[default]
    Keep,
    Lower,
    Upper,
    /// Lowercase letters and digits, with runs of other characters replaced by hyphens.
    Slug,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Numbering {
    pub start: u64,
    /// Minimum decimal width, padded with zeros.
    pub width: u8,
    pub separator: String,
}

impl Default for Numbering {
    fn default() -> Self {
        Self {
            start: 1,
            width: 2,
            separator: "-".into(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenameRules {
    pub prefix: String,
    pub suffix: String,
    pub replacement: Option<LiteralReplacement>,
    pub regex: bool,
    pub case: NameCase,
    pub numbering: Option<Numbering>,
    /// Keep the final extension byte-for-byte, using Rust's filename extension rules.
    pub preserve_extension: bool,
}

impl Default for RenameRules {
    fn default() -> Self {
        Self {
            prefix: String::new(),
            suffix: String::new(),
            replacement: None,
            regex: false,
            case: NameCase::Keep,
            numbering: None,
            preserve_extension: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RenameEntry {
    pub source: PathBuf,
    pub target_name: String,
    pub(crate) snapshot: Source,
}

#[derive(Clone, Debug)]
pub struct RenamePlan {
    entries: Vec<RenameEntry>,
}

impl RenamePlan {
    pub fn entries(&self) -> &[RenameEntry] {
        &self.entries
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExportReport {
    pub output_dir: PathBuf,
    pub files: usize,
    pub bytes: u64,
}

/// Preview literal replacement, case conversion, and affixes in that order.
/// Numbering follows the suffix, and a preserved extension comes last.
/// Files are previewed in the order supplied.
pub fn preview_rename(
    sources: &[PathBuf],
    rules: &RenameRules,
) -> Result<RenamePlan, FileLabError> {
    if sources.is_empty() {
        return Err(FileLabError::EmptySelection);
    }
    if rules
        .replacement
        .as_ref()
        .is_some_and(|rule| rule.find.is_empty())
    {
        return Err(FileLabError::EmptySearch);
    }

    let regex = if rules.regex {
        rules
            .replacement
            .as_ref()
            .map(|rule| {
                if rule.find.len() > 1024 || rule.replace_with.len() > 1024 {
                    return Err(FileLabError::InvalidRegex(
                        "pattern and replacement must each be at most 1024 bytes".into(),
                    ));
                }
                regex::RegexBuilder::new(&rule.find)
                    .size_limit(256 * 1024)
                    .dfa_size_limit(256 * 1024)
                    .build()
                    .map_err(|e| FileLabError::InvalidRegex(e.to_string()))
            })
            .transpose()?
    } else {
        None
    };
    let mut entries = Vec::with_capacity(sources.len());
    let mut names: HashMap<String, PathBuf> = HashMap::with_capacity(sources.len());
    for (index, source) in sources.iter().enumerate() {
        let source = absolute_path(source)?;
        let target_name = target_name(&source, rules, regex.as_ref(), index)?;
        let snapshot = Source::snapshot(source.clone())?;
        if let Some(first) = names.insert(target_name.clone(), source.clone()) {
            return Err(FileLabError::NameCollision {
                name: target_name,
                first,
                second: source,
            });
        }
        entries.push(RenameEntry {
            source,
            target_name,
            snapshot,
        });
    }
    Ok(RenamePlan { entries })
}

fn target_name(
    path: &Path,
    rules: &RenameRules,
    regex: Option<&regex::Regex>,
    index: usize,
) -> Result<String, FileLabError> {
    let filename = path
        .file_name()
        .ok_or_else(|| FileLabError::InvalidPath(path.to_path_buf()))?;
    let filename = filename
        .to_str()
        .ok_or_else(|| FileLabError::NonUtf8Name(path.to_path_buf()))?;
    let (base, extension) = if rules.preserve_extension {
        let filename = Path::new(filename);
        (
            filename
                .file_stem()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or_default(),
            filename.extension().and_then(std::ffi::OsStr::to_str),
        )
    } else {
        (filename, None)
    };
    let replaced = match &rules.replacement {
        Some(rule) => match regex {
            Some(regex) => regex
                .replace_all(base, rule.replace_with.as_str())
                .into_owned(),
            None => base.replace(&rule.find, &rule.replace_with),
        },
        None => base.to_owned(),
    };
    let converted = match rules.case {
        NameCase::Keep => replaced,
        NameCase::Lower => replaced.to_lowercase(),
        NameCase::Upper => replaced.to_uppercase(),
        NameCase::Slug => slug(&replaced),
    };
    let mut name = format!("{}{converted}{}", rules.prefix, rules.suffix);
    if let Some(numbering) = &rules.numbering {
        let number = numbering
            .start
            .checked_add(index as u64)
            .ok_or(FileLabError::NumberingOverflow)?;
        let width = usize::from(numbering.width);
        name.push_str(&numbering.separator);
        name.push_str(&format!("{number:0width$}"));
    }

    let has_base = !name.is_empty();
    if let Some(extension) = extension {
        name.push('.');
        name.push_str(extension);
    }
    if !has_base || !valid_name(&name) {
        return Err(FileLabError::InvalidTargetName {
            source: path.to_path_buf(),
            name,
        });
    }
    Ok(name)
}

fn valid_name(name: &str) -> bool {
    name.len() <= 255
        && !matches!(name, "" | "." | "..")
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

fn slug(text: &str) -> String {
    let mut slug = String::new();
    let mut separated = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            if separated && !slug.is_empty() {
                slug.push('-');
            }
            slug.extend(ch.to_lowercase());
            separated = false;
        } else {
            separated = true;
        }
    }
    slug
}

/// Copy a preview to a new directory under an existing parent.
///
/// Output names, contents, and private permissions are set by this library.
/// The destination appears atomically after the final cancellation check.
/// Cancellation is cooperative between blocking operations.
pub fn export_copies(
    plan: &RenamePlan,
    output_dir: impl AsRef<Path>,
    cancel: &CancellationToken,
) -> Result<ExportReport, FileLabError> {
    cancel.check()?;
    let output_dir = absolute_path(output_dir.as_ref())?;
    let output_name = output_dir
        .file_name()
        .ok_or_else(|| FileLabError::InvalidPath(output_dir.clone()))?;
    let parent_path = output_dir
        .parent()
        .ok_or_else(|| FileLabError::InvalidPath(output_dir.clone()))?;
    let parent = open_path(parent_path, OFlags::DIRECTORY)?;
    match statat(&parent, output_name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => return Err(FileLabError::OutputExists(output_dir)),
        Err(Errno::NOENT) => {}
        Err(error) => return Err(io_error("inspect output", &output_dir, error)),
    }

    let mut stage = tempfile::Builder::new()
        .prefix(".file-lab-")
        .rand_bytes(12)
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(descriptor_path(&parent))
        .map_err(|error| io_error("create staging directory in", parent_path, error))?;
    let stage_name = stage
        .path()
        .file_name()
        .expect("temporary directory has a name");
    let stage_dir = openat(
        &parent,
        stage_name,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| io_error("open staging directory in", parent_path, error))?;

    let mut bytes = 0_u64;
    for entry in &plan.entries {
        cancel.check()?;
        let target = output_dir.join(&entry.target_name);
        let fd = openat(
            &stage_dir,
            entry.target_name.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|error| io_error("create copy", &target, error))?;
        let mut file = File::from(fd);
        entry.snapshot.chunks(cancel, |chunk| {
            file.write_all(chunk)
                .map_err(|error| io_error("write copy", &target, error))
        })?;
        cancel.check()?;
        file.sync_all()
            .map_err(|error| io_error("sync copy", &target, error))?;
        bytes = bytes.checked_add(entry.snapshot.len()).ok_or_else(|| {
            io_error(
                "count copied bytes in",
                &output_dir,
                io::Error::other("size overflow"),
            )
        })?;
    }

    cancel.check()?;
    publish(&parent, stage_name, output_name, &output_dir)?;
    stage.disable_cleanup(true);

    Ok(ExportReport {
        output_dir,
        files: plan.entries.len(),
        bytes,
    })
}

pub(crate) fn publish(
    parent: &OwnedFd,
    stage_name: &OsStr,
    output_name: &OsStr,
    output_dir: &Path,
) -> Result<(), FileLabError> {
    renameat_with(
        parent,
        stage_name,
        parent,
        output_name,
        RenameFlags::NOREPLACE,
    )
    .map_err(|error| match error {
        Errno::EXIST | Errno::NOTEMPTY => FileLabError::OutputExists(output_dir.to_path_buf()),
        error => io_error("publish output directory", output_dir, error),
    })
}
