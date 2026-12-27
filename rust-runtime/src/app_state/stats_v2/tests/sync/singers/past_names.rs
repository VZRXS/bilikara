// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The previous names of v1 and of the account statistics in one list.
use super::*;

fn rows(s: &AppState) -> Vec<Value> {
    s.host_past_names().unwrap().as_array().unwrap().clone()
}
fn names(s: &AppState) -> Vec<String> {
    let name = |r: &Value| r["display_name"].as_str().unwrap().to_owned();
    rows(s).iter().map(name).collect()
}
fn person_id(i: usize) -> String {
    format!("44444444-0000-4000-8000-{i:012}")
}
fn version(s: &AppState) -> String {
    s.data.as_ref().unwrap().users_version()
}
fn v1_id(s: &AppState, name: &str) -> Option<String> {
    let v1 = s.sync_store().unwrap().accounts.get("42")?;
    let found = v1.view.singers.iter().find(|s| s.display_name == name);
    found.map(|s| s.singer_id.clone())
}
/// v1 has no room for another name.
fn full(s: &mut AppState) {
    let people: Vec<_> = (0..30).map(|i| (format!("P{i}"), 0)).collect();
    let people: Vec<_> = people.iter().map(|(n, c)| (n.as_str(), *c)).collect();
    legacy(s, &people);
}

#[test]
fn everyone_is_offered_once_and_the_last_one_to_sing_first() {
    let mut s = host(&mut Cloud::default());
    full(&mut s);
    s.sync_change(|v1| {
        let a = v1.account_mut().unwrap();
        for (i, p) in a.view.singers.iter_mut().enumerate() {
            p.last_used_at = 500 + i as u64;
        }
        a.view.singers[0].display_name = "V7".into();
        a.view.singers[0].last_used_at = 9999;
        Ok(())
    })
    .unwrap();
    s.stats_v2_change("42", 5, |a| {
        for i in 0..PROFILE_LIMIT {
            let mut p = person(&format!("V{i}"));
            p.last_used_ms = 1000 + i as u64;
            a.profiles.insert(person_id(i), p);
        }
        Ok(())
    })
    .unwrap();
    let list = rows(&s);
    // Nobody is cut off, and the name that both have appears once.
    assert_eq!(list.len(), PROFILE_LIMIT + 29);
    assert_eq!(names(&s).iter().collect::<BTreeSet<_>>().len(), list.len());
    let used = |r: &Value| r["last_used_at"].as_u64().unwrap();
    assert!(list.is_sorted_by_key(|r| std::cmp::Reverse(used(r))));
    assert_eq!(
        list[0],
        json!({"singer_id":v1_id(&s, "V7"),"display_name":"V7","last_used_at":9999,"member":null})
    );
    assert_eq!(
        list[1],
        json!({"display_name":"V199","last_used_at":1199,"member":null})
    );

    // Remotes read names only, and only when the Host shares them.
    let marker = |s: &AppState| {
        let state = s.native_snapshot(false).unwrap();
        assert!(!state.to_string().contains("V199"));
        state["capabilities"].get("past_names").cloned()
    };
    assert_eq!(s.remote_past_names(), json!([]));
    assert_eq!(marker(&s), None);
    s.sync_change(|v1| {
        v1.account_mut().unwrap().allow_remote_names = true;
        Ok(())
    })
    .unwrap();
    let remote = |n: &String| json!({"name":n,"requester":n});
    let expected: Value = names(&s).iter().map(remote).collect();
    assert_eq!(s.remote_past_names(), expected);
    let before = marker(&s).unwrap();
    s.stats_v2_change("42", 5, |a| {
        a.profiles.get_mut(&person_id(3)).unwrap().display_name = "New".into();
        Ok(())
    })
    .unwrap();
    assert_ne!(marker(&s).unwrap(), before);
    assert!(!names(&s).contains(&"V3".to_owned()));
}

#[test]
fn names_that_are_being_deleted_are_not_offered() {
    for kind in ["profile", "account"] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        legacy(&mut s, &[("A", 1), ("C", 1)]);
        let mut all = names(&s);
        all.sort();
        assert_eq!(all, ["A", "B", "C"]);
        let left: &[&str] = if kind == "account" { &[] } else { &["B", "C"] };
        erase(&mut s, kind, (kind == "profile").then(|| SINGER.into()));
        assert_eq!(names(&s), left);
        // The cloud is done, the older service is not.
        c.v1_down = true;
        online(&mut s, &mut c, 30_000);
        assert!(account(&s).delivery.erase.is_none());
        assert!(account(&s).delivery.legacy.is_some());
        assert_eq!(names(&s), left);
    }
    // A record that only v1 deletes.
    let mut s = host(&mut Cloud::default());
    legacy(&mut s, &[("A", 1), ("C", 1)]);
    let id = v1_id(&s, "A").unwrap();
    s.sync_change(|v1| {
        v1.begin_delete(&id);
        Ok(())
    })
    .unwrap();
    assert_eq!(names(&s), ["C"]);
}

#[test]
fn after_a_rename_only_the_new_name_is_offered() {
    for follows in [true, false] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        legacy(&mut s, &[("A", 1)]);
        if !follows {
            s.sync_change(|v1| {
                v1.account_mut().unwrap().needs_pull = true;
                Ok(())
            })
            .unwrap();
        }
        rename(&mut s, SINGER, "N");
        online(&mut s, &mut c, 30_000);
        assert_eq!(v1_id(&s, "A").is_some(), !follows);
        let mut list = names(&s);
        list.sort();
        assert_eq!(list, ["B", "N"]);
        // Somebody else may take the free name.
        let p = person("A");
        s.stats_v2_change("42", 5, |a| {
            a.profiles.insert(person_id(1), p);
            Ok(())
        })
        .unwrap();
        assert!(names(&s).contains(&"A".to_owned()));
    }
}

#[test]
fn a_name_is_chosen_for_the_singer_who_has_it() {
    for room in [true, false] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        if !room {
            full(&mut s);
        }
        let v = version(&s);
        let error = s.sync_bind_name("Z", &v, None, 50).unwrap_err();
        assert_eq!(error.message, "Unknown singer");
        let error = s.sync_bind_name("B", "old", None, 50).unwrap_err();
        assert_eq!(error.code, "session_users_changed");

        // Nobody here has the name, so a new member joins with it.
        s.sync_bind_name("B", &v, None, 5000).unwrap();
        let row = rows(&s).into_iter().find(|r| r["display_name"] == "B");
        let row = row.unwrap();
        let member = row["member"].as_str().unwrap().to_owned();
        assert_eq!(s.data.as_ref().unwrap().session_user_ids["B"], member);
        assert_eq!(row["last_used_at"], 5000);
        // v1 does not learn the name, whether it has room or not.
        assert!(row.get("singer_id").is_none() && v1_id(&s, "B").is_none());
        let song = sing(&mut s, &member, "B", 10_000);
        assert_eq!(account(&s).draft[&song].singer_id, OTHER);

        let v = version(&s);
        if !room {
            // Known to v1 only, and as somebody else.
            let id = v1_id(&s, "P1").unwrap();
            let bound = |s: &mut AppState, id: Option<String>| {
                s.sync_change(|v1| {
                    let bindings = &mut v1.account_mut().unwrap().bindings;
                    bindings.remove(BOB);
                    bindings.extend(id.map(|id| (BOB.to_owned(), id)));
                    Ok(())
                })
                .unwrap()
            };
            bound(&mut s, Some(id));
            let error = s.sync_bind_name("A", &v, Some(BOB), 5500).unwrap_err();
            assert_eq!(error.code, "already_bound");
            bound(&mut s, None);
        }
        // A present member keeps the room name and sings as A.
        s.sync_bind_name("A", &v, Some(BOB), 6000).unwrap();
        let song = sing(&mut s, BOB, "Bob", 12_000);
        assert_eq!(account(&s).draft[&song].singer_id, SINGER);
        s.sync_change(|v1| {
            v1.account_mut().unwrap().allow_remote_names = true;
            Ok(())
        })
        .unwrap();
        let remote = s.remote_past_names();
        let shown = json!({"name":"A","requester":"Bob"});
        assert!(remote.as_array().unwrap().contains(&shown));
        // The same again changes nothing, but nobody becomes somebody else.
        s.sync_bind_name("A", &v, Some(BOB), 7000).unwrap();
        let error = s.sync_bind_name("B", &v, Some(BOB), 8000).unwrap_err();
        assert_eq!(error.code, "already_bound");
        if !room {
            let id = v1_id(&s, "P1").unwrap();
            let error = s.sync_bind(&id, &v, Some(BOB), 8000).unwrap_err();
            assert_eq!(error.code, "already_bound");
        }
        assert_eq!(account(&s).bindings[BOB], SINGER);
    }
    // Without admission v1 answers alone, as before.
    let mut s = app(seed());
    legacy(&mut s, &[("A", 1)]);
    let v = version(&s);
    assert!(s.host_past_names().is_none());
    assert!(s.sync_bind_name("A", &v, None, 50).is_err());
}

#[test]
fn a_request_offers_only_names_that_v1_has_or_a_counted_song() {
    let ask = |s: &mut AppState, id: &str, member: &str| {
        let mut item = s.data.as_ref().unwrap().playlist[0].clone();
        item.id = id.into();
        run(
            s,
            AppStateRequest::AddItem {
                schema_version: 1,
                item,
                position: "tail".into(),
                requester_name: String::new(),
                requester_user_id: Some(member.into()),
                reset_av_delay: false,
                allow_repeat: true,
                now: 5.,
            },
        );
    };
    let mut s = host(&mut Cloud::with(&[(SINGER, "A")]));
    legacy(&mut s, &[("Alice", 0), ("V", 0)]);
    ask(&mut s, "one", BOB);
    ask(&mut s, "two", ALICE);
    // Alice was used again. Nobody has heard Bob yet.
    let list = rows(&s);
    assert_eq!(
        (
            &list[0]["display_name"],
            &list[0]["last_used_at"],
            &list[0]["member"]
        ),
        (&json!("Alice"), &json!(5000), &json!(ALICE))
    );
    let mut all = names(&s);
    all.sort();
    assert_eq!(all, ["A", "Alice", "V"]);
    let v = version(&s);
    let id = v1_id(&s, "V").unwrap();
    // This member is known by the name Alice and cannot be somebody else.
    for error in [
        s.sync_bind_name("A", &v, Some(ALICE), 6000).unwrap_err(),
        s.sync_bind(&id, &v, Some(ALICE), 6000).unwrap_err(),
    ] {
        assert_eq!(error.code, "already_bound");
    }
    // A song that does not count adds no name either, the first that does adds one.
    play(&mut s, BOB, "Bob", 10_000);
    s.change_stats("42", 5, |store| {
        let room = Arc::make_mut(&mut store.room);
        let open = room.open.clone().unwrap();
        room.rows.get_mut(&open).unwrap().qualified = false;
        Ok(())
    })
    .unwrap();
    assert!(stop(&mut s, "Bob", 11_000).is_none());
    assert!(!names(&s).contains(&"Bob".to_owned()));
    sing(&mut s, BOB, "Bob", 12_000);
    let list = rows(&s);
    assert_eq!(
        list[0],
        json!({"display_name":"Bob","last_used_at":13_000,"member":BOB})
    );
    for error in [
        s.sync_bind_name("A", &v, Some(BOB), 14_000).unwrap_err(),
        s.sync_bind(&id, &v, Some(BOB), 14_000).unwrap_err(),
    ] {
        assert_eq!(error.code, "already_bound");
    }

    // Until a song counts, a member may still be whoever the Host chooses.
    let mut s = host(&mut Cloud::with(&[(SINGER, "A")]));
    ask(&mut s, "one", BOB);
    let v = version(&s);
    s.sync_bind_name("A", &v, Some(BOB), 6000).unwrap();
    let song = sing(&mut s, BOB, "Bob", 10_000);
    assert_eq!(account(&s).draft[&song].singer_id, SINGER);
}

#[test]
fn the_private_state_tells_of_a_refused_deletion() {
    let mut s = host(&mut Cloud::with(&[(SINGER, "A")]));
    let check = |s: &AppState, rejected: bool| {
        let mut v = json!({});
        s.stats_settings(&mut v).unwrap();
        assert_eq!(v["stats_v2"]["erase_rejected"], rejected);
        assert_eq!(host_sync(s)["erase_rejected"], rejected);
        let remote = s.native_snapshot(false).unwrap().to_string();
        assert!(!remote.contains("erase_rejected"));
    };
    check(&s, false);
    erase(&mut s, "profile", Some(SINGER.into()));
    s.stats_v2_change("42", 5, |a| {
        let e = a.delivery.erase.take().unwrap();
        a.refuse_erase(e, Failure::RevisionChanged);
        Ok(())
    })
    .unwrap();
    check(&s, true);
    assert_eq!(names(&s), ["A"]);
    let closed = host_sync(&app(seed()));
    assert!(closed.get("erase_rejected").is_none());
}
