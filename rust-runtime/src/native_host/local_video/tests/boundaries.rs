// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::native_host::local_video::protection::{Managed, Operation, check_file, check_path};

fn tree(path: &Path) -> Result<Grant, Reason> {
    Grant::trial(Kind::Tree, NativePath(path.into()))
}

#[test]
fn long_native_names_and_single_file_grants_do_not_expand_to_neighbours() {
    let f = Fixture::new();
    let long = f
        .source
        .join("日本語🎙".repeat(16))
        .join("测试曲目".repeat(18))
        .join("long-path-".repeat(13));
    assert!(long.to_string_lossy().encode_utf16().count() > 260);
    fs::create_dir_all(&long).unwrap();
    let selected = long.join("初音 - メロディー🎵.Mp4");
    fs::write(&selected, b"first").unwrap();
    fs::write(long.join("邻居.mp4"), b"second").unwrap();
    let mut lib = f.library(&[&selected]);
    let probe = Counter::default();
    f.scan(&mut lib, &probe).unwrap();
    assert_eq!(first(&mut lib, "めろでぃー")["artist"], "初音");
    assert_eq!(query(&mut lib, "")["matched_count"], 1);
    let grant = &lib.registry.roots[0].grant;
    let neighbour = Locator {
        relative: NativePath("邻居.mp4".into()),
        parents: vec![],
        document: None,
    };
    assert!(matches!(
        grant.open(&neighbour),
        Err(Reason::InvalidRequest)
    ));
    fs::rename(&selected, f.base.join("old.mp4")).unwrap();
    fs::write(&selected, b"first").unwrap();
    assert_eq!(f.scan(&mut lib, &probe), Err(Reason::SourceChanged));
    assert_eq!(first(&mut lib, "めろでぃー")["reason"], "source_changed");
    assert_eq!(probe.calls(), 1);
}

#[test]
fn a_root_replaced_after_its_last_entry_does_not_complete_the_walk() {
    let f = Fixture::new();
    fs::write(f.source.join("track.mp4"), b"original").unwrap();
    let grant = tree(&f.source).unwrap();
    let visits = std::cell::Cell::new(0);
    let mut replaced = false;
    let result = grant.enumerate(
        || {
            if visits.get() == 1 && !replaced {
                fs::rename(&f.source, f.base.join("previous")).unwrap();
                fs::create_dir(&f.source).unwrap();
                replaced = true;
            }
            Ok(())
        },
        |_| {
            visits.set(visits.get() + 1);
            Ok(())
        },
    );
    assert_eq!(visits.get(), 1);
    assert!(replaced);
    assert_eq!(result, Err(Reason::SourceChanged));
}

#[test]
fn volume_roots_are_valid_grants_but_cannot_contain_managed_data() {
    let f = Fixture::new();
    let mut volume = tree(&f.source).unwrap();
    // Keep the real anchor identity without reading anything outside the fixture.
    volume.chain.truncate(1);
    volume.path.0 = volume.path.0.ancestors().last().unwrap().to_owned();
    assert!(volume.valid());
    let managed = Managed::new(&f.dir, None).unwrap();
    assert_eq!(managed.admit(&volume), Err(Reason::Overlap));
    // Give this same volume boundary a distinct synthetic identity.
    volume.chain[0] = tree(&f.source).unwrap().key();
    managed.admit(&volume).unwrap();
    volume.kind = Kind::Files;
    assert!(!volume.valid());
}

#[test]
fn relative_inputs_and_replaced_ancestors_never_escape_the_grant() {
    let f = Fixture::new();
    let inner = f.source.join("inside");
    fs::create_dir(&inner).unwrap();
    fs::write(inner.join("song.mp4"), b"original song").unwrap();
    let grant = tree(&f.source).unwrap();
    let mut candidates = Vec::new();
    grant
        .enumerate(
            || Ok(()),
            |c| {
                candidates.push(c);
                Ok(())
            },
        )
        .unwrap();
    let locator = &candidates[0].locator;
    assert!(grant.open(locator).is_ok());
    for bad in [
        PathBuf::from("../outside.mp4"),
        inner.join("song.mp4"),
        PathBuf::from("inside/../song.mp4"),
    ] {
        let attack = Locator {
            relative: NativePath(bad),
            parents: locator.parents.clone(),
            document: None,
        };
        assert!(matches!(grant.open(&attack), Err(Reason::InvalidRequest)));
    }
    for path in [inner.clone(), inner.canonicalize().unwrap()] {
        // PathBuf::push normalizes ".." away for a Windows verbatim prefix.
        // Supply the actual raw component passed to the private channel.
        let mut out = path.into_os_string();
        out.push(std::path::MAIN_SEPARATOR_STR);
        out.push("..");
        assert!(matches!(tree(Path::new(&out)), Err(Reason::InvalidRequest)));
    }
    fs::rename(&inner, f.base.join("retired")).unwrap();
    fs::create_dir(&inner).unwrap();
    fs::write(inner.join("song.mp4"), b"new binding").unwrap();
    assert!(matches!(grant.open(locator), Err(Reason::SourceChanged)));
    fs::rename(&f.source, f.base.join("old-root")).unwrap();
    fs::create_dir(&f.source).unwrap();
    assert!(matches!(
        grant.enumerate(|| Ok(()), |_| Ok(())),
        Err(Reason::SourceChanged)
    ));
}

#[cfg(unix)]
fn redirect(path: &Path, target: &Path) {
    std::os::unix::fs::symlink(target, path).unwrap();
}

#[cfg(windows)]
fn redirect(path: &Path, target: &Path) {
    // A real directory junction needs no symlink privilege or interactive shell.
    use std::os::windows::process::CommandExt;
    let status = std::process::Command::new("powershell.exe")
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command",
            "New-Item -ItemType Junction -Path $env:LINK_PATH -Target $env:LINK_TARGET -ErrorAction Stop | Out-Null"])
        .env("LINK_PATH", path).env("LINK_TARGET",target).status().unwrap();
    assert!(status.success());
}

#[test]
fn a_redirected_cover_store_never_reads_writes_or_removes_in_the_target() {
    let f = Fixture::new();
    let source = f.source.join("one.mp4");
    fs::write(&source, b"synthetic").unwrap();
    fs::write(
        source.with_extension("jpg"),
        super::covers::jpg(20, 20, [90, 10, 90]),
    )
    .unwrap();
    let mut lib = f.library(&[&f.source]);
    let count = Counter::default();
    f.scan(&mut lib, &count).unwrap();
    let item = first(&mut lib, "one");
    let view = lib.snapshot();
    let key = view
        .cover(item["cover_id"].as_str().unwrap(), query::Audience::Host)
        .unwrap();
    let cache = f.dir.join(super::super::cover::DIRECTORY);
    let external = f.base.join("other");
    fs::rename(&cache, &external).unwrap();
    let file = super::covers::images(&external).next().unwrap();
    let original_count = fs::read_dir(&external).unwrap().count();
    let old = fs::read(&file).unwrap();
    redirect(&cache, &external);
    assert!(super::super::cover::read(&f.dir, key).is_none());
    f.scan(&mut lib, &count).unwrap();
    let updated = first(&mut lib, "one");
    assert_eq!(updated["state"], "available");
    // Keep the cached binding for when the real directory returns.
    // The redirected directory must still be inaccessible to GET.
    assert_eq!(updated["cover_id"], item["cover_id"]);
    assert!(super::super::cover::read(&f.dir, key).is_none());
    assert_eq!(count.calls(), 1);
    assert_eq!(fs::read_dir(&external).unwrap().count(), original_count);
    assert_eq!(fs::read(file).unwrap(), old);
}

#[test]
fn redirected_directories_are_never_enumerated_or_reopened() {
    let f = Fixture::new();
    let inner = f.source.join("sub");
    let other = f.base.join("external");
    fs::create_dir(&inner).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(inner.join("song.mp4"), b"original").unwrap();
    fs::write(other.join("song.mp4"), b"not authorized").unwrap();
    let grant = tree(&f.source).unwrap();
    let mut candidates = Vec::new();
    grant
        .enumerate(
            || Ok(()),
            |c| {
                candidates.push(c);
                Ok(())
            },
        )
        .unwrap();
    fs::rename(&inner, f.base.join("was-inside")).unwrap();
    redirect(&inner, &other);
    assert!(tree(&inner).is_err());
    // An explicit *new* selection through a redirected ancestor binds to
    // the chosen native object. The previous tree still cannot follow it.
    let selected = Grant::trial(Kind::Files, NativePath(inner.join("song.mp4"))).unwrap();
    assert_eq!(
        selected.path.0,
        other.join("song.mp4").canonicalize().unwrap()
    );
    assert!(selected.valid());
    assert!(Grant::trial(Kind::Files, NativePath(inner.join("../song.mp4"))).is_err());
    assert!(grant.open(&candidates[0].locator).is_err());
    grant
        .enumerate(|| Ok(()), |_| panic!("followed redirected directory"))
        .unwrap();
    let alias = f.base.join("data-alias");
    redirect(&alias, &f.source);
    assert_eq!(
        alias.canonicalize().unwrap(),
        f.source.canonicalize().unwrap()
    );
    f.library(&[&f.source]);
    for link in [alias, f.base.canonicalize().unwrap().join("data-alias")] {
        assert_eq!(
            check_path(&f.dir, &link.join("new.csv"), Operation::Save),
            Err(Reason::Overlap)
        );
        assert_eq!(
            check_path(&f.dir, &link, Operation::Tree),
            Err(Reason::Overlap)
        );
    }
}

#[cfg(unix)]
#[test]
fn a_symlinked_file_is_not_granted() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let external = f.base.join("outside.mp4");
    fs::write(&external, b"external").unwrap();
    let inside = f.source.join("link.mp4");
    symlink(&external, &inside).unwrap();
    assert!(Grant::trial(Kind::Files, NativePath(inside)).is_err());
}

// The file systems of Apple refuse such a name.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn a_name_that_is_not_utf8_is_listed() {
    use std::os::unix::ffi::OsStringExt;
    let f = Fixture::new();
    let raw = std::ffi::OsString::from_vec(b"raw-\xFE.mp4".to_vec());
    fs::write(f.source.join(raw), b"plain").unwrap();
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &Counter::default()).unwrap();
    let mut loaded = Library::load(&f.dir).unwrap();
    assert_eq!(first(&mut loaded, "")["state"], "available");
}

#[test]
fn managed_locations_and_ancestors_are_rejected_but_siblings_are_allowed() {
    let f = Fixture::new();
    let install = f.base.join("install");
    let backup = f.base.join("legacy-backup");
    let cache = f.dir.join("cache");
    let update = f.base.join("install.incoming-update-123");
    let app = f.base.join("app-data.desktop");
    for dir in [&cache, &install, &backup, &app, &update] {
        fs::create_dir_all(dir.join("sub")).unwrap();
    }
    let managed = Managed::new(&f.dir, Some(&install)).unwrap();
    for dir in [&f.base, &f.dir, &install, &backup, &cache, &app, &update] {
        assert_eq!(managed.admit(&tree(dir).unwrap()), Err(Reason::Overlap));
    }
    let cousin = f.base.join("install-media");
    fs::create_dir(&cousin).unwrap();
    managed.admit(&tree(&cousin).unwrap()).unwrap();
    managed.admit(&tree(&f.source).unwrap()).unwrap();
}

#[test]
fn single_grants_reject_managed_file_aliases_but_allow_unrelated_hard_links() {
    let f = Fixture::new();
    let install = f.base.join("app");
    fs::create_dir(&install).unwrap();
    let original = f.source.join("chosen.mp4");
    fs::write(&original, b"original").unwrap();
    fs::hard_link(&original, f.base.join("outside.bin")).unwrap();
    let managed = Managed::new(&f.dir, Some(&install)).unwrap();
    let check = || {
        managed.trial(
            Kind::Files,
            vec![NativePath(original.clone())],
            &AtomicBool::new(false),
        )
    };
    assert_eq!(check().unwrap().len(), 1);
    fs::hard_link(&original, install.join("application.bin")).unwrap();
    assert!(matches!(check(), Err(Reason::Overlap)));
    assert_eq!(fs::read(original).unwrap(), b"original");
}

#[test]
fn a_redirected_cache_root_cannot_hide_a_moved_source_at_startup() {
    let f = Fixture::new();
    let cache = f.dir.join("cache");
    let elsewhere = f.base.join("elsewhere");
    let job = elsewhere.join(".ear").join("retired");
    fs::create_dir_all(&job).unwrap();
    fs::write(f.source.join("song.mp4"), b"original").unwrap();
    f.library(&[&f.source]);
    redirect(&cache, &elsewhere);
    let moved = job.join("contents");
    fs::rename(&f.source, &moved).unwrap();
    assert_eq!(
        check_path(&f.dir, &cache, Operation::Tree),
        Err(Reason::Overlap)
    );
    let (lib, cleanup) = super::super::protection::startup(&f.dir, None);
    assert_eq!(lib.list()["roots"][0]["reason"], "overlap");
    assert!(!cleanup.permits(&job));
    assert!(!cleanup.permits(&job.canonicalize().unwrap()));
    assert!(!cleanup.permits(&cache.join(".ear/retired")));
    assert!(cleanup.permits(&elsewhere.join(".ear/unrelated")));
    assert_eq!(fs::read(moved.join("song.mp4")).unwrap(), b"original");
}

#[test]
fn a_moved_source_or_aliased_original_inside_another_tree_stops_the_move() {
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &PendingProbe).unwrap();
    let target = f.base.join("to-be-moved");
    let sub = target.join(".nested");
    fs::create_dir_all(&sub).unwrap();
    check_path(&f.dir, &target, Operation::Tree).unwrap();
    let moved = sub.join("previous-source");
    fs::rename(&f.source, &moved).unwrap();
    assert_eq!(
        check_path(&f.dir, &target, Operation::Tree),
        Err(Reason::Overlap)
    );
    fs::rename(&moved, &f.source).unwrap();
    let alias = sub.join("backup.json");
    fs::hard_link(&song, &alias).unwrap();
    assert_eq!(
        check_path(&f.dir, &target, Operation::Tree),
        Err(Reason::Overlap)
    );
    assert_eq!(fs::read(&alias).unwrap(), b"original");
    assert_eq!(fs::read(&song).unwrap(), b"original");
}

#[test]
fn guarded_operations_detect_original_hard_links_and_respect_table_failures() {
    let f = Fixture::new();
    let file = f.source.join("song.mp4");
    fs::write(&file, b"original").unwrap();
    let alias = f.base.join("save-as.txt");
    fs::hard_link(&file, &alias).unwrap();
    for op in [Operation::Tree, Operation::Save] {
        check_path(&f.dir, &f.source, op).unwrap();
        check_path(&f.dir, Path::new("nonexistent"), op).unwrap();
    }
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &PendingProbe).unwrap();
    assert_eq!(
        check_path(&f.dir, &f.base, Operation::Tree),
        Err(Reason::Overlap)
    );
    assert_eq!(
        check_path(&f.dir, &file, Operation::Save),
        Err(Reason::Overlap)
    );
    assert_eq!(
        check_path(&f.dir, &alias, Operation::Save),
        Err(Reason::Overlap)
    );
    assert_eq!(
        check_file(&f.dir, &File::open(&alias).unwrap()),
        Err(Reason::Overlap)
    );
    check_path(&f.dir, &f.base.join("ordinary.csv"), Operation::Save).unwrap();
    assert_eq!(fs::read(file).unwrap(), b"original");
    fs::write(f.dir.join(storage::TABLE), b"PRIVATE-FAILURE").unwrap();
    fs::write(f.dir.join(storage::PREVIOUS), b"PRIVATE-FAILURE").unwrap();
    assert!(matches!(Library::load(&f.dir), Err(Reason::Damaged)));
    assert_eq!(
        check_path(&f.dir, &alias, Operation::Tree),
        Err(Reason::ReadFailed)
    );
    check_path(&f.dir, &alias, Operation::Save).unwrap();
    assert_eq!(
        fs::read(f.dir.join(storage::TABLE)).unwrap(),
        b"PRIVATE-FAILURE"
    );
}
