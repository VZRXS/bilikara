// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! After the upgrade a request updates the names that v1 has and adds none.
use super::*;
use crate::app_state::{AppStateRequest, AppStateSeed, native_session::GLOBAL_APP_TEST_LOCK};
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};

const ALICE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BOB: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// The v1 account as the service keeps it.
#[derive(Default)]
struct Node {
    rows: Rows,
    reads: usize,
    refused: usize,
}
type Shared = Arc<std::sync::Mutex<Node>>;

/// All of a batch or nothing, and no 31st singer.
fn merge(node: &Shared, batch: Rows) -> StatusCode {
    let mut n = node.lock().unwrap();
    let mut rows = n.rows.clone();
    for s in batch.singers {
        match rows
            .singers
            .iter_mut()
            .find(|old| old.singer_id == s.singer_id)
        {
            Some(old) => old.last_used_at = old.last_used_at.max(s.last_used_at),
            None => rows.singers.push(s),
        }
    }
    rows.songs.extend(batch.songs);
    rows.favlists.extend(batch.favlists);
    let known = |id: &String| rows.singers.iter().any(|s| s.singer_id == *id);
    if rows.singers.len() > 30 || !rows.songs.iter().all(|s| known(&s.singer_id)) {
        n.refused += 1;
        return StatusCode::UNPROCESSABLE_ENTITY;
    }
    n.rows = rows;
    StatusCode::OK
}

fn item(id: &str) -> Value {
    json!({"id":id,"original_url":"https://example.test/video",
        "resolved_url":"https://example.test/video?p=1","bvid":"BV1z84y1p7oS","page":1,
        "aid":1,"cid":2,"title":"Song","part_title":"P1","display_title":"Song",
        "cover_url":"","embed_url":"","requester_name":"Alice"})
}
struct Fixture {
    node: Shared,
    root: String,
    upgraded: bool,
    before: Option<AppState>,
    _rt: tokio::runtime::Runtime,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let before = self.before.take().unwrap();
        let _ = with_app(|app| {
            *app = before;
            Ok(())
        });
    }
}
fn id(n: usize) -> String {
    format!("66000000-0000-4000-8000-{n:012}")
}
fn singers(names: &[(usize, &str)]) -> Rows {
    let row = |(n, name): &(usize, &str)| json!({"singer_id":id(*n),"display_name":name,"name_updated_at":1,"last_used_at":2});
    serde_json::from_value(json!({"singers":names.iter().map(row).collect::<Vec<_>>()})).unwrap()
}
impl Fixture {
    /// The service has `cloud`, and this Host has read it.
    fn new(upgraded: bool, cloud: Rows) -> Self {
        let node = Shared::default();
        node.lock().unwrap().rows = cloud;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let listener = rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let read = |State(n): State<Shared>| async move {
            let mut n = n.lock().unwrap();
            n.reads += 1;
            Json(n.rows.clone())
        };
        let write = |State(n): State<Shared>, Json(rows): Json<Value>| async move {
            let status = merge(&n, serde_json::from_value(rows).unwrap());
            (status, Json(json!({"ok":true})))
        };
        let routes = Router::new()
            .route("/v1/users/42", get(read))
            .route("/v1/users/42/merge", post(write))
            .with_state(node.clone());
        rt.spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let mut seed: AppStateSeed = serde_json::from_value(json!({
            "session_started_at":1,"updated_at":1,"session_played_file":"test.json",
            "current_item":item("first"),"session_users":["Alice","Bob"],
            "session_user_ids":{"Alice":ALICE,"Bob":BOB}
        }))
        .unwrap();
        seed.stats_v2 = upgraded.then(Default::default);
        let mut fixture = Self {
            node,
            root,
            upgraded,
            before: None,
            _rt: rt,
        };
        fixture.before = Some(fixture.start(seed));
        deliver(generation(), true).unwrap();
        fixture.node.lock().unwrap().reads = 0;
        fixture
    }
    /// Returns what was there before.
    fn start(&self, mut seed: AppStateSeed) -> AppState {
        seed.user_sync.root = self.root.clone();
        seed.user_sync.login(Some("42".into()), "ready");
        // Every sign-in and start reads the account first.
        prepare_pull(&mut seed.user_sync);
        let mut app = AppState::default();
        app.native_execute(AppStateRequest::Initialize {
            schema_version: 1,
            state: Box::new(seed),
        })
        .unwrap();
        if self.upgraded {
            app.admit_stats_fixture();
        }
        with_app(|old| Ok(std::mem::replace(old, app))).unwrap()
    }
    fn restart(&self) {
        let seed = with_app(|app| Ok(app.reopened())).unwrap();
        self.start(seed);
    }
    fn change_cloud(&self, f: impl FnOnce(&mut Rows)) {
        f(&mut self.node.lock().unwrap().rows);
    }
    fn on_server(&self) -> Vec<String> {
        let n = self.node.lock().unwrap();
        let mut names: Vec<_> = n
            .rows
            .singers
            .iter()
            .map(|s| s.display_name.clone())
            .collect();
        names.sort();
        names
    }
    fn count(&self, f: impl FnOnce(&Node) -> usize) -> usize {
        f(&self.node.lock().unwrap())
    }
}
fn generation() -> u64 {
    with_app(|app| Ok(app.sync_store()?.generation)).unwrap()
}
fn ask(member: &str, song: &str) {
    with_app(|app| {
        let add = AppStateRequest::AddItem {
            schema_version: 1,
            item: serde_json::from_value(item(song)).unwrap(),
            position: "tail".into(),
            requester_name: String::new(),
            requester_user_id: Some(member.into()),
            reset_av_delay: false,
            allow_repeat: true,
            now: 5.,
        };
        app.native_execute(add).map(|_| ())
    })
    .unwrap();
}
fn record(rows: Value) {
    change(generation(), |s| {
        s.account_mut()
            .unwrap()
            .record(serde_json::from_value(rows).unwrap());
        Ok(())
    })
    .unwrap();
}
/// As a new session does.
fn seal() {
    change(generation(), |s| {
        s.account_mut().unwrap().seal();
        Ok(())
    })
    .unwrap();
}
fn waiting() -> usize {
    with_app(|app| Ok(app.sync_store()?.accounts["42"].sealed.len())).unwrap()
}
fn known_here() -> usize {
    with_app(|app| Ok(app.sync_store()?.accounts["42"].view.singers.len())).unwrap()
}
fn folder() -> Value {
    json!({"favlists":[{"media_id":"7","imported_at":5}]})
}

#[test]
fn a_host_that_was_offline_brings_no_name_back_after_a_clear() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for upgraded in [true, false] {
        for restart in [true, false] {
            let f = Fixture::new(upgraded, singers(&[(1, "Alice")]));
            // Offline, somebody v1 knows and somebody new ask for a song.
            ask(ALICE, "a");
            ask(BOB, "b");
            record(folder());
            // Another device clears the account in the meantime.
            f.change_cloud(|rows| *rows = Rows::default());
            seal();
            if restart {
                f.restart();
            }
            deliver(generation(), restart).unwrap();
            let expected: &[&str] = match (upgraded, restart) {
                (true, _) => &[],
                // Before the upgrade nothing changes.
                (false, true) => &["Bob"],
                (false, false) => &["Alice", "Bob"],
            };
            let case = format!("upgraded {upgraded}, restart {restart}");
            assert_eq!(f.on_server(), expected, "{case}");
            assert_eq!(
                known_here(),
                if upgraded {
                    0
                } else {
                    2 - usize::from(restart)
                },
                "{case}"
            );
            assert_eq!(f.count(|n| n.rows.favlists.len()), 1, "{case}");
            assert_eq!(waiting(), 0, "{case}");
            // The end of a session costs one read, and only if names wait.
            let reads = usize::from(upgraded || restart);
            assert_eq!(f.count(|n| n.reads), reads, "{case}");
            record(folder());
            seal();
            deliver(generation(), false).unwrap();
            assert_eq!(f.count(|n| n.reads), reads, "{case}");
        }
    }
}

#[test]
fn a_request_updates_whom_v1_knows_and_adds_nobody() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let f = Fixture::new(true, singers(&[(1, "Alice"), (2, "Eve")]));
    ask(ALICE, "a");
    ask(BOB, "b");
    seal();
    deliver(generation(), false).unwrap();
    assert_eq!(f.on_server(), ["Alice", "Eve"]);
    let used = |n: &Node, i: usize| n.rows.singers[i].last_used_at as usize;
    assert_eq!(f.count(|n| used(n, 0)), 5000);
    assert_eq!(f.count(|n| used(n, 1)), 2);
    // Another Host deleted one of them. Asking again does not undo that.
    f.change_cloud(|rows| rows.singers.retain(|s| s.display_name != "Alice"));
    ask(ALICE, "c");
    seal();
    deliver(generation(), false).unwrap();
    assert_eq!(f.on_server(), ["Eve"]);
    assert_eq!(waiting(), 0);
}

#[test]
fn a_full_v1_account_does_not_stop_folders_and_sources() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let people = |count: usize| {
        let names: Vec<_> = (1..=count).map(|n| (n, format!("P{n}"))).collect();
        let names: Vec<_> = names.iter().map(|(n, name)| (*n, name.as_str())).collect();
        singers(&names)
    };
    // The name was asked for after the upgrade, or waits from before it.
    for old in [false, true] {
        let f = Fixture::new(true, people(29));
        if old {
            record(json!(singers(&[(90, "Bob")])));
        } else {
            ask(BOB, "b");
        }
        record(folder());
        seal();
        // The other Host was faster.
        f.change_cloud(|rows| *rows = people(30));
        deliver(generation(), false).unwrap();
        assert_eq!(waiting(), 0, "old {old}");
        assert_eq!(f.count(|n| n.refused), 0, "old {old}");
        assert_eq!(f.count(|n| n.rows.favlists.len()), 1, "old {old}");
        assert_eq!(f.on_server().len(), 30);
    }
}

#[test]
fn songs_that_wait_from_before_the_upgrade_keep_their_singer() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let song = |n: usize, who: usize| json!({"event_id":id(100 + n),"singer_id":id(who),"bvid":"BV1z84y1p7oS","page":1,"ended_at":n + 1});
    let f = Fixture::new(false, Rows::default());
    // The names and the only song of Bob are in different batches, that of
    // Eve belongs to the session that is not over.
    let many: Vec<_> = (0..511).map(|n| song(n, 1)).collect();
    let mut rows = json!(singers(&[(1, "Ann"), (2, "Bob"), (3, "Cid"), (4, "Eve")]));
    rows["songs"] = json!(many);
    record(rows);
    record(json!({"songs":[song(600, 2)]}));
    seal();
    assert!(waiting() > 1);
    record(json!({"songs":[song(601, 4)]}));
    // The upgrade.
    let mut seed = with_app(|app| Ok(app.reopened())).unwrap();
    seed.stats_v2 = Some(Default::default());
    f.start(seed);
    deliver(generation(), true).unwrap();
    // The song of Eve still waits here, so that name went up with those of the others.
    assert_eq!(f.on_server(), ["Ann", "Bob", "Eve"]);
    assert_eq!(f.count(|n| n.rows.songs.len()), 512);
    seal();
    deliver(generation(), false).unwrap();
    assert_eq!(f.count(|n| n.rows.songs.len()), 513);
    assert_eq!(f.on_server(), ["Ann", "Bob", "Eve"]);
    assert_eq!((waiting(), f.count(|n| n.refused)), (0, 0));
}
