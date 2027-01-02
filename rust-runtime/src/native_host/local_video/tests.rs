// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::{
    Library, Reason,
    desktop::{Grant, Kind, Locator, NativePath},
    id,
    probe::{PendingProbe, Probe, ProbeResult},
    query, scan,
    storage::{self, Root, Transaction},
};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

mod boundaries;
mod cover_playback;
mod covers;
mod documents;
mod eviction;
mod fat_drives;
mod frame_retry;
mod probe_version;
mod recovery;

#[test]
fn trial_timeout_revokes_the_reader_and_reports_a_distinct_reason() {
    // The simulated phones use the same two readers.
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (sender, reader) = std::sync::mpsc::channel();
    let (done, cancelled) = std::sync::mpsc::channel();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let error = runtime
        .block_on(super::external_until(
            Arc::default(),
            false,
            Duration::from_millis(30),
            move |flag| {
                reader.recv_timeout(Duration::from_secs(3)).unwrap();
                done.send(flag.load(Ordering::Acquire)).unwrap();
                Ok(())
            },
        ))
        .unwrap_err();
    assert_eq!((error.status, error.code.as_str()), (503, "read_timeout"));
    sender.send(()).unwrap();
    assert!(cancelled.recv_timeout(Duration::from_secs(3)).unwrap());
}
mod resilience;
mod scale;
mod staging;
mod stalls;
#[cfg(unix)]
mod unix;

struct Fixture {
    base: PathBuf,
    dir: PathBuf,
    source: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        // The Host resolves its data directory too: /var on macOS, and on
        // Windows a short name such as RUNNER~1.
        let temp = std::env::temp_dir().canonicalize().unwrap();
        // Keep the normal drive form there for New-Item -ItemType Junction,
        // which expects a DOS target path.
        #[cfg(windows)]
        let temp = PathBuf::from(temp.to_str().unwrap().strip_prefix(r"\\?\").unwrap());
        let base = temp.join(format!("local-library-test-{}", id().unwrap()));
        let dir = base.join("app-data");
        let source = base.join("PRIVATE-ROOT-中日🎤");
        fs::create_dir(&base).unwrap();
        fs::create_dir(&dir).unwrap();
        fs::create_dir(&source).unwrap();
        Self { base, dir, source }
    }

    fn library(&self, grants: &[&Path]) -> Library {
        self.granted(grants.iter().map(|path| {
            let kind = if path.is_dir() {
                Kind::Tree
            } else {
                Kind::Files
            };
            Grant::trial(kind, NativePath(path.to_path_buf())).unwrap()
        }))
    }

    fn granted(&self, grants: impl IntoIterator<Item = Grant>) -> Library {
        let registry = storage::load(&self.dir).unwrap();
        let mut tx = Transaction::new(&registry);
        for grant in grants {
            tx.next.roots.push(Root {
                root_id: id().unwrap(),
                grant: Arc::new(grant),
                private: false,
                updated_at: None,
                index_id: None,
            });
        }
        tx.publish(&self.dir, &registry).unwrap();
        Library::load(&self.dir).unwrap()
    }

    fn scan(&self, library: &mut Library, probe: &dyn Probe) -> Result<(), Reason> {
        self.run(library, probe, Duration::ZERO, || Ok(()))
    }

    fn run(
        &self,
        library: &mut Library,
        probe: &dyn Probe,
        wait: Duration,
        checkpoint: impl FnMut() -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        library.schedule(&library.ids(), &id().unwrap()).unwrap();
        self.drain(library, probe, wait, checkpoint)
    }

    fn run_with(
        &self,
        library: &mut Library,
        probe: &dyn Probe,
        wait: Duration,
        checkpoint: impl FnMut() -> Result<(), Reason>,
        reads: impl Fn() -> scan::FileReads,
    ) -> Result<(), Reason> {
        library.schedule(&library.ids(), &id().unwrap()).unwrap();
        self.drain_with(library, probe, wait, checkpoint, reads)
    }

    // A picker schedules its own scan. Do not replace it with a refresh.
    fn drain(
        &self,
        library: &mut Library,
        probe: &dyn Probe,
        wait: Duration,
        checkpoint: impl FnMut() -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        self.drain_with(library, probe, wait, checkpoint, scan::FileReads::inline)
    }

    fn drain_with(
        &self,
        library: &mut Library,
        probe: &dyn Probe,
        wait: Duration,
        mut checkpoint: impl FnMut() -> Result<(), Reason>,
        reads: impl Fn() -> scan::FileReads,
    ) -> Result<(), Reason> {
        let mut result = Ok(());
        let mut store = super::cover::Store::open(&self.dir);
        store.protect(library);
        let progress = super::worker::Checkpoints::new();
        while let Some(mut work) = library.next() {
            store.prepare(&mut work, |_| checkpoint())?;
            let outcome =
                scan::run_with(&work, probe, reads(), wait, &mut checkpoint, |mut batch| {
                    store.stage(&work, &mut batch);
                    batch.prepare(&work.grant);
                    library.merge(&work, batch)?;
                    progress.accepted();
                    if progress.due() {
                        if let Some(write) = library.checkpoint() {
                            library.commit_write(write.save(&self.dir)?.unwrap());
                        }
                        progress.saved();
                    }
                    Ok(())
                });
            if library.save_scan(&self.dir, &work)? > 0 {
                progress.saved();
            }
            library.finish(&work, outcome)?;
            result = result.and(outcome);
        }
        store.collect(library.cover_indexes(), || false);
        result
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // Only this test's own newly created tree, including its synthetic inputs.
        fs::remove_dir_all(&self.base).unwrap();
    }
}

/// Real grants and indexes beside a library that another module's test owns.
pub(crate) fn register_sources(data: &Path, sources: &[&Path]) {
    let f = std::mem::ManuallyDrop::new(Fixture {
        base: PathBuf::new(),
        dir: data.into(),
        source: PathBuf::new(),
    });
    let mut library = f.library(sources);
    f.scan(&mut library, &Counter::default()).unwrap();
}

#[derive(Default)]
struct Counter(AtomicUsize);
impl Counter {
    fn calls(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}
impl Probe for Counter {
    fn probe(&self, mut file: &File, offset: u64, length: u64, cancel: &AtomicBool) -> ProbeResult {
        assert!(!cancel.load(Ordering::Acquire));
        assert_eq!(offset, 0);
        assert_eq!(length, file.metadata().unwrap().len());
        assert!(
            file.write(b"x").is_err(),
            "adapter must receive only a read handle"
        );
        self.0.fetch_add(1, Ordering::Relaxed);
        ProbeResult::Available {
            audio_tracks: Some(2),
            duration_ms: Some(42_000),
            video: None,
            picture: None,
        }
    }
}

fn query(library: &mut Library, q: &str) -> Value {
    library.snapshot().inspect(q)
}

/// What the page reads, here of the one device.
fn page(
    view: &query::Snapshot,
    audience: query::Audience,
    q: &str,
    offset: u32,
    limit: u32,
) -> Result<Value, Reason> {
    let page = query::Page {
        q: q.into(),
        offset,
        limit,
        scoped: true,
    };
    view.page(audience, true, &query::Screen::default(), 1, Some(page))
}

/// A scan that found something rewrites the index. So does this.
fn resave(fixture: &Fixture, library: &mut Library) {
    library.touch();
    let write = library.checkpoint().unwrap();
    let saved = write.save(&fixture.dir).unwrap().unwrap();
    library.commit_write(saved);
}

fn first(library: &mut Library, q: &str) -> Value {
    let result = query(library, q);
    assert_eq!(result["matched_count"], 1, "{q}: {result}");
    result["items"][0].clone()
}

#[test]
fn selection_is_private_and_pending_rows_are_revisited_once_after_restart() {
    let fixture = Fixture::new();
    let nested = fixture.source.join("カタカナ");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("雲海🎤.mkv"), b"sample one").unwrap();
    fs::write(
        fixture.source.join("林 - 青空 (Off Vocal).mp4"),
        b"sample two",
    )
    .unwrap();
    fs::write(fixture.source.join("hidden.txt"), b"not video").unwrap();
    fs::write(fixture.source.join(".ignore.mp4"), b"dot file").unwrap();
    let mut lib = fixture.library(&[&fixture.source]);
    fixture.scan(&mut lib, &PendingProbe).unwrap();
    let result = query(&mut lib, "");
    assert_eq!(result["matched_count"], 2);
    assert!(!result.to_string().contains("PRIVATE-ROOT"));
    assert_eq!(lib.list()["roots"][0]["name"], "PRIVATE-ROOT-中日🎤");
    assert!(!lib.list().to_string().contains("local-library-test-"));
    let pending = first(&mut lib, "かたかな 🎤");
    assert_eq!(pending["state"], "checking");
    assert_eq!(pending["folder"], "カタカナ");
    assert!(pending["cover_id"].is_null());
    let second = first(&mut lib, "林 OFF");
    assert_eq!(second["artist"], "林");
    assert_eq!(second["title"], "青空 (Off Vocal)");
    let mut loaded = Library::load(&fixture.dir).unwrap();
    let probe = Counter::default();
    fixture.scan(&mut loaded, &probe).unwrap();
    assert_eq!(probe.calls(), 2);
    let available = first(&mut loaded, "🎤");
    assert_eq!(available["file_id"], pending["file_id"]);
    assert_eq!(available["state"], "available");
    assert_eq!(available["duration_ms"], 42_000);
    drop(loaded);
    let mut loaded = Library::load(&fixture.dir).unwrap();
    fixture.scan(&mut loaded, &probe).unwrap();
    assert_eq!(probe.calls(), 2, "unchanged entries must not be reprobed");
    assert_eq!(first(&mut loaded, "🎤"), available);
    let view = loaded.snapshot();
    let host = |offset, limit| page(&view, query::Audience::Host, "", offset, limit);
    assert_eq!(host(0, 1).unwrap()["next_offset"], 1);
    assert!(host(1, 1).unwrap()["next_offset"].is_null());
    assert!(host(0, 97).is_err() && host(0, 0).is_err());
}

#[test]
fn private_list_exposes_only_the_bounded_sanitized_leaf_or_song_title() {
    let f = Fixture::new();
    let song = f.source.join("歌手 - 曲名.mp4");
    fs::write(&song, b"song").unwrap();
    let mut lib = f.library(&[&f.source, &song]);
    f.scan(&mut lib, &PendingProbe).unwrap();
    let filename = format!("名\n\r\u{7f}{}", "🎵".repeat(301));
    // Simulate bytes that some desktop file systems don't permit. Only the
    // list projection uses this path. No I/O is attempted on a mock name.
    Arc::make_mut(&mut lib.registry.roots[0].grant).path.0 =
        f.base.join("SECRET_PARENT").join(filename);
    let list = lib.list();
    assert_eq!(list["roots"][0]["name"], format!("名{}", "🎵".repeat(255)));
    assert_eq!(list["roots"][1]["name"], "曲名");
    assert!(!list.to_string().contains("SECRET_PARENT"));
    let snapshot = lib.snapshot();
    for view in [query::Audience::Host, query::Audience::Lan] {
        let public = page(&snapshot, view, "", 0, 8).unwrap();
        assert!(!public.to_string().contains("SECRET_PARENT"));
        assert!(!public.to_string().contains("🎵"));
        assert!(public["items"][0].get("name").is_none());
    }
    assert!(!format!("{lib:?}").contains("SECRET_PARENT"));
}

#[test]
fn a_multiselect_observes_all_changes_before_rechecking_any_file() {
    let f = Fixture::new();
    let paths: Vec<_> = (0..5)
        .map(|n| {
            let path = f.source.join(format!("track-{n}.mp4"));
            fs::write(&path, b"sample").unwrap();
            path
        })
        .collect();
    let mut lib = f.library(&paths.iter().map(PathBuf::as_path).collect::<Vec<_>>());
    let probe = Counter::default();
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    for pass in 0..2 {
        for _ in &paths {
            let work = lib.next().unwrap();
            assert_eq!(work.recheck.is_some(), pass == 1);
            scan::run(
                &work,
                &probe,
                Duration::from_millis(5),
                || Ok(()),
                |batch| lib.merge(&work, batch),
            )
            .unwrap();
            lib.finish(&work, Ok(())).unwrap();
        }
        if pass == 0 {
            assert_eq!(probe.calls(), 0);
            assert_eq!(query(&mut lib, "")["matched_count"], 5);
            fs::write(&paths[1], b"still writing").unwrap();
        }
    }
    assert!(lib.next().is_none());
    assert_eq!(probe.calls(), 4);
    assert_eq!(first(&mut lib, "track-1")["reason"], "writing");
    f.scan(&mut lib, &probe).unwrap();
    assert_eq!(probe.calls(), 5);
}

#[test]
fn lan_filters_before_matching_counting_and_slicing_but_keeps_checking() {
    let fixture = Fixture::new();
    for (name, size) in [("A", 1), ("B", 2), ("C", 1), ("D", 3), ("E", 4)] {
        fs::write(fixture.source.join(format!("{name}.mp4")), vec![0u8; size]).unwrap();
    }
    struct Mixed;
    impl Probe for Mixed {
        fn probe(&self, _: &File, _: u64, length: u64, _: &AtomicBool) -> ProbeResult {
            match length {
                1 => ProbeResult::Unavailable(Reason::MissingComponent),
                2 => ProbeResult::Checking,
                4 => ProbeResult::Unavailable(Reason::Damaged),
                _ => ProbeResult::Available {
                    audio_tracks: Some(2),
                    duration_ms: Some(2000),
                    video: None,
                    picture: None,
                },
            }
        }
    }
    let mut lib = fixture.library(&[&fixture.source]);
    fixture.scan(&mut lib, &Mixed).unwrap();
    let host = query(&mut lib, "");
    assert_eq!(host["matched_count"], 5);
    assert_eq!(host["items"][0]["reason"], "missing_component");
    let snapshot = lib.snapshot();
    let page = |q, offset| page(&snapshot, query::Audience::Lan, q, offset, 1).unwrap();
    let first = page("", 0);
    assert_eq!(first["matched_count"], 3);
    assert_eq!(first["next_offset"], 1);
    assert_eq!(first["items"][0]["title"], "B");
    assert!(first["items"][0]["supported"].is_null());
    let last = page("", 1);
    assert_eq!(last["items"][0]["title"], "D");
    assert_eq!(last["items"][0]["supported"], true);
    // What can never be played is listed with its reason.
    let refused = page("", 2);
    assert_eq!(refused["items"][0]["title"], "E");
    assert_eq!(refused["items"][0]["supported"], false);
    assert_eq!(refused["items"][0]["reason"], "unsupported");
    assert!(refused["next_offset"].is_null());
    assert_eq!(page("C", 0)["matched_count"], 0);
    assert_eq!(page("", 3)["items"], json!([]));
}

#[test]
fn overlapping_grants_do_not_rebind_the_old_id_after_a_rename() {
    let f = Fixture::new();
    let nested = f.source.join("child");
    fs::create_dir(&nested).unwrap();
    let old = nested.join("alpha.mp4");
    fs::write(&old, b"music").unwrap();
    let mut lib = f.library(&[&f.source, &nested, &old]);
    let probe = Counter::default();
    f.scan(&mut lib, &probe).unwrap();
    let previous = first(&mut lib, "alpha");
    fs::rename(old, nested.join("beta.mp4")).unwrap();
    assert_eq!(f.scan(&mut lib, &probe), Err(Reason::Offline));
    let new = first(&mut lib, "beta");
    assert_ne!(previous["file_id"], new["file_id"]);
    assert_eq!(first(&mut lib, "alpha")["state"], "unavailable");
    assert_eq!(probe.calls(), 2);
}

#[test]
fn newly_listed_hard_links_keep_one_identity_even_when_they_sort_first() {
    let f = Fixture::new();
    let first_name = f.source.join("z.mp4");
    let link = f.source.join("a.mp4");
    fs::write(&first_name, b"same object").unwrap();
    let mut lib = f.library(&[&f.source]);
    let probe = Counter::default();
    f.scan(&mut lib, &probe).unwrap();
    let original = first(&mut lib, "")["file_id"].clone();
    fs::hard_link(&first_name, &link).unwrap();
    f.scan(&mut lib, &probe).unwrap();
    assert_eq!(first(&mut lib, "")["file_id"], original);
    assert_eq!(probe.calls(), 1);
    fs::remove_file(&first_name).unwrap();
    f.scan(&mut lib, &probe).unwrap();
    let mut loaded = Library::load(&f.dir).unwrap();
    let only = first(&mut loaded, "");
    assert_eq!(only["title"], "a");
    assert_eq!(only["file_id"], original);
    assert_eq!(only["state"], "available");
}

#[test]
fn renaming_a_song_back_does_not_revive_a_retired_id() {
    let f = Fixture::new();
    let a = f.source.join("Alpha.mp4");
    let b = f.source.join("alpha.mp4");
    fs::write(&a, b"song").unwrap();
    let mut lib = f.library(&[&f.source]);
    let probe = Counter::default();
    let mut ids = std::collections::HashSet::new();
    for next in [&b, &a, &b] {
        f.scan(&mut lib, &probe).unwrap();
        let result = query(&mut lib, "");
        let present: Vec<_> = result["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["state"] == "available")
            .collect();
        assert_eq!(present.len(), 1);
        assert!(ids.insert(present[0]["file_id"].as_str().unwrap().to_owned()));
        let current = if next == &a { &b } else { &a };
        fs::rename(current, f.base.join("moving")).unwrap();
        fs::rename(f.base.join("moving"), next).unwrap();
    }
    assert_eq!(probe.calls(), 3);
}

#[test]
fn revoking_an_alias_restarts_the_other_reader_without_accepting_its_late_batch() {
    let f = Fixture::new();
    let original = f.source.join("original.mp4");
    let sibling = f.base.join("sibling");
    fs::create_dir(&sibling).unwrap();
    fs::write(&original, b"shared").unwrap();
    fs::hard_link(&original, sibling.join("alias.mp4")).unwrap();
    let mut library = f.library(&[&f.source, &sibling]);
    let probe = Counter::default();
    f.scan(&mut library, &probe).unwrap();
    assert_eq!(probe.calls(), 1);
    let roots = library.ids();
    let job = id().unwrap();
    library.schedule(&roots[1..], &job).unwrap();
    let obsolete = library.next().unwrap();
    assert_eq!(obsolete.others.len(), 1);
    library.remove(&f.dir, &roots[0]).unwrap();
    assert!(obsolete.cancel.load(Ordering::Acquire));
    let late = scan::Batch {
        changes: vec![scan::Change::Forget {
            root_id: roots[1].clone(),
            path: NativePath("alias.mp4".into()),
        }],
    };
    assert_eq!(library.merge(&obsolete, late), Err(Reason::SourceChanged));
    assert_eq!(library.list()["roots"][0]["job_id"], job);
    assert_eq!(first(&mut library, "")["title"], "alias");
    let resumed = library.next().unwrap();
    assert!(resumed.others.is_empty());
    assert!(!resumed.cancel.load(Ordering::Acquire));
    library.remove(&f.dir, &roots[1]).unwrap();
    assert!(resumed.cancel.load(Ordering::Acquire));
    assert_eq!(fs::read(original).unwrap(), b"shared");
}

#[test]
fn nested_and_file_grants_share_only_identical_objects() {
    let fixture = Fixture::new();
    let child = fixture.source.join("授权子目录");
    fs::create_dir(&child).unwrap();
    let video = child.join("原名.mp4");
    fs::write(&video, b"abc").unwrap();
    fs::write(fixture.source.join("原名.mp4"), b"abc").unwrap();
    let mut lib = fixture.library(&[&fixture.source, &child, &video]);
    let probe = Counter::default();
    fixture.scan(&mut lib, &probe).unwrap();
    assert_eq!(probe.calls(), 2);
    assert_eq!(query(&mut lib, "原名")["matched_count"], 2);
    assert_eq!(query(&mut lib, "授权子目录")["matched_count"], 0);
    assert!(!query(&mut lib, "").to_string().contains("授权子目录"));
    let item = json!({"file_id":lib.sources().last().unwrap().1.values().next().unwrap().file_id});
    let key = item["file_id"].as_str().unwrap();
    assert_eq!(lib.list()["roots"][2]["name"], "原名");
    let ids = lib.ids();
    lib.remove(&fixture.dir, &ids[0]).unwrap();
    lib.remove(&fixture.dir, &ids[1]).unwrap();
    let mut loaded = Library::load(&fixture.dir).unwrap();
    assert_eq!(query(&mut loaded, "")["matched_count"], 1);
    assert_eq!(first(&mut loaded, "原名")["file_id"], key);
    loaded.remove(&fixture.dir, &ids[2]).unwrap();
    assert_eq!(query(&mut loaded, "")["matched_count"], 0);
    assert_eq!(fs::read(&video).unwrap(), b"abc");
    let mut remaining: Vec<_> = fs::read_dir(&fixture.dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    remaining.sort();
    assert_eq!(
        remaining,
        [storage::TABLE, storage::PREVIOUS].map(std::ffi::OsString::from)
    );
    fs::remove_file(fixture.dir.join(storage::TABLE)).unwrap();
    assert!(Library::load(&fixture.dir).unwrap().ids().is_empty());
}

#[test]
fn rename_replace_and_change_issue_new_ids_while_unplugging_preserves_them() {
    let fixture = Fixture::new();
    let from = fixture.source.join("旧名.mp4");
    let to = fixture.source.join("新名.mp4");
    fs::write(&from, b"first").unwrap();
    let mut lib = fixture.library(&[&fixture.source]);
    let probe = Counter::default();
    fixture.scan(&mut lib, &probe).unwrap();
    let old = first(&mut lib, "旧名");
    fs::rename(&from, &to).unwrap();
    fixture.scan(&mut lib, &probe).unwrap();
    let renamed = first(&mut lib, "新名");
    assert_ne!(renamed["file_id"], old["file_id"]);
    assert_eq!(first(&mut lib, "旧名")["reason"], "local_missing");
    fs::rename(&to, fixture.base.join("away.mp4")).unwrap();
    fs::write(&to, b"first").unwrap();
    fixture.scan(&mut lib, &probe).unwrap();
    let replacement = first(&mut lib, "新名");
    assert_ne!(replacement["file_id"], renamed["file_id"]);
    fs::write(&to, b"growing replacement").unwrap();
    fixture.scan(&mut lib, &probe).unwrap();
    let changed = first(&mut lib, "新名");
    assert_ne!(changed["file_id"], replacement["file_id"]);
    let away = fixture.base.join("detached");
    fs::rename(&fixture.source, &away).unwrap();
    assert_eq!(fixture.scan(&mut lib, &probe), Err(Reason::Offline));
    assert_eq!(first(&mut lib, "新名")["reason"], "offline");
    assert_eq!(lib.list()["roots"][0]["state"], "offline");
    assert_eq!(
        storage::load_index(&fixture.dir, &lib.registry.roots[0])
            .unwrap()
            .len(),
        2
    );
    fs::rename(&away, &fixture.source).unwrap();
    fixture.scan(&mut lib, &probe).unwrap();
    assert_eq!(first(&mut lib, "新名"), changed);
    assert_eq!(probe.calls(), 4);
}

#[test]
fn an_interrupted_walk_never_marks_a_previous_entry_missing() {
    let fixture = Fixture::new();
    for index in 0..200 {
        fs::write(fixture.source.join(format!("歌-{index}.mp4")), b"abc").unwrap();
    }
    let mut lib = fixture.library(&[&fixture.source]);
    fixture.scan(&mut lib, &PendingProbe).unwrap();
    fs::remove_file(fixture.source.join("歌-55.mp4")).unwrap();
    let mut count = 0;
    let result = fixture.run(&mut lib, &PendingProbe, Duration::ZERO, || {
        count += 1;
        if count == 100 {
            Err(Reason::ReadFailed)
        } else {
            Ok(())
        }
    });
    assert_eq!(result, Err(Reason::ReadFailed));
    assert_eq!(lib.list()["roots"][0]["scanned"], 200);
    assert!(first(&mut lib, "歌-55.mp4")["reason"].is_null());
    let mut loaded = Library::load(&fixture.dir).unwrap();
    assert!(first(&mut loaded, "歌-55.mp4")["reason"].is_null());
    fixture.scan(&mut loaded, &PendingProbe).unwrap();
    assert_eq!(first(&mut loaded, "歌-55.mp4")["reason"], "local_missing");
}

#[test]
fn writing_and_invalidated_job_never_publish_a_late_probe() {
    let fixture = Fixture::new();
    let path = fixture.source.join("流动.mp4");
    fs::write(&path, b"before").unwrap();
    struct GrowingFile(PathBuf);
    impl Probe for GrowingFile {
        fn probe(&self, _: &File, _: u64, _: u64, _: &AtomicBool) -> ProbeResult {
            fs::write(&self.0, b"external concurrent writer").unwrap();
            ProbeResult::Available {
                audio_tracks: Some(2),
                duration_ms: None,
                video: None,
                picture: None,
            }
        }
    }
    let mut lib = fixture.library(&[&fixture.source]);
    fixture.scan(&mut lib, &GrowingFile(path)).unwrap();
    assert_eq!(first(&mut lib, "流动")["reason"], "writing");
    let job = id().unwrap();
    lib.schedule(&lib.ids(), &job).unwrap();
    let work = lib.next().unwrap();
    lib.paused(&work, true).unwrap();
    assert_eq!(lib.list()["roots"][0]["state"], "paused");
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    assert!(work.cancel.load(Ordering::Acquire));
    assert_eq!(
        lib.merge(&work, scan::Batch::default()),
        Err(Reason::SourceChanged)
    );
    assert_eq!(lib.finish(&work, Ok(())), Err(Reason::SourceChanged));
    assert_eq!(lib.list()["roots"][0]["state"], "queued");
    fixture.scan(&mut lib, &Counter::default()).unwrap();
    assert_eq!(first(&mut lib, "流动")["state"], "available");
}
