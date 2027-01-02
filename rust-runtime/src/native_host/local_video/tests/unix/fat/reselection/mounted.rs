// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Optional Linux integration check. An external fixture mounts a disposable
//! FAT16 image at orig, copies it to clone after the first scan, changes
//! clone/album/b.mp4 and waits for udev. No device changes in this process.
use super::*;

#[test]
#[ignore = "requires two disposable FAT16 mounts and a signal after attaching the second"]
fn mounted_fat_clones_keep_separate_grants_and_edits() {
    let base = PathBuf::from(std::env::var_os("BILIKARA_TEST_FAT_PAIR").expect("missing fixture"));
    let original = base.join("orig/album");
    let copy = base.join("clone/album");
    assert!(!copy.exists());
    let grant = Grant::trial(Kind::Tree, NativePath(original.clone())).unwrap();
    assert!(grant.key().fat());
    assert_eq!(fs::read(original.join("sub/a.mp4")).unwrap(), b"aaaaaaaa");
    assert_eq!(fs::read(original.join("b.mp4")).unwrap(), b"bbbbbbbbbbbb");

    let mut cases = Vec::new();
    for cold in [false, true] {
        let f = Fixture::new();
        let probe = Counter::default();
        let lib = Library::load(&f.dir).unwrap();
        let (mut lib, key) = reselect(&f, lib, &original).unwrap();
        f.drain(&mut lib, &probe, Duration::ZERO, || Ok(()))
            .unwrap();
        assert_eq!(probe.calls(), 2);
        let id = first(&mut lib, "b.mp4")["file_id"]
            .as_str()
            .unwrap()
            .to_owned();
        cases.push((cold, f, probe, key, id));
    }

    println!("Original indexed. Send cloned after attaching the second image and settling udev.");
    std::io::stdout().flush().unwrap();
    let mut signal = String::new();
    std::io::stdin().read_line(&mut signal).unwrap();
    assert_eq!(signal.trim(), "cloned");
    let now = Grant::trial(Kind::Tree, NativePath(original.clone())).unwrap();
    let second = Grant::trial(Kind::Tree, NativePath(copy.clone())).unwrap();
    assert!(grant.key().same_fat_volume(now.key()));
    assert!(now.same_fat_folder(&second));
    assert!(!now.key().same_volume(second.key()));
    assert_eq!(fs::read(copy.join("b.mp4")).unwrap(), b"clone-only");
    for (cold, f, probe, key, id) in cases {
        let mut lib = Library::load(&f.dir).unwrap();
        if !cold {
            f.scan(&mut lib, &probe).unwrap();
            assert!(holds(&mut lib, &id));
            assert_eq!(probe.calls(), 2);
        }
        let (mut lib, added) = reselect(&f, lib, &copy).unwrap();
        assert_ne!(added, key);
        f.drain(&mut lib, &probe, Duration::ZERO, || Ok(()))
            .unwrap();
        let mut saved = Library::load(&f.dir).unwrap();
        f.scan(&mut saved, &probe).unwrap();
        assert_eq!(saved.ids(), [key, added]);
        assert!(saved.registry.roots[0].grant.path.0 == original);
        assert!(saved.registry.roots[1].grant.path.0 == copy);
        assert_eq!(query(&mut saved, "")["matched_count"], 4);
        assert!(holds(&mut saved, &id));
        let input = saved.input(&id).unwrap();
        let file = input.open().unwrap();
        assert_eq!(std::io::read_to_string(&*file).unwrap(), "bbbbbbbbbbbb");
        input.recheck(&file).unwrap();
        assert_eq!(probe.calls(), 4);
    }
    assert_eq!(fs::read(original.join("b.mp4")).unwrap(), b"bbbbbbbbbbbb");
    assert_eq!(fs::read(copy.join("b.mp4")).unwrap(), b"clone-only");
}
