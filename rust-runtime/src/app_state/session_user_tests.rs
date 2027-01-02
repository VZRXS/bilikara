// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

fn command(app: &mut AppState, value: Value) -> AppSnapshot {
    let response = app.execute(serde_json::from_value(value).unwrap());
    assert!(response.error().is_none(), "{:?}", response.error());
    response.snapshot().unwrap().clone()
}

fn fixture() -> AppState {
    let mut app = AppState::default();
    command(
        &mut app,
        json!({"schema_version":1,"command":"initialize","state":{
            "session_users":["Alice","Bob","Carol","Dana"],
            "session_started_at":1.0,"session_played_file":"users.json","updated_at":1.0
        }}),
    );
    app
}

fn video(id: &str) -> Value {
    json!({"id":id,"original_url":"https://www.bilibili.com/video/BV1ab411c7mD",
        "resolved_url":"https://www.bilibili.com/video/BV1ab411c7mD","bvid":"BV1ab411c7mD",
        "aid":1,"cid":2,"title":id,"part_title":"Original","display_title":id,"cover_url":"","embed_url":""})
}

fn add(app: &mut AppState, id: &str, name: &str, user_id: Option<&str>) -> AppSnapshot {
    command(
        app,
        json!({"schema_version":1,"command":"add_item","item":video(id),
        "position":"tail","requester_name":name,"requester_user_id":user_id,"allow_repeat":true,"now":2.0}),
    )
}

fn edit(app: &mut AppState, value: Value) -> AppSnapshot {
    let version = app.data.as_ref().unwrap().users_version();
    command(
        app,
        json!({"schema_version":1,"command":"edit_session_users","expected_version":version,"edit":value,"now":3.0}),
    )
}

fn id(app: &AppState, name: &str) -> String {
    app.data.as_ref().unwrap().session_user_ids[name].clone()
}

fn orders(snapshot: &AppSnapshot) -> Value {
    let entries = json!(snapshot.session_user_entries);
    json!(
        entries
            .as_array()
            .unwrap()
            .iter()
            .map(|u| &u["join_order"])
            .collect::<Vec<_>>()
    )
}

#[test]
fn join_order_follows_ids_across_edits_and_resets_only_for_a_new_room() {
    let mut app = fixture();
    let alice = id(&app, "Alice");
    let bob = id(&app, "Bob");
    let dana = id(&app, "Dana");
    let before = app.data.as_ref().unwrap().snapshot().unwrap();
    assert_eq!(orders(&before), json!([0, 1, 2, 3]));
    let renamed = edit(
        &mut app,
        json!({"action":"rename","user_id":alice,"name":"Aimer"}),
    );
    assert_eq!(orders(&renamed), json!([0, 1, 2, 3]));
    let moved = edit(
        &mut app,
        json!({"action":"reorder","user_ids":[dana],"before_user_id":alice}),
    );
    assert_eq!(orders(&moved), json!([3, 0, 1, 2]));
    let removed = edit(&mut app, json!({"action":"remove","user_ids":[bob]}));
    assert_eq!(orders(&removed), json!([3, 0, 2]));
    let joined = command(
        &mut app,
        json!({"schema_version":1,"command":"add_session_user","name":"Bob","now":4.0}),
    );
    assert_eq!(orders(&joined), json!([3, 0, 2, 4]));
    assert_ne!(id(&app, "Bob"), bob);
    let new_room = command(
        &mut app,
        json!({"schema_version":1,"command":"begin_session",
        "new_session":{"file_name":"new.json","session_started_at":5.0},"now":5.0}),
    );
    assert_eq!(orders(&new_room), json!([0, 1, 2, 3]));
}

#[test]
fn join_order_and_requester_projection_use_present_ids_on_both_transports() {
    let mut app = fixture();
    let alice = id(&app, "Alice");
    let bob = id(&app, "Bob");
    add(&mut app, "current", "Alice", None);
    add(&mut app, "waiting", "Bob", None);
    let renamed = edit(
        &mut app,
        json!({"action":"rename","user_id":alice,"name":"Aimer"}),
    );
    for view in [json!(project_remote_state(&renamed)), json!(renamed)] {
        assert_eq!(view["session_user_entries"][0]["join_order"], 0);
        assert_eq!(view["session_user_entries"][0]["name"], "Aimer");
        assert_eq!(view["current_item"]["requester_name"], "Alice");
        assert_eq!(view["current_item"]["requester_user_id"], alice);
        assert_eq!(view["playlist"][0]["requester_user_id"], bob);
    }
    edit(&mut app, json!({"action":"remove","user_ids":[alice,bob]}));
    let rejoined = command(
        &mut app,
        json!({"schema_version":1,"command":"add_session_user","name":"Alice","now":4.0}),
    );
    for view in [json!(rejoined), json!(project_remote_state(&rejoined))] {
        assert_eq!(
            view["current_item"].get("requester_user_id"),
            Some(&Value::Null)
        );
        assert_eq!(
            view["playlist"][0].get("requester_user_id"),
            Some(&Value::Null)
        );
        assert_eq!(view["current_item"]["requester_name"], "Alice");
    }
}

#[test]
fn join_order_does_not_assign_a_legacy_guest_to_a_later_namesake_on_restart() {
    let mut app = AppState::default();
    let mut song = video("guest");
    song["requester_name"] = json!("Guest");
    command(
        &mut app,
        json!({"schema_version":1,"command":"initialize","state":{
            "session_started_at":1,"session_played_file":"guest.json","updated_at":1,"current_item":song
        }}),
    );
    let before = command(
        &mut app,
        json!({"schema_version":1,"command":"add_session_user","name":"Guest","now":2.0}),
    );
    let seed = app.data.as_ref().unwrap().native_checkpoint();
    let after = command(
        &mut AppState::default(),
        json!({"schema_version":1,"command":"initialize","state":seed}),
    );
    for snapshot in [before, after] {
        assert_eq!(
            json!(snapshot)["current_item"].get("requester_user_id"),
            Some(&Value::Null)
        );
        assert_eq!(
            json!(project_remote_state(&snapshot))["current_item"].get("requester_user_id"),
            Some(&Value::Null)
        );
    }
}

#[test]
fn join_order_missing_for_one_member_skips_only_their_public_identity() {
    let mut app = fixture();
    let original = app.data.as_ref().unwrap().session_join_order.clone();
    let alice = id(&app, "Alice");
    command(
        &mut app,
        json!({"schema_version":1,"command":"add_session_user","name":"Eve","now":2.0}),
    );
    let eve = id(&app, "Eve");
    add(&mut app, "current", "Eve", None);
    add(&mut app, "waiting", "Alice", None);

    // Simulate a roster update that missed the corresponding order allocation.
    let data = app.data.as_mut().unwrap();
    data.session_join_order = original;
    let snapshot = data.snapshot().unwrap();
    assert_eq!(orders(&snapshot), json!([0, 1, 2, 3]));
    assert!(snapshot.session_user_entries.iter().all(|u| u.id != eve));
    for view in [json!(snapshot), json!(project_remote_state(&snapshot))] {
        assert_eq!(view["current_item"]["requester_name"], "Eve");
        assert_eq!(
            view["current_item"].get("requester_user_id"),
            Some(&Value::Null)
        );
        assert_eq!(view["playlist"][0]["requester_user_id"], alice);
    }
    assert_eq!(data.requester_user_ids["current"], eve);
}

#[test]
fn join_order_rejects_duplicate_or_reused_checkpoint_numbers() {
    let app = fixture();
    let alice = id(&app, "Alice");
    let original = json!(app.data.as_ref().unwrap().native_checkpoint());
    for invalid in [json!(1), json!(4)] {
        let mut seed = original.clone();
        seed["session_join_order"]["by_id"][&alice] = invalid;
        let response = AppState::default().execute(AppStateRequest::Initialize {
            schema_version: 1,
            state: serde_json::from_value(seed).unwrap(),
        });
        assert_eq!(response.error().unwrap().kind, "invalid_initial_state");
    }
}

#[test]
fn rename_keeps_request_labels_order_program_and_singer_identity() {
    let mut app = fixture();
    let alice = id(&app, "Alice");
    add(&mut app, "archived", "Alice", None);
    command(
        &mut app,
        json!({"schema_version":1,"command":"mark_current_item_started","item_id":"archived","now":2.0}),
    );
    let generation = app.data.as_ref().unwrap().playback_generation;
    command(
        &mut app,
        json!({"schema_version":1,"command":"advance_to_next","expected_playback_generation":generation,"now":2.0}),
    );
    add(&mut app, "playing", "Alice", None);
    add(&mut app, "alice-one", "Alice", None);
    let before = add(&mut app, "bob-one", "Bob", None);
    let after = edit(
        &mut app,
        json!({"action":"rename","user_id":alice,"name":" Aimer "}),
    );
    assert_eq!(after.current_item, before.current_item);
    assert_eq!(after.playlist, before.playlist);
    assert_eq!(after.history, before.history);
    assert_eq!(after.history[0].requester_name, "Alice");
    assert_eq!(after.session_history, before.session_history);
    assert_eq!(after.session_played, before.session_played);
    assert_eq!(after.playback_program, before.playback_program);
    assert_eq!(after.playback_generation, before.playback_generation);
    assert_eq!(after.queue_version, before.queue_version);
    assert_eq!(after.session_user_entries[0].id, alice);
    assert_eq!(after.session_users[0], "Aimer");
    let after = add(&mut app, "aimer-new", "Aimer", None);
    assert_eq!(
        after
            .playlist
            .iter()
            .find(|item| item.id == "aimer-new")
            .unwrap()
            .requester_name,
        "Aimer"
    );
    // All Alice/Aimer songs still share one round-robin participant.
    let data = app.data.as_ref().unwrap();
    assert_eq!(data.requester_user_ids["playing"], alice);
    assert_eq!(data.requester_user_ids["alice-one"], alice);
    assert_eq!(data.requester_user_ids["aimer-new"], alice);
    assert_eq!(
        after
            .playlist
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["bob-one", "alice-one", "aimer-new"]
    );
}

#[test]
fn admitted_request_finishing_after_rename_keeps_its_original_label() {
    let mut app = fixture();
    let alice = id(&app, "Alice");
    edit(
        &mut app,
        json!({"action":"rename","user_id":alice,"name":"Aimer"}),
    );
    let snapshot = add(&mut app, "delayed", "Alice", Some(&alice));
    assert_eq!(snapshot.current_item.unwrap().requester_name, "Alice");
    assert!(snapshot.session_played.is_empty());
    let started = command(
        &mut app,
        json!({"schema_version":1,"command":"mark_current_item_started","item_id":"delayed","now":4.0}),
    );
    assert_eq!(started.session_played[0].requester_name, "Alice");
    assert_eq!(started.session_played[0].played_at, 4.0);
    let generation = app.data.as_ref().unwrap().playback_generation;
    let snapshot = command(
        &mut app,
        json!({"schema_version":1,"command":"advance_to_next","expected_playback_generation":generation,"now":5.0}),
    );
    assert_eq!(snapshot.history[0].requester_name, "Alice");
    assert_eq!(snapshot.session_history[0].requester_name, "Alice");
}

#[test]
fn same_name_reuse_never_claims_an_old_request_or_pending_admission() {
    let mut app = fixture();
    let old_id = id(&app, "Alice");
    add(&mut app, "old", "Alice", None);
    edit(&mut app, json!({"action":"remove","user_ids":[old_id]}));
    command(
        &mut app,
        json!({"schema_version":1,"command":"add_session_user","name":"Alice","now":4.0}),
    );
    assert_ne!(id(&app, "Alice"), old_id);
    assert_eq!(app.data.as_ref().unwrap().requester_user_ids["old"], old_id);
    let response = app.execute(serde_json::from_value(json!({"schema_version":1,"command":"add_item","item":video("late"),"position":"tail","requester_name":"Alice","requester_user_id":old_id,"allow_repeat":true,"now":5.0})).unwrap());
    assert_eq!(response.error().unwrap().kind, "session_user_not_found");
    assert_eq!(
        app.data
            .as_ref()
            .unwrap()
            .current_item
            .as_ref()
            .unwrap()
            .requester_name,
        "Alice"
    );
}

#[test]
fn batch_reorder_preserves_internal_order_and_leaves_other_users_present() {
    let mut app = fixture();
    let bob = id(&app, "Bob");
    let dana = id(&app, "Dana");
    let alice = id(&app, "Alice");
    let snapshot = edit(
        &mut app,
        json!({"action":"reorder","user_ids":[dana,bob],"before_user_id":alice}),
    );
    assert_eq!(snapshot.session_users, ["Bob", "Dana", "Alice", "Carol"]);
    let snapshot = edit(&mut app, json!({"action":"remove","user_ids":[dana,bob]}));
    assert_eq!(snapshot.session_users, ["Alice", "Carol"]);
}

#[test]
fn stale_batch_and_invalid_selection_are_atomic() {
    let mut app = fixture();
    let version = app.data.as_ref().unwrap().users_version();
    let alice = id(&app, "Alice");
    let before = command(
        &mut app,
        json!({"schema_version":1,"command":"add_session_user","name":"New phone","now":2.0}),
    );
    let response = app.execute(serde_json::from_value(json!({"schema_version":1,"command":"edit_session_users","expected_version":version,"edit":{"action":"remove","user_ids":[alice]},"now":3.0})).unwrap());
    assert_eq!(response.error().unwrap().kind, "session_users_changed");
    assert_eq!(app.data.as_ref().unwrap().snapshot().unwrap(), before);
    for ids in [json!([]), json!([alice, alice]), json!([alice, "missing"])] {
        let response = app.execute(serde_json::from_value(json!({"schema_version":1,"command":"edit_session_users","expected_version":before.session_users_version,"edit":{"action":"remove","user_ids":ids},"now":3.0})).unwrap());
        assert_eq!(response.error().unwrap().kind, "session_user_not_found");
        assert_eq!(app.data.as_ref().unwrap().snapshot().unwrap(), before);
    }
}

#[test]
fn duplicate_and_noop_renames_preserve_state_and_unicode_names() {
    let mut app = fixture();
    let alice = id(&app, "Alice");
    let before = app.data.as_ref().unwrap().snapshot().unwrap();
    let response = app.execute(serde_json::from_value(json!({"schema_version":1,"command":"edit_session_users","expected_version":before.session_users_version,"edit":{"action":"rename","user_id":alice,"name":"Bob"},"now":3.0})).unwrap());
    assert_eq!(response.error().unwrap().kind, "duplicate_session_user");
    assert_eq!(app.data.as_ref().unwrap().snapshot().unwrap(), before);
    assert_eq!(
        edit(
            &mut app,
            json!({"action":"rename","user_id":alice,"name":"  Alice  "})
        ),
        before
    );
    let name = "🎤".repeat(24);
    assert_eq!(
        edit(
            &mut app,
            json!({"action":"rename","user_id":alice,"name":name})
        )
        .session_users[0],
        name
    );
}

#[test]
fn checkpoint_preserves_ids_labels_and_changes_the_edit_epoch_on_restart() {
    let mut app = fixture();
    let alice = id(&app, "Alice");
    add(&mut app, "saved", "Alice", None);
    let before = edit(
        &mut app,
        json!({"action":"rename","user_id":alice,"name":"Aimer"}),
    );
    let data = app.data.as_ref().unwrap();
    let mut seed: AppStateSeed = serde_json::from_value(
        json!({"session_started_at":1.0,"session_played_file":"users.json","updated_at":3.0}),
    )
    .unwrap();
    seed.current_item = data.current_item.clone();
    seed.playlist = data.playlist.clone();
    seed.session_users = data.session_users.clone();
    seed.session_user_ids = data.session_user_ids.clone();
    seed.requester_user_ids = data.requester_user_ids.clone();
    let mut restored = AppState::default();
    let response = restored.execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(seed),
    });
    let snapshot = response.snapshot().unwrap();
    assert_eq!(snapshot.session_user_entries, before.session_user_entries);
    assert_eq!(
        snapshot.current_item.as_ref().unwrap().requester_name,
        "Alice"
    );
    assert_ne!(snapshot.session_users_version, before.session_users_version);
    assert_eq!(
        restored.data.as_ref().unwrap().requester_user_ids["saved"],
        alice
    );
}

fn open_peer(app: &mut AppState, peer: &str) {
    command(
        app,
        json!({"schema_version":1,"command":"open_internet_remote_peer","peer_id":peer,"epoch":"abcdefghijklmnopqrstuv","profile":"controller"}),
    );
}

fn public_request(
    app: &mut AppState,
    peer: &str,
    sequence: u64,
    kind: &str,
    body: Value,
) -> AppStateResponse {
    let message = json!({"v":1,"lane":"control","epoch":"abcdefghijklmnopqrstuv","seq":sequence,
        "id":format!("123e4567-e89b-42d3-a456-{sequence:012}"),"kind":kind,"body":body})
    .to_string();
    app.execute(
        serde_json::from_value(
            json!({"schema_version":1,"command":"dispatch_internet_remote_message",
        "peer_id":peer,"lane":"control","message":message,"now":10.0}),
        )
        .unwrap(),
    )
}

fn public_ok(response: AppStateResponse) -> Value {
    match response {
        AppStateResponse::Success(success) => success.result,
        other => panic!("public request failed: {other:?}"),
    }
}

#[test]
fn public_rename_syncs_peers_and_resume_cannot_recreate_a_deleted_singer() {
    let mut app = fixture();
    let alice = id(&app, "Alice");
    for peer in ["first", "second"] {
        open_peer(&mut app, peer);
        public_ok(public_request(
            &mut app,
            peer,
            1,
            "session.set_identity",
            json!({"name":"Alice"}),
        ));
    }
    public_ok(public_request(
        &mut app,
        "first",
        2,
        "session.rename",
        json!({"name":"Aimer","user_id":alice,"expected_name":"Alice"}),
    ));
    // The second device can rename immediately using the synchronized binding.
    public_ok(public_request(
        &mut app,
        "second",
        2,
        "session.rename",
        json!({"name":"Chorus","user_id":alice,"expected_name":"Aimer"}),
    ));
    let stale = public_request(
        &mut app,
        "first",
        3,
        "session.rename",
        json!({"name":"Stale","user_id":alice,"expected_name":"Alice"}),
    );
    assert_eq!(stale.error().unwrap().kind, "session_users_changed");
    open_peer(&mut app, "reconnected");
    let resumed = public_ok(public_request(
        &mut app,
        "reconnected",
        1,
        "session.resume",
        json!({"user_id":alice}),
    ));
    assert_eq!(resumed["data"]["name"], "Chorus");
    edit(&mut app, json!({"action":"remove","user_ids":[alice]}));
    command(
        &mut app,
        json!({"schema_version":1,"command":"add_session_user","name":"Alice","now":11.0}),
    );
    let rejected = public_request(
        &mut app,
        "reconnected",
        2,
        "session.resume",
        json!({"user_id":alice}),
    );
    assert_eq!(rejected.error().unwrap().kind, "identity_required");
    assert!(
        !app.data
            .as_ref()
            .unwrap()
            .session_users
            .contains(&"Chorus".to_owned())
    );
}

#[test]
fn public_pending_add_keeps_admission_label_and_rejects_a_retired_identity() {
    let mut app = fixture();
    let alice = id(&app, "Alice");
    open_peer(&mut app, "phone");
    public_ok(public_request(
        &mut app,
        "phone",
        1,
        "session.set_identity",
        json!({"name":"Alice"}),
    ));
    let revision = app.data.as_ref().unwrap().revision;
    let pending = public_ok(public_request(
        &mut app,
        "phone",
        2,
        "playlist.add",
        json!({"catalog_item_id":"BV1ab411c7mD","position":"tail","allow_repeat":true,"expected_revision":revision}),
    ));
    edit(
        &mut app,
        json!({"action":"rename","user_id":alice,"name":"Aimer"}),
    );
    let completed = command(
        &mut app,
        json!({"schema_version":1,"command":"complete_internet_remote_playlist_add","peer_id":"phone","request_id":pending["request_id"],"item":video("late-public"),"now":12.0}),
    );
    assert_eq!(completed.current_item.unwrap().requester_name, "Alice");
    let revision = app.data.as_ref().unwrap().revision;
    let pending = public_ok(public_request(
        &mut app,
        "phone",
        3,
        "playlist.add",
        json!({"catalog_item_id":"BV1ab411c7mD","position":"tail","allow_repeat":true,"expected_revision":revision}),
    ));
    edit(&mut app, json!({"action":"remove","user_ids":[alice]}));
    command(
        &mut app,
        json!({"schema_version":1,"command":"add_session_user","name":"Aimer","now":13.0}),
    );
    let response = app.execute(serde_json::from_value(json!({"schema_version":1,"command":"complete_internet_remote_playlist_add","peer_id":"phone","request_id":pending["request_id"],"item":video("retired-public"),"now":14.0})).unwrap());
    assert!(response.error().is_some());
    assert!(app.data.as_ref().unwrap().playlist.is_empty());
}

#[test]
fn songs_wait_while_their_singer_is_away_and_go_back_to_their_places() {
    let mut app = fixture();
    let [alice, bob, carol, dana] = ["Alice", "Bob", "Carol", "Dana"].map(|name| id(&app, name));
    let order = |app: &AppState| {
        let songs = &app.data.as_ref().unwrap().playlist;
        let ids: Vec<_> = songs.iter().map(|item| item.id.as_str()).collect();
        ids.join(" ")
    };
    let to_front = |app: &mut AppState, song: &str| {
        command(
            app,
            json!({"schema_version":1,"command":"move_to_next","item_id":song,"now":4.0}),
        );
    };
    let away = |app: &mut AppState, user: &str, away: bool| {
        edit(app, json!({"action":"set_away","user_id":user,"away":away}))
    };
    add(&mut app, "cur", "Dana", Some(&dana));
    add(&mut app, "a1", "Alice", Some(&alice));
    add(&mut app, "b1", "Bob", Some(&bob));
    add(&mut app, "c1", "Carol", Some(&carol));
    add(&mut app, "a2", "Alice", Some(&alice));
    add(&mut app, "a3", "Alice", Some(&alice));
    to_front(&mut app, "a3");
    command(
        &mut app,
        json!({"schema_version":1,"command":"move_item_to_index","item_id":"a2",
        "target_index":2,"now":4.0}),
    );
    assert_eq!(order(&app), "a3 a1 a2 b1 c1");

    // All songs wait, also those that somebody had put in a place.
    let snapshot = away(&mut app, &alice, true);
    let marked = snapshot
        .session_user_entries
        .iter()
        .filter(|user| user.away);
    assert_eq!(marked.map(|user| &user.id).collect::<Vec<_>>(), [&alice]);
    assert_eq!(order(&app), "b1 c1 a3 a1 a2");
    add(&mut app, "b2", "Bob", Some(&bob));
    add(&mut app, "d1", "Dana", Some(&dana));
    add(&mut app, "a4", "Alice", Some(&alice));
    assert_eq!(order(&app), "b1 c1 d1 b2 a3 a1 a2 a4");

    // Whoever puts one first after that wants to hear it.
    to_front(&mut app, "a1");
    add(&mut app, "c2", "Carol", Some(&carol));
    assert_eq!(order(&app), "a1 b1 c1 d1 b2 c2 a3 a2 a4");

    // On the return the placed songs go back behind those that were before them.
    away(&mut app, &alice, false);
    assert_eq!(order(&app), "a3 a1 a2 a4 b1 c1 d1 b2 c2");

    // Two can be away. The places do not count the songs that wait themselves.
    to_front(&mut app, "b2");
    assert_eq!(order(&app), "b2 a3 a1 a2 a4 b1 c1 d1 c2");
    away(&mut app, &alice, true);
    away(&mut app, &bob, true);
    assert_eq!(order(&app), "c1 d1 c2 b2 a4 b1 a3 a1 a2");
    away(&mut app, &alice, false);
    assert_eq!(order(&app), "a3 a1 a2 a4 c1 d1 c2 b1 b2");
    away(&mut app, &bob, false);
    assert_eq!(order(&app), "b2 a3 a1 a2 a4 b1 c1 d1 c2");

    // Re-sort gives up all places. Who is removed is not away any more.
    away(&mut app, &alice, true);
    command(
        &mut app,
        json!({"schema_version":1,"command":"resort_playlist_by_cycle","now":5.0}),
    );
    away(&mut app, &alice, false);
    assert!(
        app.data
            .as_ref()
            .unwrap()
            .playlist
            .iter()
            .all(|i| i.queue_slot_type == "cycle")
    );
    away(&mut app, &alice, true);
    edit(&mut app, json!({"action":"remove","user_ids":[alice]}));
    assert!(app.data.as_ref().unwrap().away.is_empty());
}
