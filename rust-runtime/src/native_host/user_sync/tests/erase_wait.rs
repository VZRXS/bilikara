// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The v1 half of a deletion while the service can still undo one.
use super::*;
use crate::app_state::{
    AppStateRequest, AppStateSeed, native_session::GLOBAL_APP_TEST_LOCK, stats_v2::schedule,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{delete, get},
};
use std::sync::{Mutex, MutexGuard, atomic::AtomicBool};
use std::time::Instant;

#[derive(Default)]
struct Node {
    rows: Rows,
    /// The deletions that arrived. An empty ID is the whole account.
    calls: Vec<String>,
    reads: usize,
    /// The next deletion gets no good answer. True: it was done all the same.
    fail: Option<bool>,
}
type Shared = Arc<Mutex<Node>>;

fn erase(node: &Shared, id: &str) -> (StatusCode, Json<Value>) {
    let mut n = node.lock().unwrap();
    n.calls.push(id.into());
    let fail = n.fail.take();
    if fail != Some(false) {
        n.rows
            .singers
            .retain(|s| !id.is_empty() && s.singer_id != id);
    }
    let status = match fail {
        Some(_) => StatusCode::SERVICE_UNAVAILABLE,
        None => StatusCode::OK,
    };
    (status, Json(json!({"ok":true})))
}

struct Host {
    node: Shared,
    i: stats_v2::cloud::Identity,
    before: AppState,
    _rt: tokio::runtime::Runtime,
    _serial: MutexGuard<'static, ()>,
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = with_app(|app| {
            std::mem::swap(app, &mut self.before);
            Ok(())
        });
    }
}

fn id(n: u32) -> String {
    format!("66000000-0000-4000-8000-{n:012}")
}
fn started(seed: AppStateSeed) -> AppState {
    let mut app = AppState::default();
    app.native_execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(seed),
    })
    .unwrap();
    app.admit_stats_fixture();
    app
}

impl Host {
    fn new(people: &[(u32, &str)]) -> Self {
        let serial = GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let node = Shared::default();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let listener = rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let routes = Router::new()
            .route(
                "/v1/users/42",
                get(|State(n): State<Shared>| async move {
                    let mut n = n.lock().unwrap();
                    n.reads += 1;
                    Json(n.rows.clone())
                })
                .delete(|State(n): State<Shared>| async move { erase(&n, "") }),
            )
            .route(
                "/v1/users/42/singers/{id}",
                delete(
                    |State(n): State<Shared>, Path(id): Path<String>| async move { erase(&n, &id) },
                ),
            )
            .with_state(node.clone());
        rt.spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let mut seed: AppStateSeed = serde_json::from_value(json!({
            "session_started_at":1,"updated_at":1,"session_played_file":"test.json"
        }))
        .unwrap();
        seed.user_sync.root = root.clone();
        seed.user_sync.login(Some("42".into()), "ready");
        seed.user_sync.account_mut();
        seed.stats_v2 = Some(Default::default());
        let i = stats_v2::cloud::Identity {
            uid: "42".into(),
            generation: seed.user_sync.generation,
            root,
        };
        let app = started(seed);
        let host = Self {
            node,
            i,
            before: with_app(|now| Ok(std::mem::replace(now, app))).unwrap(),
            _rt: rt,
            _serial: serial,
        };
        for (n, name) in people {
            host.sings(*n, name);
        }
        dispatch(host.i.generation, "restore").unwrap();
        host.node.lock().unwrap().reads = 0;
        host
    }
    /// Somebody sings on another Host.
    fn sings(&self, n: u32, name: &str) {
        let row =
            json!({"singer_id":id(n),"display_name":name,"name_updated_at":1,"last_used_at":2});
        let row = serde_json::from_value(row).unwrap();
        self.node.lock().unwrap().rows.singers.push(row);
    }
    /// The statistics have deleted this name, or everything.
    fn accepted(&self, name: Option<&str>) {
        let names = name.map(|n| [n.to_owned()].into());
        with_app(|app| {
            app.stats_v2_change("42", self.i.generation, |a| {
                a.delivery.legacy = Some(stats_v2::delivery::Legacy::new(names));
                Ok(())
            })
            .map_err(|_| unavailable())
        })
        .unwrap();
    }
    fn legacy(&self) -> Option<stats_v2::delivery::Legacy> {
        with_app(|app| {
            let accounts = &app.stats_v2_store().unwrap().accounts;
            Ok(accounts["42"].delivery.legacy.clone())
        })
        .unwrap()
    }
    /// As the delivery thread does: only when the plan says so.
    fn round(&self) -> bool {
        let now = ms();
        let plan = with_app(|app| Ok(app.stats_plan_at(now, now))).unwrap();
        let due = matches!(plan, Ok(schedule::Plan::Legacy(_)));
        if due {
            stats_sync::erase_v1(&self.i, &AtomicBool::new(false));
        }
        due
    }
    /// The next round is due now.
    fn due(&self) {
        with_app(|app| {
            app.stats_manual(self.i.generation).unwrap();
            Ok(())
        })
        .unwrap();
    }
    fn later(&self) {
        with_app(|app| {
            app.sync_runtime()?.end_wait();
            Ok(())
        })
        .unwrap();
        self.due();
    }
    fn reconcile(&self) -> Result<(), ApiError> {
        let _lock = DELIVERY.lock().unwrap();
        let op = Operation {
            g: self.i.generation,
            action: "reconcile",
        };
        let flight = reconcile::Flight {
            g: op.g,
            manual: AtomicBool::new(false),
            result: Default::default(),
        };
        op.reconcile(&AtomicBool::new(false), &flight)
    }
    /// The Host opens its checkpoint, signs in and reads the account.
    fn restart(&mut self) {
        with_app(|app| {
            let mut seed = app.reopened();
            seed.user_sync.root = self.i.root.clone();
            seed.user_sync.login(Some("42".into()), "pending");
            self.i.generation = seed.user_sync.generation;
            *app = started(seed);
            Ok(())
        })
        .unwrap();
        let _ = dispatch(self.i.generation, "restore");
    }
    /// The page of an older Host deletes somebody.
    fn page_deletes(&self, n: u32) -> Result<(), ApiError> {
        let _lock = DELIVERY.lock().unwrap();
        let op = Operation {
            g: self.i.generation,
            action: "delete",
        };
        change(op.g, |s| Ok(s.begin_delete(&id(n)))).unwrap();
        remove(op, &client().unwrap(), &op.endpoint().unwrap(), &id(n))
    }
    fn open(&self) -> Option<String> {
        with_app(|app| Ok(app.sync_store()?.pending_target().map(str::to_owned))).unwrap()
    }
    /// What the page shows of the account records.
    fn status(&self) -> Value {
        with_app(|app| Ok(app.native_snapshot(true).unwrap()["user_sync"].take())).unwrap()
            ["stats_v2_status"]
            .take()
    }
    fn calls(&self) -> Vec<String> {
        self.node.lock().unwrap().calls.clone()
    }
    fn names(&self) -> Vec<String> {
        let n = self.node.lock().unwrap();
        n.rows
            .singers
            .iter()
            .map(|s| s.display_name.clone())
            .collect()
    }
    /// The plan waits as long as the service can still undo the deletion.
    fn waits(&self) {
        assert!(self.round());
        let left = self.legacy().unwrap();
        let wait = left.retry_at.saturating_sub(ms());
        assert!((110_000..=121_000).contains(&wait), "{wait}");
        assert_eq!(left.failures, 0);
        assert_eq!(self.status(), "deleting");
        for _ in 0..3 {
            assert!(!self.round());
        }
        let e = erase_names(&self.i).unwrap_err();
        assert!(e.waits);
        assert_eq!(e.error.code, "user_sync_delete_pending");
        let wait = e.error.extra["retry_after_seconds"].as_u64().unwrap();
        assert!((110..=121).contains(&wait), "{wait}");
        assert_eq!(self.legacy().unwrap().ids, left.ids);
    }
}

#[test]
fn a_v1_deletion_sent_before_a_restart_is_waited_for_and_not_sent_again() {
    for (name, target) in [(Some("Bob"), id(1)), (None, String::new())] {
        // The background check or this deletion looks first when the wait ends.
        for checked in [false, true] {
            let mut h = Host::new(&[(1, "Bob"), (2, "Eve")]);
            h.accepted(name);
            h.node.lock().unwrap().fail = Some(true);
            assert!(h.round());
            assert_eq!(h.legacy().unwrap().failures, 1);
            h.restart();
            h.due();
            h.waits();
            assert_eq!(h.open().as_ref(), Some(&target));
            assert_eq!(h.calls(), [&*target]);
            h.later();
            if checked {
                h.reconcile().unwrap();
                // Another Host may use the same ID or the empty account again.
                h.sings(1, "Bob");
            }
            assert!(h.round());
            assert_eq!((h.legacy(), h.open()), (None, None));
            assert_eq!(h.calls(), [&*target]);
            assert_eq!(h.names().contains(&"Bob".to_owned()), checked);
            assert_ne!(h.status(), "deleting");
        }
    }
}

#[test]
fn an_open_deletion_of_somebody_else_is_not_replaced() {
    for way in ["late upload", "lost", "restart"] {
        let mut h = Host::new(&[(1, "Bob"), (2, "Eve"), (3, "Zoe")]);
        if way == "late upload" {
            // Songs of Zoe were sent, and nobody knows whether they arrived.
            change(h.i.generation, |s| {
                let a = s.account_mut().unwrap();
                a.record(
                    serde_json::from_value(json!({"songs":[{"singer_id":id(3),
                    "event_id":id(90),"bvid":"BV1xx411c7mD","page":1,"ended_at":2}]}))
                    .unwrap(),
                );
                a.seal();
                s.mark_upload(Instant::now());
                Ok(())
            })
            .unwrap();
        } else {
            // The deletion itself is lost, or only its answer.
            h.node.lock().unwrap().fail = Some(way == "restart");
        }
        let e = h.page_deletes(3).unwrap_err();
        assert_eq!(e.code, "user_sync_delete_pending", "{way}");
        if way == "restart" {
            h.restart();
        }
        h.accepted(Some("Bob"));
        if way == "lost" {
            assert!(h.round());
            assert_eq!(h.legacy().unwrap().failures, 0);
        } else {
            h.waits();
        }
        assert_eq!(h.open(), Some(id(3)), "{way}");
        assert_eq!(h.calls(), [id(3)], "{way}");
        if way == "late upload" {
            h.sings(3, "Zoe");
        }
        if way != "lost" {
            h.later();
        }
        h.due();
        if way != "restart" {
            // The background check repeats the deletion of Zoe.
            with_app(|app| {
                app.sync_runtime()?.account_mut().unwrap().network_retry_at = 0;
                Ok(())
            })
            .unwrap();
            h.reconcile().unwrap();
        }
        assert!(h.round());
        assert_eq!((h.legacy(), h.open()), (None, None), "{way}");
        assert_eq!(h.names(), ["Eve"], "{way}");
        let mut calls = vec![id(3), id(3), id(1)];
        if way == "restart" {
            calls.remove(0);
        }
        assert_eq!(h.calls(), calls, "{way}");
    }
}

#[test]
fn a_name_added_by_another_host_during_the_wait_is_deleted_too() {
    let mut h = Host::new(&[(1, "Bob"), (2, "Eve"), (3, "Zoe")]);
    h.node.lock().unwrap().fail = Some(true);
    assert!(h.page_deletes(3).is_err());
    h.restart();
    h.sings(4, "Bob");
    h.accepted(Some("Bob"));
    h.waits();
    // The list of names comes from a read that is complete.
    assert_eq!(h.legacy().unwrap().ids, None);
    h.sings(5, "Bob");
    h.later();
    assert!(h.round());
    assert_eq!(h.names(), ["Eve"]);
    assert_eq!(h.calls(), [id(3), id(1), id(4), id(5)]);
    assert_eq!(h.legacy(), None);
}
