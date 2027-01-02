// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Real FAT32 and exFAT drives. Windows numbers their root directory 0, which
//! no other filesystem does.
use super::*;
use crate::native_host::local_video::protection::{self, Operation, check_path};

#[cfg(windows)]
#[test]
#[ignore = "requires BILIKARA_TEST_FAT_DRIVES from scripts/mount_fat_drives.ps1"]
fn usb_drives_hold_folders_songs_and_exports() {
    let drives = std::env::var("BILIKARA_TEST_FAT_DRIVES").unwrap();
    assert_eq!(drives.split(';').count(), 2);
    for drive in drives.split(';') {
        holds_folders_songs_and_exports(Path::new(drive));
    }
}

/// The same on the usual filesystem of the machine.
#[test]
fn a_folder_holds_folders_songs_and_exports() {
    let f = Fixture::new();
    holds_folders_songs_and_exports(&f.source);
}

fn holds_folders_songs_and_exports(drive: &Path) {
    let f = Fixture::new();
    let folder = drive.join("卡拉OK");
    fs::create_dir_all(folder.join("Live")).unwrap();
    let song = folder.join("Live").join("初音 - メロディー.mp4");
    fs::write(&song, b"first").unwrap();
    let mut lib = f.library(&[&folder]);
    let probe = Counter::default();
    f.scan(&mut lib, &probe).unwrap();
    assert_eq!(first(&mut lib, "めろでぃー")["artist"], "初音", "{drive:?}");
    // Known files keep their place while others come and go.
    fs::write(folder.join("second.mp4"), b"second").unwrap();
    f.scan(&mut lib, &probe).unwrap();
    assert_eq!(query(&mut lib, "")["matched_count"], 2, "{drive:?}");
    assert_eq!(probe.calls(), 2, "{drive:?}");

    // The whole drive, and one file of it.
    for (kind, path) in [(Kind::Tree, drive), (Kind::Files, song.as_path())] {
        let grant = Grant::trial(kind, NativePath(path.into())).unwrap();
        assert!(grant.valid(), "{path:?}");
    }

    // An export may go there, but never over a song.
    let flag = AtomicBool::new(false);
    let export = protection::save(&f.dir, &drive.join("歌单.csv"), &flag).unwrap();
    assert_eq!(export["ok"], true, "{drive:?}");
    assert_eq!(
        protection::save(&f.dir, &song, &flag).unwrap_err(),
        Reason::Overlap
    );
    assert_eq!(
        check_path(&f.dir, &folder, Operation::Replace),
        Err(Reason::Overlap)
    );
    fs::remove_dir_all(&folder).unwrap();
}
