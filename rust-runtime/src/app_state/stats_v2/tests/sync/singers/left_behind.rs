// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What a deletion or a rename could not reach at once.
use super::*;

fn confirm(s: &mut AppState, singer: &str, at: u64) {
    s.stats_erase_at(5, "profile", Some(singer.into()), "", at)
        .unwrap();
}
/// The first songs of a new singer were sent, and no reply has come.
fn unanswered(c: &mut Cloud, now: &mut u64) -> (AppState, String) {
    let mut s = host(c);
    sing(&mut s, M, "M", 10_000);
    s.stats_recover().unwrap();
    while account(&s).delivery.failures == 0 {
        c.lose = Some(false);
        assert!(step(&mut s, c, now));
    }
    c.lose = None;
    let id = singer(&s, "M");
    assert!(account(&s).profiles[&id].sent && account(&s).profiles[&id].local());
    (s, id)
}
/// v1 has confirmed what it was sent.
fn v1_sent(s: &mut AppState) {
    s.sync_change(|v1| {
        while let Some(batch) = v1.accounts["42"].sealed.front().cloned() {
            v1.account_mut().unwrap().acknowledge(&batch);
            v1.names_sent(&batch);
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_singer_who_never_arrived_is_deleted_in_v1_even_if_sync_was_off() {
    let (mut c, mut now) = (Cloud::default(), 20_000);
    let (mut s, id) = unanswered(&mut c, &mut now);
    confirm(&mut s, &id, now);
    for off in [true, false] {
        s.sync_change(|sync| {
            Arc::make_mut(sync.accounts.entry("42".into()).or_default()).disabled = off;
            Ok(())
        })
        .unwrap();
        s = restart(&s);
        assert!(!account(&s).profiles.contains_key(&id));
    }
    // The account has no records at all.
    let erase = account(&s).delivery.erase.as_ref().unwrap();
    assert_eq!(erase.expected_rev, "0");
    online(&mut s, &mut c, now + 100_000);
    // This name, and never the whole account.
    assert_eq!(c.v1, [Some("M".to_owned())]);
    assert!(!account(&s).delivery.deleting());
}

#[test]
fn a_batch_that_arrives_after_the_deletion_is_deleted_as_well() {
    let (mut c, mut now) = (Cloud::default(), 20_000);
    let (mut s, id) = unanswered(&mut c, &mut now);
    let late = account(&s).sealed[0].clone();
    confirm(&mut s, &id, now);
    let later = sing(&mut s, M, "M", now + 10_000);
    now += 20_000;
    while account(&s).delivery.erase.is_some() {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert!(c.profiles.is_empty());
    c.merge(&late).unwrap();
    let mut s = restart(&s);
    let mut seen = false;
    for _ in 0..200 {
        if !step(&mut s, &mut c, &mut now) {
            break;
        }
        // Never shown as somebody who stays.
        let back = account(&s).profiles.get(&id);
        assert!(back.is_none_or(|p| p.leaving));
        seen |= back.is_some() && account(&s).delivery.deleting();
    }
    assert!(seen);
    online(&mut s, &mut c, now);
    assert_eq!(c.epoch(), "2");
    assert!(!c.profiles.contains_key(&id));
    // Whoever sang on is somebody else, in v1 too.
    assert_eq!(c.songs(), [&*later]);
    assert_eq!(c.v1, [Some("M".to_owned())]);
    assert!(account(&s).delivery.unmet.is_empty());
}

#[test]
fn two_renames_in_a_row_take_the_old_records_along() {
    for delete in [false, true] {
        let mut c = Cloud::with(&[(SINGER, "A")]);
        let mut s = host(&mut c);
        legacy(&mut s, &[("A", 2)]);
        rename(&mut s, SINGER, "B");
        online(&mut s, &mut c, 30_000);
        assert_eq!(previous_names(&s), ["B"]);
        // v1 has not sent that name yet, so it takes no other.
        rename(&mut s, SINGER, "C");
        online(&mut s, &mut c, 60_000);
        let mut s = restart(&s);
        assert_eq!(previous_names(&s), ["B"]);
        let left = json!({"old_name":"B","renamed":false});
        assert_eq!(followed(&s, SINGER), left);
        if delete {
            confirm(&mut s, SINGER, 70_000);
            // Not while v1 is about to delete by name.
            v1_sent(&mut s);
            assert_eq!(previous_names(&s), ["B"]);
            online(&mut s, &mut c, 80_000);
            assert_eq!(c.v1, [Some("B+C".to_owned())]);
            continue;
        }
        s.stats_take_names();
        v1_sent(&mut s);
        assert_eq!(previous_names(&s), ["C"]);
        assert_eq!(s.stats_take_names(), Some(5));
        assert_eq!(followed(&s, SINGER)["renamed"], true);
        v1_sent(&mut s);
        assert_eq!(previous_names(&s), ["C"]);
        assert_eq!(s.stats_take_names(), None);
    }
}

#[test]
fn the_records_of_an_old_name_belong_to_one_singer() {
    for way in ["taken over", "both had it"] {
        let other = if way == "both had it" { "A" } else { "B" };
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, other)]);
        let mut s = host(&mut c);
        legacy(&mut s, &[("A", 2)]);
        let unread = |s: &mut AppState, on: bool| {
            s.sync_change(|v1| {
                v1.account_mut().unwrap().needs_pull = on;
                Ok(())
            })
            .unwrap()
        };
        unread(&mut s, true);
        rename(&mut s, SINGER, "N");
        online(&mut s, &mut c, 30_000);
        let next = if way == "both had it" { "O" } else { "A" };
        rename(&mut s, OTHER, next);
        online(&mut s, &mut c, 60_000);
        unread(&mut s, false);
        confirm(&mut s, SINGER, 70_000);
        if way == "both had it" {
            // They stayed with the one who still had the name.
            assert_eq!(previous_names(&s), ["O"]);
            assert!(followed(&s, SINGER).is_null());
            online(&mut s, &mut c, 80_000);
            assert_eq!(c.v1, [Some("N".to_owned())]);
        } else {
            assert_eq!(previous_names(&s), ["A"]);
            let left = json!({"old_name":"A","renamed":false});
            assert_eq!(followed(&s, SINGER), left);
            online(&mut s, &mut c, 80_000);
            assert_eq!(c.v1, [Some("A+N".to_owned())]);
        }
    }
}

#[test]
fn signing_out_or_switching_accounts_keeps_the_unsent_songs() {
    for other in [None, Some("43".to_owned())] {
        let mut c = Cloud::default();
        let mut s = host(&mut c);
        let sealed = sing(&mut s, M, "M", 10_000);
        s.stats_recover().unwrap();
        let draft = sing(&mut s, M, "M", 12_000);
        let label = if other.is_some() {
            "ready"
        } else {
            "signedOut"
        };
        s.sync_change(|sync| {
            sync.login(other, label);
            Ok(())
        })
        .unwrap();
        assert_eq!(account(&s).unsent().count(), 2);
        let mut s = restart_seed(s.data.as_ref().unwrap().native_checkpoint());
        online(&mut s, &mut c, 20_000);
        let mut songs = [&*sealed, &*draft];
        songs.sort();
        assert_eq!(c.songs(), songs);
    }
}

#[test]
fn the_old_page_changes_only_records_that_the_statistics_do_not_have() {
    let mut c = Cloud::with(&[(SINGER, "A")]);
    let mut s = host(&mut c);
    let people: Vec<_> = (0..30).map(|i| (format!("P{i}"), 0)).collect();
    let mut people: Vec<_> = people.iter().map(|(n, c)| (n.as_str(), *c)).collect();
    people[0].0 = "A";
    legacy(&mut s, &people);
    let id = |i: usize| format!("22222222-0000-4000-8000-{i:012}");
    let ask = |s: &AppState, action: &str, i: usize| {
        let answer = s.stats_refuse_v1(action, &id(i));
        answer.map_err(|e| (e.status, e.code))
    };
    let refused = Err((409, "use_account_stats".to_owned()));
    for action in ["delete", "rename"] {
        assert_eq!(ask(&s, action, 0), refused);
        assert_eq!(ask(&s, action, 1), Ok(()));
    }
    assert_eq!(ask(&s, "clear", 1), refused);
    assert_eq!(ask(&s, "bind", 0), Ok(()));
    // 30 names are no limit here.
    assert_eq!(host_sync(&s)["singer_capacity_reached"], false);
    assert_eq!(host_sync(&s)["stats_v2_full"], false);

    // While the singer is deleted, and while nobody knows who is there.
    confirm(&mut s, SINGER, 10_000);
    assert_eq!(ask(&s, "delete", 0), refused);
    s.stats_v2_change("42", 5, |a| {
        *a = Default::default();
        Ok(())
    })
    .unwrap();
    let unread = Err((409, "account_not_read".to_owned()));
    assert_eq!(ask(&s, "delete", 1), unread);
    assert_eq!(ask(&s, "clear", 1), refused);

    // Without the statistics everything is as before.
    let mut s = app(seed());
    legacy(&mut s, &people);
    for action in ["delete", "rename", "clear"] {
        assert_eq!(ask(&s, action, 0), Ok(()));
    }
    assert_eq!(host_sync(&s)["singer_capacity_reached"], true);
    assert!(host_sync(&s)["stats_v2_full"].is_null());
    s.data.as_mut().unwrap().stats_v2 = None;
    assert!(s.native_diagnostics().get("stats_v2").is_none());
}
