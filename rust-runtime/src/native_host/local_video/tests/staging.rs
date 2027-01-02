// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

#[test]
fn only_exact_download_outputs_in_an_owned_staging_tree_are_exempt() {
    use super::super::protection::{Operation, check_path, startup};
    let f = Fixture::new();
    let id = |p| format!("{p}-{}-{}", "a".repeat(32), "1".repeat(16));
    let (item, set) = (id('i'), id('a'));
    for table in [storage::TABLE, storage::PREVIOUS] {
        fs::write(f.dir.join(table), b"corrupt").unwrap();
    }
    let work = f.dir.join("cache/.staging").join(&item).join(&set);
    let job = work.join("track-1-0");
    fs::create_dir_all(&job).unwrap();
    for name in [
        "video-p3.mp4",
        ".video-p11.mp4.extracted.mp4",
        ".audio-p2.m4a.extracted.mp4",
    ] {
        fs::write(job.join(name), b"download").unwrap();
    }
    let split = format!(".video-{}", "a2".repeat(16));
    for area in [".staging", ".retired"] {
        let group = f.dir.join("cache").join(area).join(&item).join(&set);
        for (dir, name) in [
            (split.as_str(), "video-p1.mp4"),
            ("complete", "video-p1.mp4"),
            ("complete", "video-p5.mp4"),
            ("track-9-23", "video-p4.mp4"),
            ("track-7-12", ".audio-p3.m4a.extracted.mp4"),
        ] {
            fs::create_dir_all(group.join(dir)).unwrap();
            fs::write(group.join(dir).join(name), b"prepared").unwrap();
        }
    }
    for op in [Operation::Replace, Operation::Import] {
        check_path(&f.dir, &f.dir, op).unwrap();
    }
    let (lib, cleanup) = startup(&f.dir, None);
    assert!(lib.registry.archived && !lib.damaged && cleanup.permits(&job));
    let mut unexpected = vec![
        work.join("track-0-1/video-p1.mp4"),
        work.join("track-01-1/video-p1.mp4"),
        work.join("track-3-+1/video-p1.mp4"),
        work.join("track-1-000/video-p1.mp4"),
        work.join("track-3-1-2/video-p1.mp4"),
        work.join("track-3-18446744073709551616/video-p1.mp4"),
        work.join(".video-p1.mp4.extracted.mp4"),
        job.join("video.mp4"),
        job.join("video-p0.mp4"),
        job.join("video-p01.mp4"),
        job.join("video-p1.MP4"),
        job.join("video-p1.mp4.extracted.mp4"),
        job.join(".video-p2.m4a.extracted.mp4"),
        job.join(".audio-p2.mp4.extracted.mp4"),
        job.join("original.extracted.mp4"),
        job.join("child/video-p1.mp4"),
        work.join(&split).join("video-p2.mp4"),
        work.join(&split).join("original.mp4"),
        work.join(format!("{split}a/video-p1.mp4")),
        work.join(format!(".video-{}/video-p1.mp4", "b".repeat(31))),
        work.join(format!(".video-{}/video-p1.mp4", "C".repeat(32))),
        work.join(format!(".video-{}/video-p1.mp4", "z".repeat(32))),
        work.join("complete/video-p01.mp4"),
        work.join("complete/.video-p1.mp4.extracted.mp4"),
        work.join("complete/other.mp4"),
    ];
    for base in [
        f.base.join("cache/.staging"),
        f.dir.join("cache/artifacts"),
        f.dir.join("cache/.other"),
    ] {
        let group = base.join(&item).join(&set);
        unexpected.push(group.join("track-1-0/video-p1.mp4"));
        unexpected.push(group.join(&split).join("video-p1.mp4"));
        unexpected.push(group.join("complete/video-p1.mp4"));
    }
    for (i, a) in [(&item, "wrong"), (&set, item.as_str())] {
        unexpected.push(
            f.dir
                .join("cache/.staging")
                .join(i)
                .join(a)
                .join("track-1-0/video-p1.mp4"),
        );
    }
    for path in unexpected {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"original").unwrap();
        assert_eq!(
            check_path(&f.dir, &f.base, Operation::Replace),
            Err(Reason::PossibleOriginal)
        );
        assert_eq!(fs::read(&path).unwrap(), b"original");
        // Keep the synthetic original, but move it out of the candidate set.
        fs::rename(path, f.base.join(super::id().unwrap())).unwrap();
    }
    check_path(&f.dir, &f.base, Operation::Replace).unwrap();
}
