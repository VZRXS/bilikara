// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use std::time::Duration;

fn cloud() -> Rows {
    Rows {
        singers: vec![singer(1)],
        songs: vec![song(0)],
        ..Default::default()
    }
}

fn waiting() -> Store {
    let mut s = Store {
        root: "https://fixture.invalid".into(),
        ..Default::default()
    };
    s.login(Some("42".into()), "pending");
    let a = s.account_mut().unwrap();
    a.needs_pull = true;
    let id = singer(2).singer_id;
    a.record(Rows {
        singers: vec![Singer {
            display_name: singer(1).display_name,
            name_updated_at: 10,
            last_used_at: 11,
            ..singer(2)
        }],
        songs: vec![Song {
            singer_id: id.clone(),
            ..song(1)
        }],
        ..Default::default()
    });
    a.bindings.insert("member".into(), id);
    a.seal();
    s.request("playing", "member", "alias", 12);
    s.request("waiting", "member", "alias", 13);
    s.account_mut().unwrap().record(Rows {
        songs: vec![Song {
            singer_id: singer(2).singer_id,
            ..song(2)
        }],
        ..Default::default()
    });
    s
}

fn verify(s: &Store, merged: bool) {
    let a = &s.accounts["42"];
    let id = if merged { singer(1) } else { singer(2) }.singer_id;
    assert_eq!(
        a.view
            .singers
            .iter()
            .filter(|p| p.singer_id == singer(2).singer_id)
            .count(),
        usize::from(!merged)
    );
    assert_eq!(a.view.songs.len(), 3);
    assert_eq!(
        a.view
            .songs
            .iter()
            .filter(|p| p.singer_id == singer(1).singer_id)
            .count(),
        if merged { 3 } else { 1 }
    );
    assert_eq!(
        a.view
            .songs
            .iter()
            .filter(|p| p.singer_id == singer(2).singer_id)
            .count(),
        if merged { 0 } else { 2 }
    );
    assert_eq!(a.bindings["member"], id);
    for item in ["playing", "waiting"] {
        assert_eq!(s.items[item].singer_id, id);
    }
    for (i, b) in [&a.sealed[0], &a.draft].iter().enumerate() {
        assert_eq!(b.songs.len(), 1);
        assert_eq!(b.songs[0].event_id, song(i + 1).event_id);
        assert_eq!(b.songs[0].singer_id, id);
        if merged {
            assert_eq!(b.singers.len(), 1);
            assert_eq!(b.singers[0].name_updated_at, 1);
            assert_eq!(b.singers[0].display_name, singer(1).display_name);
        }
    }
    assert!(s.validate());
}

#[test]
fn a_deleted_confirmed_profile_cannot_donate_pending_plays_to_its_namesake() {
    // The old ID was in a successful GET. Another device deletes it and
    // creates an unrelated singer with exactly the same display name.
    let mut s = Store {
        root: "https://fixture.invalid".into(),
        ..Default::default()
    };
    s.login(Some("42".into()), "pending");
    s.restore_account(cloud(), Instant::now(), false);
    let old = singer(1);
    for i in 1..=2 {
        s.request(&format!("item-{i}"), "member", &old.display_name, 10);
        let a = s.account_mut().unwrap();
        a.record(Rows {
            songs: vec![song(i)],
            ..Default::default()
        });
        if i == 1 {
            a.seal();
        }
    }
    let a = &s.accounts["42"];
    assert_eq!(a.sealed[0].songs[0].singer_id, old.singer_id);
    assert_eq!(a.draft.songs[0].singer_id, old.singer_id);
    let replacement = Singer {
        display_name: old.display_name,
        ..singer(2)
    };
    let remote = Rows {
        songs: vec![Song {
            singer_id: replacement.singer_id.clone(),
            ..song(3)
        }],
        singers: vec![replacement],
        ..Default::default()
    };
    s.restore_account(remote.clone(), Instant::now(), false);
    let a = &s.accounts["42"];
    assert_eq!(
        a.view, remote,
        "a replacement may only own its own cloud event"
    );
    assert!(a.sealed.is_empty() && a.draft.count() == 0);
    assert!(a.bindings.is_empty());
    assert!(
        s.items
            .values()
            .all(|item| item.singer_id != singer(2).singer_id)
    );
}

#[test]
fn restores_before_capacity_limit_coalesces_rows_and_keeps_event_ids() {
    let mut s = waiting();
    let before = s.items.clone();
    let a = s.account_mut().unwrap();
    assert_eq!(a.view.songs.len(), 2);
    assert!(
        a.view
            .songs
            .iter()
            .all(|e| e.singer_id == singer(2).singer_id)
    );
    a.sealed[0].singers.push(singer(1));
    a.sealed.push_back(Rows::default());
    let mut rows = cloud();
    rows.singers.extend((3..=31).map(singer));
    s.restore_account(rows, Instant::now(), false);
    verify(&s, true);
    let a = &s.accounts["42"];
    assert_eq!(a.view.singers.len(), 30);
    assert_eq!(a.sealed.len(), 1);
    assert_eq!(
        a.view
            .singers
            .iter()
            .find(|p| p.singer_id == singer(1).singer_id)
            .unwrap()
            .last_used_at,
        13
    );
    for (k, v) in before {
        assert_eq!(s.items[&k].event_id, v.event_id);
    }
    let loaded: Store = serde_json::from_value(json!(s.checkpoint())).unwrap();
    verify(&loaded, true);
}

#[test]
fn unknown_upload_uses_get_start_time_across_login_and_restart() {
    let start = Instant::now();
    for restart in [false, true] {
        for (elapsed, merge) in [(0, false), (119, false), (120, false), (121, true)] {
            let mut s = waiting();
            s.account_mut().unwrap().needs_pull = false;
            s.mark_upload(start);
            if restart {
                let root = s.root.clone();
                s = serde_json::from_value(json!(s.checkpoint())).unwrap();
                s.root = root;
                s.loaded_accounts(start);
            }
            s.login(Some("43".into()), "pending");
            s.login(Some("42".into()), "pending");
            assert!(s.items.is_empty());
            s.request("playing", "member", "alias", 15);
            s.request("waiting", "member", "alias", 16);
            s.account_mut().unwrap().needs_pull = true;
            s.restore_account(cloud(), start + Duration::from_secs(elapsed), false);
            verify(&s, merge);
        }
    }
    let mut s = waiting();
    s.mark_upload(start);
    s.mark_upload(start + Duration::from_secs(100));
    s.restore_account(cloud(), start + Duration::from_secs(121), false);
    verify(&s, false);
    s.upload_resolved();
    s.restore_account(cloud(), start + Duration::from_secs(122), false);
    verify(&s, true);
}

#[test]
fn protection_covers_an_entire_profile_even_when_the_first_batch_has_only_songs() {
    let mut s = waiting();
    let at = Instant::now();
    s.account_mut().unwrap().sealed[0].singers.clear();
    s.mark_upload(at);
    // The singer row in the draft must not be redirected while an earlier
    // event for the same ID is in flight. A different account is independent.
    s.login(Some("43".into()), "pending");
    s.accounts
        .insert("43".into(), waiting().accounts.remove("42").unwrap());
    s.restore_account(cloud(), at, false);
    assert_eq!(s.accounts["43"].view.singers.len(), 1);
    assert_eq!(s.accounts["43"].view.songs.len(), 3);
    s.login(Some("42".into()), "pending");
    let a = &s.accounts["42"];
    assert!(
        a.matches(&cloud(), s.restore_guards.get("42"), at)
            .is_empty()
    );
    assert_eq!(a.matches(&cloud(), None, at).len(), 1);
    assert_eq!(a.sealed[0].songs[0].singer_id, singer(2).singer_id);
    assert_eq!(a.draft.songs[0].singer_id, singer(2).singer_id);
}

#[test]
fn only_canonical_name_equivalence_matches_a_unique_cloud_profile() {
    for (name, merged) in [("Cafe\u{301}", true), ("café", false), ("Ｃafé", false)] {
        let mut s = waiting();
        let a = s.account_mut().unwrap();
        for rows in [&mut a.view, &mut a.sealed[0], &mut a.draft] {
            rows.singers[0].display_name = name.into();
        }
        let mut rows = cloud();
        rows.singers[0].display_name = "Café".into();
        s.restore_account(rows, Instant::now(), false);
        let a = &s.accounts["42"];
        let expected = if merged { singer(1) } else { singer(2) };
        assert_eq!(a.view.singers.len(), if merged { 1 } else { 2 });
        assert_eq!(a.view.songs.len(), 3);
        assert_eq!(
            a.view
                .songs
                .iter()
                .filter(|e| e.singer_id == expected.singer_id)
                .count(),
            if merged { 3 } else { 2 }
        );
        assert_eq!(a.bindings["member"], expected.singer_id);
        assert_eq!(s.items["playing"].singer_id, expected.singer_id);
        assert_eq!(s.items["waiting"].singer_id, expected.singer_id);
    }
}

#[test]
fn pending_target_rename_survives_a_later_request_and_restart() {
    for sealed in [false, true] {
        let at = Instant::now();
        let mut s = Store {
            root: "https://fixture.invalid".into(),
            ..Default::default()
        };
        s.login(Some("42".into()), "pending");
        s.restore_account(cloud(), at, false);
        let original = singer(1);
        assert!(s.rename_profile(&original.singer_id, "改名后", 10));
        s.request("playing", "old", "改名后", 11);
        let a = s.account_mut().unwrap();
        a.record(Rows {
            songs: vec![song(1)],
            ..Default::default()
        });
        a.bindings.clear();
        if sealed {
            a.seal();
        }
        s.request("waiting", "new", &original.display_name, 12);
        let new_id = s.items["waiting"].singer_id.clone();
        assert_ne!(new_id, original.singer_id);
        let a = s.account_mut().unwrap();
        a.record(Rows {
            songs: vec![Song {
                singer_id: new_id.clone(),
                ..song(2)
            }],
            ..Default::default()
        });
        a.needs_pull = true;
        let check = |store: &Store| {
            let a = &store.accounts["42"];
            let rows = if sealed { &a.sealed[0] } else { &a.draft };
            for b in [rows, &a.view] {
                let p = b
                    .singers
                    .iter()
                    .find(|p| p.singer_id == original.singer_id)
                    .unwrap();
                assert_eq!(p.display_name, "改名后");
                assert_eq!((p.name_updated_at, p.last_used_at), (10, 11));
            }
            assert_eq!(a.view.singers.len(), 2);
            assert_eq!(a.view.songs.len(), 3);
            for (id, count) in [(&original.singer_id, 2), (&new_id, 1)] {
                assert_eq!(
                    a.view.songs.iter().filter(|e| &e.singer_id == id).count(),
                    count
                );
            }
            assert_eq!(a.bindings["new"], new_id);
            assert_eq!(store.items["playing"].singer_id, original.singer_id);
            assert_eq!(store.items["waiting"].singer_id, new_id);
            assert!(store.validate());
        };
        check(&s);
        let mut reopened: Store = serde_json::from_value(json!(s.checkpoint())).unwrap();
        reopened.root = s.root;
        reopened.loaded_accounts(at);
        reopened.login(Some("42".into()), "pending");
        reopened.restore_account(cloud(), at, false);
        check(&reopened);
    }
}

#[test]
fn ambiguous_renamed_bound_or_deleting_profiles_are_not_joined() {
    for case in [
        "cloud", "local", "renamed", "reopened", "bound", "kept", "deleted", "event",
    ] {
        let mut s = waiting();
        let mut rows = cloud();
        let third = Singer {
            display_name: singer(1).display_name,
            ..singer(3)
        };
        match case {
            "cloud" => rows.singers.push(third),
            "local" => s.account_mut().unwrap().record(Rows {
                singers: vec![third],
                ..Default::default()
            }),
            "renamed" => {
                s.rename_profile(&singer(2).singer_id, "other", 14);
                s.rename_profile(&singer(2).singer_id, &singer(1).display_name, 15);
                s.request("later", "member", "alias", 16);
            }
            "reopened" => {
                s.account_mut()
                    .unwrap()
                    .rename(&singer(2).singer_id, &singer(1).display_name, 16);
                s.loaded_accounts(Instant::now());
            }
            "bound" => {
                s.account_mut()
                    .unwrap()
                    .bindings
                    .insert("other".into(), singer(1).singer_id);
            }
            "kept" => {
                s.begin_delete(&singer(2).singer_id);
                let old = s.clone();
                s.restore_account(rows.clone(), Instant::now(), false);
                assert_eq!(old, s);
                s.finish_delete(false);
            }
            "deleted" => {
                s.begin_delete(&singer(1).singer_id);
                s.finish_delete(true);
            }
            "event" => {
                // The same event is already attached to a different profile.
                rows.singers.push(singer(4));
                rows.songs.push(Song {
                    singer_id: singer(4).singer_id,
                    ..song(2)
                });
            }
            _ => unreachable!(),
        }
        s.restore_account(rows, Instant::now(), case == "kept");
        if case == "event" {
            let view = &s.accounts["42"].view;
            assert_eq!(view.songs.len(), 3);
            for i in 1..=2 {
                assert_eq!(
                    view.songs
                        .iter()
                        .filter(|p| p.singer_id == singer(i).singer_id)
                        .count(),
                    1
                );
            }
            assert_eq!(s.items["playing"].singer_id, singer(2).singer_id);
        } else {
            verify(&s, false);
        }
    }
}
