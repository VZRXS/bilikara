// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Opt-in offline measurement. Count payload bytes handed to the file writer,
//! not filesystem allocation or OS cache traffic. Exclude setup and lock wait.
use super::*;
use std::{sync::Mutex, time::Instant};

fn initial_drafts(rows: u64) -> usize {
    match rows {
        500 => 20,
        10000 => 1000,
        _ => 0,
    }
}

fn workload(version: u32, rows: u64, waiting: bool, dir: &Fixture) -> AppState {
    let mut initial = seed();
    let item = initial.playlist.pop().unwrap();
    initial.requester_user_ids.remove("again");
    for n in 1..=10 {
        let mut queued = item.clone();
        queued.id = format!("next-{n}");
        queued.requester_name = "Alice".into();
        initial
            .requester_user_ids
            .insert(queued.id.clone(), ALICE.into());
        initial.playlist.push(queued);
    }
    initial.user_sync.active = Some("42".into());
    initial.user_sync.root = "https://fixture.invalid".into();
    initial.user_sync.generation = 5;
    let mut store = Store::default();
    store.initialize(false);
    for uid in ["42", "43"]
        .into_iter()
        .take(if rows == 10000 { 2 } else { 1 })
    {
        let singer = user_sync::id().unwrap();
        let mut account = Account {
            epoch: Some("1".into()),
            ..Default::default()
        };
        account.profiles.insert(
            singer.clone(),
            Profile {
                display_name: "Alice".into(),
                profile_rev: "1".into(),
                last_used_ms: 1000,
                granted_ms: 1000,
                ..Default::default()
            },
        );
        account.bindings.insert(ALICE.into(), singer.clone());
        let mut legacy = user_sync::Account::default();
        legacy.view.singers.push(user_sync::Singer {
            singer_id: singer.clone(),
            display_name: "Alice".into(),
            name_updated_at: 1000,
            last_used_at: 1000,
        });
        legacy.bindings.insert(ALICE.into(), singer.clone());
        let total = rows + initial_drafts(rows) as u64;
        for n in 0..total + if waiting { 1000 } else { 0 } {
            let id = format!("{uid}000000-0000-4000-8000-{n:012}");
            let event = Event {
                event_id: id.clone(),
                session_id: store.room.session_id.clone(),
                partial_session: false,
                singer_id: singer.clone(),
                consent_id: singer.clone(),
                consent_rev: "1".into(),
                bvid: "BV1z84y1p7oS".into(),
                page: 1,
                started_ms: 2000 + n,
                ended_ms: 3000 + n,
                end_offset_min: Some(540),
                tzid: Some("Asia/Tokyo".into()),
                qualified: true,
                rule: "progress_50_v1".into(),
                origin: "native_v2".into(),
            };
            let song = user_sync::Song {
                event_id: id.clone(),
                singer_id: singer.clone(),
                bvid: event.bvid.clone(),
                page: 1,
                ended_at: event.ended_ms,
            };
            if waiting && n >= total {
                // A long outage leaves many envelopes waiting.
                if n % 20 == 0 {
                    account
                        .sealed
                        .push(Batch::new("1", Default::default(), vec![event]).unwrap());
                } else {
                    account.sealed.last_mut().unwrap().events.push(event);
                }
            } else if n < rows {
                Arc::make_mut(&mut account.confirmed).insert(id, event);
                account.confirmed_plays += 1;
                legacy.view.songs.push(song);
            } else {
                account.draft.insert(id, event);
                if n % 100 == 0 {
                    legacy.sealed.push_back(Default::default());
                }
                legacy.sealed.back_mut().unwrap().songs.push(song);
            }
        }
        store.accounts.insert(uid.into(), Arc::new(account));
        initial
            .user_sync
            .accounts
            .insert(uid.into(), Arc::new(legacy));
    }
    let private = version == 5;
    if version == 3 {
        initial.user_sync = Default::default();
    } else if !private {
        for item in initial.current_item.iter().chain(&initial.playlist) {
            initial.user_sync.request(&item.id, ALICE, "Alice", 15000);
        }
    } else {
        initial.stats_v2 = Some(store);
    }
    let mut state = AppState::default();
    let mode = if private {
        Mode::IsolatedV5
    } else {
        Mode::Stored
    };
    let r = state.initialize_mode(&dir.dir(), initial, mode);
    assert!(r.error().is_none(), "{:?}", r.error());
    state
}

fn commit_samples(lock: &Mutex<AppState>, samples: &mut Samples) {
    for n in 0..PLAYS {
        let mut item = seed().playlist.pop().unwrap();
        item.id = format!("new-{n}");
        let mut state = lock.lock().unwrap();
        let data = state.data.as_ref().unwrap();
        let generation = data.playback_generation;
        let item_id = data.current_item.as_ref().unwrap().id.clone();
        let now = 20. + n as f64 * 10.;
        let requests = [
            (
                "start",
                AppStateRequest::MarkCurrentItemStarted {
                    schema_version: 1,
                    item_id: item_id.clone(),
                    now,
                },
            ),
            (
                "qualify",
                AppStateRequest::MarkSessionPlayedThreshold {
                    schema_version: 1,
                    item_id,
                    now: now + 1.,
                },
            ),
            (
                "end",
                AppStateRequest::FinalizeCurrentPlayback {
                    schema_version: 1,
                    expected_playback_generation: generation,
                    now: now + 2.,
                },
            ),
            (
                "next",
                AppStateRequest::AdvanceToNext {
                    schema_version: 1,
                    expected_queue_version: None,
                    expected_playback_generation: generation,
                    reset_av_delay: false,
                    now: now + 3.,
                },
            ),
            (
                "add",
                AppStateRequest::AddItem {
                    schema_version: 1,
                    item,
                    position: "tail".into(),
                    requester_name: "Alice".into(),
                    requester_user_id: Some(ALICE.into()),
                    reset_av_delay: false,
                    allow_repeat: true,
                    now: now + 4.,
                },
            ),
            (
                "volume",
                AppStateRequest::SetVolume {
                    schema_version: 1,
                    volume_percent: 30 + (n % 2) as i32,
                    expected_item_incarnation_id: None,
                    now: now + 5.,
                },
            ),
        ];
        // Alternate explicit EOS then Next with Next closing a qualified play.
        for (step, request) in requests {
            let step = match (step, n % 2) {
                ("end", 1) => continue,
                ("next", 1) => "cut",
                _ => step,
            };
            state.native_storage.as_ref().unwrap().bytes_written.set(0);
            let start = Instant::now();
            let response = state.execute(request);
            let micros = start.elapsed().as_micros();
            assert!(response.error().is_none(), "{step}: {:?}", response.error());
            let written = state.native_storage.as_ref().unwrap().bytes_written.get();
            assert!(written > 0, "no commit for {step}");
            samples.entry(step).or_default().push((
                micros,
                written,
                state.native_storage.as_ref().unwrap().verify_us.get(),
            ));
        }
    }
}
// Real, persisted writes on a bounded playlist. Alternate versions every
// round and reset both after 40 plays so room growth cannot skew the result.
const ROUNDS: usize = 10;
const PLAYS: usize = 40;
type Samples = BTreeMap<&'static str, Vec<(u128, u64, u128)>>;

fn report(samples: Samples, version: u32, rows: u64, waiting: bool) {
    for (step, mut values) in samples {
        values.sort();
        let count = values.len();
        assert!(count >= 200);
        let bytes = values.iter().map(|v| v.1).sum::<u64>() / count as u64;
        let percentile = |p: usize| values[(p * count).div_ceil(100) - 1].0;
        let verify = values.iter().map(|v| v.2).sum::<u128>();
        let total = values.iter().map(|v| v.0).sum::<u128>();
        println!(
            "rows={rows} waiting={waiting} v{version} {step} n={count} p50={}us p95={}us mean_written={bytes}B reused_verify={}us ({}%)",
            percentile(50),
            percentile(95),
            verify / count as u128,
            verify * 100 / total
        );
    }
}

#[test]
#[ignore = "offline disk benchmark; run in release with --ignored --nocapture --test-threads=1"]
fn measure_locked_playback_and_writes() {
    for (rows, versions) in [
        (0, &[3][..]),
        (500, &[4, 5]),
        (3000, &[4, 5]),
        (10000, &[4, 5, 6]),
    ] {
        let mut groups = BTreeMap::new();
        for round in 0..ROUNDS {
            for i in 0..versions.len() {
                // Workload 6 adds 1,000 waiting events per UID to v5.
                let group = versions[if round % 2 == 0 {
                    i
                } else {
                    versions.len() - 1 - i
                }];
                let version = group.min(5);
                let waiting = group == 6;
                let dir = Fixture::new();
                let state = workload(version, rows, waiting, &dir);
                if round == 0 {
                    let (_, size) =
                        crate::native_host_storage::tree::snapshot(&dir.dir(), None, true).unwrap();
                    println!(
                        "rows={rows} version={version} waiting={waiting} initial_tree={size}B"
                    );
                }
                let lock = Mutex::new(state);
                commit_samples(&lock, groups.entry(group).or_default());
                assert_eq!(
                    serde_json::from_slice::<Value>(&dir.bytes()).unwrap()["schema_version"],
                    version
                );
                if version == 5 {
                    let state = lock.lock().unwrap();
                    assert_eq!(
                        state.stats_v2_store().unwrap().accounts["42"].draft.len(),
                        PLAYS + initial_drafts(rows)
                    );
                }
            }
        }
        for (group, samples) in groups {
            report(samples, group.min(5), rows, group == 6);
        }
    }
}

fn check_delta(dir: &Fixture, state: &mut AppState, command: impl FnOnce(&mut AppState)) {
    let folder = dir.dir().join("host-records");
    let entries = || {
        std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect::<BTreeSet<_>>()
    };
    let original = entries();
    state.native_storage.as_ref().unwrap().bytes_written.set(0);
    command(state);
    let expected = dir.bytes().len() as u64
        + entries()
            .difference(&original)
            .map(|p| p.metadata().unwrap().len())
            .sum::<u64>();
    assert_eq!(
        state.native_storage.as_ref().unwrap().bytes_written.get(),
        expected
    );
}

#[test]
fn stats_v2_reuses_confirmed_outbox_legacy_songs_and_other_uid_on_cut_and_add() {
    let dir = Fixture::new();
    let mut state = workload(5, 10000, true, &dir);
    begin(&mut state, "song", 20.);
    let parts = |state: &AppState| state.native_storage.as_ref().unwrap().parts.clone();
    let before = parts(&state);
    check_delta(&dir, &mut state, next);
    let cut = parts(&state);
    assert_eq!(before.user_sync, cut.user_sync);
    assert_eq!(before.accounts["43"], cut.accounts["43"]);
    let old = &before.accounts["42"];
    let now = &cut.accounts["42"];
    assert_eq!(old.window, now.window);
    assert_eq!(old.outbox, now.outbox);
    assert_ne!(old.pending, now.pending);
    assert_eq!(old.pending.len(), 16);
    assert_eq!(old.pending[..15], now.pending[..15]);
    assert_ne!(old.metadata, now.metadata);
    let mut item = seed().playlist.pop().unwrap();
    item.id = "new".into();
    check_delta(&dir, &mut state, |state| {
        run(
            state,
            AppStateRequest::AddItem {
                schema_version: 1,
                item,
                position: "tail".into(),
                requester_name: "Alice".into(),
                requester_user_id: Some(ALICE.into()),
                reset_av_delay: false,
                allow_repeat: true,
                now: 80.,
            },
        )
    });
    let add = parts(&state);
    assert_eq!(cut.accounts, add.accounts);
    assert_eq!(cut.user_sync["43"], add.user_sync["43"]);
    let old = &cut.user_sync["42"];
    let now = &add.user_sync["42"];
    assert_eq!(old.window, now.window);
    assert_eq!(old.pending, now.pending);
    assert_ne!(old.metadata, now.metadata);
    let data = state.data.as_ref().unwrap().native_checkpoint();
    let restored = state
        .native_storage
        .as_ref()
        .unwrap()
        .load()
        .unwrap()
        .unwrap();
    assert_eq!(restored.stats_v2, data.stats_v2);
    assert_eq!(restored.user_sync, data.user_sync);
}
