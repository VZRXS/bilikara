# Internet Remote v1 protocol boundary

Internet Remote is opt-in. The Host's phone access menu always offers the local
entry; its Internet entry creates a signaling room for one to twenty-four hours
(twelve by default) with one shared QR code. Every Remote scans the same code and
enters the 4–32 character room password that the Host shows. The LAN Remote's
HTTP/SSE behavior is unaffected and stays available beside a public room.

## Boundary

Internet Remote messages enter a dedicated Rust decoder. They are never
translated into an HTTP method/path or forwarded to the LAN route table:

```text
WebRTC DataChannel bytes
  -> Host page transport (password gate, rate limits, bounded queue)
  -> bounded frame assembly
  -> decode_remote_request_v1
  -> per-device capability check
  -> typed Rust dispatcher
  -> authoritative rust-runtime AppState
```

| Part | Owner |
| --- | --- |
| Decoder, capabilities, public state types | `rust/src/internet_remote_protocol.rs`, `rust/src/ktv_protocol.rs` |
| Peers, epochs, replay windows, state projection | `rust-runtime/src/internet_remote.rs` under AppState |
| Host-only routes and Host I/O | `rust-runtime/src/native_host/internet.rs` |
| Host page, Remote page, shared framing | `static/internet-remote-host.js`, `remote-transport-client.js`, `internet-remote-transport.js` |

The decoder is pure: callers supply the expected lane, the connection epoch, the
last accepted sequence and the approved profile. The routes under
`/api/internet-remote/*` (`state`, `qr`, `peer/open`, `peer/close`, `dispatch`)
require Host authorization. No LAN client can use them, and the signaling Worker
never sees them. The retained Python Host has loopback-only adapters for the same
Rust decisions; it owns no peer, replay, capability or AppState policy.

No change may expose the LAN server, add arbitrary URL or HTTP proxy operations,
or reuse the LAN route table as the Internet capability model.

## Envelope

Requests use a fixed top-level envelope:

```json
{
  "v": 1,
  "lane": "control",
  "epoch": "base64url-128-bit",
  "seq": 1,
  "id": "uuid-v4",
  "kind": "catalog.search",
  "body": { "query": "example", "limit": 20 }
}
```

Validation occurs before dispatch:

1. 16 KiB request limit.
2. Exact top-level schema and protocol version.
3. Expected lane and current connection epoch.
4. Positive, JSON-safe, strictly increasing sequence.
5. UUIDv4 request ID.
6. Closed request-kind table and exact body schema.
7. Field-specific size and range limits.
8. Capability profile.

Epoch ownership and the last sequence of each lane live in the process-wide Rust
AppState. Opening a peer needs a new epoch, which resets its replay window;
AppState initialization and shutdown clear all Internet Remote peers.

## Capabilities

`viewer` allows connection health, sanitized state, statistics, past names the
Host shares, catalog search and browse, local Gatcha browse, pool-config reads,
random candidates and song detail. `controller` also allows the bounded playlist,
playback, player-setting, session-identity, rating, referenced-item cache, Gatcha
management and KTV assistance operations enumerated in the Rust module. The Host
opens every authenticated peer as `controller`.

The controller allowlist is explicit; a new capability is not granted
automatically. Application updates, diagnostics, downloader configuration,
arbitrary URL fetch/open and raw HTTP requests are not protocol kinds.

**Identity.** `session.set_identity` registers or claims a display name. Hosts that
advertise `session_user_edit_version: 1` also support `session.rename` (`name`,
`user_id`, `expected_name`) and `session.resume` (`user_id`). A rename uses the same
serialized Rust command as Host and LAN edits and updates all connected bindings,
without rewriting request or history labels. It keeps the user ID; removal and a
new registration with the same name do not reuse it. State carries ordered
`session_user_entries` and a roster version. Each entry has a zero-based
`join_order`, which reordering and renaming preserve; leaving and rejoining
allocates a new number. Current and waiting items carry the member's stable ID in
`requester_user_id`, or null when that member is gone, while `requester_name` stays
as requested. Older Hosts may omit these additive fields: clients must not infer an
ID from a matching name, and disable rename instead of emulating it by
registration. The fields grant no permission and do not affect queue order.

**Adding songs.** `playlist.add` refers to a canonical BVID with an optional page
suffix such as `BV1ab411c7mD_p2`, or to `youtube:<video id>` for a single YouTube
video; never to a URL or an unchecked request object. An addition is rebased onto
the latest playlist after its Host-side metadata fetch; duplicate and session checks
run against that state. A first request leaves `selected_video_page` absent and
`selected_audio_pages` empty, so that the Host applies its automatic binding. If
manual binding is needed, the Host returns a bounded, sanitized page list and the
follow-up must carry one video page and at least one unique audio page. Rust keeps
and validates that selection across the Host I/O; a failed fetch or binding cancels
the pending reservation. A peer can have eight additions pending.

**Stale commands.** Destructive and ordering mutations carry an expected AppState
revision. A stale one consumes its sequence and returns `accepted: false` with fresh
sanitized state. Playback commands also carry the item ID and playback generation
visible when the user acted; audio-variant changes and cache retries carry the
item's opaque incarnation ID. Rust compares them with the snapshot used for dispatch
before any Host effect, so a delayed command cannot hit a newer song or a re-created
item with the same public ID. Relative seeks are non-zero and at most 300 seconds.
Absolute seeks carry whole seconds; the Host clamps them to the media duration.

**Player delivery.** LAN and Internet controls share the FIFO in Rust AppState, with
a capacity of 16. Generation and item are checked again when a delayed Host effect
is enqueued: a stale effect fails with `stale_command` (409), a full queue with
`player_busy` (429). A successful reply is sent only after that. A new playback
generation clears the queue. Initialization clears pending commands but keeps the
process-lifetime sequence, so a late ACK cannot name a replacement command. Closing
a public room leaves LAN delivery usable. Only the local Host can acknowledge
delivery. An ACK removes exactly the matching head; repeated snapshots retry a
failed ACK without replaying the action. It means that the Host consumed the
command, not that a seek settled or playback succeeded.

**AV delay.** `player.av_delay_action` takes the closed action body of the LAN
control: `adjust` with `delta_ms`, `set_effective` with `effective_delay_ms`,
`reset_local` or `toggle_lock`. It is applied under the AppState lock, so a Remote
must not calculate an absolute value from its snapshot. `player.set_av_delay`
remains an absolute, last-writer setting for older clients. Unknown actions or extra
fields are rejected, and an unavailable action is not retried as an absolute change.

## Remote state

`RemoteStateV1` is a dedicated DTO, not a serialized `AppSnapshot`. It is built from
one authoritative snapshot and contains display metadata, public cache projection,
audio-variant labels, cover URLs and an opaque item-incarnation token for optimistic
concurrency. The token is not a credential and grants nothing. The DTO has no local
paths, media URLs, cookies, diagnostics, update state or tool settings.

The Host route adds bounded public projections of media output, KTV room status,
song ratings, the last two played entries, playback position, source-refresh status
and queue, state revision/epoch, capability markers and `bilibili_logged_in` as a
boolean. Credentials, internal task results and local records are not forwarded.

Cover URLs are normalized to HTTPS and accepted only from the Bilibili CDN
(`hdslb.com`) or `i.ytimg.com`; credentials and nonstandard ports are rejected. The
Remote renders them without a referrer.

Player settings include `av_delay_lock_button_enabled` and
`av_delay_has_local_adjustment`; browsers do not infer them from the effective
offset, and missing values count as false. `cache.retry` with a positive
`audio_page` requests an audio supplement instead of a full retry, under the same
permission and incarnation/revision checks. `audio_supplements` projects each item's
incarnation, page, status, optional progress and candidate audio labels, without
file paths, media URLs or publication internals.

Catalog queries use the shared Rust service with its own public field projection;
see [the catalog service contract](shared-catalog.md).

## Transport and room security

The signaling Worker is a separate private repository. One opaque room is one
SQLite-backed Durable Object with one Host and at most ten Remote signaling sockets.
It stores only SHA-256 token hashes and Worker-generated creation and expiry times.
It never receives search, queue, playback, media or room-password data. It uses the
WebSocket Hibernation API and rate-limits room creation and socket admission. The
client contract at `https://rtc.kevinx96.icu`:

| Step | Contract |
| --- | --- |
| Create | `POST /v1/rooms` with `host_token_hash`, `join_token_hash` and integer `lifetime_hours` (1–24; omitted by old Hosts: eight hours). Returns `room_id`, `created_at`, `expires_at`, or `room_capacity_reached`. |
| Connect | WebSocket `/v1/rooms/<room>/socket` with subprotocols `bilikara-v1` and `host.<token>.<peer>` or `remote.<token>.<peer>`. |
| Service messages | `peer.join` with `peer_id` to the Host; `host.join` and `host.leave` to Remotes; optional `ice.config` to both. They have no `from`. |
| Peer messages | `offer`, `answer`, `candidate` and `leave`, addressed with `to` and forwarded with `from`. |
| Close | Code 4003 means room expired, 4004 room missing or closed; the Remote treats 4002 as a protocol error. The Host deletes its room with `DELETE /v1/rooms/<room>` and its bearer token. |

Bearer tokens travel in the WebSocket subprotocol, not in a URL query. The Remote URL
keeps room ID and join token in the fragment, which HTTP requests do not send. The
password is sent only over the established DataChannel, never to the Worker. The Host
allows five failed attempts per peer and 20 per minute across the room. Authentication
relies on WebRTC's encrypted channel and does not parse certificate fingerprints.

This is an online password gate, not a PAKE. A leaked QR link alone authorizes no
command, but it can consume signaling attempts; rebuilding the room invalidates it at
once. There is no public room directory, and there must be none without a PAKE or an
equivalent low-entropy password protocol.

After both ordered reliable DataChannels open, the Remote leaves signaling, while the
Host socket stays connected for further Remotes and recovery. Offer and answer SDP
include the candidates gathered within eight seconds; later ones use the `candidate`
signal and wait until the remote description is applied. Each peer accepts at most 128
of them, 4 KiB each. The default ICE configuration is Cloudflare STUN plus direct
candidates. Stage deadlines, `ice.config`, TURN and local network tests are described
in [network diagnosis and TURN](internet-remote-network.md). Room creation and
signaling do not guarantee connectivity through every NAT or firewall.

Search and state use the bulk channel, playback controls the control channel, with
independent ordered queues, so that a long browse cannot block controls or heartbeats.
Logical messages are capped at 512 KiB (UTF-8 envelope included) and split into 12 KiB
frames; chunk sizing accounts for JSON escaping. Incomplete transfers share a 4 MiB
budget and an eight-transfer limit. The 32 KiB signal limit of the Worker is separate:
queue, search and playback data never pass through it.

Before queueing frames, the Host may shorten the public queue/history prefixes or a
known read-result page to fit. `public_list_limits` reports each limited array's
`total` and `shown`; the Remote shows one localized notice. Host and LAN data, stable
IDs, queue versions and visible indices stay unchanged. Dense offset pages set
`next_offset` to the first omitted row, keep `has_more` true and preserve
`matched_count`; `paged: true` marks them as recoverable. Sparse or opaque
continuations cannot be invented from row counts and may be refused. An incomplete
editable source or favorites selection fails with
`internet_remote_source_list_incomplete` instead of becoming a draft that could
discard hidden selections.

Mandatory playback and identity data stay complete. If a message still does not fit,
the Host sends a small `internet_remote_message_too_large` reply and no payload frames.
An unusable state keeps the last usable snapshot and blocks further public mutations
until a usable one fits, without closing the connection. If a mutation had already
committed, the rejection carries `completed: true`, and the Remote asks the user to
check the result on the Host or LAN Remote instead of submitting again.

The Host serializes frames per lane, coalesces superseded state and waits for the
DataChannel buffer to drain. Admission limits apply before any external request:

| Limit | Per peer | Per room |
| --- | --- | --- |
| Messages / requests per minute | 180 / 120, 64 queued | – |
| Catalog and Gatcha reads per minute | 12 | 60 |
| Song additions per minute | 20 | – |
| Bilibili-backed Gatcha operations per ten minutes | 6 | 20 |

## Recovery

Each Remote document has a fresh random endpoint ID. Browser storage keeps the
display name, a room-scoped stable user ID and, for invitations with an expiry, the
room password until the room expires (at most 24 hours), so that a reload reconnects
by itself. A wrong password, room expiry, a new Host session or leaving the room
deletes the saved password.

When the connection is lost, the Remote retries for up to 15 minutes with growing
delays. It opens a new signaling socket, replaces the peer connection, creates a new
epoch, authenticates again and resumes its user ID after reading the Host's
capabilities and state. This follows a renamed user and never recreates a deleted
one; older Hosts use name-based registration. Callbacks of an old connection are
identity-checked and cannot close or change its replacement.

Room creation and expiry use Worker time. The Host schedules the returned lifetime as
a duration and treats close code 4003 as authoritative, so a skewed clock cannot
create an expired room or extend one. At expiry the Host closes all its public peers.
If the Host has not connected yet or its signaling socket disappears, the Durable
Object keeps the room for at most fifteen minutes. One alarm tracks the earlier of
that deadline and the room expiry; reconnecting clears the grace deadline, and a
connected Host is never expired by a stale one.

## Deployment boundary

The Worker is not part of the static or Tauri deployment, which must never overwrite
it. The Host treats `https://rtc.kevinx96.icu` as its only signaling service and as the
only origin its QR generator accepts. See
[asset deployment](internet-remote-deployment.md).

## KTV assistance extension

`ktv.presence`, `ktv.status.get`, `ktv.scan.request`, `ktv.scan.accept`,
`ktv.scan.decline`, `ktv.scan.submit`, `ktv.authorization.check`,
`ktv.authorization.link.get`, `ktv.authorization.resume.request` and
`ktv.scan.cancel` enter the same bounded typed decoder on the control lane. Binding
operations require a 64-hex request ID and Host epoch; submitted QR/description text
is limited to 12,000 UTF-8 bytes. Unknown fields or operations, a wrong lane or epoch
and replayed sequences fail closed. Controller capability permits requesting
assistance, not independent room management: Rust also enforces exact connection
identity and the Host-approved one-time grant. A viewer sees sanitized room status but
is never an eligible scanner.

The Host reserves the exact native connection at typed dispatch, then executes only
that validated request; a replaced peer cannot inherit a delayed dispatch. Private
`type: "ktv"` messages use that peer's authenticated control DataChannel, with
monotonic native revision and Host epoch. They are separate from shared state, bulk
broadcasts and signaling, and the peer epoch is checked before delivery. Host
assistance HTTP/SSE projections carry the same revision and epoch, so a delayed
device-list reply cannot overwrite a newer consent request.

Only a permitted submit or an explicit link reply to the candidate owner returns the
official URL, over the authenticated control channel. QR text never enters retry keys
or persistent storage. The Host-only `authorization_link` command returns the current
approved candidate's URL on an explicit local request; it needs the current request
ID, Host epoch and live candidate and never enters DataChannel broadcasts, SSE or
persisted state. Host `check` uses the same bound asynchronous receiver worker as the
candidate owner. Unregistered connections remain status-only; a registered connection
can request explicit Host consent, and Rust rejects ineligible invitations and
requests.

A candidate is bound to its request, exact connection, Host epoch, stable user and
session generation, room generation and original deadline. An accepted scan grant
without its own candidate cannot check a room. Cancel, expiry or replacement drops the
staged candidate without releasing an in-flight rollback lease. When a disconnected
grant ends, a safely staged candidate can remain in a bounded Host-owned recovery
record. Resume requests need the separate Host `approve_resume` command and bind a
fresh connection and request without extending the deadline. Matching user names never
authorize recovery. No candidate survives a Host restart.

Abort or timeout, channel reset, expiry and document retirement remove pending KTV
requests and listeners; a receiver rollback keeps its native I/O lease until done.

Hosts advertising `capabilities.ktv_page_presence` accept `ktv.presence` from
registered controllers. The body carries a document-local 256-bit random `page_key`
(43 base64url characters), an optional prior `connection_id`, a positive JS-safe
integer `seq` and optional `leaving` (true only with an even sequence). Odd sequences
mean foreground, even ones background. The sequence increases across channel epochs;
stale reports cannot change the current visibility. The key travels only to the Host
on the authenticated control channel and stays out of signaling, return frames and
browser storage.

A hidden report or channel loss starts a 180-second grace for an active grant. The
first deadline stands through further background reports and reconnects. On a new
authenticated epoch the same peer, document key, stable user and session generation
can rebind the original connection and request; grant and candidate keep their
deadlines. If a hidden channel stays live and the session completes, is canceled or
expires first, that channel receives the terminal session state. Host-only session
projections show `remote_presence` and, on grace expiry,
`end_reason: "remote_away_timeout"`. The original peer and key can query the private
reason after channel loss. During a transport reset the Remote keeps the dialog and
official URL in memory and disables assistance actions. BFCache suspension closes the
dialog and clears the link. Returning to the page never starts receiver I/O.

When a delivered unload report is followed by channel closure, the old grant ends
immediately. A lost unload report leaves it reserved until the grace or the original
deadline ends. After grace expiry the Host-approved recovery is available for an
eligible, unexpired candidate. A new document needs that approval before it can fetch
the link or check the receiver. Peers without the capability use disconnect plus
Host-approved recovery. See [Pure K assistance](cast-media-output.md) for the LAN
transport and hardware checks.

## Queue mutation concurrency

`playlist.remove`, `playlist.move`, `playlist.move_next`, `playlist.play_now`,
`playlist.resort` and `playback.next` accept an optional `expected_queue_version` (64
hexadecimal characters). Clients send the version of the displayed queue when state
advertises `queue_mutation_version >= 1`. Without that marker the Host is older and
its parser may reject the field, so the shared UI omits it, except for the drag token
of `playlist.move`, which older Hosts also accept.

Runtime validates the version under the queue mutation lock. Cache progress and
unrelated metadata do not invalidate it. Callers without the field keep the revision
and generation checks. A stale operation returns refreshed state and is never
silently reapplied. Queued Next controls keep this version, with their playback
generation, until the Host delivers them. Top is LIFO and moves only its selected ID;
it, manual moves and Next preserve all other waiting order and never restart ordinary
rotation. The rotation cursor and the departure audit are private persistence, not
Remote state or SSE content. Byte-limited public prefixes keep the original totals and
queue versions and never change the authoritative queue.
