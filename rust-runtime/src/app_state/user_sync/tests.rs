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
