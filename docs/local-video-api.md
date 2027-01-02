# Local videos, version 1

This is the contract for the pages and the native implementation. The examples in
[`tests/fixtures/local_videos/`](../tests/fixtures/local_videos/) are the responses used by the
browser tests. Native Hosts must leave the capability absent until the corresponding operations work.

## Admission and privacy

* Files that travel have a capability of their own, `capabilities.local_video_transfers: 1`. Without it
  only the Host has videos: LAN Remotes search and request them, and show no file picker, no device of
  their own, no Manage and no folder or sharing of theirs. The Host page leaves out `accept_transfers`.
  `folders` and `settings` keep `sharing`, which then decides whether the LAN sees the list at all.
  A Host without this capability answers `share`, `resume`, `stop`, `block` and a `register` that is not
  its own `{grant}` with 403 `transfer_disabled`, sends no `local_video` events, and may leave the
  caller out of `devices`. A change of this value is a change of access for the pages.
* An accepted snapshot advertises `capabilities.local_videos: 1` (integer). Missing, boolean or
  unknown versions keep the old search and link form. Keep `state_epoch`, `state_revision`,
  `revision`, `playback_generation` and the playback program unchanged in meaning. Advance
  `local_videos.revision` when the visible devices, index or access change, including disconnects.
  Send that change in an ordered snapshot. Playback ticks do not change the library revision.
  The open Host management dialog rereads `folders` on these changes, preserving focus and
  scroll. Scan notices are spaced about five seconds apart, with a final notice on completion.
  The settings revision used by edits stays independent of scan progress.
* Admit the owned Host document and named LAN Remotes only. Use existing cookies, origin, role,
  session, registered user ID and the strong per-document `X-Bilikara-Client` (the `client_id`
  of its events connection). A name, a page ID or a file ID alone grants nothing. Recheck the
  current binding at every mutation, read, event delivery and block. A new document cannot
  inherit a private upload. A rename preserves the user ID. Retire grants on session/epoch change.
* Public rooms have no capability, routes, picker, private events, local history or request by ID.
  Project only the song title alongside the ordinary opaque queue identity, as in `public.json`
  (a snapshot excerpt). Enforce this at the Host and signaling boundary, including playlist
  commands via public transport. Never publish a source locator, file contents or credentials.
* On the LAN only the owner sees the folder leaf, duration and audio count. Other devices see
  the title, byte size, source device, opaque references and support status. A title is the
  file name without its last extension. A folder name is one component. Neither can be a path,
  URL or storage key. No original file names, paths, bookmarks, handles or file URLs in HTTP,
  SSE, exports, telemetry or logs. Count, format and failure type suffice for diagnostics.
  Playback controls retain numbered audio variants without track names on LAN and public
  views, and the current playback duration for progress and seeking. These exceptions
  do not add metadata to searches, pending items, duplicate prompts or history.
  The LAN connection may be cleartext. The sharing help says so.

## HTTP and examples

All names below are relative to `/api/local-videos/` except absolute paths. GET reads, POST
mutates. Use the usual `{ok:true,data:...}` or non-2xx `{ok:false,code,error}`. The error may
repeat the stable code. The page translates it. See `ack.json` and `refused.json`. Keep the
existing 64 KiB JSON request limit and five-second read deadline. Bound each new JSON message
below 65,536 UTF-8 bytes. Use a separate streaming handler for the binary body only.
IDs are opaque, case-sensitive ASCII letters, digits, underscore or hyphen, 1–96 characters.
Use unpredictable IDs and bind them to their owner and lifetime. Counts, offsets, sizes and
revisions are nonnegative safe integers. Times are Unix seconds and durations are seconds.

| Request | Data and rules |
| --- | --- |
| GET `devices` | `devices.json`. Include the caller even at zero, then visible online sources. `own` and `host` are independent. Kind is `computer`, `phone` or `tablet`. Only an owner can manage its device. The Remote replaces its own public count with its private count. |
| GET `search?q=…&offset=0&limit=48[&device_id=…]` | `search.json`. Use existing offset paging, exact `matched_count`, `has_more` and the next item offset or null. Serve limits 1–96, in stable order within a revision. Each result embeds its device. `supported` is null while unprobed or temporarily unreadable, true, or false with `reason:"unsupported"`. Omit unknown facts. `cover`, `song` and `artist` are optional, see below. |
| GET `folders` | `folders.json`. Host only. Return the device settings revision, total and per-folder counts, unsupported counts, last updates (null before scanning), `ready` or `unreadable` with `permission` or `unavailable`. Keep inaccessible folders for recovery. |
| POST `add`, `remove`, `update`, `settings` | Host only. All take `expected_revision` from folders. Add takes `grant`, remove takes `folder_id`, update starts a scan, settings takes exactly one boolean, `sharing` or `accept_transfers`. Return `ack.json` then reread folders. Reject a stale edit with 409 `library_changed`. Scans change the visible index revision without invalidating the settings revision. Removing a folder releases its inclusion only. |
| POST `register` | One file. Host sends `{grant}`. Web Remote sends `{file_id,title,size}` for an explicitly selected private file. Return `register.json`, echoing the web file ID and assigning the authenticated device. Registration alone adds no song and makes no file searchable. Keep a Host registration only for the original offer lifetime or while the queue references it. |
| POST `share`, `resume`, `stop`, `block` | LAN source only, described below. Success uses `ack.json`. |

Bound titles and leaf names to valid display components and validate UTF-8 byte lengths before
publication. If a page would exceed the envelope budget, return a shorter page with a forward
offset. Keep device and folder listings bounded too. The host may page these two reads with
`has_more` and `next_offset` on the same revision. Never silently truncate a listing.

No query shows devices. Selecting a device lists its songs, including unsupported ones. A query
without a device searches all accessible devices. Match all whitespace-separated terms after
NFKC and lowercase conversion, against file name and leaf folder locally and title on shared
indexes. Merge equal normalized title and size, preferring the Host then an online source.
Device-scoped views retain their own files. Keep private Remote search on that device. Merge
hits there with Host results, without sending private names or folders for matching.

The Host shares its searchable folders with named LAN Remotes by default. A Remote's
own sharing starts off. Receiving transfers starts on when supported and can be disabled by the Host
(`transfer_disabled`). Keep native folder grants and preferences beside the checkpoint, shared
by both modes of one App. A damaged preference file cannot block startup or enable sharing. If no usable registry
remains, archive the damaged generations before installing an empty library with sharing off.
The owner sees `notice:"archived"` in `folders` until the first successful folder addition or
file registration. Removing that source does not bring the notice back. Conservative checks remain active. If archiving fails or a record is unreadable,
preserve it, disable local videos for this run and return `notice:"disabled"`.
Scan at startup and on update, recursively skipping hidden/system entries and link cycles.
Index name, size and modification time first. Probe content one file at a time. Above 20,000
files reject the change with `too_many_files`. Web selections and shared indexes are memory only.

A result may carry `cover`, an opaque ID. GET `covers/<id>` answers with a JPEG, or 404 once the ID is
stale, and checks the session and the sharing like `search`. A picture beside the file with its name
comes first, then a frame from the middle of the video. A result may carry `song` and `artist`
together, only if the file name clearly reads `artist - song`. `title` stays the whole name, which
merging, matching and transfers use. A result may include a pre-request playback
`hint` of `device` (this Host), `host` (seen by a Remote) or `cast` (not castable).
Show it in the detail view without disabling the request. If consecutive pages have
different revisions, discard the old results and restart at offset zero. Without these fields the page looks as if they did not exist.

## Native boundary

The page uses only `window.BilikaraLocalVideoPicker`. Its async `pick("file"|"folder")` returns
null on cancel, or `{grant,name,size}` (no size for a folder). A grant is short-lived, scoped to
this exact document, principal and kind. Exchange it for an idempotent registration or a
folder addition. The Host holds at most 16 pending offers for five minutes. Keep up to 256
entries in total, evicting the oldest failed exchange first and refusing a new selection
if every remaining entry is still needed. A new document or
Host session retires them. Repeating a successful exchange in that window replays the original
answer even if the folder was later removed. No path arguments, raw bytes, arbitrary URLs or general filesystem methods.
Use `permission`, `unavailable`, `file_gone` or `invalid_file` for failure. Reject late replies.
Reselecting an unchanged single file keeps its file ID and active readers. Reject a conflicting
version with `invalid_file`. A recoverable queue also retains its single files until the session
decision. A backup alone never authorizes a new request.

* Desktop checks the main window and exact owned Host origin before opening the system picker.
  Bind the selected handle privately to the supervised Host.
* Android checks the admitted WebView and uses the system document/tree picker with read
  permission, persisting access only when exchanging an offer. Settle failed exchanges and release access when no source needs it. No broad storage permission.
* iOS checks the owned main Host document and JSON allowlist. Use the document picker and
  balanced security-scoped access with renewable bookmarks. Handle a delayed cloud download.
* App Remote needs a separate origin-scoped adapter on the admitted LAN document. It has no
  Host commands. Its async `library(action,payload)` returns the above **data** directly for
  `folders`, `add`, `remove`, `update`, `settings` (sharing only), `search` (own device),
  `register` (grant or own file ID) and `cancel` (transfer ID). Native code publishes the
  shared list, registers private requests, reads grants and answers blocks itself. Only
  status events reach this UI, with `sending` in place of a byte order. Never install it on a public room or untrusted navigation.
  Until that interface exists a LAN browser can select files for this page only.

## Admission, playback and history

`POST /api/playlist/add` accepts exactly one source. Dispatch the new branch **before** validating
`url`. A local request carries only the following fields.

```json
{"local_video":{"device_id":"phone","file_id":"two"},"requester_name":"Alice","position":"next","allow_repeat":false}
```

Use ordinary `tail` or `next`, requester validation, rotation, duplicate checks, cache ownership
and the complete accepted snapshot response. On `duplicate_session_request` return the existing
duplicate fields. Only explicit confirmation repeats the same request with `allow_repeat:true`.
Never accept a title, size, URL, quality, part selection or path as authority. Resolve from a
current share, private registration or authorized native index. Reject an unauthorized or
unresolvable reference with `not_found`. Reject a known `supported:false` selection with
HTTP 422 `unsupported`, including damaged content and decoder failures. A still valid selection
with a temporary access or preparation problem enters the queue, which reports the failure
(for example `offline`, `permission_lost` or `missing_component`).
This does not authorize a new search, a history replay or access after sharing was revoked.
Before registration/add, the requester confirms a transfer strictly
larger than 1,073,741,824 bytes, including another person's share. Host files never travel.
There is no product size cap.

`snapshot.json` shows the ordinary pending queue, status and history. Keep the existing
`cache_status`, 0–100 `cache_progress`, incarnation and item IDs. Set `local_video.device_name`
and `transferring:true` only for a pending or running transfer. Clear the flag for local
preparation. For failed local files clear `cache_message` and send the allowlisted failure code
in `local_video.detail`. Pages prefer its localized message. Include `local_video.reason`
when a category below applies. In particular `damaged` and `decoder` have only a
detail so retry remains available. Keep the optional byte size on queue and history entries.
A LAN requester name cannot override the registered user ID.

| Code | Cause |
| --- | --- |
| `offline` | Source unavailable when asked |
| `interrupted` | No data for 25 seconds while awaiting bytes |
| `cancelled` | Source cancelled |
| `file_gone` | File moved, disappeared or became unreadable |
| `storage` | Insufficient writable Host space, including space for both temporary input and cache |
| `unsupported` | No playable format, no retry |

Check free space before accepting bytes. Allow for both input and output, typically twice
the input size. A space failure belongs to the admitted song. Never modify the original.
Use existing `POST /api/cache/retry` with `item_id`, `expected_item_incarnation_id` and the
existing optional `force` flag. Return the usual exact command receipt and snapshot. Retry
only on request, never on presence alone. Keep failed items in order. Replay uses ready cache.
Validate format from the bytes. Remux supported video without re-encoding and retain stream
start offsets. H.264 8-bit in MP4/MOV/FLV/MKV follows normal playback. HEVC, AV1 and 10-bit
H.264 require system playback and cannot cast. Reject other pictures. Keep AAC/FLAC, convert
MP3/AC3/E-AC3/Opus to stereo AAC, skip unusable tracks and reject zero usable tracks. Ignore
subtitle streams. Publish the usual complete cache group and bound `audio_variants` with
track titles or a localized ordinal. No supplemental tracks or quality selection.

For the current song, playlist, history and session history, snapshots may add
`local_video.cover` using the same opaque reference and visibility as search. Only the
Host and registered LAN singers with sharing enabled can receive it. Omit it for guests,
public clients and duplicate prompts. Resolve it on each snapshot so a later scan can
supply or withdraw the image without changing playback generation. Never store the
reference in the queue checkpoint or history.

History carries `key`, `display_title`, ordinary request facts and `local_video` with device,
file ID and size. Reauthorize on re-add against the Host file or a current online share.
History and exports label the source Local videos. No BV ID, rating, automatic score, catalog,
lucky draw, favorites, account history or sync. Device statistics count performances and group
local titles separately, excluding them from tag ratios. Migrate the checkpoint with a backup
before storing the new source type. Never put native grants or shared indexes in it.

## Web sender

The browser keeps selected Files only in memory. Share publishes a complete replacement as
ordered `{catalog_id,sharing,offset,items,final}` batches of at most 60,000 UTF-8 bytes of
entries. Each entry is exactly `{file_id,title,size}`. Offset counts entries from zero.
Stage by bound page and catalog ID, validate continuity and uniqueness, then swap at final.
Discard incomplete stages. Turning sharing off sends an empty final replacement with
`sharing:false`. Retire offline shares. Keep an already requested file only while needed.

Use private `local_video` events on the existing `/api/events?client_id=…` connection.
[`events.json`](../tests/fixtures/local_videos/events.json) gives individual event bodies in
order. `seq` increases for this page across reconnects. Use a fresh transfer ID per attempt.
`waiting`, `slowed` and `block` carry the title, requester, progress and file and transfer
IDs. The Host schedules a single transfer in playback order, starting immediately and
independently of downloads. Probe the header and any MP4 index first. Ask for one range at
a time. Share the cast pacing budget with downloads, initially at half the download rate.
Host pacing pauses the idle deadline and requires no response.

* A block adds `block_id`, `offset` and `length` (1–1,048,576 bytes, within the registered size).
  POST exactly `File.slice(offset, offset + length)` as `application/octet-stream` to
  `block?transfer_id=…&block_id=…&offset=…`. Require matching session, device, document,
  attempt, outstanding range and exact byte count even on streamed input. Refuse stale,
  repeated or unsolicited writes with `invalid_block`. No redirects, filenames or multipart.
* A lost receipt waits for a new order. Rebind only the same live page during the 25-second
  grace. Ask for the first missing range with a new sequence. A refused block terminates the
  attempt. `stop` takes `{transfer_id,reason}` with `cancelled`, `file_gone` or `invalid_block`.
  `end` retires the attempt and can carry `reason:"unsupported"` to dim a browser entry. `release` retires the file registration after its last use.
* A refresh loses the files. After explicit retry only, ask the authenticated source to
  `reselect` with title and size. The page checks the stem and byte length. To check the
  full name after reload, the tab keeps only the suffixes of up to 64 pending files by
  opaque ID in session storage when available. Release and session changes clear them.
  The page posts `resume` with `{transfer_id,file_id,title,size}`. These facts alone cannot prove
  unchanged content. Reprobe and restart from zero unless the original identity is verified.
  Only verified unchanged input may reuse retained partial bytes. Use Host-generated temporary
  names. Delete completed input immediately after splitting and expire abandoned partials.
