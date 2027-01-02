// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A synthetic document provider in place of the system of a phone.
use super::*;
use crate::native_host::{
    self, ApiError, Identity, LocalVideos, NativeHost, Picked, Selection,
    local_video::{
        api,
        source::{self, Cancel, Document, Failure, LocalSource, Opened, Root as Granted},
    },
    with_app,
};
use std::{
    collections::HashMap,
    io::{Read, Seek, SeekFrom},
    ops::ControlFlow,
    sync::{Mutex, OnceLock, mpsc},
};

#[derive(Clone)]
struct Item {
    document: Document,
    parent: String,
    path: PathBuf,
    offset: u64,
    length: Option<u64>,
}

/// Decides about each opening instead of the storage.
type Opening = Arc<dyn Fn(&str, &Cancel) -> Result<(), Failure> + Send + Sync>;

#[derive(Default)]
struct Storage {
    persist_count: usize,
    refuse_persist: bool,
    items: Vec<Item>,
    failure: Option<Failure>,
    /// The provider still loads this folder.
    loading: Option<String>,
    /// Lists nothing until the call is cancelled.
    stuck: bool,
    /// Opens nothing until this is set, and hears no cancellation.
    gate: Option<Arc<AtomicBool>>,
    entered: usize,
    cancelled: usize,
    renewed: Option<String>,
    opened: usize,
    opening: Option<Opening>,
    listed: usize,
    admitted: Vec<source::Admission>,
    leases: Arc<AtomicUsize>,
    released: Option<mpsc::Sender<()>>,
}

/// One provider for the whole test process. Each test has its own token.
type Named<T> = Vec<(String, T)>;

#[derive(Default)]
struct Provider {
    storages: Mutex<HashMap<String, Storage>>,
    retained: Mutex<Vec<Vec<String>>>,
    retention_changed: std::sync::Condvar,
    /// What may not be written, and all that was asked. Other tests run beside.
    refused: Mutex<Option<PathBuf>>,
    private: Mutex<Vec<PathBuf>>,
}

fn provider() -> &'static Arc<Provider> {
    static PROVIDER: OnceLock<Arc<Provider>> = OnceLock::new();
    PROVIDER.get_or_init(|| {
        let provider = Arc::<Provider>::default();
        assert!(source::configure(provider.clone()));
        provider
    })
}

struct Lease(Arc<AtomicUsize>, Option<mpsc::Sender<()>>);
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::AcqRel);
        if let Some(released) = &self.1 {
            let _ = released.send(());
        }
    }
}

impl Provider {
    fn with<T>(&self, token: &str, run: impl FnOnce(&mut Storage) -> T) -> T {
        run(self
            .storages
            .lock()
            .unwrap()
            .entry(token.into())
            .or_default())
    }

    fn find(&self, token: &str, id: &str) -> Result<Item, Failure> {
        self.with(token, |storage| {
            if let Some(failure) = storage.failure {
                return Err(failure);
            }
            storage
                .items
                .iter()
                .find(|item| item.document.id == id)
                .cloned()
                .ok_or(Failure::Missing)
        })
    }
}

impl LocalSource for Provider {
    fn persist(&self, token: &str) -> Result<(), Failure> {
        // A platform callback can re-enter the Host.
        with_app(|_| Ok(())).unwrap();
        self.with(token, |storage| {
            storage.persist_count += 1;
            if storage.refuse_persist {
                Err(Failure::PermissionLost)
            } else {
                Ok(())
            }
        })
    }
    fn root(&self, token: &str, _: &Cancel) -> Result<Granted, Failure> {
        let id = token.split_once('|').ok_or(Failure::Read)?.1;
        Ok(Granted {
            document: self.find(token, id)?.document,
            renewed: self.with(token, |storage| storage.renewed.clone()),
        })
    }

    fn children(
        &self,
        token: &str,
        directory: &str,
        cancel: &Cancel,
        visit: &mut dyn FnMut(Document) -> ControlFlow<()>,
    ) -> Result<(), Failure> {
        self.find(token, directory)?;
        self.with(token, |storage| storage.listed += 1);
        if self.with(token, |storage| {
            storage.entered += usize::from(storage.stuck);
            storage.stuck
        }) {
            let until = Instant::now() + Duration::from_secs(10);
            while !cancel.load(Ordering::Acquire) {
                assert!(Instant::now() < until, "nobody ended the call");
                std::thread::sleep(Duration::from_millis(5));
            }
            self.with(token, |storage| storage.cancelled += 1);
            return Err(Failure::Cancelled);
        }
        let (found, loading) = self.with(token, |storage| {
            (
                storage
                    .items
                    .iter()
                    .filter(|item| item.parent == directory)
                    .map(|item| item.document.clone())
                    .collect::<Vec<_>>(),
                storage.loading.as_deref() == Some(directory),
            )
        });
        for document in found {
            if visit(document).is_break() {
                return Ok(());
            }
        }
        if loading { Err(Failure::Read) } else { Ok(()) }
    }

    fn stat(&self, token: &str, document: &str, _: &Cancel) -> Result<Document, Failure> {
        Ok(self.find(token, document)?.document)
    }

    fn open(&self, token: &str, document: &str, cancel: &Cancel) -> Result<Opened, Failure> {
        let admitted = source::admission();
        self.with(token, |storage| storage.admitted.push(admitted));
        let item = self.find(token, document)?;
        if let Some(opening) = self.with(token, |storage| storage.opening.clone()) {
            opening(document, cancel)?;
        }
        let gate = self.with(token, |storage| {
            storage.entered += usize::from(storage.gate.is_some());
            storage.gate.clone()
        });
        if let Some(gate) = gate {
            let until = Instant::now() + Duration::from_secs(10);
            while !gate.load(Ordering::Acquire) {
                assert!(Instant::now() < until, "the gate stayed shut");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let lease = self.with(token, |storage| {
            storage.opened += 1;
            Lease(storage.leases.clone(), storage.released.clone())
        });
        Ok(Opened {
            file: File::open(&item.path).map_err(|_| Failure::Read)?,
            offset: item.offset,
            length: item.length,
            lease: Some(Box::new(lease)),
        })
    }

    fn retain(&self, tokens: &[String]) {
        self.retained.lock().unwrap().push(tokens.to_vec());
        self.retention_changed.notify_all();
    }

    fn exclude_from_backup(&self, path: &Path) -> bool {
        // Nothing is in it yet.
        match fs::read_dir(path) {
            Ok(mut inside) => assert!(inside.next().is_none()),
            Err(_) => assert_eq!(fs::metadata(path).unwrap().len(), 0),
        }
        self.private.lock().unwrap().push(path.into());
        let refused = self.refused.lock().unwrap();
        !refused.as_ref().is_some_and(|part| path.starts_with(part))
    }
}

fn document(id: &str, name: &str, directory: bool) -> Document {
    Document {
        id: id.into(),
        identity: format!("fixture\0{id}"),
        name: name.into(),
        directory,
        size: None,
        modified_ms: Some(1_700_000_000_123),
        issue: None,
    }
}

struct Tree {
    base: Fixture,
    token: String,
}

impl Tree {
    fn new() -> Self {
        provider();
        let base = Fixture::new();
        let token = format!("PRIVATE-TOKEN-{}|root", id().unwrap());
        let tree = Self { base, token };
        tree.put(document("root", "PRIVATE-FOLDER", true), "", b"");
        tree
    }

    fn put(&self, mut document: Document, parent: &str, bytes: &[u8]) {
        let path = self.base.source.join(document.id.replace(['/', ':'], "-"));
        if !document.directory {
            fs::write(&path, bytes).unwrap();
            document.size.get_or_insert(bytes.len() as u64);
        }
        provider().with(&self.token, |storage| {
            storage.items.retain(|item| item.document.id != document.id);
            storage.items.push(Item {
                document,
                parent: parent.into(),
                path,
                offset: 0,
                length: None,
            });
        });
    }

    fn change(&self, id: &str, run: impl FnOnce(&mut Item)) {
        provider().with(&self.token, |storage| {
            run(storage
                .items
                .iter_mut()
                .find(|item| item.document.id == id)
                .unwrap())
        });
    }

    fn fail(&self, failure: Option<Failure>) {
        provider().with(&self.token, |storage| storage.failure = failure);
    }

    fn picked(&self) -> Picked {
        Picked {
            token: self.token.clone(),
            document: document("root", "PRIVATE-FOLDER", true),
        }
    }

    fn grant(&self) -> Grant {
        let picked = self.picked();
        Grant::trial_document(Kind::Tree, picked.token, picked.document).unwrap()
    }

    fn walk(&self) -> (Named<Locator>, Named<Reason>) {
        let (mut found, mut failed) = (vec![], vec![]);
        let text = |path: &NativePath| path.0.to_string_lossy().replace('\\', "/");
        self.grant()
            .walk(
                || Ok(()),
                |item| {
                    match item {
                        Ok(c) => found.push((text(&c.locator.relative), c.locator)),
                        Err((path, reason)) => failed.push((text(&path), reason)),
                    }
                    Ok(())
                },
            )
            .unwrap();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        (found, failed)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        provider().storages.lock().unwrap().remove(&self.token);
    }
}

#[test]
fn a_walk_goes_by_ids_and_keeps_equal_names_apart_in_any_order() {
    let tree = Tree::new();
    tree.put(document("d1", "合集/下", true), "root", b"");
    tree.put(document("a", "晴天.mp4", false), "root", b"a");
    tree.put(document("b", "晴天.mp4", false), "d1", b"b");
    tree.put(document("c", "晴天.mp4", false), "d1", b"c");
    tree.put(document("e", "a/../x.mkv", false), "d1", b"e");
    tree.put(document("n", "notes.txt", false), "d1", b"n");
    tree.put(document("h", ".hidden.mp4", false), "d1", b"h");
    // A folder that is found again below itself.
    provider().with(&tree.token, |storage| {
        let mut again = storage.items[1].clone();
        again.parent = "d1".into();
        storage.items.push(again);
    });
    let (found, failed) = tree.walk();
    assert_eq!(failed, [("合集_下/合集_下".into(), Reason::Overlap)]);
    let names: Vec<_> = found.iter().map(|(name, _)| name.clone()).collect();
    assert_eq!(names.len(), 4);
    assert!(names.contains(&"晴天.mp4".into()));
    // The name of a document cannot climb out of its folder.
    assert!(names.iter().any(|n| n == "合集_下/a_.._x.mkv"));
    let twins: Vec<_> = found.iter().filter(|(n, _)| n.contains('~')).collect();
    assert_eq!(twins.len(), 2);
    let grant = tree.grant();
    for (name, locator) in &found {
        assert!(grant.accepts(locator), "{name}");
        let mut bytes = String::new();
        grant
            .open(locator)
            .unwrap()
            .read_to_string(&mut bytes)
            .unwrap();
        assert_eq!(Some(bytes.as_str()), locator.document.as_deref());
    }
    for (_, twin) in twins {
        assert_eq!(grant.folder(twin), "合集_下");
        assert_eq!(grant.filename(twin), "晴天.mp4");
        assert_eq!(twin.parents.len(), 1);
    }
    provider().with(&tree.token, |storage| storage.items.reverse());
    let again: Vec<_> = tree.walk().0.into_iter().map(|(name, _)| name).collect();
    assert_eq!(again, names);
}

#[test]
fn a_desktop_record_has_no_new_field_and_a_document_record_round_trips() {
    let tree = Tree::new();
    tree.put(document("a", "a.mp4", false), "root", b"a");
    let desktop = Grant::trial(Kind::Tree, NativePath(tree.base.source.clone())).unwrap();
    assert!(!json!(desktop).to_string().contains("document"));
    let mut forged = json!(desktop);
    forged["document"] = json!({"token":"","id":"root"});
    assert!(!serde_json::from_value::<Grant>(forged).unwrap().valid());
    let grant = tree.grant();
    let copy: Grant = serde_json::from_value(json!(grant)).unwrap();
    assert!(copy == grant && copy.valid());
    let locator = tree.walk().0.remove(0).1;
    assert!(serde_json::from_value::<Locator>(json!(locator)).unwrap() == locator);
    // The two kinds of locator never cross over.
    assert!(!desktop.accepts(&locator));
    let mut path = locator;
    path.document = None;
    assert!(!grant.accepts(&path));
}

#[test]
fn a_handle_is_read_from_its_offset_checked_and_released_once() {
    let tree = Tree::new();
    tree.put(document("a", "a.mp4", false), "root", b"HEADsong");
    tree.change("a", |item| {
        item.document.size = Some(4);
        item.offset = 4;
        item.length = Some(4);
    });
    let grant = tree.grant();
    let locator = tree.walk().0.remove(0).1;
    let leases = provider().with(&tree.token, |storage| storage.leases.clone());
    let mut file = grant.open(&locator).unwrap();
    assert_eq!((file.offset(), file.length()), (4, 4));
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "song");
    assert_eq!(leases.load(Ordering::Acquire), 0);
    file.version().unwrap();
    // The bytes change below an open handle.
    let path = tree.base.source.join("a");
    fs::write(&path, b"HEADsong and more").unwrap();
    assert!(matches!(file.version(), Err(Reason::SourceChanged)));
    drop(file);
    assert_eq!(leases.load(Ordering::Acquire), 1);
    // Fewer bytes than announced: the copy is not complete.
    fs::write(&path, b"HEADso").unwrap();
    assert!(matches!(grant.open(&locator), Err(Reason::Writing)));
    tree.change("a", |item| item.offset = 100);
    assert!(matches!(grant.open(&locator), Err(Reason::Unseekable)));
    assert_eq!(leases.load(Ordering::Acquire), 3);
}

#[cfg(unix)]
#[test]
fn a_pipe_and_a_writable_descriptor_are_refused() {
    use std::os::fd::FromRawFd;
    let version = |_| unreachable!("a refused handle has no version");
    let mut ends = [0; 2];
    // SAFETY: two fresh descriptors, each owned by one File from here on.
    let [read, _write] = unsafe {
        assert_eq!(libc::pipe(ends.as_mut_ptr()), 0);
        ends.map(|fd| File::from_raw_fd(fd))
    };
    let base = Fixture::new();
    let path = base.source.join("a.mp4");
    fs::write(&path, b"song").unwrap();
    let writable = File::options().read(true).write(true).open(&path).unwrap();
    for file in [read, writable] {
        let opened = Opened {
            file,
            offset: 0,
            length: Some(4),
            lease: None,
        };
        assert!(matches!(
            source::Source::document(opened, version),
            Err(Reason::Unseekable)
        ));
    }
    assert_eq!(fs::read(path).unwrap(), b"song");
}

#[cfg(unix)]
#[test]
fn a_refused_handle_closes_before_its_lease_ends() {
    struct Closed(std::io::PipeWriter, Arc<AtomicUsize>);
    impl Drop for Closed {
        fn drop(&mut self) {
            // Only a pipe without a reader answers so.
            let error = self.0.write(b"x").unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
            self.1.fetch_add(1, Ordering::AcqRel);
        }
    }
    let (reader, writer) = std::io::pipe().unwrap();
    let ended = Arc::<AtomicUsize>::default();
    let opened = Opened {
        file: File::from(std::os::fd::OwnedFd::from(reader)),
        offset: 0,
        length: Some(4),
        lease: Some(Box::new(Closed(writer, ended.clone()))),
    };
    assert!(source::Source::document(opened, |_| unreachable!()).is_err());
    assert_eq!(ended.load(Ordering::Acquire), 1);
}

/// Sees the same window of a document for its facts and its picture.
#[derive(Default)]
struct Windows(Mutex<Vec<(&'static str, String)>>);

impl Windows {
    fn see(&self, step: &'static str, mut file: &File, offset: u64, length: u64) {
        file.seek(SeekFrom::Start(offset)).unwrap();
        let mut text = String::new();
        file.take(length).read_to_string(&mut text).unwrap();
        self.0.lock().unwrap().push((step, text));
    }
}

impl Probe for Windows {
    fn probe(&self, file: &File, offset: u64, length: u64, _: &AtomicBool) -> ProbeResult {
        self.see("facts", file, offset, length);
        ProbeResult::Available {
            audio_tracks: Some(2),
            duration_ms: Some(1000),
            video: Some(0),
            picture: None,
        }
    }

    fn thumbnail(
        &self,
        file: &File,
        offset: u64,
        length: u64,
        _: u32,
        _: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, Reason> {
        self.see("picture", file, offset, length);
        Ok(Some(covers::jpg(16, 9, [0, 0, 255])))
    }
}

#[test]
fn a_cover_comes_from_the_window_of_a_video_or_from_the_picture_with_its_own_id() {
    let tree = Tree::new();
    for id in ["plain", "beside"] {
        tree.put(
            document(id, &format!("{id}.mp4"), false),
            "root",
            b"HEADsongTAIL",
        );
        tree.change(id, |item| {
            item.document.size = Some(4);
            item.offset = 4;
            item.length = Some(4);
        });
    }
    let red = covers::jpg(40, 20, [255, 0, 0]);
    tree.put(document("image:7", "beside.JPG", false), "root", &red);
    tree.put(document("image:8", "nobody.jpg", false), "root", &red);
    let mut library = tree.base.granted([tree.grant()]);
    let windows = Windows::default();
    tree.base.scan(&mut library, &windows).unwrap();
    let mut seen = std::mem::take(&mut *windows.0.lock().unwrap());
    seen.sort();
    let song = |step| (step, "song".to_owned());
    // The picture of a person wins, so that video is not decoded for one.
    assert_eq!(seen, [song("facts"), song("facts"), song("picture")]);
    let size = |library: &mut Library, name: &str| {
        let row = first(library, name);
        let snapshot = library.snapshot();
        let key = snapshot
            .cover(row["cover_id"].as_str().unwrap(), query::Audience::Host)
            .unwrap();
        let jpeg = super::super::cover::read(&tree.base.dir, key).unwrap();
        image::load_from_memory(&jpeg)
            .unwrap()
            .into_rgb8()
            .dimensions()
    };
    assert_eq!(size(&mut library, "plain"), (16, 9));
    assert_eq!(size(&mut library, "beside"), (40, 20));
    // Nothing is read again while neither the video nor the picture changed.
    tree.base.scan(&mut library, &windows).unwrap();
    assert!(windows.0.lock().unwrap().is_empty());
    tree.put(
        document("image:7", "beside.JPG", false),
        "root",
        &covers::jpg(30, 30, [0, 255, 0]),
    );
    tree.base.scan(&mut library, &windows).unwrap();
    assert!(windows.0.lock().unwrap().is_empty());
    assert_eq!(size(&mut library, "beside"), (30, 30));
}

#[test]
fn records_and_covers_are_kept_out_of_a_backup_before_they_hold_anything() {
    let _phones = phones();
    let tree = Tree::new();
    tree.put(document("a", "a.mp4", false), "root", b"a");
    tree.put(
        document("image:1", "a.jpg", false),
        "root",
        &covers::jpg(20, 20, [255, 0, 0]),
    );
    let directory = tree.base.dir.join(super::super::cover::DIRECTORY);
    provider().private.lock().unwrap().clear();
    *provider().refused.lock().unwrap() = Some(directory.clone());
    let mut library = tree.base.granted([tree.grant()]);
    tree.base.scan(&mut library, &Counter::default()).unwrap();
    // A cover that may not be written costs the video nothing.
    assert!(first(&mut library, "a")["cover_id"].is_null());
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 0);
    let asked = std::mem::take(&mut *provider().private.lock().unwrap());
    assert!(asked.contains(&directory));
    assert!(
        asked
            .iter()
            .any(|path| path.parent() == Some(&tree.base.dir))
    );
    *provider().refused.lock().unwrap() = None;
    tree.base.scan(&mut library, &Counter::default()).unwrap();
    assert!(first(&mut library, "a")["cover_id"].is_string());

    let before = fs::read(tree.base.dir.join(storage::TABLE)).unwrap();
    *provider().refused.lock().unwrap() = Some(tree.base.dir.clone());
    library.touch();
    let write = library.checkpoint().unwrap();
    let result = write.save(&tree.base.dir).map(drop);
    *provider().refused.lock().unwrap() = None;
    assert_eq!(result, Err(Reason::WriteFailed));
    assert_eq!(
        fs::read(tree.base.dir.join(storage::TABLE)).unwrap(),
        before
    );
}

/// A real mobile Host in the process of the tests.
struct Phone {
    host: Option<NativeHost>,
    videos: LocalVideos,
    dir: PathBuf,
}

impl Phone {
    fn start(dir: &Path) -> Self {
        fs::write(
            dir.join("native-library-defaults.json"),
            br#"{"schema_version":1}"#,
        )
        .unwrap();
        fs::write(
            dir.join("gatcha_uids.json"),
            br#"{"schema_version":2,"uids":[],"profiles":{}}"#,
        )
        .unwrap();
        let seed = serde_json::from_value(json!({
            "session_started_at":1.0,"session_played_file":"native.json","updated_at":1.0
        }))
        .unwrap();
        assert!(crate::initialize_native_host(dir, seed).error().is_none());
        let host = native_host::start(dir, Arc::new(|_| None), false, None).unwrap();
        Self {
            videos: host.local_videos(),
            host: Some(host),
            dir: dir.into(),
        }
    }

    fn list(&self) -> Value {
        with_app(|app| Ok(app.local_library()?.list())).unwrap()
    }

    /// As the page does it: the offer of the shell, then the exchange.
    fn add(&self, tree: &Tree) -> Result<Value, &'static str> {
        let grant = self.videos.offer(Selection::Tree, tree.picked())?["grant"].clone();
        Ok(self.post("add", json!({"grant":grant})).unwrap())
    }

    fn refresh(&self) -> Result<Value, ApiError> {
        self.post("update", json!({}))
    }

    fn post(&self, action: &str, mut body: Value) -> Result<Value, ApiError> {
        let context = &self.host.as_ref().unwrap().context;
        let identity = with_app(|app| {
            if action != "register" {
                body["expected_revision"] = json!(app.local_library()?.folder_revision);
            }
            Ok(Identity {
                token: app.native().host_token.clone(),
                loopback: true,
                client: "host".into(),
            })
        })?;
        let edit = api::edit(action, &serde_json::to_vec(&body).unwrap())?;
        api::apply(context, &identity, edit)
    }

    fn wait(&self, state: &str) -> Value {
        let until = Instant::now() + Duration::from_secs(15);
        loop {
            let root = self.list()["roots"][0].clone();
            if root["state"] == state {
                return root;
            }
            assert!(Instant::now() < until, "{state}: {}", root["state"]);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn ids(&self) -> Vec<String> {
        with_app(|app| {
            let library = app.local_library()?;
            let mut ids: Vec<_> = library
                .sources()
                .flat_map(|(_, index, _)| {
                    index
                        .values()
                        .map(|e| e.file_id.clone())
                        .collect::<Vec<_>>()
                })
                .collect();
            ids.sort();
            Ok(ids)
        })
        .unwrap()
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        source::set_foreground(true);
        drop(self.host.take());
        crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
    }
}

/// The switch goes off before the lock opens: the other way round it would switch off the phone of
/// the test that takes the lock next.
fn phones() -> (impl Drop, std::sync::MutexGuard<'static, ()>) {
    struct Off;
    impl Drop for Off {
        fn drop(&mut self) {
            source::TEST_HOST.store(false, Ordering::Release);
        }
    }
    let lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
    source::TEST_HOST.store(true, Ordering::Release);
    (Off, lock)
}

#[test]
fn a_phone_keeps_its_songs_through_restart_lost_grant_unplugging_and_regrant() {
    let _phones = phones();
    let tree = Tree::new();
    tree.put(document("d1", "合集", true), "root", b"");
    tree.put(document("a", "晴天 - 周杰伦.mp4", false), "root", b"a");
    tree.put(document("b", "b.mp4", false), "d1", b"b");
    let phone = Phone::start(&tree.base.dir);
    let last = || provider().retained.lock().unwrap().last().cloned();
    assert_eq!(phone.list()["roots"], json!([]));
    assert_eq!(last(), Some(vec![]));

    phone.add(&tree).unwrap();
    assert_eq!(phone.list()["roots"].as_array().unwrap().len(), 1);
    assert_eq!(last(), Some(vec![tree.token.clone()]));
    let root = phone.wait("idle");
    assert_eq!(
        (&root["scanned"], &root["name"]),
        (&json!(2), &json!("PRIVATE-FOLDER"))
    );
    let ids = phone.ids();
    let shown = phone.list().to_string();
    assert!(!shown.contains("PRIVATE-TOKEN"));

    // A listing that the provider did not finish proves no deletion.
    provider().with(&tree.token, |storage| {
        storage.loading = Some("d1".into());
        storage.items.retain(|item| item.document.id != "b");
    });
    phone.refresh().unwrap();
    phone.wait("idle");
    assert_eq!(phone.ids(), ids);
    provider().with(&tree.token, |storage| storage.loading = None);
    tree.put(document("b", "b.mp4", false), "d1", b"b");

    for (failure, state) in [
        (Failure::PermissionLost, "permission_lost"),
        (Failure::Offline, "offline"),
    ] {
        // The person leaves the app, takes the grant or the disk, returns.
        phone.videos.foreground(false);
        tree.fail(Some(failure));
        phone.videos.foreground(true);
        phone.wait(state);
        assert_eq!(phone.ids(), ids);
        phone.videos.foreground(false);
        tree.fail(None);
        phone.videos.foreground(true);
        phone.wait("idle");
        assert_eq!(phone.ids(), ids);
    }

    drop(phone);
    tree.fail(Some(Failure::PermissionLost));
    let phone = Phone::start(&tree.base.dir);
    let root = phone.wait("permission_lost");
    let revision = with_app(|app| Ok(app.local_library()?.revision)).unwrap();
    tree.fail(None);
    phone.videos.foreground(false);
    phone.add(&tree).unwrap();
    with_app(|app| {
        let lib = app.local_library()?;
        assert!(lib.revision > revision);
        assert_eq!(lib.folders(0)?["folders"][0]["state"], "ready");
        Ok(())
    })
    .unwrap();
    phone.videos.foreground(true);
    let again = phone.wait("idle");
    assert_eq!(again["root_id"], root["root_id"]);
    assert_eq!(phone.list()["roots"].as_array().unwrap().len(), 1);
    assert_eq!(phone.ids(), ids);
    let remove = json!({"folder_id":root["root_id"]});
    phone.post("remove", remove).unwrap();
    assert_eq!(last(), Some(vec![]));
}

#[test]
fn nothing_is_read_in_the_background_and_the_scan_goes_on_after_the_return() {
    let _phones = phones();
    let tree = Tree::new();
    tree.put(document("a", "a.mp4", false), "root", b"a");
    let phone = Phone::start(&tree.base.dir);
    phone.videos.foreground(false);
    // The system reports the choice before the app is on screen again.
    phone.add(&tree).unwrap();
    assert_eq!(phone.wait("paused")["scanned"], 0);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(provider().with(&tree.token, |storage| storage.opened), 0);
    assert_eq!(phone.list()["roots"][0]["state"], "paused");
    assert!(with_app(|app| Ok(!source::foreground() && app.local_video.is_some())).unwrap());
    phone.videos.foreground(true);
    assert_eq!(phone.wait("idle")["scanned"], 1);
    assert!(provider().with(&tree.token, |storage| storage.opened) > 0);
}

#[test]
fn a_scan_admitted_before_the_lock_is_not_used_after_the_unlock() {
    let _phones = phones();
    let tree = Tree::new();
    tree.put(document("a", "a.mp4", false), "root", b"a");
    let phone = Phone::start(&tree.base.dir);
    phone.videos.foreground(false);
    phone.add(&tree).unwrap();
    let gate = Arc::<AtomicBool>::default();
    provider().with(&tree.token, |storage| storage.gate = Some(gate.clone()));
    let admitted = |count: usize| {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let all = provider().with(&tree.token, |storage| storage.admitted.clone());
            if all.len() >= count {
                return all;
            }
            assert!(Instant::now() < until, "access {count}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    phone.videos.foreground(true);
    let first = admitted(1)[0];
    assert_eq!(first.purpose, source::Purpose::Browse);
    assert!(first.stands());
    phone.videos.foreground(false);
    assert!(!first.stands());
    // Told twice, it is another departure: a Host that becomes a Remote while
    // the phone is locked ends what began since.
    let away = source::admission();
    phone.videos.foreground(false);
    assert!(!away.stands());
    // On screen again anybody may read. The old access still may not.
    phone.videos.foreground(true);
    assert!(!first.stands());
    let second = admitted(2)[1];
    assert!(second.stands());
    // The late answer of the first one is not taken: the scan ran again.
    gate.store(true, Ordering::Release);
    assert_eq!(phone.wait("idle")["scanned"], 1);
    assert!(!first.stands() && second.stands());
}

#[test]
fn an_original_that_opens_too_late_is_given_back_unread() {
    use crate::native_host::local_video::pace::{Original, Pace, Step};
    let _phones = phones();
    let tree = Tree::new();
    tree.put(document("a", "a.mp4", false), "root", b"a");
    // Build the same grant and index synchronously. A background scan must
    // never open the test gate or release a lease on behalf of the split.
    let mut library = tree.base.granted([tree.grant()]);
    tree.base.scan(&mut library, &PendingProbe).unwrap();
    let input = library.test_input(0);
    let released = provider().with(&tree.token, |storage| storage.leases.clone());
    const GUARD: Duration = Duration::from_secs(15);
    for end in ["leave", "song", "grant"] {
        let before = released.load(Ordering::Acquire);
        let (entered, opening) = mpsc::channel();
        let (closed, returned) = mpsc::channel();
        provider().with(&tree.token, |storage| {
            storage.released = Some(closed);
            storage.opening = Some(Arc::new(move |_, _| {
                assert_eq!(source::admission().purpose, source::Purpose::Split);
                let (release, gate) = mpsc::channel::<()>();
                entered.send(release).unwrap();
                gate.recv_timeout(GUARD)
                    .expect("split open was never released");
                Ok(())
            }));
        });
        let (pace, cancel) = (Pace::default(), AtomicBool::new(false));
        pace.set(Step::Always, true);
        let reads = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let count = || ();
                let original = Original::new(&input, &pace, &cancel, &count);
                original.turn(|_| {
                    reads.fetch_add(1, Ordering::AcqRel);
                    Ok(())
                })
            });
            let release = opening
                .recv_timeout(GUARD)
                .expect("split never opened the original");
            // Only the first open is delayed. The resumed read must obtain a
            // fresh lease after the first one has actually been returned.
            provider().with(&tree.token, |storage| storage.opening = None);
            match end {
                "leave" => pace.set(Step::Leave, true),
                "song" => cancel.store(true, Ordering::Release),
                _ => input.revoked.store(true, Ordering::Release),
            }
            release.send(()).unwrap();
            if returned.recv_timeout(GUARD).is_err() {
                cancel.store(true, Ordering::Release);
                panic!("{end}: late original was not returned");
            }
            let premature = reads.load(Ordering::Acquire);
            // Back on screen it opens the original again and reads that one.
            pace.set(Step::Always, true);
            assert_eq!(premature, 0, "{end}");
            let turn = reader.join().unwrap();
            assert_eq!(turn.is_ok(), end == "leave");
        });
        let expected = usize::from(end == "leave");
        assert_eq!(reads.load(Ordering::Acquire), expected);
        assert_eq!(released.load(Ordering::Acquire), before + 1 + expected);
    }
}

#[test]
fn leaving_ends_a_listing_inside_the_system_and_the_same_job_starts_again() {
    let _phones = phones();
    let tree = Tree::new();
    tree.put(document("a", "a.mp4", false), "root", b"a");
    let phone = Phone::start(&tree.base.dir);
    phone.videos.foreground(false);
    phone.add(&tree).unwrap();
    let job = phone.list()["roots"][0]["job_id"].clone();
    provider().with(&tree.token, |storage| storage.stuck = true);
    let reach = |calls: usize, count: fn(&mut Storage) -> usize| {
        let until = Instant::now() + Duration::from_secs(5);
        while provider().with(&tree.token, count) < calls {
            assert!(Instant::now() < until, "call {calls}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    phone.videos.foreground(true);
    for calls in 1..=2 {
        reach(calls, |storage| storage.entered);
        phone.videos.foreground(false);
        // Also an absence too short for the worker to see it.
        if calls == 1 {
            phone.videos.foreground(true);
        }
        reach(calls, |storage| storage.cancelled);
    }
    let root = phone.wait("paused");
    assert_eq!((&root["job_id"], &root["reason"]), (&job, &Value::Null));
    provider().with(&tree.token, |storage| storage.stuck = false);
    phone.videos.foreground(true);
    let root = phone.wait("idle");
    assert_eq!(
        (&root["scanned"], &root["reason"]),
        (&json!(1), &Value::Null)
    );
}

#[test]
fn leaving_while_pictures_are_read_again_keeps_the_rest_and_a_refresh_replaces_it() {
    let _phones = phones();
    for (count, refresh) in [(1, false), (2, false), (2, true)] {
        let tree = Tree::new();
        for n in 1..=count {
            tree.put(
                document(&format!("v{n}"), &format!("{n}.mp4"), false),
                "root",
                b"a",
            );
            let red = covers::jpg(40, 20, [255, 0, 0]);
            tree.put(
                document(&format!("p{n}"), &format!("{n}.jpg"), false),
                "root",
                &red,
            );
        }
        // The scan opens no picture. Of those that are read again the last
        // one hangs until the App is left, and the others fail once more.
        let opened = Arc::new(Mutex::new(vec![]));
        let log = opened.clone();
        provider().with(&tree.token, |storage| {
            storage.opening = Some(Arc::new(move |id, cancel| {
                let mut log = log.lock().unwrap();
                log.push(id.to_owned());
                let pictures = log.iter().filter(|id| id.starts_with('p')).count();
                drop(log);
                if id.starts_with('v') {
                    return Ok(());
                }
                if pictures < 2 * count {
                    return Err(Failure::Read);
                }
                let until = Instant::now() + Duration::from_secs(10);
                while !cancel.load(Ordering::Acquire) {
                    assert!(Instant::now() < until, "nobody ended the call");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(Failure::Cancelled)
            }));
        });
        let phone = Phone::start(&tree.base.dir);
        phone.add(&tree).unwrap();
        let reach = |what: &str, done: &dyn Fn() -> bool| {
            let until = Instant::now() + Duration::from_secs(10);
            while !done() {
                assert!(Instant::now() < until, "{count} {refresh}: {what}");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let pictures = || {
            let log = opened.lock().unwrap();
            log.iter().filter(|id| id.starts_with('p')).count()
        };
        reach("the last picture", &|| pictures() == 2 * count);
        let settled = || with_app(|app| Ok(app.local_library()?.settled())).unwrap();
        reach("the ones before it", &|| settled() == count - 1);
        let listed = || provider().with(&tree.token, |storage| storage.listed);
        let before = listed();
        phone.videos.foreground(false);
        phone.wait("paused");
        std::thread::sleep(Duration::from_millis(300));
        let log = std::mem::take(&mut *opened.lock().unwrap());
        let mut pictures = log.iter().filter(|id| id.starts_with('p'));
        assert_eq!(pictures.clone().count(), 2 * count, "{log:?}");
        let last = pictures.next_back().unwrap().clone();
        provider().with(&tree.token, |storage| {
            let log = opened.clone();
            storage.opening = Some(Arc::new(move |id, _| {
                log.lock().unwrap().push(id.to_owned());
                Ok(())
            }));
        });
        if refresh {
            phone.refresh().unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));
        assert!(opened.lock().unwrap().is_empty());
        phone.videos.foreground(true);
        phone.wait("idle");
        let covers = with_app(|app| {
            let sources = app.local_library()?.sources();
            Ok(sources
                .map(|(_, index, _)| index.values().filter(|e| e.image().is_some()).count())
                .sum::<usize>())
        })
        .unwrap();
        let mut log = opened.lock().unwrap().clone();
        log.sort();
        log.dedup();
        if refresh {
            assert_eq!(listed(), before + 1);
            assert_eq!(log, ["p1", "p2", "v1", "v2"]);
            assert_eq!(covers, 2);
        } else {
            // Nothing is listed, and the picture that failed is left alone.
            assert_eq!(listed(), before);
            assert_eq!(log, [last.clone(), last.replace('p', "v")]);
            assert_eq!(covers, 1);
        }
    }
}

#[test]
fn a_trial_that_outlives_a_departure_is_repeated_before_it_answers() {
    let _phones = phones();
    let tree = Tree::new();
    let phone = Phone::start(&tree.base.dir);
    let token = format!("PRIVATE-TOKEN-{}|one", id().unwrap());
    let path = tree.base.source.join("one");
    fs::write(&path, b"song").unwrap();
    let mut document = document("one", "one.mp4", false);
    document.size = Some(4);
    let gate = Arc::<AtomicBool>::default();
    provider().with(&token, |storage| {
        storage.gate = Some(gate.clone());
        storage.items.push(Item {
            document: document.clone(),
            parent: "root".into(),
            path,
            offset: 0,
            length: None,
        });
    });
    let picked = Picked {
        token: token.clone(),
        document,
    };
    let entered = |calls: usize| {
        let until = Instant::now() + Duration::from_secs(5);
        while provider().with(&token, |storage| storage.entered) < calls {
            assert!(Instant::now() < until, "trial {calls}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    /// Lets the selection end also when an assertion fails.
    struct Open(Arc<AtomicBool>);
    impl Drop for Open {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
            source::set_foreground(true);
        }
    }
    std::thread::scope(|scope| {
        let pick = scope.spawn(|| phone.videos.offer(Selection::Files, picked));
        let _open = Open(gate.clone());
        entered(1);
        // An absence too short for anybody to see it.
        phone.videos.foreground(false);
        phone.videos.foreground(true);
        entered(2);
        phone.videos.foreground(false);
        // Both late reads now succeed while the App is away.
        gate.store(true, Ordering::Release);
        std::thread::sleep(Duration::from_millis(400));
        assert!(!pick.is_finished());
        assert_eq!(provider().with(&token, |storage| storage.entered), 2);
        phone.videos.foreground(true);
        let reply = pick.join().unwrap().unwrap();
        assert_eq!(reply["size"], 4);
        assert!(provider().with(&token, |storage| storage.entered) > 2);
    });
    drop(phone);
    provider().storages.lock().unwrap().remove(&token);
}

#[test]
fn a_trial_refused_in_the_background_is_no_answer() {
    let _phones = phones();
    let tree = Tree::new();
    tree.put(document("a", "a.mp4", false), "root", b"a");
    let phone = Phone::start(&tree.base.dir);
    /// Lets the selection end also when an assertion fails.
    struct Return;
    impl Drop for Return {
        fn drop(&mut self) {
            source::set_foreground(true);
        }
    }
    phone.videos.foreground(false);
    tree.fail(Some(Failure::Cancelled));
    std::thread::scope(|scope| {
        let pick = scope.spawn(|| phone.add(&tree));
        let _return = Return;
        std::thread::sleep(Duration::from_millis(300));
        assert!(!pick.is_finished());
        assert_eq!(phone.list()["roots"], json!([]));
        tree.fail(None);
        phone.videos.foreground(true);
        assert!(pick.join().unwrap().is_ok());
    });
    assert_eq!(phone.wait("idle")["scanned"], 1);
    // On screen the same refusal is an answer at once.
    tree.fail(Some(Failure::Cancelled));
    assert!(phone.add(&tree).is_err());
}

#[test]
fn a_refused_selection_saves_nothing_and_grants_stay_in_private_records() {
    let _phones = phones();
    let tree = Tree::new();
    tree.put(document("a", "a.mp4", false), "root", b"a");
    let phone = Phone::start(&tree.base.dir);
    let single = |id: &str, name: &str| {
        let token = format!("PRIVATE-TOKEN-{}|{id}", self::id().unwrap());
        let path = tree.base.source.join(id);
        fs::write(&path, b"song").unwrap();
        let mut document = document(id, name, false);
        document.size = Some(4);
        provider().with(&token, |storage| {
            storage.items.push(Item {
                document: document.clone(),
                parent: "root".into(),
                path,
                offset: 0,
                length: None,
            })
        });
        Picked { token, document }
    };
    let (one, two, text) = (
        single("one", "one.mp4"),
        single("two", "two.mkv"),
        single("text", "notes.txt"),
    );
    provider().with(&two.token, |s| s.failure = Some(Failure::NotDownloaded));
    assert_eq!(
        phone.videos.offer(Selection::Files, two.clone()),
        Err("unavailable")
    );
    assert_eq!(
        phone.videos.offer(Selection::Files, text.clone()),
        Err("invalid_file")
    );
    assert_eq!(phone.list()["roots"], json!([]));
    assert!(!tree.base.dir.join(storage::TABLE).exists());
    let reply = phone.videos.offer(Selection::Files, one.clone()).unwrap();
    let file = phone.post(
        "register",
        json!({"grant":reply["grant"], "expected_revision":0}),
    );
    assert!(file.is_err(), "a revision is no field of a registration");
    phone.add(&tree).unwrap();
    phone.wait("idle");
    let port = phone.host.as_ref().unwrap().local_port();
    let refused = reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("http://127.0.0.1:{port}/api/app/local-video"))
        .json(&json!({"op":"retire_offers"}))
        .send()
        .unwrap();
    assert_eq!(refused.status(), 403);
    let dir = phone.dir.clone();
    drop(phone);
    // Private facts stay in the two private records.
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().unwrap().is_file() && !name.starts_with("local-video") {
            let bytes = fs::read(entry.path()).unwrap();
            assert!(
                !String::from_utf8_lossy(&bytes).contains("PRIVATE-TOKEN"),
                "{name}"
            );
        }
    }
    for picked in [one, two, text] {
        provider().storages.lock().unwrap().remove(&picked.token);
    }
}

#[test]
fn a_phone_whose_person_never_added_a_video_keeps_no_file_about_them() {
    let _phones = phones();
    let tree = Tree::new();
    let phone = Phone::start(&tree.base.dir);
    assert_eq!(phone.list()["roots"], json!([]));
    phone.videos.foreground(false);
    phone.videos.foreground(true);
    phone.videos.settle();
    std::thread::sleep(Duration::from_millis(300));
    let dir = phone.dir.clone();
    drop(phone);
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(!name.starts_with("local-video"), "{name}");
    }
}

#[test]
fn a_phone_without_a_source_of_videos_starts_as_before() {
    let _phones = phones();
    source::TEST_HOST.store(false, Ordering::Release);
    let base = Fixture::new();
    // Records of a desktop, or of a version whose shell had a source.
    let kept = [
        (
            storage::TABLE,
            &b"{\"schema_version\": 1, \"kept\": true }\n"[..],
        ),
        ("local-videos.previous.json", b"older"),
        ("local-video-index-0123.json", b"index"),
    ];
    for (name, bytes) in kept {
        fs::write(base.dir.join(name), bytes).unwrap();
    }
    let phone = Phone::start(&base.dir);
    assert!(
        with_app(|app| Ok(app.local_video.is_none() && !app.native().local_split_ready)).unwrap()
    );
    let base_tree = Tree::new();
    assert_eq!(
        phone.videos.offer(Selection::Tree, base_tree.picked()),
        Err("unavailable")
    );
    let port = phone.host.as_ref().unwrap().local_port();
    let reply = reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(format!("http://127.0.0.1:{port}/api/local-videos/search"))
        .send()
        .unwrap();
    assert_eq!(reply.status(), 403);
    drop(phone);
    for (name, bytes) in kept {
        assert_eq!(fs::read(base.dir.join(name)).unwrap(), bytes, "{name}");
    }
    // Without them none appear either.
    let empty = Fixture::new();
    drop(Phone::start(&empty.dir));
    assert!(fs::read_dir(&empty.dir).unwrap().all(|entry| {
        let name = entry.unwrap().file_name();
        !name.to_string_lossy().starts_with("local-video")
    }));
}

#[test]
fn offers_keep_only_pending_grants_and_retire_them_on_navigation() {
    let _phones = phones();
    let tree = Tree::new();
    let phone = Phone::start(&tree.base.dir);
    let videos = &phone.videos;
    let last = || provider().retained.lock().unwrap().last().cloned();
    let reply = videos.offer(Selection::Tree, tree.picked()).unwrap();
    let grant = reply["grant"].as_str().unwrap();
    assert!(super::super::valid_id(grant));
    assert_eq!(reply, json!({"grant":grant,"name":"PRIVATE-FOLDER"}));
    assert_eq!(phone.list()["roots"], json!([]));
    videos.settle();
    assert_eq!(last(), Some(vec![tree.token.clone()]));
    for _ in 1..16 {
        assert_ne!(
            videos.offer(Selection::Tree, tree.picked()).unwrap()["grant"],
            grant
        );
    }
    assert_eq!(videos.offer(Selection::Tree, tree.picked()), Err("busy"));
    videos.retire_offers();
    assert_eq!(last(), Some(vec![]));
    let file = document("root", "one.mp4", false);
    tree.put(file.clone(), "", b"1234");
    let reply = videos
        .offer(
            Selection::Files,
            Picked {
                document: file,
                token: tree.token.clone(),
            },
        )
        .unwrap();
    assert_eq!(
        reply,
        json!({"grant":reply["grant"],"name":"one.mp4","size":4})
    );
    videos.retire_offers();
    assert_eq!(last(), Some(vec![]));
}

#[test]
fn offers_exchange_once_even_when_two_requests_race() {
    use super::super::{desktop::Kind, offers};
    let _phones = phones();
    let tree = Tree::new();
    let phone = Phone::start(&tree.base.dir);
    let grant = phone.videos.offer(Selection::Tree, tree.picked()).unwrap()["grant"]
        .as_str()
        .unwrap()
        .to_owned();
    let calls = AtomicUsize::new(0);
    let exchange = |kind| {
        with_app(|app| {
            offers::exchange(app, &grant, kind, |_, _| {
                Ok(json!({"first":calls.fetch_add(1,Ordering::SeqCst)}))
            })
        })
    };
    assert_eq!(exchange(Kind::Files).unwrap_err().code, "invalid_file");
    let redeem = || offers::persist_selection(&grant, Some(0), |_| Ok(()), || exchange(Kind::Tree));
    std::thread::scope(|scope| {
        let a = scope.spawn(redeem);
        let b = scope.spawn(redeem);
        for handle in [a, b] {
            assert_eq!(handle.join().unwrap().unwrap(), json!({"first":0}));
        }
    });
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(provider().with(&tree.token, |s| s.persist_count), 1);
    assert_eq!(exchange(Kind::Files).unwrap_err().code, "invalid_file");
    phone.videos.retire_offers();
    assert_eq!(exchange(Kind::Tree).unwrap_err().code, "invalid_file");
}

#[test]
fn failed_promotions_release_only_permissions_without_another_owner() {
    use super::super::offers;
    let _phones = phones();
    let tree = Tree::new();
    let phone = Phone::start(&tree.base.dir);
    let offer = || {
        phone.videos.offer(Selection::Tree, tree.picked()).unwrap()["grant"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let last = || provider().retained.lock().unwrap().last().cloned().unwrap();
    let revoke = |grant: &str| {
        offers::persist_selection(
            grant,
            Some(0),
            |_| Ok(()),
            || Err(Reason::WriteFailed.into()),
        )
        .unwrap_err()
        .code
    };
    let grant = offer();
    assert_eq!(provider().with(&tree.token, |s| s.persist_count), 0);
    provider().with(&tree.token, |s| s.refuse_persist = true);
    assert_eq!(revoke(&grant), "permission");
    assert!(last().is_empty());
    assert_eq!(revoke(&grant), "permission");
    assert_eq!(provider().with(&tree.token, |s| s.persist_count), 1);
    provider().with(&tree.token, |s| s.refuse_persist = false);
    assert_eq!(revoke(&offer()), "write_failed");
    assert!(last().is_empty());
    let _other = offer();
    assert_eq!(revoke(&offer()), "write_failed");
    assert_eq!(last(), vec![tree.token.clone()]);
}

#[test]
fn single_file_registration_is_private_and_releases_an_unused_mobile_token() {
    use super::super::{desktop::Kind, library, offers};
    let _phones = phones();
    let tree = Tree::new();
    let phone = Phone::start(&tree.base.dir);
    let file = document("root", "one.mp4", false);
    tree.put(file.clone(), "", b"1234");
    let reply = phone
        .videos
        .offer(
            Selection::Files,
            Picked {
                document: file,
                token: tree.token.clone(),
            },
        )
        .unwrap();
    let grant = reply["grant"].as_str().unwrap();
    let register = || {
        offers::persist_selection(
            grant,
            None,
            |_| Ok(()),
            || {
                with_app(|app| {
                    offers::exchange(app, grant, Kind::Files, |app, prepared| {
                        Ok(library::register_file(app, &tree.base.dir, prepared)?)
                    })
                })
            },
        )
    };
    let first = register().unwrap();
    assert_eq!(register().unwrap(), first);
    assert_eq!(provider().with(&tree.token, |s| s.persist_count), 1);
    let id = first["file_id"].as_str().unwrap();
    assert_eq!(first, json!({"file_id":id,"device_id":"host"}));
    assert!(phone.ids().is_empty());
    assert!(phone.list()["roots"].as_array().unwrap().is_empty());
    with_app(|app| {
        assert!(offers::may_request(app, id, true)?);
        assert!(!offers::may_request(app, id, false)?);
        assert!(!offers::sweep(app, &tree.base.dir)?);
        assert_eq!(app.local_library()?.input(id)?.length(), 4);
        Ok(())
    })
    .unwrap();
    phone.videos.retire_offers();
    with_app(|app| {
        assert!(!offers::may_request(app, id, true)?);
        offers::sweep(app, &tree.base.dir)?;
        assert!(!app.local_library()?.has_private());
        Ok(())
    })
    .unwrap();
    phone.videos.settle();
    assert!(
        provider()
            .retained
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .is_empty()
    );
    assert!(!Library::load(&tree.base.dir).unwrap().has_private());
}

#[test]
fn a_private_frame_uses_the_document_window_and_survives_a_new_bookmark() {
    use super::super::{cover, library};
    use crate::app_state::AppState;
    let _phones = phones();
    let original = Tree::new();
    let replacement = Tree::new();
    let base = &original.base;
    let mut app = AppState::default();
    let seed = serde_json::from_value(json!({
        "session_started_at":1.0,"session_played_file":"native.json","updated_at":1.0
    }))
    .unwrap();
    assert!(
        app.initialize_native_startup(&base.dir, seed)
            .error()
            .is_none()
    );
    assert!(app.commit_native_startup().error().is_none());
    app.local_video = Some(Library::load(&base.dir).unwrap());
    let mut file = document("root", "one.mp4", false);
    file.size = Some(4);
    for tree in [&original, &replacement] {
        tree.put(file.clone(), "", b"HEADsongTAIL");
        tree.change("root", |item| {
            item.offset = 4;
            item.length = Some(4);
        });
    }
    let register = |app: &mut AppState, tree: &Tree| {
        let grant = Grant::trial_document(Kind::Files, tree.token.clone(), file.clone()).unwrap();
        let version = grant
            .live_version(&grant.open(&Locator::whole()).unwrap())
            .unwrap();
        let mut selection =
            library::Registration::checked(vec![grant], &[], &false.into()).unwrap();
        selection.file_version = Some(version);
        library::register_file(app, &base.dir, selection).unwrap()
    };
    let windows = Windows::default();
    let drain = |app: &mut AppState| {
        base.drain(
            app.local_library().unwrap(),
            &windows,
            Duration::ZERO,
            || Ok(()),
        )
    };
    let registered = register(&mut app, &original);
    let id = registered["file_id"].as_str().unwrap();
    assert!(windows.0.lock().unwrap().is_empty());
    original.fail(Some(Failure::PermissionLost));
    assert_eq!(drain(&mut app), Err(Reason::PermissionLost));
    original.fail(None);
    app.local_library()
        .unwrap()
        .input(id)
        .unwrap()
        .open()
        .unwrap();
    assert_eq!(register(&mut app, &original), registered);
    // A provider can fail between picking and its next descriptor. Nothing
    // was probed, so the disk row is still checking, even after the job ends.
    original.fail(Some(Failure::Read));
    assert_eq!(drain(&mut app), Err(Reason::ReadFailed));
    let saved = Library::load(&base.dir).unwrap();
    let index = saved.private_indexes().next().unwrap();
    let row = index.values().next().unwrap();
    assert_eq!(row.result, ProbeResult::Checking);
    assert!(row.issue.is_none() && row.probe_version.is_none() && row.cover.is_none());
    original.fail(None);
    let library = app.local_library().unwrap();
    assert!(library.next().is_none());
    super::frame_retry::tick(
        base,
        library,
        &windows,
        Instant::now() + Duration::from_secs(11),
    )
    .unwrap();
    let library = app.local_library().unwrap();
    let frame = library.cover_id(id, true).unwrap();
    assert_eq!(library.cover_id(id, false).as_ref(), Some(&frame));
    assert!(library.sources().next().is_none());
    let snapshot = library.snapshot();
    let key = snapshot.cover(&frame, query::Audience::Lan).unwrap();
    assert!(cover::read(&base.dir, key).is_some());
    original.fail(Some(Failure::PermissionLost));
    assert_eq!(register(&mut app, &replacement), registered);
    drain(&mut app).unwrap();
    let mut saved = Library::load(&base.dir).unwrap();
    saved
        .schedule(&saved.ids(), &super::super::id().unwrap())
        .unwrap();
    base.drain(&mut saved, &windows, Duration::ZERO, || Ok(()))
        .unwrap();
    assert_eq!(saved.cover_id(id, true), Some(frame));
    assert!(cover::read(&base.dir, key).is_some());
    assert_eq!(
        *windows.0.lock().unwrap(),
        [("facts", "song".into()), ("picture", "song".into())]
    );
    assert_eq!(provider().with(&replacement.token, |s| s.listed), 0);
    app.execute(crate::AppStateRequest::Shutdown { schema_version: 1 });
}

#[test]
fn reselecting_a_document_does_not_revoke_a_reader_or_bind_changed_content() {
    let _phones = phones();
    let original = Tree::new();
    let replacement = Tree::new();
    let changed = Tree::new();
    let file = document("root", "one.mp4", false);
    original.put(file.clone(), "", b"1234");
    replacement.put(file.clone(), "", b"1234");
    changed.put(file.clone(), "", b"12345");
    let phone = Phone::start(&original.base.dir);
    let register = |tree: &Tree| {
        let selection = phone
            .videos
            .offer(
                Selection::Files,
                Picked {
                    document: file.clone(),
                    token: tree.token.clone(),
                },
            )
            .unwrap();
        phone.post("register", json!({"grant":selection["grant"]}))
    };
    let first = register(&original).unwrap();
    let id = first["file_id"].as_str().unwrap();
    let input = with_app(|app| Ok(app.local_library()?.input(id)?)).unwrap();
    let opened = input.open().unwrap();
    let retained = || provider().retained.lock().unwrap().last().cloned().unwrap();
    assert_eq!(register(&replacement).unwrap(), first);
    assert!(retained().contains(&original.token));
    assert!(retained().contains(&replacement.token));
    assert_eq!(register(&changed).unwrap_err().code, "invalid_file");
    assert!(!retained().contains(&changed.token));
    assert!(!input.revoked.load(Ordering::Acquire));
    input.recheck(&opened).unwrap();
    drop(opened);
    drop(input);
    // The cancelled frame reader can still own the old grant. Observe the
    // expiry worker returning it to the provider without a manual settle.
    let expected = vec![replacement.token.clone()];
    let (passes, _) = provider()
        .retention_changed
        .wait_timeout_while(
            provider().retained.lock().unwrap(),
            Duration::from_secs(30),
            |passes| passes.last() != Some(&expected),
        )
        .unwrap();
    let last = passes.last().cloned();
    drop(passes);
    // A failed assertion must not poison the provider during Host shutdown.
    assert_eq!(last.as_ref(), Some(&expected));
    phone.videos.settle();
    assert_eq!(retained(), vec![replacement.token.clone()]);
    original.fail(Some(Failure::PermissionLost));
    let next = with_app(|app| Ok(app.local_library()?.input(id)?)).unwrap();
    next.open().unwrap();
}
