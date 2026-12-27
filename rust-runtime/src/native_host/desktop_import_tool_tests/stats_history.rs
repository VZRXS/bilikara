// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::{AppState, AppStateRequest, AppStateSeed, SessionArchiveSeed, play_stats};
use crate::native_host_storage::{
    Mode,
    upgrade::{
        Fixture as Library,
        stored_format::{V5_DAMAGE, damaged_v5},
    },
};

fn reports(app: &AppState) -> (usize, [serde_json::Value; 2]) {
    let mut events = app.stats_events();
    for e in &mut events {
        e.singer_key = play_stats::singer_key(&e.singer_name)
    }
    (
        events.len(),
        [false, true].map(|monthly| {
            serde_json::json!(play_stats::summarize(
                &events,
                86400.,
                monthly,
                |_| 32400,
                false,
                |_| None
            ))
        }),
    )
}

fn check_upgrade(dir: &Library, seed: &AppStateSeed, plays: usize) {
    let mut app = AppState::default();
    app.native_execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(seed.clone()),
    })
    .unwrap();
    let before = reports(&app);
    assert_eq!(before.0, plays);
    drop(app);
    let mut private = AppState::default();
    let r = private.initialize_mode(&dir.dir(), seed.clone(), Mode::IsolatedV5);
    assert!(r.error().is_none(), "{:?}", r.error());
    assert_eq!(reports(&private), before);
    private.sync_runtime().unwrap().root = "https://fixture.invalid".into();
    private.admit_stats_fixture();
    assert!(private.stats_enabled());
    assert_eq!(reports(&private), before);
    drop(private);
    for _ in 0..3 {
        let (mut store, loaded) =
            NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).unwrap();
        let mut state = loaded.unwrap();
        assert!(state.stats_v2.is_some());
        assert_eq!(state.session_archives, seed.session_archives);
        assert_eq!(state.session_played, seed.session_played);
        assert_eq!(state.user_sync.accounts, seed.user_sync.accounts);
        state.updated_at += 1.;
        store.save(state).unwrap();
    }
    let mut reopened = AppState::default();
    let r = reopened.initialize_mode(&dir.dir(), seed.clone(), Mode::IsolatedV5);
    assert!(r.error().is_none(), "{:?}", r.error());
    assert_eq!(reports(&reopened), before);
}

#[test]
fn legacy_stats_desktop_import_preserves_played_sessions_through_v5() {
    let f = Fixture::new();
    let source = f.source();
    f.populate(&source);
    let file = source.join("data/played_sessions/played-old.json");
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    data["items"][0]["threshold_reached"] = serde_json::json!(true);
    fs::write(file, serde_json::to_vec(&data).unwrap()).unwrap();
    let dir = Library::new();
    install(Some(&source), &dir.dir()).unwrap();
    let (_, seed) = NativeHostStorage::open(&dir.dir()).unwrap();
    let seed = seed.unwrap();
    assert!(seed.session_archives[0].items[0].threshold_reached);
    check_upgrade(&dir, &seed, 1);
}

#[test]
fn legacy_stats_native_archives_and_account_survive_import_upgrade_and_gc() {
    for version in 1..=4 {
        let src = Library::new();
        let seed = src.seed_with(version, |seed| {
            let n = if version == 4 { 10001 } else { 3 };
            seed.session_archives.push(SessionArchiveSeed {
                file_name: "played-prior.json".into(),
                session_started_at: 1.,
                items: (0..n)
                    .map(|i| {
                        let mut e = seed.session_played[0].clone();
                        e.item_id = format!("old-archive-{i}");
                        e.requester_name = "Alice".into();
                        e
                    })
                    .collect(),
            });
        });
        let target = Library::new();
        let result = install(Some(&src.dir()), &target.dir()).unwrap();
        assert_eq!(result["source_format"], "native");
        assert_eq!(src.bytes(), target.bytes());
        if version == 4 {
            assert_eq!(seed.user_sync.accounts["42"].view.songs.len(), 21);
        }
        check_upgrade(&target, &seed, seed.session_archives[0].items.len() + 2);
    }
}

#[test]
fn v5_is_copied_intact_and_replaced_only_with_a_complete_backup() {
    let src = Library::new();
    let seed = src.seed_v5(70);
    let f = Fixture::new();
    let stamp = native_tree(&src.dir(), None).unwrap();
    let result = install(Some(&src.dir()), &f.target()).unwrap();
    assert_eq!(result["source_format"], "native");
    assert_eq!(native_tree(&src.dir(), None).unwrap(), stamp);
    assert_eq!(native_tree(&f.target(), None).unwrap(), stamp);
    let report = inspect_first_start(&f.target(), &f.0.join("host"), "linux", |_| None).unwrap();
    assert!(report["destination_error"].is_null(), "{report}");
    let (db, loaded) = NativeHostStorage::open(&f.target()).unwrap();
    assert_eq!(loaded, Some(seed));
    drop(db);
    // The first opening starts the clock of the copy from before the upgrade.
    let stamp = native_tree(&f.target(), None).unwrap();

    // An older library replaces it only on request, and it can come back.
    let legacy = f.source();
    f.populate(&legacy);
    assert!(install(Some(&legacy), &f.target()).is_err());
    let report = install_with_options(Some(&legacy), &f.target(), true).unwrap();
    let backup = PathBuf::from(report["backup"].as_str().unwrap());
    assert_eq!(native_tree(&backup, None).unwrap(), stamp);
    let (_db, replaced) = NativeHostStorage::open(&f.target()).unwrap();
    assert!(replaced.unwrap().stats_v2.is_none());
}

#[test]
fn damaged_v5_is_neither_imported_nor_replaced() {
    for kind in V5_DAMAGE {
        let src = Library::new();
        src.seed_v5(3);
        damaged_v5(&src.dir(), kind);
        let stamp = native_tree(&src.dir(), None).unwrap();
        let f = Fixture::new();
        assert!(install(Some(&src.dir()), &f.target()).is_err(), "{kind}");
        assert!(!f.target().join("host-state.json").exists(), "{kind}");
        let report = inspect_first_start(&src.dir(), &f.0.join("host"), "linux", |_| None).unwrap();
        assert!(!report["destination_error"].is_null(), "{kind}");
        let legacy = f.source();
        f.populate(&legacy);
        assert!(
            install_with_options(Some(&legacy), &src.dir(), true).is_err(),
            "{kind}"
        );
        assert_eq!(native_tree(&src.dir(), None).unwrap(), stamp, "{kind}");
    }
}
