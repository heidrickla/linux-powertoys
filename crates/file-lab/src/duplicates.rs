use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use crate::filesystem::{Source, absolute_path, exact_equal};
use crate::{CancellationToken, FileLabError};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DuplicateOptions {
    /// Compare bytes within matching SHA-256 and size buckets.
    pub exact: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fingerprint {
    pub path: PathBuf,
    pub bytes: u64,
    pub sha256: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DuplicateReport {
    /// Fingerprints in selection order, with repeated paths counted once.
    pub fingerprints: Vec<Fingerprint>,
    /// Each group contains indices into `fingerprints`, in selection order.
    /// Distinct paths to the same inode can appear in a group.
    pub groups: Vec<Vec<usize>>,
}

/// Read and group fingerprints for the manual selection. Any input error cancels the report.
pub fn find_duplicates(
    sources: &[PathBuf],
    options: DuplicateOptions,
    cancel: &CancellationToken,
) -> Result<DuplicateReport, FileLabError> {
    cancel.check()?;
    let mut selected = HashSet::new();
    let mut snapshots = Vec::new();
    let mut fingerprints = Vec::new();
    let mut buckets = HashMap::<(u64, [u8; 32]), Vec<Vec<usize>>>::new();

    for path in sources {
        cancel.check()?;
        let path = absolute_path(path)?;
        if !selected.insert(path.clone()) {
            continue;
        }
        let source = Source::snapshot(path)?;
        let mut digest = Sha256::new();
        source.chunks(cancel, |bytes| {
            digest.update(bytes);
            Ok(())
        })?;
        let fingerprint = Fingerprint {
            path: source.path.clone(),
            bytes: source.len(),
            sha256: digest.finalize().into(),
        };
        let candidates = buckets
            .entry((fingerprint.bytes, fingerprint.sha256))
            .or_default();
        let index = fingerprints.len();
        add_to_group(candidates, index, |representative| {
            if options.exact {
                exact_equal(&snapshots[representative], &source, cancel)
            } else {
                Ok(true)
            }
        })?;
        fingerprints.push(fingerprint);
        snapshots.push(source);
    }

    let mut groups: Vec<_> = buckets
        .into_values()
        .flatten()
        .filter(|group| group.len() > 1)
        .collect();
    groups.sort_unstable_by_key(|group| group[0]);
    cancel.check()?;
    Ok(DuplicateReport {
        fingerprints,
        groups,
    })
}

fn add_to_group(
    candidates: &mut Vec<Vec<usize>>,
    index: usize,
    mut matches: impl FnMut(usize) -> Result<bool, FileLabError>,
) -> Result<(), FileLabError> {
    for group in candidates.iter_mut() {
        if matches(group[0])? {
            group.push(index);
            return Ok(());
        }
    }
    candidates.push(vec![index]);
    Ok(())
}
