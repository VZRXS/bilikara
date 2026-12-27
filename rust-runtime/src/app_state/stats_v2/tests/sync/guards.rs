// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Adversarial lease, epoch, and admission cases for the private scheduler.
use super::*;
use cloud::{Error, Image, Op, Reply};
use schedule::Plan;

#[test]
fn neither_a_leaving_singer_nor_an_unknown_epoch_can_be_sealed() {
    let mut s = singing();
    end(&mut s, 60.);
    known(&mut s);
    let mut fenced = account(&s).clone();
    fenced.epoch_fence();
    fenced.seal().unwrap();
    assert_eq!((fenced.draft.len(), fenced.sealed.len()), (1, 0));
    assert!(fenced.delivery.reseal);
    let mut leaving = account(&s).clone();
    leaving.leave(Some(&SINGER.to_owned()));
    leaving.seal_ended().unwrap();
    assert_eq!((leaving.draft.len(), leaving.sealed.len()), (1, 0));
}

#[test]
fn drainable_rechecks_epoch_rename_capacity_and_the_deleted_singer_independently() {
    let mut s = singing();
    end(&mut s, 60.);
    known(&mut s);
    s.stats_recover().unwrap();
    let a = account(&s);
    let b = &a.sealed[0];
    assert!(a.drainable(b));
    let mut later = a.clone();
    later.epoch = Some("2".into());
    assert!(!later.drainable(b));
    let mut rename = b.clone();
    rename.events.clear();
    assert!(a.sendable(&rename) && !a.drainable(&rename));
    let mut full = a.clone();
    full.profiles = remote_profiles(PROFILE_LIMIT);
    assert!(full.drainable(b));
    full.profiles.remove(SINGER);
    assert!(!full.drainable(b));
    let mut new = person("Alice");
    new.profile_rev = "0".into();
    full.profiles.insert(SINGER.into(), new);
    assert!(full.drainable(b)); // 199 in the cloud
    full.profiles
        .insert(user_sync::id().unwrap(), person("last"));
    assert!(!full.drainable(b));
    let mut deleting = a.clone();
    deleting.leave(Some(&b.events[0].singer_id));
    assert!(!deleting.drainable(b));
}

#[test]
fn stale_rejection_wrong_front_and_eviction_cannot_rewrite_the_outbox() {
    let mut s = singing();
    end(&mut s, 60.);
    pulled(&mut s);
    s.stats_recover().unwrap();
    let w = send(&mut s, 100);
    let Op::Merge(b) = &w.op else { panic!() };
    let mut wrong = b.clone();
    wrong.batch_id = user_sync::id().unwrap();
    s.stats_v2_change("42", 5, |a| {
        let original = a.clone();
        assert_eq!(
            a.reject(&wrong, Failure::InvalidEvent, 0),
            Err("stale_batch")
        );
        assert_eq!(*a, original);
        a.sealed.insert(0, wrong.clone());
        Ok(())
    })
    .unwrap();
    assert!(!s.stats_current(&w));
    let id = b.events[0].event_id.clone();
    let receipt = Receipt {
        epoch: "1".into(),
        receipt_rev: "8".into(),
        accepted: vec![id.clone()],
        duplicate: vec![],
        evicted: vec![id.clone()],
    };
    s.stats_v2_change("42", 5, |a| {
        assert!(a.ack(b, &receipt, 100).is_err());
        a.sealed.remove(0);
        a.ack(b, &receipt, 101)?;
        assert!(a.hidden_events.contains(&id));
        let mut profiles = a.profiles.clone();
        let p = profiles.values_mut().next().unwrap();
        (p.last_used_ms, p.profile_rev) = (1, "1".into());
        Image::fixture("1", profiles).publish(a, 102)?;
        assert!(a.awaiting_pull.is_empty());
        assert_eq!(a.profiles.values().next().unwrap().last_used_ms, 60000);
        a.rev = Some("9".into());
        assert_eq!(
            Image::fixture("1", a.profiles.clone()).publish(a, 103),
            Err("invalid_image")
        );
        assert_eq!(a.rev.as_deref(), Some("9"));
        Ok(())
    })
    .unwrap();
}

#[test]
fn stale_pull_and_stale_management_actions_cannot_cross_revisions() {
    let mut s = singing();
    known(&mut s);
    let mut value = json!({});
    let snapshot = s.stats_settings_snapshot(&mut value).unwrap();
    let body = json!({"confirmed":true,"expected_access_revision":value["access_revision"],
        "kind":"profile","key":value["stats_v2"]["profiles"][0]["handle"],"expected_rev":"8"});
    assert_eq!(
        s.stats_manage(4, "stats_erase", &body, 3000)
            .unwrap_err()
            .code,
        "access_changed"
    );
    let mut no = body.clone();
    no["confirmed"] = json!(false);
    assert!(s.stats_manage(5, "stats_erase", &no, 3000).is_err());
    let p = &value["stats_v2"]["profiles"][0];
    let rename = json!({"confirmed":true,"profile":p["handle"],"display_name":"other","expected_access_revision":value["access_revision"],"expected_profile_rev":"9"});
    assert!(s.stats_manage(5, "stats_rename", &rename, 3000).is_err());
    assert!(s.stats_erase(5, "event", Some("song".into()), "7").is_err());
    s.stats_manual(5).unwrap();
    assert!(snapshot.check(&s).is_err());
    let pull = send(&mut s, 3001);
    s.stats_manage(5, "stats_erase", &body, 3002).unwrap();
    assert!(!s.stats_current(&pull));
    assert!(s.stats_share("42", 5, true).is_err());
    assert_eq!(s.stats_capability(true).unwrap()["account"], false);
    for retired in ["stats_grant", "stats_revoke", "stats_discard_held"] {
        assert!(s.stats_manage(5, retired, &body, 3002).is_err());
    }
    s.stats_v2_change("42", 5, |a| {
        a.delivery.erase = None;
        Ok(())
    })
    .unwrap();
    let pull = send(&mut s, 3003);
    s.stats_commit(&pull, Err(Error::Expired), 3004).unwrap();
    let full = send(&mut s, 3005);
    assert!(full.account.cursor.is_none());
    s.stats_commit(&full, Err(Error::Expired), 3006).unwrap();
    assert!(matches!(s.stats_plan(3007), Ok(Plan::Wait(Some(1999)))));
}

#[test]
fn untrusted_job_id_or_epoch_cannot_release_frozen_state() {
    let mut s = singing();
    pulled(&mut s);
    s.stats_share("42", 5, true).unwrap();
    s.stats_erase(5, "account", None, "8").unwrap();
    assert!(!account(&s).allow_remote_account_records);
    assert_eq!(s.stats_capability(true).unwrap()["account"], false);
    let w = send(&mut s, 100);
    let Op::Erase(e) = &w.op else { panic!() };
    let mut job = delivery::Job {
        job_id: e.request_id.clone(),
        status: "running".into(),
        epoch: "1".into(),
        rev: "9".into(),
        removed: 0,
        last_error: None,
    };
    assert_eq!(
        s.stats_commit(&w, Ok(Reply::Job(job.clone())), 100),
        Err("invalid_job")
    );
    job.epoch = "2".into();
    job.job_id = user_sync::id().unwrap();
    let w = send(&mut s, 2100);
    assert_eq!(
        s.stats_commit(&w, Ok(Reply::Job(job.clone())), 2100),
        Err("invalid_job")
    );
    assert_eq!(account(&s).delivery.erase.as_ref(), Some(e));
    job.job_id = e.request_id.clone();
    let w = send(&mut s, 6100);
    s.stats_commit(&w, Ok(Reply::Job(job)), 6100).unwrap();
    assert!(account(&s).epoch.is_none());
    v1_done(&mut s, 6100);
    let first_step = 6100 + 1500;
    assert!(matches!(
        s.stats_plan(first_step - 1),
        Ok(Plan::Wait(Some(1)))
    ));
    assert!(matches!(send(&mut s, first_step).op, Op::Step(id) if id == e.request_id));
}

#[test]
fn stale_generation_and_persisted_idle_mark_cannot_fire_again() {
    let mut s = singing();
    s.stats_observe(Playback::Playing, 0).unwrap();
    end(&mut s, 60.);
    s.stats_observe(Playback::Idle, 1).unwrap();
    let t = s.native().stats.idle.timer.unwrap();
    next(&mut s);
    s.stats_tick(t, Playback::Idle, 60001).unwrap();
    assert_eq!(s.native().stats.fires, 0);

    // A long pause fires once while the same performance is still open.
    // Lose the volatile timer state, then resume and pause that same song.
    let mut s = singing();
    s.stats_observe(Playback::Playing, 0).unwrap();
    s.stats_observe(Playback::Idle, 1).unwrap();
    let t = s.native().stats.idle.timer.unwrap();
    s.stats_tick(t, Playback::Idle, 60001).unwrap();
    assert!(s.stats_v2_store().unwrap().idle.fired);
    s.native_session.stats.idle = Default::default();
    s.stats_observe(Playback::Playing, 61000).unwrap();
    s.stats_observe(Playback::Idle, 62000).unwrap();
    assert!(s.native().stats.idle.timer.is_none());
    assert!(s.native().stats.idle.fired);
}
