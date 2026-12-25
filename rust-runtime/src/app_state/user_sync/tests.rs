use super::*;

#[test]
fn remote_name_checkpoint_omits_each_default_preference() {
    let mut store = Store::default();
    store.login(Some("42".into()), "pending");
    for allow in [false, true] {
        for suppress in [false, true] {
            store.account_mut().unwrap().allow_remote_names = allow;
            store.suppress_remote_names_prompt = suppress;
            let checkpoint = serde_json::to_value(store.checkpoint()).unwrap();
            assert_eq!(
                checkpoint["accounts"]["42"].get("allow_remote_names"),
                allow.then_some(&Value::Bool(true))
            );
            assert_eq!(
                checkpoint.get("suppress_remote_names_prompt"),
                suppress.then_some(&Value::Bool(true))
            );
            let loaded: Store = serde_json::from_value(checkpoint).unwrap();
            assert_eq!(loaded.accounts["42"].allow_remote_names, allow);
            assert_eq!(loaded.suppress_remote_names_prompt, suppress);
        }
    }
}

#[test]
fn remote_names_preferences_restore_without_replaying_qr_events() {
    let mut store: Store =
        serde_json::from_value(json!({"accounts":{"42":{}},"items":{}})).unwrap();
    store.root = "https://example.invalid".into();
    store.login(Some("42".into()), "pending");
    store.login_prompt(false);
    assert!(store.shared_account().is_none());
    assert!(!store.suppress_remote_names_prompt && !store.qr_prompt);
    store.login_prompt(true);
    assert!(store.qr_prompt);
    store.account_mut().unwrap().allow_remote_names = true;
    store.suppress_remote_names_prompt = true;
    let bytes = serde_json::to_vec(&store.checkpoint()).unwrap();
    let mut restored: Store = serde_json::from_slice(&bytes).unwrap();
    assert!(restored.suppress_remote_names_prompt && !restored.qr_prompt);
    restored.root = store.root;
    restored.login(Some("42".into()), "pending");
    restored.login_prompt(true);
    assert!(restored.shared_account().is_some() && !restored.qr_prompt);
    restored.suppress_remote_names_prompt = false;
    restored.account_mut().unwrap().disable();
    restored.login_prompt(true);
    assert!(!restored.qr_prompt && restored.shared_account().is_none());
    restored.account_mut().unwrap().disabled = false;
    assert!(!restored.qr_prompt);
    restored.login(Some("43".into()), "pending");
    assert!(restored.shared_account().is_none());
}

#[cfg(feature = "native-host")]
#[test]
fn remote_names_are_private_in_snapshots_even_when_readable() {
    let mut app = AppState::default();
    app.native_execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: serde_json::from_value(json!({"session_users": ["Current"],
            "session_started_at":1,"updated_at":1,"session_played_file":"native.json"}))
        .unwrap(),
    })
    .unwrap();
    let member = app.native_snapshot(true).unwrap()["session_user_entries"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let store = app.sync_runtime().unwrap();
    store.root = "https://example.invalid".into();
    store.login(Some("42".into()), "pending");
    let account = store.account_mut().unwrap();
    let profile = singer(1);
    account.bindings.insert(member, profile.singer_id.clone());
    let name = profile.display_name.clone();
    account.view.singers.push(profile);
    for allow in [false, true, false] {
        app.sync_runtime()
            .unwrap()
            .account_mut()
            .unwrap()
            .allow_remote_names = allow;
        let public = app.native_snapshot(false).unwrap();
        assert!(public.get("user_sync").is_none());
        assert!(!public.to_string().contains(&name));
        assert_eq!(public["capabilities"].get("past_names").is_some(), allow);
        let names = app.remote_past_names();
        assert_eq!(
            names,
            if allow {
                json!([{"name":name,"requester":"Current"}])
            } else {
                json!([])
            }
        );
    }
}

// Previous names are grouped only when they are written the same: NFC as the
// profiles store it, without surrounding whitespace. Names that look or read
// differently stay separate entries.
#[test]
fn past_name_key_keeps_visibly_different_names_apart() {
    assert_eq!(past_name_key("VZRXS"), past_name_key(" VZRXS "));
    assert_eq!(past_name_key("e\u{301}"), past_name_key("\u{e9}"));
    for (a, b) in [
        ("歌手①", "歌手1"),
        ("ＶＺＲＸＳ", "VZRXS"),
        ("vzrxs", "VZRXS"),
        ("👩\u{200d}🔬", "👩🔬"),
        ("kevin\u{200b}", "kevin"),
    ] {
        assert_ne!(past_name_key(a), past_name_key(b), "{a:?} / {b:?}");
    }
}

#[cfg(feature = "native-host")]
fn past_names_app(users: &[&str]) -> (AppState, Vec<String>) {
    let mut app = AppState::default();
    app.native_execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: serde_json::from_value(json!({"session_users": users,
            "session_started_at":1,"updated_at":1,"session_played_file":"native.json"}))
        .unwrap(),
    })
    .unwrap();
    let members = app.native_snapshot(true).unwrap()["session_user_entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].as_str().unwrap().to_owned())
        .collect();
    let store = app.sync_runtime().unwrap();
    store.root = "https://example.invalid".into();
    store.login(Some("42".into()), "pending");
    store.account_mut().unwrap().allow_remote_names = true;
    (app, members)
}

#[cfg(feature = "native-host")]
fn named(i: usize, name: &str, last_used_at: u64) -> Singer {
    Singer {
        display_name: name.into(),
        last_used_at,
        ..singer(i)
    }
}

// Two devices can each create a profile for the same name. The Remote list
// shows that name once; a name that only resembles another (①/1, width, case)
// keeps its own entry, and choosing an entry attributes songs to the profile
// it stands for, never to a similar one.
#[cfg(feature = "native-host")]
#[test]
fn remote_past_names_list_each_written_name_once_and_keep_attribution() {
    let (mut app, members) = past_names_app(&["Current", "Other"]);
    let account = app.sync_runtime().unwrap().account_mut().unwrap();
    // Already in latest-first order, as the view keeps it.
    account.view.singers = vec![
        named(1, "歌手①", 60),
        named(2, "VZRXS", 50),
        named(3, "歌手1", 40),
        named(4, "VZRXS", 30),
        named(5, "vzrxs", 20),
        named(6, "ＶＺＲＸＳ", 10),
    ];
    account
        .bindings
        .insert(members[0].clone(), singer(3).singer_id);
    account
        .bindings
        .insert(members[1].clone(), singer(4).singer_id);
    assert_eq!(
        app.remote_past_names(),
        json!([
            {"name":"歌手①","requester":"歌手①"},
            {"name":"VZRXS","requester":"Other"},
            {"name":"歌手1","requester":"Current"},
            {"name":"vzrxs","requester":"vzrxs"},
            {"name":"ＶＺＲＸＳ","requester":"ＶＺＲＸＳ"},
        ])
    );
    // Choosing "歌手①" registers a new member under that name; its song goes to
    // the 歌手① profile, not to the bound 歌手1 one.
    let store = app.sync_runtime().unwrap();
    store.request("item-circled", "member-new", "歌手①", 100);
    assert_eq!(store.items["item-circled"].singer_id, singer(1).singer_id);
    // Choosing "VZRXS" claims the member already bound to that same name.
    store.request("item-bound", &members[1], "VZRXS", 101);
    assert_eq!(store.items["item-bound"].singer_id, singer(4).singer_id);
    let view = &store.account_mut().unwrap().view;
    let used = |i: usize| {
        view.singers
            .iter()
            .find(|s| s.singer_id == singer(i).singer_id)
            .map(|s| (s.display_name.clone(), s.last_used_at))
            .unwrap()
    };
    assert_eq!(
        used(3),
        ("歌手1".into(), 40),
        "the similar profile is untouched"
    );
    assert_eq!(
        used(2),
        ("VZRXS".into(), 50),
        "the unbound same name is untouched"
    );
    assert_eq!(view.singers.len(), 6);
}

// A member bound to an older profile, then a newer profile with the same name
// pulled from another Host: the Host choice offers the bound profile, so
// confirming it keeps the binding instead of failing with already_bound.
#[cfg(feature = "native-host")]
#[test]
fn host_past_names_keep_a_present_members_binding() {
    let (mut app, members) = past_names_app(&["VZRXS"]);
    let member = members[0].clone();
    let account = app.sync_runtime().unwrap().account_mut().unwrap();
    account.view.singers = vec![named(2, "VZRXS", 50), named(4, "VZRXS", 30)];
    account.bindings.insert(member.clone(), singer(4).singer_id);
    let chosen = {
        let account = app.sync_store().unwrap().shared_account().unwrap();
        account
            .view
            .past_names(|s| {
                account
                    .bindings
                    .iter()
                    .any(|(m, p)| *p == s.singer_id && app.sync_member_present(m))
            })
            .iter()
            .map(|s| s.singer_id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(chosen, [singer(4).singer_id]);
    let version = app.native_snapshot(true).unwrap()["session_users_version"]
        .as_str()
        .unwrap()
        .to_owned();
    // The newer profile cannot take over the member's binding.
    let error = app
        .sync_bind(&singer(2).singer_id, &version, Some(&member), 100)
        .unwrap_err();
    assert_eq!(error.status, 409);
    app.sync_bind(&singer(4).singer_id, &version, Some(&member), 100)
        .unwrap();
    let store = app.sync_runtime().unwrap();
    let account = store.account_mut().unwrap();
    assert_eq!(account.bindings[&member], singer(4).singer_id);
    assert_eq!(account.view.singers.len(), 2);
    store.request("item-next", &member, "VZRXS", 101);
    assert_eq!(store.items["item-next"].singer_id, singer(4).singer_id);
}

fn singer(i: usize) -> Singer {
    Singer {
        singer_id: format!("00000000-0000-4000-8000-{i:012}"),
        display_name: format!("歌手 {i}"),
        last_used_at: 1,
        name_updated_at: 1,
    }
}
fn song(i: usize) -> Song {
    Song {
        event_id: format!("10000000-0000-4000-8000-{i:012}"),
        singer_id: singer(1).singer_id,
        bvid: "BV1xx411c7mD".into(),
        page: 1,
        ended_at: i as u64 + 1,
    }
}
#[test]
fn normalized_names_reuse_stable_profiles_even_at_capacity() {
    let mut store = Store {
        root: "https://example.invalid".into(),
        ..Default::default()
    };
    store.login(Some("42".into()), "pending");
    let mut profile = singer(1);
    profile.display_name = "Café".into();
    let id = profile.singer_id.clone();
    store.account_mut().unwrap().restore(Rows {
        singers: vec![profile],
        ..Default::default()
    });
    store.request("first", "member", "  Cafe\u{301}  ", 2);
    assert_eq!(store.items["first"].singer_id, id);
    store.request("alias", "another-room-id", "Café", 3);
    assert_eq!(store.items["alias"].singer_id, id);
    assert_eq!(store.accounts["42"].bindings.len(), 2);
    assert_eq!(store.account_mut().unwrap().view.singers.len(), 1);
    store.request("second", "other", "茶", 3);
    assert_ne!(store.items["second"].singer_id, id);
    assert!(!store.singer_capacity_reached());
    for i in 3..=30 {
        store.request(
            &format!("item{i}"),
            &format!("member{i}"),
            &format!("歌手{i}"),
            4,
        );
    }
    assert!(store.singer_capacity_reached());
    store.account_mut().unwrap().bindings.clear();
    store.request("returning", "new-room-member", "Cafe\u{301}", 5);
    assert_eq!(store.items["returning"].singer_id, id);
    store.request("over-limit", "new-member", "新成员", 6);
    assert!(!store.items.contains_key("over-limit"));
    assert_eq!(store.account_mut().unwrap().view.singers.len(), 30);
    store.account_mut().unwrap().disable();
    assert!(!store.singer_capacity_reached());
}

#[test]
fn login_pending_keeps_attributed_performances_without_guessing_new_owners() {
    for known in [true, false] {
        let mut store = Store {
            root: "https://example.invalid".into(),
            ..Default::default()
        };
        store.login(Some("42".into()), "pending");
        store.request("current", "member", "歌手", 1);
        store.request("next", "member", "歌手", 2);
        store.account_mut().unwrap().allow_remote_names = true;
        if !known {
            store.login(None, "pending");
        }
        store.login_expired = true;
        assert!(!store.enabled() && store.shared_account().is_none());
        store.request("new", "member", "歌手", 3);
        assert_eq!(store.items.contains_key("new"), known);
        for item in ["current", "next", "next", "new"] {
            let entry = serde_json::from_value(json!({
                "key":"k","item_id":item,"display_title":"","title":"","part_title":"",
                "original_url":"","resolved_url":"","bvid":"BV1xx411c7mD","aid":1,"cid":2,
                "page":1,"played_at":1.0,"threshold_reached":true
            }))
            .unwrap();
            store.ended(&entry, 4);
        }
        let checkpoint = json!(store.checkpoint());
        assert!(checkpoint.get("login_expired").is_none());
        let mut store: Store = serde_json::from_value(checkpoint).unwrap();
        store.root = "https://example.invalid".into();
        store.login(Some("77".into()), "pending");
        let count = if known { 3 } else { 2 };
        assert_eq!(store.accounts["42"].draft.songs.len(), count);
        assert!(store.account_mut().unwrap().draft.songs.is_empty());
        store.login(Some("42".into()), "pending");
        assert!(store.shared_account().is_some());
        store.account_mut().unwrap().seal();
        assert_eq!(store.accounts["42"].sealed[0].songs.len(), count);
    }
}

#[test]
fn nav_resolution_keeps_only_the_confirmed_accounts_request_attribution() {
    let mut store = Store {
        root: "https://example.invalid".into(),
        ..Default::default()
    };
    store.login(Some("42".into()), "pending");
    store.request("item", "member", "歌手", 1);
    let before = store.items["item"].clone();
    store.login(None, "pending");
    assert!(!store.enabled());
    store.resolve_identity(Some("42".into()), "pending");
    assert_eq!(store.items["item"], before);
    store.login(None, "pending");
    store.resolve_identity(Some("43".into()), "pending");
    assert!(store.items.is_empty());
}

#[test]
fn limits_order_idempotence_and_replay_after_restart() {
    let mut account = Account::default();
    let rows = Rows {
        singers: (1..=31).map(singer).collect(),
        songs: (0..10001).map(song).collect(),
        sources: (1..=501)
            .map(|i| Source {
                source_uid: i.to_string(),
                added_at: i,
            })
            .collect(),
        favlists: (1..=51)
            .map(|i| Favlist {
                media_id: i.to_string(),
                imported_at: i,
            })
            .collect(),
    };
    account.record(rows);
    assert_eq!(
        (
            account.view.singers.len(),
            account.view.songs.len(),
            account.view.sources.len(),
            account.view.favlists.len()
        ),
        (30, 10000, 500, 50)
    );
    assert_eq!(account.view.songs.last().unwrap().ended_at, 2);
    assert!(account.sealed.is_empty());
    account.seal();
    assert_eq!(account.sealed[0].singers.len(), 30);
    assert_eq!(account.sealed.iter().map(Rows::count).sum::<usize>(), 10580);
    for b in &account.sealed {
        assert!(
            b.count() <= 512 && serde_json::to_vec(&b.merge_body()).unwrap().len() <= 128 * 1024
        );
    }
    let mut reopened: Account =
        serde_json::from_slice(&serde_json::to_vec(&account).unwrap()).unwrap();
    assert_eq!(reopened.sealed.front(), account.sealed.front());
    reopened.restore(account.view.clone());
    assert_eq!(reopened.view, account.view);
    reopened.remove(&singer(1).singer_id);
    assert!(reopened.view.songs.is_empty() && reopened.sealed.iter().all(|b| b.songs.is_empty()));
    assert_eq!(reopened.view.singers.len(), 29);
}
#[test]
fn full_cloud_window_rolls_forward_and_all_new_songs_remain_uploadable() {
    let mut account = Account::default();
    let cloud = Rows {
        singers: vec![singer(1)],
        songs: (0..10000).map(song).rev().collect(),
        ..Default::default()
    };
    account.restore(cloud.clone());
    // The 200 new performances tie with the oldest retained millisecond at the boundary.
    let mut additions: Vec<_> = (10000..10200).map(song).collect();
    for s in &mut additions {
        s.ended_at = 201;
    }
    account.record(Rows {
        songs: additions.clone(),
        ..Rows::default()
    });
    account.restore(cloud);
    let songs = &account.view.songs;
    assert_eq!(songs.len(), 10000);
    assert_eq!(songs.last().unwrap().event_id, song(200).event_id);
    assert_eq!(songs[9799].event_id, additions.last().unwrap().event_id);
    assert!(!songs.iter().any(|s| s.event_id == song(199).event_id));
    account.seal();
    assert_eq!(account.sealed.len(), 1);
    assert_eq!(account.sealed[0].songs.len(), 200);
}
#[test]
fn backoff_disable_and_ambiguous_delete_recovery() {
    let mut a = Account::default();
    a.record(Rows {
        singers: vec![singer(1)],
        songs: vec![song(0)],
        ..Default::default()
    });
    a.seal();
    a.failed(10, 60000);
    assert_eq!(a.retry_at, 60010);
    a.prepare_delete(&singer(1).singer_id);
    assert!(a.sealed.is_empty());
    let mut recovered: Account = serde_json::from_value(json!(a)).unwrap();
    recovered.restore(Rows::default());
    assert_eq!(recovered.view.count(), 0);
    assert!(recovered.pending_delete.is_none());
    recovered.record(Rows {
        singers: vec![singer(2)],
        ..Default::default()
    });
    recovered.disable();
    recovered.seal();
    assert!(recovered.disabled && recovered.sealed.is_empty());
}
#[test]
fn one_session_one_batch_and_exact_encoding_limit() {
    let rows = Rows {
        singers: vec![singer(1)],
        songs: (0..511).map(song).collect(),
        ..Rows::default()
    };
    assert_eq!(rows.batches().len(), 1);
    // Stress the byte guard independently of today's bounded v1 rows.
    let rows = Rows {
        sources: (0..512)
            .map(|i| Source {
                source_uid: "a".repeat(980),
                added_at: i,
            })
            .collect(),
        ..Rows::default()
    };
    let parts = rows.batches();
    assert!(parts.len() > 1);
    assert!(
        parts
            .iter()
            .all(|b| serde_json::to_vec(&b.merge_body()).unwrap().len() <= 128 * 1024)
    );
}
