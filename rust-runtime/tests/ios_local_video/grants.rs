// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use crate::{
    Temporary,
    activity::{Event, PREFLIGHT_TIME, Read},
    files::{Files, Grant, Lease, Resolved, Result, System, Target},
    policy::{Answer, Choice, Requests},
};
use bilikara_runtime::native_host::{
    Picked, Selection,
    local_source::{Cancel, Document, Failure, LocalSource, Purpose, admission},
};
use serde_json::json;
use std::{
    fs::{self, File},
    io::{Read as _, Seek, SeekFrom},
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::Ordering, mpsc},
    thread,
    time::{Duration, Instant},
};

type Trace = Arc<Mutex<Vec<&'static str>>>;
type Gate = Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>;
const MEDIA_TOKEN: &str = "U0VDUkVULWJvb2ttYXJr";
const DUAL_NAME: &str = "双轨 日本語 🎤.mkv";

struct Stop(Trace, &'static str);
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(self.1);
    }
}

#[derive(Default)]
struct Provider {
    documents: PathBuf,
    trace: Trace,
    stall: Gate,
    inspecting: Gate,
    split: Gate,
    partial: bool,
}

impl Provider {
    fn event(&self, event: &'static str) {
        self.trace.lock().unwrap().push(event);
    }

    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.trace.lock().unwrap())
    }

    fn stall(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        Self::block(&self.stall)
    }

    fn block(gate: &Gate) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered, ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        *gate.lock().unwrap() = Some((entered, wait));
        (ready, release)
    }

    fn wait_if_needed(&self) {
        let work = self.stall.lock().unwrap().take();
        if let Some((entered, wait)) = work {
            entered.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
        }
    }
}

impl System for Provider {
    type Url = &'static str;

    fn token(&self, url: &Self::Url, read: &Read) -> Result<String> {
        self.event("selected");
        self.wait_if_needed();
        read.check()?;
        Ok((*url).to_owned())
    }

    fn resolve(&self, grant: Grant<'_>, renew: bool, read: &Read) -> Result<Resolved> {
        let token = match grant {
            Grant::Documents(prefix) => {
                return Ok(Resolved::documents(self.documents.clone(), prefix));
            }
            Grant::Bookmark(token) => token,
        };
        let base = match token {
            "denied" => return Err(Failure::PermissionLost),
            "unplugged" => return Err(Failure::Offline),
            "gone" => self.documents.join("missing.mp4"),
            "tree" => self.documents.clone(),
            "second" | "regranted" => self.documents.join("second.mp4"),
            MEDIA_TOKEN => self.documents.join(DUAL_NAME),
            "file" | "stale" | "unrenewable" | "oversized" => self.documents.join("track.mp4"),
            _ => return Err(Failure::Read),
        };
        let split = admission().purpose == Purpose::Split;
        self.event(if split { "split-start" } else { "start" });
        Resolved::external(
            base,
            Stop(
                self.trace.clone(),
                if split { "split-stop" } else { "stop" },
            ),
            matches!(token, "stale" | "unrenewable" | "oversized"),
            renew,
            |_| {
                read.check()?;
                self.event("renew");
                match token {
                    "unrenewable" => Err(Failure::PermissionLost),
                    "oversized" => Ok("a".repeat(8193)),
                    _ => Ok("file".into()),
                }
            },
        )
    }

    fn coordinate(&self, target: &Target<'_>, content: bool, read: &Read) -> Result<Lease> {
        read.check()?;
        if target.id == "rejected" {
            return Err(Failure::Offline);
        }
        let access = admission();
        if content && access.purpose == Purpose::Split {
            let block = self.split.lock().unwrap().take();
            if let Some((entered, wait)) = block {
                assert!(access.crosses_departure, "preparing the current song");
                entered.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(45)).unwrap();
            }
            return Ok(Box::new(Stop(self.trace.clone(), "split-end")));
        }
        self.event(if content { "content" } else { "metadata" });
        Ok(Box::new(Stop(self.trace.clone(), "end")))
    }

    fn preflight_info(&self, target: &Target<'_>, read: &Read) -> Result<Document> {
        let _coordination = self.coordinate(target, false, read)?;
        if target.base.ends_with("second.mp4") {
            let work = self.inspecting.lock().unwrap().take();
            if let Some((entered, wait)) = work {
                entered.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(10)).unwrap();
            }
        }
        read.check()?;
        self.info(target)
    }

    #[cfg(any(target_os = "linux", target_vendor = "apple"))]
    fn info(&self, target: &Target<'_>) -> Result<Document> {
        let mut document = crate::unix::info(target, |path| {
            Ok(crate::unix::Resource {
                volume: Some("test-volume".into()),
                not_downloaded: path.ends_with("cloud.mp4"),
            })
        })?;
        if document.name == "virtual.mp4" {
            document.issue = Some(Failure::Unseekable);
        }
        Ok(document)
    }

    #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
    fn info(&self, target: &Target<'_>) -> Result<Document> {
        let path = target.joined_path();
        let meta = path.metadata().map_err(|_| Failure::Missing)?;
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let issue = match name.as_str() {
            "cloud.mp4" => Some(Failure::NotDownloaded),
            "virtual.mp4" => Some(Failure::Unseekable),
            _ => None,
        };
        Ok(Document {
            identity: format!("fixture-{name}"),
            id: target.id.into(),
            name,
            directory: meta.is_dir(),
            size: meta.is_file().then_some(meta.len()),
            modified_ms: None,
            issue,
        })
    }

    fn list(&self, target: &Target<'_>, _: &Read) -> Result<Vec<Document>> {
        self.wait_if_needed();
        let mut rows = Vec::new();
        let dual = target.base.join(DUAL_NAME).exists().then_some(DUAL_NAME);
        for name in ["track.mp4", "track.jpg", "cloud.mp4"]
            .into_iter()
            .chain(dual)
        {
            rows.push(self.info(&Target {
                base: target.base,
                id: name,
                path: name.into(),
            })?);
        }
        if self.partial {
            return Err(Failure::Offline);
        }
        Ok(rows)
    }

    fn open(&self, target: &Target<'_>) -> Result<File> {
        self.event(if admission().purpose == Purpose::Split {
            "split-open"
        } else {
            "open"
        });
        #[cfg(any(target_os = "linux", target_vendor = "apple"))]
        let file = crate::unix::open(target)?;
        #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
        let file = File::open(target.joined_path()).map_err(|_| Failure::Read)?;
        self.wait_if_needed();
        Ok(file)
    }

    fn exclude(&self, path: &Path) -> bool {
        self.event("exclude");
        path != Path::new("refused")
    }
}

fn fixture() -> (Temporary, Files<Provider>) {
    let dir = Temporary::new();
    for name in [
        "track.mp4",
        "second.mp4",
        "track.jpg",
        "cloud.mp4",
        "virtual.mp4",
    ] {
        fs::write(dir.0.join(name), b"abcdef").unwrap();
    }
    let system = Provider {
        documents: dir.0.clone(),
        ..Provider::default()
    };
    (
        dir,
        Files {
            system,
            activity: Arc::default(),
        },
    )
}

#[test]
fn external_bookmarks_refresh_only_at_the_root_and_while_the_scope_is_live() {
    let (_dir, files) = fixture();
    let cancel = Cancel::default();
    let fresh = files.root("file", &cancel).unwrap();
    assert_eq!(fresh.renewed, None);
    assert_eq!(files.system.take(), ["start", "metadata", "end", "stop"]);
    let stale = files.root("stale", &cancel).unwrap();
    assert_eq!(stale.renewed.as_deref(), Some("file"));
    assert_eq!(fresh.document.identity, stale.document.identity);
    assert_eq!(
        files.system.take(),
        ["start", "renew", "metadata", "end", "stop"]
    );
    files.stat("stale", ".", &cancel).unwrap();
    assert_eq!(files.system.take(), ["start", "metadata", "end", "stop"]);
    for token in ["unrenewable", "oversized"] {
        assert!(matches!(
            files.root(token, &cancel),
            Err(Failure::PermissionLost)
        ));
        assert_eq!(files.system.take(), ["start", "renew", "stop"]);
    }
    files.retain(&["file".into()]);
    assert!(files.system.take().is_empty());
}

#[test]
fn sandbox_locations_are_relative_to_the_current_container_and_cannot_escape() {
    let (dir, mut files) = fixture();
    let cancel = Cancel::default();
    let token = "documents:track.mp4";
    let root = files.root(token, &cancel).unwrap();
    assert_eq!(root.document.id, ".");
    assert_eq!(root.document.name, "track.mp4");
    assert_eq!(files.system.take(), ["metadata", "end"]);
    let relocated = dir.0.join("new-container");
    fs::create_dir(&relocated).unwrap();
    fs::rename(dir.0.join("track.mp4"), relocated.join("track.mp4")).unwrap();
    files.system.documents = relocated;
    assert_eq!(
        root.document.identity,
        files.root(token, &cancel).unwrap().document.identity
    );
    assert_eq!(
        files
            .stat("documents:.", "track.mp4", &cancel)
            .unwrap()
            .name,
        "track.mp4"
    );
    files.system.take();
    for bad in [
        "",
        "a//b",
        "a/.",
        "a/../b",
        "..",
        "/a",
        "a/",
        "a\\b",
        "a\0b",
        &"a".repeat(4097),
    ] {
        assert!(matches!(
            files.stat("tree", bad, &cancel),
            Err(Failure::PermissionLost)
        ));
        assert!(matches!(
            files.root(&format!("documents:{bad}"), &cancel),
            Err(Failure::PermissionLost)
        ));
    }
    for token in ["", "https://host", "path:a", "a\nb", &"b".repeat(8193)] {
        assert!(matches!(
            files.root(token, &cancel),
            Err(Failure::PermissionLost)
        ));
    }
    assert!(files.system.take().is_empty());
}

#[test]
fn listing_is_atomic_and_releases_the_directory_before_a_visit_can_pause() {
    let (_dir, mut files) = fixture();
    let cancel = Cancel::default();
    files.system.partial = true;
    assert_eq!(
        files.children("tree", ".", &cancel, &mut |_| panic!()),
        Err(Failure::Offline)
    );
    assert_eq!(files.system.take(), ["start", "metadata", "end", "stop"]);
    files.system.partial = false;
    let mut names = Vec::new();
    files
        .children("tree", ".", &cancel, &mut |row| {
            if names.is_empty() {
                assert_eq!(files.system.take(), ["start", "metadata", "end", "stop"]);
            }
            names.push((row.name, row.issue));
            ControlFlow::Continue(())
        })
        .unwrap();
    assert_eq!(names[1].0, "track.jpg");
    assert_eq!(names[2].1, Some(Failure::NotDownloaded));
    let mut count = 0;
    let result = files.children("tree", ".", &cancel, &mut |_| {
        count += 1;
        files.activity.report(Event::Background(true), |_| {});
        files.activity.report(Event::Background(false), |_| {});
        ControlFlow::Continue(())
    });
    assert_eq!(result, Err(Failure::Cancelled));
    assert_eq!(count, 1);
}

#[test]
fn lost_offline_missing_and_placeholders_are_distinct_and_do_not_open_content() {
    let (_dir, files) = fixture();
    let cancel = Cancel::default();
    for (token, id, expected) in [
        ("denied", ".", Failure::PermissionLost),
        ("unplugged", ".", Failure::Offline),
        ("tree", "gone.mp4", Failure::Missing),
        ("tree", "cloud.mp4", Failure::NotDownloaded),
        ("tree", "virtual.mp4", Failure::Unseekable),
        ("tree", ".", Failure::Unseekable),
    ] {
        assert_eq!(files.open(token, id, &cancel).err(), Some(expected));
        let trace = files.system.take();
        assert!(!trace.contains(&"content"));
        if token == "tree" {
            assert_eq!(trace, ["start", "metadata", "end", "stop"]);
        }
    }
    assert!(matches!(
        files.stat("tree", "rejected", &cancel),
        Err(Failure::Offline)
    ));
    assert_eq!(files.system.take(), ["start", "stop"]);
    assert!(files.exclude_from_backup(Path::new("private")));
    assert!(!files.exclude_from_backup(Path::new("refused")));
}

#[test]
fn nested_binding_recheck_and_late_reader_own_their_files_and_leases() {
    let (_dir, files) = fixture();
    let cancel = Cancel::default();
    let mut first = files.open("tree", "track.mp4", &cancel).unwrap();
    assert_eq!((first.offset, first.length), (0, None));
    assert_eq!(
        files.system.take(),
        ["start", "metadata", "end", "content", "open"]
    );
    // Revalidate the binding, including the current metadata and a fresh
    // descriptor, without queuing another accessor behind a possible writer.
    let stat = files.stat("tree", "track.mp4", &cancel).unwrap();
    assert_eq!(stat.name, "track.mp4");
    assert_eq!(files.system.take(), ["start", "stop"]);
    let second = files.open("file", ".", &cancel).unwrap();
    drop(second);
    assert_eq!(files.system.take(), ["start", "open", "stop"]);
    cancel.store(true, Ordering::Release);
    files.activity.report(Event::Background(true), |_| {});
    assert!(files.system.take().is_empty());
    first.file.seek(SeekFrom::Start(2)).unwrap();
    let mut bytes = Vec::new();
    first.file.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"cdef");
    drop(first);
    assert_eq!(files.system.take(), ["end", "stop"]);
}

#[test]
fn a_binding_recheck_can_outlive_the_first_descriptor_but_not_reuse_a_retired_read() {
    let (_dir, files) = fixture();
    let cancel = Cancel::default();
    let first = files.open("file", ".", &cancel).unwrap();
    files.system.take();
    // A different request or path must acquire its own coordination.
    files.stat("file", ".", &Cancel::default()).unwrap();
    files.stat("second", ".", &cancel).unwrap();
    assert_eq!(
        files.system.take(),
        [
            "start", "metadata", "end", "stop", "start", "metadata", "end", "stop"
        ]
    );
    let mut second = files.open("file", ".", &cancel).unwrap();
    drop(first);
    assert_eq!(files.system.take(), ["start", "open"]);
    let mut byte = [0];
    second.file.read_exact(&mut byte).unwrap();
    assert_eq!(byte, [b'a']);
    files.activity.report(Event::Background(true), |_| {});
    files.activity.report(Event::Background(false), |_| {});
    assert!(matches!(
        files.stat("file", ".", &cancel),
        Err(Failure::Cancelled)
    ));
    assert_eq!(files.system.take(), ["start", "stop"]);
    drop(second);
    assert_eq!(files.system.take(), ["end", "stop", "stop"]);
    files.stat("file", ".", &cancel).unwrap();
    assert_eq!(files.system.take(), ["start", "metadata", "end", "stop"]);
}

#[test]
fn an_open_original_does_not_queue_another_threads_open() {
    let (dir, files) = fixture();
    fs::write(dir.0.join("second.mp4"), b"other").unwrap();
    let files = Arc::new(files);
    let first = files.open("file", ".", &Cancel::default()).unwrap();
    files.system.take();
    let next = files.clone();
    let (send, receive) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut other = next.open("second", ".", &Cancel::default()).unwrap();
        let mut bytes = Vec::new();
        other.file.read_to_end(&mut bytes).unwrap();
        drop(other);
        send.send(bytes).unwrap();
    });
    let result = receive.recv_timeout(Duration::from_secs(3));
    let trace = files.system.take();
    drop(first);
    worker.join().unwrap();
    assert_eq!(result.unwrap(), b"other");
    assert_eq!(
        trace,
        ["start", "metadata", "end", "content", "open", "end", "stop"]
    );
    assert_eq!(files.system.take(), ["end", "stop"]);
}

impl Files<Provider> {
    fn select(
        self: &Arc<Self>,
        choice: &Choice,
        urls: &[&'static str],
        retired: &Cancel,
        handoff: impl FnOnce(Picked) -> Answer,
    ) -> Answer {
        self.pick(
            self.activity.preflight()?,
            choice,
            urls.to_vec(),
            retired,
            handoff,
        )
    }
}

#[test]
fn picker_only_hands_off_one_matching_document_with_a_renewed_token() {
    let (_dir, files) = fixture();
    let files = Arc::new(files);
    let cancel = Cancel::default();
    let choice = Choice {
        kind: Selection::Files,
    };
    assert_eq!(
        files.select(&choice, &["stale"], &cancel, |picked| {
            assert_eq!(picked.token, "file");
            assert_eq!(files.system.take().last(), Some(&"stop"));
            Err("invalid_file")
        }),
        Err("invalid_file")
    );
    for (url, code) in [
        ("unplugged", "offline"),
        ("denied", "permission_lost"),
        ("tree", "invalid_file"),
    ] {
        assert_eq!(
            files.select(&choice, &[url], &cancel, |_| panic!()),
            Err(code)
        );
    }
    let folder = Choice {
        kind: Selection::Tree,
    };
    for (kind, urls) in [
        (&choice, &["file", "second"][..]),
        (&folder, &["tree", "tree"]),
        (&folder, &["file"]),
        (&choice, &[]),
    ] {
        assert_eq!(
            files.select(kind, urls, &cancel, |_| panic!()),
            Err("invalid_file")
        );
    }
}

#[test]
fn a_missing_item_during_coordinated_preflight_rejects_the_selection() {
    let (_dir, files) = fixture();
    let files = Arc::new(files);
    let choice = Choice {
        kind: Selection::Files,
    };
    assert_eq!(
        files.select(&choice, &["gone"], &Cancel::default(), |_| panic!()),
        Err("local_missing")
    );
    assert_eq!(
        files.system.take(),
        ["selected", "start", "metadata", "end", "stop"]
    );
    assert_eq!(files.activity.preflight_count(), 0);
}

#[test]
fn the_budget_starts_at_picker_return_and_ends_before_runtime_trial() {
    let (_dir, files) = fixture();
    let files = Arc::new(files);
    let choice = Choice {
        kind: Selection::Files,
    };
    assert_eq!(PREFLIGHT_TIME, Duration::from_secs(12));
    files.activity.elapse(PREFLIGHT_TIME * 4);
    let picked = files.activity.preflight().unwrap();
    files.activity.elapse(PREFLIGHT_TIME / 2);
    let answer = files.pick(picked, &choice, vec!["file"], &Cancel::default(), |batch| {
        assert_eq!(batch.token, "file");
        files.activity.elapse(PREFLIGHT_TIME * 2);
        Ok(json!(true))
    });
    assert_eq!(answer, Ok(json!(true)));
    files.system.take();
    let picked = files.activity.preflight().unwrap();
    files.activity.elapse(Duration::from_secs(7));
    files.activity.report(Event::Background(true), |_| {});
    files.activity.elapse(Duration::from_secs(120));
    files.activity.report(Event::Background(false), |_| {});
    files.activity.elapse(Duration::from_secs(5));
    assert_eq!(
        files.pick(
            picked,
            &choice,
            vec!["file"],
            &Cancel::default(),
            |_| panic!()
        ),
        Err("read_timeout")
    );
    assert!(files.system.take().is_empty());
}

// Leave the selected item's scope and coordination live after the page gets its
// timeout. A late result must never reach the Host.
fn time_out_second(files: &Arc<Files<Provider>>) -> mpsc::Sender<()> {
    let (entered, ready) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    *files.system.inspecting.lock().unwrap() = Some((entered, wait));
    let mut requests = Requests::default();
    requests.platform(Some("host"));
    requests.announce();
    let (ticket, cancelled) = requests.admit("pick").unwrap();
    thread::scope(|scope| {
        let pending = scope.spawn(|| {
            let choice = Choice {
                kind: Selection::Files,
            };
            files.select(&choice, &["second"], &cancelled, |_| panic!())
        });
        ready.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(files.system.take(), ["selected", "start", "metadata"]);
        files.activity.elapse(PREFLIGHT_TIME);
        let answer = pending.join().unwrap();
        assert_eq!(answer, Err("read_timeout"));
        assert!(cancelled.load(Ordering::Acquire));
        assert_eq!(
            requests.finish(ticket, answer).unwrap().1,
            Err("read_timeout")
        );
        assert!(!requests.picking());
        assert!(requests.admit("repick").is_ok());
    });
    release
}

#[test]
fn timeout_allows_immediate_reselection_and_caps_late_provider_threads_at_two() {
    let (_dir, files) = fixture();
    let files = Arc::new(files);
    let choice = Choice {
        kind: Selection::Files,
    };
    let first = time_out_second(&files);
    assert!(!files.activity.full());
    let answer = files.select(&choice, &["file"], &Cancel::default(), |batch| {
        // The old preflight does not hold the ordinary reader either.
        assert_eq!(batch.token, "file");
        files.root(&batch.token, &Cancel::default()).unwrap();
        Ok(json!("new"))
    });
    assert_eq!(answer, Ok(json!("new")));
    assert_eq!(
        files.system.take(),
        [
            "selected", "start", "metadata", "end", "stop", "start", "metadata", "end", "stop"
        ]
    );
    let second = time_out_second(&files);
    assert!(files.activity.full());
    for _ in 0..20 {
        assert_eq!(
            files.select(&choice, &["file"], &Cancel::default(), |_| panic!()),
            Err("read_timeout")
        );
    }
    assert!(files.system.take().is_empty());
    for (index, release) in [first, second].into_iter().enumerate() {
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while files.activity.preflight_count() != 1 - index {
            assert!(
                Instant::now() < deadline,
                "provider did not release its slot"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(files.system.take(), ["end", "stop"]);
    }
    let answer = files.select(&choice, &["second"], &Cancel::default(), |_| {
        Ok(json!(true))
    });
    assert_eq!(answer, Ok(json!(true)));
}

#[test]
fn page_retirement_blocks_a_pending_grant_and_discards_a_late_answer() {
    let (_dir, files) = fixture();
    let files = Arc::new(files);
    let choice = Choice {
        kind: Selection::Files,
    };
    let mut page = Requests::default();
    page.platform(Some("a"));
    page.announce();
    let (_, old) = page.admit("1").unwrap();
    page.platform(Some("b"));
    page.announce();
    assert!(
        files
            .select(&choice, &["file"], &old, |_| panic!())
            .is_err()
    );
    assert!(files.system.take().is_empty());
    let (ticket, live) = page.admit("1").unwrap();
    let mut registered = 0;
    let answer = files.select(&choice, &["file"], &live, |batch| {
        assert_eq!(batch.token, "file");
        registered += 1;
        page.platform(None);
        Ok(json!({}))
    });
    assert_eq!(registered, 1);
    assert!(page.finish(ticket, answer).is_none());
}

#[test]
fn document_replaced_during_bookmark_creation_cannot_register_the_result() {
    let (_dir, files) = fixture();
    let (ready, release) = files.system.stall();
    let mut page = Requests::default();
    page.platform(Some("a"));
    page.announce();
    let (_, retired) = page.admit("video-1").unwrap();
    let files = Arc::new(files);
    let reader = files.clone();
    let worker = thread::spawn(move || {
        let choice = Choice {
            kind: Selection::Files,
        };
        reader.select(&choice, &["file"], &retired, |_| panic!())
    });
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    page.platform(None);
    release.send(()).unwrap();
    assert!(worker.join().unwrap().is_err());
    assert_eq!(files.system.take(), ["selected"]);
}

#[test]
fn an_interrupted_choice_revalidates_the_url_once_the_host_returns() {
    let (_dir, files) = fixture();
    let (ready, release) = files.system.stall();
    let files = Arc::new(files);
    let reader = files.clone();
    let (sent, done) = mpsc::channel();
    let worker = thread::spawn(move || {
        let choice = Choice {
            kind: Selection::Files,
        };
        let answer = reader.select(&choice, &["file"], &Cancel::default(), |batch| {
            assert_eq!(batch.token, "file");
            Ok(json!(true))
        });
        sent.send(answer).unwrap();
    });
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    files.activity.report(Event::Remote(true), |_| {});
    files.activity.elapse(PREFLIGHT_TIME * 3);
    files.activity.report(Event::Background(true), |_| {});
    files.activity.report(Event::Remote(false), |_| {});
    files.activity.elapse(PREFLIGHT_TIME * 5);
    release.send(()).unwrap();
    assert_eq!(
        done.recv_timeout(Duration::from_millis(60)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    assert_eq!(files.system.take(), ["selected"]);
    files.activity.report(Event::Background(false), |_| {});
    assert_eq!(
        done.recv_timeout(Duration::from_secs(3)).unwrap(),
        Ok(json!(true))
    );
    worker.join().unwrap();
    assert_eq!(
        files.system.take(),
        ["selected", "start", "metadata", "end", "stop"]
    );
}

#[test]
fn a_waiting_choice_can_retire_even_if_the_host_never_returns() {
    let (_dir, files) = fixture();
    let mut page = Requests::default();
    page.platform(Some("a"));
    page.announce();
    let (_, retired) = page.admit("pick").unwrap();
    files.activity.report(Event::Background(true), |_| {});
    let files = Arc::new(files);
    let reader = files.clone();
    let (sent, done) = mpsc::channel();
    let worker = thread::spawn(move || {
        let choice = Choice {
            kind: Selection::Files,
        };
        let answer = reader.select(&choice, &["file"], &retired, |_| panic!());
        sent.send(answer).unwrap();
    });
    assert_eq!(
        done.recv_timeout(Duration::from_millis(60)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    page.platform(None);
    assert!(done.recv_timeout(Duration::from_secs(3)).unwrap().is_err());
    worker.join().unwrap();
    assert!(files.system.take().is_empty());
}

#[test]
fn a_delayed_directory_returns_no_rows_after_a_brief_lock() {
    let (_dir, files) = fixture();
    let (ready, release) = files.system.stall();
    let files = Arc::new(files);
    let reader = files.clone();
    let worker =
        thread::spawn(move || reader.children("tree", ".", &Cancel::default(), &mut |_| panic!()));
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    files.activity.report(Event::Background(true), |_| {});
    files.activity.report(Event::Background(false), |_| {});
    assert_eq!(files.system.take(), ["start", "metadata"]);
    release.send(()).unwrap();
    assert_eq!(worker.join().unwrap(), Err(Failure::Cancelled));
    assert_eq!(files.system.take(), ["end", "stop"]);
    files.root("tree", &Cancel::default()).unwrap();
    assert_eq!(files.system.take(), ["start", "metadata", "end", "stop"]);
}

#[test]
fn foreground_depends_on_both_system_and_remote_even_during_rapid_transitions() {
    let (_dir, files) = fixture();
    let cancel = Cancel::default();
    let read = files.activity.begin(&cancel).unwrap();
    let mut reports = Vec::new();
    files.activity.report(Event::Remote(true), |on| {
        reports.push(on);
        assert!(
            read.check().is_ok(),
            "retire Runtime results before cancelling access"
        );
    });
    assert_eq!(read.check(), Err(Failure::Cancelled));
    drop(read);
    for event in [
        Event::Remote(true),
        Event::Background(true),
        Event::Remote(false),
        Event::Remote(true),
        Event::Background(false),
    ] {
        files.activity.report(event, |on| reports.push(on));
        assert!(matches!(
            files.root("file", &cancel),
            Err(Failure::Cancelled)
        ));
        assert!(matches!(
            files.open("file", ".", &cancel),
            Err(Failure::Cancelled)
        ));
        assert!(files.system.take().is_empty());
    }
    files
        .activity
        .report(Event::Remote(false), |on| reports.push(on));
    files
        .activity
        .report(Event::Background(false), |on| reports.push(on));
    // The second Remote session begins while locked. Even a split
    // dispatched by a cast after the lock needs a departure notification.
    assert_eq!(reports, [false, false, true]);
    files.root("file", &cancel).unwrap();
    assert_eq!(files.system.take(), ["start", "metadata", "end", "stop"]);
}

#[test]
fn only_a_split_admitted_for_the_current_or_next_song_survives_a_lock() {
    let (_dir, files) = fixture();
    let app = &files.activity;
    let cancel = Cancel::default();
    let mut access = admission();
    let browse = app.begin(&cancel).unwrap();
    access.purpose = Purpose::Split;
    let later = app.begin_with(&cancel, access).unwrap();
    access.crosses_departure = true;
    let needed = app.begin_with(&cancel, access).unwrap();

    app.report(Event::Background(true), |_| {});
    assert_eq!(browse.check(), Err(Failure::Cancelled));
    assert_eq!(later.check(), Err(Failure::Cancelled));
    needed.check().unwrap();
    // In a cast the queue can dispatch this split even while locked.
    let during = app.begin_with(&cancel, access).unwrap();
    assert!(matches!(app.begin(&cancel), Err(Failure::Cancelled)));
    app.report(Event::Background(false), |_| {});
    assert_eq!(browse.check(), Err(Failure::Cancelled));
    assert_eq!(later.check(), Err(Failure::Cancelled));
    needed.check().unwrap();
    during.check().unwrap();
    cancel.store(true, Ordering::Release);
    assert_eq!(needed.check(), Err(Failure::Cancelled));
    assert_eq!(during.check(), Err(Failure::Cancelled));
    assert!(matches!(
        app.begin_with(&cancel, access),
        Err(Failure::Cancelled)
    ));
}

#[test]
fn remote_retires_even_a_cast_read_when_the_host_was_already_hidden() {
    for locked in [true, false] {
        let (_dir, files) = fixture();
        let app = &files.activity;
        let cancel = Cancel::default();
        let mut access = admission();
        access.purpose = Purpose::Split;
        access.crosses_departure = true;
        app.report(Event::Background(locked), |_| {});
        let old = app.begin_with(&cancel, access).unwrap();
        old.check().unwrap();
        let mut reports = Vec::new();
        app.report(Event::Remote(true), |on| {
            reports.push(on);
            old.check().unwrap();
        });
        app.report(Event::Remote(true), |on| reports.push(on));
        assert_eq!(reports, [false]);
        assert_eq!(old.check(), Err(Failure::Cancelled));
        assert!(matches!(
            app.begin_with(&cancel, access),
            Err(Failure::Cancelled)
        ));
        app.report(Event::Background(false), |_| {});
        assert!(matches!(
            app.begin_with(&cancel, access),
            Err(Failure::Cancelled)
        ));
        app.report(Event::Remote(false), |_| {});
        assert_eq!(old.check(), Err(Failure::Cancelled));
        app.begin_with(&cancel, access).unwrap().check().unwrap();
    }
}

#[test]
fn switching_to_remote_never_joins_a_slow_reader_or_publishes_its_return() {
    let (_dir, files) = fixture();
    let files = Arc::new(files);
    let (ready, release) = files.system.stall();
    let reader = files.clone();
    let worker = thread::spawn(move || reader.open("file", ".", &Cancel::default()).err());
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(
        files.system.take(),
        ["start", "metadata", "end", "content", "open"]
    );
    let start = Instant::now();
    files.activity.report(Event::Remote(true), |_| {});
    assert!(start.elapsed() < Duration::from_secs(1));
    for _ in 0..12 {
        assert!(matches!(
            files.root("file", &Cancel::default()),
            Err(Failure::Cancelled)
        ));
        assert!(files.system.take().is_empty());
        files.activity.report(Event::Remote(false), |_| {});
        // The old read is still inside its provider. A fresh request must
        // be able to finish and give its own scope back on every return.
        drop(files.open("second", ".", &Cancel::default()).unwrap());
        assert_eq!(
            files.system.take(),
            ["start", "metadata", "end", "content", "open", "end", "stop"]
        );
        files.activity.report(Event::Remote(true), |_| {});
    }
    assert!(files.system.take().is_empty());
    release.send(()).unwrap();
    assert_eq!(worker.join().unwrap(), Some(Failure::Cancelled));
    assert_eq!(files.system.take(), ["end", "stop"]);
    assert!(matches!(
        files.stat("file", ".", &Cancel::default()),
        Err(Failure::Cancelled)
    ));
    files.activity.report(Event::Remote(false), |_| {});
    files.root("file", &Cancel::default()).unwrap();
    assert_eq!(files.system.take(), ["start", "metadata", "end", "stop"]);
    // A repeated trial uses a newly scoped and coordinated descriptor.
    let mut retry = files.open("file", ".", &Cancel::default()).unwrap();
    let mut first = [0];
    retry.file.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"a");
    retry.file.rewind().unwrap();
    drop(retry);
    assert_eq!(
        files.system.take(),
        ["start", "metadata", "end", "content", "open", "end", "stop"]
    );
}

#[test]
fn locking_or_entering_remote_invalidates_every_reader_until_its_own_checkpoint() {
    for remote in [false, true] {
        let (_dir, files) = fixture();
        let files = Arc::new(files);
        let mut readers = Vec::new();
        for token in ["file", "second"] {
            let (ready, release) = files.system.stall();
            let source = files.clone();
            let worker = thread::spawn(move || source.open(token, ".", &Cancel::default()).err());
            ready.recv_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!(
                files.system.take(),
                ["start", "metadata", "end", "content", "open"]
            );
            readers.push((release, worker));
        }
        let event: fn(bool) -> Event = if remote {
            Event::Remote
        } else {
            Event::Background
        };
        files.activity.report(event(true), |_| {});
        assert!(matches!(
            files.open("file", ".", &Cancel::default()),
            Err(Failure::Cancelled)
        ));
        assert!(files.system.take().is_empty());
        // One returns while hidden. The second must still see cancellation
        // after the Host comes back, independently of the first release.
        for (index, (release, worker)) in readers.into_iter().enumerate() {
            if index == 1 {
                files.activity.report(event(false), |_| {});
            }
            release.send(()).unwrap();
            assert_eq!(worker.join().unwrap(), Some(Failure::Cancelled));
            assert_eq!(files.system.take(), ["end", "stop"]);
        }
    }
}

/// Interrupt the Runtime trial, after selection preflight has handed off.
/// Returning from Remote while still locked cannot admit a second open.
#[cfg(debug_assertions)]
fn interrupted_trial(
    videos: &bilikara_runtime::native_host::LocalVideos,
    files: &Files<Provider>,
    data: &Path,
    picked: Picked,
) -> crate::policy::Answer {
    files.system.take();
    let (opened, release) = files.system.stall();
    thread::scope(|scope| {
        let picking = scope.spawn(|| videos.offer(Selection::Files, picked));
        opened.recv_timeout(Duration::from_secs(10)).unwrap();
        let report = |event| files.activity.report(event, |on| videos.foreground(on));
        report(Event::Remote(true));
        report(Event::Background(true));
        let opening = files.system.take();
        report(Event::Remote(false));
        release.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while !files.system.trace.lock().unwrap().contains(&"stop") && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
        let retired = files.system.take();
        let pending = !picking.is_finished() && !data.join("local-videos.json").exists();
        report(Event::Background(false));
        let result = picking.join().unwrap();
        assert!(opening.ends_with(&["content", "open"]));
        assert_eq!(retired, ["end", "stop"]);
        assert!(pending);
        let trace = files.system.trace.lock().unwrap();
        assert!(trace.contains(&"start") && trace.contains(&"open"));
        assert!(!trace.contains(&"selected"), "no new picker interaction");
        result
    })
}

/// The system's picker, and the offer that the page gets for its choice.
#[cfg(debug_assertions)]
fn choose(
    files: &Arc<Files<Provider>>,
    videos: &bilikara_runtime::native_host::LocalVideos,
    kind: Selection,
    token: &'static str,
) -> String {
    let choice = Choice { kind };
    let answer = files.select(&choice, &[token], &Cancel::default(), |picked| {
        videos.offer(choice.kind, picked)
    });
    videos.settle();
    answer.unwrap()["grant"].as_str().unwrap().to_owned()
}

/// Keep an unrelated provider inside open(2) while the real mobile Host
/// dispatches trials. Both selections must finish before we let it return.
#[cfg(debug_assertions)]
fn stalled_provider_allows_registration_reauthorization_and_requests(
    files: &Arc<Files<Provider>>,
    videos: &bilikara_runtime::native_host::LocalVideos,
    data: &Path,
    register: impl Fn(&str) -> String,
    request: impl FnOnce(),
) {
    let (entered, release) = files.system.stall();
    let slow = files.clone();
    let cancel = Cancel::default();
    let stop = cancel.clone();
    let worker = thread::spawn(move || slow.open("file", ".", &cancel).err());
    entered.recv_timeout(Duration::from_secs(3)).unwrap();
    // A private file is not scanned. Nothing but the request reads it.
    let pick = |token| register(&choose(files, videos, Selection::Files, token));
    let id = pick("second");
    assert_eq!(pick("regranted"), id);
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(data.join("local-videos.json")).unwrap()).unwrap();
    let known = |token: &str| {
        let roots = saved["data"]["roots"].as_array().unwrap();
        let of = |row: &&serde_json::Value| row["grant"]["document"]["token"] == token;
        roots.iter().filter(of).count()
    };
    assert_eq!([known("second"), known("regranted")], [0, 1]);
    request();
    assert!(!worker.is_finished());
    stop.store(true, Ordering::Release);
    release.send(()).unwrap();
    assert_eq!(worker.join().unwrap(), Some(Failure::Cancelled));
}

/// The same setup is run without media (ordinary CI) and with the two
/// explicit companion/fixture paths used by the local-video acceptance run.
#[cfg(debug_assertions)]
#[test]
fn mobile_host_checks_capability_and_serves_a_prepared_song_without_an_original() {
    // Admission reads the Runtime's process-wide foreground switch. A real
    // Host must not retire the isolated readers in parallel unit tests.
    const CHILD: &str = "BILIKARA_TEST_IOS_FILES_CHILD";
    if let Ok(case) = std::env::var(CHILD) {
        return mobile_host(case == "changed");
    }
    for case in ["same", "changed"] {
        if case == "changed"
            && (std::env::var_os("BILIKARA_TEST_LOCAL_VIDEO").is_none()
                || std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION").is_none())
        {
            continue;
        }
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "grants::mobile_host_checks_capability_and_serves_a_prepared_song_without_an_original",
                "--test-threads=1",
            ])
            .env(CHILD, case)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && out.contains("1 passed"),
            "{case}: {out}{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[cfg(debug_assertions)]
fn mobile_host(changed: bool) {
    use bilikara_runtime::{
        AppStateRequest, execute_app_state,
        native_host::{self, Asset, LocalVideos, NativeJsonRequest, local_source, mobile},
    };
    use serde_json::Value;
    let (dir, files) = fixture();
    let data = Temporary::new();
    let file = dir.0.join(DUAL_NAME);
    let media = std::env::var_os("BILIKARA_TEST_LOCAL_VIDEO")
        .zip(std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION"));
    let before = if let Some((samples, companion)) = &media {
        native_host::configure_development_media(Path::new(companion)).unwrap();
        fs::copy(Path::new(samples).join(DUAL_NAME), &file).unwrap();
        Some(fs::read(&file).unwrap())
    } else {
        None
    };
    let files = Arc::new(files);
    assert!(local_source::configure(files.clone()));
    let before_lock = admission();
    files.activity.report(Event::Background(true), |on| {
        LocalVideos::default().foreground(on)
    });
    let host = mobile::start_diagnosed(
        &data.0,
        Arc::new(|path| {
            matches!(path, "index.html" | "remote.html").then(|| Asset {
                bytes: b"<!DOCTYPE html><html><body>fixture</body></html>".to_vec(),
                mime: "text/html".into(),
            })
        }),
    )
    .unwrap();
    let videos = host.local_videos();
    let origin = format!("http://127.0.0.1:{}", host.local_port());
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .cookie_store(true)
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    client
        .get(host.bootstrap_url())
        .send()
        .unwrap()
        .error_for_status()
        .unwrap();
    // The shell sends JSON through its own client. The WebView keeps its
    // bootstrap cookie for ordinary GETs such as covers and media ranges.
    let transport = host.json_client();
    let shutdown = || {
        drop(host);
        let _ = execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
    };
    let api = |path: &str, body: Option<Value>| {
        transport
            .execute(NativeJsonRequest {
                method: if body.is_some() { "POST" } else { "GET" }.into(),
                path: path.into(),
                client_id: "ios-files-fixture".into(),
                body,
            })
            .unwrap()
    };
    let state = || api("/api/state", None).body["data"].clone();
    let post = |path: &str, body: Value| {
        let reply = api(path, Some(body));
        assert_eq!(reply.status, 200, "{}: {}", path, reply.body["code"]);
        reply.body["data"].clone()
    };
    let initial = state();
    assert!(initial["capabilities"].is_object());
    assert_eq!(
        initial["capabilities"].get("local_videos").cloned(),
        media.as_ref().map(|_| json!(1))
    );
    // A page can neither offer a file itself nor see what the shell may ask.
    let command = json!({"op":"retire_offers"});
    assert_eq!(api("/api/app/local-video", Some(command)).status, 403);
    assert!(files.system.take().is_empty());
    let folders = || api("/api/local-videos/folders", None).body["data"].clone();
    assert_eq!(folders()["folders"], json!([]));
    assert!(!data.0.join("local-videos.json").exists());
    assert!(matches!(
        files.root(MEDIA_TOKEN, &Cancel::default()),
        Err(Failure::Cancelled)
    ));
    files
        .activity
        .report(Event::Background(false), |on| videos.foreground(on));
    // A scan dispatched before the lock may arrive in Files only now.
    assert!(!before_lock.stands());
    assert!(matches!(
        files.activity.begin_with(&Cancel::default(), before_lock),
        Err(Failure::Cancelled)
    ));
    assert!(files.system.take().is_empty());
    // The real mobile Host can issue an offer without publishing a source.
    let offer = || {
        let choice = Choice {
            kind: Selection::Files,
        };
        let answer = files.select(&choice, &["stale"], &Cancel::default(), |picked| {
            assert_eq!(picked.token, "file");
            videos.offer(choice.kind, picked)
        });
        videos.settle();
        let result = answer.unwrap();
        assert_eq!(result["name"], "track.mp4");
        assert_eq!(result["size"], 6);
        assert_eq!(result.as_object().unwrap().len(), 3);
        assert!(!data.0.join("local-videos.json").exists());
        result["grant"].as_str().unwrap().to_owned()
    };
    let first = offer();
    videos.retire_offers();
    assert_ne!(first, offer());
    videos.retire_offers();
    files.system.take();
    let register = |grant: &str| {
        let song = post("/api/local-videos/register", json!({"grant":grant}));
        song["file_id"].as_str().unwrap().to_owned()
    };
    if let Some(before) = before {
        let choice = Choice {
            kind: Selection::Files,
        };
        let answer = files.select(&choice, &[MEDIA_TOKEN], &Cancel::default(), |picked| {
            interrupted_trial(&videos, &files, &data.0, picked)
        });
        videos.settle();
        let grant = answer.unwrap()["grant"].as_str().unwrap().to_owned();
        let change = |action: &str, mut body: Value| {
            body["expected_revision"] = folders()["revision"].clone();
            post(&format!("/api/local-videos/{action}"), body);
        };
        let tree = choose(&files, &videos, Selection::Tree, "tree");
        change("add", json!({"grant":tree}));
        let deadline = Instant::now() + Duration::from_secs(30);
        let folder = loop {
            let list = folders();
            if !list["updated_at"].is_null() {
                break list["folders"][0]["id"].clone();
            }
            assert!(Instant::now() < deadline, "scan did not finish: {list}");
            thread::sleep(Duration::from_millis(40));
        };
        assert!(files.system.take().contains(&"exclude"));
        let found = api("/api/local-videos/search?device_id=host&limit=96", None).body;
        let items = found["data"]["items"].as_array().unwrap();
        let title = DUAL_NAME.strip_suffix(".mkv").unwrap();
        let item = items.iter().find(|row| row["title"] == title).unwrap();
        assert_eq!(item["supported"], true);
        let private = dir.0.file_name().unwrap().to_str().unwrap();
        assert!(!found.to_string().contains(private));
        let cover_id = item["cover"].as_str().unwrap();
        let cover = client
            .get(format!("{origin}/api/local-videos/covers/{cover_id}"))
            .send()
            .unwrap()
            .error_for_status()
            .unwrap()
            .bytes()
            .unwrap();
        assert!(cover.starts_with(&[0xff, 0xd8]));
        // The song is played from the single file alone.
        change("remove", json!({"folder_id":folder}));
        let song = register(&grant);
        post("/api/session-users/add", json!({"name":"fixture"}));
        let (opening, release) = Provider::block(&files.system.split);
        stalled_provider_allows_registration_reauthorization_and_requests(
            &files,
            &videos,
            &data.0,
            register,
            || {
                post(
                    "/api/playlist/add",
                    json!({
                        "local_video":{"device_id":"host","file_id":song}, "position":"tail",
                        "allow_repeat":false, "requester_name":"fixture"
                    }),
                );
            },
        );
        // The first split is inside content coordination. Let this one
        // admitted open finish after lock. The queue must return its file
        // before the first media read and acquire a fresh one on return.
        opening.recv_timeout(Duration::from_secs(20)).unwrap();
        files
            .activity
            .report(Event::Background(true), |on| videos.foreground(on));
        files.system.take();
        release.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while !files.system.trace.lock().unwrap().contains(&"split-stop") {
            assert!(Instant::now() < until, "split did not give back its scope");
            thread::sleep(Duration::from_millis(10));
        }
        let split_events = || {
            files
                .system
                .take()
                .into_iter()
                .filter(|event| event.starts_with("split-"))
                .collect::<Vec<_>>()
        };
        assert_eq!(split_events(), ["split-open", "split-end", "split-stop"]);
        thread::sleep(Duration::from_millis(250));
        assert!(split_events().is_empty());
        assert_ne!(state()["current_item"]["cache_status"], "ready");
        if changed {
            // The same valid bookmark and file ID, but a different size.
            // Only the fixture writer touches this private copy.
            let mut replacement = before.clone();
            replacement.push(0);
            fs::write(&file, replacement).unwrap();
        }
        files
            .activity
            .report(Event::Background(false), |on| videos.foreground(on));
        let deadline = Instant::now() + Duration::from_secs(45);
        if changed {
            loop {
                let current = &state()["current_item"];
                assert_ne!(current["cache_status"], "ready");
                if current["cache_status"] == "failed" {
                    assert_eq!(current["cache_message"], "source_changed");
                    assert!(
                        current["artifact_set_id"]
                            .as_str()
                            .is_none_or(str::is_empty)
                    );
                    break;
                }
                assert!(Instant::now() < deadline, "changed source was not rejected");
                thread::sleep(Duration::from_millis(50));
            }
            // One reopen for the suspended job, one fresh attempt from
            // the start. Neither may reuse the old descriptor or scope.
            let attempt = [
                "split-start",
                "split-stop",
                "split-start",
                "split-open",
                "split-end",
                "split-stop",
            ];
            assert_eq!(split_events(), attempt.repeat(2));
            shutdown();
            return;
        }
        let prepared = loop {
            let current = &state()["current_item"];
            assert_ne!(
                current["cache_status"], "failed",
                "{}",
                current["cache_message"]
            );
            if current["cache_status"] == "ready" {
                break current.clone();
            }
            assert!(Instant::now() < deadline, "cache did not finish");
            thread::sleep(Duration::from_millis(50));
        };
        let resumed = split_events();
        // The document provider checks metadata first under its own scope.
        assert!(
            resumed.starts_with(&["split-start", "split-stop", "split-start", "split-open"]),
            "{resumed:?}"
        );
        assert!(
            resumed.ends_with(&["split-end", "split-stop"]),
            "{resumed:?}"
        );
        assert!(!prepared.to_string().contains(MEDIA_TOKEN));
        assert!(!prepared.to_string().contains(DUAL_NAME));
        assert_eq!(prepared["requester_name"], "fixture");
        // Return from Remote while the app is still locked. Neither event
        // may start a new original read or invalidate prepared media.
        files
            .activity
            .report(Event::Remote(true), |on| videos.foreground(on));
        files.system.take();
        files
            .activity
            .report(Event::Background(true), |on| videos.foreground(on));
        files
            .activity
            .report(Event::Remote(false), |on| videos.foreground(on));
        let tracks = prepared["audio_variants"].as_array().unwrap();
        assert_eq!(tracks.len(), 2);
        assert_ne!(tracks[0]["audio_url"], tracks[1]["audio_url"]);
        for url in [
            &prepared["video_media_url"],
            &tracks[0]["audio_url"],
            &tracks[1]["audio_url"],
        ] {
            let url = url.as_str().unwrap();
            assert!(url.starts_with("/media/"));
            let range = client
                .get(format!("{origin}{url}"))
                .header("range", "bytes=0-15")
                .send()
                .unwrap();
            assert_eq!(range.status(), 206);
            assert_eq!(range.bytes().unwrap().len(), 16);
        }
        // On these targets the Runtime also exposes the same decoder that
        // the iOS background speaker opens on a pinned, prepared track.
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        for track in tracks {
            use bilikara_runtime::experimental_libav::LocalPcm;
            let url = track["audio_url"].as_str().unwrap();
            let cached = File::open(data.0.join(url.strip_prefix('/').unwrap())).unwrap();
            let companion = Path::new(&media.as_ref().unwrap().1);
            let mut pcm = LocalPcm::open(companion, cached).unwrap();
            assert!(pcm.end_frames() > 48_000);
            for cursor in [24_000, 9_600] {
                let mut block = [0.0; 960];
                let mut audible = false;
                for i in 0..18 {
                    assert!(pcm.read(cursor + i * 480, 0.0, &mut block));
                    audible |= block.iter().any(|s| s.abs() > 0.001);
                }
                assert!(audible);
            }
        }
        assert!(files.system.take().is_empty());
        let after = state();
        assert_eq!(after["current_item"]["cache_status"], "ready");
        assert_eq!(after["current_item"]["id"], prepared["id"]);
        assert_eq!(
            after["current_item"]["artifact_set_id"],
            prepared["artifact_set_id"]
        );
        assert_eq!(fs::read(&file).unwrap(), before);
    } else {
        // Registration and its one-byte trial need no media component.
        stalled_provider_allows_registration_reauthorization_and_requests(
            &files,
            &videos,
            &data.0,
            register,
            || {},
        );
    }
    shutdown();
}
