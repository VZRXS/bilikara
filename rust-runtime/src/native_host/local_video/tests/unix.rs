// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::native_host::local_video::protection::{Operation, check_file, check_path, startup};

// Only the stored mount identity is synthesized. All inode/mtime, access,
// hard link and traversal checks use the actual filesystem.
fn simulate_saved_mount(f: &Fixture, library: &Library, number: u64) -> Library {
    let mut tx = Transaction::new(&library.registry);
    for (i, root) in library.registry.roots.iter().enumerate() {
        let grant = Arc::make_mut(&mut tx.next.roots[i].grant);
        grant.chain.last_mut().unwrap().simulate_remount(number);
        let mut old = storage::load_index(&f.dir, root).unwrap();
        for entry in old.values_mut() {
            let mut row = entry.revised(entry.result, entry.issue);
            for parent in &mut row.locator.parents {
                parent.simulate_remount(number);
            }
            row.version.object.simulate_remount(number);
            *entry = Arc::new(row);
        }
        tx.index(&f.dir, &root.root_id, &old).unwrap();
    }
    tx.publish(&f.dir, &library.registry).unwrap();
    Library::load(&f.dir).unwrap()
}

#[cfg(target_os = "linux")]
mod fat;

#[test]
fn changed_or_unavailable_volume_reuses_ids_only_after_relative_version_proof() {
    for number in [0, u64::MAX] {
        let f = Fixture::new();
        let sub = f.source.join("sub");
        fs::create_dir(&sub).unwrap();
        let path = sub.join("same.mp4");
        fs::write(&path, b"original").unwrap();
        let mut lib = f.library(&[&f.source, &path]);
        let probe = Counter::default();
        f.scan(&mut lib, &probe).unwrap();
        let before = first(&mut lib, "same");
        let original = lib.registry.roots[0].grant.clone();
        let mut loaded = simulate_saved_mount(&f, &lib, number);
        let count = probe.calls();
        f.scan(&mut loaded, &probe).unwrap();
        assert_eq!(probe.calls(), count);
        assert_eq!(first(&mut loaded, "same"), before);
        let mut persisted = Library::load(&f.dir).unwrap();
        assert!(persisted.registry.roots[0].grant == original);
        assert_eq!(first(&mut persisted, "same"), before);
        let mut changed = simulate_saved_mount(&f, &persisted, number);
        fs::write(&path, b"now longer").unwrap();
        assert_eq!(f.scan(&mut changed, &probe), Err(Reason::SourceChanged));
        assert_eq!(first(&mut changed, "same")["reason"], "source_changed");
        assert_eq!(probe.calls(), count);
    }
}

#[test]
fn volume_fallback_rejects_renamed_file_or_changed_timestamp_or_root_inode() {
    for variant in ["name", "mtime", "root"] {
        let f = Fixture::new();
        let path = f.source.join("song.mp4");
        fs::write(&path, b"original").unwrap();
        let mut lib = f.library(&[&f.source]);
        f.scan(&mut lib, &PendingProbe).unwrap();
        let mut old = simulate_saved_mount(&f, &lib, u64::MAX);
        match variant {
            "name" => fs::rename(&path, f.source.join("other.mp4")).unwrap(),
            "mtime" => File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
                .unwrap(),
            _ => {
                let old = f.base.join("previous-root");
                fs::rename(&f.source, &old).unwrap();
                fs::create_dir(&f.source).unwrap();
                fs::rename(old.join("song.mp4"), &path).unwrap();
            }
        }
        assert_eq!(
            f.scan(&mut old, &PendingProbe),
            Err(Reason::SourceChanged),
            "{variant}"
        );
        assert_eq!(old.list()["roots"][0]["reason"], "source_changed");
    }
}

#[test]
fn before_a_remount_scan_hard_links_and_tree_boundaries_are_still_protected() {
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    let cache = f.dir.join("cache");
    let job = cache.join("job");
    fs::create_dir_all(&job).unwrap();
    fs::write(&song, b"original").unwrap();
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &PendingProbe).unwrap();
    let _old = simulate_saved_mount(&f, &lib, u64::MAX);
    let alias = job.join("alias.txt");
    fs::hard_link(&song, &alias).unwrap();
    assert_eq!(
        check_file(&f.dir, &File::open(&alias).unwrap()),
        Err(Reason::Overlap)
    );
    assert_eq!(
        check_path(&f.dir, &alias, Operation::Save),
        Err(Reason::Overlap)
    );
    assert_eq!(
        check_path(&f.dir, &f.source.join("new"), Operation::Save),
        Err(Reason::Overlap)
    );
    assert_eq!(
        check_path(&f.dir, &cache, Operation::Replace),
        Err(Reason::Overlap)
    );
    let (lib, cleanup) = startup(&f.dir, None);
    assert!(!cleanup.permits(&job));
    assert!(cleanup.permits(&cache.join("other")));
    assert_eq!(lib.list()["roots"][0]["reason"], "overlap");
    assert_eq!(fs::read(song).unwrap(), b"original");
}

#[test]
fn metadata_and_ancestor_checks_need_no_read_access_on_a_searchable_parent() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let parent = f.source.join("private");
    let sub = parent.join("selected");
    fs::create_dir_all(&sub).unwrap();
    let file = sub.join("track.mp4");
    fs::write(&file, b"ok").unwrap();
    let permissions = fs::metadata(&parent).unwrap().permissions();
    // The test process owns its synthetic directory, so 0711 would leave
    // it readable. On a POSIX filesystem even the owner gets search only.
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o111)).unwrap();
    // SAFETY: geteuid only reports the effective UID of this process.
    if fs::metadata(&parent).unwrap().permissions().mode() & 0o400 == 0
        && unsafe { libc::geteuid() } != 0
    {
        assert_eq!(
            fs::read_dir(&parent).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }
    let mut lib = f.library(&[&sub]);
    let probe = Counter::default();
    f.scan(&mut lib, &probe).unwrap();
    assert_eq!(
        check_path(&f.dir, &file, Operation::Save),
        Err(Reason::Overlap)
    );
    assert_eq!(probe.calls(), 1);
    fs::set_permissions(&parent, permissions).unwrap();
}
