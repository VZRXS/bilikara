// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Several deletions, one after another.
use super::*;

const LEE_ID: &str = "33333333-0000-4000-8000-000000000003";

fn confirm(s: &mut AppState, singer: Option<&str>, at: u64) {
    let kind = singer.map_or("account", |_| "profile");
    s.stats_erase_at(5, kind, singer.map(Into::into), "", at)
        .unwrap();
}
fn settings(s: &AppState) -> Value {
    let mut v = json!({});
    s.stats_settings(&mut v).unwrap();
    v
}
/// The names of the list, and whether each is being deleted.
fn listed(s: &AppState) -> BTreeMap<String, bool> {
    let v = settings(s);
    let rows = v["stats_v2"]["profiles"].as_array().unwrap().iter();
    let row = |p: &Value| {
        let name = p["label"].as_str().unwrap().to_owned();
        (name, !p["deletion"].is_null())
    };
    rows.map(row).collect()
}
fn names(c: &Cloud) -> Vec<&str> {
    let mut names: Vec<_> = c.profiles.values().map(|p| &*p.display_name).collect();
    names.sort();
    names
}
fn sorted<'a>(ids: &[&'a String]) -> Vec<&'a str> {
    let mut ids: Vec<_> = ids.iter().map(|id| id.as_str()).collect();
    ids.sort();
    ids
}
/// Works until nothing is left, with a new start of the Host whenever a
/// deletion has moved on.
fn online_restarting(mut s: AppState, c: &mut Cloud, mut now: u64) -> AppState {
    let state = |s: &AppState| {
        let d = &account(s).delivery;
        let begun = (d.erase.clone(), d.job.clone(), d.preparing_profile);
        (begun, d.queue.clone(), d.legacy.clone())
    };
    let mut starts = 0;
    for _ in 0..400 {
        let before = state(&s);
        if !step(&mut s, c, &mut now) {
            assert!(starts > 3);
            return s;
        }
        if state(&s) != before {
            s = restart(&s);
            starts += 1;
        }
    }
    panic!("unexpected sync loop");
}

#[test]
fn several_deletions_run_one_after_another_through_restarts_and_a_lost_reply() {
    for clear in [false, true] {
        let people = [(SINGER, "A"), (OTHER, "B"), (LEE_ID, "C")];
        let mut c = Cloud::with(&people);
        let mut s = host(&mut c);
        let songs = [(M, "A"), (BOB, "B"), (LEE, "C")].map(|(m, n)| sing(&mut s, m, n, 10_000));
        online(&mut s, &mut c, 20_000);
        assert_eq!(c.events.len(), 3);

        confirm(&mut s, Some(SINGER), 40_000);
        confirm(&mut s, Some(OTHER), 41_000);
        // Nobody is deleted twice.
        confirm(&mut s, Some(OTHER), 42_000);
        confirm(&mut s, Some(SINGER), 42_000);
        assert_eq!(account(&s).delivery.queue.len(), 1);
        assert_eq!(settings(&s)["stats_v2"]["deletion"]["waiting"], 1);
        let all = [("A", true), ("B", true), ("C", false)].map(|(n, d)| (n.to_owned(), d));
        assert_eq!(listed(&s), all.into());
        let state = |s: &AppState| {
            let v = settings(s)["stats_v2"].take();
            let rows = v["profiles"].as_array().unwrap().iter();
            let rows: Vec<_> = rows.map(|p| p["deletion"].clone()).collect();
            (rows, v["deletion"]["clear"].clone())
        };
        // In the order of the IDs: A, B, C.
        let rows = vec![json!("running"), json!("waiting"), json!(null)];
        assert_eq!(state(&s), (rows, json!(null)));
        if clear {
            // It takes the place of what has not started.
            confirm(&mut s, None, 43_000);
            assert_eq!(account(&s).delivery.queue.len(), 1);
            let rows = vec![json!("running"), json!("waiting"), json!("waiting")];
            assert_eq!(state(&s), (rows, json!("waiting")));
            confirm(&mut s, None, 44_000);
            assert_eq!(account(&s).delivery.queue.len(), 1);
            assert_eq!(account(&s).delivery.queue[0].confirmed_ms, 43_000);
        }

        c.lose_erase = true;
        let s = online_restarting(restart(&s), &mut c, 60_000);
        assert_eq!(c.epoch(), "3");
        assert!(!c.lose_erase);
        assert_eq!(names(&c), if clear { vec![] } else { vec!["C"] });
        assert_eq!(c.songs(), if clear { vec![] } else { vec![&*songs[2]] });
        let second = (!clear).then(|| "B".to_owned());
        assert_eq!(c.v1, [Some("A".to_owned()), second]);
        assert_eq!(listed(&s).len(), usize::from(!clear));
        assert!(!account(&s).delivery.deleting());
        assert_eq!(account(&s).delivery.dropped, 0);
        assert_eq!(settings(&s)["stats_v2"]["erase_rejected"], false);
    }
}

#[test]
fn several_deletions_in_a_row_read_the_account_once() {
    for (way, reads) in [("", 1), ("uploads", 2), ("renames", 1), ("clears", 1)] {
        for long in [0, 3] {
            let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B"), (LEE_ID, "C")]);
            let mut s = host(&mut c);
            let kept = sing(&mut s, LEE, "C", 20_000);
            let mut now = online(&mut s, &mut c, 30_000);
            let before = c.pulls;
            c.long = long;
            confirm(&mut s, Some(SINGER), now);
            confirm(&mut s, (way != "clears").then_some(OTHER), now);
            while c.deletions == 0 || c.steps > 0 {
                assert!(step(&mut s, &mut c, &mut now));
            }
            // Another Host is faster than the second deletion.
            let mut songs = BTreeSet::from([kept.clone()]);
            match way {
                "uploads" => {
                    for singer in [LEE_ID, OTHER] {
                        let mut e = c.events[&kept].clone();
                        e.event_id = user_sync::id().unwrap();
                        e.sung_by(singer);
                        if singer == LEE_ID {
                            songs.insert(e.event_id.clone());
                        }
                        c.events.insert(e.event_id.clone(), e);
                    }
                    c.rev += 1;
                }
                "renames" => {
                    c.profiles.get_mut(OTHER).unwrap().display_name = "Z".into();
                    c.rev += 1;
                }
                _ => {}
            }
            while step(&mut s, &mut c, &mut now) {}
            assert_eq!(c.pulls - before, reads, "{way}");
            assert_eq!(host_sync(&s)["stats_v2_status"], "ready");
            let a = account(&s);
            assert_eq!(a.rev, Some(c.rev.to_string()));
            assert_eq!(a.profiles.len(), c.profiles.len());
            // Nobody has confirmed the deletion of Z.
            assert_eq!(a.delivery.rejected_erase.is_some(), way == "renames");
            match way {
                "clears" => assert!(c.profiles.is_empty() && c.events.is_empty()),
                "renames" => assert_eq!(names(&c), ["C", "Z"]),
                _ => assert_eq!(names(&c), ["C"]),
            }
            if way != "clears" {
                assert!(c.events.keys().eq(&songs));
                assert!(a.confirmed.keys().eq(&songs));
            }
        }
    }
}

#[test]
fn a_cursor_that_was_given_up_is_never_used_again() {
    let mut c = Cloud::with(&[(SINGER, "A")]);
    let mut s = host(&mut c);
    s.stats_v2_change("42", 5, |a| {
        a.delivery.needs_pull = true;
        Ok(())
    })
    .unwrap();
    let w = send(&mut s, 50_000);
    assert!(matches!(w.op, Op::Pull) && w.account.cursor.is_some());
    s.stats_commit(&w, Err(Error::Expired), 60_000).unwrap();
    // The snapshot follows at once, also after a new start of the Host.
    let mut s = restart(&s);
    let w = send(&mut s, 60_000);
    assert!(matches!(w.op, Op::Pull) && w.account.cursor.is_none());
    s.stats_commit(&w, Err(Error::RateLimited(60_000)), 61_000)
        .unwrap();
    let mut s = restart(&s);
    assert!(matches!(s.stats_plan(120_999), Ok(Plan::Wait(Some(1)))));
    let w = send(&mut s, 121_000);
    assert!(matches!(w.op, Op::Pull) && w.account.cursor.is_none());
    let r = c.serve(&w, 121_000);
    s.stats_commit(&w, r, 121_000).unwrap();
    assert!(account(&s).cursor.is_some());
}

#[test]
fn songs_that_end_between_two_deletions_go_first() {
    for new in [false, true] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B"), (LEE_ID, "C")]);
        let mut s = host(&mut c);
        c.long = 3;
        confirm(&mut s, Some(SINGER), 40_000);
        confirm(&mut s, Some(OTHER), 41_000);
        let mut now = 50_000;
        while c.steps == 0 {
            assert!(step(&mut s, &mut c, &mut now));
        }
        let song = sing(&mut s, LEE, if new { "D" } else { "C" }, 42_000);
        while c.steps > 0 {
            assert!(step(&mut s, &mut c, &mut now));
        }
        while c.deletions < 2 {
            assert!(step(&mut s, &mut c, &mut now));
        }
        assert_eq!(c.songs(), [&song]);
        while step(&mut s, &mut c, &mut now) {}
        assert_eq!(names(&c), if new { vec!["C", "D"] } else { vec!["C"] });
        assert_eq!(account(&s).delivery.dropped, 0);
    }
}

#[test]
fn a_singer_who_was_gone_already_is_deleted_again_if_they_come_back() {
    for same_name in [false, true] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        confirm(&mut s, Some(OTHER), 40_000);
        confirm(&mut s, Some(SINGER), 41_000);
        // Another Host was faster.
        c.erase("profile", Some(SINGER), 41_000).unwrap();
        let now = online(&mut s, &mut c, 50_000);
        assert!(names(&c).is_empty() && !account(&s).delivery.deleting());
        assert_eq!(c.v1, ["B", "A"].map(|n| Some(n.to_owned())));
        let song = same_name.then(|| sing(&mut s, M, "A", now + 1000));
        // A batch from before all that arrives, and somebody deletes a song.
        c.profiles.insert(SINGER.into(), person("A"));
        c.deletions += 1;
        c.rev += 1;
        online(&mut s, &mut c, now + 5000);
        assert!(!c.profiles.contains_key(SINGER));
        assert!(!account(&s).delivery.deleting());
        // Whoever sings under that name now is somebody else.
        assert_eq!(names(&c), if same_name { vec!["A"] } else { vec![] });
        assert_eq!(c.songs(), song.iter().collect::<Vec<_>>());
        assert_eq!(account(&s).delivery.dropped, 0);
        assert_eq!(c.v1.len(), 2);
    }
}

#[test]
fn whoever_sings_while_deletions_wait_keeps_exactly_the_later_songs() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    let song = |s: &mut AppState, who: &str, at| {
        let member = [("A", M), ("B", BOB), ("C", LEE), ("D", "d")];
        let member = member.iter().find(|m| m.0 == who).unwrap().1;
        sing(s, member, who, at)
    };
    let gone = [song(&mut s, "A", 30_000), song(&mut s, "B", 32_000)];
    let c1 = song(&mut s, "C", 34_000);
    // The song that is playing goes as well.
    play(&mut s, M, "A", 39_000);
    confirm(&mut s, Some(SINGER), 40_000);
    assert_eq!(stop(&mut s, "A", 40_500), None);
    let a2 = song(&mut s, "A", 41_000);
    let b2 = song(&mut s, "B", 43_000);
    let d1 = song(&mut s, "D", 45_000);
    confirm(&mut s, Some(OTHER), 50_000);
    let a3 = song(&mut s, "A", 51_000);
    let b3 = song(&mut s, "B", 53_000);
    // C, D and the later songs of A and B.
    assert_eq!(host_sync(&s)["unsent_songs"], 5);
    assert_eq!(listed(&s).len(), 4);

    // The service comes back long afterwards.
    online(&mut s, &mut c, 900_000);
    assert_eq!(c.songs(), sorted(&[&c1, &a2, &d1, &a3, &b3]));
    assert!(!c.events.contains_key(&b2) && !c.events.contains_key(&gone[0]));
    assert_eq!(names(&c), ["A", "B", "C", "D"]);
    assert!(!c.profiles.contains_key(SINGER) && !c.profiles.contains_key(OTHER));
    assert_eq!(account(&s).delivery.dropped, 0);
    assert_eq!(c.events[&a2].singer_id, c.events[&a3].singer_id);
}

#[test]
fn a_refused_song_holds_up_neither_the_next_deletion_nor_the_others() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    confirm(&mut s, Some(SINGER), 40_000);
    // Two singers whom the cloud has never seen.
    let bad = sing(&mut s, LEE, "C", 41_000);
    let good = sing(&mut s, "d", "D", 43_000);
    confirm(&mut s, Some(OTHER), 50_000);
    c.refuse.insert(bad, Failure::InvalidEvent);
    online(&mut s, &mut c, 60_000);
    assert_eq!(c.songs(), [&*good]);
    assert_eq!(c.epoch(), "3");
    assert!(!account(&s).delivery.deleting());
    assert_eq!(account(&s).delivery.dropped, 1);
}

#[test]
fn a_clear_takes_everybody_up_to_its_confirmation_and_nobody_later() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    confirm(&mut s, Some(SINGER), 40_000);
    sing(&mut s, M, "A", 41_000);
    sing(&mut s, BOB, "B", 43_000);
    confirm(&mut s, None, 50_000);
    let mut kept = vec![sing(&mut s, M, "A", 51_000)];
    // Once more, with a new singer to delete.
    confirm(&mut s, None, 55_000);
    assert_eq!(account(&s).delivery.queue[0].confirmed_ms, 55_000);
    kept.push(sing(&mut s, M, "A", 56_000));
    kept.push(sing(&mut s, BOB, "B", 58_000));
    // Another Host adds somebody in the meantime.
    c.profiles.insert(LEE_ID.into(), person("B"));
    c.rev += 1;
    let merges = c.merges;
    online(&mut s, &mut c, 900_000);
    assert_eq!(c.songs(), sorted(&[&kept[1], &kept[2]]));
    assert_eq!(names(&c), ["A", "B"]);
    assert!(!c.profiles.contains_key(LEE_ID));
    assert_eq!(c.v1, [Some("A".to_owned()), None]);
    // Nothing was sent only to be deleted.
    assert_eq!(c.merges - merges, 2);
}

/// The Worker refuses the deletion that is due, for no reason it could name.
fn refuse(s: &mut AppState, c: &mut Cloud, now: &mut u64) {
    loop {
        if let Plan::Send(w) = s.stats_plan(*now).unwrap()
            && matches!(w.op, Op::Erase(_))
        {
            let refused = Err(Error::Reject(Failure::InvalidRecord));
            return s.stats_commit(&w, refused, *now).unwrap();
        }
        assert!(step(s, c, now));
    }
}

#[test]
fn a_refused_deletion_keeps_the_songs_but_not_those_of_a_waiting_clear() {
    for clear in [false, true] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        let song = sing(&mut s, M, "A", 10_000);
        confirm(&mut s, Some(SINGER), 20_000);
        if clear {
            confirm(&mut s, None, 21_000);
        }
        let mut now = 30_000;
        refuse(&mut s, &mut c, &mut now);
        assert_eq!(listed(&s)["A"], clear);
        assert_eq!(settings(&s)["stats_v2"]["erase_rejected"], true);
        // Nobody has to sing again before the song is sent.
        while step(&mut s, &mut c, &mut now) {}
        assert_eq!(c.songs().contains(&&*song), !clear);
        assert_eq!(names(&c).is_empty(), clear);
        assert_eq!(c.merges, usize::from(!clear));
    }
}

#[test]
fn a_song_that_plays_during_two_clears_counts_for_nobody() {
    let mut c = Cloud::with(&[(SINGER, "A")]);
    let mut s = host(&mut c);
    confirm(&mut s, None, 10_000);
    play(&mut s, M, "A", 11_000);
    confirm(&mut s, None, 12_000);
    assert_eq!(stop(&mut s, "A", 20_000), None);
}

#[test]
fn new_singers_are_sent_first() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    sing(&mut s, BOB, "B", 10_000);
    s.stats_recover().unwrap();
    sing(&mut s, LEE, "C", 20_000);
    confirm(&mut s, Some(SINGER), 30_000);
    let mut now = 40_000;
    while c.merges == 0 {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert_eq!(names(&c), ["A", "B", "C"]);
}

#[test]
fn a_full_account_has_room_once_a_deletion_is_confirmed() {
    let mut c = Cloud {
        profiles: remote_profiles(PROFILE_LIMIT),
        ..Cloud::default()
    };
    let mut s = host(&mut c);
    assert_eq!(host_sync(&s)["stats_v2_full"], true);
    let gone = singer(&s, "P9");
    confirm(&mut s, Some(&gone), 10_000);
    assert_eq!(host_sync(&s)["stats_v2_full"], false);
    let song = sing(&mut s, M, "new", 20_000);
    let mut now = online(&mut s, &mut c, 30_000);
    assert_eq!(c.songs(), [&song]);
    assert_eq!(account(&s).delivery.dropped, 0);
    // Somebody new who is singing finds that room only after the deletion.
    let gone = singer(&s, "P8");
    play(&mut s, LEE, "C", now + 10_000);
    now += 50_000;
    confirm(&mut s, Some(&gone), now);
    let a = account(&s);
    assert!(a.sealed.is_empty() && a.delivery.issue.is_none());
    let before = c.merges;
    while step(&mut s, &mut c, &mut now) {}
    assert_eq!((c.deletions, c.merges), (2, before));
    stop(&mut s, "C", now + 1000).unwrap();
    let now = online(&mut s, &mut c, now + 2000);
    assert_eq!(account(&s).delivery.dropped, 1);
    let next = sing(&mut s, LEE, "C", now + 10_000);
    online(&mut s, &mut c, now + 20_000);
    assert_eq!(c.songs(), sorted(&[&song, &next]));
}

#[test]
fn a_name_that_was_never_given_is_not_deleted_from_somebody_else() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    legacy(&mut s, &[("A", 1), ("X", 1)]);
    // Not sent yet when the deletion is confirmed.
    rename(&mut s, SINGER, "X");
    confirm(&mut s, Some(SINGER), 10_000);
    // Meanwhile another Host gives the name to B.
    c.rev += 1;
    let p = c.profiles.get_mut(OTHER).unwrap();
    (p.display_name, p.profile_rev) = ("X".into(), c.rev.to_string());
    online(&mut s, &mut c, 20_000);
    assert_eq!(names(&c), ["X"]);
    assert_eq!(c.v1, [Some("A".to_owned())]);
}

#[test]
fn switching_sync_off_keeps_every_waiting_deletion_and_its_name() {
    let mut c = Cloud::with(&[(OTHER, "B")]);
    let mut s = host(&mut c);
    // The first songs of A are on their way, without a reply.
    sing(&mut s, M, "A", 10_000);
    s.stats_recover().unwrap();
    let mut now = 20_000;
    while account(&s).delivery.failures == 0 {
        c.lose = Some(true);
        assert!(step(&mut s, &mut c, &mut now));
    }
    c.lose = None;
    let id = singer(&s, "A");
    confirm(&mut s, Some(&id), 40_000);
    confirm(&mut s, Some(OTHER), 41_000);
    sing(&mut s, BOB, "B", 42_000);
    let disable = |s: &mut AppState, off: bool| {
        s.sync_change(|sync| {
            Arc::make_mut(sync.accounts.entry("42".into()).or_default()).disabled = off;
            Ok(())
        })
        .unwrap()
    };
    disable(&mut s, true);
    assert!(!account(&s).profiles.contains_key(&id));
    let mut s = restart(&s);
    assert!(matches!(s.stats_plan(50_000), Ok(Plan::Wait(None))));
    assert_eq!(account(&s).delivery.queue.len(), 1);
    assert_eq!(c.epoch(), "1");
    disable(&mut s, false);
    // The receipt was lost, so the Worker names another revision. The user
    // confirms again, and the other deletion goes on.
    online(&mut s, &mut c, 60_000);
    if settings(&s)["stats_v2"]["erase_rejected"] == true {
        confirm(&mut s, Some(&id), 70_000);
        online(&mut s, &mut c, 80_000);
    }
    assert!(c.profiles.is_empty() && c.events.is_empty());
    c.v1.sort();
    assert_eq!(c.v1, [Some("A".to_owned()), Some("B".to_owned())]);
}

/// `confirm` for B, alone or behind the deletion of A.
fn behind(s: &mut AppState, queued: bool) {
    if queued {
        confirm(s, Some(SINGER), 40_000);
    }
    confirm(s, Some(OTHER), 41_000);
}

#[test]
fn a_change_on_another_host_only_delays_a_deletion() {
    for (queued, way) in [false, true]
        .into_iter()
        .flat_map(|q| ["song", "somebody else deleted", "the same one deleted"].map(|w| (q, w)))
    {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B"), (LEE_ID, "C")]);
        let mut two = host(&mut c);
        let mut s = host(&mut c);
        behind(&mut s, queued);
        match way {
            "song" => {
                sing(&mut two, BOB, "B", 30_000);
                online(&mut two, &mut c, 45_000);
                assert_eq!(c.events.len(), 1);
            }
            "somebody else deleted" => c.erase("profile", Some(LEE_ID), 1).unwrap(),
            _ => c.erase("profile", Some(OTHER), 1).unwrap(),
        }
        let later = sing(&mut s, BOB, "B", 50_000);
        let mut s = restart(&s);
        online(&mut s, &mut c, 60_000);
        let shown = settings(&s)["stats_v2"].take();
        assert_eq!(shown["rejected"], Value::Null, "{way}");
        assert_eq!(shown["status"], "ready", "{way}");
        assert!(!c.profiles.contains_key(OTHER), "{way}");
        assert_eq!(c.profiles.contains_key(SINGER), !queued);
        // Up to the confirmation, however often it was sent.
        assert_eq!(c.songs(), [&*later], "{way}");
        assert!(c.erased_ms <= 41_000);
        assert_eq!(c.v1.last().unwrap().as_deref(), Some("B"), "{way}");
    }
}

#[test]
fn a_singer_with_another_name_by_now_is_not_deleted() {
    for queued in [false, true] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        behind(&mut s, queued);
        let later = sing(&mut s, BOB, "B", 50_000);
        let p = c.profiles.get_mut(OTHER).unwrap();
        (p.display_name, p.profile_rev) = ("N".into(), "9".into());
        c.rev += 9;
        online(&mut s, &mut c, 60_000);
        let why = json!({"kind":"profile","label":"B","reason":"renamed"});
        assert_eq!(settings(&s)["stats_v2"]["rejected"], why);
        assert_eq!(settings(&s)["stats_v2"]["erase_rejected"], true);
        assert!(!account(&s).delivery.deleting());
        assert_eq!(c.profiles.contains_key(SINGER), !queued);
        assert!(!listed(&s)["N"]);
        assert_eq!(singer(&s, "N"), OTHER);
        // Whoever sang since is still somebody else.
        assert_eq!(c.events[&later].singer_id, singer(&s, "B"));
        assert!(!c.v1.contains(&Some("B".to_owned())));
    }
}

#[test]
fn a_new_name_of_this_host_does_not_stop_the_deletion() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    legacy(&mut s, &[("B", 1)]);
    rename(&mut s, OTHER, "N");
    // It arrives, and the reply does not.
    c.lose = Some(true);
    let mut now = 30_000;
    while c.lose.is_some() {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert_eq!(account(&s).profiles[OTHER].display_name, "B");
    confirm(&mut s, Some(OTHER), 41_000);
    online(&mut s, &mut c, now + 60_000);
    assert_eq!(settings(&s)["stats_v2"]["rejected"], Value::Null);
    assert_eq!(names(&c), ["A"]);
    assert_eq!(c.v1, [Some("B+N".to_owned())]);
}

#[test]
fn a_deletion_that_never_finds_a_quiet_moment_is_given_up() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    behind(&mut s, true);
    c.restless = true;
    // It waits longer each time, and does not hold up the next one for ever.
    let mut now = 60_000;
    while account(&s).delivery.rejected_erase.is_none() {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert!((250_000..600_000).contains(&now), "{now}");
    let why = json!({"kind":"profile","label":"A","reason":"revision_changed"});
    assert_eq!(settings(&s)["stats_v2"]["rejected"], why);
    c.restless = false;
    online(&mut s, &mut c, now);
    assert_eq!(names(&c), ["A"]);
    assert_eq!(listed(&s), [("A".to_owned(), false)].into());
}

#[test]
fn what_cannot_be_done_during_a_deletion_names_the_reason() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    let song = sing(&mut s, BOB, "B", 10_000);
    online(&mut s, &mut c, 20_000);
    let body = |s: &AppState, more: Value| {
        let v = settings(s);
        let rows = v["stats_v2"]["profiles"].as_array().unwrap();
        let b = rows.iter().find(|p| p["label"] == "B").unwrap();
        let mut body = json!({"confirmed":true,"expected_access_revision":v["access_revision"],
            "expected_rev":v["stats_v2"]["rev"],"profile":b["handle"],"key":b["handle"],
            "display_name":"N","expected_profile_rev":b["profile_rev"]});
        for (k, x) in more.as_object().unwrap() {
            body[k] = x.clone();
        }
        body
    };
    let refused = |s: &mut AppState, action: &str, body: &Value| {
        let e = s.stats_manage(5, action, body, 50_000).unwrap_err();
        (e.status, e.code)
    };
    confirm(&mut s, Some(SINGER), 40_000);
    let pending = (409, "deletion_pending");
    let rename = body(&s, json!({}));
    let (status, code) = refused(&mut s, "stats_rename", &rename);
    assert_eq!((status, &*code), pending);
    let key = access::handle(
        rename["expected_access_revision"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap(),
        &song,
    );
    let event = body(&s, json!({"kind":"event","key":key}));
    let (status, code) = refused(&mut s, "stats_erase", &event);
    assert_eq!((status, &*code), pending);
    // A singer needs no revision.
    let second = body(&s, json!({"kind":"profile"}));
    assert_eq!(second["expected_rev"], Value::Null);
    s.stats_manage(5, "stats_erase", &second, 50_000).unwrap();
    assert_eq!(account(&s).delivery.queue.len(), 1);
    assert_eq!(account(&s).delivery.queue[0].confirmed_ms, 50_000);
    online(&mut s, &mut c, 60_000);
    assert!(c.profiles.is_empty());

    // Before the first read.
    let s = &mut admitted(seed());
    let v = settings(s);
    let rename = json!({"confirmed":true,"profile":"","display_name":"N",
        "expected_profile_rev":"0","expected_access_revision":v["access_revision"]});
    let (status, code) = refused(s, "stats_rename", &rename);
    assert_eq!((status, &*code), (409, "account_not_read"));
}

#[test]
fn one_list_serves_several_deletions_whatever_changes_meanwhile() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B"), (LEE_ID, "C")]);
    let mut s = host(&mut c);
    let v = settings(&s);
    let rows = v["stats_v2"]["profiles"].as_array().unwrap().clone();
    let erase = |s: &mut AppState, name: &str| {
        let p = rows.iter().find(|p| p["label"] == name).unwrap();
        // The list has the revisions from before the first deletion.
        let body = json!({"confirmed":true,"kind":"profile","key":p["handle"],
            "expected_access_revision":v["access_revision"],"expected_rev":v["stats_v2"]["rev"]});
        let answer = s.stats_manage(5, "stats_erase", &body, 40_000);
        answer.map_err(|e| e.code)
    };
    erase(&mut s, "A").unwrap();
    let mut now = 41_000;
    // Between the end of the first deletion and the next image.
    while account(&s).delivery.deleting() {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert!(account(&s).epoch.is_none());
    assert_eq!(listed(&s).len(), 2);
    let row = settings(&s)["stats_v2"]["profiles"][0].take();
    assert_eq!(row["plays"], Value::Null);
    erase(&mut s, "B").unwrap();
    assert_eq!(account(&s).delivery.queue.len(), 1);
    online(&mut s, &mut c, now);
    assert_eq!(names(&c), ["C"]);
    // Somebody who is gone, and a list of an earlier start of the Host.
    assert_eq!(erase(&mut s, "A"), Err("access_changed".to_owned()));
    let mut s = restart(&s);
    s.native_session.state_epoch = "another start".into();
    assert_eq!(erase(&mut s, "C"), Err("access_changed".to_owned()));
    let clear = json!({"confirmed":true,"confirm_clear":true,"kind":"account",
        "expected_access_revision":v["access_revision"]});
    assert!(s.stats_manage(5, "stats_erase", &clear, 50_000).is_err());
    assert!(!account(&s).delivery.deleting());
}

#[test]
fn the_host_finds_a_singer_in_a_later_list_by_the_ref() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    let of = |s: &AppState, name: &str, key: &str| {
        let v = settings(s);
        let rows = v["stats_v2"]["profiles"].as_array().unwrap().iter();
        let mut rows = rows.filter(|p| p["label"] == name);
        let row = rows.next().map(|p| p[key].as_str().unwrap().to_owned());
        assert!(rows.next().is_none());
        row
    };
    let (a, b) = (of(&s, "A", "ref").unwrap(), of(&s, "B", "ref").unwrap());
    assert_ne!(a, b);
    // Another revision, another name and a deletion that waits.
    let (revision, handle) = (
        settings(&s)["access_revision"].clone(),
        of(&s, "A", "handle"),
    );
    s.stats_share("42", 5, true).unwrap();
    assert_ne!(settings(&s)["access_revision"], revision);
    assert_ne!(of(&s, "A", "handle"), handle);
    assert_eq!(of(&s, "A", "ref").unwrap(), a);
    rename(&mut s, OTHER, "Bee");
    let mut now = online(&mut s, &mut c, 30_000);
    assert_eq!(of(&s, "Bee", "ref").unwrap(), b);
    confirm(&mut s, Some(SINGER), now);
    assert_eq!(of(&s, "A", "ref").unwrap(), a);
    // Neither stored nor sent.
    let stored = serde_json::to_string(s.stats_v2_store().unwrap()).unwrap();
    assert!(stored.contains(SINGER) && !stored.contains(&a) && !stored.contains(&b));

    now = online(&mut s, &mut c, now + 1000);
    assert_eq!(of(&s, "A", "ref"), None);
    assert_eq!(of(&s, "Bee", "ref").unwrap(), b);
    // Whoever sings under that name now is somebody else.
    sing(&mut s, M, "A", now + 1000);
    online(&mut s, &mut c, now + 5000);
    let again = of(&s, "A", "ref").unwrap();
    assert!(again != a && again != b);
    assert_eq!(of(&s, "Bee", "ref").unwrap(), b);
    // Another start of the Host.
    s.native_session.state_epoch = "another start".into();
    assert_ne!(of(&s, "Bee", "ref").unwrap(), b);
}

/// Whether joining the singer of another Host can look like a deletion. C is
/// known only here until the other Host adds a C as well.
#[test]
fn a_confirmed_singer_never_joins_another_one() {
    const HOST: bilikara_rust::account_stats::Viewer = bilikara_rust::account_stats::Viewer::Host;
    let found = |s: &AppState, key: &str, value: &str| {
        let v = settings(s)["stats_v2"].take();
        let mut rows = v["profiles"].as_array().unwrap().iter();
        rows.find(|p| p[key] == value).cloned()
    };
    // The deletion of a row: gone, null, or how far it is.
    let row = |s: &AppState, r: &str| found(s, "ref", r).map(|p| p["deletion"].clone());
    let other = |s: &AppState| {
        let revision = s.stats_context(HOST).unwrap().access.revision;
        let p = found(s, "handle", &access::handle(revision, LEE_ID));
        p.map(|p| p["deletion"].clone())
    };
    let add = |c: &mut Cloud| {
        c.profiles.insert(LEE_ID.into(), person("C"));
        c.rev += 1;
    };
    let start = || {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        let song = sing(&mut s, LEE, "C", 30_000);
        let id = singer(&s, "C");
        let r = found(&s, "label", "C").unwrap()["ref"].clone();
        (c, s, song, id, r.as_str().unwrap().to_owned())
    };

    // Confirmed, and waiting while the other C is read.
    let (mut c, mut s, song, id, r) = start();
    confirm(&mut s, Some(SINGER), 40_000);
    confirm(&mut s, Some(&id), 41_000);
    add(&mut c);
    let (mut now, mut both) = (42_000, false);
    while step(&mut s, &mut c, &mut now) {
        match row(&s, &r) {
            Some(d) => {
                assert!(!d.is_null());
                both |= other(&s) == Some(Value::Null);
            }
            None => assert!(!account(&s).profiles.contains_key(&id)),
        }
    }
    assert!(both, "two rows of that name");
    // Exactly the confirmed one is gone, and the other one was never touched.
    assert_eq!((row(&s, &r), other(&s)), (None, Some(Value::Null)));
    let shown = settings(&s)["stats_v2"].take();
    assert_eq!(
        (&shown["deletion"], &shown["rejected"]),
        (&Value::Null, &Value::Null)
    );
    assert!(names(&c) == ["B", "C"] && !c.events.contains_key(&song));

    // Not confirmed yet: joined, and the old list deletes nobody.
    let (mut c, mut s, song, _, r) = start();
    let v = settings(&s);
    let mut rows = v["stats_v2"]["profiles"].as_array().unwrap().iter();
    let key = &rows.find(|p| p["label"] == "C").unwrap()["handle"];
    let body = json!({"confirmed":true,"kind":"profile","key":key,
        "expected_access_revision":v["access_revision"]});
    add(&mut c);
    let now = online(&mut s, &mut c, 40_000);
    assert_eq!((row(&s, &r), other(&s)), (None, Some(Value::Null)));
    let refused = s.stats_manage(5, "stats_erase", &body, now).unwrap_err();
    assert_eq!((refused.status, &*refused.code), (409, "access_changed"));
    assert!(!account(&s).delivery.deleting());
    assert_eq!(c.events[&song].singer_id, LEE_ID);

    // Refused after the first upload was lost. The Worker may know the ID, so
    // C still joins nobody, not even if it refuses one of the songs for good.
    for (spoiled, later) in [(false, false), (true, false), (true, true)] {
        let (mut c, mut s, song, _, r) = start();
        let mut second = (!later).then(|| sing(&mut s, LEE, "C", 33_000));
        s.stats_recover().unwrap();
        c.lose = Some(false);
        let mut now = 35_000;
        while c.lose.is_some() {
            assert!(step(&mut s, &mut c, &mut now));
        }
        let id = singer(&s, "C");
        assert!(account(&s).profiles[&id].sent);
        confirm(&mut s, Some(&id), now);
        c.restless = true;
        while account(&s).delivery.rejected_erase.is_none() {
            assert!(!row(&s, &r).unwrap().is_null());
            assert!(step(&mut s, &mut c, &mut now));
        }
        c.restless = false;
        assert_eq!(row(&s, &r), Some(Value::Null));
        let why = json!({"kind":"profile","label":"C","reason":"revision_changed"});
        assert_eq!(settings(&s)["stats_v2"]["rejected"], why);
        if later {
            second = Some(sing(&mut s, LEE, "C", now));
        }
        let second = second.unwrap();
        assert_eq!(account(&s).unsent().count(), 2);
        assert!(account(&s).unsent().all(|e| e.singer_id == id));
        add(&mut c);
        if spoiled {
            c.refuse.insert(song.clone(), Failure::InvalidEvent);
        }
        // The other C is read before any song is sent.
        s.stats_v2_change("42", 5, |a| {
            a.delivery.needs_pull = true;
            Ok(())
        })
        .unwrap();
        let merges = c.merges;
        while other(&s).is_none() {
            assert!(step(&mut s, &mut c, &mut now));
        }
        assert_eq!((c.merges, row(&s, &r)), (merges, Some(Value::Null)));
        while step(&mut s, &mut c, &mut now) {}
        online(&mut s, &mut c, now);
        assert!(!account(&s).delivery.deleting());
        assert_eq!(c.events.contains_key(&song), !spoiled);
        if !later {
            assert_eq!(row(&s, &r), Some(Value::Null));
            assert_eq!(c.events[&second].singer_id, id);
            continue;
        }
        // The one exception: the other song was in no batch yet. It gets a new
        // ID, which joins. Nothing tells of the refused deletion any more.
        assert_eq!(row(&s, &r), None);
        assert_eq!(c.events[&second].singer_id, LEE_ID);
        assert_eq!(settings(&s)["stats_v2"]["rejected"], Value::Null);
    }
}

#[test]
fn the_host_drives_a_long_deletion_to_its_end() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B"), (LEE_ID, "C")]);
    let mut s = host(&mut c);
    confirm(&mut s, Some(SINGER), 40_000);
    confirm(&mut s, Some(OTHER), 41_000);
    let kept = sing(&mut s, LEE, "C", 42_000);
    // Finished at once.
    let mut now = 50_000;
    while account(&s).profiles.contains_key(SINGER) {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert!(account(&s).delivery.job.is_none());
    assert_eq!(c.stepped, 0);
    // Step by step, and a new start of the Host goes on with the same job.
    c.long = 10;
    while account(&s).delivery.job.is_none() {
        assert!(step(&mut s, &mut c, &mut now));
    }
    let start = now;
    let mut s = restart(&s);
    while account(&s).delivery.job.is_some() {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert_eq!(c.stepped, 10);
    assert!((13_500..=15_000).contains(&(now - start)));
    online(&mut s, &mut c, now);
    assert_eq!(c.epoch(), "3");
    assert_eq!(names(&c), ["C"]);
    assert_eq!(c.songs(), [&*kept]);
}

#[test]
fn a_job_that_vanished_is_checked_against_the_account() {
    for clear in [false, true] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        c.long = 3;
        confirm(&mut s, (!clear).then_some(SINGER), 40_000);
        let mut now = 50_000;
        while account(&s).delivery.job.is_none() {
            assert!(step(&mut s, &mut c, &mut now));
        }
        // It had not deleted A yet, and another Host has added somebody.
        c.tombs.clear();
        c.profiles.insert(SINGER.into(), person("A"));
        c.profiles.insert(LEE_ID.into(), person("C"));
        c.forgot = true;
        let mut s = restart(&s);
        while account(&s).epoch.is_none() {
            assert!(step(&mut s, &mut c, &mut now));
        }
        // Not finished, and A is not offered as somebody who stays.
        assert!(account(&s).delivery.deleting());
        assert!(listed(&s)["A"]);
        assert!(!listed(&s)["C"]);
        online(&mut s, &mut c, now);
        assert_eq!(names(&c), if clear { vec!["C"] } else { vec!["B", "C"] });
        assert_eq!(c.epoch(), "3");
        assert_eq!(c.v1, [(!clear).then(|| "A".to_owned())]);
        assert!(!account(&s).delivery.deleting());
    }
}

#[test]
fn a_job_that_nobody_could_read_and_that_vanished_is_checked_too() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    confirm(&mut s, Some(SINGER), 40_000);
    let mut now = 50_000;
    let work = loop {
        match s.stats_plan(now).unwrap() {
            Plan::Send(w) if matches!(w.op, Op::Erase(_)) => break w,
            Plan::Send(w) => {
                let r = c.serve(&w, now);
                s.stats_commit(&w, r, now).unwrap();
            }
            Plan::Wait(Some(delay)) => now += delay,
            _ => panic!(),
        }
    };
    let Op::Erase(e) = &work.op else { panic!() };
    let blocked = Reply::Blocked(e.request_id.clone());
    s.stats_commit(&work, Ok(blocked), now).unwrap();
    assert_eq!(settings(&s)["stats_v2"]["deletion"]["status"], "blocked");
    // It had deleted nothing.
    c.forgot = true;
    let mut s = restart(&s);
    online(&mut s, &mut c, now);
    assert!(!c.forgot);
    assert_eq!(names(&c), ["B"]);
    assert_eq!(c.epoch(), "2");
    assert_eq!(c.v1, [Some("A".to_owned())]);
}

/// Nothing is sent before the service takes writes again.
fn sleeps(s: &mut AppState, from: u64, until: u64) {
    for now in (from..until).step_by(1_800_000) {
        let Plan::Wait(Some(delay)) = s.stats_plan(now).unwrap() else {
            panic!("a request at {now}")
        };
        assert!((1..=3_600_000).contains(&delay));
    }
}

#[test]
fn a_used_up_day_keeps_the_songs_and_the_statistics() {
    const TOMORROW: u64 = 80_000_000;
    let mut c = Cloud::with(&[(SINGER, "A")]);
    let mut s = host(&mut c);
    assert!(host_sync(&s)["stats_v2_paused_until"].is_null());
    let first = sing(&mut s, M, "A", 10_000);
    c.paused_until = TOMORROW;
    let now = online(&mut s, &mut c, 20_000);
    assert_eq!(c.refused, 1);
    sleeps(&mut s, now, TOMORROW);

    // Neither a new start nor the user tries again, but both read.
    let mut s = restart(&s);
    s.stats_manual(5).unwrap();
    let second = sing(&mut s, M, "A", 30_000_000);
    online(&mut s, &mut c, 40_000_000);
    assert_eq!(account(&s).last_pull_ms, Some(40_000_000));
    assert_eq!(c.refused, 1);
    let v = host_sync(&s);
    assert_eq!(v["stats_v2_status"], "ready");
    assert_eq!(v["stats_v2_paused_until"], TOMORROW);
    assert_eq!(settings(&s)["stats_v2"]["paused_until"], TOMORROW);
    assert_eq!(v["unsent_songs"], 2);

    online(&mut s, &mut c, TOMORROW);
    assert_eq!(c.refused, 1);
    assert_eq!(c.songs(), sorted(&[&first, &second]));
    assert!(host_sync(&s)["stats_v2_paused_until"].is_null());
    // A clock that was wrong does not stop everything for years.
    let third = sing(&mut s, M, "A", 90_000_000);
    s.stats_v2_change("42", 5, |a| {
        a.delivery.paused_until = Some(u64::MAX);
        a.delivery.retry_at = u64::MAX;
        a.delivery.merge_at = u64::MAX;
        Ok(())
    })
    .unwrap();
    online(&mut s, &mut c, 100_000_000);
    assert_eq!(c.songs(), sorted(&[&first, &second, &third]));
    // Nor does a wrong answer to a read, and it is not asked again at once.
    s.stats_v2_change("42", 5, |a| {
        a.delivery.needs_pull = true;
        Ok(())
    })
    .unwrap();
    let Plan::Send(w) = s.stats_plan(110_000_000).unwrap() else {
        panic!()
    };
    s.stats_commit(&w, Err(Error::Paused(u64::MAX)), 110_000_000)
        .unwrap();
    sleeps(&mut s, 110_000_000, 200_000_000);
    assert!(matches!(s.stats_plan(200_000_001), Ok(Plan::Send(_))));
}

#[test]
fn a_used_up_day_stops_neither_names_nor_deletions() {
    const TOMORROW: u64 = 80_000_000;
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    c.paused_until = TOMORROW;
    sing(&mut s, M, "A", 10_000);
    let kept = sing(&mut s, BOB, "B", 20_000);
    let new = sing(&mut s, LEE, "C", 30_000);
    // The songs cannot arrive today. C has to be known before the deletion.
    confirm(&mut s, Some(SINGER), 40_000);
    let mut now = 50_000;
    while names(&c).contains(&"A") {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert!(now < 60_000, "{now}");
    assert_eq!(names(&c), ["B", "C"]);
    while step(&mut s, &mut c, &mut now) {}
    rename(&mut s, OTHER, "D");
    online(&mut s, &mut c, now);
    assert_eq!(names(&c), ["C", "D"]);
    assert_eq!(c.refused, 1);
    let v = host_sync(&s);
    assert_eq!(v["stats_v2_status"], "ready");
    assert_eq!(v["stats_v2_paused_until"], TOMORROW);
    assert_eq!(v["unsent_songs"], 2);

    // Later that day nothing is taken any more. A name asks once.
    c.closed = true;
    rename(&mut s, OTHER, "E");
    now = online(&mut s, &mut c, 40_000_000);
    assert_eq!(c.refused, 2);
    s.stats_manual(5).unwrap();
    now = online(&mut s, &mut c, now);
    sleeps(&mut s, now, TOMORROW);
    assert_eq!(c.refused, 2);
    online(&mut s, &mut c, TOMORROW);
    assert_eq!(names(&c), ["C", "E"]);
    assert_eq!(c.songs(), sorted(&[&kept, &new]));
    assert_eq!(c.refused, 2);
    assert_eq!(account(&s).delivery.dropped, 0);
}

#[test]
fn a_deletion_goes_on_when_a_new_singer_is_refused() {
    for full in [false, true] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        (c.paused_until, c.full) = (if full { 0 } else { 80_000_000 }, full);
        sing(&mut s, LEE, "C", 30_000);
        confirm(&mut s, Some(SINGER), 40_000);
        confirm(&mut s, Some(OTHER), 41_000);
        let mut now = 50_000;
        let mut asked = 0;
        while !c.profiles.is_empty() {
            if let Plan::Send(w) = s.stats_plan(now).unwrap()
                && matches!(&w.op, Op::Merge(b) if b.registers())
            {
                asked += 1;
                let refusal = if full {
                    Error::StorageFull(0)
                } else {
                    Error::Paused(1_000_000)
                };
                s.stats_commit(&w, Err(refusal), now).unwrap();
            }
            assert!(step(&mut s, &mut c, &mut now));
        }
        assert!(now < 70_000, "{now}");
        // Once for each deletion.
        assert_eq!(asked, 2);
        assert_eq!(c.deletions, 2);
        assert_eq!(host_sync(&s)["unsent_songs"], 1);
        assert!(!account(&s).sealed.iter().any(|b| b.registers()));
    }
}

#[test]
fn a_deletion_waits_for_the_next_day_wherever_it_was() {
    const TOMORROW: u64 = 80_000_000;
    // The songs of C, then C without songs, then the deletion.
    for (at, refused) in [("uploads", 3), ("erase", 1), ("step", 1)] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        sing(&mut s, M, "A", 10_000);
        let known = sing(&mut s, BOB, "B", 20_000);
        // Nobody has heard of C, whose song has to arrive before the deletion.
        let new = sing(&mut s, LEE, "C", 30_000);
        confirm(&mut s, Some(SINGER), 40_000);
        c.long = 3;
        let mut now = 50_000;
        loop {
            let d = &account(&s).delivery;
            if match at {
                "uploads" => true,
                "erase" => d.erase.is_some() && !d.preparing_profile,
                _ => d.job.is_some(),
            } {
                break;
            }
            assert!(step(&mut s, &mut c, &mut now));
        }
        (c.paused_until, c.closed) = (TOMORROW, true);
        while step(&mut s, &mut c, &mut now) {}
        assert_eq!(c.refused, refused, "{at}");
        sleeps(&mut s, now, TOMORROW);
        let mut s = restart(&s);
        s.stats_arm_drain(now);
        sleeps(&mut s, now, TOMORROW);
        // Once the service has taken the deletion, the singer is gone here.
        assert_eq!(listed(&s).get("A"), (at != "step").then_some(&true));
        assert_eq!(host_sync(&s)["stats_v2_status"], "deleting");
        // It has begun, and is not back among those that wait for their turn.
        assert_eq!(settings(&s)["stats_v2"]["deletion"]["waiting"], 0, "{at}");
        let later = sing(&mut s, BOB, "B", 60_000_000);

        now = TOMORROW;
        while step(&mut s, &mut c, &mut now) {}
        online(&mut s, &mut c, now);
        assert_eq!(c.refused, refused, "{at}");
        assert_eq!(names(&c), ["B", "C"], "{at}");
        assert_eq!(c.songs(), sorted(&[&known, &new, &later]), "{at}");
        assert_eq!(account(&s).delivery.dropped, 0);
        assert!(!account(&s).delivery.deleting());
    }
}

#[test]
fn a_deletion_that_arrived_without_a_reply_may_be_refused_afterwards() {
    const TOMORROW: u64 = 80_000_000;
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    let song = sing(&mut s, BOB, "B", 20_000);
    confirm(&mut s, Some(SINGER), 40_000);
    c.lose_erase = true;
    let mut now = 50_000;
    while c.deletions == 0 {
        assert!(step(&mut s, &mut c, &mut now));
    }
    (c.paused_until, c.closed) = (TOMORROW, true);
    while step(&mut s, &mut c, &mut now) {}
    assert_eq!(c.refused, 1);
    now = TOMORROW;
    while step(&mut s, &mut c, &mut now) {}
    online(&mut s, &mut c, now);
    assert_eq!(names(&c), ["B"]);
    assert_eq!((c.deletions, c.refused), (1, 1));
    assert_eq!(c.songs(), [&song]);
    assert!(!account(&s).delivery.deleting());
    assert_eq!(account(&s).delivery.dropped, 0);
}

#[test]
fn a_deletion_spares_the_first_song_of_somebody_new() {
    const NOW: u64 = 10_000_000;
    // The clock of the Worker is slow, right or fast.
    for clock_off in [5000, 0, -5000] {
        for (who, member) in [("A", M), ("B", BOB), ("C", LEE)] {
            for from in [NOW - 100, NOW - 240_000, NOW - 7_200_000] {
                let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
                (c.clock_off, c.delay) = (clock_off, 300);
                let mut s = host(&mut c);
                play(&mut s, member, who, from);
                confirm(&mut s, Some(SINGER), NOW);
                let erase = account(&s).delivery.erase.clone().unwrap();
                assert_eq!(erase.confirmed_ms, NOW);
                let mut now = NOW;
                while step(&mut s, &mut c, &mut now) {}
                // Only somebody new has to go first.
                assert_eq!(c.merges, usize::from(who == "C"));
                assert_eq!(names(&c).contains(&"C"), who == "C");
                assert!(!names(&c).contains(&"A"));
                assert!(now < NOW + 10_000);
                let song = stop(&mut s, who, now + 1000);
                assert_eq!(song.is_none(), who == "A");
                online(&mut s, &mut c, now + 2000);
                assert_eq!(c.songs(), song.iter().collect::<Vec<_>>());
                assert_eq!(names(&c).len(), if who == "C" { 2 } else { 1 });
                assert_eq!(account(&s).delivery.dropped, 0);
            }
        }
    }
    // Whoever is registered goes first after a restart as well.
    let mut c = Cloud::with(&[(SINGER, "A")]);
    let mut s = host(&mut c);
    play(&mut s, LEE, "C", NOW - 240_000);
    confirm(&mut s, Some(SINGER), NOW);
    let mut s = restart(&s);
    s.stats_arm_drain(NOW);
    let mut now = NOW;
    while !names(&c).contains(&"C") {
        assert_eq!(c.deletions, 0, "deleted before C was known");
        assert!(step(&mut s, &mut c, &mut now));
    }
    while step(&mut s, &mut c, &mut now) {}
    assert_eq!(names(&c), ["C"]);
    // Songs that wait here name their singer to the Worker already.
    let mut c = Cloud::with(&[(SINGER, "A")]);
    let mut s = host(&mut c);
    let first = sing(&mut s, LEE, "C", NOW - 400_000);
    play(&mut s, LEE, "C", NOW - 100_000);
    confirm(&mut s, Some(SINGER), NOW);
    let mut now = NOW;
    while step(&mut s, &mut c, &mut now) {}
    assert_eq!((c.deletions, c.merges), (1, 1));
    let second = stop(&mut s, "C", now + 1000).unwrap();
    online(&mut s, &mut c, now + 2000);
    assert_eq!(c.songs(), sorted(&[&first, &second]));
    // Nobody is spared when everybody is deleted.
    let mut c = Cloud::with(&[(SINGER, "A")]);
    let mut s = host(&mut c);
    play(&mut s, LEE, "C", NOW - 240_000);
    confirm(&mut s, None, NOW);
    online(&mut s, &mut c, NOW);
    assert_eq!(stop(&mut s, "C", NOW + 1000), None);
    assert_eq!((c.merges, names(&c).len()), (0, 0));
}

#[test]
fn whoever_sings_when_a_waiting_deletion_begins_goes_first_as_well() {
    const NOW: u64 = 10_000_000;
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    (c.clock_off, c.delay, c.long) = (-5000, 300, 3);
    let mut s = host(&mut c);
    confirm(&mut s, Some(SINGER), NOW);
    let mut now = NOW;
    while c.deletions == 0 {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert_eq!(c.merges, 0);
    play(&mut s, LEE, "C", now + 10_000);
    now += 60_000;
    confirm(&mut s, Some(OTHER), now);
    while step(&mut s, &mut c, &mut now) {}
    assert_eq!((c.deletions, c.merges), (2, 1));
    let song = stop(&mut s, "C", now + 1000).unwrap();
    online(&mut s, &mut c, now + 2000);
    assert_eq!(c.songs(), [&song]);
    assert_eq!(names(&c), ["C"]);

    // Before everybody is deleted, nobody is added.
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    c.long = 3;
    let mut s = host(&mut c);
    confirm(&mut s, Some(SINGER), NOW);
    let mut now = NOW;
    while c.deletions == 0 {
        assert!(step(&mut s, &mut c, &mut now));
    }
    confirm(&mut s, None, now);
    play(&mut s, LEE, "C", now + 10);
    while c.deletions < 2 {
        assert!(!listed(&s).contains_key("C"));
        assert!(step(&mut s, &mut c, &mut now));
    }
    let song = stop(&mut s, "C", now + 1000).unwrap();
    online(&mut s, &mut c, now + 2000);
    assert_eq!((c.songs(), names(&c)), (vec![&*song], vec!["C"]));
}

#[test]
fn somebody_new_who_is_singing_joins_the_singer_of_another_host() {
    const NOW: u64 = 10_000_000;
    let mut c = Cloud::with(&[(SINGER, "A")]);
    c.delay = 300;
    let mut s = host(&mut c);
    c.profiles.insert(OTHER.into(), person("C"));
    c.rev += 1;
    play(&mut s, LEE, "C", NOW - 240_000);
    confirm(&mut s, Some(SINGER), NOW);
    let mut now = NOW;
    while step(&mut s, &mut c, &mut now) {}
    assert_eq!((c.deletions, c.merges), (1, 0));
    let song = stop(&mut s, "C", now + 1000).unwrap();
    online(&mut s, &mut c, now + 2000);
    assert_eq!(c.events[&song].singer_id, OTHER);
    assert_eq!(names(&c), ["C"]);
}

#[test]
fn the_deletion_goes_on_if_somebody_new_who_is_singing_is_refused() {
    const NOW: u64 = 10_000_000;
    for full in [false, true] {
        let mut c = Cloud::with(&[(SINGER, "A")]);
        c.delay = 300;
        let mut s = host(&mut c);
        play(&mut s, LEE, "C", NOW - 240_000);
        confirm(&mut s, Some(SINGER), NOW);
        let w = send(&mut s, NOW);
        let w = if matches!(w.op, Op::Pull) {
            let r = c.serve(&w, NOW);
            s.stats_commit(&w, r, NOW).unwrap();
            send(&mut s, NOW)
        } else {
            w
        };
        assert!(matches!(&w.op, Op::Merge(b) if b.registers()));
        let refusal = if full {
            Error::StorageFull(0)
        } else {
            Error::Paused(1_000_000)
        };
        s.stats_commit(&w, Err(refusal), NOW).unwrap();
        let mut now = NOW;
        while step(&mut s, &mut c, &mut now) {}
        assert_eq!((c.deletions, c.merges), (1, 0));
        assert!(names(&c).is_empty());
        // This one is lost. The next song is not.
        stop(&mut s, "C", now + 1000).unwrap();
        let now = online(&mut s, &mut c, now + 30_000_000);
        assert_eq!(account(&s).delivery.dropped, 1);
        let next = sing(&mut s, LEE, "C", now + 10_000);
        online(&mut s, &mut c, now + 20_000);
        assert_eq!(c.songs(), [&next]);
    }
}

#[test]
fn new_singers_go_before_the_deletions_of_the_next_day() {
    const TOMORROW: u64 = 80_000_000;
    for full in [false, true] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        // Nothing at all is taken today, not even a name without songs.
        (c.paused_until, c.closed, c.full) = (TOMORROW, true, full);
        let first = sing(&mut s, LEE, "C", 30_000);
        confirm(&mut s, Some(SINGER), 40_000);
        let mut now = 50_000;
        while step(&mut s, &mut c, &mut now) {}
        let second = sing(&mut s, M, "D", 50_000_000);
        confirm(&mut s, Some(OTHER), 60_000_000);
        let third = sing(&mut s, BOB, "E", 70_000_000);
        let mut s = restart(&s);
        s.stats_arm_drain(70_002_000);
        sleeps(&mut s, 70_002_000, TOMORROW);
        // The songs of C, then C without songs, then the deletion.
        assert_eq!(c.refused, 3);
        assert_eq!(names(&c), ["A", "B"]);

        now = TOMORROW;
        while !names(&c).contains(&"C") {
            assert_eq!(c.deletions, 0, "deleted before C was known");
            assert!(step(&mut s, &mut c, &mut now));
        }
        while !names(&c).contains(&"D") {
            assert!(c.deletions < 2, "deleted before D was known");
            assert!(step(&mut s, &mut c, &mut now));
        }
        while step(&mut s, &mut c, &mut now) {}
        c.full = false;
        online(&mut s, &mut c, now + 25_000_000);
        assert_eq!(names(&c), ["C", "D", "E"]);
        assert_eq!(c.erased_ms, 60_000_000);
        assert_eq!(c.songs(), sorted(&[&first, &second, &third]));
        assert_eq!(account(&s).delivery.dropped, 0);
        assert_eq!(host_sync(&s)["unsent_songs"], 0);
    }
}

#[test]
fn without_room_songs_wait_here_and_deletions_go_on() {
    const HOUR: u64 = 3_600_000;
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    let gone = sing(&mut s, M, "A", 10_000);
    let kept = sing(&mut s, BOB, "B", 20_000);
    assert_eq!(host_sync(&s)["stats_v2_storage_full"], false);
    c.full = true;
    let now = online(&mut s, &mut c, 30_000);
    assert_eq!(c.refused, 1);
    let mut s = restart(&s);
    s.stats_manual(5).unwrap();
    let now = online(&mut s, &mut c, now);
    sleeps(&mut s, now, 30_000 + 6 * HOUR);
    assert_eq!(c.refused, 1);
    let v = host_sync(&s);
    assert_eq!(v["stats_v2_status"], "ready");
    assert_eq!(v["stats_v2_storage_full"], true);
    assert_eq!(settings(&s)["stats_v2"]["storage_full"], true);
    // This one is not over tomorrow.
    assert!(v["stats_v2_paused_until"].is_null());
    assert_eq!(v["unsent_songs"], 2);

    // Nobody waits two minutes for uploads that cannot arrive. C is new, and
    // without the name in the cloud the song would be refused afterwards.
    let new = sing(&mut s, LEE, "C", 40_000);
    confirm(&mut s, Some(SINGER), HOUR);
    let mut now = HOUR + 1000;
    while account(&s).profiles.contains_key(SINGER) {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert!(now < HOUR + 10_000);
    while step(&mut s, &mut c, &mut now) {}
    assert_eq!(names(&c), ["B", "C"]);
    assert_eq!(c.refused, 1);
    assert_eq!(host_sync(&s)["unsent_songs"], 2);
    // A new name is no song.
    rename(&mut s, OTHER, "D");
    online(&mut s, &mut c, now);
    assert_eq!(names(&c), ["C", "D"]);
    assert_eq!(c.refused, 1);
    assert_eq!(host_sync(&s)["stats_v2_storage_full"], true);

    // Asked again, still full, then there is room.
    now = 7 * HOUR;
    online(&mut s, &mut c, now);
    assert_eq!(c.refused, 2);
    sleeps(&mut s, now + 60_000, now + 6 * HOUR);
    c.full = false;
    online(&mut s, &mut c, now + 6 * HOUR + 60_000);
    assert_eq!(c.songs(), sorted(&[&kept, &new]));
    assert_eq!(names(&c), ["C", "D"]);
    assert!(!c.songs().contains(&&*gone));
    assert_eq!(account(&s).delivery.dropped, 0);
    // The next song has not been refused.
    sing(&mut s, BOB, "D", 14 * HOUR);
    assert_eq!(host_sync(&s)["stats_v2_storage_full"], false);

    // Nobody waits for room once the songs are deleted.
    let mut c = Cloud::with(&[(SINGER, "A")]);
    let mut s = host(&mut c);
    sing(&mut s, M, "A", 10_000);
    c.full = true;
    let now = online(&mut s, &mut c, 30_000);
    assert_eq!(host_sync(&s)["stats_v2_storage_full"], true);
    confirm(&mut s, Some(SINGER), now + 1000);
    online(&mut s, &mut c, now + 2000);
    assert!(account(&s).delivery.full_until.is_some());
    assert_eq!(host_sync(&s)["stats_v2_storage_full"], false);
}

#[test]
fn a_deletion_that_finds_no_room_is_kept() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    confirm(&mut s, Some(SINGER), 40_000);
    c.stuck = true;
    let mut now = 50_000;
    while step(&mut s, &mut c, &mut now) {}
    assert_eq!(c.refused, 1);
    let mut s = restart(&s);
    s.stats_arm_drain(now);
    for t in (now..now + 21_000_000).step_by(1_800_000) {
        assert!(matches!(s.stats_plan(t), Ok(Plan::Wait(Some(_)))));
    }
    assert!(listed(&s)["A"]);
    c.stuck = false;
    now += 21_600_000;
    while step(&mut s, &mut c, &mut now) {}
    assert_eq!(names(&c), ["B"]);
    assert_eq!(c.refused, 1);

    // Nor is a name tried again and again.
    c.stuck = true;
    rename(&mut s, OTHER, "D");
    while step(&mut s, &mut c, &mut now) {}
    assert_eq!(c.refused, 2);
    sleeps(&mut s, now, now + 21_000_000);
    c.stuck = false;
    online(&mut s, &mut c, now + 21_600_000);
    assert_eq!(names(&c), ["D"]);
}

/// The v1 singers that the list of the Host gets.
fn older(s: &AppState) -> Vec<String> {
    let view = &s.sync_store().unwrap().accounts["42"].view;
    let mut v = json!({"view":view});
    s.stats_settings(&mut v).unwrap();
    let rows = v["view"]["singers"].as_array().unwrap().iter();
    let mut names: Vec<_> = rows.map(|s| s["display_name"].as_str().unwrap()).collect();
    names.sort();
    names.into_iter().map(Into::into).collect()
}

#[test]
fn nobody_is_listed_again_while_their_older_records_are_being_deleted() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    legacy(&mut s, &[("A", 1), ("B", 1), ("Old", 1), ("Z", 1)]);
    // v1 still has two names of A.
    s.stats_v2_change("42", 5, |a| {
        let old = delivery::OldName {
            name: "Old".into(),
            renamed: false,
            left: BTreeSet::from(["Old".to_owned()]),
        };
        a.delivery.old_names.insert(SINGER.into(), old);
        Ok(())
    })
    .unwrap();
    assert_eq!(older(&s), ["A", "B", "Old", "Z"]);
    c.v1_down = true;
    confirm(&mut s, Some(SINGER), 40_000);
    assert_eq!(older(&s), ["B", "Z"]);
    let mut now = 50_000;
    while account(&s).profiles.contains_key(SINGER) || account(&s).epoch.is_none() {
        assert!(step(&mut s, &mut c, &mut now));
    }
    let mut s = restart(&s);
    assert!(account(&s).delivery.legacy.is_some());
    assert_eq!(older(&s), ["B", "Z"]);
    // Somebody else has the name by now.
    sing(&mut s, M, "A", 60_000);
    assert_eq!(older(&s), ["A", "B", "Z"]);

    confirm(&mut s, None, 70_000);
    assert!(older(&s).is_empty());
    sing(&mut s, M, "B", 80_000);
    assert_eq!(older(&s), ["B"]);
    c.v1_down = false;
    online(&mut s, &mut c, 9_000_000);
    assert!(!account(&s).delivery.deleting());
    // The test does not delete them in v1.
    assert_eq!(older(&s).len(), 4);
    // An account without records stays without them.
    let mut v = json!({"view":null});
    s.stats_settings(&mut v).unwrap();
    assert_eq!(v["view"], Value::Null);
}

#[test]
fn older_songs_stay_with_whoever_gave_the_name_up() {
    for delete in [
        "new",
        "old",
        "both",
        "old first",
        "elsewhere",
        "renamed",
        "gone",
    ] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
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
        // Before v1 could follow, somebody new sings as A.
        sing(&mut s, M, "A", 40_000);
        online(&mut s, &mut c, 50_000);
        unread(&mut s, false);
        let mut s = restart(&s);
        online(&mut s, &mut c, 60_000);
        let new = singer(&s, "A");
        let songs = |s: &AppState| {
            let v = settings(s);
            let rows = v["stats_v2"]["profiles"].as_array().unwrap().iter();
            let row = |p: &Value| {
                let name = p["label"].as_str().unwrap().to_owned();
                (name, p["legacy_plays"].as_u64().unwrap())
            };
            rows.map(row).collect::<BTreeMap<_, _>>()
        };
        let all = |rows: &[(&str, u64)]| rows.iter().map(|(n, c)| ((*n).to_owned(), *c)).collect();
        assert_eq!(songs(&s), all(&[("A", 0), ("B", 0), ("N", 2)]));
        let left = json!({"old_name":"A","renamed":false});
        assert_eq!(followed(&s, SINGER), left);
        assert_eq!(previous_names(&s), ["A"]);

        // Choosing the name does not lead to the older record.
        let version = s.data.as_ref().unwrap().users_version();
        let bound = |s: &AppState| s.sync_store().unwrap().accounts["42"].bindings.clone();
        let before = bound(&s);
        s.sync_bind_name("A", &version, Some(BOB), 65_000).unwrap();
        assert_eq!(account(&s).bindings[BOB], new);
        assert_eq!(bound(&s), before);

        match delete {
            "new" => {
                confirm(&mut s, Some(&new), 70_000);
                assert_eq!(older(&s), ["A"]);
                online(&mut s, &mut c, 80_000);
                assert!(c.v1.is_empty());
                // Nobody has the name any more, so v1 follows.
                assert_eq!(previous_names(&s), ["N"]);
                assert_eq!(songs(&s), all(&[("B", 0), ("N", 2)]));
            }
            "old" => {
                confirm(&mut s, Some(SINGER), 70_000);
                online(&mut s, &mut c, 80_000);
                assert_eq!(c.v1, [Some("A+N".to_owned())]);
                assert_eq!(names(&c), ["A", "B"]);
                assert!(account(&s).delivery.old_names.is_empty());
            }
            "both" => {
                confirm(&mut s, Some(&new), 70_000);
                confirm(&mut s, Some(SINGER), 71_000);
                online(&mut s, &mut c, 80_000);
                assert_eq!(c.v1, [Some("A+N".to_owned())]);
                assert_eq!(names(&c), ["B"]);
            }
            "old first" => {
                // The name is free again before the next deletion begins, and
                // the account is not read in between.
                confirm(&mut s, Some(SINGER), 70_000);
                confirm(&mut s, Some(&new), 71_000);
                online(&mut s, &mut c, 80_000);
                assert_eq!(c.v1, ["A+N", "A"].map(|n| Some(n.to_owned())));
                assert_eq!(names(&c), ["B"]);
            }
            "renamed" => {
                // The records do not go along with the new one either.
                rename(&mut s, &new, "Z");
                let now = online(&mut s, &mut c, 70_000);
                online(&mut s, &mut c, now + 1000);
                assert_eq!(songs(&s), all(&[("B", 0), ("N", 2), ("Z", 0)]));
                assert_eq!(previous_names(&s), ["N"]);
                confirm(&mut s, Some(&new), 170_000);
                online(&mut s, &mut c, 180_000);
                assert_eq!(c.v1, [Some("Z".to_owned())]);
                assert_eq!(previous_names(&s), ["N"]);
            }
            "gone" => {
                // Another Host deletes N, and this one deletes nobody. The
                // name is not hidden any longer.
                c.erase("profile", Some(SINGER), 70_000).unwrap();
                online(&mut s, &mut c, 80_000);
                assert!(account(&s).delivery.old_names.is_empty());
                assert_eq!(songs(&s), all(&[("A", 2), ("B", 0)]));
            }
            _ => {
                // Another Host deletes N first, while this one still waits.
                confirm(&mut s, Some(OTHER), 70_000);
                confirm(&mut s, Some(SINGER), 71_000);
                c.profiles.remove(SINGER);
                c.tombs.insert(SINGER.into());
                c.deletions += 1;
                c.rev += 1;
                online(&mut s, &mut c, 80_000);
                let v1 = ["B", "A+N"].map(|n| Some(n.to_owned()));
                assert_eq!(c.v1, v1);
                assert_eq!(names(&c), ["A"]);
                assert!(account(&s).delivery.old_names.is_empty());
            }
        }
    }
}

#[test]
fn an_open_list_hears_once_that_the_next_deletion_has_begun() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut s = host(&mut c);
    confirm(&mut s, Some(SINGER), 40_000);
    confirm(&mut s, Some(OTHER), 41_000);
    let seen = |s: &AppState| {
        let v = settings(s);
        let rows = v["stats_v2"]["profiles"].as_array().unwrap();
        let b = rows.iter().find(|p| p["label"] == "B").unwrap();
        (b["deletion"].clone(), v["access_revision"].clone())
    };
    let mut now = 50_000;
    let mut before = seen(&s);
    while before.0 == "waiting" {
        assert!(step(&mut s, &mut c, &mut now));
        let after = seen(&s);
        assert!(after.0 == before.0 || after.1 != before.1);
        before = after;
    }
    assert_eq!(before.0, "running");
    // Another Host is faster, so there is a new image, and `plays` with it.
    // Repeating the deletion after that is nothing new.
    c.restless = true;
    while account(&s).epoch.is_none() {
        assert!(step(&mut s, &mut c, &mut now));
        assert_eq!(seen(&s).0, "running");
    }
    let before = seen(&s);
    let tries = |s: &AppState| {
        let d = &account(s).delivery;
        let waiting = d.queue.first().map(|w| w.tries);
        d.erase.as_ref().map(|e| e.tries).or(waiting).unwrap()
    };
    while tries(&s) < 4 {
        assert!(step(&mut s, &mut c, &mut now));
        assert_eq!(seen(&s), before);
    }
}

#[test]
fn the_clock_of_the_host_does_not_move_the_end_of_a_deletion() {
    let real = 1_790_000_000_000u64;
    let shared = fixture();
    let rows = shared["erase_time"].as_array().unwrap();
    assert_eq!(rows.len(), 9);
    for row in rows {
        let ms = |k: &str| row[k].as_i64().unwrap();
        let mut c = Cloud::with(&[(SINGER, "A")]);
        c.clock_off = ms("clock_off_ms");
        let mut s = host(&mut c);
        let here = real.checked_add_signed(c.clock_off).unwrap();
        confirm(&mut s, Some(SINGER), here);
        let mut s = restart(&s);
        let mut now = here.checked_add_signed(ms("waited_ms")).unwrap();
        while c.epoch() == "1" {
            assert!(step(&mut s, &mut c, &mut now));
        }
        // A song that is still on another Host whose clock is right.
        let song = real.checked_add_signed(ms("song_after_confirm_ms"));
        let accepted = i64::from(song.unwrap() >= c.erased_ms);
        assert_eq!(accepted, ms("accepted"), "{}", row["case"]);
    }
}

/// `Cloud` answers like the service.
#[test]
fn both_limits_of_the_service_follow_the_contract() {
    let v: Value = serde_json::from_str(include_str!(
        "../../../../../../../tests/fixtures/account_stats_v2/delivery.json"
    ))
    .unwrap();
    let rows = v["service_limits"].as_array().unwrap();
    assert_eq!(rows.len(), 15);
    for row in rows {
        let mut c = Cloud::with(&[(SINGER, "A")]);
        let mut s = host(&mut c);
        sing(&mut s, LEE, "C", 10_000);
        s.stats_recover().unwrap();
        let songs = account(&s).sealed[0].clone();
        let register = Batch::new("1", songs.parents.clone(), vec![]).unwrap();
        confirm(&mut s, Some(SINGER), 20_000);
        let erase = account(&s).delivery.erase.clone().unwrap();
        let id = erase.request_id.clone();
        match row["state"].as_str().unwrap() {
            "uploads stopped for today" => c.paused_until = 80_000_000,
            "all v2 writes stopped for today" => (c.paused_until, c.closed) = (80_000_000, true),
            "storage full" => c.full = true,
            state => panic!("{state}"),
        }
        let op = match row["request"].as_str().unwrap() {
            "songs" => Op::Merge(songs),
            "register" => Op::Merge(register),
            "erase" => Op::Erase(erase),
            "push" => Op::Step(id),
            "read" => Op::Pull,
            request => panic!("{request}"),
        };
        let mut w = loop {
            if let Plan::Send(w) = s.stats_plan(30_000).unwrap() {
                break w;
            }
        };
        w.op = op;
        let status = match c.serve(&w, 30_000) {
            Ok(_) => 200,
            Err(Error::Paused(_)) => 429,
            Err(Error::StorageFull(_)) => 507,
            Err(e) => panic!("{row} {e:?}"),
        };
        assert_eq!(row["status"], status, "{row}");
    }
}
