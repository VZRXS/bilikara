# Local videos

How the Host keeps, prepares and plays video files that are already on it. The HTTP contract of the
pages is in the [local video API](local-video-api.md), what a phone adds in
[local videos on a phone](local-video-mobile.md), the media side in the
[companion guide](../media-libav/LOCAL_VIDEO.md), and the storage format in
[schemas, upgrades and rollback](native-desktop.md#schemas-upgrades-and-rollback).

This version plays files of the Host only. Files of a Remote need `capabilities.local_video_transfers`,
which the Host does not send; their routes answer 403 `transfer_disabled`.

## Owners

| Part | Owner |
| --- | --- |
| Formats, sound conversion, cast rules, hints | `rust/src/local_video.rs`, pure policy |
| Grants, index, scan, covers, search, folder edits | `rust-runtime/src/native_host/local_video/` |
| Reading, splitting and publishing one song | `rust-runtime/src/cache_runtime/local/` |
| Snapshots and what each client may see | `rust-runtime/src/app_state/`, mainly `native_session.rs` |
| Standing aside while casting | `cast_session/worker/host_only.rs` |
| System picker | The shell of each platform, behind `static/local-video-picker.js` |
| Page | `static/local-videos.js`, `static/local-video-playback.js` |

## Grants and the picker

- The page never sends or sees a path, URI or bookmark. It asks the shell to open the system picker and
  gets a random grant for one file or folder.
- A grant lives in memory only, for five minutes, and belongs to the document that asked. Navigation or a
  new session retires it, and a late answer of the picker registers nothing.
- The Host checks read access and overlap with its own folders before it issues a grant. Only the exchange
  through `add` or `register` saves anything.
- A single file is private: it is not searchable and no LAN client can request it. It stays until the
  offer has ended and no song of the queue needs it, nor of an earlier queue that still waits for the
  question whether to continue.
- Removing a folder ends its grant. The files themselves are never touched.

## Records

`local-videos.json` beside the checkpoint holds the grants and the sharing choice of this machine, with one
immutable `local-video-index-<id>.json` per source. `local-videos.previous.json` is a second copy, and
`local-videos.before-grant.json` exists only while grants change. None of them is part of the checkpoint or
of an import from another machine.

- A damaged current table is replaced by the other copy. It never brings back a removed grant and never
  turns sharing on.
- If both tables are damaged, the Host archives them, starts with an empty library and turns sharing off. The
  folder list says so until the first folder or file is added. If archiving fails, the files stay as they
  are and local videos are off for this run. Startup, the queue and playback go on in every case.
- A temporary read error or a newer format is no damage and replaces nothing.
- Logs, diagnostics, state events and exports never
  contain the path or folder of a source.

## Scanning

- The saved index is used at once. One scan at a time then looks for changes, with low priority, and gives
  way to playback, casting and downloads. It never holds the AppState lock while it reads.
- A folder that could not be read completely never counts its songs as deleted. Each unreadable entry has its
  own state, and its neighbors go on.
- Files that still change are tried again a few times. A reader that the system does not give back is left
  behind; there are never more than two of them in one process.
- A file keeps its ID while its identity, size and modification time stay the same. A changed file is probed
  again. A change of the companion or of the rules checks every file again, after new files; until then the
  earlier result stays.
- A source on another volume with the same path is not the same source. Volume identity, folder identity and
  the known files decide, and a doubt ends in `source_changed` with the index kept. Choosing the folder again
  is the way out. Linux FAT volumes, whose file numbers change with every mount, have the extra rules in
  `desktop/unix/volume/fat.rs`. Windows gives the root directory of a FAT32 or exFAT drive the number 0. It is
  taken only for that directory; anywhere else 0 means that the filesystem numbers nothing, and the file is
  refused. `scripts/mount_fat_drives.ps1` mounts both formats for the test in CI.
- A file that is only in the cloud is never fetched by a scan, a probe or a split. Windows tells it by its
  attributes, macOS by a flag and by the policy of each reading thread (`desktop/unix/cloud.rs`), iOS by the
  provider. It is listed as `not_downloaded`.
- Titles are file names without the extension. Tags inside a file are never used as a title.

## Covers

- A JPG or PNG with the same name in the same granted folder comes first, then a frame from the middle of
  the video. A single chosen file has only the frame.
- Frame extraction pauses during song preparation, playback and casting, then resumes when the Host is idle.
- Covers are re-encoded to small JPEGs without metadata in the private `local-video-covers/` directory. An
  original picture is never served.
- `GET` and `HEAD covers/<id>` check the session, sharing and the current binding before and after reading,
  and answer `no-store`.
- Queue, current song and history name the cover in `local_video.cover`, for the Host and for registered LAN
  singers while sharing is on. The name is looked up for every snapshot and never saved, and neither a public
  room nor the audience window gets it.
- The directory can be rebuilt. The Host deletes only files that it can prove to be its own, and a copied
  data folder leaves the files of the other machine alone. If it cannot be written, songs work without
  covers.

## Who sees what

Sharing decides whether named LAN Remotes may search and request. It is on by default. It changes neither
what the Host plays nor what it casts.

| Client | Search and request | Songs in the queue | History, statistics, exports |
| --- | --- | --- | --- |
| Host | Everything, with reasons | Everything | Everything |
| LAN Remote, sharing on | Title, size, status, cover; no folder names | Title, state, controls, size | Yes |
| LAN Remote, sharing off | Nothing (403) | Title and controls | Local songs left out |
| Public room | Nothing | Title and controls | Local songs left out |

- Rust applies these rules to state reads, event streams and the snapshots inside command replies, failures
  included. Permission is checked again under the lock at every request.
- Sound tracks have numbers instead of names for everybody but the Host.
- `played_stats_revision` and `played_export_preview` let a restricted page refresh its statistics and show
  the size of an export without learning about hidden songs.
- Local songs take no part in ratings, the shared catalog, the lucky draw, account history or account sync.

## Requests

- `POST /api/playlist/add` accepts a registered file, or answers `not_found` for an unknown, removed or
  unshared one. The ordinary rules for singers, duplicates and order apply.
- The song joins the queue before its file is opened. If the file cannot be opened later, the song stays in
  its place and says why. It is never skipped and the order never changes because of it.
- Adding the first folder, or requesting the first single video, changes the storage format after a permanent
  and verified backup. Only choosing a video changes nothing. Without a verified switch nothing is added.
- `hint` says before a request that this player or receiver may not show the picture. It is computed for each
  query, never saved, and refuses nothing. The Host page reports what its browser cannot show only once a
  source was added; a native engine reports nothing.

## Preparing a song

One local worker prepares the current song, then the waiting head, then the rest of the cache window. It uses
no download slot and changes nothing about the downloads of other songs.

- It opens the original read-only, checks that it is still the registered file, and checks again before it
  publishes. Pictures are copied without re-encoding. AAC and FLAC stay, other sound becomes AAC, tracks that
  cannot be used are left out, and the remaining ones keep their original numbers.
- Only a complete and checked group of files is published, in one step. A failed refresh leaves the former
  group playable. A prepared song plays without its source.
- During playback, casting or a download the worker stops after the waiting head. It gives way while a player
  seeks, runs short of data or has not said what it does.
- Free space is checked before and while writing, for the input, converted sound and a reserve.
- Progress counts bytes of the original that were read once. It never goes back within an attempt, and
  reaches 100 only when the group is published.
- A failure has a fixed code in `local_video.detail`. `POST /api/cache/retry` prepares the song again.
  Nothing is retried by itself after a real failure.
- A cancelled reader that does not return keeps only its own temporary files. Its file is not opened a second
  time until it has returned.

## A song that this device cannot play

HEVC, AV1 and 10-bit AVC are prepared like any other song, and the engine that plays them decides. If it has
no decoder, both tracks stop, the song stays where it is, and the stage offers to prepare it again or to play
the next one. The prepared files stay, and nothing is downloaded, prepared or started by itself.

The page first asks whether the files are still there. Only a file that is there and not supported is laid to
the device; a missing one is a failed preparation, and an unclear failure says no more than that the song did
not play. A native engine gives way to the WebView for that one song.

## Casting

- Only 8-bit 4:2:0 AVC without a frame longer than four seconds is sent to a receiver. The decision is made
  when the song is prepared and kept with its files; a missing decision counts as no.
- For any other local song the output stands aside. The connection and the chosen output stay, the Host plays
  the song, and casting goes on with the next song that a receiver can take. Switching the output off
  meanwhile keeps it off.
- On a phone with a locked screen the system can suspend the App between two songs. A song that still has to
  be prepared, or the one after a song that only the Host plays, may then not start on the receiver until the
  App is open again.

## Protection of originals

Import, recovery, updates, exports and cache cleanup check their exact targets against the registered sources
before they move, replace or delete anything, and stop with `overlap` if one of them holds an original. If the
records cannot be read, an unknown video in such a place stops the operation with `possible_original`; what
cannot be checked is kept. Startup goes on and only the affected cleanup waits. The shell checks the target of
a save dialog in the same way before it writes.

Only known sources and the videos found in them can be recognized.

## Tests

`native_host::local_video`, `cache_runtime::local` and `native_host_storage::upgrade` cover grants, scans,
preparation and storage. `tests/native_host_local_video.test.mjs` runs a real Host, and
`tests/native_host_local_cache.test.mjs` the real companion and browser. The ignored companion cases need the
fixtures of `media-libav/fixture_local_video.mjs`. Volumes, pickers, network drives and receivers need real
devices.
