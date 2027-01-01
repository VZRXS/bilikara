// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Synthetic inputs only, including the read-only windows given to the decoder.
use super::super::cover;
use super::*;
use image::{Rgb, RgbImage, codecs::jpeg::JpegEncoder};

pub(super) fn images(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jpg"))
}

pub(super) fn jpg(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    let mut bytes = vec![];
    let pixels = RgbImage::from_pixel(width, height, Rgb(color));
    JpegEncoder::new(&mut bytes).encode_image(&pixels).unwrap();
    bytes
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = vec![];
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder
        .add_text_chunk("Title".into(), "PRIVATE_IMAGE".into())
        .unwrap();
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&[0, 255, 0].repeat((width * height) as usize))
        .unwrap();
    drop(writer);
    bytes
}

fn bytes(f: &Fixture, library: &mut Library, row: &Value) -> Vec<u8> {
    let snapshot = library.snapshot();
    let key = snapshot
        .cover(row["cover_id"].as_str().unwrap(), query::Audience::Host)
        .unwrap();
    assert_ne!(key.id, row["file_id"]);
    let data = cover::read(&f.dir, key).unwrap();
    assert!(data.len() <= 24 * 1024);
    assert!(!String::from_utf8_lossy(&data).contains("PRIVATE_IMAGE"));
    data
}

#[test]
fn sidecar_priority_invalidation_and_recovery_do_not_reprobe_or_rebind() {
    let f = Fixture::new();
    let path = f.source.join("歌手 - A.1.Mp4");
    let side = path.with_extension("JpG");
    let fallback = path.with_extension("PnG");
    fs::write(&path, b"synthetic").unwrap();
    fs::write(&side, jpg(640, 160, [255, 0, 0])).unwrap();
    fs::write(&fallback, png(60, 80)).unwrap();
    let mut lib = f.library(&[&f.source]);
    let counter = Counter::default();
    f.scan(&mut lib, &counter).unwrap();
    let row = first(&mut lib, "A.1");
    let jpeg = bytes(&f, &mut lib, &row);
    assert_eq!(
        image::load_from_memory(&jpeg)
            .unwrap()
            .into_rgb8()
            .dimensions(),
        (320, 80)
    );
    assert_ne!(jpeg, fs::read(&side).unwrap());
    let mut lib = Library::load(&f.dir).unwrap();
    f.scan(&mut lib, &counter).unwrap();
    assert_eq!(row, first(&mut lib, "A.1"));
    fs::write(&side, b"corrupt").unwrap();
    f.scan(&mut lib, &counter).unwrap();
    let changed = first(&mut lib, "A.1");
    assert_ne!(row["cover_id"], changed["cover_id"]);
    let mut expected = row.clone();
    expected["cover_id"] = changed["cover_id"].clone();
    assert_eq!(expected, changed);
    assert!(
        lib.snapshot()
            .cover(row["cover_id"].as_str().unwrap(), query::Audience::Host)
            .is_none()
    );
    let jpeg = bytes(&f, &mut lib, &changed);
    assert_eq!(
        image::load_from_memory(&jpeg)
            .unwrap()
            .into_rgb8()
            .dimensions(),
        (60, 80)
    );
    let directory = f.dir.join(cover::DIRECTORY);
    let mut files = images(&directory);
    fs::remove_file(files.next().unwrap()).unwrap();
    assert!(files.next().is_none());
    f.scan(&mut lib, &counter).unwrap();
    let restored = first(&mut lib, "A.1");
    assert_ne!(changed["cover_id"], restored["cover_id"]);
    assert_eq!(jpeg, bytes(&f, &mut lib, &restored));
    fs::remove_file(fallback).unwrap();
    f.scan(&mut lib, &counter).unwrap();
    assert!(first(&mut lib, "A.1")["cover_id"].is_null());
    assert_eq!(counter.calls(), 1);
    assert_eq!(fs::read(path).unwrap(), b"synthetic");
    assert_eq!(fs::read(side).unwrap(), b"corrupt");
}

#[test]
fn existing_duration_records_retain_their_checksum_representation() {
    let original = br#"{"available":{"duration_ms":42000}}"#;
    let result: ProbeResult = serde_json::from_slice(original).unwrap();
    assert_eq!(result.video(), None);
    assert_eq!(serde_json::to_vec(&result).unwrap(), original);
}

#[test]
fn desktop_import_omits_derived_images_and_kept_grants_rebuild_without_reprobing() {
    use super::super::importing::{native_tree, retain_local};

    let f = Fixture::new();
    fs::write(f.source.join("one.mp4"), b"synthetic").unwrap();
    fs::write(f.source.join("one.png"), png(25, 40)).unwrap();
    let counter = Counter::default();
    let mut library = f.library(&[&f.source]);
    f.scan(&mut library, &counter).unwrap();
    let before = first(&mut library, "one");
    let jpeg = bytes(&f, &mut library, &before);

    let stage = Fixture::new();
    let stamp = native_tree(&f.dir, None).unwrap();
    assert_eq!(native_tree(&f.dir, Some(&stage.dir)).unwrap(), stamp);
    assert!(!stage.dir.join(storage::TABLE).exists());
    assert!(!stage.dir.join(cover::DIRECTORY).exists());
    retain_local(&f.dir, &stage.dir).unwrap();
    assert!(!stage.dir.join(cover::DIRECTORY).exists());
    let mut kept = Library::load(&stage.dir).unwrap();
    stage.scan(&mut kept, &counter).unwrap();
    let after = first(&mut kept, "one");
    assert_eq!(before["file_id"], after["file_id"]);
    assert_ne!(before["cover_id"], after["cover_id"]);
    assert_eq!(bytes(&stage, &mut kept, &after), jpeg);
    assert_eq!(counter.calls(), 1);
    assert_eq!(native_tree(&f.dir, None).unwrap(), stamp);
}

#[derive(Default)]
struct Frames {
    counter: AtomicUsize,
    frames: AtomicUsize,
}

impl Probe for Frames {
    fn probe(&self, _: &File, _: u64, _: u64, _: &AtomicBool) -> ProbeResult {
        self.counter.fetch_add(1, Ordering::Relaxed);
        ProbeResult::Available {
            audio_tracks: Some(2),
            duration_ms: Some(4_000),
            video: Some(7),
            picture: None,
        }
    }
    fn thumbnail(
        &self,
        _: &File,
        offset: u64,
        length: u64,
        index: u32,
        _: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, Reason> {
        assert_eq!((offset, length, index), (0, 9, 7));
        self.frames.fetch_add(1, Ordering::Relaxed);
        Ok(Some(jpg(20, 10, [0, 0, 0])))
    }
}

#[test]
fn a_cancelled_sidecar_is_retried_without_publishing_a_negative_result_or_fallback() {
    struct Paused {
        interrupt: Arc<AtomicBool>,
        reads: AtomicUsize,
    }
    impl Probe for Paused {
        fn probe(&self, _: &File, _: u64, _: u64, _: &AtomicBool) -> ProbeResult {
            ProbeResult::Available {
                audio_tracks: Some(2),
                duration_ms: Some(900),
                video: Some(0),
                picture: None,
            }
        }
        fn sidecar_read(&self, _: usize) {
            if self.reads.fetch_add(1, Ordering::Relaxed) == 0 {
                self.interrupt.store(true, Ordering::Release);
            }
        }
        fn thumbnail(
            &self,
            _: &File,
            _: u64,
            _: u64,
            _: u32,
            _: &AtomicBool,
        ) -> Result<Option<Vec<u8>>, Reason> {
            panic!("cancelling a sidecar read must not start the video decoder");
        }
    }
    let f = Fixture::new();
    fs::write(f.source.join("one.mp4"), b"synthetic").unwrap();
    fs::write(f.source.join("one.png"), png(31, 49)).unwrap();
    let mut lib = f.library(&[&f.source]);
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    let work = lib.next().unwrap();
    let backend = Paused {
        interrupt: work.interrupt.clone(),
        reads: 0.into(),
    };
    let mut paused = 0;
    let mut store = cover::Store::open(&f.dir);
    scan::run(
        &work,
        &backend,
        Duration::ZERO,
        || {
            if work.interrupt.swap(false, Ordering::AcqRel) {
                paused += 1;
            }
            Ok(())
        },
        |mut batch| {
            store.stage(&work, &mut batch);
            lib.merge(&work, batch)?;
            if backend.reads.load(Ordering::Relaxed) < 2 {
                assert_eq!(first(&mut lib, "one")["state"], "checking");
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(paused, 1);
    assert_eq!(backend.reads.load(Ordering::Relaxed), 1);
    lib.save_scan(&f.dir, &work).unwrap();
    lib.finish(&work, Ok(())).unwrap();
    assert_eq!(first(&mut lib, "one")["state"], "checking");
    f.drain(&mut lib, &backend, Duration::ZERO, || Ok(()))
        .unwrap();
    assert_eq!(backend.reads.load(Ordering::Relaxed), 2);
    let mut reloaded = Library::load(&f.dir).unwrap();
    let row = first(&mut reloaded, "one");
    let image = image::load_from_memory(&bytes(&f, &mut reloaded, &row)).unwrap();
    assert_eq!((image.width(), image.height()), (31, 49));
    f.scan(&mut reloaded, &backend).unwrap();
    assert_eq!(backend.reads.load(Ordering::Relaxed), 2);
}

#[test]
fn a_small_compressed_sidecar_over_the_pixel_budget_uses_the_midpoint_frame() {
    let f = Fixture::new();
    fs::write(f.source.join("song.mp4"), b"synthetic").unwrap();
    let image = png(4001, 3000);
    assert!(image.len() < 8 << 20);
    fs::write(f.source.join("song.png"), image).unwrap();
    let mut lib = f.library(&[&f.source]);
    let backend = Frames::default();
    f.scan(&mut lib, &backend).unwrap();
    let row = first(&mut lib, "song");
    assert_eq!(row["state"], "available");
    assert_eq!(bytes(&f, &mut lib, &row), jpg(20, 10, [0, 0, 0]));
    f.scan(&mut lib, &backend).unwrap();
    assert_eq!(backend.frames.load(Ordering::Relaxed), 1);
}

#[test]
fn unrelated_files_survive_inventory_restarts_and_sweeps() {
    let f = Fixture::new();
    let dir = f.dir.join(cover::DIRECTORY);
    fs::create_dir(&dir).unwrap();
    let foreign = [
        ".DS_Store",
        "desktop.ini",
        "Thumbs.db",
        "private.jpg",
        "sync.lock",
    ];
    for name in &foreign[..3] {
        fs::write(dir.join(name), name.as_bytes()).unwrap();
    }
    for n in 0..3 {
        fs::write(f.source.join(format!("song{n}.mp4")), b"synthetic").unwrap();
    }
    let mut lib = f.library(&[&f.source]);
    let backend = Frames::default();
    f.scan(&mut lib, &backend).unwrap();
    let original: Vec<_> = (0..3)
        .map(|n| first(&mut lib, &format!("song{n}")))
        .collect();
    assert!(original.iter().all(|row| row["cover_id"].is_string()));
    for name in &foreign[3..] {
        fs::write(dir.join(name), name.as_bytes()).unwrap();
    }
    let mut loaded = Library::load(&f.dir).unwrap();
    fs::write(f.source.join("song3.mp4"), b"synthetic").unwrap();
    f.scan(&mut loaded, &backend).unwrap();
    for (n, row) in original.iter().enumerate() {
        assert_eq!(first(&mut loaded, &format!("song{n}")), *row);
        bytes(&f, &mut loaded, row);
    }
    assert!(first(&mut loaded, "song3")["cover_id"].is_string());
    assert_eq!(backend.frames.load(Ordering::Relaxed), 4);
    assert_eq!(backend.counter.load(Ordering::Relaxed), 4);
    cover::Store::open(&f.dir).collect(vec![], || false);
    assert_eq!(images(&dir).count(), 1);
    for name in foreign {
        assert_eq!(fs::read(dir.join(name)).unwrap(), name.as_bytes());
    }
}

#[test]
fn old_algorithm_images_are_hidden_and_regenerated_without_a_video_probe() {
    let f = Fixture::new();
    fs::write(f.source.join("one.mp4"), b"synthetic").unwrap();
    let mut lib = f.library(&[&f.source]);
    let backend = Frames::default();
    f.scan(&mut lib, &backend).unwrap();
    let original = first(&mut lib, "one");
    let root = &lib.registry.roots[0];
    let mut entries = storage::load_index(&f.dir, root).unwrap();
    let entry = Arc::get_mut(entries.values_mut().next().unwrap()).unwrap();
    let mut record = serde_json::to_value(&entry.cover).unwrap();
    record["algorithm"] = json!(0);
    entry.cover = serde_json::from_value(record).unwrap();
    let mut tx = Transaction::new(&lib.registry);
    tx.index(&f.dir, &root.root_id, &entries).unwrap();
    tx.publish(&f.dir, &lib.registry).unwrap();
    let mut lib = Library::load(&f.dir).unwrap();
    assert!(first(&mut lib, "one")["cover_id"].is_null());
    assert!(
        lib.snapshot()
            .cover(
                original["cover_id"].as_str().unwrap(),
                query::Audience::Host
            )
            .is_none()
    );
    f.scan(&mut lib, &backend).unwrap();
    let new = first(&mut lib, "one");
    assert_eq!(new["file_id"], original["file_id"]);
    assert_ne!(new["cover_id"], original["cover_id"]);
    bytes(&f, &mut lib, &new);
    assert_eq!(backend.counter.load(Ordering::Relaxed), 1);
    assert_eq!(backend.frames.load(Ordering::Relaxed), 2);
}

#[test]
fn a_failed_png_read_gets_one_automatic_sidecar_only_retry() {
    struct Vanish {
        path: PathBuf,
        held: PathBuf,
        calls: AtomicUsize,
    }
    impl Probe for Vanish {
        fn probe(&self, _: &File, _: u64, length: u64, _: &AtomicBool) -> ProbeResult {
            self.calls.fetch_add(1, Ordering::Relaxed);
            // The listing and first stat succeeded. Force the actual
            // sidecar open to fail, as on a transient sharing violation.
            if length == 1 {
                fs::rename(&self.path, &self.held).unwrap();
            }
            ProbeResult::Unavailable(Reason::MissingComponent)
        }
    }
    for mode in ["recovered", "still blocked", "revoked"] {
        let f = Fixture::new();
        let probe = Vanish {
            path: f.source.join("one.PNG"),
            held: f.base.join("held"),
            calls: 0.into(),
        };
        let png = png(640, 360);
        fs::write(&probe.path, &png).unwrap();
        fs::write(f.source.join("one.mp4"), b"a").unwrap();
        fs::write(f.source.join("other.mp4"), b"ab").unwrap();
        let mut lib = f.library(&[&f.source]);
        let id = id().unwrap();
        lib.schedule(&lib.ids(), &id).unwrap();
        let run = |lib: &mut Library, mut work: scan::Work| {
            let mut store = cover::Store::open(&f.dir);
            store.prepare(&mut work, |_| Ok(())).unwrap();
            scan::run(
                &work,
                &probe,
                Duration::ZERO,
                || Ok(()),
                |mut batch| {
                    store.stage(&work, &mut batch);
                    lib.merge(&work, batch)
                },
            )
            .unwrap();
            if mode == "still blocked" && work.resume.is_some() {
                // A phone Host left here reads the settled picture no more.
                assert!(!lib.postpone(&work, Instant::now()).unwrap());
            }
            lib.save_scan(&f.dir, &work).unwrap();
            lib.finish(&work, Ok(())).unwrap();
        };
        let before = Instant::now();
        let work = lib.next_at(before).unwrap();
        run(&mut lib, work);
        let row = first(&mut lib, "one");
        let neighbor = first(&mut lib, "other");
        assert!(row["cover_id"].is_null());
        assert_eq!(row["reason"], "missing_component");
        assert!(lib.next_at(before).is_none());
        match mode {
            "revoked" => lib.remove(&f.dir, &lib.ids()[0]).unwrap(),
            "recovered" => fs::rename(&probe.held, &probe.path).unwrap(),
            _ => {}
        }
        let next = lib.next_at(Instant::now() + Duration::from_secs(2));
        if mode == "revoked" {
            assert!(next.is_none());
            continue;
        }
        let work = next.unwrap();
        assert_eq!(work.resume.as_ref().unwrap().len(), 1);
        run(&mut lib, work);
        assert!(
            lib.next_at(Instant::now() + Duration::from_secs(600))
                .is_none()
        );
        assert_eq!(probe.calls.load(Ordering::Relaxed), 2);
        assert_eq!(first(&mut lib, "other"), neighbor);
        let mut reloaded = Library::load(&f.dir).unwrap();
        if mode == "still blocked" {
            assert_eq!(first(&mut reloaded, "one"), row);
            fs::rename(&probe.held, &probe.path).unwrap();
            f.scan(&mut reloaded, &PendingProbe).unwrap();
        }
        let mut saved = first(&mut reloaded, "one");
        let image = bytes(&f, &mut reloaded, &saved);
        let jpeg = image::load_from_memory(&image).unwrap();
        assert_eq!((jpeg.width(), jpeg.height()), (320, 180));
        saved["cover_id"] = Value::Null;
        assert_eq!(saved, row);
        assert_eq!(fs::read(&probe.path).unwrap(), png);
    }
}

#[test]
fn a_transient_sidecar_failure_does_not_pin_the_fallback_frame() {
    struct Disappear {
        path: PathBuf,
        backup: PathBuf,
        frames: Frames,
    }
    impl Probe for Disappear {
        fn probe(&self, file: &File, offset: u64, size: u64, cancel: &AtomicBool) -> ProbeResult {
            fs::rename(&self.path, &self.backup).unwrap();
            self.frames.probe(file, offset, size, cancel)
        }
        fn thumbnail(
            &self,
            file: &File,
            offset: u64,
            size: u64,
            track: u32,
            cancel: &AtomicBool,
        ) -> Result<Option<Vec<u8>>, Reason> {
            fs::rename(&self.backup, &self.path).unwrap();
            self.frames.thumbnail(file, offset, size, track, cancel)
        }
    }
    let f = Fixture::new();
    fs::write(f.source.join("one.mp4"), b"synthetic").unwrap();
    let backend = Disappear {
        path: f.source.join("one.jpg"),
        backup: f.base.join("held"),
        frames: Frames::default(),
    };
    let jpeg = jpg(70, 55, [121, 60, 110]);
    fs::write(&backend.path, &jpeg).unwrap();
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &backend).unwrap();
    let fallback = first(&mut lib, "one");
    assert_eq!(
        image::load_from_memory(&bytes(&f, &mut lib, &fallback))
            .unwrap()
            .width(),
        20
    );
    let mut lib = Library::load(&f.dir).unwrap();
    f.scan(&mut lib, &backend).unwrap();
    let recovered = first(&mut lib, "one");
    assert_eq!(recovered["file_id"], fallback["file_id"]);
    assert_ne!(recovered["cover_id"], fallback["cover_id"]);
    assert_eq!(
        image::load_from_memory(&bytes(&f, &mut lib, &recovered))
            .unwrap()
            .width(),
        70
    );
    f.scan(&mut lib, &backend).unwrap();
    assert_eq!(first(&mut lib, "one"), recovered);
    assert_eq!(backend.frames.counter.load(Ordering::Relaxed), 1);
    assert_eq!(backend.frames.frames.load(Ordering::Relaxed), 1);
    assert_eq!(fs::read(&backend.path).unwrap(), jpeg);
}

#[test]
fn an_unmarked_directory_with_other_files_is_left_alone() {
    let f = Fixture::new();
    fs::write(f.source.join("one.mp4"), b"synthetic").unwrap();
    let mut lib = f.library(&[&f.source]);
    let backend = Frames::default();
    f.scan(&mut lib, &backend).unwrap();
    let dir = f.dir.join(cover::DIRECTORY);
    let marker = dir.join(".bilikara-local-covers-v1");
    fs::remove_file(&marker).unwrap();
    fs::write(dir.join("private"), b"untouched").unwrap();
    let mut loaded = Library::load(&f.dir).unwrap();
    f.scan(&mut loaded, &backend).unwrap();
    assert!(!marker.exists());
    assert_eq!(first(&mut loaded, "one")["state"], "available");
    assert_eq!(fs::read(dir.join("private")).unwrap(), b"untouched");
}

#[test]
fn copied_libraries_reuse_verified_images_and_only_collect_their_own_writes() {
    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir(to).unwrap();
        for item in fs::read_dir(from).unwrap() {
            let item = item.unwrap();
            let target = to.join(item.file_name());
            if item.file_type().unwrap().is_dir() {
                copy_tree(&item.path(), &target);
            } else {
                fs::copy(item.path(), target).unwrap();
            }
        }
    }
    let contents = |dir: &Path| {
        fs::read_dir(dir)
            .unwrap()
            .map(|file| {
                let file = file.unwrap();
                (file.file_name(), fs::read(file.path()).unwrap())
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let mut f = Fixture::new();
    for stem in ["keep", "broken", "absent"] {
        fs::write(f.source.join(format!("{stem}.mp4")), b"synthetic").unwrap();
    }
    let backend = Frames::default();
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &backend).unwrap();
    let keep = first(&mut lib, "keep");
    let valid = bytes(&f, &mut lib, &keep);
    let broken = first(&mut lib, "broken");
    let absent = first(&mut lib, "absent");
    let original = f.dir.join(cover::DIRECTORY);
    fs::write(original.join("family.jpg"), b"personal").unwrap();
    let before = contents(&original);
    let next = f.base.join("copy");
    copy_tree(&f.dir, &next);
    f.dir = next;
    let dir = f.dir.join(cover::DIRECTORY);
    let image = |row: &Value| {
        images(&dir)
            .find(|file| {
                file.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with(row["cover_id"].as_str().unwrap())
            })
            .unwrap()
    };
    fs::write(image(&broken), b"foreign replacement").unwrap();
    fs::remove_file(image(&absent)).unwrap();
    let inherited = contents(&dir);
    fs::write(f.source.join("added.mp4"), b"synthetic").unwrap();
    lib = Library::load(&f.dir).unwrap();
    f.scan(&mut lib, &backend).unwrap();
    assert_eq!(first(&mut lib, "keep"), keep);
    assert_eq!(bytes(&f, &mut lib, &keep), valid);
    for (title, old) in [("broken", broken), ("absent", absent)] {
        let new = first(&mut lib, title);
        assert_eq!(new["file_id"], old["file_id"]);
        assert_ne!(new["cover_id"], old["cover_id"]);
        assert_eq!(bytes(&f, &mut lib, &new), valid);
    }
    let added = first(&mut lib, "added");
    let after = contents(&dir);
    assert_eq!(after.len(), inherited.len() + 3);
    for name in ["copy", "second-copy"] {
        let next = f.base.join(name);
        if f.dir != next {
            copy_tree(&f.dir, &next);
            f.dir = next;
        }
        lib = Library::load(&f.dir).unwrap();
        f.scan(&mut lib, &backend).unwrap();
        assert_eq!(first(&mut lib, "added"), added);
        assert_eq!(bytes(&f, &mut lib, &added), valid);
        assert_eq!(backend.counter.load(Ordering::Relaxed), 4);
        assert_eq!(backend.frames.load(Ordering::Relaxed), 6);
    }
    fs::write(f.source.join("last.mp4"), b"synthetic").unwrap();
    f.scan(&mut lib, &backend).unwrap();
    let last = first(&mut lib, "last");
    assert_eq!(bytes(&f, &mut lib, &last), valid);
    cover::Store::open(&f.dir).collect(vec![], || false);
    assert_eq!(contents(&f.dir.join(cover::DIRECTORY)), after);
    cover::Store::open(dir.parent().unwrap()).collect(vec![], || false);
    assert_eq!(contents(&dir), inherited);
    assert_eq!(contents(&original), before);
}

#[test]
fn a_blocked_store_skips_extraction_without_losing_working_images() {
    let f = Fixture::new();
    fs::write(f.source.join("one.mp4"), b"synthetic").unwrap();
    let mut lib = f.library(&[&f.source]);
    let backend = Frames::default();
    f.scan(&mut lib, &backend).unwrap();
    let original = first(&mut lib, "one");
    let before = bytes(&f, &mut lib, &original);
    let dir = f.dir.join(cover::DIRECTORY);
    let marker = dir.join(".bilikara-local-covers-v1");
    let saved = fs::read(&marker).unwrap();
    fs::write(&marker, b"not the owner").unwrap();
    fs::write(f.source.join("one.png"), png(12, 12)).unwrap();
    fs::write(f.source.join("two.mp4"), b"synthetic").unwrap();
    for _ in 0..2 {
        lib = Library::load(&f.dir).unwrap();
        f.scan(&mut lib, &backend).unwrap();
        assert_eq!(first(&mut lib, "one"), original);
        assert_eq!(bytes(&f, &mut lib, &original), before);
        let added = first(&mut lib, "two");
        assert!(added["cover_id"].is_null());
        assert_eq!(added["state"], "available");
        assert_eq!(backend.frames.load(Ordering::Relaxed), 1);
        assert_eq!(fs::read(&marker).unwrap(), b"not the owner");
    }
    fs::write(&marker, saved).unwrap();
    f.scan(&mut lib, &backend).unwrap();
    assert_ne!(first(&mut lib, "one")["cover_id"], original["cover_id"]);
    assert!(first(&mut lib, "two")["cover_id"].is_string());
    assert_eq!(backend.frames.load(Ordering::Relaxed), 2);
    assert_eq!(backend.counter.load(Ordering::Relaxed), 2);
    assert_eq!(images(&dir).count(), 2);
}

#[cfg(unix)]
#[test]
fn read_only_cover_directory_does_not_trigger_consecutive_frame_decodes() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    fs::write(f.source.join("one.mp4"), b"synthetic").unwrap();
    let mut lib = f.library(&[&f.source]);
    let backend = Frames::default();
    f.scan(&mut lib, &backend).unwrap();
    let original = first(&mut lib, "one");
    let dir = f.dir.join(cover::DIRECTORY);
    let access = dir.metadata().unwrap().permissions();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    fs::write(f.source.join("two.mp4"), b"synthetic").unwrap();
    let result = f.scan(&mut lib, &backend);
    fs::set_permissions(&dir, access).unwrap();
    result.unwrap();
    assert_eq!(first(&mut lib, "one"), original);
    assert_eq!(backend.frames.load(Ordering::Relaxed), 1);
    assert_eq!(backend.counter.load(Ordering::Relaxed), 2);
    f.scan(&mut lib, &backend).unwrap();
    assert_eq!(backend.frames.load(Ordering::Relaxed), 2);
}

#[test]
fn retry_only_a_failed_thumbnail_and_remember_a_real_negative_result() {
    #[derive(Default)]
    struct Transient {
        probes: AtomicUsize,
        attempts: AtomicUsize,
    }
    impl Probe for Transient {
        fn probe(&self, _: &File, _: u64, _: u64, _: &AtomicBool) -> ProbeResult {
            self.probes.fetch_add(1, Ordering::Relaxed);
            ProbeResult::Available {
                audio_tracks: Some(2),
                duration_ms: Some(1234),
                video: Some(0),
                picture: None,
            }
        }
        fn thumbnail(
            &self,
            _: &File,
            _: u64,
            _: u64,
            _: u32,
            _: &AtomicBool,
        ) -> Result<Option<Vec<u8>>, Reason> {
            match self.attempts.fetch_add(1, Ordering::Relaxed) {
                0 => Err(Reason::ReadFailed),
                1 => Ok(None),
                _ => panic!("a stable negative result must not be decoded again"),
            }
        }
    }
    let f = Fixture::new();
    fs::write(f.source.join("one.mp4"), b"synthetic").unwrap();
    let probe = Transient::default();
    let mut lib = f.library(&[&f.source]);
    for expected in [1, 2, 2] {
        f.scan(&mut lib, &probe).unwrap();
        let row = first(&mut lib, "one");
        assert_eq!(row["state"], "available");
        assert_eq!(row["duration_ms"], 1234);
        assert!(row["cover_id"].is_null());
        assert_eq!(probe.probes.load(Ordering::Relaxed), 1);
        assert_eq!(probe.attempts.load(Ordering::Relaxed), expected);
        lib = Library::load(&f.dir).unwrap();
    }
}

#[test]
fn a_single_file_cannot_borrow_a_neighbor_from_a_revoked_tree() {
    let f = Fixture::new();
    let path = f.source.join("one.mp4");
    let side = path.with_extension("jpg");
    fs::write(&path, b"synthetic").unwrap();
    fs::write(&side, jpg(20, 40, [200, 0, 0])).unwrap();
    let mut lib = f.library(&[&f.source, &path]);
    let frames = Frames {
        counter: AtomicUsize::new(0),
        frames: AtomicUsize::new(0),
    };
    f.scan(&mut lib, &frames).unwrap();
    // GET can race a newly published batch with no materialized search
    // rows yet. Both routes must pick the same one of these two covers.
    let keys: Vec<_> = lib
        .sources()
        .map(|(_, index, _)| index.values().next().unwrap().image().unwrap().id.clone())
        .collect();
    for audience in [query::Audience::Host, query::Audience::Lan] {
        assert!(lib.snapshot().cover(&keys[0], audience).is_some());
        assert!(lib.snapshot().cover(&keys[1], audience).is_none());
    }
    let tree = first(&mut lib, "one");
    assert_eq!(tree["cover_id"], keys[0]);
    assert!(
        lib.snapshot()
            .cover(&keys[1], query::Audience::Host)
            .is_none()
    );
    assert_eq!(
        image::load_from_memory(&bytes(&f, &mut lib, &tree))
            .unwrap()
            .height(),
        40
    );
    lib.remove(&f.dir, &lib.ids()[0]).unwrap();
    assert!(
        lib.snapshot()
            .cover(&keys[0], query::Audience::Host)
            .is_none()
    );
    assert!(
        lib.snapshot()
            .cover(&keys[1], query::Audience::Lan)
            .is_some()
    );
    let single = first(&mut lib, "one");
    assert_eq!(single["file_id"], tree["file_id"]);
    assert_ne!(single["cover_id"], tree["cover_id"]);
    assert!(
        lib.snapshot()
            .cover(tree["cover_id"].as_str().unwrap(), query::Audience::Host)
            .is_none()
    );
    assert_eq!(
        image::load_from_memory(&bytes(&f, &mut lib, &single))
            .unwrap()
            .height(),
        10
    );
    fs::write(&side, b"other picture").unwrap();
    f.scan(&mut lib, &frames).unwrap();
    assert_eq!(first(&mut lib, "one"), single);
    assert_eq!(frames.counter.load(Ordering::Relaxed), 1);
    assert_eq!(frames.frames.load(Ordering::Relaxed), 1);
}

#[test]
fn dimensions_before_decode_exif_removed_and_oversized_inputs_fall_back() {
    let f = Fixture::new();
    let path = f.source.join("one.mp4");
    let side = path.with_extension("jpg");
    fs::write(&path, b"synthetic").unwrap();
    let mut jpeg = jpg(90, 55, [200, 0, 0]);
    // APP1 with one little-endian orientation tag (6 = rotate 90 CW).
    let exif =
        b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0PRIVATE_IMAGE";
    let mut segment = vec![0xff, 0xe1];
    segment.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    segment.extend_from_slice(exif);
    jpeg.splice(2..2, segment);
    fs::write(&side, &jpeg).unwrap();
    let mut lib = f.library(&[&f.source]);
    let frames = Frames {
        counter: AtomicUsize::new(0),
        frames: AtomicUsize::new(0),
    };
    f.scan(&mut lib, &frames).unwrap();
    let first_row = first(&mut lib, "one");
    let output = bytes(&f, &mut lib, &first_row);
    assert!(!output.windows(4).any(|s| s == b"Exif"));
    assert_eq!(
        image::load_from_memory(&output)
            .unwrap()
            .into_rgb8()
            .dimensions(),
        (55, 90)
    );
    assert_eq!(fs::read(&side).unwrap(), jpeg);
    assert_eq!(frames.frames.load(Ordering::Relaxed), 0);
    fs::OpenOptions::new()
        .write(true)
        .open(&side)
        .unwrap()
        .set_len((8 << 20) + 1)
        .unwrap();
    fs::write(side.with_extension("png"), png(8193, 1)).unwrap();
    f.scan(&mut lib, &frames).unwrap();
    assert_eq!(frames.counter.load(Ordering::Relaxed), 1);
    assert_eq!(frames.frames.load(Ordering::Relaxed), 1);
    let fallback = first(&mut lib, "one");
    assert_ne!(fallback["cover_id"], first_row["cover_id"]);
    f.scan(&mut lib, &frames).unwrap();
    assert_eq!(frames.frames.load(Ordering::Relaxed), 1);
}

pub(super) fn native_samples() -> PathBuf {
    let companion = PathBuf::from(std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION").unwrap());
    crate::media_routing::configure(crate::media_routing::Configuration {
        companion: Some(companion),
        ..Default::default()
    })
    .unwrap();
    PathBuf::from(std::env::var_os("BILIKARA_TEST_LOCAL_VIDEO").unwrap())
}

#[test]
#[ignore = "requires the real trusted companion and synthetic local video fixtures"]
fn admitted_video_frames_include_the_black_midpoint_and_ignore_titles() {
    let samples = native_samples();
    let f = Fixture::new();
    for name in [
        "middle.mkv",
        "rotated.mp4",
        "camera-hlg.mov",
        "black-middle.mp4",
        "vfr.mkv",
        "unsupported.mp4",
        "avc.mp4",
        "junk.mp4",
    ] {
        fs::copy(samples.join(name), f.source.join(name)).unwrap();
    }
    let mut lib = f.library(&[&f.source]);
    let adapter = super::super::probe::adapter();
    f.scan(&mut lib, &adapter).unwrap();
    assert_eq!(
        first(&mut lib, "unsupported")["reason"],
        "unsupported_codec"
    );
    assert_eq!(first(&mut lib, "junk")["state"], "unavailable");
    assert_eq!(first(&mut lib, "avc")["reason"], "no_audio");
    assert_eq!(query(&mut lib, "discard-this-tag")["matched_count"], 0);
    assert_eq!(query(&mut lib, "MEDIA_TAG_5089")["matched_count"], 0);
    for term in ["middle.mkv", "rotated", "camera-hlg.mov", "black", "vfr"] {
        let row = first(&mut lib, term);
        assert_eq!(row["state"], "available");
        assert!(row["duration_ms"].as_u64().unwrap() > 0);
        let data = bytes(&f, &mut lib, &row);
        let pixels = image::load_from_memory(&data).unwrap().into_rgb8();
        let (w, h) = pixels.dimensions();
        assert!(w.max(h) <= 320);
        let [r, g, b] = pixels.get_pixel(w / 2, h / 2).0;
        match term {
            "middle.mkv" => assert!(r < 25 && g > 220 && b < 25),
            "black" => assert!(r.max(g).max(b) < 12),
            "rotated" | "camera-hlg.mov" => assert_eq!((w, h), (180, 320)),
            _ => {}
        }
    }
}

#[test]
fn cover_storage_never_serves_or_reclaims_an_aliased_or_modified_file() {
    let f = Fixture::new();
    let path = f.source.join("a.mp4");
    fs::write(&path, b"synthetic").unwrap();
    fs::write(path.with_extension("jpg"), jpg(10, 10, [80, 80, 80])).unwrap();
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &Counter::default()).unwrap();
    let row = first(&mut lib, "a");
    let snapshot = lib.snapshot();
    let key = snapshot
        .cover(row["cover_id"].as_str().unwrap(), query::Audience::Host)
        .unwrap();
    let cached = images(&f.dir.join(cover::DIRECTORY)).next().unwrap();
    let alias = f.source.join("other.jpg");
    fs::hard_link(&cached, &alias).unwrap();
    let mut store = cover::Store::open(&f.dir);
    assert!(cover::read(&f.dir, key).is_none());
    store.collect(vec![], || false);
    assert!(cached.exists() && alias.exists());
    fs::remove_file(&alias).unwrap();
    let mut bad = fs::read(&cached).unwrap();
    bad[5] ^= 0x40;
    fs::write(&cached, &bad).unwrap();
    assert!(cover::read(&f.dir, key).is_none());
    store.collect(vec![], || false);
    assert_eq!(fs::read(&cached).unwrap(), bad);
}

#[test]
fn rebuilding_a_failed_cover_retires_only_the_published_object() {
    let f = Fixture::new();
    for name in ["damaged", "swapped", "linked", "legacy"] {
        fs::write(f.source.join(format!("{name}.mp4")), b"synthetic").unwrap();
    }
    let frames = Frames::default();
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &frames).unwrap();
    let dir = f.dir.join(cover::DIRECTORY);
    // Strip the new proof to simulate an index saved by an older version.
    let root = &lib.registry.roots[0];
    let mut entries = storage::load_index(&f.dir, root).unwrap();
    let legacy = entries
        .values_mut()
        .find(|row| row.locator.relative.0.ends_with("legacy.mp4"))
        .unwrap();
    let row = Arc::get_mut(legacy).unwrap();
    let mut record = serde_json::to_value(&row.cover).unwrap();
    record.as_object_mut().unwrap().remove("owner");
    row.cover = serde_json::from_value(record).unwrap();
    let mut tx = Transaction::new(&lib.registry);
    tx.index(&f.dir, &root.root_id, &entries).unwrap();
    tx.publish(&f.dir, &lib.registry).unwrap();
    let mut lib = Library::load(&f.dir).unwrap();
    let alias = f.base.join("extra-link");
    let damaged = b"\xff\xd8interrupted";
    let mut paths = Vec::new();
    for name in ["damaged", "swapped", "linked", "legacy"] {
        let row = first(&mut lib, name);
        let id = row["cover_id"].as_str().unwrap();
        let path = images(&dir)
            .find(|p| p.file_name().unwrap().to_str().unwrap().starts_with(id))
            .unwrap();
        if name == "swapped" {
            fs::rename(&path, f.base.join("old")).unwrap();
        }
        fs::write(&path, damaged).unwrap();
        if name == "linked" {
            fs::hard_link(&path, &alias).unwrap();
        }
        lib.retry_cover(id);
        paths.push((name, path, row));
    }
    let can_prove = paths[0].1.metadata().unwrap().created().is_ok();
    f.scan(&mut lib, &frames).unwrap();
    for (name, path, row) in paths {
        let fresh = first(&mut lib, name);
        assert_eq!(fresh["file_id"], row["file_id"]);
        assert_ne!(fresh["cover_id"], row["cover_id"]);
        bytes(&f, &mut lib, &fresh);
        if name == "damaged" && can_prove {
            assert!(!path.exists());
        } else {
            assert_eq!(fs::read(path).unwrap(), damaged);
        }
    }
    assert_eq!(fs::read(alias).unwrap(), damaged);
    assert_eq!(frames.counter.load(Ordering::Relaxed), 4);
    assert_eq!(frames.frames.load(Ordering::Relaxed), 8);
}

#[test]
fn sweeping_waits_for_idle_and_never_follows_a_replaced_cover_directory() {
    let f = Fixture::new();
    fs::write(f.source.join("one.mp4"), b"synthetic").unwrap();
    fs::write(f.source.join("one.png"), png(5, 7)).unwrap();
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &Counter::default()).unwrap();
    let dir = f.dir.join(cover::DIRECTORY);
    let file = images(&dir).next().unwrap();
    let saved = fs::read(&file).unwrap();
    let mut store = cover::Store::open(&f.dir);
    store.collect(vec![], || true);
    assert!(file.exists());

    let original = f.dir.join("retained");
    fs::rename(&dir, &original).unwrap();
    fs::create_dir(&dir).unwrap();
    // Even a byte-for-byte copy under the same leaf name belongs to
    // another directory. The old worker may not unlink it.
    fs::write(&file, &saved).unwrap();
    store.collect(vec![], || false);
    assert_eq!(fs::read(&file).unwrap(), saved);
    fs::write(dir.join("family.jpg"), b"original").unwrap();
    cover::Store::open(&f.dir).collect(vec![], || false);
    let marker = ".bilikara-local-covers-v1";
    fs::copy(original.join(marker), dir.join(marker)).unwrap();
    cover::Store::open(&f.dir).collect(vec![], || false);
    assert_eq!(fs::read(dir.join("family.jpg")).unwrap(), b"original");
    assert_eq!(fs::read(&file).unwrap(), saved);
    fs::rename(&dir, f.dir.join("unrelated")).unwrap();
    fs::rename(&original, dir).unwrap();
    store.collect(vec![], || false);
    assert!(!file.exists());
}

#[test]
fn a_registered_directory_renamed_over_the_cache_is_never_used_for_writes() {
    let f = Fixture::new();
    let empty = f.base.join("also registered");
    fs::create_dir(&empty).unwrap();
    fs::write(f.source.join("one.mp4"), b"synthetic").unwrap();
    fs::write(f.source.join("one.png"), png(5, 7)).unwrap();
    let mut lib = f.library(&[&f.source, &empty]);
    let cache = f.dir.join(cover::DIRECTORY);
    fs::rename(&empty, &cache).unwrap();
    let _ = f.scan(&mut lib, &Counter::default());
    assert_eq!(fs::read_dir(cache).unwrap().count(), 0);
    let row = first(&mut lib, "one");
    assert_eq!(row["state"], "available");
    assert!(row["cover_id"].is_null());
}

#[test]
fn hints_promote_visible_rows_and_a_busy_thumbnail_is_discarded_and_retried() {
    let f = Fixture::new();
    for n in 0..6 {
        fs::write(f.source.join(format!("song{n}.mp4")), vec![0; n + 1]).unwrap();
    }
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &PendingProbe).unwrap();
    let expected = first(&mut lib, "song4");
    page(&lib.snapshot(), query::Audience::Host, "song4", 0, 8).unwrap();
    struct Busy {
        calls: std::cell::RefCell<Vec<u64>>,
    }
    impl Probe for Busy {
        fn probe(&self, _: &File, _: u64, length: u64, _: &AtomicBool) -> ProbeResult {
            self.calls.borrow_mut().push(length);
            ProbeResult::Available {
                audio_tracks: Some(2),
                duration_ms: Some(1000),
                video: Some(0),
                picture: None,
            }
        }
        fn thumbnail(
            &self,
            _: &File,
            _: u64,
            _: u64,
            _: u32,
            cancel: &AtomicBool,
        ) -> Result<Option<Vec<u8>>, Reason> {
            if self.calls.borrow().len() == 1 {
                cancel.store(true, Ordering::Release);
                return Ok(Some(jpg(20, 20, [255, 0, 0])));
            }
            Ok(Some(jpg(40, 20, [0, 0, 255])))
        }
    }
    let probe = Busy {
        calls: Default::default(),
    };
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    let work = lib.next().unwrap();
    let mut store = cover::Store::open(&f.dir);
    let mut paused = 0;
    scan::run(
        &work,
        &probe,
        Duration::ZERO,
        || {
            if work.interrupt.swap(false, Ordering::AcqRel) {
                paused += 1;
            }
            Ok(())
        },
        |mut batch| {
            store.stage(&work, &mut batch);
            lib.merge(&work, batch)
        },
    )
    .unwrap();
    assert_eq!(paused, 1);
    assert_eq!(probe.calls.borrow()[0], 5);
    assert_eq!(probe.calls.borrow().len(), 6);
    lib.save_scan(&f.dir, &work).unwrap();
    lib.finish(&work, Ok(())).unwrap();
    assert_eq!(first(&mut lib, "song4")["state"], "checking");
    f.drain(&mut lib, &probe, Duration::ZERO, || Ok(()))
        .unwrap();
    assert_eq!(probe.calls.borrow()[6], 5);
    assert_eq!(probe.calls.borrow().len(), 7);
    let row = first(&mut lib, "song4");
    assert_eq!(expected["file_id"], row["file_id"]);
    assert_eq!(
        image::load_from_memory(&bytes(&f, &mut lib, &row))
            .unwrap()
            .width(),
        40
    );
    assert_eq!(images(&f.dir.join(cover::DIRECTORY)).count(), 6);
}

#[test]
#[ignore = "20k files with 400 real probe and decode operations, plus cache turnover"]
fn mixed_twenty_thousand_covers() {
    const REAL: usize = 400;
    const COUNT: usize = 20_000;
    let sample = fs::read(native_samples().join("handler.mp4")).unwrap();
    let f = Fixture::new();
    for n in 0..COUNT {
        fs::write(
            f.source.join(format!("test-{n:05}.mp4")),
            if n < REAL { &sample[..] } else { b"fake" },
        )
        .unwrap();
    }
    struct Mixed {
        native: Box<dyn Probe>,
        fake: Vec<u8>,
        probes: Arc<AtomicUsize>,
        frames: Arc<AtomicUsize>,
        decoded: Arc<AtomicUsize>,
    }
    impl Probe for Mixed {
        fn probe(&self, file: &File, offset: u64, length: u64, cancel: &AtomicBool) -> ProbeResult {
            self.probes.fetch_add(1, Ordering::Relaxed);
            if length > 4 {
                return self.native.probe(file, offset, length, cancel);
            }
            ProbeResult::Available {
                audio_tracks: Some(2),
                duration_ms: Some(2000),
                video: Some(0),
                picture: None,
            }
        }
        fn thumbnail(
            &self,
            file: &File,
            offset: u64,
            length: u64,
            video: u32,
            cancel: &AtomicBool,
        ) -> Result<Option<Vec<u8>>, Reason> {
            self.frames.fetch_add(1, Ordering::Relaxed);
            if length > 4 {
                let data = self.native.thumbnail(file, offset, length, video, cancel)?;
                if data.is_some() {
                    self.decoded.fetch_add(1, Ordering::Relaxed);
                }
                return Ok(data);
            }
            Ok(Some(self.fake.clone()))
        }
    }
    let probes = Arc::<AtomicUsize>::default();
    let frames = Arc::<AtomicUsize>::default();
    let decoded = Arc::<AtomicUsize>::default();
    let fake = jpg(320, 180, [8, 32, 60]);
    let factory = move |activity| Mixed {
        native: Box::new(super::super::probe::watched(activity)),
        fake: fake.clone(),
        probes: probes.clone(),
        frames: frames.clone(),
        decoded: decoded.clone(),
    };
    let probe = factory(super::super::probe::Activity::default());
    let reads = || {
        let make = factory.clone();
        scan::FileReads::new(
            move |activity| Box::new(make(activity)),
            || {},
            scan::Limits::default(),
        )
    };
    let mut library = f.library(&[&f.source]);
    let start = Instant::now();
    f.run_with(&mut library, &probe, scan::STABILITY, || Ok(()), reads)
        .unwrap();
    let initial = start.elapsed();
    let sizes = || {
        images(&f.dir.join(cover::DIRECTORY))
            .map(|file| file.metadata().unwrap().len())
            .collect::<Vec<_>>()
    };
    let files = sizes();
    assert_eq!(files.len(), COUNT);
    assert!(
        files
            .iter()
            .all(|&length| length > 0 && length <= 24 * 1024)
    );
    let bytes_total = files.iter().sum::<u64>();
    assert_eq!(probe.decoded.load(Ordering::Relaxed), REAL);
    assert_eq!(probe.probes.load(Ordering::Relaxed), COUNT);
    assert_eq!(probe.frames.load(Ordering::Relaxed), COUNT);
    drop(library);
    let loaded = Instant::now();
    let mut library = Library::load(&f.dir).unwrap();
    let load = loaded.elapsed();
    let refresh = Instant::now();
    f.run_with(&mut library, &probe, scan::STABILITY, || Ok(()), reads)
        .unwrap();
    let rescan = refresh.elapsed();
    assert_eq!(probe.probes.load(Ordering::Relaxed), COUNT);
    assert_eq!(probe.frames.load(Ordering::Relaxed), COUNT);
    let page = query(&mut library, "");
    assert_eq!(page["matched_count"], COUNT);
    let before = Instant::now();
    let page_bytes = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .take(6)
        .map(|row| bytes(&f, &mut library, row).len())
        .sum::<usize>();
    let page_read = before.elapsed();
    assert!(page_bytes <= 144 * 1024);
    println!(
        "20k covers real={REAL} initial={initial:?} load={load:?} rescan={rescan:?} repeated_probes=0 repeated_frames=0 storage={bytes_total}B max={}B six={page_bytes}B read={page_read:?}",
        files.iter().max().unwrap()
    );
    let old = first(&mut library, "19999");
    let broken = first(&mut library, "19997");
    let id = broken["cover_id"].as_str().unwrap();
    let damaged = images(&f.dir.join(cover::DIRECTORY))
        .find(|p| p.file_name().unwrap().to_str().unwrap().starts_with(id))
        .unwrap();
    let can_prove = damaged.metadata().unwrap().created().is_ok();
    if can_prove {
        fs::write(&damaged, b"\xff\xd8").unwrap();
        library.retry_cover(id);
    }
    fs::write(f.source.join("test-19999.png"), png(210, 60)).unwrap();
    fs::rename(
        f.source.join("test-19998.mp4"),
        f.source.join("replacement.mp4"),
    )
    .unwrap();
    f.run_with(&mut library, &probe, Duration::ZERO, || Ok(()), reads)
        .unwrap();
    let fresh = first(&mut library, "19999");
    assert_eq!(old["file_id"], fresh["file_id"]);
    assert_ne!(old["cover_id"], fresh["cover_id"]);
    assert!(first(&mut library, "replacement")["cover_id"].is_string());
    if can_prove {
        let rebuilt = first(&mut library, "19997");
        assert_eq!(rebuilt["file_id"], broken["file_id"]);
        assert_ne!(rebuilt["cover_id"], broken["cover_id"]);
        bytes(&f, &mut library, &rebuilt);
        assert!(!damaged.exists());
    }
    assert_eq!(sizes().len(), COUNT);
    assert_eq!(probe.probes.load(Ordering::Relaxed), COUNT + 1);
    assert_eq!(
        probe.frames.load(Ordering::Relaxed),
        COUNT + 1 + usize::from(can_prove)
    );
}
