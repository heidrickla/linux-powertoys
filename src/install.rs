//! Per-user installer. Known locations are compiled in, never read as paths from the receipt.
mod desktop;
use crate::common::ID;
pub(crate) use desktop::launcher_label;
use desktop::{Desktop, EXT};
use gtk::glib;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAX_FILE: u64 = 96 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Manifest {
    files: BTreeMap<String, String>,
    launcher: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    alternate: bool,
    extension: bool,
}
struct Product {
    bin: PathBuf,
    data: PathBuf,
}
impl Product {
    fn receipt(&self) -> PathBuf {
        self.data.join("linux-powertoys/installed.json")
    }
    fn extension(&self) -> PathBuf {
        self.data.join("gnome-shell/extensions").join(EXT)
    }
    fn artifacts(&self, executable: &Path) -> Result<Vec<Artifact>> {
        let desktop = entry(&self.bin)?;
        let mut files = vec![
            Artifact {
                name: "bin",
                dest: self.bin.clone(),
                bytes: fs::read(executable)?,
                mode: 0o755,
            },
            Artifact {
                name: "launcher",
                dest: self.data.join(format!("applications/{ID}.desktop")),
                bytes: desktop.into_bytes(),
                mode: 0o644,
            },
            Artifact {
                name: "icon",
                dest: self
                    .data
                    .join(format!("icons/hicolor/scalable/apps/{ID}.svg")),
                bytes: include_bytes!("../assets/com.heidrickla.LinuxPowerToys.svg").to_vec(),
                mode: 0o644,
            },
        ];
        macro_rules! extension {
            ($name:literal) => {
                files.push(Artifact {
                    name: $name,
                    dest: self.extension().join($name),
                    bytes: include_bytes!(concat!(
                        "../extension/linux-powertoys@heidrickla/",
                        $name
                    ))
                    .to_vec(),
                    mode: 0o644,
                });
            };
        }
        extension!("extension.js");
        extension!("instruments.js");
        extension!("geometry.js");
        extension!("stylesheet.css");
        extension!("metadata.json");
        for (name, tool) in [
            ("PowerToys - File shelf", "shelf"),
            ("PowerToys - File workshop", "files"),
        ] {
            let script = include_str!("../assets/nautilus-action.sh").replace("@TOOL@", tool);
            files.push(Artifact {
                name,
                dest: self.data.join("nautilus/scripts").join(name),
                bytes: script.into_bytes(),
                mode: 0o700,
            });
        }
        Ok(files)
    }
}
fn entry(bin: &Path) -> Result<String> {
    let raw = bin.to_str().ok_or("Choose a UTF-8 home directory.")?;
    if !bin.is_absolute() || raw.chars().any(char::is_control) {
        return Err("Invalid home directory.".into());
    }
    let exe = raw
        .replace('\\', "\\\\\\\\")
        .replace('"', "\\\\\"")
        .replace('$', "\\\\$")
        .replace('\u{0060}', "\\\\\u{0060}")
        .replace('%', "%%");
    let mut out = format!(
        "[Desktop Entry]\nType=Application\nName=Linux PowerToys\nComment=Arrange windows and work with text, screenshots and files\nIcon={ID}\nExec=\"{exe}\"\nTerminal=false\nCategories=Utility;GTK;\nKeywords=PowerToys;Zones;Run;Calculator;Colors;Screenshots;Rename;QR;\nStartupNotify=true\nStartupWMClass={ID}\nActions=Run;Shelf;Screenshot;Text;Focus;\n"
    );
    for (action, name, arg) in [
        ("Run", "PowerToys Run", "run"),
        ("Shelf", "File shelf", "shelf"),
        ("Screenshot", "Screenshot studio", "image"),
        ("Text", "Text workbench", "text"),
        ("Focus", "Focus timer", "focus"),
    ] {
        out.push_str(&format!(
            "\n[Desktop Action {action}]\nName={name}\nExec=\"{exe}\" {arg}\n"
        ));
    }
    Ok(out)
}

struct Artifact {
    name: &'static str,
    dest: PathBuf,
    bytes: Vec<u8>,
    mode: u32,
}
#[derive(PartialEq)]
struct Snapshot {
    bytes: Vec<u8>,
    mode: u32,
}
fn inspect(path: &Path) -> Result<Option<Snapshot>> {
    use rustix::fs::{Mode, OFlags, open};
    let file = match open(
        path,
        OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY | OFlags::NONBLOCK,
        Mode::empty(),
    ) {
        Ok(fd) => fs::File::from(fd),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(format!("Cannot inspect {}. {e}", path.display()).into()),
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(format!("Unexpected file at {}", path.display()).into());
    }
    let mut bytes = vec![];
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err("File changed during inspection.".into());
    }
    Ok(Some(Snapshot {
        bytes,
        mode: meta.permissions().mode() & 0o777,
    }))
}
fn digest(bytes: &[u8]) -> String {
    crate::files::digest(Sha256::digest(bytes).as_slice())
}
struct Operation {
    path: PathBuf,
    old: Option<Snapshot>,
    new: Option<Snapshot>,
}
fn write(path: &Path, next: Option<&Snapshot>, create: bool) -> Result<()> {
    if let Some(data) = next {
        let parent = path.parent().ok_or("Missing parent")?;
        fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(&data.bytes)?;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(data.mode))?;
        tmp.as_file().sync_all()?;
        if create {
            tmp.persist_noclobber(path)?;
        } else {
            tmp.persist(path)?;
        }
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}
fn transaction<'a>(
    ops: &'a [Operation],
    actions: &desktop::Changes,
    seal: Option<&'a Operation>,
) -> Result<()> {
    let mut settings_applied = 0;
    let mut applied: Vec<&Operation> = vec![];
    let mut created = Vec::new();
    let result = (|| {
        let mut publish = |item: &'a Operation| -> Result<()> {
            if inspect(&item.path)? != item.old {
                return Err(format!("{} changed during installation.", item.path.display()).into());
            }
            if let Some(parent) = item.path.parent()
                && item.new.is_some()
                && !parent.exists()
            {
                fs::create_dir_all(parent)?;
                created.push(parent.to_owned());
            }
            write(&item.path, item.new.as_ref(), item.old.is_none())?;
            applied.push(item);
            if inspect(&item.path)? != item.new {
                return Err(format!("Verification failed for {}", item.path.display()).into());
            }
            Ok(())
        };
        for item in ops {
            publish(item)?;
        }
        actions.apply(&mut settings_applied)?;
        if let Some(receipt) = seal {
            publish(receipt)?;
        }
        Ok(())
    })();
    if result.is_err() {
        actions.rollback(settings_applied);
        for item in applied.into_iter().rev() {
            let untouched = inspect(&item.path).is_ok_and(|v| v == item.new);
            if !untouched || write(&item.path, item.old.as_ref(), item.new.is_none()).is_err() {
                eprintln!("Check this path before retrying: {}", item.path.display());
            }
        }
        for dir in created.iter().rev() {
            // Only directories created by this transaction, only when empty.
            let _ = fs::remove_dir(dir);
        }
    }
    result
}
fn prepare(
    product: &Product,
    files: Vec<Artifact>,
    old: Option<&Manifest>,
    pending: Option<&Manifest>,
    remove: bool,
) -> Result<(Manifest, Vec<Operation>)> {
    let mut manifest = Manifest::default();
    let mut ops = vec![];
    let receipts = [old, pending];
    if receipts
        .iter()
        .flatten()
        .any(|m| m.files.keys().any(|n| !files.iter().any(|f| f.name == n)))
    {
        return Err("Unknown files in the install receipt. Use the matching installer.".into());
    }
    if old.is_none() && pending.is_none() && fs::symlink_metadata(product.extension()).is_ok() {
        return Err(
            "A GNOME companion directory already exists without a matching receipt.".into(),
        );
    }
    if fs::symlink_metadata(product.extension()).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("The companion folder is a symbolic link.".into());
    }
    for f in files {
        let previous = inspect(&f.dest)?;
        let hash = digest(&f.bytes);
        if let Some(existing) = &previous {
            let stored = digest(&existing.bytes);
            if !receipts
                .iter()
                .flatten()
                .any(|m| m.files.get(f.name) == Some(&stored))
            {
                return Err(format!(
                    "Leaving modified or unmanaged file untouched: {}",
                    f.dest.display()
                )
                .into());
            }
        }
        manifest.files.insert(f.name.to_string(), hash);
        let next = (!remove).then_some(Snapshot {
            bytes: f.bytes,
            mode: f.mode,
        });
        if previous != next {
            ops.push(Operation {
                path: f.dest,
                old: previous,
                new: next,
            });
        }
    }
    Ok((manifest, ops))
}
pub fn run(action: &str) -> Result<()> {
    let product = Product {
        bin: glib::home_dir().join(".local/bin/linux-powertoys"),
        data: glib::user_data_dir(),
    };
    let receipt = product.receipt();
    let dir = receipt
        .parent()
        .ok_or("No local application data directory.")?;
    let remove = action == "uninstall";
    let check = action == "doctor";
    if !dir.is_absolute() {
        return Err("Use an absolute data directory.".into());
    }
    if !remove && !check {
        fs::create_dir_all(dir)?;
    }
    let lock = fs::File::open(dir).map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            "No per-user installation found.".to_owned()
        } else {
            e.to_string()
        }
    })?;
    lock.try_lock()
        .map_err(|_| "Another install is in progress.")?;
    let receipt_before = inspect(&receipt)?;
    let original = receipt_before
        .as_ref()
        .map(|s| serde_json::from_slice::<Manifest>(&s.bytes))
        .transpose()?;
    let pending_path = dir.join("pending.json");
    let journal = inspect(&pending_path)?;
    let pending = journal
        .as_ref()
        .map(|s| serde_json::from_slice::<Manifest>(&s.bytes))
        .transpose()?;
    if check && pending.is_some() {
        return Err("Interrupted installation. Run install again to finish.".into());
    }
    if original.is_none() && pending.is_none() && (remove || check) {
        return Err("No per-user installation found.".into());
    }
    let desktop = Desktop::new(&product.bin)?;
    let files = product.artifacts(&std::env::current_exe()?)?;
    let (mut manifest, changes) =
        prepare(&product, files, original.as_ref(), pending.as_ref(), remove)?;
    if check {
        desktop.status();
        if !changes.is_empty() {
            return Err("Some installed files are missing or differ from this build. Run install to repair.".into());
        }
        println!(
            "Verified {} installed files, including {}",
            manifest.files.len(),
            product.bin.display()
        );
        return Ok(());
    }
    let session = desktop.plan(original.as_ref(), pending.as_ref(), &mut manifest, remove)?;
    let after = if remove {
        None
    } else {
        Some(Snapshot {
            mode: 0o600,
            bytes: serde_json::to_vec_pretty(&manifest)?,
        })
    };
    // Establish ownership before the first copy, and keep the last complete
    // receipt until all data and GNOME settings are in place. After a crash a
    // retry accepts the exact previous and pending content, nothing else.
    if !remove && after != receipt_before {
        if let Some(prior) = &pending {
            if prior != &manifest {
                return Err(
                    "Finish the interrupted install with its original build or uninstall it first."
                        .into(),
                );
            }
        } else {
            write(&pending_path, after.as_ref(), true)?;
            lock.sync_all()?;
        }
    }
    let seal = Operation {
        path: receipt.clone(),
        old: receipt_before,
        new: after,
    };
    let commit = (seal.old != seal.new).then_some(&seal);
    transaction(&changes, &session, commit)?;
    if journal.is_some() || (!remove && commit.is_some()) {
        fs::remove_file(&pending_path)?;
    }
    lock.sync_all()?;
    if remove {
        for path in [product.extension(), dir.to_path_buf()] {
            if let Err(e) = fs::remove_dir(&path)
                && !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty)
            {
                eprintln!("Could not remove empty directory {}: {e}", path.display());
            }
        }
        println!("Removed Linux PowerToys. Saved layouts and preferences are unchanged.");
    } else {
        println!(
            "Installed Linux PowerToys {} in {}",
            env!("CARGO_PKG_VERSION"),
            product.bin.display()
        );
        desktop.status();
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn test_file(path: &Path, name: &'static str, bytes: &[u8]) -> Artifact {
        Artifact {
            name,
            dest: path.join(name),
            bytes: bytes.to_vec(),
            mode: 0o644,
        }
    }
    #[test]
    fn interrupted_copy_restores_only_owned_files() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        let product = Product {
            bin: p.join("bin"),
            data: p.into(),
        };
        let files = vec![test_file(p, "one", b"a"), test_file(p, "two", b"b")];
        let (_, ops) = prepare(&product, files, None, None, false).unwrap();
        fs::write(p.join("two"), b"racing writer").unwrap();
        assert!(transaction(&ops, &desktop::Changes::default(), None).is_err());
        assert!(!p.join("one").exists());
        assert_eq!(fs::read(p.join("two")).unwrap(), b"racing writer");
    }
    #[test]
    fn retry_after_late_failure_reclaims_only_our_own_companion_directory() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        let product = Product {
            bin: p.join("bin"),
            data: p.into(),
        };
        let ext = product.extension();
        let files = || {
            vec![
                test_file(&ext, "geometry.js", b"// fixture"),
                test_file(p, "two", b"b"),
            ]
        };
        let (_, ops) = prepare(&product, files(), None, None, false).unwrap();
        fs::write(p.join("two"), b"racing writer").unwrap();
        assert!(transaction(&ops, &desktop::Changes::default(), None).is_err());
        assert_eq!(fs::read(p.join("two")).unwrap(), b"racing writer");
        fs::remove_file(p.join("two")).unwrap();
        assert!(prepare(&product, files(), None, None, false).is_ok());
        fs::create_dir_all(&ext).unwrap();
        fs::write(ext.join("third-party"), b"leave me").unwrap();
        assert!(prepare(&product, files(), None, None, false).is_err());
    }
    #[test]
    fn retry_accepts_only_recorded_writes_and_pre_upgrade_content() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        let product = Product {
            bin: p.join("bin"),
            data: p.into(),
        };
        let old = || vec![test_file(p, "bin", b"old"), test_file(p, "other", b"old")];
        let new = || vec![test_file(p, "bin", b"new"), test_file(p, "other", b"new")];
        let (first, _) = prepare(&product, old(), None, None, false).unwrap();
        let (pending, ops) = prepare(&product, new(), None, None, false).unwrap();
        write(&ops[0].path, ops[0].new.as_ref(), true).unwrap();
        let (_, absent) = prepare(&product, new(), None, Some(&pending), false).unwrap();
        assert_eq!(absent.len(), 1);
        fs::write(p.join("other"), b"old").unwrap();
        let retry = || prepare(&product, new(), Some(&first), Some(&pending), false);
        assert_eq!(retry().unwrap().1.len(), 1);
        fs::write(p.join("other"), b"my changes").unwrap();
        assert!(retry().is_err());
    }
    #[test]
    fn upgrade_refuses_unknown_files_including_links() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        let product = Product {
            bin: p.join("bin"),
            data: p.into(),
        };
        let files = || vec![test_file(p, "one", b"hello")];
        fs::write(p.join("one"), b"hello").unwrap();
        assert!(prepare(&product, files(), None, None, false).is_err());
        let mut m = Manifest::default();
        m.files.insert("one".into(), digest(b"hello"));
        assert!(prepare(&product, files(), Some(&m), None, true).is_ok());
        fs::write(p.join("one"), b"change").unwrap();
        assert!(prepare(&product, files(), Some(&m), None, true).is_err());
        let other = || vec![test_file(p, "link", b"test")];
        std::os::unix::fs::symlink(p.join("one"), p.join("link")).unwrap();
        assert!(prepare(&product, other(), None, None, false).is_err());
    }
}
