use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Barrier;

use rustix::fs::{CWD, Mode, OFlags, mkfifoat};
use tempfile::TempDir;

use crate::filesystem::{Source, exact_equal, open_path};
use crate::rename::publish;
use crate::*;

fn fixture() -> TempDir {
    tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap()
}

fn sample(dir: &Path, name: &str, contents: &[u8]) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, contents).unwrap();
    path
}

#[test]
fn preview_composes_rules_in_order_and_keeps_extension() {
    let temp = fixture();
    let paths = [
        sample(temp.path(), "  Annual.DRAFT.TAR.Gz", b"a"),
        sample(temp.path(), ".profile", b"b"),
    ];
    let rules = RenameRules {
        prefix: "Team_".into(),
        suffix: "_v1".into(),
        replacement: Some(LiteralReplacement {
            find: "DRAFT".into(),
            replace_with: "Published café".into(),
        }),
        regex: false,
        case: NameCase::Slug,
        numbering: Some(Numbering {
            start: 9,
            width: 3,
            separator: "_".into(),
        }),
        preserve_extension: true,
    };

    let plan = preview_rename(&paths, &rules).unwrap();
    assert_eq!(plan.entries()[0].source, paths[0]);
    assert_eq!(
        plan.entries()[0].target_name,
        "Team_annual-published-café-tar_v1_009.Gz"
    );
    assert_eq!(plan.entries()[1].target_name, "Team_profile_v1_010");
    let rules = RenameRules {
        case: NameCase::Upper,
        preserve_extension: false,
        ..RenameRules::default()
    };
    let plan = preview_rename(&paths, &rules).unwrap();
    assert_eq!(plan.entries()[0].target_name, "  ANNUAL.DRAFT.TAR.GZ");
    assert_eq!(plan.entries()[1].target_name, ".PROFILE");
}

#[test]
fn rejects_collisions_and_numbering_resolves_them_in_selection_order() {
    let temp = fixture();
    let upper = sample(temp.path(), "One.txt", b"first");
    let lower = sample(temp.path(), "one.txt", b"second");
    let paths = [lower.clone(), upper.clone()];
    let mut rules = RenameRules {
        case: NameCase::Lower,
        ..RenameRules::default()
    };
    assert!(matches!(
        preview_rename(&paths, &rules),
        Err(FileLabError::NameCollision { name, first, second })
            if name == "one.txt" && first == lower && second == upper
    ));

    rules.numbering = Some(Numbering::default());
    let plan = preview_rename(&paths, &rules).unwrap();
    assert_eq!(plan.entries()[0].target_name, "one-01.txt");
    assert_eq!(plan.entries()[1].target_name, "one-02.txt");
    rules.numbering.as_mut().unwrap().start = u64::MAX;
    assert!(matches!(
        preview_rename(&paths, &rules),
        Err(FileLabError::NumberingOverflow)
    ));
}

#[test]
fn filename_validation_obeys_component_and_byte_boundaries() {
    let temp = fixture();
    let selected = [sample(temp.path(), "original", b"x")];
    for name in [
        "",
        ".",
        "..",
        "../other",
        "/absolute",
        "a/b",
        "nul\0",
        "control\n",
    ] {
        let rules = RenameRules {
            replacement: Some(LiteralReplacement {
                find: "original".into(),
                replace_with: name.into(),
            }),
            ..RenameRules::default()
        };
        assert!(
            matches!(
                preview_rename(&selected, &rules),
                Err(FileLabError::InvalidTargetName { .. })
            ),
            "{name:?}"
        );
    }
    for count in 120..=130 {
        let prefix = "é".repeat(count);
        let fits = prefix.len() + "original".len() <= 255;
        let rules = RenameRules {
            prefix,
            ..RenameRules::default()
        };
        assert_eq!(preview_rename(&selected, &rules).is_ok(), fits, "{count}");
    }
    let rules = RenameRules {
        replacement: Some(LiteralReplacement {
            find: String::new(),
            replace_with: "x".into(),
        }),
        ..RenameRules::default()
    };
    assert!(matches!(
        preview_rename(&selected, &rules),
        Err(FileLabError::EmptySearch)
    ));
}

#[test]
fn export_writes_copies_to_a_new_directory_and_keeps_sources() {
    let temp = fixture();
    let first = sample(temp.path(), "One.txt", b"first");
    let second = sample(temp.path(), "Two.jpg", b"second");
    let rules = RenameRules {
        prefix: "new-".into(),
        ..RenameRules::default()
    };
    let plan = preview_rename(&[first.clone(), second.clone()], &rules).unwrap();
    let out = temp.path().join("export");
    assert_eq!(
        export_copies(&plan, &out, &CancellationToken::new()).unwrap(),
        ExportReport {
            output_dir: out.clone(),
            files: 2,
            bytes: 11
        }
    );
    assert_eq!(fs::read(out.join("new-One.txt")).unwrap(), b"first");
    assert_eq!(fs::read(out.join("new-Two.jpg")).unwrap(), b"second");
    assert_eq!(fs::read(&first).unwrap(), b"first");
    assert_eq!(fs::read(second).unwrap(), b"second");
    let original_inode = fs::metadata(first).unwrap().ino();
    let copy_mode = fs::metadata(out.join("new-One.txt")).unwrap();
    assert_ne!(original_inode, copy_mode.ino());
    assert_eq!(copy_mode.mode() & 0o077, 0);
    assert_eq!(fs::metadata(out).unwrap().mode() & 0o077, 0);
}

#[test]
fn existing_output_directory_file_and_symlink_are_refused() {
    let temp = fixture();
    let source = sample(temp.path(), "source", b"contents");
    let plan = preview_rename(&[source], &RenameRules::default()).unwrap();
    let directory = temp.path().join("directory");
    fs::create_dir(&directory).unwrap();
    let marker = sample(&directory, "source", b"keep");
    let file = sample(temp.path(), "file", b"original");
    let link = temp.path().join("link");
    symlink(temp.path().join("missing"), &link).unwrap();
    for output in [&directory, &file, &link] {
        assert!(matches!(
            export_copies(&plan, output, &CancellationToken::new()),
            Err(FileLabError::OutputExists(path)) if &path == output
        ));
    }
    assert_eq!(fs::read(marker).unwrap(), b"keep");
    assert_eq!(fs::read(file).unwrap(), b"original");
    assert!(fs::symlink_metadata(link).unwrap().is_symlink());
}

#[test]
fn publication_refuses_an_empty_directory_created_after_preflight() {
    let temp = fixture();
    let staged = temp.path().join("stage");
    let target = temp.path().join("output");
    fs::create_dir(&staged).unwrap();
    let copy = sample(&staged, "file", b"contents");
    let parent = open_path(temp.path(), OFlags::DIRECTORY).unwrap();

    assert!(!target.exists());
    fs::create_dir(&target).unwrap();
    let inode = fs::metadata(&target).unwrap().ino();
    assert!(matches!(
        publish(&parent, OsStr::new("stage"), OsStr::new("output"), &target),
        Err(FileLabError::OutputExists(path)) if path == target
    ));
    assert_eq!(fs::metadata(&target).unwrap().ino(), inode);
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
    assert_eq!(fs::read(copy).unwrap(), b"contents");
}

#[test]
fn two_exports_to_one_destination_publish_only_one_complete_batch() {
    let temp = fixture();
    let first = sample(temp.path(), "first", &vec![1; 100_000]);
    let second = sample(temp.path(), "second", &vec![2; 100_000]);
    let plans =
        [first, second].map(|path| preview_rename(&[path], &RenameRules::default()).unwrap());
    let output = temp.path().join("output");
    let start = Barrier::new(2);
    let results = std::thread::scope(|scope| {
        let jobs = plans.each_ref().map(|plan| {
            scope.spawn(|| {
                start.wait();
                export_copies(plan, &output, &CancellationToken::new())
            })
        });
        jobs.map(|job| job.join().unwrap())
    });
    let [a, b] = results;
    let expected = match (a, b) {
        (Ok(_), Err(FileLabError::OutputExists(_))) => "first",
        (Err(FileLabError::OutputExists(_)), Ok(_)) => "second",
        result => panic!("unexpected exports {result:?}"),
    };
    assert_eq!(fs::read_dir(&output).unwrap().count(), 1);
    assert_eq!(
        fs::read(output.join(expected)).unwrap(),
        fs::read(temp.path().join(expected)).unwrap()
    );
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 3);
}

#[test]
fn symlinks_at_any_component_and_special_sources_are_refused() {
    let temp = fixture();
    let data = temp.path().join("data");
    fs::create_dir(&data).unwrap();
    let original = sample(&data, "input", b"saved");
    let directory_link = temp.path().join("directory-link");
    symlink(&data, &directory_link).unwrap();
    let file_link = temp.path().join("file-link");
    symlink(&original, &file_link).unwrap();
    for source in [directory_link.join("input"), file_link] {
        assert!(matches!(
            preview_rename(std::slice::from_ref(&source), &RenameRules::default()),
            Err(FileLabError::SymbolicLink(_))
        ));
        assert!(matches!(
            find_duplicates(
                &[source],
                DuplicateOptions::default(),
                &CancellationToken::new()
            ),
            Err(FileLabError::SymbolicLink(_))
        ));
    }

    let fifo = temp.path().join("fifo");
    mkfifoat(CWD, &fifo, Mode::RUSR | Mode::WUSR).unwrap();
    for source in [&fifo, &data] {
        assert!(matches!(
            preview_rename(std::slice::from_ref(source), &RenameRules::default()),
            Err(FileLabError::NotRegularFile(_))
        ));
        assert!(matches!(
            find_duplicates(
                std::slice::from_ref(source),
                DuplicateOptions::default(),
                &CancellationToken::new()
            ),
            Err(FileLabError::NotRegularFile(_))
        ));
    }
    let plan = preview_rename(&[original], &RenameRules::default()).unwrap();
    assert!(matches!(
        export_copies(
            &plan,
            directory_link.join("export"),
            &CancellationToken::new()
        ),
        Err(FileLabError::SymbolicLink(_))
    ));
    assert!(!data.join("export").exists());
}

#[test]
fn replacing_a_source_after_preview_discards_the_partial_batch() {
    let temp = fixture();
    let first = sample(temp.path(), "first", b"keep first");
    let source = sample(temp.path(), "source", b"keep draft");
    let replacement = sample(temp.path(), "replacement", b"other draft");
    let plan = preview_rename(&[first.clone(), source.clone()], &RenameRules::default()).unwrap();
    let old_source = temp.path().join("previous");
    fs::rename(&source, &old_source).unwrap();
    fs::rename(replacement, &source).unwrap();
    let out = temp.path().join("output");
    assert!(matches!(
        export_copies(&plan, &out, &CancellationToken::new()),
        Err(FileLabError::SourceChanged(path)) if path == source
    ));
    assert!(!out.exists());
    assert_eq!(fs::read(first).unwrap(), b"keep first");
    assert_eq!(fs::read(source).unwrap(), b"other draft");
    assert_eq!(fs::read(old_source).unwrap(), b"keep draft");
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 3);
}

#[test]
fn fingerprints_and_duplicate_groups_are_deterministic() {
    let temp = fixture();
    let a = sample(temp.path(), "a", b"abc");
    let b = sample(temp.path(), "b", b"ABC");
    let c = sample(temp.path(), "c", b"abc");
    let d = sample(temp.path(), "d", b"ABC");
    let empty_a = sample(temp.path(), "empty-a", b"");
    let empty_b = sample(temp.path(), "empty-b", b"");
    let paths = [a.clone(), b, c, a.clone(), d, empty_a, empty_b];
    let digest_abc = [
        0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22,
        0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00,
        0x15, 0xad,
    ];
    for exact in [false, true] {
        let report = find_duplicates(
            &paths,
            DuplicateOptions { exact },
            &CancellationToken::new(),
        )
        .unwrap();
        assert_eq!(report.fingerprints.len(), 6);
        assert_eq!(
            report.fingerprints[0],
            Fingerprint {
                path: a.clone(),
                bytes: 3,
                sha256: digest_abc
            }
        );
        assert_eq!(report.fingerprints[4].bytes, 0);
        assert_eq!(report.groups, [vec![0, 2], vec![1, 3], vec![4, 5]]);
    }
}

#[test]
fn preview_refuses_non_utf8_names_before_filesystem_lookup() {
    let temp = fixture();
    let path = temp.path().join(OsString::from_vec(vec![0xff]));
    assert!(matches!(
        preview_rename(std::slice::from_ref(&path), &RenameRules::default()),
        Err(FileLabError::NonUtf8Name(rejected)) if rejected == path
    ));
}

#[test]
fn exact_comparison_finds_a_difference_after_the_first_chunk() {
    let temp = fixture();
    let mut bytes = vec![17; 80_000];
    let first = Source::snapshot(sample(temp.path(), "first", &bytes)).unwrap();
    let copy = Source::snapshot(sample(temp.path(), "copy", &bytes)).unwrap();
    bytes[79_999] = 18;
    let second = Source::snapshot(sample(temp.path(), "second", &bytes)).unwrap();
    let cancel = CancellationToken::new();
    assert!(exact_equal(&first, &copy, &cancel).unwrap());
    assert!(!exact_equal(&first, &second, &cancel).unwrap());
}

#[test]
fn cancellation_checks_the_shared_signal_before_work_and_between_chunks() {
    let temp = fixture();
    let source = sample(temp.path(), "source", &vec![3; 80_000]);
    let plan = preview_rename(std::slice::from_ref(&source), &RenameRules::default()).unwrap();
    let snapshot = Source::snapshot(source.clone()).unwrap();
    let cancel = CancellationToken::new();
    let signal = cancel.clone();
    let mut chunks = 0;
    assert!(matches!(
        snapshot.chunks(&cancel, |_| {
            signal.cancel();
            chunks += 1;
            Ok(())
        }),
        Err(FileLabError::Cancelled)
    ));
    assert_eq!(chunks, 1);

    let out = temp.path().join("output");
    assert!(matches!(
        export_copies(&plan, &out, &cancel),
        Err(FileLabError::Cancelled)
    ));
    assert!(matches!(
        find_duplicates(&[source], DuplicateOptions { exact: true }, &cancel),
        Err(FileLabError::Cancelled)
    ));
    assert!(!out.exists());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn regex_preview_supports_captures_and_rejects_invalid_patterns() {
    let temp = fixture();
    let file = sample(temp.path(), "IMG_123.jpg", b"fixture");
    let mut rules = RenameRules {
        replacement: Some(LiteralReplacement {
            find: r"^IMG_(\d+)$".into(),
            replace_with: "Photo-$1".into(),
        }),
        regex: true,
        ..Default::default()
    };
    let plan = preview_rename(std::slice::from_ref(&file), &rules).unwrap();
    assert_eq!(plan.entries()[0].target_name, "Photo-123.jpg");
    rules.replacement.as_mut().unwrap().find = "[".into();
    assert!(matches!(
        preview_rename(&[file], &rules),
        Err(FileLabError::InvalidRegex(_))
    ));
}
