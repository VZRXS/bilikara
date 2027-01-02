# Local videos on a phone Host

What a phone adds to the [local videos of every Host](local-videos.md).
Records, scanning rules, requests, preparation and rights are the same code; only the way to a
file differs. This guide holds the common contract and Android's part of it; what the shell of iOS
does is in the [iOS guide](ios-host.md#local-videos-from-files).

## Who owns what

| Layer | Does | Never |
| --- | --- | --- |
| Page: `static/local-video-picker.js` | Sends the messages below, ends open questions with the page | Sees or sends a URI, bookmark, path, document ID or descriptor |
| Shell: `HostLocalVideo.kt`, `HostLocalVideoSource.kt`, `LocalVideoDocuments.kt`, `src-tauri/src/android_local_video.rs` | System picker, taking and returning grants, listing, opening read-only, foreground | Keeps a list of sources, decides what can be requested |
| Rust: `native_host/local_video/source.rs`, `shell.rs`, `desktop/document.rs` | Sources, index, versions, scanning, rights, splitting, the capability | Interprets a token |

Rust keeps pending offers in memory. Only after exchange can the underlying grant enter
the private `local-videos.json`. The shell keeps no second library.

The page waits for `capabilities.local_videos: 1`. A Remote, including the App in Remote mode,
has no Host picker or bridge. The private desktop route `/api/app/local-video` answers a phone
with 403. No transfer capability is needed to select a file on the Host.

## The page bridge

Only the owned Host document loads the [shared picker](../static/local-video-picker.js).
`BilikaraLocalVideoPicker.pick("file"|"folder")` opens one system picker. Cancel returns
`null`. A successful reply contains an opaque `grant`, a display `name` and, for a file, its
byte `size`. The page exchanges the grant using the Host's ordinary authenticated
[`register` or `add` request](local-video-api.md#native-boundary). A selection by itself
cannot change the library. Errors have a fixed `code` and carry no provider text.

On mobile the script sends `{"id":"document","op":"document"}` at load and after restoration
from the page cache. Each pick has just `op`, `id` and `kind`. The shell rejects unknown fields
and messages over 4096 UTF-16 units. Android also receives `retire` on pagehide. iOS uses
its platform retirement message. The desktop shell observes navigation on the main view.
Retirement invalidates pending offers and drops late replies. Rust also expires unused offers
after five minutes and checks the current session, document and selection kind on exchange.

The person has as long as needed to choose. After the picker returns, the shell checks the
selected document before Rust tries reading it. The Runtime retries a trial interrupted by a
departure when the Host returns. No trial publishes a partial selection.

## Reading through the platform

`LocalSource` has `root`, `children`, `stat`, `open`, `persist` and `retain`. The first four block, run on
expendable reader threads and get a cancel flag; Rust does not wait for a reader that ignores it, and
its late result is dropped.

- **Listing** is by document ID. `Ok` means the folder was listed completely. Only then does a
  missing file count as deleted. A provider that still loads or reports an error is a failed read.
- **Identity** is a hash of the platform's stable identity, the version adds size and modification
  time. Relative paths are built from display names for search and sorting and never open anything.
  Files of the same name in one folder get a directory made from their identity, whatever the order
  of the listing.
- **Opening** hands over the descriptor exactly once, with its start offset and length. Rust checks
  that it is a regular read-only file, that it can seek and that the range is inside. A pipe or a
  writable descriptor is `unseekable`; the page then asks to save the video on the device first.
  Every reader positions for itself, because the position of a descriptor is shared.
- **Offline, lost permission and missing** are three answers. The first two keep every record and
  the existing index; granting again keeps the file IDs.
- **`retain`** names all tokens in use, and the shell returns the others. It is called only after the
  records are on disk or were read successfully, never while they are damaged. The shell leaves out
  grants still being checked and calls `settle` afterwards. Rust includes each live offer in
  the tokens to keep. Expiry and retirement trigger another check even on an idle Host.

- **Covers** are made as on the desktop, from the window of the video or from the picture of the same
  name beside it, which is found and opened by its own document ID.
- **`exclude_from_backup`** gets every new private file, and the directory of the covers, while it is
  still empty. It does nothing unless a platform needs it; a refusal ends the write as
  `write_failed` and nothing is published.

## Foreground

Scanning and covers work only while the App is in front. Splitting does too, with one exception: while
the output goes to a receiver, the current song and the next one are prepared in the background, or a
cast on a locked phone would stop at the next song. This includes a song for which the output stands
aside with its connection, and the short attempts to reach a lost receiver again. While the Host waits
for a network, and once the cast is over, preparation waits as well. A song that the Host plays itself
meanwhile keeps its rights: only the next song is prepared, and it waits as on the screen while the
player runs short of data or has not said yet what it does. The window reports
`onStart` and `onStop`; a system picker above it counts as background. A scan ends at once, together
with its call into the system. The same job starts again after the return, however short the absence
was; the shell therefore reports the departure before it ends anything itself.

A split that may not read waits between two reads and keeps everything done so far, with its slot. It
gives the original back at once: the file closes, then its `lease` ends. Its next read calls `open`
again, accepts only the same file with the same size and time, and goes on at the same position. A
changed or missing original ends it as it would at the start. If a read or the new `open` fails after a
departure, the song starts over once by itself. After half an hour away the split gives up its files and
the song returns to the queue; an App that the system had stopped goes on after the return, however long
it was. Removing the song or its grant, or ending the App, ends a waiting split at once. The same
happens to a cast song when casting ends in the background: it waits from there on. The page often seeks
or fills its buffer just after the return. For ten seconds that delays a split and does not cancel it.

The shell asks `local_source::admission()` once at the start of a call and keeps the answer beside the
file. It names the purpose and whether the access may outlive a departure. Only the split of the current
song or the next one may. Every other access ends with the departure: `stands()` stays false after the
return too, whatever would be allowed by then. A grant taken back, a change of the song or its removal
ends any access.

Prepared songs are ordinary cache files and behave in the background like any other song:

- **Android** pauses its own playback and resumes it at the same position on return. A cast goes on.
- **iOS** can go on with local playback under the conditions of **Keep playing when locked**.
  From iOS 26 a cast can also go on through the system's task for it. That task may end while the
  cast waits for the next song or stands aside for one that only the Host can play. See
  [a cast in the background](ios-host.md#leaving-the-app-and-playing-while-locked).

Known limit: while a cast waits for a song that is not prepared yet, a locked phone may sleep or end
the background task, and the cast may not go on by itself. This is the same for a song that is still
being downloaded. Keep the screen on, or wait until the next song is ready before you lock the phone.

When preparation must pause in the background, the song waits for the return. The in-app Remote
on iOS keeps the Host running and suspends reading originals until the return.

On return every grant is checked again and the work goes on.

## Android

- Use `ACTION_OPEN_DOCUMENT_TREE` for a folder and `ACTION_OPEN_DOCUMENT` for one file.
  The result must contain a single content URI with persistable read permission, and its
  metadata must match the requested kind. No broad storage access is requested.
- The picker and trial use the temporary permission only. When the Host exchanges a live
  offer, `LocalSource::persist` calls `takePersistableUriPermission` before publication.
  Failure rejects the exchange. After a failed publication or retirement, `retain` releases
  any permission no longer in use. Cancellation and expiry before exchange take no slot.
- Android can drop the oldest grant above its limit (128 before API 30, then 512). The shell
  checks available room first. The same URI needs no additional slot.
- Identity is the authority and the document ID. The same video chosen through two providers is two
  songs, and with most providers a renamed one is a new song.
- After the picker the shell asks the provider what was chosen. This has twelve seconds in all,
  without the time in the background; a provider that keeps the call is left behind, and the page gets
  `unavailable`. A late answer registers nothing and does not touch the next selection.
- "Save as" for exports and diagnostics refuses a document that is a registered original.
- Exports, logs and diagnostics hold neither URIs nor names of sources.

## Tests

`tests/local_video_picker.test.mjs` covers the page bridge. `native_host::local_video::tests::documents`
runs the contract with a made-up provider, `cache_runtime::local::tests` the background rule,
`LocalVideoTest` the JVM part. `LocalVideoDocumentsTest` needs a device or emulator: offset, short
length, pipe, virtual document, cancellation, a folder of 300 entries and released descriptors.
A made-up provider shows nothing about a USB drive, a vendor's file manager or a cloud provider.
