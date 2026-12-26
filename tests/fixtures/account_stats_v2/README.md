# Account stats v2 · shared contract

All inputs are synthetic. Rust tests read these vectors with `include_str!` and
`serde_json`. Only tests know the wire format. The production policy takes an
immutable snapshot and explicit UTC or monotonic milliseconds.

## Standalone verification

```sh
cargo test --manifest-path rust/Cargo.toml --locked account_stats
node --test tests/account_stats_v2_contract.test.mjs
```

Node 24 checks the wire examples and the migration inputs without starting a
Host. Rust exercises the actual policy. Run both commands. Neither verifies
durable writes, server transactions or browser rendering.
The Node contract is also part of `test:user-sync` in both the frontend and
shared CI selections. The integration switches below default to off.

| Original scenario | Executable policy checks in rust/src/account_stats/tests.rs |
| --- | --- |
| Once per actual song | `replay_all_fake_clocks` reads the 59,999 / 60,000 / 120,000 ms steps measured from stop |
| Cancel old deadline | `replay_all_fake_clocks`, `deadline_generation_output_and_duplicate_stop` |
| Resume after firing | `replay_all_fake_clocks`, `no_idle_without_play_and_no_repeat_on_same_song` |
| Handoff and stale stop | `replay_all_fake_clocks`, `unknown_preserves_idle_origin_but_cannot_start_or_confirm_idle` |
| Local rows, two Hosts and both-pull summaries | `exact_threshold_and_room_visibility`, `replay_two_hosts_and_ack_loss`, `end_clock_inclusive_rolling_boundary_and_filter` |
| Cold redelivery and repeated erase | `cut_before_filter_and_no_cold_resurrection` projects repeated absolute totals. Also run the Worker cold-credit test below for the actual debit. |
| Initial scope/range and pending revocation | `permission_matrix_and_publication_recheck`, `permission_change_always_revokes_a_remote_snapshot`. Also run the browser cases below for DOM disposal. |

## Decisions and differences from the design

1. Use the Host's accepted Bilibili UID alone. It is public. Knowledge of it
   can allow reading, writing or deleting data outside the Host. Explain this
   where account sync is switched on. No ownership proof, pairing or secondary login is required.
2. After an epoch change a Host drops the songs of deleted singers and sends
   the rest again in new batches. The only rules for this are under
   [Deletion fences and retries](#deletion-fences-and-retries).
3. The Host's account sync switch covers everyone who sings. Each singer gets
   one automatic grant with the same ID. There is no question, no withdrawal
   and no list of members. Someone who objects is deleted.
4. Only profiles, grants and events carry data in v2. Previous names
   (`singers`), favorites and sources continue syncing through v1. An upgraded
   Host updates the names that v1 has and adds none, so whoever was deleted or
   cleared elsewhere does not return. A waiting name goes up only if v1 has just
   listed it or a song from before the upgrade needs it. Preserve
   existing v1 songs, but stop adding new v1 songs at upgrade, including when
   v2 is unavailable.
   Keep the original batch keys `favlists` and `sources` as
   **required empty arrays** for canonical bytes. Reject nonempty values as
   invalid_request. Omit both resource types from v2 reads, changes and erases.
   The Worker candidate still accepts data and returns both sections.
   Stage 3 must reject those writes with HTTP 400 and remove those sections.
   Stage 4 must use the same reduced section list. Restoring reference data
   would require a new schema so older endpoints cannot reject entire batches.
5. Switch to v5 only with the complete client. Before conversion, back up and
   verify the old manifest and every referenced part. Restore the old copy for
   rollback. No dual writer. Test early work on isolated copies only.

The detail cap applies **before** profile and time filters. If only some end
offsets are available, measure the usable subset and flag partial. With no
usable offsets for a metric return null and missing_clock. Unknown playback
cannot start or confirm idle and preserves an existing deadline.
Tag coverage counts plays with at least one nonempty trimmed tag other than
`音乐`. Unlike the legacy summary, a song tagged only `音乐` adds no coverage.
Below 50% return partial. An absent catalog gives no_catalog.

## Private format 1 records and Host management

- A UID's private `stats_v2` record holds its singers, the draft and sealed
  songs, and which singer each member of the current session is. Nobody is
  asked and there is no list of members. When a counted song ends, its singer
  is found by the rules of the v1 account: the previous name this member has
  chosen there, else the name of the request. `past_name_key` decides whether
  two names are the same. The most recently used singer of a name wins, and a
  new name makes a new singer. Members are never sent to the Worker.
- Account sync on the Host is the only switch. The account that is signed in
  when a song starts must still be signed in, with sync on, when it ends.
  Nothing sung before that is added later. Switching sync off drops what has
  not been sent yet. Signing out keeps it for the same account.
- A singer and the grant share one ID. The first batch of a new singer carries
  both. Read a fresh image before that batch (at most 10 seconds old): another
  Host may have added the same name, and then its singer is used. Two Hosts
  that send a new name at the same moment make two singers. Neither loses a
  song. Checkpoint that an ID was sent before sending it.
- One singer per batch, so a refusal never concerns anybody else.
- The Host-only `GET /api/user-sync` object `stats_v2` has `ready`, `status`,
  `issue`, `error`, `revision`, `rev`, `as_of`, `pending`, `profiles[]`
  (`handle`, `ref`, `label`, `profile_rev`, `plays`, `legacy_plays`,
  `last_used_at`, `legacy_rename`, `deletion`),
  `profile_limit`, `deletion`, `rejected`, `erase_rejected` and `rename_conflict`. The
  actions are `stats_sync`, `stats_rename`, `stats_erase` and
  `remote_account_records`.
- `profiles[].ref` names the same singer in every list while `state_epoch` and
  `generation` stay the same, although every `handle` changes with
  `access_revision`. Never compare refs across a change of either. Whoever sings
  under the name of a deleted singer gets another ref, and so does a singer whom
  this Host takes for one of another Host. Actions take the `handle`, never the
  ref. It is neither stored nor sent, and no Remote reads it.
- `plays` counts every song of the singer: those in the account and those that
  this Host has not sent. `legacy_plays` counts the songs of the v1 singers whose
  records are theirs (see below), found by name. `last_used_at` is in
  milliseconds, as in v1. Deleting the singer removes `plays + legacy_plays`
  songs. The numbers are as old as `as_of`: later songs of another Host are
  deleted as well. Two singers of one name each show the same `legacy_plays`, so
  never add these up. Clearing the account removes the sum of `plays` and all
  songs of v1.
- `profiles[].deletion` is `null`, `"running"` or `"waiting"`: the user has
  confirmed the deletion of this singer, and it has started or not. While one is
  unfinished, `ready` is false but `profiles[]` stays, so that somebody else can
  be deleted as well. The Host forgets a singer as soon as the Worker accepts
  the deletion, and everybody if the account is cleared. The row is gone then,
  although the job may go on for minutes. Only a `deletion` of `null` (below)
  says that nothing is left to do. `plays` is `null` until the image after a
  deletion is read, never 0. A deletion that is repeated stays `"running"`.
  `access_revision` changes once when a waiting one begins, and once more if
  another Host was faster and the account had to be read before the next try.
- Until the older half of a deletion is done too, `view.singers` leaves out
  every v1 singer it takes, previous names included. A name that a singer who
  stays has now is not left out.
- `deletion` is `null` or `{"status", "removed", "waiting", "clear"}`.
  `waiting` counts the deletions that have not started. `clear` is `null`,
  `"running"` or `"waiting"` and concerns the whole account. If the older half
  is done first, `clear` is `null` while the job goes on and `deletion` remains.
- `rejected` is `null` or `{"kind", "label", "reason"}` of the last deletion
  that was given up. `label` is the confirmed name of the singer, else `null`.
  `reason` is `renamed` (another Host has given the singer another name since),
  `revision_changed` or `epoch_changed` (the account never stopped changing) or
  another code of the Worker.
- `stats_erase` of a singer or the account needs no `expected_rev`. Send the
  `expected_access_revision` that came with the list: later changes do not
  matter, because a handle names the same singer for as long as the Host runs
  with this account. Deleting one song still needs both current revisions.
- Two refusals of these actions name their reason. `409 deletion_pending`: a
  rename, the deletion of one song or `stats_sync` has to wait for the end of
  the deletions. `409 account_not_read`: nothing of the account is read yet.
  `503 account_unavailable` is left for all others.
- A rename also renames every v1 singer of the old name, whichever Host chose
  it. That happens in the checkpoint that takes in the new name, never before:
  the account decides about a conflict. A singer known only to this Host
  changes at once. v1 sends its names through its own outbox. It keeps the old
  name for now if a deletion or rename is unfinished, if v1 is not read yet, if
  another singer had the old name or if somebody has the new one. The Host
  remembers every name that was left behind and tries again with each later
  change of v1 or of the account.
- The v1 records of a name are those of one singer: of the one who gave the name
  up and left them behind, else of whoever has the name. So somebody new who
  takes such a name shows none of them in `legacy_plays`, and deleting the new
  singer keeps them. Deleting the one who left them deletes them. While somebody
  else has the name, they are not renamed. If two singers had the name and only
  one gives it up, the records stay with the one who keeps it. Only a Host that
  took in the rename knows this. Any other goes by the present name.
- `legacy_rename` reports the previous names of a singer: `null` when v1 has
  nothing to rename, else `{"old_name", "renamed"}`. With `renamed: false`, v1
  still has records of this singer under `old_name`, one of the names left
  behind. Somebody else may have that name by now. The field
  returns to `null` when they are gone or fit again. Pages never compare names
  themselves.
- `pending` counts unacknowledged events, including transport retries and those
  of a new singer for whom a full account has no room
  (`host.delivery.pending_in_current_epoch`). A song that is dropped leaves the
  store at once. The diagnostics count it (`stats_v2.dropped`), never
  `pending`, the settings or a shared summary.

- `user_sync.stats_v2_paused_until` in the snapshot and `stats_v2.paused_until`
  in this reply are `null` or the time in milliseconds at which such a pause
  ends. A past time means nothing.
- `user_sync.stats_v2_storage_full` in the snapshot and `stats_v2.storage_full`
  in this reply are true while songs stay on the Host because the service had no
  room for them. It is not known when that ends.
- `user_sync.stats_v2_full`, in the snapshot and in this reply, says that there
  is no room for another singer, on this Host or in the cloud. The songs of a
  new name are then lost and only counted in the diagnostics.
  `singer_capacity_reached` concerns the 30 names of v1 and is always false
  with admission.
- With admission the older actions `delete`, `clear` and `rename` would do half
  of what they say, so the Host refuses them with `409 use_account_stats`. A
  `delete` or `rename` still works for a name that no singer of the statistics
  has. Before the account is read nobody knows, and the answer is
  `409 account_not_read`. Without admission nothing changes.

- `past_names` of `GET /api/user-sync` holds every name of v1 and of the
  account statistics once, the last used first. v1 keeps 30 names and the
  statistics 200, and nothing is cut off. A row is `{"display_name",
  "last_used_at", "member"}`, plus `singer_id` when v1 has the name. `member`
  is the ID of the present member who has the name, else `null`. A singer who
  is being deleted, a v1 record that is being deleted and an old name after a
  rename are left out. Without admission the rows are the v1 singers, as before.
- `bind` takes either `singer_id` or, for a row without one, `name` with the
  `display_name`. `version` and `member` are the same for both. `already_bound`
  means that the member sings under another name. Read the member of the chosen
  row from the reply. v1 does not learn the name. Somebody who asked for songs
  is in the list only if v1 has the name or a song of theirs has counted.
- Remotes read the same list as `{"name", "requester"}` only, under the
  existing setting for previous names.

## Integration checks once the corresponding consumers land

- Re-run the Node command with `BILIKARA_TEST_STATS_V2_NATIVE=1` and an absolute
  `BILIKARA_TEST_NATIVE_ALPHA_BINARY` for a real Host whose service does not
  declare v2: the library stays v4 and the older statistics keep working. Use a
  freshly built Host. The scoped answers of an upgraded library are checked by
  the `scoped_` and `mobile_host_and_remote_stats_roles` tests of the runtime.
- With `BILIKARA_TEST_STATS_V2_UI=1` the same command checks the three locales.
  Run `tests/account_stats_browser.test.mjs` on the actual clients for the
  initial view matrix and revocation while a Remote reply is outstanding.
- For the Worker, use disposable local D1 and a matching user-sync Worker with outbound
  access disabled. Apply 0003_v2_accounts.sql, 0004_v2_facts.sql,
  0005_v2_delivery.sql, 0006_v2_consistency.sql and 0007_v2_retention.sql.
  Exercise the worker, delivery and consistency suites, including
  `the Worker deletes a cold detail by credit, with no resurrection and no hot loss`.
  Use `delivery.json` rejected_references and epoch_change instead of accepting
  legacy reference replay. Check server receipts and debits independently.
- For the two-Host delivery test, set `BILIKARA_TEST_USER_SYNC_WORKER` to
  the absolute path of a verified local copy of the offline v2 Worker with
  its locked dependencies and `wrangler.v2-local.jsonc`.
  Set `BILIKARA_TEST_STATS_LIB` to the absolute path of the Rust
  `bilikara_runtime` library test executable built with `native-host`.
  Run `node --test tests/account_stats_v2.delivery.mjs`. The harness uses
  disposable Miniflare D1, denies outbound requests and drops the first
  successful response. After restart, the original envelope must be replayed
  byte for byte. The test also fills the singers of another
  synthetic UID, checks a real Worker 429 with simulated limiter
  denial, and fails on any probe from a legacy store or unadmitted node.
  Preserve the unadmitted and disconnected peer denial tests.

## Native delivery when a private v5 store is present

The Host requires both a private v5 store and prior admission of the exact
sync endpoint for v2. The admission is process-local and empty by default.
Only isolated tests currently opt in. A v1 login alone never authorizes a
v2 request. Legacy stores and unadmitted endpoints attach no v2 workers,
send no discovery probes and retain the legacy settings response.

For later production enablement, the native Host owns the node
declaration. In `native_host/mod.rs`, after `user_sync::root` resolves the
configured URL and before `stats_sync::start`, check the exact root against
the release's explicit list of v2-capable nodes (currently empty). Pass a
match through AppState to `stats_v2::schedule::Runtime.admitted_root`.
Leave it unset for unknown roots. A user-supplied URL alone cannot opt in.

Without either prerequisite, `GET /api/user-sync` omits `stats_v2`. The UI
must treat the feature as unavailable, hide account statistics and management
controls, and continue using the legacy `/api/stats/summary` view. Keep v1
sync available. Do not show zero account totals, prompt for an upgrade,
or probe a v2 route to decide whether to show the controls.

## Native Host and Remote reads

Desktop, Android and iOS Hosts use the same authenticated Rust routes.
Android uses the Host listener and iOS can use the owned document's
`request-json` bridge. The built-in Remote uses the joined room's HTTP
identity or public peer connection. It has no Host bridge or Worker access.
The Host alone can change sharing via `POST /api/user-sync` with
`action=remote_account_records`, `generation`, `expected_access_revision`
and a boolean `enabled`.

Read `capabilities.stats_v2` from the caller's state before selecting a scope.
It includes `session`, `account`, the decimal string `access_revision` for
authorization and two opaque change tokens (see `states.json`).

- Compare `session_revision` for the room and `account_revision` for the
  account by equality only. Tokens change on relevant results and reset
  across Host restarts and generation changes. Progress, heartbeats and an
  unchanged pull leave them alone. A changed token travels with an increased
  `state_revision` on the existing state channel. Public `session_played`
  still omits `ended_at`.
- Project tokens for the receiving principal, including cached and public
  state. All room readers get the session token. Omit the account token
  entirely without account read access. On omission clear account results
  immediately, even when the room token is unchanged. A transient summary
  failure with access intact keeps the token and returns the summary error.
- Refresh only an open statistics panel, coalescing rapid changes. Do not
  redraw the workspace or rebuild lists for token changes.

On `top_songs[]`, `karaoke_king[].favorite_song` and `night_owl.song`, the
display fields `title`, `owner_name` and `cover_url` are optional. Treat empty
strings as missing and show `bvid` when the title is unavailable. The Host
enriches only authorized result rows from local records, then local catalog
or cache metadata, applying the same cover restrictions as for room songs.
No network lookup, account upload or checkpoint change is involved.

With the capability present, request `GET /api/stats/summary?scope=session` or
`?scope=account&range=30d` (also `all`, optionally with an opaque `singer`).
Public peers use `stats.summary.v2` with the same fields and the current
`access_revision` in the typed request body. The relay authenticates the
peer under the same lock that captures the request. Both transports check
the connection and authorization again before returning a cached or fresh
result. After reconnecting, fetch capabilities again.

### Device history and old account records

The Host keeps its **device** view, including archived sessions and songs
played without signing in. Use the original HTTP request without `scope`,
with `range=all` (default when signed out) or `range=30d`. Device totals
are independent and never added to account totals. The `queries` table in
`access.json` tests only the schema 2 parser. With v2 enabled, LAN and
public Remotes get 426 `stats_upgrade_required` for the old request, including
`stats.summary`. LAN requests with an explicit `scope=device` also get 426.
The public wire schema rejects that scope before dispatch. Sharing does not
change either check. With v2 off, the existing device API is unchanged.

Desktop import retains played session files and native v1–4 archives. The
device view reads archived sessions plus the current one exactly once and
does not apply the account mirror's 10,000-song limit. Existing native
checkpoint size and integrity checks still apply. A v4 account mirror remains
in user sync through v5 saves and record collection, including when disabled.

Only a Host account summary includes old performances from the active UID's
enabled v1 mirror. See `legacy.json`. No migration, grant, upload or change
to server totals occurs. LAN and public account summaries still use only v2.

- `lifetime.confirmed_plays` on the Host includes the v2 confirmed count plus
  `legacy.songs`, the visible v1 **play count** for the selected singer or
  all singers, independent of the time filter. Label it cumulative. The mirror
  can include unsent plays. Removing an old record can reduce this total.
- `legacy.songs_in_range` counts old plays actually included in the current
  detail result after the combined 10,000-play window and filters. Use it
  for the 30-day annotation and omit the annotation for zero.
  `legacy.capped` means the mirror reached 10,000 songs and may be partial.
  Omit `legacy` for zero visible old plays unless capped, including when a
  singer filter matches none. Never add either number again.
- Match by UID and event ID with v2 taking precedence. Do not guess from
  time and video. A unique v2 name match under `past_name_key` combines
  display rows only. An ambiguous or absent match leaves a separate entry.
  Removing a v2 profile cannot remove old plays.
- Old end times use the Host's current local zone. Missing session identities
  and starts are never inferred. In a mixed result `availability.sessions`
  is `partial` and only known sessions count. With only old plays it is
  `unavailable` and `totals.sessions` is null.
- During unresolved v1 deletion, hide the affected old songs immediately and
  set `legacy_delete_pending: true` without identifying the target. Follow the
  mirror again on settlement, including after rejection. V2 deletion uses
  its own status. Drop the old projection on logout, UID change or disable.
  The Host's `account_revision` changes on affected results, including this
  flag, visibility and counts. The Remote token and response never reflect
  these changes. Compare the alternative pending states in `states.json`.

An active receiver contributes its handback position toward the halfway
threshold. A live receiver can show a different extrapolated position.
During handback the page must finish the restore commands and confirm playback
of the current item and generation. From then on, local playback counts even
if a receiver retry or network wait is still in progress. This includes a
receiver paused at disconnect and later resumed on the page. A paused page or
a transition hold cannot advance recovery progress. Background playback uses
the native sound clock. Replaying seconds after a seek or returning to the TV
uses the same event and halfway flag. Only an authoritative end commits a
qualified performance. Unknown output cannot start or confirm an idle deadline.

### Integration checks

The Rust Runtime tests below use synthetic data and the `native-host`
feature. Receiver observations and failure callbacks are simulated. The
tests exercise the actual transitions and routes without certifying a
physical receiver, phone WebView or background audio device.

| Behavior | Test |
| --- | --- |
| Durable before send, restart, lost ACK | `publish_failure_never_authorizes_a_merge_and_restart_recovers_the_exact_envelope`, `upload_restart_retry_ack_and_epoch_do_not_duplicate_or_rebind`, `tests/account_stats_v2.delivery.mjs` |
| No polling or empty merges | `legacy_does_not_attach_or_pull_and_empty_idle_never_polls`, `v1_only_root_does_not_attach_probe_or_change_the_stored_account` |
| Idle, resumed playback and room close | `upload_new_song_at_59s_cancels_old_deadline_and_uid_change_fences_reply`, `room_close_and_expired_timer_cannot_seal_twice` |
| Old ACK and rejected envelope fences | `stale_rejection_wrong_front_and_eviction_cannot_rewrite_the_outbox`, `neither_a_leaving_singer_nor_an_unknown_epoch_can_be_sealed` |
| Deleted singers stay deleted, on every Host | `a_host_that_was_offline_never_brings_back_a_deleted_singer`, `same_name_songs_from_before_a_deletion_follow_the_shared_cases`, `a_singer_deleted_before_the_next_read_stays_deleted` |
| Songs of the others survive a deletion | `songs_of_the_others_survive_a_deletion_in_every_state` |
| Permanent refusals and a full account | `a_permanent_refusal_costs_only_the_refused_songs`, `a_full_account_keeps_the_new_singer_waiting_and_goes_on_with_the_others`, `the_next_song_of_a_refused_singer_counts`, `a_song_that_only_the_request_spoiled_is_kept` |
| One singer per name | `a_new_name_is_one_singer_unless_both_hosts_send_it_at_once`, `a_lost_reply_keeps_the_singer_and_counts_the_song_once`, `a_chosen_name_never_joins_somebody_else`, `a_new_singer_is_sent_only_after_a_fresh_read`, `songs_from_before_the_first_read_belong_to_the_singer_of_that_name`, `two_people_of_the_room_stay_two_singers`, `a_singer_that_may_have_arrived_keeps_their_id`, `a_song_from_before_a_deletion_joins_nobody_who_appears_later` |
| Switching sync off | `switching_sync_off_withdraws_what_was_not_sent` |
| Deletion in both services | `a_deletion_is_finished_only_when_v1_has_answered_too`, `a_deletion_waits_for_its_account_through_sign_out_switch_and_sync_off` |
| Several deletions | `several_deletions_run_one_after_another_through_restarts_and_a_lost_reply`, `several_deletions_in_a_row_read_the_account_once`, `songs_that_end_between_two_deletions_go_first`, `whoever_sings_while_deletions_wait_keeps_exactly_the_later_songs`, `a_clear_takes_everybody_up_to_its_confirmation_and_nobody_later`, `switching_sync_off_keeps_every_waiting_deletion_and_its_name`, `a_change_on_another_host_only_delays_a_deletion`, `a_singer_with_another_name_by_now_is_not_deleted`, `a_new_name_of_this_host_does_not_stop_the_deletion`, `a_deletion_that_never_finds_a_quiet_moment_is_given_up`, `one_list_serves_several_deletions_whatever_changes_meanwhile`, `the_clock_of_the_host_does_not_move_the_end_of_a_deletion`, `what_cannot_be_done_during_a_deletion_names_the_reason` |
| Records that a deletion or rename missed | `a_singer_who_never_arrived_is_deleted_in_v1_even_if_sync_was_off`, `a_batch_that_arrives_after_the_deletion_is_deleted_as_well`, `two_renames_in_a_row_take_the_old_records_along`, `an_old_name_that_somebody_else_has_now_is_left_alone` |
| Old page actions and a full account | `the_old_page_changes_only_records_that_the_statistics_do_not_have`, `a_full_account_keeps_the_new_singer_waiting_and_goes_on_with_the_others` |
| Signing out keeps unsent songs | `signing_out_or_switching_accounts_keeps_the_unsent_songs` |
| A 404 of a v1 Worker deletes nothing | `only_the_404_of_a_v2_record_says_that_it_is_missing` |
| Profile deletion after failed pull | `erase_after_failed_final_pull_uses_latest_receipt_revision` |
| Forgery, disconnect, reconnect, revocation on cache hits and stale reads without a Host refresh | `scoped_shared_cache_rechecks_http_peer_and_account_on_publish`, `scoped_peer_requires_live_epoch_sequence_and_strict_envelope` |
| Equal summaries, redacted errors and revision invalidation on restart | `stats_routes_bind_admission_to_transport_on_cache_hits_and_hide_private_errors`, `sharing_and_access_revision_are_rechecked_on_hits_misses_and_restart`, `unavailable_hides_the_account_and_a_new_epoch_writes_new_envelopes` |
| Mobile Host and Remote roles | `mobile_host_and_remote_stats_roles_use_the_same_routes_with_and_without_admission`, `stats_native_json_preserves_scope_filter_and_access_errors` |
| Receiver clock and paused or playing loss, manual return and replay | `stats_live_receiver_uses_the_loss_anchor_and_never_advances_during_recovery`, `stats_loss_handback_playing_and_paused_abandon_and_replay_one_performance` |
| Network retry, handback reports and idle deadline | `stats_network_wait_retry_and_receiver_resume_keep_the_same_cycle`, `stats_confirmed_web_handback_counts_while_reconnecting_or_waiting`, `stats_paused_receiver_stays_idle_until_page_plays_without_local_progress` |
| Page, background and receiver progress | `stats_web_finishes_after_loss_with_both_threshold_flags`, `stats_same_local_song_with_and_without_pause_qualifies_once`, `stats_waiting_for_network_counts_the_same_with_background_sound_and_web`, `stats_receiver_poll_uses_the_worker_loss_anchor_even_when_display_is_ahead` |
| Admission off and account privacy | `stats_disabled_keeps_display_and_page_threshold_even_during_reconnect`, `stats_unavailable_and_private_denials_are_independent_of_login_state` |
| Next during loss, track switch and local audio | `stats_next_fences_old_loss_and_late_receiver_observation`, `stats_switch_track_rebinds_generation_without_restarting_the_song`, `stats_native_background_requires_a_live_sound_clock_and_rejects_stale_callbacks` |

## Delivery and recovery

Identity recovery pulls before ordinary merges. An idle deadline, a room
change, recovery or manual sync can seal drafts. Empty drafts produce no
merge. Opening the Host account view can refresh data at least 15 minutes
old. Remote reads and the passage of time alone never trigger a refresh.

After a reply, leave at least two seconds before the next merge, including
when splitting a definitively rejected batch. A timeout or server failure
backs off exponentially to at most one hour. For HTTP 429, also honor the
server's Retry-After deadline across restart. Only outstanding work arms
a retry or deletion status check. A blocked deletion stays frozen.

An admitted Host includes `user_sync.stats_v2_status` in its private state
snapshot. It has the same value as `stats_v2.status` in the settings reply.
Use `expired` while the Bilibili login has expired: `user_sync.status` says
`signedOut` then, but scanning again brings the account back. Use `deleting`
until a deletion is finished in both services, `blocked` for a deletion that
needs intervention, `unavailable` for an unreadable mirror, `offline` for a
readable one with sync failures and `ready` otherwise. Unless it is
`expired`, check the existing `user_sync.status` for `signedOut` or
`conflict` before suggesting login. No identifier, job detail or additional
revision is broadcast.
`user_sync.erase_rejected` equals `stats_v2.erase_rejected`.
`user_sync.allow_remote_account_records` tells the pages of the Host whether
Remotes may read the account. `user_sync.unsent_songs` also counts the v2 songs
that are waiting: with those of v1 they are what switching sync off drops.
Signing out or switching accounts keeps them for their account.
Remote snapshots and Hosts without v2 admission omit these fields, and
without admission `unsent_songs` counts v1 alone.

For a running deletion the Host schedules up to four status checks at
15-second intervals before returning to 60 seconds. The fast-check count
is scoped to the current Host login and resets on a new erase. A retrying
job retains the 60-second interval. HTTP backoff and Retry-After still
apply. No job means no status requests.

If planning or applying a reply fails (invalid receipt, inconsistent snapshot
or failed checkpoint), the Host also backs off in memory, doubling the delay
from two seconds to one hour. A queued wakeup cannot shorten the deadline.
Honor a longer Retry-After even when saving the deadline fails.

Two limits belong to the whole service. `service_limits` in delivery.json lists
what each request gets. Neither is a failure: reads go on, so the account stays
readable and is not `offline`, and nothing that was refused is lost.

- `429 daily_limit`: the writes of the day are used up. Retry-After reaches to
  shortly after midnight UTC. Any other 429 or 503 that asks for more than ten
  minutes counts as well. Checkpoint the end as `paused_until` and send no songs
  before it. Ignore an end more than 25 hours away: the clock was set back.
- `507 storage_full`: there is no room for new songs, and nobody knows until
  when. Checkpoint `full_until` and ask again after Retry-After, or six hours
  without one, never sooner than an hour.

Merges without events go on in both cases, which are renames and new singers,
and so do deletions. A deletion of a singer does not wait for songs that cannot
arrive. It first sends a merge with only the profile and the consent of every
new singer who has unsent songs: the Worker refuses songs from before a deletion
only if it hears of the singer after it. If that merge is refused as well,
delete all the same.

Later in the day the service takes no writes at all. A rename, a deletion or a
job step that gets one of the two answers is kept and sent again at that end.
Neither a restart nor manual sync does it sooner. A deletion of a singer that
was refused starts anew then, with the songs or the names of the new singers
first.

Set a song envelope's profile `last_used_ms` from the latest end for that
profile in the envelope. Apply this when splitting a definitive rejection.
Never change the body of a retry or rewrite event timestamps. Cap the
profile time on a standalone rename at the time of that request.
Reject a second rename of the same profile until the first is reconciled.
The Host settings flag `stats_v2.rename_conflict` says that another Host
changed the name first or a deletion came in between, so the change was given
up. The next rename or manual sync clears it.

## Wire values and canonical bytes

- contract.json is the vocabulary. Literal schema, scope, origin, rule and qualified
  values are exact. Fields marked nullable are present even when null. A trailing
  question mark means optional. Unknown request fields are rejected. Arrays in a
  merge must all exist. Use the current Host HTTP success envelope `{ok:true,data}`.
  Worker bodies are bare JSON. Errors expose code and HTTP status, plus a Worker
  request_id. Never echo invalid input. Retry-After applies to 429.
- X-Bilikara-UID is one ASCII decimal string. Preserve digits including values above
  2^53. Reject duplicates, zero and leading zeroes. UID scopes data but does not
  authenticate ownership. Never accept a body or query UID. Only the Host talks
  to the Worker. The two fixture UIDs would be unsafe as JavaScript Numbers.
- Start a fresh partition at epoch "1" and revision "0". A new profile uses
  expected_profile_rev "0". A grant starts at consent_rev "1". These and the frozen
  request epoch are distinct. For initial ingestion, profiles and consents in a batch
  precede events. An event must reference the same singer as its consent.
  Each UID has at most 200 profiles (422 profile_capacity). Profile last_used_ms,
  consent granted_ms and event ended_ms may be at most 86,400,000 ms ahead of
  Worker time. Require `started_ms <= ended_ms`. Violations reject the whole
  batch with 422 invalid_event. A grant may be newer than the start: a Host
  that adopts the same-name profile of another Host also moves the songs it
  has not sent yet to that profile and its grant. The exception is a grant made
  after a singer, a grant or the account was deleted: a start before the end of
  the latest such deletion is invalid_event for that grant. Otherwise a song
  that was unsent during the deletion, and so has no tomb, would return under a
  new profile of the same name. That end is
  `Worker time - max(0, sent_ms - confirmed_ms)`, and it never goes back. Both
  are readings of the same Host clock: when the user confirmed, and when this
  request was sent. So neither a deletion that had to wait nor a wrong clock
  moves the end (`erase_time` in delivery.json). All kinds carry both. A
  repeated request_id must match in everything but `sent_ms`. Deleting a single
  event sets no limit.
  The end is on the clock of the Worker, but a song has the clock of its Host.
  So never rely on a comparison of the two for a new singer.
  Grants from before the deletion keep taking late songs, so on a new epoch a
  Host first drops unsent songs by their old IDs and only then merges by name.
  Times are integer UTC ms on the wire and seconds (possibly fractional) in summaries.
  An end before the start, an invalid page, an absent ID or an unqualified event
  is invalid. A batch is atomic. Validate shape before looking up receipts.
- GET /v2/snapshot and /v2/changes take cursor and limit. Snapshot next is null on
  the final page, which alone returns a delta_cursor. Delta next is a page cursor until
  done, then a fresh sync cursor. Only the final delta page includes totals, up to
  200 singers and their sum. No row of a change holds one. Bind
  cursors to UID, epoch and high watermark. Replace absolute totals only on completion.
  Omit `delta_cursor` and `totals` on their respective nonfinal pages.
  Neither can be null. A page can have fewer rows than the limit asks for. Only
  next and done tell where it ends. A page of changes covers the next `limit` rows of
  the log and leaves out those that a later row replaces, so a page in the middle can
  be **empty**: `changes` is `[]`, `done` is false and `next` is a new page cursor.
  Go on with it. Every page cursor is further on than the one before
  (`change_pages` in delivery.json).
  After 60 pages of changes without the end, the Host gives its cursor up for
  good and takes a snapshot at once. An interrupted read starts again from its
  cursor, and two Hosts of one account share the limit of about 180 reads a
  minute.
  Snapshot and change profile rows use `profile_rev`
  (`worker.profile_row`). Writes alone use `expected_profile_rev`.
  POST /v2/merge returns event ID arrays in input order. A matching batch_id with
  the same body replays the original receipt. A new batch_id with a prior matching
  event returns it under duplicate. An altered prior batch fails batch_conflict.
  An altered prior event in a new batch fails event_conflict. Deletion epoch and
  revocation checks take precedence over cached success. POST /v2/erase uses
  key=null only for clear-account. GET /v2/receipts/{batch_id} never advances a cursor.
- A receipt lookup returns `worker.receipts.committed` with request_hash or
  just `{"status":"unknown"}`. The latter cannot prove noncommit. The separate
  merge response `worker.receipt` carries the event ID arrays.
- GET /v2/daily takes inclusive UTC start_day and end_day (Unix day numbers),
  optional singer_id and limit up to 90. Continue with cursor and optional limit.
  Rows are ordered by day and carry the count `n`. The last next is null.
- POST /v2/erase returns a job with job_id equal to request_id. HTTP 200
  means done, 202 means running or a replay with a nonterminal status. The
  request does the first part itself, so a small deletion is done at once.
  POST /v2/jobs/{job_id} has no body. It does the next part and returns the
  same job, with 200 when it is done and else 202. Repeating it is safe, also
  after a lost reply or beside the scheduled task. It shares the write limit of
  60 requests a minute and account with merges and deletions.
  GET /v2/jobs/{job_id} changes nothing and returns HTTP 200 for any known job. Use
  `worker.jobs.job` for readable progress, including optional last_error.
  If progress cannot be decoded, only job_id, blocked status and last_error
  are present (`worker.jobs.unreadable_progress`). Do not infer zero removed
  or unlock the account from that response.
- For digests.json take the first event of A. Serialize UTF-8 compact JSON without
  BOM or newline. Sort ASCII object keys recursively in ascending byte order,
  preserve array order, normalized names and raw Unicode, use JSON string escapes
  without escaping slashes. Scalars are strings, booleans, null or integer decimal
  numbers. Never coerce decimal strings. Hash the array [domain, uid, payload].
  SHA-256 hex of domain stats.v2.event uses the complete immutable event object.
  Domain stats.v2.batch uses the entire A request including batch_id and epoch.
  The event credit key uses HMAC-SHA-256 over domain stats.v2.ek and the event_id
  string as payload. The vector uses exactly 32 zero bytes as a **test-only** key.
  Neither the UID nor those digests are authorization. event_other_uid_sha256 uses
  the same event under other_uid. Profile renames must leave the event digest intact.

## Delivery and quota vectors

- The Worker accepts up to 100 rows and 65,536 bytes per merge. During the pilot
  The Host sends at most 20 rows per merge, summed across the three data arrays, still within
  the byte limit. Split before sealing, keeping parents before dependants. The
  pilot cases assume small rows. Retries of a sealed batch keep its exact body.
- For a successful merge, accepted and duplicate partition the submitted event
  IDs. Each array preserves input order. **evicted is the ordered subset of
  accepted already cold at commit**, including late arrivals. A previously hot
  row displaced by this merge is evicted via delta only, even when resubmitted
  as a duplicate. A duplicate gives no evidence of current hot membership.
  The Host keeps receipt_rev until the corresponding pull completes. Exclude evicted
  IDs from pending detail projections immediately. Apply prior hot evictions
  and replace absolute totals on pull. Never advance a cursor from a receipt.
- Seed full_window on one UID with both A and B profiles and grants, A.events[0]
  as the oldest hot row, and 9,999 distinct later filler rows. Start with no cold
  credits. Resolve event_refs against batches.json and submit only those events.
  Compare the three receipt arrays, then replay the identical batch for the same
  receipt. With a fresh batch ID expect new_batch_same_events and unchanged totals.
- The Worker caps **active grants per UID at 240** across profiles. No per-profile limit.
  Count distinct new grants atomically, excluding previously active IDs from
  the increment. Revocations free slots. Each capacity case starts independently.
  The revoke case uses a grant without contributions. A valid merge exceeding
  capacity fails in full with HTTP 422 consent_capacity and no Retry-After.
  Existing grants, their events and revocation remain usable at the limit.
- The Host writes one grant per singer, so 200 singers never reach that cap. Only a
  new singer needs room (422 profile_capacity). Keep the songs, send those of
  everyone the Worker knows, and show the issue. Try again with the next image
  that has room. HTTP 503 unavailable follows transient backoff and keeps the
  original batch ID.

### Deletion fences and retries

- **Every committed erase advances the UID epoch**, including one hot or cold
  event. Advance once per operation, including at long-job admission.
  Replaying its request_id cannot debit or advance twice. This invalidates
  other Hosts' cursors and pending writes.
- The Worker checks epoch at admission and commit, including before replaying success.
  Stale writes fail atomically with 409 epoch_changed.
- **A sealed batch is never sent with only its epoch changed.** A retry in the
  same epoch sends the same body and batch_id. Lost ACKs and unknown receipts
  do not prove noncommit, so nothing is split or dropped because of them.
- On epoch_changed or a newer epoch, stop delivery, hide the projections, cancel
  retries, reject late replies and pull a full snapshot. Send nothing before it
  is complete. The Host's own next deletion is the exception: nobody can write
  during a deletion, so it may start from the epoch and rev of the job that is
  done, if no song or singer has to be uploaded first. If somebody was faster,
  the Worker refuses it and the Host reads. The snapshot follows after the last
  deletion. Then handle the unsent songs **in this order**:
  1. Drop, by the singer ID they were recorded with, all songs of a singer who
     was in the cloud before and is missing from the snapshot.
  2. Drop the copies that waited for a pull. Their outcome is known, so the
     snapshot alone decides whether they survived.
  3. For a singer of whom nothing was ever sent: if the snapshot has a singer of
     that name, drop the songs recorded before this snapshot. Otherwise keep
     the singer. The same applies when the first epoch a Host ever reads for
     an account is above 1.
  4. Put the rest into new batches: new batch_id, new epoch, and the original
     event ID, singer and values. If an earlier attempt was committed after
     all, the songs return as duplicate.
  5. Only now merge by name, and only for songs recorded after the snapshot.
- The order matters. After a merge the old song carries the ID of a singer who
  exists, and the Worker accepts it if that singer's grant is older than the
  deletion. `same_name` in delivery.json has these cases. `merge_first_accepted`
  is what the reversed order wrongly gets accepted.
- A singer with a batch of unknown outcome keeps the original ID. The Worker
  then finds the tomb if that singer was deleted meanwhile. Never merge such a
  singer by name.
- In delivery.json epoch_change, A erases its first event. B's first three
  events are draft, sealed and awaiting-pull copies. All their singers still
  exist, so B sends the first two again and drops the third. Original session
  history stays.

### Permanent rejections

- 422 invalid_event, 409 consent_revoked and 409 event_conflict in the current
  epoch are final for that batch. Nothing of it was written, and the same body
  always fails again. The reply does not name the song. Split the batch in
  half, with new batch IDs, the original event IDs, the same epoch and the
  singer and grant in each half. Repeat until a single song is refused. Remove
  that one from the store, never retry it, and count it in the diagnostics.
  All others are accepted as usual. No error stays on screen.
- 409 consent_revoked belongs here because a song whose ACK was lost can have
  been deleted since. Its tomb then refuses the whole new batch.
- 429, 5xx, timeouts and unknown outcomes are not rejections. Neither split nor
  drop. consent_capacity, profile_capacity, revision_changed and epoch_changed
  have their own rules.
- last_used_ms of a profile in a batch is never later than the last end of the
  songs in that batch. Otherwise one song with a wrong clock would have all the
  others refused through their shared profile.
- `permanent_rejection` in delivery.json lists the expected results.

### Singers after an erase

- Rebuild the account from the new snapshot before resuming delivery. Rotate
  access handles. Keep the local binding of every singer who is still there.
  Remove the binding of a deleted singer. Whoever sings again is looked up by
  name and otherwise created, like anyone new. The song that was playing during
  the deletion does not count.

### Missing in v2, or no v2 at all

- `stats_target_missing` is the only 404 that says something about the data: a
  route of v2 has looked and the singer, song or job is not there. Clearing an account
  without any data is not an error: it is accepted, answers 200 done and sets the
  time limit for older songs.
  Every other
  404 is a service that is unavailable for now, and the request is repeated. A
  v1 Worker answers all `/v2/` paths with 404 and `{"error":"not_found"}`, so
  after a return to v1 a deletion must not pass for done. An unknown path in v2
  keeps `not_found`.

### Deleting a singer or the account

- The records of a person are in both services. Delete a singer in v2, then
  everyone with that name in v1. Clear both the same way. Checkpoint the
  request before the first call and the v1 half together with the accepted v2
  reply. The account stays hidden (`deleting`) until v1 has answered too.
  Both halves survive a restart, retry on their own, and wait while somebody
  else is signed in or sync is off. Read the v1 names once, before the first
  v1 call, so that whoever sings again under the same name is not on the list.
  A singer of whom nothing was ever sent needs no v2 call.
- Everything up to the confirmation goes, and nothing later. Whoever sings on
  under the same name is a new singer from that moment, whether the deletion has
  started or not. The deleted one keeps their songs, but none of them is sent.
- A deletion that is confirmed while another one is unfinished waits in the
  checkpoint and starts when both halves of that one are done and a new image is
  read. Each has its own request. Nobody waits twice. Clearing the account
  replaces the singers that wait, and until it is done nothing is uploaded.
  Restart, network loss, another account and disabled sync keep the list.
- Between two deletions, upload the new singers first. The Worker would refuse
  their songs from before the next deletion.
- Every deletion keeps the name that it was confirmed with, for the v1 half.
  Withdrawing the unsent songs can remove the singer here before that.
- Somebody whom the account does not know yet may be singing when the deletion of
  a singer begins. First send a merge with only their profile and consent, so
  that the Worker takes the song once it has ended. This belongs to the uploads
  below. If it is refused, the deletion goes on and that song is lost. Nobody is
  registered for the deletion of everybody. If the song does not count in the
  end, the singer stays in the account without songs.
- Before deleting a singer, seal only already ended songs of the others in the
  current epoch. Do not wait for an open song. Clearing the account skips this
  step. Disabling sync stops all delivery.
- Give these uploads at most 120 seconds of monotonic time. A connection
  failure pauses the budget until the next attempt. Timeouts, 5xx and
  throttling consume it. Restart begins a fresh budget. Starting or restoring
  the window interrupts prior ordinary network and local backoff once.
  Preserve 429 Retry-After, including the in-memory deadline after a failed
  checkpoint. Within the window respect new failures and their backoff.
  Never start an early merge retry to beat the deadline. At expiry proceed
  with the separate erase request.
- Keep `preparing_profile` with the private profile erase until its final
  expected revision is checkpointed. Freeze the request ID and the body before
  sending, all but `sent_ms`. A merge retry uses the original envelope even after a lost ACK.
  Reconcile receipts before the erase when available. If the final pull
  fails, use the highest numeric revision from the image and receipts.
- A profile erase returning the Worker `404 stats_target_missing` finishes this
  attempt: the first songs of that singer never arrived. No new epoch or removal count can be
  inferred from this response. The v1 half is still due.
- A batch that was under way during such a deletion can still arrive, because
  the epoch has not changed. The Host remembers up to 200 of these IDs. When an
  image shows one of them, the Host deletes it again by itself, through the
  queue and with the old `confirmed_ms`. v1 is done and gets no second deletion.
- The user confirms a singer or everybody, never a revision. After
  `revision_changed` or `epoch_changed`, read again and send a new request with
  the new revision and the old `confirmed_ms`. Wait 2 seconds before the second
  retry and twice as long each time, up to 60 seconds, and give up after ten
  retries. A singer who is no longer in the image has been deleted elsewhere:
  finish the v1 half, without an error. A singer with another name, unless this
  Host has sent that name, stays: reject the deletion as `renamed`. The deletion
  of one song is never repeated.
- If a confirmed erase is rejected, show `stats_v2.erase_rejected` only in Host
  settings. That singer stays, and the deletions behind it go on. A new
  destructive action requires fresh confirmation. Clear the
  warning when the matching deletion or account clear is accepted. A validated
  image also retires a rejected profile or event that is no longer selectable.
  Leaving the detail window does not prove deletion. Keep a rejected account
  clear visible until accepted.

### Long erase and visibility

- The entire UID freezes at job admission. For scheduled debits the approved
  ceiling is **500 credits per UID per step**. Keep 100 until staging passes,
  and fall back to 100 on budget or recovery failure. This does not change
  parent cleanup, merge limits, or the number of UIDs serviced per tick.
  Test 499/500/501 and 10,000 credits across many days, hot and cold rows,
  two simultaneous UIDs, rollback and restart. Check CPU, D1 latency, bound
  payload size, reads/writes and atomic progress with no double debit. Verify
  daily, lifetime, credit and hot counts, other profiles and final unlock.
  Twenty full debit steps for 10,000 credits is not a completion-time promise.
- On confirmed freeze (202 or known active job), the Host hides the entire
  account including other profiles, invalidate access_revision and discard
  in-flight results. Pause UID delivery and keep pending records unsent.
  Playback and session-only stats
  remain available. Do not affect other UIDs. Persist the private job handle.
  The Host drives the job with POST /v2/jobs/{job_id}, 1.5 seconds after each
  reply, and stops at done. A new start goes on with the stored handle. After
  40 replies without progress, or while the Worker says retrying, it asks every
  15 seconds, and for retrying every 60 seconds from the fifth reply on.
  Uploads wait for the end, so the two never compete for the write limit.
  A step that only moved the count is not saved. The scheduled task of the
  Worker finishes the job if no Host does.
  A blocked job is never driven. On startup or manual sync, recheck
  it by its handle with GET until one definite answer is committed,
  even when progress was unreadable. Back off after a transport or
  checkpoint failure and retry the status GET with the same handle.
  Manual sync interrupts ordinary network and local failure backoff.
  Preserve a 429 deadline separately from the displayed issue, in memory
  if the checkpoint failed. Starting the Host again cannot recover a
  deadline that never reached disk.
  The Worker expires completed jobs after 30 days. A job lookup returning
  `404 stats_target_missing` retires the handle without asserting a removal count
  or that the deletion was finished. The Host remembers whom the job deleted,
  by ID. Whoever of them is still in the next image is deleted by a new job,
  and nobody else.
  After completion or expiry require full snapshot replacement and fresh
  authorization before resuming account access.
- The Host shows **删除进行中**, falls back to 本场, disables account actions
  and shows only confirmed progress. Keep retrying visible as recovery in
  progress. For blocked, show intervention required and keep data hidden.
  Never promise an ETA or turn a blocked job into a new erase. A generic
  503 unavailable without job evidence cannot identify deletion. Hide
  account data and show **账号统计暂不可用** while rechecking with backoff.
- Remote immediately clears account DOM, filters, cached images and late
  responses on capability loss. Show 本场 only, with at most the generic
  unavailable message to someone previously viewing account stats. No job
  details, UID, deletion reason or profile data. Keep account access denied
  until reauthorized. Do not auto-switch back or initiate cloud polling.

## Reading the vectors

- A and B in batches.json are literal POST bodies from separate Hosts for the same
  uid. Only the last event of B belongs to its active room. Earlier B sessions are
  closed. A has two qualified pages of one song and one anonymous local performance.
  The remaining local_rows exercise the rejection boundary. The playing row has
  no end and contributes nothing. The progress values are observations, independent
  of wall time. The old 21+2 fixture is independent of these six new events.
- Each two_hosts tuple is [session plays, account detail plays, confirmed lifetime
  plays, pending event count]. null means the Host has not started. In the final
  steps B disconnects with a stale batch, A erases A.events[0], and B attempts to
  replay the stale epoch. An old success receipt cannot resurrect that contribution.
  A new session resets only A's session count. A deleted cloud event never edits
  an unrelated room history.
- summaries.json contains three data payloads for A at A.retry_same_batch_both_pull,
  before opening a new session. The frozen now_ms is 2026-11-01T00:00:00Z.
  Include the end exactly 30 days earlier even though playback started earlier.
  A ends at 04:59 and 05:00 in the recorded zone. The final minute before the
  05:00 boundary wins night_owl. Group by BV across pages. Rank by count descending,
  latest end descending, then stable key ascending. Localized titles are synthetic.
  The catalog is absent. Lifetime is independent of the detail window and stays
  separate from exact rolling totals. For retention use ascending event IDs and
  end times, one singer, and remove only the oldest credit.
- monotonic_traces entries are [monotonic ms, input, cumulative idle triggers].
  Node consumers can use replay.mjs. Pass replayClock a trace and a factory that
  receives monotonicMs()/utcMs() and returns dispatch(action), idleTriggers() and
  optional close(). The adapter pumps due timers on tick. For replayTwoHosts,
  dispatch(step) runs the named transition and read(host) returns {session,account}
  without triggering an extra pull. Rust tests can deserialize the same traces.
  Use an injected monotonic clock starting at zero, separate from now_ms. Each
  trace starts independently. play:N starts a new actual performance. resume:N
  continues it. cast:N transfers the output, local_stop:N then stops only the local
  sink. stale_stop:N has a superseded generation. tick runs due timers. Count
  logical firings even if there is nothing to upload. No HTTP for an empty draft,
  no periodic repeat and no new cycle on a heartbeat. Delivery retries keep batch_id.
- access.json has columns for admitted actors and the default UI. settings_http
  means Host management admission for a valid settings request. peer is the
  internet projection of the same decision, never a Host proxy. Disconnected peers
  retain the existing transport denial. Only an authorized account request accepts
  range=all or 30d and an optional opaque singer. The queries table uses a ready
  Host. Check access before revealing filter errors to a denied Remote. Both
  transports must check access_revision again when publishing a result. On share
  enable Remote stays on session until explicitly switched. On revocation discard
  pending results and clear all account DOM and caches.

## Host account history before v2 admission

`account_history_wire.json` is one recorded exchange: the capability and the
summary of a Host before the upgrade, and what a Remote in the local network and
one over the internet get when they ask for the same. A Rust test compares it
byte for byte, apart from clock and time zone.

`account_history.json` contains independent snapshot fragments, query strings,
replies and error assertions. Only the authenticated Host receives
`capabilities.account_history` while v2 is off. Prefer `stats_v2` if both
are advertised. A v2 Host uses the merged view and omits this capability.
The device summary stays on `GET /api/stats/summary?range=all|30d`.
No new sync, permission, network, checkpoint or Worker operation is involved.

- Show the account choice even when unreadable. Only `account: true` permits
  a read. `status` is `signedOut`, `expired` (login expired, back after
  scanning again), `disabled`, `unconfigured`, `conflict`,
  `pending` (restoring), `retry` (offline or retrying), `deleting`,
  `unsupported` (an upgraded library at a service that is not known to take
  its records; never readable) or `ready`.
  Pending and retry can serve an existing mirror including local plays.
  No known mirror during initial recovery means unavailable, never an empty
  success. A pending clear blocks the entire view. A pending singer deletion
  hides that singer and all associated plays, including new ones, and sets
  `legacy_delete_pending: true` on the remaining view.
- In the Host capability, `status: "deleting"` with `delete_pending: true`
  means a single singer deletion awaits confirmation, even before the first
  restore. No singer identity is included. During a full clear the status is
  also `deleting`, but the flag is absent. Hide old results immediately when
  submitting a deletion. SSE sends the latest snapshot and can skip the
  intermediate state if the operation completes quickly.
- Host GET `/api/stats/summary?scope=account&range=all|30d&access_revision=…`
  requires the advertised decimal **string**. Optional `singer` is an opaque
  profile handle. Never send a UID, raw singer ID or display name. On 409
  `access_changed` discard the old result and refresh state. On 503
  `account_unavailable` show the current reason. Missing or malformed fields
  are 400. With a current access revision and readable account, a removed
  or hidden singer handle returns 400 `invalid_stats_query`. Clear the filter.
  LAN Remote receives the same 400 `invalid_request` as for an
  unknown legacy query. Public Remote gains no action or field. Neither sees
  account capability, status, handles or revision signals.
- Compare both returned strings with the latest capability before rendering.
  `access_revision` fences login, sync switches and Host lifetime.
  `account_revision` is equality-only and tracks changes to the mirror and
  delivery state. Drop stale requests, filters and displayed data immediately
  on access loss or change. Never use `revision` as a substitute.
- Schema 2 uses the existing account rankings. `legacy.songs` counts visible
  stored plays for the selected singer or everyone, including local uploads
  still pending. `legacy.songs_in_range` counts the selected period.
  `legacy.capped` warns that the mirror has reached 10,000 plays before
  filtering. At most 30 singers can be stored. `lifetime.confirmed_plays`
  follows the merged legacy display convention and is a mirror count, not
  proof of cloud acknowledgement or an unbounded lifetime history.
- `sync.as_of` is Unix seconds at the last successful v1 sync seen in this
  process for this UID. Omit it when unknown, including after offline restart.
  `sync.offline` marks retry state. `sync.pending` counts visible local
  pending songs. Only qualified, ended, attributed performances are stored.
  The v1 record has an end time only. Use the Host's local zone at that
  instant. Sessions and streaks are null with availability `unavailable`.
  Missing song titles are empty strings. Display the BV identifier instead.

## Host account song display

`song_display.json` illustrates `POST /api/stats/song-display`. Use the
same request for either account capability. Only the authenticated Host
can use it. LAN Remote gets 403 `forbidden` regardless of account state.
There is no public relay action.

1. Render the summary immediately with BV fallbacks. While the account
   panel is visible, submit its current `access_revision` and
   `account_revision` strings, `range` (`all` or `30d`), the same optional
   `singer` handle and `bvids` (1–11 distinct visible BV IDs). Only
   `top_songs[]`, `karaoke_king[].favorite_song` and `night_owl.song`
   for that filter qualify. Invalid fields, an oversized list or any
   unrelated ID reject the entire batch before lookup. No UID or URL.
2. Use the existing summary cache to validate the filtered ranking. A
   30-day entry can expire without a revision change. On 400 reload the
   summary once and use the new ranking. Never resubmit the same failed
   batch or loop on 400. Check both revisions on admission and again at
   publication. On 409 discard and refresh state. On 503 clear the
   unavailable account view.
   Ignore stale replies after changing views or filters. Patch titles,
   uploaders and covers in place without replacing cards or moving scroll.
3. `songs` always has a nonempty title. Empty strings for `owner_name`
   and `cover_url` mean absent. Look up new IDs in request order, then
   retry transient failures oldest first so a single bad ID cannot
   starve the remaining songs. Only
   submit the returned `pending` IDs again, after at least `retry_after_ms`
   milliseconds. Stop when hidden or pending is empty. An ID absent from
   both lists is a terminal miss for this view. Keep its BV and counts
   without showing an error or revealing why the lookup failed.
4. Consult local material, the local display cache and the downloaded
   catalog before using the public video metadata service. At most one
   upstream lookup per call, one in flight across Host pages, starts at
   least one second apart. A 429 backs off across pages. No background
   queue, credentials, account service calls or per-account BV diagnostics.
   An in-flight lookup may finish after cancellation. Respect content
   restrictions and existing cover checks. Never expose blocked metadata.
5. Cache at most 512 public BV display records locally for 30 days under
   the media cache. No account, singer, event or ranking data. Cache
   cleanup discards `.stats-song-display.json`. Full native-directory
   migration keeps media cache bytes intact. Neither legacy conversion
   nor account and history exports use this cache as user records.
   Adding or removing display hints leaves both revisions and the state
   stream unchanged. Even on a summary cache hit the next Host account
   summary includes the current hints.
6. Network errors, timeouts and 5xx leave IDs pending. Delay retries by
   30 seconds, doubling up to 5 minutes. Rate limiting starts at 60 seconds.
   HTTP 412/429 and API limits (-352, -412, -509, -799) use that longer
   delay. Video-specific refusals (-400, -403, -404, 62002, 62004, 62012)
   and expired favorites stop public lookups but preserve existing local
   and catalog titles. Only content restrictions suppress local hints too.
   Keep misses in memory for one hour (up to 512 IDs per Host).
