// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The window before the deletion of a singer: songs of the others go first.
use super::*;
use cloud::{Error, Image, Op, Reply};
use delivery::Job;
use schedule::Plan;

const OTHER: &str = "11111111-0000-4000-8000-000000000002";

/// One song of Alice and `n` songs of Bob wait. The cloud knows both.
fn setup(s: &mut AppState, n: usize) {
    let people = [(SINGER, "Alice"), (OTHER, "Bob")];
    let people = people.map(|(id, name)| (id.to_owned(), person(name)));
    image(s, Image::fixture("1", people.into()), 10);
    begin(s, "song", 20.);
    end(s, 60.);
    s.stats_v2_change("42", 5, |a| {
        let mut e = a.draft.values().next().unwrap().clone();
        assert_eq!(e.singer_id, SINGER);
        e.sung_by(OTHER);
        for _ in 0..n {
            e.event_id = user_sync::id().unwrap();
            a.draft.insert(e.event_id.clone(), e.clone());
        }
        Ok(())
    })
    .unwrap();
}
fn snapshot(s: &AppState, epoch: &str) -> Reply {
    let mut people = account(s).profiles.clone();
    people.retain(|_, p| !p.local());
    Reply::Image(Box::new(Image::fixture(epoch, people)))
}
fn ack(b: &Batch) -> Reply {
    Reply::Ack(Receipt {
        epoch: b.epoch.clone(),
        receipt_rev: "8".into(),
        accepted: b.events.iter().map(|e| e.event_id.clone()).collect(),
        duplicate: vec![],
        evicted: vec![],
    })
}
fn done(e: &delivery::Erase) -> Reply {
    Reply::Job(Job {
        job_id: e.request_id.clone(),
        epoch: "2".into(),
        rev: "9".into(),
        status: "done".into(),
        removed: 1,
        last_error: None,
    })
}
fn settings(s: &AppState) -> Value {
    let mut v = json!({});
    s.stats_settings(&mut v).unwrap();
    v["stats_v2"].take()
}
fn delete_alice(s: &mut AppState) {
    s.stats_erase(5, "profile", Some(SINGER.into()), "8")
        .unwrap();
}
fn first_merge(s: &mut AppState) -> Box<cloud::Work> {
    delete_alice(s);
    let w = send(s, 100);
    let Op::Merge(b) = &w.op else { panic!() };
    assert!(b.events.iter().all(|e| e.singer_id == OTHER));
    w
}
fn complete(s: &mut AppState, now: u64) {
    if account(s).draining() {
        assert!(matches!(s.stats_plan(now), Ok(Plan::Wait(Some(0)))));
    }
    let w = send(s, now);
    let Op::Erase(e) = &w.op else { panic!() };
    assert_eq!(e.key.as_deref(), Some(SINGER));
    s.stats_commit(&w, Ok(done(e)), now).unwrap();
    v1_done(s, now);
    let w = send(s, now);
    assert!(matches!(w.op, Op::Pull));
    s.stats_commit(&w, Ok(snapshot(s, "2")), now).unwrap();
    let a = account(s);
    assert!(!a.profiles.contains_key(SINGER));
    assert!(a.unsent().all(|e| e.singer_id == OTHER));
    assert_eq!(a.delivery.dropped, 0);
}

#[test]
fn planning_checkpoint_failure_also_backs_off_without_relying_on_disk() {
    let dir = Fixture::new();
    let mut s = open(&dir, seed());
    login(&mut s);
    s.admit_stats_fixture();
    s.native_storage.as_mut().unwrap().fault =
        Some(crate::native_host_storage::upgrade::Fault::Publish);
    let mut now = 100;
    for delay in [2000, 4000, 8000, 16_000] {
        assert!(s.stats_plan(now).is_err());
        assert!(matches!(s.stats_plan(now+1),Ok(Plan::Wait(Some(t))) if t==delay-1));
        now += delay;
    }
    s.native_storage.as_mut().unwrap().fault = None;
    assert!(matches!(send(&mut s, now).op, Op::Pull));
}

#[test]
fn songs_of_the_others_are_acknowledged_before_a_singer_is_deleted() {
    let mut s = admitted(seed());
    setup(&mut s, 12);
    assert_eq!(settings(&s)["pending"], 13);
    delete_alice(&mut s);
    assert_eq!(settings(&s)["status"], "deleting");
    let mut sent = BTreeSet::new();
    let mut erased = false;
    for i in 0..10 {
        let now = 100_000 + i * 2100;
        let work = match s.stats_plan(now).unwrap() {
            Plan::Send(w) => w,
            Plan::Legacy(i) => {
                assert!(erased);
                s.stats_legacy_gone(&i, None).unwrap();
                continue;
            }
            Plan::Wait(None) => break,
            Plan::Wait(Some(_)) => continue,
        };
        let reply = match &work.op {
            Op::Pull => snapshot(&s, if erased { "2" } else { "1" }),
            Op::Merge(b) => {
                for e in &b.events {
                    assert_eq!(e.singer_id, OTHER);
                    assert!(sent.insert(e.event_id.clone()));
                }
                ack(b)
            }
            Op::Erase(e) => {
                assert_eq!(e.key.as_deref(), Some(SINGER));
                assert_eq!(sent.len(), 12);
                assert!(account(&s).awaiting_pull.is_empty());
                erased = true;
                done(e)
            }
            Op::Status(_) | Op::Step(_) => panic!(),
        };
        s.stats_commit(&work, Ok(reply), now).unwrap();
    }
    assert!(erased);
    assert_eq!(settings(&s)["pending"], 0);
    assert_eq!(settings(&s)["status"], "ready");
}

#[test]
fn throttle_and_service_failure_cannot_delay_deletion_or_bypass_retry_after() {
    for error in [
        Error::RateLimited(600_000),
        Error::ServiceBusy(300_000),
        Error::Retry(200_000),
    ] {
        let mut s = admitted(seed());
        setup(&mut s, 12);
        let w = first_merge(&mut s);
        s.stats_commit(&w, Err(error), 101).unwrap();
        assert!(matches!(
            s.stats_plan_at(102, 120099),
            Ok(Plan::Wait(Some(1)))
        ));
        complete(&mut s, 120100);
        // Bob's songs were in time for nothing, so they go in the new epoch.
        let w = send(&mut s, 122_101);
        assert!(matches!(&w.op, Op::Merge(b) if b.events.len() == 12 && b.epoch == "2"));
    }
}

#[test]
fn a_refused_deletion_ends_and_everything_stays() {
    let mut s = admitted(seed());
    setup(&mut s, 0);
    delete_alice(&mut s);
    assert!(matches!(s.stats_plan(100), Ok(Plan::Send(_))));
    let w = send(&mut s, 100);
    s.stats_commit(&w, Err(Error::Reject(Failure::InvalidRecord)), 101)
        .unwrap();
    assert_eq!(settings(&s)["erase_rejected"], true);
    assert!(account(&s).delivery.legacy.is_none());
    let pull = send(&mut s, 102);
    s.stats_commit(&pull, Ok(snapshot(&s, "1")), 102).unwrap();
    assert!(account(&s).profiles.contains_key(SINGER));
    assert_eq!(settings(&s)["pending"], 1);
    delete_alice(&mut s);
    complete(&mut s, 103);
    assert_eq!(settings(&s)["erase_rejected"], false);
}

// A previous failure must not consume the whole new budget.
fn after_backoff(offline: bool, restart: bool) {
    let mut s = admitted(seed());
    setup(&mut s, 12);
    s.stats_v2_change("42", 5, |a| {
        a.delivery.failures = 9;
        a.transient(99, 0);
        Ok(())
    })
    .unwrap();
    assert!(matches!(s.stats_plan(100), Ok(Plan::Wait(Some(1_023_999)))));
    delete_alice(&mut s);
    s.stats_arm_drain(100);
    let mut now = 102;
    if restart {
        // A new long failure after confirmation also survives on disk.
        s.stats_v2_change("42", 5, |a| {
            a.transient(101, 600_000);
            Ok(())
        })
        .unwrap();
        s = admitted(s.data.as_ref().unwrap().native_checkpoint());
        let pull = send(&mut s, now);
        s.stats_commit(&pull, Ok(snapshot(&s, "1")), now).unwrap();
    }
    let mut merge = send(&mut s, now);
    if offline {
        s.stats_commit(&merge, Err(Error::Offline), now).unwrap();
        assert!(matches!(s.stats_plan(now + 1), Ok(Plan::Wait(Some(1999)))));
        now += 900_000;
        let pull = send(&mut s, now);
        s.stats_commit(&pull, Ok(snapshot(&s, "1")), now).unwrap();
        merge = send(&mut s, now);
    }
    let Op::Merge(b) = &merge.op else { panic!() };
    assert_eq!(b.events.len(), 12);
    assert!(b.events.iter().all(|e| e.singer_id == OTHER));
    s.stats_commit(&merge, Ok(ack(b)), now + 2).unwrap();
    let pull = send(&mut s, now + 3);
    s.stats_commit(&pull, Ok(snapshot(&s, "1")), now + 3)
        .unwrap();
    complete(&mut s, now + 4);
    assert_eq!(account(&s).unsent().count(), 0);
}

#[test]
fn online_deletion_interrupts_old_backoff() {
    after_backoff(false, false);
}

#[test]
fn offline_deletion_interrupts_old_backoff_and_preserves_budget() {
    after_backoff(true, false);
}

#[test]
fn restart_with_pending_deletion_interrupts_old_backoff() {
    after_backoff(false, true);
}

#[test]
fn deletion_interrupts_local_failure_but_keeps_durable_and_volatile_rate_limits() {
    for (disk, limited) in [(true, false), (true, true), (false, true)] {
        let dir = Fixture::new();
        let mut s = open(&dir, seed());
        login(&mut s);
        s.admit_stats_fixture();
        setup(&mut s, 12);
        s.stats_manual(5).unwrap();
        let pull = send(&mut s, 100);
        if disk {
            s.native_storage.as_mut().unwrap().fault =
                Some(crate::native_host_storage::upgrade::Fault::Publish);
        }
        let error = if limited {
            Error::RateLimited(60_000)
        } else {
            Error::Retry(0)
        };
        assert_eq!(s.stats_commit(&pull, Err(error), 101).is_err(), disk);
        s.native_storage.as_mut().unwrap().fault = None;
        assert!(matches!(s.stats_plan(102),Ok(Plan::Wait(Some(t))) if t >= 1999));
        delete_alice(&mut s);
        s.stats_arm_drain(103);
        if !disk {
            drop(s);
            s = open(&dir, seed());
            login(&mut s);
            s.admit_stats_fixture();
        }
        let now = if limited {
            assert!(matches!(s.stats_plan(104), Ok(Plan::Wait(Some(59_997)))));
            60_101
        } else {
            104
        };
        assert!(matches!(send(&mut s, now).op, Op::Pull));
    }
}

#[test]
fn a_singer_the_cloud_never_got_is_gone_without_a_warning_or_a_new_epoch() {
    let mut s = admitted(seed());
    setup(&mut s, 0);
    delete_alice(&mut s);
    let erase = send(&mut s, 100);
    assert!(matches!(&erase.op,Op::Erase(e) if e.key.as_deref() == Some(SINGER)));
    s.stats_commit(&erase, Err(Error::Reject(Failure::NotFound)), 101)
        .unwrap();
    let a = account(&s);
    assert_eq!(a.epoch.as_deref(), Some("1"));
    assert_eq!(a.unsent().count(), 0);
    assert!(!a.profiles.contains_key(SINGER));
    assert_eq!(
        a.delivery.legacy.as_ref().unwrap().names,
        Some(BTreeSet::from(["Alice".to_owned()]))
    );
    assert_eq!(settings(&s)["erase_rejected"], false);
    v1_done(&mut s, 102);
    let pull = send(&mut s, 103);
    s.stats_commit(&pull, Ok(snapshot(&s, "1")), 104).unwrap();
    assert!(matches!(s.stats_plan(105), Ok(Plan::Wait(None))));
    assert_eq!(settings(&s)["status"], "ready");
}

#[test]
fn reconnect_resumes_remaining_budget_from_confirmation() {
    let mut s = admitted(seed());
    setup(&mut s, 1);
    delete_alice(&mut s);
    s.stats_arm_drain(100);
    let w = send(&mut s, 100_100);
    assert!(matches!(w.op, Op::Merge(_)));
    s.stats_commit(&w, Err(Error::Offline), 100_101).unwrap();
    assert!(matches!(s.stats_plan(100_102), Ok(Plan::Wait(Some(1999)))));
    let w = send(&mut s, 900_000);
    assert!(matches!(w.op, Op::Pull));
    s.stats_commit(&w, Err(Error::Retry(300_000)), 900_001)
        .unwrap();
    s.stats_arm_drain(901_000);
    complete(&mut s, 920_000);
}

#[test]
fn a_refused_batch_does_not_hold_up_the_deletion() {
    for (reason, left) in [
        (Failure::ProfileCapacity, 1),
        (Failure::RevisionChanged, 1),
        (Failure::InvalidEvent, 0),
    ] {
        let mut s = admitted(seed());
        setup(&mut s, 1);
        let w = first_merge(&mut s);
        s.stats_commit(&w, Err(Error::Reject(reason)), 102).unwrap();
        let dropped = account(&s).delivery.dropped;
        assert_eq!(dropped, 1 - left as u64);
        s.stats_v2_change("42", 5, |a| {
            a.delivery.dropped = 0;
            Ok(())
        })
        .unwrap();
        if left > 0 {
            let w = send(&mut s, 103);
            assert!(matches!(w.op, Op::Pull));
            s.stats_commit(&w, Ok(snapshot(&s, "1")), 103).unwrap();
        }
        complete(&mut s, 104);
        assert_eq!(account(&s).unsent().count(), left);
    }
}

#[test]
fn restarted_deletion_replays_only_the_same_other_envelope_after_reconnect() {
    let dir = Fixture::new();
    let start = || {
        let mut s = open(&dir, seed());
        login(&mut s);
        s.admit_stats_fixture();
        s
    };
    let mut s = start();
    setup(&mut s, 12);
    s.stats_recover().unwrap();
    let sent = first_merge(&mut s);
    let Op::Merge(first) = &sent.op else { panic!() };
    s.stats_commit(&sent, Err(Error::Retry(0)), 102).unwrap();
    drop(s);
    let mut s = start();
    assert_eq!(settings(&s)["status"], "deleting");
    let refresh = send(&mut s, 500_000);
    assert!(matches!(refresh.op, Op::Pull));
    s.stats_commit(&refresh, Err(Error::Offline), 500_001)
        .unwrap();
    let refresh = send(&mut s, 86_400_000);
    assert!(matches!(refresh.op, Op::Pull));
    s.stats_commit(&refresh, Ok(snapshot(&s, "1")), 86_400_001)
        .unwrap();
    let w = send(&mut s, 86_400_002);
    assert!(matches!(&w.op, Op::Merge(b) if b==first));
    let mut reply = ack(first);
    if let Reply::Ack(r) = &mut reply {
        r.duplicate = std::mem::take(&mut r.accepted);
    }
    s.stats_commit(&w, Ok(reply), 86_400_003).unwrap();
    assert_eq!(account(&s).awaiting_pull.len(), 1);
    let w = send(&mut s, 86_400_004);
    s.stats_commit(&w, Ok(snapshot(&s, "1")), 86_400_004)
        .unwrap();
    complete(&mut s, 86_400_005);
    assert!(matches!(s.stats_plan(99_000_000), Ok(Plan::Wait(None))));
}

#[test]
fn a_second_deletion_waits_until_both_halves_of_the_first_are_done() {
    let mut s = admitted(seed());
    setup(&mut s, 0);
    delete_alice(&mut s);
    s.stats_erase(5, "profile", Some(OTHER.into()), "8")
        .unwrap();
    let waiting = |s: &AppState| account(s).delivery.queue.len();
    assert_eq!(waiting(&s), 1);
    let w = send(&mut s, 100);
    let Op::Erase(e) = &w.op else { panic!() };
    s.stats_commit(&w, Ok(done(e)), 100).unwrap();
    let Plan::Legacy(i) = s.stats_plan(101).unwrap() else {
        panic!()
    };
    // The cloud goes on while v1 cannot be reached. The account stays hidden.
    s.stats_legacy_failed(&i, 101, 0);
    let w = send(&mut s, 102);
    s.stats_commit(&w, Ok(snapshot(&s, "2")), 102).unwrap();
    assert!(!matches!(s.stats_plan(103), Ok(Plan::Send(_))));
    assert_eq!(waiting(&s), 1);
    v1_done(&mut s, 2101);
    assert_eq!(settings(&s)["status"], "deleting");
    assert!(matches!(s.stats_plan(2102), Ok(Plan::Wait(Some(0)))));
    assert_eq!(waiting(&s), 0);
    let w = send(&mut s, 2102);
    assert!(matches!(&w.op, Op::Erase(e) if e.key.as_deref() == Some(OTHER) && e.epoch == "2"));
}

#[test]
fn only_a_singer_deletion_sends_songs_first() {
    for kind in ["profile", "account", "disable"] {
        let mut s = admitted(seed());
        setup(&mut s, 12);
        if kind == "disable" {
            delete_alice(&mut s);
            Arc::make_mut(
                s.sync_runtime()
                    .unwrap()
                    .accounts
                    .entry("42".into())
                    .or_default(),
            )
            .disable();
            assert!(matches!(s.stats_plan(100), Ok(Plan::Wait(None))));
            continue;
        }
        s.stats_erase(5, kind, (kind == "profile").then(|| SINGER.into()), "8")
            .unwrap();
        let w = send(&mut s, 101);
        if kind == "account" {
            assert!(matches!(&w.op,Op::Erase(e) if e.kind=="account"));
            assert_eq!(account(&s).draft.len(), 13);
        } else {
            let Op::Merge(b) = &w.op else { panic!() };
            assert_eq!(b.events.len(), 12);
            assert!(b.events.iter().all(|e| e.singer_id == OTHER));
            s.stats_commit(&w, Ok(ack(b)), 102).unwrap();
            let w = send(&mut s, 103);
            s.stats_commit(&w, Ok(snapshot(&s, "1")), 104).unwrap();
            complete(&mut s, 105);
        }
    }
}

#[test]
fn a_deletion_interrupts_old_failures_only_once() {
    let mut s = admitted(seed());
    setup(&mut s, 12);
    s.stats_v2_change("42", 5, |a| {
        a.transient(99, 600_000);
        Ok(())
    })
    .unwrap();
    delete_alice(&mut s);
    s.stats_arm_drain(100);
    let w = send(&mut s, 101);
    assert!(matches!(&w.op,Op::Merge(b) if b.events.len()==12));
    s.stats_commit(&w, Err(Error::Retry(0)), 102).unwrap();
    s.stats_arm_drain(103);
    assert!(matches!(s.stats_plan(103), Ok(Plan::Wait(Some(1999)))));
}

#[test]
fn a_song_finished_during_the_deletion_does_not_extend_it_and_is_sent_afterwards() {
    let mut s = admitted(seed());
    setup(&mut s, 12);
    next(&mut s);
    begin(&mut s, "again", 80.);
    delete_alice(&mut s);
    end(&mut s, 130.);
    s.stats_recover().unwrap();
    let a = account(&s);
    let late = a.draft.values().find(|e| e.singer_id == OTHER).unwrap();
    let late = late.event_id.clone();
    assert_eq!(a.sealed.len(), 1);
    let merge = send(&mut s, 102);
    let Op::Merge(b) = &merge.op else { panic!() };
    assert_eq!(b.events.len(), 12);
    assert!(b.events.iter().all(|e| e.event_id != late));
    s.stats_commit(&merge, Ok(ack(b)), 103).unwrap();
    let pull = send(&mut s, 104);
    s.stats_commit(&pull, Ok(snapshot(&s, "1")), 105).unwrap();
    complete(&mut s, 106);
    let w = send(&mut s, 9000);
    let Op::Merge(b) = &w.op else { panic!() };
    assert_eq!(
        b.events.iter().map(|e| &e.event_id).collect::<Vec<_>>(),
        [&late]
    );
    assert_eq!(b.epoch, "2");
}

#[test]
fn erase_after_failed_final_pull_uses_latest_receipt_revision() {
    let mut s = admitted(seed());
    setup(&mut s, 12);
    let merge = first_merge(&mut s);
    let Op::Merge(b) = &merge.op else { panic!() };
    let Reply::Ack(mut receipt) = ack(b) else {
        unreachable!()
    };
    receipt.receipt_rev = "10".into(); // numerically ahead of image rev 8
    s.stats_commit(&merge, Ok(Reply::Ack(receipt)), 102)
        .unwrap();
    let pull = send(&mut s, 103);
    assert!(matches!(pull.op, Op::Pull));
    s.stats_commit(&pull, Err(Error::Retry(600_000)), 104)
        .unwrap();
    assert!(matches!(s.stats_plan(120100), Ok(Plan::Wait(Some(0)))));
    let erase = send(&mut s, 120101);
    let Op::Erase(e) = &erase.op else { panic!() };
    assert_eq!(e.expected_rev, "10");
    assert_eq!(e.key.as_deref(), Some(SINGER));
    let Reply::Job(mut job) = done(e) else {
        unreachable!()
    };
    job.rev = "11".into();
    s.stats_commit(&erase, Ok(Reply::Job(job)), 120102).unwrap();
    v1_done(&mut s, 120102);
    assert!(matches!(send(&mut s, 120103).op, Op::Pull));
}

#[test]
fn only_the_playing_song_of_the_deleted_singer_is_not_counted() {
    for (playing, songs) in [("again", 1), ("song", 0)] {
        let mut s = admitted(seed());
        setup(&mut s, 0);
        if playing == "again" {
            next(&mut s);
        } else {
            s.stats_v2_change("42", 5, |a| {
                a.draft.clear();
                Ok(())
            })
            .unwrap();
            let sync = s.sync_store().unwrap().clone();
            let item = seed().current_item.unwrap();
            s.change_stats("42", 5, |st| {
                let g = 1;
                st.start(&sync, Some(ALICE), &item, "song", g, 80.);
                st.qualify(&item, g);
                Ok(())
            })
            .unwrap();
        }
        if playing == "again" {
            begin(&mut s, "again", 80.);
        }
        delete_alice(&mut s);
        complete(&mut s, 100);
        if playing == "again" {
            end(&mut s, 130.);
        } else {
            let sync = s.sync_store().unwrap().clone();
            let item = seed().current_item.unwrap();
            s.change_stats("42", 5, |st| {
                st.finish(&sync, &item, 1, 130.);
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(account(&s).draft.len(), songs, "{playing}");
        assert_eq!(s.stats_v2_store().unwrap().room.rows.len(), 2);
    }
}

// Real Worker, with the first 12-song ACK dropped after D1 commits it.
pub(super) fn loopback(client: &cloud::Transport, root: &str) {
    let mut s = app(seed());
    let sync = s.sync_runtime().unwrap();
    sync.root = root.into();
    sync.active = Some("48".into());
    s.admit_stats_fixture();
    drive(&mut s, client, 10);
    begin(&mut s, "song", 20.);
    end(&mut s, 60.);
    // Publish only the singer.
    s.stats_v2_change("48", 5, |a| {
        a.seal()?;
        a.sealed[0].events.clear();
        Ok(())
    })
    .unwrap();
    drive(&mut s, client, 100);
    let get = |s: &AppState| s.stats_v2_store().unwrap().accounts["48"].clone();
    let alice = get(&s).profiles.keys().next().unwrap().clone();
    assert!(!get(&s).profiles[&alice].local());
    next(&mut s);
    begin(&mut s, "again", 80.);
    end(&mut s, 120.);
    s.stats_v2_change("48", 5, |a| {
        let mut e = a.draft.values().next().unwrap().clone();
        for _ in 1..12 {
            e.event_id = user_sync::id().unwrap();
            a.draft.insert(e.event_id.clone(), e.clone());
        }
        a.transient(3900, 600_000);
        Ok(())
    })
    .unwrap();
    assert!(matches!(s.stats_plan(3900), Ok(Plan::Wait(Some(600_000)))));
    let rev = get(&s).rev.clone().unwrap();
    s.stats_erase(5, "profile", Some(alice.clone()), &rev)
        .unwrap();
    s.stats_arm_drain(4000);
    drive(&mut s, client, 4000);
    let prior = get(&s);
    assert_eq!(prior.sealed[0].events.len(), 12);
    assert_eq!(prior.delivery.failures, 1);
    drive(&mut s, client, prior.delivery.retry_at);
    // The Worker removes few songs at once. More take further steps.
    let mut a = get(&s);
    for _ in 0..5 {
        let Some(job) = &a.delivery.job else { break };
        assert_eq!(job.status, "running");
        assert_eq!(a.epoch, None);
        drive(&mut s, client, a.delivery.retry_at);
        a = get(&s);
    }
    assert_eq!(a.epoch.as_deref(), Some("2"));
    assert_eq!(a.confirmed_plays, 12);
    assert_eq!(a.confirmed.len(), 12);
    assert!(a.confirmed.values().all(|e| e.singer_id != alice));
    assert!(!a.profiles.contains_key(&alice));
    assert_eq!(settings(&s)["pending"], 0);
    assert!(matches!(s.stats_plan(86400000), Ok(Plan::Wait(None))));
}
