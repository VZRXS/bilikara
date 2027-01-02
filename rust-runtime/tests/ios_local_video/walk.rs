// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use crate::{
    Temporary,
    activity::{Activity, Event},
    files::Target,
    unix::{self, Resource},
};
use bilikara_runtime::native_host::local_source::{Cancel, Failure};
use std::{
    ffi::CString,
    fs,
    io::{Read, Seek, SeekFrom, Write},
    os::unix::{ffi::OsStrExt, fs::symlink},
    path::Path,
    sync::Arc,
};

fn target<'a>(base: &'a Path, path: &'a str) -> Target<'a> {
    Target {
        base,
        path: path.into(),
        id: path,
    }
}

fn resource(path: &Path) -> Result<Resource, Failure> {
    Ok(Resource {
        volume: Some("volume-one".into()),
        not_downloaded: path.ends_with("cloud.mp4"),
    })
}

#[test]
fn descriptors_are_seekable_read_only_and_keep_their_own_binding() {
    let dir = Temporary::new();
    let base = dir.0.join("library");
    let folder = base.join("合集");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("test.mp4");
    fs::write(&path, b"0123456789").unwrap();
    let child = target(&base, "合集/test.mp4");
    let whole = target(&path, ".");
    assert_eq!(unix::checked_path(&child).unwrap(), path);
    assert_eq!(unix::checked_path(&whole).unwrap(), path);
    let info = unix::info(&child, resource).unwrap();
    assert_eq!(info.name, "test.mp4");
    assert_eq!(info.size, Some(10));
    assert!(info.modified_ms.is_some_and(|t| t > 0));
    assert_eq!(
        info.identity,
        unix::info(&whole, resource).unwrap().identity
    );
    assert!(!info.identity.contains("test"));
    let other_volume = unix::info(&whole, |_| {
        Ok(Resource {
            volume: Some("volume-two".into()),
            not_downloaded: false,
        })
    })
    .unwrap();
    assert_ne!(other_volume.identity, info.identity);
    let mut file = unix::open(&child).unwrap();
    assert!(file.write_all(b"rejected").is_err());
    fs::rename(&path, folder.join("before.mp4")).unwrap();
    fs::write(&path, b"replacement").unwrap();
    assert_ne!(
        info.identity,
        unix::info(&child, resource).unwrap().identity
    );
    file.seek(SeekFrom::Start(4)).unwrap();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"456789");
    assert_eq!(fs::read(folder.join("before.mp4")).unwrap(), b"0123456789");
    assert_eq!(fs::read(path).unwrap(), b"replacement");
}

#[test]
fn links_are_skipped_in_a_listing_and_refused_at_the_root_parent_and_leaf() {
    let dir = Temporary::new();
    let library = dir.0.join("library");
    let outside = dir.0.join("other");
    fs::create_dir(&library).unwrap();
    fs::create_dir(&outside).unwrap();
    let file = outside.join("test.mp4");
    fs::write(&file, b"outside").unwrap();
    symlink(&outside, library.join("folder")).unwrap();
    symlink(&file, library.join("test.mp4")).unwrap();
    let root_link = library.join("folder");
    for bad in [
        target(&library, "folder/test.mp4"),
        target(&library, "test.mp4"),
        target(&root_link, "test.mp4"),
        target(&root_link, "."),
        target(&library, "../other/test.mp4"),
        target(&library, "/other/test.mp4"),
    ] {
        assert!(unix::checked_path(&bad).is_err());
        assert!(unix::info(&bad, |_| panic!()).is_err());
        assert!(unix::open(&bad).is_err());
    }
    let read = Arc::new(Activity::default())
        .begin(&Cancel::default())
        .unwrap();
    assert!(
        unix::list(&target(&library, "."), &read, |_| panic!())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn directory_reports_videos_covers_undownloaded_items_and_pipes_without_opening_them() {
    let dir = Temporary::new();
    let folder = dir.0.join("tree");
    fs::create_dir(&folder).unwrap();
    for name in [
        "花.mp4",
        "花.png",
        "花.jpg",
        "cloud.mp4",
        ".missing.mp4.icloud",
        // No ID can hold it. It must not hide its neighbours.
        "AC\\DC.mp4",
    ] {
        fs::write(folder.join(name), b"placeholder").unwrap();
    }
    #[cfg(target_os = "linux")]
    fs::write(
        folder.join(std::ffi::OsStr::from_bytes(b"not-utf8-\xff.mp4")),
        b"placeholder",
    )
    .unwrap();
    let fifo = CString::new(folder.join("pipe.mp4").as_os_str().as_bytes()).unwrap();
    // SAFETY: temporary, NUL-terminated path. No writer is ever connected.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let read = Arc::new(Activity::default())
        .begin(&Cancel::default())
        .unwrap();
    let rows = unix::list(&target(&dir.0, "tree"), &read, resource).unwrap();
    assert_eq!(rows.len(), 6);
    let find = |name: &str| rows.iter().find(|d| d.name == name).unwrap();
    for name in ["花.mp4", "花.jpg", "花.png"] {
        let item = find(name);
        assert_eq!(item.id, format!("tree/{name}"));
        assert!(item.issue.is_none());
        assert_eq!(
            item.identity,
            unix::info(&target(&dir.0, &item.id), resource)
                .unwrap()
                .identity
        );
    }
    assert_eq!(find("missing.mp4").id, "tree/.missing.mp4.icloud");
    for name in ["cloud.mp4", "missing.mp4"] {
        assert_eq!(find(name).issue, Some(Failure::NotDownloaded));
        assert_eq!(find(name).size, None);
    }
    assert_eq!(find("pipe.mp4").issue, Some(Failure::Unseekable));
    assert_eq!(
        unix::open(&target(&folder, "pipe.mp4")).err(),
        Some(Failure::Unseekable)
    );
}

#[test]
fn listing_a_directory_that_changes_is_cancelled_or_loses_metadata_never_means_empty() {
    let dir = Temporary::new();
    let folder = dir.0.join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("one.mp4"), b"a").unwrap();
    let root = target(&folder, ".");
    let activity = Arc::new(Activity::default());
    let read = activity.begin(&Cancel::default()).unwrap();
    assert_eq!(
        unix::list(&root, &read, |_| Err(Failure::Offline)).err(),
        Some(Failure::Offline)
    );
    let swapped = unix::list(&root, &read, |_| {
        fs::rename(&folder, dir.0.join("retired")).unwrap();
        fs::create_dir(&folder).unwrap();
        Ok(Resource::default())
    });
    assert_eq!(swapped.err(), Some(Failure::Read));
    fs::write(folder.join("late.mp4"), b"late").unwrap();
    let interrupted = unix::list(&root, &read, |path| {
        activity.report(Event::Background(true), |_| {});
        activity.report(Event::Background(false), |_| {});
        resource(path)
    });
    assert_eq!(interrupted.err(), Some(Failure::Cancelled));
    assert_eq!(
        unix::list(&target(&folder, "gone"), &read, resource).err(),
        Some(Failure::Cancelled)
    );
    assert!(matches!(
        unix::info(&target(&folder, "gone"), resource),
        Err(Failure::Missing)
    ));
}
