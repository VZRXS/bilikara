# Internet Remote v1 protocol boundary

Internet Remote is opt-in. The Host's phone access menu always offers the local entry; its Internet
entry creates a signaling room for one to twenty-four hours (twelve by default) with one shared QR
code. Every Remote scans the same code and enters the room password that the Host shows. The LAN
Remote's HTTP/SSE behavior stays available beside a public room.

## Boundary

Internet Remote messages enter a dedicated Rust decoder. They are never translated into an HTTP
method/path or forwarded to the LAN route table:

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

The routes under `/api/internet-remote/*` require Host authorization. No LAN client can use them,
and the signaling Worker never sees them. The retained Python Host has loopback-only adapters for
the same Rust decisions and owns no peer, replay, capability or AppState policy.

No change may expose the LAN server, add arbitrary URL or HTTP proxy operations, or reuse the LAN
route table as the Internet capability model.

## Envelope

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

Before dispatch the decoder checks the 16 KiB request limit, the exact top-level schema and version,
the expected lane and current epoch, a positive, JSON-safe, strictly increasing sequence, the
request ID, the closed table of kinds with exact body schemas and field limits, and the capability
profile. Epochs and the last sequence of each lane live in AppState. Opening a peer needs a new
epoch, which resets its replay window; AppState initialization and shutdown clear all peers.

## Capabilities

`viewer` may read connection health, sanitized state, statistics, shared past names, the catalog and
the Gatcha pool. `controller` may also run the bounded playlist, playback, player-setting,
session-identity, rating, cache-retry, Gatcha and KTV assistance operations enumerated in the Rust
module. The Host opens every authenticated peer as `controller`. The allowlist is explicit; a new
capability is not granted automatically. Application updates, diagnostics, downloader configuration,
arbitrary URL fetch/open and raw HTTP requests are not protocol kinds.

**Identity.** `session.set_identity` registers or claims a display name; Hosts with
`session_user_edit_version: 1` also support `session.rename` and `session.resume`. A rename uses the
same serialized Rust command as Host and LAN edits and never rewrites request or history labels. It
keeps the user ID; removal and a new registration with the same name do not reuse it. State carries
ordered `session_user_entries`, a roster version and the member's stable ID on each item. Older
Hosts may omit these fields: clients must not infer an ID from a matching name, and disable rename
instead of emulating it by registration. The fields grant no permission and do not affect queue
order.

`session.set_away` with `{"away": true}` or `false` marks the member that this peer has registered as;
it names nobody, so a peer cannot mark others. Each roster entry of a Host that takes it says `away`.
Older Hosts have neither: without that field a client shows no button and sends nothing. Older
clients ignore the field. When the last one leaves, the Host pauses first, as for a LAN Remote.

**Adding songs.** `playlist.add` refers to a canonical BVID with an optional page suffix
(`BV1ab411c7mD_p2`) or to `youtube:<video id>`, never to a URL or an unchecked request object. After
the Host-side metadata fetch the addition is rebased onto the latest playlist, and duplicate and
session checks run against that state. If parts must be chosen, the Host returns a bounded,
sanitized page list and the follow-up carries one video page and at least one audio page. A failed
fetch or binding cancels the pending reservation.

**Stale commands.** Destructive and ordering mutations carry an expected AppState revision. A stale
one consumes its sequence and returns `accepted: false` with fresh sanitized state. Playback
commands also carry the item ID and playback generation visible when the user acted; audio-variant
changes and cache retries carry the item's opaque incarnation ID. Rust compares them before any Host
effect, so a delayed command cannot hit a newer song or a re-created item with the same public ID.

**Player delivery.** LAN and Internet controls share one bounded FIFO in AppState. Generation and
item are checked again when a delayed Host effect is enqueued: a stale effect fails with
`stale_command` (409), a full queue with `player_busy` (429), and a successful reply is sent only
after that. A new playback generation clears the queue. Only the local Host can acknowledge
delivery; an ACK removes exactly the matching head. It means that the Host consumed the command, not
that a seek settled or playback succeeded.

**AV delay.** `player.av_delay_action` takes the closed action body of the LAN control and is
applied under the AppState lock, so a Remote must not calculate an absolute value from its snapshot.
`player.set_av_delay` remains for older clients. An unavailable action is not retried as an absolute
change.

## Remote state

`RemoteStateV1` is a dedicated DTO, not a serialized `AppSnapshot`. It contains display metadata,
public projections of cache, media output, room status, ratings, position and sources, capability
markers and an opaque item-incarnation token, which is not a credential and grants nothing. It has
no local paths, media URLs, cookies, diagnostics, update state, tool settings, internal task results
or local records; the login state is a boolean.

Cover URLs are normalized to HTTPS and accepted only from the Bilibili CDN (`hdslb.com`) or
`i.ytimg.com`; the Remote renders them without a referrer. Browsers do not infer the delay lock from
the effective offset; missing values count as false. Catalog queries use the shared Rust service
with its own public field projection; see [the catalog service contract](shared-catalog.md).

The initial `state.get` snapshot advertises `category_browse_tag_limit: 24`
for each of `tags` and `tag45s` in `catalog.category_browse`. On each connection
the public page uses at most 24, falling back to 10 if the field is missing or
invalid. An older Host treats larger requests as fatal protocol errors, so the
page returns a local `400 catalog_category_limit` and suggests updating the Host
or choosing another category before sending anything. Older pages ignore the new
field and already send both groups in full. Rust still validates both groups,
the 100-character and 400-byte limits per filter and the 16 KiB envelope limit.

## Transport and room security

The signaling Worker is a separate private repository. One opaque room is one Durable Object with
one Host and at most ten Remote signaling sockets. It stores only SHA-256 token hashes and its own
creation and expiry times. It never receives search, queue, playback, media or room-password data.
The client contract at `https://rtc.kevinx96.icu`:

| Step | Contract |
| --- | --- |
| Create | `POST /v1/rooms` with `host_token_hash`, `join_token_hash` and integer `lifetime_hours` (1–24; omitted by old Hosts: eight hours). Returns `room_id`, `created_at`, `expires_at`, or `room_capacity_reached`. |
| Connect | WebSocket `/v1/rooms/<room>/socket` with subprotocols `bilikara-v1` and `host.<token>.<peer>` or `remote.<token>.<peer>`. |
| Service messages | `peer.join` with `peer_id` to the Host; `host.join` and `host.leave` to Remotes; optional `ice.config` to both. They have no `from`. |
| Peer messages | `offer`, `answer`, `candidate` and `leave`, addressed with `to` and forwarded with `from`. |
| Close | Code 4003 means room expired, 4004 room missing or closed; the Remote treats 4002 as a protocol error. The Host deletes its room with `DELETE /v1/rooms/<room>` and its bearer token. |

Bearer tokens travel in the WebSocket subprotocol, not in a URL query. The Remote URL keeps room ID
and join token in the fragment, which HTTP requests do not send. The password is sent only over the
established DataChannel, never to the Worker. The Host allows five failed attempts per peer and 20
per minute across the room.

This is an online password gate, not a PAKE. A leaked QR link alone authorizes no command, but it
can consume signaling attempts; rebuilding the room invalidates it at once. There is no public room
directory, and there must be none without a PAKE or an equivalent low-entropy password protocol.

After both ordered reliable DataChannels open, the Remote leaves signaling, while the Host socket
stays connected for further Remotes and recovery. Search and state use the bulk channel, playback
controls the control channel, with independent ordered queues, so that a long browse cannot block
controls or heartbeats. The Host remembers for each Remote the state it was last sent; what one of them
received never counts as sent to another. Stage deadlines, `ice.config`, TURN and local tests are described in
[network diagnosis and TURN](internet-remote-network.md). A room does not guarantee connectivity
through every NAT or firewall.

Messages, frames, incomplete transfers, candidates and queued work are all bounded
(`internet-remote-transport.js`), and per-peer and per-room admission limits apply before any
external request (`internet-remote-host.js`). A logical message is at most 512 KiB. To fit it, the
Host may shorten the public queue/history prefixes or a known read-result page. `public_list_limits`
reports each array's `total` and `shown`; Host and LAN data, stable IDs, queue versions and visible
indices stay unchanged. Dense offset pages set `next_offset` to the first omitted row; sparse or
opaque continuations cannot be invented from row counts. An incomplete editable source or favorites
selection fails with `internet_remote_source_list_incomplete` instead of becoming a draft that could
discard hidden selections.

Mandatory playback and identity data stay complete. If a message still does not fit, the Host sends
a small `internet_remote_message_too_large` reply. An unusable state keeps the last usable snapshot
and blocks further public mutations until a usable one fits. If a mutation had already committed,
the rejection carries `completed: true`, and the Remote asks the user to check the result instead of
submitting again.

## Recovery

Each Remote document has a fresh random endpoint ID. Browser storage keeps the display name, a
room-scoped stable user ID and the room password until the room expires, so that a reload reconnects
by itself. A wrong password, room expiry, a new Host session or leaving the room deletes the saved
password.

When the connection is lost, the Remote retries for up to 15 minutes with growing delays. It creates
a new connection and epoch, authenticates again and resumes its user ID after reading the Host's
capabilities and state. This follows a renamed user and never recreates a deleted one. Callbacks of
an old connection are identity-checked and cannot close or change its replacement.

A playback command pressed while the connection is away fails at once: held until the room returned, it
would reach another song. Song requests wait for the room.

Room creation and expiry use Worker time. The Host schedules the returned lifetime as a duration and
treats close code 4003 as authoritative, so a skewed clock cannot create an expired room or extend
one. At expiry the Host closes all its public peers. If the Host's signaling socket is missing, the
Durable Object keeps the room for at most fifteen minutes.

The Worker is not part of the static or Tauri deployment, which must never overwrite it. The Host
treats `https://rtc.kevinx96.icu` as its only signaling service and as the only origin its QR
generator accepts. See [asset deployment](internet-remote-deployment.md).

## KTV assistance extension

The `ktv.*` kinds enter the same bounded typed decoder on the control lane and fail closed on
unknown fields, a wrong lane or epoch and replayed sequences. Controller capability permits
requesting assistance, not room management: Rust also enforces exact connection identity and the
Host-approved one-time grant. A viewer sees sanitized room status but is never an eligible scanner.

- The Host reserves the exact native connection at typed dispatch; a replaced peer cannot inherit a
  delayed dispatch. Private `type: "ktv"` messages use that peer's authenticated control channel,
  apart from shared state, bulk broadcasts and signaling, and carry a monotonic native revision and
  Host epoch, so that a delayed reply cannot overwrite a newer consent request.
- Only a permitted submit or an explicit link reply to the candidate owner returns the official URL.
  QR text never enters retry keys or persistent storage. The Host-only `authorization_link` command
  returns the current approved candidate's URL on an explicit local request; it never enters
  broadcasts, SSE or persisted state.
- A candidate is bound to its request, exact connection, Host epoch, stable user and session
  generation, room generation and original deadline. A scan grant without its own candidate cannot
  check a room. Cancel, expiry or replacement drops the staged candidate without releasing an
  in-flight rollback lease. No candidate survives a Host restart.
- When a disconnected grant ends, a safely staged candidate can remain in a bounded Host-owned
  recovery record. Resuming needs the separate Host approval and binds a fresh connection and
  request without extending the deadline. Matching user names never authorize recovery.
- Abort, timeout, channel reset, expiry and document retirement remove pending requests and
  listeners; a receiver rollback keeps its native I/O lease until done.

Hosts advertising `capabilities.ktv_page_presence` accept `ktv.presence` from registered
controllers. The body carries a document-local random `page_key` and a sequence that increases
across channel epochs, odd in the foreground and even in the background; stale reports cannot change
the current visibility. The key travels only to the Host on the authenticated control channel and
stays out of signaling, return frames and browser storage.

A hidden report or channel loss starts a 180-second grace for an active grant; the first deadline
stands through further background reports and reconnects. On a new authenticated epoch the same
peer, document key, stable user and session generation can rebind the original connection and
request; grant and candidate keep their deadlines. A delivered unload report followed by channel
closure ends the grant at once, a lost one leaves it reserved until the grace or the original
deadline ends. After that only the Host-approved recovery remains, also for a new document and for
peers without the capability. Returning to the page never starts receiver I/O. See [Pure K
assistance](cast-media-output.md) for the LAN transport and hardware checks.

## Queue mutation concurrency

`playlist.remove`, `playlist.move`, `playlist.move_next`, `playlist.play_now`, `playlist.resort` and
`playback.next` accept an optional `expected_queue_version`. Clients send the version of the
displayed queue when state advertises `queue_mutation_version >= 1`. Without that marker the Host is
older and its parser may reject the field, so the shared UI omits it, except for the drag token of
`playlist.move`, which older Hosts also accept.

Runtime validates the version under the queue mutation lock; cache progress and unrelated metadata
do not invalidate it. A stale operation returns refreshed state and is never silently reapplied. The
[queue rules](native-desktop.md#queue-ordering-rules) are those of the Host. The rotation cursor and
the departure audit are private persistence, not Remote state or SSE content.
