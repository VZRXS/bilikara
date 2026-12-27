// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

mod drain;
mod guards;
mod recovery;
mod revisions;
mod singers;
use super::*;
use crate::app_state::stats_v2::delivery::{Failure, Receipt};
use bilikara_rust::account_stats::Playback;
use schedule::Plan;

fn admitted(initial: AppStateSeed) -> AppState {
    let mut s = app(initial);
    s.admit_stats_fixture();
    s
}

fn singing() -> AppState {
    let mut s = admitted(seed());
    begin(&mut s, "song", 20.);
    s
}
const SINGER: &str = "11111111-0000-4000-8000-000000000001";
/// Somebody the cloud knows.
fn person(name: &str) -> Profile {
    Profile {
        display_name: name.into(),
        profile_rev: "1".into(),
        last_used_ms: 100,
        granted_ms: 1000,
        ..Default::default()
    }
}
fn image(s: &mut AppState, data: cloud::Image, now: u64) {
    let w = send(s, now);
    assert!(matches!(w.op, cloud::Op::Pull));
    s.stats_commit(&w, Ok(cloud::Reply::Image(Box::new(data))), now)
        .unwrap();
}
/// The first image, with Alice in it.
fn known(s: &mut AppState) {
    let people = BTreeMap::from([(SINGER.into(), person("Alice"))]);
    image(s, cloud::Image::fixture("1", people), 10);
}
fn deleting_v1(s: &AppState) -> bool {
    account(s).delivery.legacy.is_some()
}
/// Everything of v1 that belongs to an accepted deletion is gone.
fn v1_done(s: &mut AppState, now: u64) {
    let Plan::Legacy(i) = s.stats_plan(now).unwrap() else {
        panic!("expected the v1 deletion")
    };
    s.stats_legacy_gone(&i, None).unwrap();
}
fn account(s: &AppState) -> &Account {
    &s.stats_v2_store().unwrap().accounts["42"]
}

#[test]
fn upload_new_song_at_59s_cancels_old_deadline_and_uid_change_fences_reply() {
    let mut s = singing();
    s.stats_observe(Playback::Playing, 0).unwrap();
    end(&mut s, 60.);
    s.stats_observe(Playback::Idle, 1).unwrap();
    let timer = s.native().stats.idle.timer.unwrap();
    next(&mut s);
    begin(&mut s, "again", 70.);
    s.stats_observe(Playback::Playing, 59_001).unwrap();
    s.stats_tick(timer, Playback::Playing, 60_001).unwrap();
    assert!(account(&s).sealed.is_empty());
    let schedule::Plan::Send(w) = s.stats_plan(0).unwrap() else {
        panic!()
    };
    assert!(s.stats_current(&w));
    s.sync_runtime().unwrap().active = Some("43".into());
    assert!(!s.stats_current(&w));
    assert_eq!(
        s.stats_commit(&w, Err(cloud::Error::Retry(0)), 100),
        Err("stale_delivery")
    );
    assert_eq!(account(&s).delivery.failures, 0);
}

#[test]
fn upload_one_idle_seal_per_performance_including_unknown_and_archive_races() {
    let mut s = singing();
    s.stats_observe(Playback::Playing, 0).unwrap();
    end(&mut s, 60.);
    s.stats_observe(Playback::Idle, 1).unwrap();
    let timer = s.native().stats.idle.timer.unwrap();
    for (at, count) in [(60_000, 0), (60_001, 1), (120_001, 1)] {
        s.stats_tick(timer, Playback::Idle, at).unwrap();
        assert_eq!(account(&s).sealed.len(), count);
        assert_eq!(s.native().stats.fires, count);
    }
    let first = account(&s).sealed[0].clone();
    assert_eq!(first.events.len(), 1);
    assert!(account(&s).draft.is_empty());
    next(&mut s);
    begin(&mut s, "again", 80.);
    s.stats_observe(Playback::Playing, 120_002).unwrap();
    s.stats_observe(Playback::Idle, 120_003).unwrap();
    let second = s.native().stats.idle.timer.unwrap();
    s.stats_tick(second, Playback::Unknown, 180_003).unwrap();
    assert_eq!(s.native().stats.fires, 1);
    let checkpoint = serde_json::to_string(&s.data.as_ref().unwrap().native_checkpoint()).unwrap();
    assert!(!checkpoint.contains("awaiting_confirmation") && !checkpoint.contains("deadline_ms"));
    s.stats_observe(Playback::Idle, 180_004).unwrap();
    assert_eq!(s.native().stats.fires, 2);
    assert_eq!(account(&s).sealed, [first]);
    s.stats_tick(timer, Playback::Idle, 180_005).unwrap();
    assert_eq!(s.native().stats.fires, 2);
}

#[test]
fn upload_restart_retry_ack_and_epoch_do_not_duplicate_or_rebind() {
    let mut s = singing();
    end(&mut s, 60.);
    let old = account(&s).draft.values().next().unwrap().clone();
    let saved = s.data.as_ref().unwrap().native_checkpoint();
    let mut s = admitted(saved);
    s.stats_recover().unwrap();
    s.stats_recover().unwrap();
    let b = account(&s).sealed[0].clone();
    assert_eq!(b.events, std::slice::from_ref(&old));
    assert_eq!(b.epoch, "1");
    assert!(!b.body().to_string().contains(ALICE));
    s.stats_v2_change("42", 5, |a| {
        a.transient(100, 5000);
        assert!(a.delivery.retry_at >= 5100);
        assert_eq!(a.sealed, std::slice::from_ref(&b));
        let receipt = Receipt {
            receipt_rev: "1".into(),
            epoch: "1".into(),
            accepted: vec![old.event_id.clone()],
            duplicate: vec![],
            evicted: vec![],
        };
        assert!(a.ack(&b, &receipt, 80_000).is_ok());
        assert!(a.ack(&b, &receipt, 80_001).is_err());
        assert_eq!(a.awaiting_pull.len(), 1);
        assert_eq!(a.confirmed_plays, 0);
        // The ACK proves that this song reached the Worker. If the first image
        // of the next epoch has nothing of it, it was deleted there.
        a.epoch_fence();
        assert_eq!(a.awaiting_pull.len(), 1);
        cloud::Image::fixture("2", BTreeMap::new()).publish(a, 81_000)?;
        assert!(a.awaiting_pull.is_empty() && a.sealed.is_empty() && a.draft.is_empty());
        assert!(a.profiles.is_empty() && a.bindings.is_empty());
        Ok(())
    })
    .unwrap();
}

#[test]
fn upload_freeze_and_recover_job_without_resubmitting_erase() {
    let mut s = singing();
    let schedule::Plan::Send(prior) = s.stats_plan(10).unwrap() else {
        panic!()
    };
    s.stats_v2_change("42", 5, |a| {
        a.rev = Some("3".into());
        Ok(())
    })
    .unwrap();
    assert_eq!(
        s.stats_erase(5, "event", Some("song".into()), "2"),
        Err("revision_changed")
    );
    s.stats_erase(5, "account", None, "3").unwrap();
    assert!(!s.stats_current(&prior));
    let schedule::Plan::Send(w) = s.stats_plan(11).unwrap() else {
        panic!()
    };
    let cloud::Op::Erase(e) = &w.op else { panic!() };
    let mut job = delivery::Job {
        job_id: e.request_id.clone(),
        status: "running".into(),
        epoch: "2".into(),
        rev: "4".into(),
        removed: 0,
        last_error: None,
    };
    s.stats_commit(&w, Ok(cloud::Reply::Job(job.clone())), 12)
        .unwrap();
    assert!(account(&s).delivery.frozen());
    assert!(account(&s).epoch.is_none());
    assert!(account(&s).profiles.is_empty());
    assert_eq!(s.stats_manual(5), Err("erase_pending"));
    v1_done(&mut s, 12);
    assert!(matches!(
        s.stats_plan(13).unwrap(),
        schedule::Plan::Wait(Some(_))
    ));
    let mut now = 12;
    let step = |s: &mut AppState, now: &mut u64, delay: u64, job: &delivery::Job| {
        *now += delay;
        assert!(matches!(
            s.stats_plan(*now - 1).unwrap(),
            schedule::Plan::Wait(Some(1))
        ));
        let w = send(s, *now);
        assert!(matches!(&w.op,cloud::Op::Step(id) if id==&job.job_id));
        s.stats_commit(&w, Ok(cloud::Reply::Job(job.clone())), *now)
            .unwrap();
    };
    let removed = |s: &AppState| {
        let mut v = json!({});
        s.stats_settings(&mut v).unwrap();
        v["stats_v2"]["deletion"]["removed"].clone()
    };
    let saved = s.stats_v2_store().unwrap().revision;
    // 100 songs a step. The progress is shown, and only the end is saved.
    for _ in 0..100 {
        job.removed += 100;
        step(&mut s, &mut now, 1500, &job);
    }
    assert_eq!(removed(&s), 10_000);
    assert_eq!(s.stats_v2_store().unwrap().revision, saved);
    // Without progress it slows down, and with progress it goes on as before.
    for _ in 0..40 {
        step(&mut s, &mut now, 1500, &job);
    }
    step(&mut s, &mut now, 15_000, &job);
    job.removed += 1;
    step(&mut s, &mut now, 15_000, &job);
    step(&mut s, &mut now, 1500, &job);
    // Somebody else's job, or one with a new epoch, is no progress.
    for wrong in [
        delivery::Job {
            job_id: user_sync::id().unwrap(),
            ..job.clone()
        },
        delivery::Job {
            epoch: "3".into(),
            ..job.clone()
        },
    ] {
        now += 100_000;
        let w = send(&mut s, now);
        assert_eq!(
            s.stats_commit(&w, Ok(cloud::Reply::Job(wrong)), now),
            Err("invalid_job")
        );
    }
    now += 100_000;
    let schedule::Plan::Send(w) = s.stats_plan(now).unwrap() else {
        panic!()
    };
    assert!(matches!(&w.op,cloud::Op::Step(id) if id==&job.job_id));
    job.status = "done".into();
    s.stats_commit(&w, Ok(cloud::Reply::Job(job)), now + 1)
        .unwrap();
    assert!(account(&s).epoch.is_none());
    assert!(account(&s).delivery.removing.is_empty());
    let schedule::Plan::Send(w) = s.stats_plan(now + 2).unwrap() else {
        panic!()
    };
    assert!(matches!(w.op, cloud::Op::Pull));
}

fn remote_profiles(n: usize) -> BTreeMap<String, Profile> {
    (1..=n)
        .map(|i| {
            (
                format!("11111111-0000-4000-8000-{i:012}"),
                person(&format!("P{i}")),
            )
        })
        .collect()
}

fn drive(s: &mut AppState, client: &cloud::Transport, now: u64) {
    for _ in 0..16 {
        match s.stats_plan(now).unwrap() {
            schedule::Plan::Send(w) => {
                let response = w.send(client, || s.stats_current(&w));
                if let Err(e) = &response {
                    eprintln!("fixture response {e:?}");
                }
                s.stats_commit(&w, response, now).unwrap();
            }
            schedule::Plan::Legacy(i) => s.stats_legacy_gone(&i, None).unwrap(),
            schedule::Plan::Wait(Some(0)) => continue,
            schedule::Plan::Wait(_) => return,
        }
    }
    panic!("unexpected sync loop");
}

#[test]
#[ignore = "tests/account_stats_v2.delivery.mjs provides an isolated loopback Worker"]
fn worker_loopback() {
    let port = std::env::var("BILIKARA_TEST_STATS_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let client = cloud::Transport::new(Default::default()).unwrap();
    let root = format!("http://127.0.0.1:{port}");
    let mut unsupported = app(seed());
    unsupported.sync_runtime().unwrap().root = root.clone();
    unsupported.sync_runtime().unwrap().active = Some("46".into());
    drive(&mut unsupported, &client, 1);
    assert!(!unsupported.stats_enabled());
    let mut legacy = AppState::default();
    assert!(legacy.initialize_once(seed()).error().is_none());
    legacy.sync_runtime().unwrap().root = root.clone();
    legacy
        .sync_runtime()
        .unwrap()
        .login(Some("47".into()), "pending");
    legacy.admit_stats_fixture();
    drive(&mut legacy, &client, 1);
    assert!(!legacy.stats_enabled());
    loopback_limits(&client, &root);
    let mut oversized = admitted(seed());
    let sync = oversized.sync_runtime().unwrap();
    sync.root = root.clone();
    sync.active = Some("49".into());
    oversized.admit_stats_fixture();
    let request = send(&mut oversized, 10);
    assert!(matches!(
        request.send(&client, || false),
        Err(cloud::Error::Stale)
    ));
    assert!(matches!(
        request.send(&client, || true),
        Err(cloud::Error::Invalid)
    ));
    drain::loopback(&client, &root);
    singers::loopback(&client);
    singers::clocks(&client);

    let dir = Fixture::new();
    let mut s = open(&dir, seed());
    login(&mut s);
    begin(&mut s, "song", 20.);
    s.sync_runtime().unwrap().root = root.clone();
    s.admit_stats_fixture();
    end(&mut s, 60.);
    s.stats_recover().unwrap();
    let batch = account(&s).sealed[0].clone();
    drive(&mut s, &client, 100_000);
    assert_eq!(account(&s).sealed, std::slice::from_ref(&batch));
    assert_eq!(account(&s).delivery.failures, 1);
    let retry = account(&s).delivery.retry_at;
    assert!(retry > 100_000);
    drive(&mut s, &client, retry - 1);
    assert_eq!(account(&s).sealed, std::slice::from_ref(&batch));
    drop(s);
    let mut s = open(&dir, seed());
    login(&mut s);
    s.sync_runtime().unwrap().root = root.clone();
    s.admit_stats_fixture();
    drive(&mut s, &client, retry);
    assert_eq!(account(&s).confirmed_plays, 1);
    assert_eq!(account(&s).confirmed.len(), 1);
    assert!(account(&s).sealed.is_empty() && account(&s).awaiting_pull.is_empty());
    let mut settings = json!({});
    s.stats_settings(&mut settings).unwrap();
    let p = &settings["stats_v2"]["profiles"][0];
    let rename = json!({"confirmed":true,"display_name":"Renamed","profile":p["handle"],"expected_access_revision":settings["access_revision"],"expected_profile_rev":p["profile_rev"]});
    s.stats_manage(5, "stats_rename", &rename, 100_000).unwrap();
    drive(&mut s, &client, retry + 2000);
    assert_eq!(
        account(&s).profiles[&batch.events[0].singer_id].display_name,
        "Renamed"
    );
    assert_eq!(account(&s).confirmed_plays, 1);
    assert!(s.stats_manage(5, "stats_rename", &rename, 100_001).is_err());
    // A second Host takes a snapshot, then erases this exact event while
    // the first Host is offline with another sealed batch in the old epoch.
    let mut other = app(seed());
    other.sync_runtime().unwrap().root = root;
    other.admit_stats_fixture();
    drive(&mut other, &client, retry);
    let event = batch.events[0].event_id.clone();
    assert_eq!(account(&other).confirmed, account(&s).confirmed);
    let rev = account(&other).rev.clone().unwrap();
    other.stats_erase(5, "event", Some(event), &rev).unwrap();
    drive(&mut other, &client, retry + 1);
    assert_eq!(account(&other).confirmed_plays, 0);
    assert_eq!(account(&other).epoch.as_deref(), Some("2"));
    s.stats_v2_change("42", 5, |a| {
        let mut e = batch.events[0].clone();
        e.event_id = user_sync::id().unwrap();
        a.draft.insert(e.event_id.clone(), e);
        a.seal()
    })
    .unwrap();
    let offline = account(&s).sealed[0].clone();
    drive(&mut s, &client, retry + 5000);
    drive(&mut s, &client, retry + 8000);
    // Deleting one song of a singer keeps what this Host had not sent yet.
    let a = account(&s);
    assert_eq!(a.epoch.as_deref(), Some("2"));
    assert_eq!(a.confirmed_plays, 1);
    assert!(a.confirmed.contains_key(&offline.events[0].event_id));
    assert!(a.sealed.is_empty() && a.awaiting_pull.is_empty());
    assert_eq!(a.delivery.dropped, 0);
    s.stats_manual(5).unwrap();
    drive(&mut s, &client, retry + 10_000);
    assert!(matches!(
        s.stats_plan(retry + 86400000).unwrap(),
        schedule::Plan::Wait(None)
    ));
}

/// The next request. Some steps only save a decision and ask to come back.
fn send(s: &mut AppState, now: u64) -> Box<cloud::Work> {
    for _ in 0..4 {
        match s.stats_plan(now).unwrap() {
            Plan::Send(w) => return w,
            Plan::Wait(Some(0)) => {}
            _ => break,
        }
    }
    panic!("expected request")
}

fn pulled(s: &mut AppState) {
    let w = send(s, 0);
    assert!(matches!(w.op, cloud::Op::Pull));
    s.stats_commit(
        &w,
        Ok(cloud::Reply::Image(Box::new(cloud::Image::fixture(
            "1",
            Default::default(),
        )))),
        10,
    )
    .unwrap();
}

#[test]
fn legacy_does_not_attach_or_pull_and_empty_idle_never_polls() {
    let mut legacy = AppState::default();
    assert!(legacy.initialize_once(seed()).error().is_none());
    let u = legacy.sync_runtime().unwrap();
    u.root = "https://fixture.invalid".into();
    u.login(Some("42".into()), "pending");
    legacy.admit_stats_fixture();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    legacy.stats_attach(tx.clone(), tx);
    assert!(legacy.native().stats.upload.is_none());
    assert!(rx.try_recv().is_err());
    assert!(matches!(
        legacy.stats_plan(1).unwrap(),
        schedule::Plan::Wait(None)
    ));
    assert!(legacy.stats_v2_store().is_none());
    let mut s = singing();
    pulled(&mut s);
    s.stats_observe(Playback::Playing, 0).unwrap();
    s.stats_observe(Playback::Idle, 1).unwrap();
    let timer = s.native().stats.idle.timer.unwrap();
    s.stats_tick(timer, Playback::Idle, 60_001).unwrap();
    for now in [60_002, 900_011, 86400000] {
        assert!(matches!(
            s.stats_plan(now).unwrap(),
            schedule::Plan::Wait(None)
        ));
    }
    s.stats_refresh(5, 900_009).unwrap();
    assert!(matches!(
        s.stats_plan(900_009).unwrap(),
        schedule::Plan::Wait(None)
    ));
    s.stats_refresh(5, 900_010).unwrap();
    assert!(matches!(send(&mut s, 900_010).op, cloud::Op::Pull));
}

#[test]
fn publish_failure_never_authorizes_a_merge_and_restart_recovers_the_exact_envelope() {
    let dir = Fixture::new();
    let mut s = open(&dir, seed());
    login(&mut s);
    s.admit_stats_fixture();
    pulled(&mut s);
    begin(&mut s, "song", 20.);
    end(&mut s, 60.);
    let before = dir.bytes();
    s.native_storage.as_mut().unwrap().fault =
        Some(crate::native_host_storage::upgrade::Fault::Publish);
    assert!(s.stats_recover().is_err());
    assert_eq!(dir.bytes(), before);
    assert!(matches!(
        s.stats_plan(200).unwrap(),
        schedule::Plan::Wait(None)
    ));
    assert_eq!(account(&s).draft.len(), 1);
    s.native_storage.as_mut().unwrap().fault = None;
    s.stats_recover().unwrap();
    let w = send(&mut s, 201);
    let cloud::Op::Merge(first) = &w.op else {
        panic!()
    };
    drop(s);
    let mut s = open(&dir, seed());
    login(&mut s);
    s.admit_stats_fixture();
    assert_eq!(account(&s).sealed, std::slice::from_ref(first));
    pulled(&mut s);
    assert!(matches!(send(&mut s,202).op,cloud::Op::Merge(ref b) if b==first));
}

#[test]
fn bounded_backoff_and_spaced_outbox_after_a_night_offline() {
    let mut s = singing();
    end(&mut s, 60.);
    known(&mut s);
    s.stats_v2_change("42", 5, |a| {
        let template = a.draft.values().next().unwrap().clone();
        for _ in 0..40 {
            let mut d = template.clone();
            let id = user_sync::id().unwrap();
            d.event_id = id.clone();
            a.draft.insert(id, d);
        }
        a.seal()
    })
    .unwrap();
    assert_eq!(
        account(&s)
            .sealed
            .iter()
            .map(|b| b.events.len())
            .collect::<Vec<_>>(),
        [18, 18, 5]
    );
    let first = account(&s).sealed[0].clone();
    let mut now = 100_000;
    for attempt in 1..=16 {
        let w = send(&mut s, now);
        assert!(matches!(&w.op,cloud::Op::Merge(b) if b==&first));
        s.stats_commit(&w, Err(cloud::Error::Retry(0)), now)
            .unwrap();
        let delay = account(&s).delivery.retry_at - now;
        assert_eq!(delay, (1000u64 << attempt).min(3_600_000));
        assert!(matches!(
            s.stats_plan(now + delay - 1).unwrap(),
            schedule::Plan::Wait(Some(1))
        ));
        now += delay;
    }
    now += 86400000;
    let w = send(&mut s, now);
    s.stats_commit(&w, Err(cloud::Error::Reject(Failure::EventConflict)), now)
        .unwrap();
    assert_eq!(account(&s).sealed.len(), 4);
    assert!(matches!(
        s.stats_plan(now).unwrap(),
        schedule::Plan::Wait(Some(2000))
    ));
    assert!(matches!(send(&mut s,now+2000).op,cloud::Op::Merge(b) if b.batch_id!=first.batch_id));
}

#[test]
fn room_close_and_expired_timer_cannot_seal_twice() {
    let mut s = singing();
    s.stats_observe(Playback::Playing, 0).unwrap();
    end(&mut s, 60.);
    s.stats_observe(Playback::Idle, 1).unwrap();
    let timer = s.native().stats.idle.timer.unwrap();
    run(
        &mut s,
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
    assert_eq!(account(&s).sealed.len(), 1);
    let first = account(&s).sealed.clone();
    s.stats_tick(timer, Playback::Idle, 60001).unwrap();
    s.stats_manual(5).unwrap();
    assert_eq!(account(&s).sealed, first);
    assert!(account(&s).draft.is_empty());
}

#[test]
fn blocked_job_without_readable_progress_keeps_the_fence() {
    let mut s = singing();
    pulled(&mut s);
    s.stats_erase(5, "account", None, "8").unwrap();
    let w = send(&mut s, 10);
    let cloud::Op::Erase(e) = &w.op else { panic!() };
    s.stats_commit(&w, Ok(cloud::Reply::Blocked(e.request_id.clone())), 11)
        .unwrap();
    let mut settings = json!({});
    s.stats_settings(&mut settings).unwrap();
    assert_eq!(settings["stats_v2"]["status"], "blocked");
    assert_eq!(
        s.native_snapshot(true).unwrap()["user_sync"]["stats_v2_status"],
        "blocked"
    );
    assert!(settings["stats_v2"]["deletion"]["removed"].is_null());
    assert!(matches!(
        s.stats_plan(86400000).unwrap(),
        schedule::Plan::Wait(None)
    ));
    assert!(
        !s.stats_context(bilikara_rust::account_stats::Viewer::Host)
            .unwrap()
            .access
            .account_ready
    );
}

#[test]
fn the_steps_of_a_job_do_not_shorten_retrying_or_retry_after() {
    let mut s = singing();
    pulled(&mut s);
    s.stats_erase(5, "account", None, "8").unwrap();
    let erase = send(&mut s, 10);
    let cloud::Op::Erase(e) = &erase.op else {
        panic!()
    };
    let mut job = delivery::Job {
        job_id: e.request_id.clone(),
        status: "retrying".into(),
        epoch: "2".into(),
        rev: "9".into(),
        removed: 0,
        last_error: None,
    };
    s.stats_commit(&erase, Ok(cloud::Reply::Job(job.clone())), 11)
        .unwrap();
    v1_done(&mut s, 11);
    assert!(matches!(
        s.stats_plan(15_010).unwrap(),
        schedule::Plan::Wait(Some(1))
    ));
    let mut now = 11;
    for delay in [15_000, 15_000, 15_000, 15_000, 60_000] {
        now += delay;
        assert!(matches!(
            s.stats_plan(now - 1).unwrap(),
            schedule::Plan::Wait(Some(1))
        ));
        let w = send(&mut s, now);
        assert!(matches!(&w.op, cloud::Op::Step(id) if id == &job.job_id));
        s.stats_commit(&w, Ok(cloud::Reply::Job(job.clone())), now)
            .unwrap();
    }
    now += 60_000;
    let w = send(&mut s, now);
    s.stats_commit(&w, Err(cloud::Error::RateLimited(90_000)), now)
        .unwrap();
    now += 90_000;
    assert!(matches!(
        s.stats_plan(now - 1).unwrap(),
        schedule::Plan::Wait(Some(1))
    ));
    let w = send(&mut s, now);
    assert!(matches!(&w.op, cloud::Op::Step(id) if id == &job.job_id));
    job.status = "running".into();
    s.stats_commit(&w, Ok(cloud::Reply::Job(job)), now).unwrap();
    assert_eq!(account(&s).delivery.failures, 0);
    assert!(matches!(
        s.stats_plan(now + 1499).unwrap(),
        schedule::Plan::Wait(Some(1))
    ));
}

fn host_status(s: &AppState) -> Value {
    s.native_snapshot(true).unwrap()["user_sync"]["status"].clone()
}

#[test]
fn host_only_sync_status_tracks_deletion_and_account_availability() {
    let check = |s: &AppState, status: &str| {
        let mut settings = json!({});
        s.stats_settings(&mut settings).unwrap();
        let host = s.native_snapshot(true).unwrap();
        assert_eq!(host["user_sync"]["stats_v2_status"], status);
        assert_eq!(settings["stats_v2"]["status"], status);
        assert!(s.native_snapshot(false).unwrap().get("user_sync").is_none());
    };
    // A library in the older format says nothing. An upgraded one names the
    // reason why its records wait.
    let of = |upgraded: bool, root: &str| {
        let mut initial = seed();
        initial.stats_v2 = upgraded.then(Default::default);
        initial.user_sync.active = Some("42".into());
        initial.user_sync.root = root.into();
        let mut s = AppState::default();
        assert!(s.initialize_once(initial).error().is_none());
        s.native_snapshot(true).unwrap()["user_sync"]["stats_v2_status"].take()
    };
    let root = "https://fixture.invalid";
    assert_eq!(of(true, root), "unsupported");
    assert_eq!(of(false, root), Value::Null);
    assert_eq!(of(true, ""), Value::Null);
    let mut s = singing();
    pulled(&mut s);
    check(&s, "ready");
    s.stats_v2_change("42", 5, |a| {
        a.delivery.failures = 1;
        Ok(())
    })
    .unwrap();
    check(&s, "offline");
    s.stats_v2_change("42", 5, |a| {
        a.delivery.unavailable = true;
        Ok(())
    })
    .unwrap();
    check(&s, "unavailable");
    let expire = |s: &mut AppState, expired: bool| {
        s.sync_change(|sync| {
            sync.login_expired = expired;
            Ok(())
        })
        .unwrap()
    };
    // The account is still known, and scanning again brings it back.
    expire(&mut s, true);
    check(&s, "expired");
    assert_eq!(host_status(&s), "signedOut");
    assert_eq!(s.stats_capability(true).unwrap()["account"], false);
    expire(&mut s, false);
    check(&s, "unavailable");
    s.sync_change(|sync| {
        sync.login(None, "signedOut");
        Ok(())
    })
    .unwrap();
    let state = s.native_snapshot(true).unwrap();
    assert_eq!(state["user_sync"]["status"], "signedOut");
    assert_eq!(state["user_sync"]["stats_v2_status"], "unavailable");
}

#[test]
fn host_state_carries_the_deletions_of_both_services() {
    let deleting = |mut s: AppState| {
        s.sync_change(|sync| {
            sync.begin_delete("");
            Ok(())
        })
        .unwrap();
        s.native_snapshot(true).unwrap()["user_sync"].clone()
    };
    let mut s = singing();
    pulled(&mut s);
    s.stats_erase(5, "account", None, "8").unwrap();
    let on = deleting(s);
    assert_eq!(on["delete_id"], 1);
    assert_eq!(on["delete_state"], "pending");
    assert!(on["unsent_songs"].is_u64());
    assert_eq!(on["stats_v2_status"], "deleting");
    let off = deleting(app(seed()));
    assert_eq!(off["delete_id"], 1);
    assert_eq!(off["delete_state"], "pending");
    assert!(off["unsent_songs"].is_u64());
    assert_eq!(off["stats_v2_status"], "unsupported");
}

#[test]
fn rate_limit_outlives_the_transport_backoff_cap_and_restart() {
    let mut s = singing();
    let w = send(&mut s, 0);
    s.stats_commit(&w, Err(cloud::Error::RateLimited(7_200_000)), 10)
        .unwrap();
    let mut s = admitted(s.data.as_ref().unwrap().native_checkpoint());
    assert!(matches!(
        s.stats_plan(7_200_009).unwrap(),
        schedule::Plan::Wait(Some(1))
    ));
    let w = send(&mut s, 7_200_010);
    s.stats_commit(&w, Err(cloud::Error::ServiceBusy(7_200_000)), 7_200_011)
        .unwrap();
    assert!(matches!(
        s.stats_plan(7_200_011).unwrap(),
        schedule::Plan::Wait(Some(3_600_000))
    ));
}

#[test]
fn v1_only_root_does_not_attach_probe_or_change_the_stored_account() {
    let mut s = app(seed());
    let before = s.stats_v2_store().unwrap().clone();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    s.stats_attach(tx.clone(), tx.clone());
    assert!(s.native().stats.upload.is_none());
    assert!(rx.try_recv().is_err());
    assert!(s.stats_manual(5).is_err());
    assert!(matches!(
        s.stats_plan(0).unwrap(),
        schedule::Plan::Wait(None)
    ));
    assert_eq!(s.stats_v2_store().unwrap(), &before);

    s.admit_stats_fixture();
    s.stats_attach(tx.clone(), tx);
    assert_eq!(rx.try_recv(), Ok(()));
    let work = send(&mut s, 1);
    assert!(s.stats_current(&work));
    s.sync_runtime().unwrap().root = "https://legacy.invalid".into();
    assert!(!s.stats_enabled());
    assert!(!s.stats_current(&work));
    assert!(s.stats_capability(true).is_err());
    assert!(matches!(
        s.stats_plan(2).unwrap(),
        schedule::Plan::Wait(None)
    ));
}

fn loopback_limits(client: &cloud::Transport, root: &str) {
    let fixture = |uid: &str| {
        let mut s = app(seed());
        let sync = s.sync_runtime().unwrap();
        sync.root = root.into();
        sync.active = Some(uid.into());
        s.admit_stats_fixture();
        s.stats_v2_change(uid, 5, |a| {
            a.epoch = Some("1".into());
            Ok(())
        })
        .unwrap();
        s
    };
    // The Worker has 200 singers. The song of the next one waits here.
    let mut s = fixture("43");
    begin(&mut s, "song", 20.);
    end(&mut s, 60.);
    s.stats_recover().unwrap();
    drive(&mut s, client, 100_000);
    let a = &s.stats_v2_store().unwrap().accounts["43"];
    assert_eq!(a.profiles.len(), PROFILE_LIMIT + 1);
    assert_eq!((a.sealed.len(), a.confirmed_plays), (1, 0));
    assert_eq!(a.delivery.issue, Some(Failure::ProfileCapacity));
    let mut value = json!({});
    s.stats_settings(&mut value).unwrap();
    assert_eq!(value["stats_v2"]["pending"], 1);
    assert_eq!(value["stats_v2"]["issue"], "profile_capacity");
    drive(&mut s, client, 86_400_000);
    assert!(matches!(
        s.stats_plan(86_400_001).unwrap(),
        Plan::Wait(None)
    ));
    let mut s = fixture("45");
    drive(&mut s, client, 100);
    let d = &s.stats_v2_store().unwrap().accounts["45"].delivery;
    assert_eq!(d.issue, Some(Failure::RateLimited));
    assert_eq!(d.retry_at, 60_100);
    drive(&mut s, client, 60_099);
    drive(&mut s, client, 60_100);
    assert_eq!(
        s.stats_v2_store().unwrap().accounts["45"].last_pull_ms,
        Some(60_100)
    );
    // Only the initial image, with no work armed for the following night.
    drive(&mut s, client, 86_400_000);
}
