// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

mod local_source;
mod measurement;
#[cfg(feature = "native-host")]
mod sync;
use super::*;
const ALICE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BOB: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn seed() -> AppStateSeed {
    let item = |id: &str, name: &str| {
        json!({"id":id,"original_url":"https://example.test/video","resolved_url":"https://example.test/video?p=1",
        "bvid":"BV1z84y1p7oS","page":1,"aid":1,"cid":2,"title":"Song","part_title":"P1","display_title":"Song","cover_url":"",
        "embed_url":"","requester_name":name})
    };
    serde_json::from_value(
        json!({"session_started_at":1,"session_played_file":"session.json","updated_at":1,
        "current_item":item("song","Alice"),"playlist":[item("again","Bob")],"session_users":["Alice","Bob"],
        "session_user_ids":{"Alice":ALICE,"Bob":BOB},
        "requester_user_ids":{"song":ALICE,"again":BOB}}),
    )
    .unwrap()
}
fn app(mut initial: AppStateSeed) -> AppState {
    let mut state = AppState::default();
    initial.stats_v2.get_or_insert_with(Default::default);
    initial.user_sync.active = Some("42".into());
    initial.user_sync.root = "https://fixture.invalid".into();
    initial.user_sync.generation = 5;
    let response = state.initialize_once(initial);
    assert!(response.error().is_none(), "{:?}", response.error());
    state
        .stats_v2_change("42", 5, |a| {
            a.epoch = Some("1".into());
            Ok(())
        })
        .unwrap();
    state
}
fn run(state: &mut AppState, r: AppStateRequest) {
    let response = state.execute(r);
    assert!(response.error().is_none(), "{:?}", response.error());
}
fn begin(state: &mut AppState, id: &str, at: f64) {
    run(
        state,
        AppStateRequest::MarkCurrentItemStarted {
            schema_version: 1,
            item_id: id.into(),
            now: at,
        },
    );
    run(
        state,
        AppStateRequest::MarkSessionPlayedThreshold {
            schema_version: 1,
            item_id: id.into(),
            now: at + 1.,
        },
    );
}
fn end(state: &mut AppState, at: f64) {
    let generation = state.data.as_ref().unwrap().playback_generation;
    run(
        state,
        AppStateRequest::FinalizeCurrentPlayback {
            schema_version: 1,
            expected_playback_generation: generation,
            now: at,
        },
    );
}
fn next(state: &mut AppState) {
    let generation = state.data.as_ref().unwrap().playback_generation;
    run(
        state,
        AppStateRequest::AdvanceToNext {
            schema_version: 1,
            expected_queue_version: None,
            expected_playback_generation: generation,
            reset_av_delay: false,
            now: 70.,
        },
    );
}
#[test]
fn late_threshold_after_end_only_updates_the_public_play() {
    let mut state = app(seed());
    run(
        &mut state,
        AppStateRequest::MarkCurrentItemStarted {
            schema_version: 1,
            item_id: "song".into(),
            now: 10.,
        },
    );
    end(&mut state, 20.);
    let before = state.stats_v2_store().unwrap().clone();
    assert!(!state.data.as_ref().unwrap().session_played[0].threshold_reached);
    let play = before.room.rows.values().next().unwrap();
    assert_eq!(play.ended_ms, Some(20000));
    assert!(!play.qualified);
    assert!(before.accounts["42"].draft.is_empty());
    run(
        &mut state,
        AppStateRequest::MarkSessionPlayedThreshold {
            schema_version: 1,
            item_id: "song".into(),
            now: 21.,
        },
    );
    assert!(state.data.as_ref().unwrap().session_played[0].threshold_reached);
    let after = state.stats_v2_store().unwrap();
    assert_eq!(after.room, before.room);
    assert_eq!(after.accounts, before.accounts);
    assert!(after.accounts["42"].draft.is_empty());
}

fn draft_fixture(dir: &Fixture) -> (AppStateSeed, Event) {
    let mut s = dir.seed(4);
    let mut state = app(seed());
    begin(&mut state, "song", 10.);
    end(&mut state, 20.);
    s.stats_v2 = Some(state.stats_v2_store().unwrap().clone());
    let draft = account(&mut s).draft.pop_first().unwrap().1;
    (s, draft)
}

fn account(s: &mut AppStateSeed) -> &mut Account {
    Arc::make_mut(s.stats_v2.as_mut().unwrap().accounts.get_mut("42").unwrap())
}

#[test]
fn empty_first_draft_page_keeps_the_opening_bracket_for_all_deletion_masks() {
    for mask in 0u32..16 {
        let dir = Fixture::new();
        let (mut s, template) = draft_fixture(&dir);
        let open = || NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).unwrap();
        let (mut db, _) = open();
        let row = |n: usize| {
            let mut d = template.clone();
            d.event_id = format!("42000000-0000-4000-8000-{n:012}");
            (d.event_id.clone(), d)
        };
        account(&mut s).draft.extend((0..250).map(row));
        db.save(s.clone()).unwrap();
        assert_eq!(db.parts.accounts["42"].pending.len(), 4);
        for page in 0..4 {
            if mask & (1 << page) != 0 {
                let draft = &mut account(&mut s).draft;
                for n in page * 64..(page + 1) * 64 {
                    draft.remove(&row(n).0);
                }
            }
        }
        db.save(s.clone()).unwrap();
        let pages = db.parts.accounts["42"].pending.clone();
        assert_eq!(pages.len(), 4 - (mask & 0b1110).count_ones() as usize);
        assert_eq!(db.load().unwrap().as_ref(), Some(&s), "mask {mask}");
        drop(db);
        let (mut db, restored) = open();
        assert_eq!(restored.as_ref(), Some(&s), "mask {mask}");
        for page in pages {
            std::fs::write(dir.dir().join("host-records").join(page), b"broken").unwrap();
        }
        db.verify_all().unwrap();
        assert_eq!(db.load().unwrap().as_ref(), Some(&s), "mask {mask}");
        account(&mut s).draft.extend([row(999)]);
        db.save(s.clone()).unwrap();
        assert_eq!(db.load().unwrap(), Some(s), "mask {mask}");
    }
}

#[test]
fn draft_pages_survive_deletions_restart_repair_and_compaction() {
    let dir = Fixture::new();
    let (mut s, template) = draft_fixture(&dir);
    let (mut db, _) = NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).unwrap();
    let draft = &mut account(&mut s).draft;
    let key = |n: usize| format!("42000000-0000-4000-8000-{n:012}");
    let entry = |n: usize| {
        let mut d = template.clone();
        d.event_id = key(n);
        (key(n), d)
    };
    draft.extend((1..=255).map(entry));
    db.save(s.clone()).unwrap();
    let pages = |db: &NativeHostStorage| db.parts.accounts["42"].pending.clone();
    let initial = pages(&db);
    assert_eq!(initial.len(), 4);
    // UUID sorts before every published row. Only the tail should change.
    account(&mut s).draft.extend([entry(0)]);
    db.save(s.clone()).unwrap();
    let filled = pages(&db);
    assert_eq!(filled[..3], initial[..3]);
    assert_ne!(filled[3], initial[3]);
    account(&mut s).draft.remove(&key(7));
    account(&mut s).draft.get_mut(&key(33)).unwrap().page = 2;
    db.save(s.clone()).unwrap();
    let sparse = pages(&db);
    assert_ne!(sparse[0], filled[0]);
    assert_eq!(sparse[1..], filled[1..]);
    assert_eq!(db.load().unwrap(), Some(s.clone()));
    drop(db);
    let (mut db, loaded) = NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).unwrap();
    assert_eq!(loaded, Some(s.clone()));
    // The last committed layout is needed to reconstruct this exact digest.
    std::fs::write(dir.dir().join("host-records").join(&sparse[3]), b"broken").unwrap();
    db.verify_all().unwrap();
    assert_eq!(db.load().unwrap(), Some(s.clone()));
    account(&mut s).draft.extend([entry(256)]);
    db.save(s.clone()).unwrap();
    assert_eq!(pages(&db)[..4], sparse);
    account(&mut s)
        .draft
        .retain(|id, _| [1, 65, 129, 193, 256].iter().any(|n| id == &key(*n)));
    db.save(s.clone()).unwrap();
    assert_eq!(pages(&db).len(), 1);
    assert_eq!(db.load().unwrap(), Some(s));
}

#[test]
fn changed_confirmations_legacy_songs_and_sealed_rows_survive_reopening() {
    let dir = Fixture::new();
    let mut s = dir.seed(4);
    let (mut db, _) = NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).unwrap();
    let mut state = app(seed());
    begin(&mut state, "song", 10.);
    end(&mut state, 20.);
    s.stats_v2 = Some(state.stats_v2_store().unwrap().clone());
    db.save(s.clone()).unwrap();

    // Mutate already indexed accounts. Read the on-disk manifest after
    // each change so a later re-encode cannot hide a stale reference.
    let a = Arc::make_mut(s.stats_v2.as_mut().unwrap().accounts.get_mut("42").unwrap());
    let (id, draft) = a.draft.pop_first().unwrap();
    Arc::make_mut(&mut a.confirmed).insert(id, draft);
    a.confirmed_plays += 1;
    db.save(s.clone()).unwrap();
    assert_eq!(db.load().unwrap().as_ref(), Some(&s), "confirmation");
    let legacy = Arc::make_mut(s.user_sync.accounts.get_mut("42").unwrap());
    let mut song = legacy.view.songs.last().unwrap().clone();
    song.event_id = user_sync::id().unwrap();
    legacy.view.songs.push(song);
    db.save(s.clone()).unwrap();
    assert_eq!(db.load().unwrap().as_ref(), Some(&s), "legacy song");
    let legacy = Arc::make_mut(s.user_sync.accounts.get_mut("42").unwrap());
    legacy.view.songs.last_mut().unwrap().page = 2;
    db.save(s.clone()).unwrap();
    assert_eq!(
        db.load().unwrap().as_ref(),
        Some(&s),
        "same-length song list"
    );
    let legacy = Arc::make_mut(s.user_sync.accounts.get_mut("42").unwrap());
    let mut batch = legacy.view.clone();
    batch.songs.truncate(1);
    legacy.sealed.push_back(batch);
    db.save(s.clone()).unwrap();
    assert_eq!(db.load().unwrap().as_ref(), Some(&s), "legacy batch");
    drop(db);
    let (_db, restored) = NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).unwrap();
    assert_eq!(restored, Some(s));
}

#[test]
fn private_archive_rotation_keeps_only_the_last_room() {
    let mut store = Store::default();
    store.initialize(false);
    for n in 0..30 {
        let name = format!("played-{n}.json");
        let old = store.room.clone();
        store.rotate(&name, true, false);
        assert_eq!(store.archives.len(), 1);
        assert_eq!(store.archives[&name], old);
    }
    store.rotate("empty", false, false);
    assert!(store.archives.is_empty());
}

#[test]
fn private_archive_load_prunes_and_restore_consumes_only_matching_room() {
    let mut old = app(seed());
    begin(&mut old, "song", 10.);
    end(&mut old, 30.);
    let data = old.data.as_ref().unwrap();
    let previous = SessionArchiveSeed {
        file_name: "previous.json".into(),
        session_started_at: 1.,
        items: data.session_played.clone(),
    };
    assert!(!previous.items.is_empty());
    let room = data.stats_v2.as_ref().unwrap().room.clone();
    let mut initial = seed();
    initial.current_item = None;
    initial.playlist.clear();
    initial.requester_user_ids.clear();
    initial.previous_session = Some(previous.clone());
    for name in ["older.json", "previous.json", "stale.json"] {
        initial
            .stats_v2
            .get_or_insert_with(Default::default)
            .archives
            .insert(name.into(), room.clone());
    }
    for restore in [true, false] {
        let mut state = app(initial.clone());
        assert_eq!(state.stats_v2_store().unwrap().archives.len(), 1);
        run(
            &mut state,
            AppStateRequest::ContinuePreviousSession {
                schema_version: 1,
                archive: restore.then(|| previous.clone()),
                now: 50.,
            },
        );
        let store = state.stats_v2_store().unwrap();
        assert!(store.archives.is_empty());
        if restore {
            assert_eq!(store.room, room);
        }
    }
    initial.previous_session = None;
    assert!(app(initial).stats_v2_store().unwrap().archives.is_empty());
}

#[test]
fn upgrade_scenarios_and_repeated_end_at_real_app_state_boundary() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/account_stats_v2/scenarios.json"
    ))
    .unwrap();
    for case in fixture["upgrade"]["cases"].as_array().unwrap() {
        let mut initial = seed();
        if case["started_before_upgrade"] == true {
            initial.session_played.push(serde_json::from_value(json!({"item_id":"song","key":"song","display_title":"Song","title":"Song","part_title":"",
                "original_url":"","resolved_url":"","bvid":"BV1z84y1p7oS","page":1,"aid":1,"cid":2,"played_at":10})).unwrap());
        }
        let mut state = app(initial);
        begin(&mut state, "song", 20.);
        end(&mut state, 60.);
        end(&mut state, 61.);
        let store = state.stats_v2_store().unwrap();
        assert_eq!(store.room.rows.len(), usize::from(case["counts"] == true));
        assert_eq!(store.accounts["42"].draft.len(), store.room.rows.len());
        for row in store.room.rows.values() {
            assert_eq!(row.ended_ms, Some(60000));
        }
    }
}
#[test]
fn everyone_is_recorded_by_name_and_no_private_id_is_public() {
    let mut initial = seed();
    initial.current_item.as_mut().unwrap().requester_name = " Cafe\u{301} ".into();
    let mut state = app(initial);
    begin(&mut state, "song", 20.);
    end(&mut state, 60.);
    end(&mut state, 62.);
    next(&mut state);
    begin(&mut state, "again", 80.);
    end(&mut state, 100.);
    let store = state.stats_v2_store().unwrap();
    let account = &store.accounts["42"];
    assert_eq!((store.room.rows.len(), account.draft.len()), (2, 2));
    let name = |member: &str| &account.profiles[&account.bindings[member]].display_name;
    assert_eq!((name(ALICE).as_str(), name(BOB).as_str()), ("Café", "Bob"));
    let public = serde_json::to_string(&state.data.as_ref().unwrap().snapshot().unwrap()).unwrap();
    assert!(!public.contains("event_id") && !public.contains("\"uid\""));
    for (id, event) in &account.draft {
        assert!(uuid4(id) && !public.contains(id) && event.valid());
        assert!(!public.contains(&event.singer_id));
        assert_eq!(event.session_id, store.room.session_id);
        let member = store.room.rows[id].member_id.as_ref().unwrap();
        assert_eq!(event.singer_id, account.bindings[member]);
    }
}

#[test]
fn a_member_keeps_the_previous_name_chosen_in_v1_and_one_name_is_one_singer() {
    let mut state = app(seed());
    let old = user_sync::id().unwrap();
    let mut v1 = user_sync::Account::default();
    v1.view.singers.push(user_sync::Singer {
        singer_id: old.clone(),
        display_name: "Stage name".into(),
        name_updated_at: 1000,
        last_used_at: 1000,
    });
    v1.bindings.insert(ALICE.into(), old.clone());
    v1.bindings.insert(BOB.into(), old.clone());
    state
        .data
        .as_mut()
        .unwrap()
        .user_sync
        .accounts
        .insert("42".into(), Arc::new(v1));
    begin(&mut state, "song", 20.);
    end(&mut state, 60.);
    next(&mut state);
    begin(&mut state, "again", 80.);
    end(&mut state, 100.);
    let a = &state.stats_v2_store().unwrap().accounts["42"];
    let (id, p) = a.profiles.first_key_value().unwrap();
    assert_eq!(
        (a.profiles.len(), p.display_name.as_str()),
        (1, "Stage name")
    );
    assert_ne!(*id, old);
    assert!(p.local() && !p.sent && p.granted_ms == 0);
    assert_eq!(p.last_used_ms, 100_000);
    assert_eq!(a.bindings.values().collect::<BTreeSet<_>>(), [id].into());
    assert_eq!(a.draft.len(), 2);
}

#[test]
fn the_most_recently_used_singer_of_a_name_is_chosen_and_the_201st_is_not_recorded() {
    let library = |n: usize, name: fn(usize) -> String| {
        let mut state = app(seed());
        state
            .stats_v2_change("42", 5, |a| {
                for i in 1..=n {
                    let p = Profile {
                        display_name: name(i),
                        profile_rev: "1".into(),
                        last_used_ms: 1000 - i as u64,
                        ..Default::default()
                    };
                    a.profiles
                        .insert(format!("11111111-0000-4000-8000-{i:012}"), p);
                }
                Ok(())
            })
            .unwrap();
        begin(&mut state, "song", 20.);
        end(&mut state, 60.);
        (*state.stats_v2_store().unwrap().accounts["42"]).clone()
    };
    let same = library(3, |_| "Alice".into());
    assert_eq!(same.profiles.len(), 3);
    assert_eq!(same.bindings[ALICE], "11111111-0000-4000-8000-000000000001");
    for (known, songs) in [(30, 1), (199, 1), (200, 0)] {
        let a = library(known, |i| format!("P{i}"));
        assert_eq!((a.profiles.len(), a.draft.len()), (known + songs, songs));
    }
    // A full account still records everyone it already has.
    let a = library(200, |i| {
        if i == 7 {
            "Alice".into()
        } else {
            format!("P{i}")
        }
    });
    assert_eq!((a.profiles.len(), a.draft.len()), (200, 1));
}

#[test]
fn names_stay_with_a_member_only_within_the_session() {
    let mut state = app(seed());
    begin(&mut state, "song", 20.);
    end(&mut state, 60.);
    let bindings = |s: &AppState| s.stats_v2_store().unwrap().accounts["42"].bindings.len();
    assert_eq!(bindings(&state), 1);
    run(
        &mut state,
        AppStateRequest::BeginSession {
            schema_version: 1,
            new_session: SessionArchiveSeed {
                file_name: "other.json".into(),
                session_started_at: 70.,
                items: vec![],
            },
            now: 70.,
        },
    );
    assert_eq!(bindings(&state), 0);
}
#[test]
fn clock_reversal_and_account_switch_never_reassign_a_play() {
    for action in ["clock", "switch", "generation", "late", "disabled"] {
        let mut state = app(seed());
        begin(&mut state, "song", 20.);
        match action {
            "switch" | "disabled" => {
                let d = state.data.as_mut().unwrap();
                if action == "switch" {
                    d.user_sync.active = Some("43".into());
                } else {
                    d.user_sync.active = None;
                }
                d.stats_v2.as_mut().unwrap().sync_identity(&d.user_sync);
                d.user_sync.active = Some("42".into());
            }
            // The songs of other singers outlive a deletion.
            "generation" => state
                .stats_v2_change("42", 5, |a| {
                    a.epoch = Some("2".into());
                    Ok(())
                })
                .unwrap(),
            "late" => {
                assert!(state.stats_v2_change("42", 4, |_| Ok(())).is_err());
            }
            _ => {}
        }
        end(&mut state, if action == "clock" { 10. } else { 60. });
        let store = state.stats_v2_store().unwrap();
        assert_eq!(
            store.accounts["42"].draft.len(),
            usize::from(matches!(action, "late" | "generation")),
            "{action}"
        );
        assert_eq!(store.room.rows.len(), 1);
        if action == "clock" {
            assert_eq!(store.error, Some(Problem::ClockReversed));
        }
    }
}

use crate::native_host_storage::{Mode, upgrade::Fixture};
#[cfg(feature = "native-host")]
use std::fs;

fn open(dir: &Fixture, initial: AppStateSeed) -> AppState {
    let mut app = AppState::default();
    let response = app.initialize_mode(&dir.dir(), initial, Mode::IsolatedV5);
    assert!(response.error().is_none(), "{:?}", response.error());
    app
}

fn login(app: &mut AppState) {
    let sync = &mut app.data.as_mut().unwrap().user_sync;
    sync.active = Some("42".into());
    sync.generation = 5;
    sync.root = "https://fixture.invalid".into();
    app.stats_v2_change("42", 5, |a| {
        a.epoch = Some("1".into());
        Ok(())
    })
    .unwrap();
}

#[test]
fn restart_rebinds_only_the_room_and_rejects_stale_end() {
    let source = Fixture::new();
    let mut state = open(&source, seed());
    login(&mut state);
    state
        .stats_v2_change("42", 5, |a| {
            a.allow_remote_account_records = true;
            Ok(())
        })
        .unwrap();
    begin(&mut state, "song", 10.);
    let store = state.stats_v2_store().unwrap();
    let id = store.room.open.clone().unwrap();
    let session = store.room.session_id.clone();
    let old_generation = state.data.as_ref().unwrap().playback_generation;
    assert!(store.room.rows[&id].owner.is_some());
    drop(state);
    let copy = Fixture::new();
    let digest =
        crate::native_host_storage::tree::data_tree(&source.dir(), Some(&copy.dir()), true)
            .unwrap();
    assert_eq!(
        digest,
        crate::native_host_storage::tree::data_tree(&copy.dir(), None, true).unwrap()
    );
    let mut state = open(&copy, seed());
    let store = state.stats_v2_store().unwrap();
    assert!(!store.accounts["42"].allow_remote_account_records);
    assert!(store.room.rows[&id].owner.is_none());
    login(&mut state);
    let response = state.execute(AppStateRequest::FinalizeCurrentPlayback {
        schema_version: 1,
        expected_playback_generation: old_generation,
        now: 11.,
    });
    assert!(response.error().is_some());
    assert_eq!(
        state.stats_v2_store().unwrap().room.open.as_ref(),
        Some(&id)
    );
    begin(&mut state, "song", 12.);
    end(&mut state, 20.);
    end(&mut state, 30.);
    drop(state);
    let state = open(&copy, seed());
    let store = state.stats_v2_store().unwrap();
    assert_eq!(store.room.rows.len(), 1);
    assert_eq!(store.room.session_id, session);
    assert_eq!(store.room.rows[&id].ended_ms, Some(20000));
    assert!(store.accounts["42"].draft.is_empty());
    assert_eq!(
        digest,
        crate::native_host_storage::tree::data_tree(&source.dir(), None, true).unwrap()
    );
}

#[test]
fn old_queue_without_binding_is_anonymous_after_two_restarts() {
    let dir = Fixture::new();
    let mut initial = seed();
    initial.requester_user_ids.clear();
    let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    db.save(initial).unwrap();
    drop(db);
    drop(open(&dir, seed()));
    let mut state = open(&dir, seed());
    login(&mut state);
    begin(&mut state, "song", 10.);
    end(&mut state, 20.);
    let store = state.stats_v2_store().unwrap();
    assert!(store.room.partial_since_upgrade);
    assert_eq!(store.room.rows.len(), 1);
    assert!(store.room.rows.values().next().unwrap().member_id.is_none());
    assert!(store.accounts["42"].draft.is_empty());
}

#[test]
fn new_request_stops_new_v1_names_and_songs_only_after_upgrade() {
    for private in [false, true] {
        let mut initial = seed();
        let item = initial.current_item.take().unwrap();
        initial.playlist.clear();
        initial.requester_user_ids.clear();
        initial.user_sync.active = Some("42".into());
        initial.user_sync.root = "https://fixture.invalid".into();
        initial.stats_v2 = private.then(Store::default);
        let mut app = AppState::default();
        assert!(app.initialize_once(initial).error().is_none());
        run(
            &mut app,
            AppStateRequest::AddItem {
                schema_version: 1,
                item,
                position: "tail".into(),
                requester_name: "Alice".into(),
                requester_user_id: Some(ALICE.into()),
                reset_av_delay: false,
                allow_repeat: true,
                now: 2.,
            },
        );
        begin(&mut app, "song", 10.);
        end(&mut app, 20.);
        let data = app.data.as_ref().unwrap();
        let view = &data.user_sync.accounts["42"].view;
        let names: Vec<_> = view.singers.iter().map(|s| &s.display_name).collect();
        assert_eq!(names, if private { &[][..] } else { &["Alice"] });
        assert_eq!(view.songs.len(), usize::from(!private));
        assert!(data.user_sync.items.is_empty());
        if let Some(stats) = &data.stats_v2 {
            assert_eq!(stats.room.rows.len(), 1);
            let a = &stats.accounts["42"];
            assert_eq!(a.draft.len(), 1);
            assert_eq!(a.profiles.values().next().unwrap().display_name, "Alice");
        }
    }
}

#[test]
fn same_queue_cache_and_public_persistence_with_or_without_private_store() {
    let mut legacy = AppState::default();
    let mut private = AppState {
        identity_namespace: legacy.identity_namespace.clone(),
        ..Default::default()
    };
    let mut initial = seed();
    assert!(legacy.initialize_once(initial.clone()).error().is_none());
    initial.stats_v2 = Some(Default::default());
    assert!(private.initialize_once(initial).error().is_none());
    login(&mut private);
    let mut v1 = user_sync::Account::default();
    v1.view.singers.push(user_sync::Singer {
        singer_id: user_sync::id().unwrap(),
        display_name: "Private profile".into(),
        name_updated_at: 1000,
        last_used_at: 1000,
    });
    let singer = v1.view.singers[0].singer_id.clone();
    v1.bindings.insert(ALICE.into(), singer.clone());
    let sync = &mut private.data.as_mut().unwrap().user_sync;
    sync.accounts.insert("42".into(), Arc::new(v1));
    for state in [&mut legacy, &mut private] {
        begin(state, "song", 10.);
        end(state, 20.);
        next(state);
    }
    let old = legacy.data.as_ref().unwrap();
    let new = private.data.as_ref().unwrap();
    assert_eq!(old.playlist, new.playlist);
    assert_eq!(old.current_item, new.current_item);
    assert_eq!(old.stable_cycle_cursor, new.stable_cycle_cursor);
    assert_eq!(old.active_cache_attempts, new.active_cache_attempts);
    assert_eq!(old.session_played, new.session_played);
    assert_eq!(old.history, new.history);
    assert_eq!(old.backup, new.backup);
    let response = private.execute(AppStateRequest::Snapshot { schema_version: 1 });
    let public = serde_json::to_string(&response).unwrap();
    let store = private.stats_v2_store().unwrap();
    let (event, song) = store.accounts["42"].draft.first_key_value().unwrap();
    for sensitive in [
        "stats_v2",
        "Private profile",
        &store.room.session_id,
        &singer,
        &song.singer_id,
        event,
    ] {
        assert!(!public.contains(sensitive));
    }
    #[cfg(feature = "native-host")]
    {
        assert_eq!(private.stats_events().len(), legacy.stats_events().len());
        let data = private.data.as_ref().unwrap();
        let export = crate::native_host::stats_test_csv(&data.session_played);
        assert!(export.contains("Song"));
        for sensitive in [
            "stats_v2",
            "Private profile",
            &store.room.session_id,
            &singer,
            &song.singer_id,
            event,
        ] {
            assert!(!export.contains(sensitive));
        }
    }
}

#[test]
fn restore_backup_preserves_room_and_completed_event_identity() {
    let mut state = app(seed());
    begin(&mut state, "song", 10.);
    end(&mut state, 20.);
    next(&mut state);
    let room = state.stats_v2_store().unwrap().room.clone();
    assert_eq!(room.rows.len(), 1);
    let saved = state.data.as_ref().unwrap().native_checkpoint();
    assert!(saved.backup.is_some());
    let mut restored = app(saved);
    run(
        &mut restored,
        AppStateRequest::RestoreBackup {
            schema_version: 1,
            reset_av_delay: false,
            now: 75.,
        },
    );
    assert_eq!(restored.stats_v2_store().unwrap().room, room);
    run(
        &mut restored,
        AppStateRequest::RestoreBackup {
            schema_version: 1,
            reset_av_delay: false,
            now: 76.,
        },
    );
    assert_eq!(restored.stats_v2_store().unwrap().room, room);
}

#[cfg(feature = "native-host")]
#[test]
fn pacing_ready_and_failed_upgrade_preserve_original() {
    let dir = Fixture::new();
    let mut initial = dir.seed(3);
    initial.player_settings.cast_download_pacing_enabled = Some(false);
    initial.player_settings.cast_download_pacing_version = Some(7);
    let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    db.save(initial.clone()).unwrap();
    drop(db);
    let original = dir.bytes();
    let pacing = dir.dir().join("cast-download-pacing.json");
    for fail in [true, false] {
        let mut state = AppState {
            native_startup_pending: true,
            ..Default::default()
        };
        let r = state.initialize_mode(&dir.dir(), initial.clone(), Mode::IsolatedV5);
        assert!(r.error().is_none());
        assert_eq!(dir.bytes(), original);
        if fail {
            assert!(!pacing.exists());
            state.native_storage.as_mut().unwrap().fault =
                Some(crate::native_host_storage::upgrade::Fault::Publish);
            assert!(state.commit_native_startup().error().is_some());
            assert_eq!(dir.bytes(), original);
        } else {
            assert!(state.commit_native_startup().error().is_none());
            assert_eq!(
                serde_json::from_slice::<Value>(&dir.bytes()).unwrap()["schema_version"],
                5
            );
            assert_eq!(
                serde_json::from_slice::<Value>(&fs::read(&pacing).unwrap()).unwrap(),
                json!({"schema_version":1,"enabled":false,"version":7})
            );
            assert!(!String::from_utf8_lossy(&dir.bytes()).contains("cast_download_pacing"));
        }
    }
}

#[cfg(feature = "native-host")]
#[test]
fn credentials_fence_survives_failed_persistence() {
    let dir = Fixture::new();
    let mut state = open(&dir, seed());
    login(&mut state);
    state
        .stats_v2_change("42", 5, |a| {
            a.allow_remote_account_records = true;
            Ok(())
        })
        .unwrap();
    begin(&mut state, "song", 10.);
    let before = dir.bytes();
    state.native_storage.as_mut().unwrap().fault =
        Some(crate::native_host_storage::upgrade::Fault::Publish);
    state.fence_sync_identity(Some("43")).unwrap();
    let result = state.sync_change(|s| {
        s.login(Some("43".into()), "pending");
        s.account_mut().unwrap().needs_pull = true;
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(dir.bytes(), before);
    assert!(state.sync_store().unwrap().active.is_none());
    assert!(!state.stats_v2_store().unwrap().accounts["42"].allow_remote_account_records);
    state.native_storage.as_mut().unwrap().fault = None;
    login(&mut state);
    end(&mut state, 20.);
    assert!(
        state.stats_v2_store().unwrap().accounts["42"]
            .draft
            .is_empty()
    );
}

#[test]
fn legacy_backup_cannot_claim_a_namesake() {
    let mut initial = seed();
    initial.requester_user_ids.clear();
    initial.backup = Some(BackupSeed {
        current_item: initial.current_item.take(),
        playlist: std::mem::take(&mut initial.playlist),
        played_session: None,
        stable_cycle_cursor: None,
        updated_at: 1.,
    });
    let mut state = app(initial);
    run(
        &mut state,
        AppStateRequest::RestoreBackup {
            schema_version: 1,
            reset_av_delay: false,
            now: 2.,
        },
    );
    begin(&mut state, "song", 10.);
    end(&mut state, 20.);
    let stats = state.stats_v2_store().unwrap();
    assert!(stats.room.partial_since_upgrade);
    assert!(stats.room.rows.values().next().unwrap().member_id.is_none());
    assert!(stats.accounts["42"].draft.is_empty());
}

#[test]
fn signing_in_during_a_song_never_backfills_it() {
    for late in [true, false] {
        let mut state = app(seed());
        let active = |s: &mut AppState, uid: Option<&str>| {
            s.data.as_mut().unwrap().user_sync.active = uid.map(str::to_owned);
        };
        if late {
            active(&mut state, None);
        }
        begin(&mut state, "song", 10.);
        active(&mut state, Some("42"));
        end(&mut state, 20.);
        let stats = state.stats_v2_store().unwrap();
        assert_eq!(stats.room.rows.len(), 1);
        assert_eq!(stats.accounts["42"].draft.len(), usize::from(!late));
    }
}

#[test]
fn private_checkpoint_preserves_job_v1_deletion_and_consumed_idle_without_runtime_state() {
    let dir = Fixture::new();
    let mut app = open(&dir, seed());
    login(&mut app);
    begin(&mut app, "song", 10.);
    end(&mut app, 20.);
    let id = app.stats_v2_store().unwrap().accounts["42"]
        .draft
        .keys()
        .next()
        .unwrap()
        .clone();
    app.change_stats("42", 5, |stats| {
        let a = Arc::make_mut(stats.accounts.get_mut("42").unwrap());
        a.seal()?;
        a.delivery.legacy = Some(delivery::Legacy {
            names: Some(["Alice".into()].into()),
            ids: Some([user_sync::id().unwrap()].into()),
            retry_at: 99,
            failures: 2,
        });
        a.delivery.job = Some(delivery::Job {
            job_id: user_sync::id().unwrap(),
            epoch: "1".into(),
            rev: "3".into(),
            status: "running".into(),
            removed: 1,
            last_error: None,
        });
        a.delivery.retry_at = 12345;
        a.hidden_events.insert(id.clone());
        stats.idle = delivery::IdleMark {
            last_event: Some(id.clone()),
            cycle: 2,
            fired: true,
        };
        Ok(())
    })
    .unwrap();
    let saved = app.stats_v2_store().unwrap().clone();
    let backup = saved.backup.as_ref().unwrap();
    assert!(backup.open.is_none());
    assert!(backup.rows[&id].owner.is_none());
    assert_eq!(backup.rows[&id].ended_ms, Some(20000));
    drop(app);
    let mut app = open(&dir, seed());
    assert_eq!(app.stats_v2_store().unwrap(), &saved);
    assert!(app.data.as_ref().unwrap().user_sync.active.is_none());
    assert!(app.stats_v2_change("42", 5, |_| Ok(())).is_err());
    let mut broken = saved.clone();
    let account = Arc::make_mut(broken.accounts.get_mut("42").unwrap());
    account.sealed[0].parents.sources.push(());
    assert!(!broken.valid());
    let mut inline = serde_json::to_value(seed()).unwrap();
    inline["stats_v2"] = serde_json::to_value(saved).unwrap();
    assert!(serde_json::from_value::<AppStateSeed>(inline).is_err());
}

#[test]
fn unsent_songs_are_pending_in_the_epoch_of_the_account_only() {
    use bilikara_rust::account_stats::{Period, Scope, Source, summarize};
    let mut state = app(seed());
    begin(&mut state, "song", 10.);
    end(&mut state, 20.);
    let store = state.stats_v2_store().unwrap();
    assert!(store.policy_input("43").is_none());
    let mut a = (*store.accounts["42"]).clone();
    let check = |a: &Account, source, pending| {
        assert!(a.valid());
        let input = a.project("42").unwrap();
        assert_eq!(input.rows[0].0, source);
        let scope = Scope::Account {
            snapshot: &input,
            period: Period::All,
            singer_id: None,
        };
        let summary = summarize(scope, 30_000, None).unwrap();
        assert_eq!(summary.sync.unwrap().pending, pending);
        assert_eq!(summary.stats.plays, pending);
    };
    check(&a, Source::Draft(1), 1);
    a.seal().unwrap();
    check(&a, Source::Sealed(1), 1);
    a.epoch = Some("2".into());
    check(&a, Source::Sealed(1), 0);
    a.epoch = None;
    assert!(a.project("42").is_none());
}

#[test]
fn v4_upgrade_records_first_actual_start_only_and_keeps_old_queue_binding() {
    let dir = Fixture::new();
    let mut legacy = AppState::default();
    let mut initial = seed();
    initial
        .user_sync
        .accounts
        .insert("42".into(), Default::default());
    assert!(
        legacy
            .initialize_native(&dir.dir(), initial)
            .error()
            .is_none()
    );
    begin(&mut legacy, "song", 10.);
    drop(legacy);
    assert_eq!(
        serde_json::from_slice::<Value>(&dir.bytes()).unwrap()["schema_version"],
        4
    );
    let mut state = open(&dir, seed());
    login(&mut state);
    begin(&mut state, "song", 20.);
    end(&mut state, 60.);
    assert!(state.stats_v2_store().unwrap().room.rows.is_empty());
    next(&mut state);
    begin(&mut state, "again", 80.);
    end(&mut state, 100.);
    end(&mut state, 101.);
    drop(state);
    let state = open(&dir, seed());
    let store = state.stats_v2_store().unwrap();
    assert!(store.room.partial_since_upgrade);
    assert_eq!(store.room.rows.len(), 1);
    let drafts = &store.accounts["42"].draft;
    assert_eq!(drafts.len(), 1);
    let draft = drafts.values().next().unwrap();
    let singer = &store.accounts["42"].profiles[&draft.singer_id];
    assert_eq!(singer.display_name, "Bob");
    assert_eq!(draft.ended_ms, 100000);
    assert_eq!(
        store.room.rows[&draft.event_id].member_id.as_deref(),
        Some(BOB)
    );
}
