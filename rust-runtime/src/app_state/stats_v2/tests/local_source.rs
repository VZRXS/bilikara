// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::local_source::fixture as local;

fn add(state: &mut AppState, item: PlaylistItem, now: f64) {
    run(
        state,
        AppStateRequest::AddItem {
            schema_version: 1,
            item,
            requester_user_id: Some(ALICE.into()),
            position: "tail".into(),
            requester_name: "Alice".into(),
            allow_repeat: false,
            reset_av_delay: false,
            now,
        },
    );
}

fn outgoing(state: &mut AppState) -> (Vec<Value>, Vec<Value>) {
    let data = state.data.as_mut().unwrap();
    let mut v1 = Vec::new();
    let mut v2 = Vec::new();
    for a in data.user_sync.accounts.values_mut() {
        let account = Arc::make_mut(a);
        account.seal();
        v1.extend(account.sealed.iter().map(user_sync::Rows::merge_body));
    }
    if let Some(store) = &mut data.stats_v2 {
        for a in store.accounts.values_mut() {
            let account = Arc::make_mut(a);
            account.seal().unwrap();
            v2.extend(account.sealed.iter().map(Batch::body));
        }
    }
    (v1, v2)
}

#[test]
fn local_request_does_not_refresh_an_existing_account_singer_or_draft() {
    let mut initial = seed();
    let network = initial.current_item.take().unwrap();
    initial.playlist.clear();
    initial.requester_user_ids.clear();
    let mut state = app(initial);
    let mut account = user_sync::Account::default();
    let singer = user_sync::id().unwrap();
    account.view.singers.push(user_sync::Singer {
        singer_id: singer.clone(),
        display_name: "Alice".into(),
        name_updated_at: 1000,
        last_used_at: 1000,
    });
    let before = Arc::new(account);
    state
        .data
        .as_mut()
        .unwrap()
        .user_sync
        .accounts
        .insert("42".into(), before.clone());

    add(&mut state, local::item(local::FILE), 2.);
    let data = state.data.as_ref().unwrap();
    assert_eq!(data.user_sync.accounts["42"], before);
    let (legacy, private) = outgoing(&mut state);
    assert!(legacy.is_empty() && private.is_empty());

    // The same requester and account really do create a draft on a network request.
    add(&mut state, network, 3.);
    let account = &state.data.as_ref().unwrap().user_sync.accounts["42"];
    assert_eq!(account.bindings[ALICE], singer);
    assert_eq!(account.view.singers[0].last_used_at, 3000);
    assert_eq!(outgoing(&mut state).0.len(), 1);
}

#[test]
fn both_wire_formats_exclude_local_even_after_reconnect_switch_restore_and_backfill() {
    for private in [false, true] {
        for mode in ["signed-in", "offline", "switch", "restore"] {
            let mut initial = seed();
            let network = initial.current_item.take().unwrap();
            initial.playlist.clear();
            initial.requester_user_ids.clear();
            initial.user_sync.active = Some("42".into());
            initial.user_sync.root = "https://fixture.invalid".into();
            let mut state = if private {
                app(initial)
            } else {
                let mut state = AppState::default();
                let result = state.initialize_once(initial);
                assert!(result.error().is_none());
                state
            };
            if mode == "offline" {
                state.data.as_mut().unwrap().user_sync.login_expired = true;
            }
            let item = local::item(local::FILE);
            let id = item.id.clone();
            add(&mut state, item, 2.);
            let data = state.data.as_ref().unwrap();
            assert_eq!(data.requester_user_ids[&id], ALICE);
            assert!(!data.user_sync.items.contains_key(&id));
            assert!(
                data.user_sync
                    .accounts
                    .values()
                    .all(|a| a.bindings.is_empty() && a.view.singers.is_empty())
            );
            begin(&mut state, &id, 10.);
            if mode == "switch" {
                let d = state.data.as_mut().unwrap();
                d.user_sync.login(Some("43".into()), "ok");
                if let Some(store) = &mut d.stats_v2 {
                    store.sync_identity(&d.user_sync);
                }
            }
            if mode == "restore" {
                let checkpoint = state.data.as_ref().unwrap().native_checkpoint();
                assert!(checkpoint.backup.is_some());
                state = AppState::default();
                assert!(state.initialize_once(checkpoint).error().is_none());
                run(
                    &mut state,
                    AppStateRequest::RestoreBackup {
                        schema_version: 1,
                        reset_av_delay: false,
                        now: 13.,
                    },
                );
                begin(&mut state, &id, 14.);
            }
            end(&mut state, 20.);
            let d = state.data.as_mut().unwrap();
            d.user_sync.login_expired = false;
            if matches!(mode, "switch" | "restore") {
                // Credentials and the active login are deliberately not checkpointed.
                d.user_sync.root = "https://fixture.invalid".into();
                d.user_sync.login(Some("42".into()), "ok");
                if let Some(store) = &mut d.stats_v2 {
                    store.sync_identity(&d.user_sync);
                }
            }
            if let Some(store) = &d.stats_v2 {
                let row = store
                    .room
                    .rows
                    .values()
                    .find(|p| p.item_id == id && p.ended_ms.is_some())
                    .unwrap();
                assert_eq!(row.member_id.as_deref(), Some(ALICE));
                assert_eq!(row.key, format!("local:host:{}", local::FILE));
                assert!(row.owner.is_none() && row.qualified);
                assert!(
                    store
                        .accounts
                        .values()
                        .all(|a| a.profiles.is_empty() && a.draft.is_empty())
                );
            }
            assert_eq!(
                outgoing(&mut state),
                (vec![], vec![]),
                "{mode}, v2={private}"
            );
            next(&mut state);
            add(&mut state, network, 80.);
            begin(&mut state, "song", 90.);
            end(&mut state, 100.);
            let (old, new) = outgoing(&mut state);
            let n = |batches: &[Value], field: &str| {
                batches
                    .iter()
                    .filter_map(|b| b[field].as_array())
                    .map(Vec::len)
                    .sum::<usize>()
            };
            assert_eq!(n(&old, "songs"), usize::from(!private), "{mode}");
            assert_eq!(n(&new, "events"), usize::from(private), "{mode}");
            let body = json!([old, new]).to_string();
            assert!(body.contains("BV1z84y1p7oS"));
            for marker in ["PRIVATE-", local::FILE, &id, "local:host:"] {
                assert!(!body.contains(marker));
            }
            #[cfg(feature = "native-host")]
            assert!(
                state
                    .stats_song_sources()
                    .all(|(bv, title, _, _)| !bv.is_empty() && !title.contains("PRIVATE-"))
            );
        }
    }
}

#[test]
fn rebind_checks_the_registered_file_even_if_the_queue_id_and_blank_bv_match() {
    let mut store = Store::default();
    let item = local::item(local::FILE);
    store.start(
        &user_sync::Store::default(),
        Some(ALICE),
        &item,
        &item.media_source.local_key().unwrap(),
        1,
        5.,
    );
    let mut other = local::item(local::OTHER);
    other.id.clone_from(&item.id);
    store.rebind(Some(&item), 2);
    assert!(store.room.open.is_some());
    store.rebind(Some(&other), 3);
    assert!(store.room.open.is_none());
}
