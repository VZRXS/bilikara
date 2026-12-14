# Internet Remote v1 protocol boundary

> Shared catalog: the verified public `gid=0` source is now implemented as
> a shared Rust, read-only GViz CSV search fallback. Snapshot expiry and local
> removal exclusions are enforced; external deletion/blacklist synchronization
> remains unverified. See [the catalog service contract](shared-catalog.md).

Status: implemented as an opt-in preview. The Host toolbar keeps Local Remote
as the default and exposes a separate Local / Internet switch. Internet mode
creates a signaling room lasting one to twenty-four hours (twelve hours by
default) and a shared QR code; every Remote scans the same QR code and enters
the Host-displayed room password. The existing Local Remote HTTP/SSE behavior
is unchanged and remains available.

## Boundary

Internet Remote messages must enter a dedicated Rust decoder. They must never
be translated into an HTTP method/path or forwarded to the Python route table.
After transport authentication, the intended path is:

```text
WebRTC DataChannel bytes
  -> Host browser transport (password gate, rate limits, bounded queue)
  -> bounded frame assembly
  -> decode_remote_request_v1
  -> per-device capability check
  -> typed Rust dispatcher
  -> authoritative rust-runtime AppState
```

The initial decoder lives in `rust/src/internet_remote_protocol.rs`. It is pure
and deterministic: callers supply the expected lane, current connection epoch,
last accepted sequence, and approved profile.

The only Python entrypoints are loopback-only adapters under
`/api/internet-remote/*`. They cannot be reached by another LAN client and are
never exposed through the signaling Worker. Python performs the retained Host
I/O after Rust admits a typed request; it does not own peer, replay, capability,
or AppState policy.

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

1. 16 KiB control-message limit.
2. Exact top-level schema and protocol version.
3. Expected lane and current connection epoch.
4. Positive, JSON-safe, strictly increasing sequence.
5. UUIDv4 request ID.
6. Closed request-kind table and exact body schema.
7. Field-specific size/range limits.
8. Capability profile.

Epoch ownership and lane-specific last-sequence mutation live in the
process-wide Rust AppState. Opening a new epoch resets that peer's replay
window, and AppState initialization/shutdown clears all transient Internet
Remote peers. The decoder remains pure and does not create a second mutable
authority.

## Capabilities

`viewer` allows only connection health, sanitized state reads, catalog search
and browse, local Gatcha browse, pool-config reads, random candidates, and song
detail. `controller` additionally allows the bounded playlist, playback,
player-setting, session-identity, rating, referenced-item cache, and Gatcha
management operations explicitly enumerated in the Rust module.

The controller allowlist is intentionally explicit. Adding a new capability
does not grant it automatically. Gatcha management uses dedicated typed
messages and retained Host I/O; it is not access to the Python route table.
`session.set_identity` registers or claims a display name. Hosts advertising
`session_user_edit_version: 1` also support `session.rename` with `name`,
`user_id` and `expected_name`, and `session.resume` with `user_id`. Renaming
uses the same serialized Rust command as Host/local Remote edits and updates
all connected bindings, without rewriting existing request/history labels.
The sanitized state carries ordered `session_user_entries` and a roster
version. Renames preserve the user ID; removal and same-name registration do
not reuse it. Metadata fetches retain the admitted ID/name/session generation.
Each entry carries a zero-based integer `join_order`. Reordering or renaming
members preserves it. Leaving and rejoining allocates a fresh number. Old
checkpoints acquire numbers once in their saved roster order. Both the current
item and waiting items expose `requester_user_id` as the stable ID while that
member is present, otherwise JSON null. The request-time `requester_name`
remains unchanged. These V1 response fields are additive. Older Hosts can omit
them, and clients must not infer an ID from a matching name. They grant no
permission and do not affect queue order or request validation.
An older Host remains usable for registration, but the new Remote disables
rename rather than emulating it with registration.
Maintenance operations such as application updates, diagnostics, downloader
configuration, arbitrary URL fetch/open, and raw HTTP requests are not
protocol kinds.

Playlist additions refer to a canonical BVID with an optional positive page
suffix such as `BV1ab411c7mD_p2`, not a URL or an unchecked Bilibili request
object. An addition is safely rebased onto the latest authoritative playlist
after its Host-side metadata fetch; duplicate and session checks run against
that latest state. Destructive and ordering mutations carry an expected
AppState revision. The runtime consumes their sequence but returns
`accepted: false` plus a fresh sanitized state when the revision is stale.
Playback commands additionally carry the item ID and playback generation that
were visible when the user acted. Audio-variant changes and cache retries carry
the item's opaque incarnation ID. Rust compares those click-time identities to
the same authoritative snapshot used for dispatch and rejects a mismatch before
emitting any Host effect, so an ordered but delayed command cannot be rebound to
a newer song or to a re-created item that happens to reuse the same public ID.
Relative seeks carry a bounded non-zero delta. Absolute seeks carry a bounded
non-negative integral target in seconds and share the same click-time playback
target checks; the Host remains responsible for clamping that target to the
active media duration.

Player delivery uses the shared Rust AppState FIFO extracted from PR109's
native session, with its existing capacity of 16. Desktop HTTP/Runtime FFI and
native Host use the same queue implementation. Generation and item are checked
again when a delayed Host effect is enqueued; a stale effect fails explicitly
with `stale_command` (409), and a full queue returns `player_busy` (429).
A successful dispatch reply is sent only after that Host effect succeeds.
Playback-generation changes clear the old queue. Initialization clears pending
commands but preserves the process-lifetime sequence, preventing late ACKs from
naming replacement commands. Internet room teardown leaves LAN delivery usable.

Only the local Host can acknowledge player delivery (native Host retains its
Host-token check). ACK removes exactly the matching head, never a future
high-water mark. Repeated state snapshots retry a failed ACK without replaying
the playback action, with one ACK request per sequence in flight. Delivery ACK
means the Host consumed the command; it is not a seek-settled or playback-success
receipt. Media/session ownership and generation checks still govern application.

AV-delay actions use `player.av_delay_action` with the same closed action body
as the LAN control: `adjust` with an integer `delta_ms`, `set_effective` with
`effective_delay_ms`, `reset_local`, or `toggle_lock`. The dispatcher applies the
action under the AppState lock using the existing AV-delay policy. A Remote
must not calculate an absolute setting from its potentially stale snapshot.
The existing `player.set_av_delay` request remains an absolute setting for older
clients; its last-writer behavior differs from additive adjustments. Both
operations require the existing player-settings capability. Unknown actions or
extra fields are rejected, and an unavailable action is not retried as an
absolute mutation.

An initial `playlist.add` leaves `selected_video_page` absent and
`selected_audio_pages` empty so the Host can apply the normal automatic binding
policy. If manual binding is required, the Host returns a bounded, sanitized
page list; the follow-up request must carry one positive video page and at least
one unique positive audio page. Rust retains and validates that selection across
the Host I/O completion boundary. A failed fetch or binding attempt explicitly
cancels its pending Rust reservation, so repeated application errors cannot
exhaust the per-peer pending-request capacity.

## Remote state

`RemoteStateV1` is a dedicated DTO rather than a serialized `AppSnapshot`. Its
item shape contains display metadata, public cache projection, audio-variant
labels, Bilibili cover URL, and an opaque item-incarnation token used only for
optimistic concurrency. The token is not a credential and grants no capability.
The optional `cache.retry.audio_page` positive page number requests an audio
supplement rather than a full retry, under the existing CacheRetry controller
permission and exact item-incarnation/revision checks. Ordinary retry requests
retain their existing meaning. `audio_supplements` projects per-item incarnation,
page, status, optional progress and candidate audio labels/IDs/pages. Candidate
file paths, media URLs and publication internals are excluded from this DTO.
The DTO has no local paths, resolved media URLs, cookies, diagnostics, update
state, or tool settings. Display titles reuse the Rust title-cleanup service.
Player settings include the authoritative `av_delay_lock_button_enabled` and
`av_delay_has_local_adjustment` flags; the browser does not infer them from the
effective offset. Older snapshots default these additional flags to false.
The Host adapter adds the bounded public projection of the existing Rust Gatcha
task status and pool configuration, plus `bilibili_logged_in` as a boolean for
the shared Remote UI. Credentials, task results and local records are not forwarded.

`rust-runtime/src/internet_remote.rs` constructs this DTO directly from one
authoritative `AppSnapshot`. Bilibili CDN covers in `http://` or protocol-relative
form are normalized to HTTPS, while credentials, nonstandard ports, fragments,
and non-Bilibili hosts are rejected. Python applies the same rule to retained
catalog/Gatcha I/O results and does not independently recompute AppState.

## Transport and room security

`internet-remote-worker/` is a standalone signaling Worker. One opaque room is
one SQLite-backed Durable Object with one Host and at most ten Remote signaling
sockets. It stores only SHA-256 token hashes plus Worker-generated creation and
expiry times. It has no bilikara D1 binding and never receives search, queue,
playback, media, or room-password data. WebSockets use the Hibernation API, and
Worker Rate Limit bindings cover room creation and per-room socket admission.
Current Hosts request an integer lifetime from one through twenty-four hours;
omitting the field preserves the legacy eight-hour lifetime for already-released
Hosts.

The Host and shared join bearer tokens are carried in the WebSocket subprotocol,
not in a URL query. The Remote URL keeps its room ID and join token in the URL
fragment, which is not sent as part of HTTP requests. The human password is sent
only after WebRTC DTLS is established. It is neither uploaded to the Worker nor
stored by the Remote page. The Host allows five failed attempts per peer and 20
per minute across the room. Initial SDP gathering retains its eight-second
bound. After sending the offer, the Host gives transport establishment its own
20-second deadline; once both channels open, authentication and Runtime
admission have a separate ten-second deadline. The Remote also bounds signaling,
waiting for an offer and initial state/identity synchronization independently.
Gathering and transport waits no longer consume the password/admission budget.

This is an online password gate, not a PAKE. A leaked QR link alone does not
authorize bilikara commands, but it can consume signaling attempts; the Host can
invalidate it immediately by rebuilding the room. A public room directory is
intentionally excluded until a PAKE or equivalent low-entropy password protocol
is available.

After both ordered reliable DataChannels open, signaling detaches on the Remote
while the Host signaling socket stays hibernatable so additional Remotes and
network recovery can join. Control and bulk traffic use separate channels.
Initial offer/answer SDP includes the candidates gathered within the existing
eight-second bound, preserving released-client negotiation. Later candidates
use the Worker's existing `candidate` signal; receivers queue them until the
remote description is applied and discard retired-peer callbacks. Each peer
accepts at most 128 such candidates, with a 4 KiB candidate-string bound.
The default ICE configuration retains Cloudflare STUN and direct candidates.
An optional trusted signaling-service `ice.config` message provisions bounded,
short-lived ICE servers before peer negotiation; it does not change the ordered
DataChannel protocol or expose application commands to the Worker. Released
Workers may omit this additive message and direct negotiation remains available.
Room creation and successful signaling do not guarantee connectivity through
every NAT or UDP-blocking firewall; same-machine success and local browser tests
do not qualify those networks. See [network diagnosis, TURN deployment and the
zero-production-traffic test model](internet-remote-network.md).
Search and state payloads use bulk; playback controls use control. Logical
messages are capped at 512 KiB (UTF-8 serialized envelope included) and split
into 12 KiB frames. Chunk sizing accounts for JSON-escaped quotes/backslashes;
the bounded chunk count covers that worst case without raising the logical
message limit. Incomplete transfers share a 4 MiB budget and an
eight-transfer limit. Requests retain the existing 16 KiB envelope limit and
are checked on the Remote before sending. Before queueing frames, the Host may
shorten the public queue/history prefixes or a known read-result page to fit.
`public_list_limits` reports each limited array's original `total` and `shown`
count; the Remote displays a localized notice without repeating it on progress
updates. Host/LAN data, stable IDs, queue versions and visible queue indices stay
unchanged. Dense offset pages set `next_offset` to the first omitted row and
keep `has_more` true, preserving `matched_count`; `paged: true` distinguishes
these recoverable pages from partial directories. Sparse/opaque continuations
cannot be invented from row counts and remain subject to refusal. Existing
public directory count limits also report their totals. Incomplete editable
source/favorites selections fail with `internet_remote_source_list_incomplete`
instead of becoming a draft that could discard hidden selections.

Mandatory playback/identity data remains complete. If the resulting message
still cannot fit, the Host sends a small, recoverable
`internet_remote_message_too_large` reply without sending any payload frames.
An unusable state keeps the last usable snapshot and blocks subsequent public
mutations until a usable state fits; it does not close the connection.
If a mutation already committed before its
reply size was known, the rejection carries `completed: true`: the toast says
to confirm the result on Host/LAN Remote rather than submit again. The Host serializes
outbound frames per lane, coalesces superseded state updates, and waits for the
DataChannel buffer to drain. Each peer also has bounded pending work and
per-minute message/request/search/add admission limits before an external Host
request can occur. Bilibili-backed Gatcha operations have a separate room-wide
ten-minute budget, while control and bulk messages retain independent ordered
queues so a long browse operation cannot block playback heartbeats.

The DataChannel transfer limit is separate from the signaling Worker's 32 KiB
signal limit. Queue, search and playback messages travel directly between Host
and Remote; they are not relayed through that Worker. Chunking bounds individual
frames and buffering, but does not reduce the total transferred bytes. Worker
resource controls belong at room creation, connection and signaling admission;
reducing the peer transfer limit is not a Worker traffic budget.

Cover images are restricted to HTTPS Bilibili CDN URLs and rendered with
`referrerpolicy="no-referrer"`. Authentication relies on WebRTC's encrypted
channel and does not parse browser-specific certificate fingerprints, avoiding
Safari-specific SDP fingerprint extraction.

## Recovery

The Remote keeps a random endpoint ID, its non-secret display name and a
room-scoped stable user ID in browser storage. Passwords are never persisted. On a connectivity transition it opens
a new signaling socket,
replaces the previous peer connection, creates a new epoch, authenticates again,
and resumes its user ID after reading the Host's capability/state. This follows
a renamed user and never recreates a deleted user; legacy Hosts retain their
name-based registration path. Rust resets that peer's replay window when the
new epoch opens. Old connection callbacks are identity-checked so they cannot
close or mutate the replacement peer.

Room creation and expiry come from Worker time. The Host schedules the returned
TTL as a duration and treats the Durable Object's expiry close code as
authoritative, so a badly skewed Host wall clock cannot create an already-expired
room or extend its lifetime. If the Host has not connected yet or its signaling
socket disappears, the Durable Object preserves the room for at most fifteen
minutes for reconnection. One alarm tracks the earlier of that reconnect
deadline and the selected room expiry; reconnecting clears the grace deadline,
while reaching either deadline without a Host releases the room and its capacity
slot. A connected Host is never expired solely by a stale reconnect deadline.

## Deployment boundary

The Worker is deliberately not part of the main static/Tauri deployment. Deploy
`internet-remote-worker/` separately and attach `rtc.kevinx96.icu`; the Host
adapter treats that exact HTTPS origin as its signaling service and as the only
QR URL accepted by the loopback QR generator. Deploying the main
`bilikara-tauri` static project must never overwrite this Worker.

No later slice may expose the current LAN server, add arbitrary URL/HTTP proxy
operations, or reuse the LAN route table as the Internet capability model.

Catalog queries now use the shared Rust catalog service through Python FFI or
the native Host adapter. Both transports retain their existing public field
projection and permissions. D1 emptiness is success, service/auth failures remain
distinct, and no mutation uses a fallback. `/api/catalog/search` is the in-repo
HTTP path; `/api/lark/search` remains an alias and `table` selection is retired
with 410. Eligible search outages use the verified public Sheets snapshot;
external exclusion synchronization remains unverified. See the
[catalog service contract](shared-catalog.md).

## KTV assistance extension

`ktv.presence`, `ktv.status.get`, `ktv.scan.request`, `ktv.scan.accept`, `ktv.scan.decline`,
`ktv.scan.submit`, `ktv.authorization.check`, `ktv.authorization.link.get`,
`ktv.authorization.resume.request`, and `ktv.scan.cancel` enter the same
bounded typed decoder on the control lane. Binding operations require a 64-hex
request ID and Host epoch; submitted QR/description text is limited to 12,000
UTF-8 bytes. Unknown fields/operations, wrong lane/epoch and replayed sequences
fail closed. Controller capability permits requesting assistance, not independent
room management: Rust additionally enforces exact connection identity and the
Host-approved one-time grant. Viewer sees sanitized room status in ordinary
state but is never an eligible scanner or authorized to mutate assistance.

The trusted Host bridge reserves the exact native connection at typed dispatch,
then executes only that validated assistance request. A replaced peer cannot
inherit a delayed dispatch. Private `type: "ktv"` messages use the corresponding
peer's authenticated control DataChannel, with monotonic native revision and
Host epoch. They are separate from shared state, bulk broadcasts and signaling.
The bridge also checks the peer epoch before delivering a private event. Host
assistance HTTP/SSE projections carry the same native revision and epoch, so a
delayed device-list reply cannot overwrite a newer consent request.
Only a permitted submit or explicit candidate-owner link reply returns the
official URL over the authenticated encrypted control channel. QR text never
enters retry keys or persistent storage. A separate Host-only `authorization_link`
command can return the current approved candidate's URL on an explicit local
Host request. It requires the current request ID, Host epoch and live candidate;
it does not enter DataChannel broadcasts, SSE or persisted state. Host `check`
uses the same bound asynchronous receiver worker as the candidate owner.
Unregistered connections remain status-only; a registered LAN connection can
request explicit Host consent. Host rejects ineligible invitations and requests.

Candidates have a separate binding to request, exact connection, Host epoch,
stable user/session generation, room generation and the original deadline.
An Accepted scan grant without its own candidate cannot check a room. Cancel,
expiry or replacement drops the owned staged candidate without releasing an
in-flight rollback lease. When a disconnected grant ends, a safely staged
candidate can remain in a bounded Host-owned recovery record.
Resume requests require the distinct Host approve_resume command and bind a
fresh connection/request without extending that deadline. Matching usernames
never authorize recovery. No candidate survives Host restart.

Each Remote document has a fresh cryptographic endpoint ID. Shared identity
storage may restore the username/stable user ID, never a tab's routing identity.
Abort/timeout, channel reset, expiry and document retirement remove KTV pending
requests/listeners; receiver rollback retains its native I/O lease until done.

Hosts advertising `capabilities.ktv_page_presence` accept `ktv.presence` from
registered controllers. The body carries a document-local 256-bit random
`page_key` (43 base64url characters), an optional prior `connection_id`,
a positive JS-safe integer `seq` and optional `leaving` (true only with an even
sequence). Odd sequences mean foreground, even sequences mean background.
The sequence increases across channel epochs. Stale reports cannot change the
current visibility. The key travels only to the Host on the authenticated
control channel and stays out of signaling, return frames and browser storage.

A hidden report or channel loss starts a 180-second grace for an active grant.
The first deadline stands through further background reports and reconnects.
On a new authenticated epoch the same peer, document key, stable user and
session generation can rebind the original connection and request. The grant
and candidate keep their original deadlines. If a hidden channel stays live
and the session completes, is canceled or expires first, that channel receives
the actual terminal session state. Host-only session projections show
`remote_presence` and, on grace expiry, `end_reason: "remote_away_timeout"`.
The original peer and key can query the private reason after channel loss.
During a transport reset the Remote keeps the dialog and official URL in memory
and disables assistance actions. BFCache suspension closes the dialog and
clears the link. Returning to the page never initiates receiver I/O.

When a delivered unload report is followed by channel closure, the old grant
ends immediately. A lost unload report leaves it reserved until the grace or
the original deadline ends. After grace expiry the same Host-approved recovery
operation is available for an eligible, unexpired candidate. A new document
must obtain that approval before it can fetch the link or check the receiver.
Peers without the capability negotiation retain the earlier disconnect and
Host-approved recovery behavior. See [Pure K assistance](purek-media-output.md)
for the LAN transport and hardware checks.

### Queue mutation concurrency

Version-1 `playlist.remove`, `playlist.move`, `playlist.move_next`,
`playlist.play_now`, `playlist.resort` and `playback.next` accept the additive
optional `expected_queue_version` (64 hexadecimal characters). Updated clients
send the version of the displayed queue when state advertises
`queue_mutation_version >= 1`. An absent marker means an older Host, so the
updated shared UI omits the new fields for operations whose old parser rejects
them; the pre-existing drag token remains supported independently. Runtime validates it under the queue
mutation lock; cache progress and unrelated metadata do not invalidate it.
Legacy callers without this field retain revision/generation checks. A stale
operation returns refreshed state and never silently reapplies itself. Queued Next
controls retain this queue version through Host delivery as well as their playback
generation. Top is LIFO, moves only its selected ID and never restarts ordinary
rotation; manual moves and Next likewise preserve all remaining waiting order.
The stable rotation cursor and bounded departure audit are private persistence,
not Remote state or SSE content. Public byte-limit prefixes retain original totals
and queue versions and never mutate the authoritative queue.
