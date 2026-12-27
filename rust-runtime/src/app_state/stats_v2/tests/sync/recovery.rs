// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Rejection, restart and out-of-order delivery against synthetic UID partitions.
use super::*;
use cloud::{Error, Image, Op, Reply};
use schedule::Plan;

fn deletion(s: &mut AppState, status: &str) -> delivery::Job {
    s.stats_erase(5, "account", None, "8").unwrap();
    let work = send(s, 100);
    let Op::Erase(e) = &work.op else { panic!() };
    let job = delivery::Job {
        job_id: e.request_id.clone(),
        status: status.into(),
        epoch: "2".into(),
        rev: "9".into(),
        removed: 7,
        last_error: None,
    };
    let reply = if status == "unreadable" {
        Reply::Blocked(job.job_id.clone())
    } else {
        Reply::Job(job.clone())
    };
    s.stats_commit(&work, Ok(reply), 101).unwrap();
    // Only an accepted deletion reaches v1.
    assert_eq!(deleting_v1(s), status != "unreadable");
    if deleting_v1(s) {
        v1_done(s, 101);
    }
    job
}

#[test]
fn blocked_rechecks_only_on_manual_or_restart_and_expired_job_needs_a_full_image() {
    for status in ["blocked", "unreadable", "running"] {
        let mut s = singing();
        pulled(&mut s);
        let job = deletion(&mut s, status);
        if status != "running" {
            assert!(matches!(s.stats_plan(90_000).unwrap(), Plan::Wait(None)));
            s.stats_manual(5).unwrap();
            let w = send(&mut s, 90_001);
            assert!(matches!(&w.op,Op::Status(id) if id==&job.job_id));
            s.stats_commit(&w, Ok(Reply::Blocked(job.job_id.clone())), 90_002)
                .unwrap();
            assert!(matches!(s.stats_plan(100_000).unwrap(), Plan::Wait(None)));
        }
        let mut saved = s.data.as_ref().unwrap().native_checkpoint();
        saved.user_sync.active = Some("42".into());
        saved.user_sync.root = "https://fixture.invalid".into();
        saved.user_sync.generation = 5;
        let mut s = AppState::default();
        assert!(s.initialize_once(saved).error().is_none());
        s.admit_stats_fixture();
        let w = send(&mut s, 3_000_000_000);
        // Nobody drives a job that the Worker has stopped.
        assert_eq!(matches!(&w.op, Op::Step(_)), status == "running");
        assert!(matches!(&w.op, Op::Status(id) | Op::Step(id) if id == &job.job_id));
        s.stats_commit(&w, Err(Error::Reject(Failure::NotFound)), 3_000_000_001)
            .unwrap();
        assert!(!account(&s).delivery.frozen());
        assert!(account(&s).cursor.is_none());
        assert_eq!(deleting_v1(&s), status == "unreadable");
        if deleting_v1(&s) {
            v1_done(&mut s, 3_000_000_001);
        }
        assert_eq!(s.stats_capability(true).unwrap()["account"], false);
        image(
            &mut s,
            Image::fixture("2", Default::default()),
            3_000_000_002,
        );
        assert_eq!(s.stats_capability(true).unwrap()["account"], true);
        assert!(matches!(
            s.stats_plan(3_000_000_003).unwrap(),
            Plan::Wait(None)
        ));
    }
}

fn settings(s: &AppState) -> Value {
    let mut v = json!({});
    s.stats_settings(&mut v).unwrap();
    v
}

#[test]
fn pending_rename_is_immutable_and_a_conflict_ends_with_the_next_rename() {
    let mut s = singing();
    known(&mut s);
    let rename = |s: &mut AppState, name: &str| {
        let v = settings(s);
        let p = &v["stats_v2"]["profiles"][0];
        let body = json!({"confirmed":true,"display_name":name,"profile":p["handle"],
            "expected_access_revision":v["access_revision"],"expected_profile_rev":p["profile_rev"]});
        s.stats_manage(5, "stats_rename", &body, 1000)
    };
    rename(&mut s, "B").unwrap();
    let b = account(&s).sealed[0].clone();
    assert_eq!(rename(&mut s, "C").unwrap_err().code, "revision_changed");
    assert_eq!(account(&s).sealed, std::slice::from_ref(&b));
    let w = send(&mut s, 1010);
    s.stats_commit(&w, Err(Error::Reject(Failure::RevisionChanged)), 1011)
        .unwrap();
    let mut remote = person("remote");
    remote.profile_rev = "2".into();
    let people = BTreeMap::from([(SINGER.into(), remote)]);
    image(&mut s, Image::fixture("1", people), 1012);
    let v = settings(&s);
    assert_eq!(v["stats_v2"]["issue"], Value::Null);
    assert_eq!(v["stats_v2"]["rename_conflict"], true);
    assert_eq!(v["stats_v2"]["profiles"][0]["label"], "remote");
    assert!(account(&s).sealed.is_empty());
    rename(&mut s, "B").unwrap();
    assert_eq!(settings(&s)["stats_v2"]["rename_conflict"], false);
    let p = &account(&s).sealed[0].parents.profiles[0];
    assert_eq!(
        (p.display_name.as_str(), p.expected_profile_rev.as_str()),
        ("B", "2")
    );
}

#[test]
fn future_profile_timestamp_does_not_poison_a_later_song_or_rename() {
    let mut s = singing();
    end(&mut s, 60.);
    known(&mut s);
    s.stats_v2_change("42", 5, |a| {
        a.profiles.values_mut().next().unwrap().last_used_ms = 999_999_999;
        a.seal()
    })
    .unwrap();
    assert_eq!(
        account(&s).sealed[0].parents.profiles[0].last_used_ms,
        60_000
    );
    let v = settings(&s);
    let p = &v["stats_v2"]["profiles"][0];
    let body = json!({"confirmed":true,"display_name":"B","profile":p["handle"],"expected_access_revision":v["access_revision"],"expected_profile_rev":p["profile_rev"]});
    s.stats_manage(5, "stats_rename", &body, 70_000).unwrap();
    assert_eq!(
        account(&s).sealed[1].parents.profiles[0].last_used_ms,
        70_000
    );
}

#[test]
fn rejected_clear_survives_epoch_replacement_until_a_confirmed_success() {
    let mut s = singing();
    pulled(&mut s);
    s.stats_share("42", 5, true).unwrap();
    let v = settings(&s);
    let mut body = json!({"kind":"account","confirmed":true,"expected_access_revision":"0","expected_rev":"8","confirm_clear":true});
    assert!(s.stats_manage(5, "stats_erase", &body, 11).is_err());
    body["expected_access_revision"] = v["access_revision"].clone();
    body["confirm_clear"] = json!(false);
    assert!(s.stats_manage(5, "stats_erase", &body, 12).is_err());
    assert!(!account(&s).delivery.frozen());
    body["confirm_clear"] = json!(true);
    s.stats_manage(5, "stats_erase", &body, 13).unwrap();
    assert!(!account(&s).allow_remote_account_records);
    let w = send(&mut s, 14);
    let Op::Erase(old) = &w.op else { panic!() };
    s.stats_commit(&w, Err(Error::Reject(Failure::InvalidRecord)), 15)
        .unwrap();
    let rejected = account(&s).delivery.rejected_erase.as_ref().unwrap();
    assert_eq!(rejected.request_id, old.request_id);
    let why = json!({"kind":"account","label":null,"reason":"invalid_record"});
    assert_eq!(settings(&s)["stats_v2"]["rejected"], why);
    let pull = send(&mut s, 15);
    s.stats_commit(&pull, Err(Error::Reject(Failure::EpochChanged)), 15)
        .unwrap();
    image(&mut s, Image::fixture("2", Default::default()), 16);
    assert!(!account(&s).allow_remote_account_records);
    assert_eq!(settings(&s)["stats_v2"]["issue"], "revision_changed");
    assert_eq!(settings(&s)["stats_v2"]["erase_rejected"], true);
    assert!(matches!(s.stats_plan(17).unwrap(), Plan::Wait(None)));
    s.stats_erase(5, "account", None, "8").unwrap();
    let w = send(&mut s, 18);
    let Op::Erase(e) = &w.op else { panic!() };
    assert_ne!(e.request_id, old.request_id);
    let job = delivery::Job {
        job_id: e.request_id.clone(),
        status: "done".into(),
        epoch: "3".into(),
        rev: "9".into(),
        removed: 1,
        last_error: None,
    };
    s.stats_commit(&w, Ok(Reply::Job(job)), 19).unwrap();
    v1_done(&mut s, 19);
    image(&mut s, Image::fixture("3", Default::default()), 20);
    assert!(account(&s).delivery.rejected_erase.is_none());
    assert_eq!(settings(&s)["stats_v2"]["issue"], Value::Null);
    assert_eq!(settings(&s)["stats_v2"]["erase_rejected"], false);
}

#[test]
fn obsolete_rejected_target_clears_only_after_an_authoritative_image() {
    for kind in ["profile", "event"] {
        let mut s = singing();
        known(&mut s);
        let key = if kind == "event" {
            user_sync::id().unwrap()
        } else {
            account(&s).profiles.keys().next().unwrap().clone()
        };
        s.stats_erase(5, kind, Some(key), "8").unwrap();
        let w = send(&mut s, 200);
        s.stats_commit(&w, Err(Error::Reject(Failure::InvalidRecord)), 200)
            .unwrap();
        assert!(account(&s).delivery.rejected_erase.is_some());
        let pull = send(&mut s, 200);
        s.stats_commit(&pull, Err(Error::Reject(Failure::EpochChanged)), 200)
            .unwrap();
        if kind == "profile" {
            let mut profiles = account(&s).profiles.clone();
            profiles.values_mut().next().unwrap().profile_rev = "2".into();
            image(&mut s, Image::fixture("2", profiles), 201);
            assert_eq!(settings(&s)["stats_v2"]["erase_rejected"], true);
            s.stats_manual(5).unwrap();
            let pull = send(&mut s, 202);
            s.stats_commit(&pull, Err(Error::Reject(Failure::EpochChanged)), 202)
                .unwrap();
        }
        image(&mut s, Image::fixture("3", Default::default()), 203);
        assert_eq!(settings(&s)["stats_v2"]["erase_rejected"], false);
        assert_eq!(settings(&s)["stats_v2"]["issue"], Value::Null);
        assert!(matches!(s.stats_plan(204), Ok(Plan::Wait(None))));
    }
}

#[test]
fn blocked_recheck_retries_get_after_timeout_and_stops_on_a_definite_answer() {
    for status in ["blocked", "unreadable"] {
        let mut s = singing();
        pulled(&mut s);
        let job = deletion(&mut s, status);
        let mut saved = s.data.as_ref().unwrap().native_checkpoint();
        saved.user_sync.active = Some("42".into());
        saved.user_sync.root = "https://fixture.invalid".into();
        saved.user_sync.generation = 5;
        let mut s = AppState::default();
        assert!(s.initialize_once(saved).error().is_none());
        s.admit_stats_fixture();
        let w = send(&mut s, 200);
        assert!(matches!(&w.op,Op::Status(id) if id==&job.job_id));
        s.stats_commit(&w, Err(Error::Retry(0)), 201).unwrap();
        assert!(matches!(s.stats_plan(2200), Ok(Plan::Wait(Some(1)))));
        let w = send(&mut s, 2201);
        assert!(matches!(&w.op,Op::Status(id) if id==&job.job_id));
        s.stats_commit(&w, Err(Error::RateLimited(20000)), 2202)
            .unwrap();
        s.stats_manual(5).unwrap();
        assert!(matches!(s.stats_plan(22201), Ok(Plan::Wait(Some(1)))));
        let w = send(&mut s, 22202);
        assert!(matches!(&w.op,Op::Status(id) if id==&job.job_id));
        s.stats_commit(&w, Ok(Reply::Blocked(job.job_id)), 22203)
            .unwrap();
        assert!(matches!(s.stats_plan(100000), Ok(Plan::Wait(None))));
    }
}

#[test]
fn manual_sync_bypasses_ordinary_backoff_but_respects_throttling_even_on_disk_failure() {
    for disk_failure in [false, true] {
        for error in [
            Error::Retry(3_600_000),
            Error::RateLimited(7_200_000),
            Error::Paused(7_200_000),
        ] {
            let limited = !matches!(error, Error::Retry(_));
            let dir = Fixture::new();
            let mut s = open(&dir, seed());
            login(&mut s);
            s.admit_stats_fixture();
            let w = send(&mut s, 100);
            if disk_failure {
                s.native_storage.as_mut().unwrap().fault =
                    Some(crate::native_host_storage::upgrade::Fault::Publish);
            }
            assert_eq!(s.stats_commit(&w, Err(error), 101).is_err(), disk_failure);
            assert!(matches!(s.stats_plan(102),Ok(Plan::Wait(Some(t))) if t>=1999));
            s.native_storage.as_mut().unwrap().fault = None;
            s.stats_manual(5).unwrap();
            let now = if limited {
                // It may wake up on the way, but sends nothing.
                assert!(matches!(
                    s.stats_plan(102),
                    Ok(Plan::Wait(Some(1..=7_199_999)))
                ));
                assert!(matches!(s.stats_plan(7_200_100), Ok(Plan::Wait(Some(1)))));
                7_200_101
            } else {
                102
            };
            assert!(matches!(send(&mut s, now).op, Op::Pull));
        }
    }
}

#[test]
fn incomplete_receipt_backs_off_and_an_older_image_cannot_drop_the_accepted_batch() {
    let mut s = singing();
    end(&mut s, 60.);
    pulled(&mut s);
    s.stats_recover().unwrap();
    let b = account(&s).sealed[0].clone();
    let mut now = 100;
    let receipt = |accepted| {
        Reply::Ack(Receipt {
            epoch: "1".into(),
            receipt_rev: "9".into(),
            accepted,
            duplicate: vec![],
            evicted: vec![],
        })
    };
    let mut last = 0;
    for _ in 0..15 {
        let w = send(&mut s, now);
        assert_eq!(
            s.stats_commit(&w, Ok(receipt(vec![])), now),
            Err("invalid_receipt")
        );
        assert_eq!(account(&s).sealed[0], b);
        let Plan::Wait(Some(delay)) = s.stats_plan(now).unwrap() else {
            panic!()
        };
        assert!(delay > last || delay == 3_600_000);
        assert!(delay <= 3_600_000);
        last = delay;
        now += delay;
    }
    let w = send(&mut s, now);
    s.stats_commit(&w, Ok(receipt(vec![b.events[0].event_id.clone()])), now)
        .unwrap();
    let w = send(&mut s, now + 1);
    let data = Image::fixture("1", account(&s).profiles.clone());
    assert_eq!(
        s.stats_commit(&w, Ok(Reply::Image(Box::new(data))), now + 1),
        Err("invalid_image")
    );
    assert_eq!(account(&s).awaiting_pull[0].batch_id, b.batch_id);
    assert!(matches!(
        s.stats_plan(now + 2).unwrap(),
        Plan::Wait(Some(_))
    ));
}

#[test]
fn disk_failure_keeps_backoff_in_memory_and_restart_seals_unuploaded_draft() {
    let dir = Fixture::new();
    let mut s = open(&dir, seed());
    login(&mut s);
    s.admit_stats_fixture();
    pulled(&mut s);
    begin(&mut s, "song", 20.);
    end(&mut s, 60.);
    let event = account(&s).draft.values().next().unwrap().clone();
    drop(s);
    let mut s = open(&dir, seed());
    login(&mut s);
    s.admit_stats_fixture();
    let (tx, _rx) = std::sync::mpsc::sync_channel(1);
    s.stats_attach(tx.clone(), tx);
    let w = send(&mut s, 0);
    assert!(matches!(w.op, Op::Pull));
    assert_eq!(account(&s).sealed[0].events, [event]);
    let before = dir.bytes();
    s.native_storage.as_mut().unwrap().fault =
        Some(crate::native_host_storage::upgrade::Fault::Publish);
    let mut now = 100;
    let mut last = 0;
    for _ in 0..4 {
        let w = send(&mut s, now);
        let data = Image::fixture("1", account(&s).profiles.clone());
        assert!(
            s.stats_commit(&w, Ok(Reply::Image(Box::new(data))), now)
                .is_err()
        );
        assert_eq!(before, dir.bytes());
        let Plan::Wait(Some(delay)) = s.stats_plan(now).unwrap() else {
            panic!()
        };
        assert!(delay > last);
        last = delay;
        now += delay;
    }
    s.native_storage.as_mut().unwrap().fault = None;
    let data = Image::fixture("1", account(&s).profiles.clone());
    image(&mut s, data, now);
    assert!(matches!(send(&mut s, now).op, Op::Merge(_)));
}

#[test]
fn splitting_a_definitive_rejection_keeps_the_bad_clock_on_its_own_side() {
    let mut s = singing();
    end(&mut s, 60.);
    pulled(&mut s);
    s.stats_v2_change("42", 5, |a| {
        let mut other = a.draft.values().next().unwrap().clone();
        other.event_id = user_sync::id().unwrap();
        other.ended_ms = 999_999_999;
        a.draft.insert(other.event_id.clone(), other);
        a.seal()?;
        let b = a.sealed[0].clone();
        a.reject(&b, Failure::InvalidEvent, 0)
    })
    .unwrap();
    let a = account(&s);
    assert_eq!(a.sealed.len(), 2);
    for b in &a.sealed {
        assert_eq!(b.parents.profiles[0].last_used_ms, b.events[0].ended_ms);
    }
}

#[test]
fn unavailable_hides_the_account_and_a_new_epoch_writes_new_envelopes() {
    let mut s = singing();
    end(&mut s, 60.);
    pulled(&mut s);
    s.stats_share("42", 5, true).unwrap();
    s.stats_refresh(5, 1_000_000).unwrap();
    let w = send(&mut s, 1_000_000);
    s.stats_commit(&w, Err(Error::ServiceBusy(0)), 1_000_001)
        .unwrap();
    for host in [true, false] {
        assert_eq!(s.stats_capability(host).unwrap()["account"], false);
    }
    let w = send(&mut s, 2_000_000);
    s.stats_commit(&w, Err(Error::Reject(Failure::EpochChanged)), 2_000_001)
        .unwrap();
    assert!(!account(&s).allow_remote_account_records);
    s.stats_recover().unwrap();
    assert!(account(&s).sealed.is_empty());
    image(&mut s, Image::fixture("2", Default::default()), 2_000_002);
    let a = account(&s);
    assert!(a.draft.is_empty());
    assert_eq!((a.sealed.len(), a.sealed[0].epoch.as_str()), (1, "2"));
    assert_eq!(s.stats_capability(false).unwrap()["account"], false);
}
