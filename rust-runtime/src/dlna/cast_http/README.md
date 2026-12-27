# Cast HTTP transport

`CastEndpoint` is the only server a receiver reads media from. It has its own
random-port listener and a random 128-bit capability, and never uses the Host's
HTTP router or `0.0.0.0`. `bind(renderer_ipv4, device_context, server_identity)`
listens on the address that `discovery::route_source` finds for the renderer.

The [cast session](../../../../docs/cast-media-output.md) decides what is
published, in which delivery mode, and when to retry. This module does not
persist preferences, change the mode or modify AppState. Media comes from
`experimental_libav::cast_mux` ([contract](../../../../media-libav/CAST_MUX.md)).

## Publishing

| Call | Use |
| --- | --- |
| `publish_file(generation, file, ts_mime)` | A finished `CastFile` (TS or MP4). The endpoint keeps the file lease. |
| `publish_growing_file(generation, file, growth, ts_mime)` | A TS that is still being rendered behind its declared length. |
| `publish_live(generation, stream, ts_mime)` | A live TS. Live MP4 is not supported. |

Each call returns `PublishedMedia` with the capability URI, content type, mode
and, for files, the length. Generation numbers must strictly increase within an
endpoint. A new publication cancels the old readers and makes the old URI return
404. `clear_generation` removes the current resource but keeps the listener and
token. `shutdown().await` cancels and joins the listener and all connections;
dropping the endpoint starts the same cancellation without joining. HTTP readers
keep the file lease until their file handles are closed.

### Growing files

`CastSession::growing_ts` creates the file and charges its declared length
(`file.summary.bytes`, a whole number of packets) to the quota. HEAD,
Content-Length and Range use that length, so the file is otherwise served like a
finished one. A read waits at the rendered edge reported by `Growth::advance`.
`Growth::complete` follows the null-packet padding to the declared length, and
`Growth::fail` ends readers early (`producer_failed`). Fifteen seconds without
render progress end a waiting read (`write_stall`). Replacing, clearing or
shutting down the generation sets `Growth::abandoned`, which the renderer polls.

### Live producers

`LiveStream::external(options)` returns `(Arc<LiveStream>, LiveProducer)`.
Publish the stream, then move the producer to its worker thread. Use a fresh pair
for every generation; a cancelled stream cannot be reused.

- `producer.generate(probe, inputs, max_generation_bytes)` runs the copy muxer at
  full speed and paces each data event against the ring's media clock.
- Any other producer calls `producer.start(CastStart)` immediately before output,
  then forwards `(bytes, time_us, key)` to `producer.push`, and ends with
  `finish(success)`. L1 uses `push_paced`, which waits for the due time on the same
  clock.

Rules for producers:

- The media clock of an `external` stream starts with Start. The Host's paced L0/L1
  media and its composited cast use `LiveStream::playback()`: Start only publishes the
  timestamp basis, the producer prepares its normal lead (up to 5 seconds for L0, 1.9
  for L1, 2.5 composited) and then waits, and the first successful HTTP body write starts the clock. HEAD, header-only
  probes, join selection and null keepalives do not. The opening GOP therefore stays
  inside the ten-second retention window.
- Supply the actual source and timestamp basis
  in `CastStart`; never invent one from wall time.
- `push` does not block. The producer paces itself with the burst lead of
  `producer.pacing()`. A push beyond elapsed media time plus that burst fails with
  `LiveError::ProducerAhead` before anything is stored or evicted, so the
  receiver's join point never moves silently. After any push error the generation
  is over.
- A chunk is TS aligned and at most 24,064 bytes. `time_us` is a nonnegative,
  monotonic DTS watermark relative to the declared timestamp origin.
- A key chunk begins a decodable GOP with PSI and an IDR picture. Flush each
  complete muxed packet before advancing the watermark; chunks with an equal
  watermark may continue the same PES.
- A reader that disconnects does not stop production. Replacement, clear and
  shutdown set the cancellation flag, available as `stream.cancellation()` when a
  callback already borrows the producer. Never clear it.
- Dropping an unfinished producer, also while unwinding, records a producer failure
  and wakes readers. Earlier ring errors and cancellation take precedence.

The producer cannot be cloned and writes need `&mut LiveProducer`; the shared
stream has no push, finish or generate method. Compile-fail examples in `live.rs`
enforce this.

## HTTP behavior

GET and HEAD on `/cast/{32 hex token}/{generation}.ts` (or `.mp4` for a file) are
the only resource routes. Origin-form and absolute-form targets are accepted.
The raw path is compared without its query and without normalizing escapes or dot
segments. CRLF and bare LF line endings are accepted.

The complete header must arrive within 5 seconds and 8192 bytes. Until then
nothing is answered; an incomplete or oversized request is closed without a reply.
Private, shared (RFC 6598), link-local and loopback sources are accepted whatever
the renderer's description address is; a different source is recorded as
`http.peer_mismatch`. Public sources receive 403, malformed requests 400, an unknown
capability or generation 404, and other methods 405.

**Files.** One byte range is supported, including open-ended and suffix ranges,
with 206 and Content-Range. A valid range outside the file returns 416. Malformed,
reversed, unsupported or multiple ranges are ignored and get a full 200. HEAD sends
the same headers without a body. Files are not paced. `DLNA.ORG_CI` reports whether
the audio was converted.

**Live.** Every Range header is ignored: 200 without Content-Length or chunking,
with `Accept-Ranges: none` and `Connection: close`. A reader joins at the newest
keyframe at or before the media clock's playback point, or at the oldest retained
one. Before the first body write of a `playback()` stream, every reader joins at the
first retained keyframe. A new connection to the same URI does not restart the clock.
The generated head is normally five seconds ahead of that point and is never
used as the join point. The burst (five seconds by default, shared with producer
pacing) covers the backward keyframe seek; after it each reader is paced at 1x with
its own continuity counters.

A reader may fall `max_client_lag` (three seconds by default) behind playback, plus
its initial keyframe seek; this does not depend on bitrate. When it falls further
behind, or its position was evicted, it finishes the current PES unit and resumes at
a playback keyframe. A video PES of length zero ends at the next packet watermark or
at EOF, so a chunk boundary alone never triggers a jump. PCR, PTS and DTS stay
unchanged. Long GOPs are accepted within the memory limit.

After a jump the counters go on without a gap, so only the time base is discontinuous.
The first packet with a PCR gets the `discontinuity_indicator`, and an adaptation-only
packet with the same mark goes directly before it. Each other elementary stream is
marked once, where its first new PES packet starts: in that packet if its adaptation
field has flags, otherwise in an adaptation-only packet before it. PAT, PMT and SDT are
whole and unchanged, so they get no mark. Every packet with payload gets the next
number, also when it equals the one before: where the parts of two multiplexers meet,
their tables can be the same in every byte.

**Stalls and pause.** Writes wait on socket readiness on every platform. Each
successful write resets the deadline; 15 seconds without progress end the read with
`write_stall`. When the session confirms a Pause of a live stream, pure or composited,
producer deadlines, retention, reader pacing and lag checks freeze together, and Play
shifts the clock origin by the held time. Both can have happened up to two seconds ago,
because a pause at the receiver is only seen by a later question. A blocked write gets a fresh stall window after resume. For
a receiver that is known to close idle connections, one TS null packet per second is
sent between complete units while paused; it never counts as media progress.
Cancellation still wakes frozen producers and readers. File output does not freeze.

## Limits

| Limit | Value |
| --- | --- |
| Endpoints per process | 4 |
| Connection tasks per endpoint, including incomplete headers | 16 |
| Incomplete headers | 12 per endpoint, 4 per source |
| Simultaneous GETs per endpoint | 4 |
| Live ring | at least 10 seconds of whole GOPs, 64 MiB by default, at most 128 MiB |

A fifth GET cancels the oldest one and starts after that socket has closed; there is
no 409. HEAD uses no GET slot. A new connection evicts the oldest incomplete header
when necessary, but never a request whose header completed at the same moment.

The ring never waits for a reader. If the required history and the current GOP do
not fit, production fails with `LiveError::BufferLimit` instead of keeping less.
Cancellation clears buffered data even while the producer still holds the stream. A
reader pins at most one complete PES unit, so four GETs and the ring hold at most
five ring capacities. The cast session's file quota bounds disk use.

## Events and facts

`subscribe()` returns a bounded broadcast of `HttpStageResult`: device context,
generation, connection ID, endpoint uptime, status, result, written body bytes and
disconnect reason. Stages cover the listener, GET, HEAD, peer mismatch, rejection,
live jump, terminal byte count and disconnect. `http.first_byte` fires once per
generation after the first successful body write; headers and HEAD do not count. A
live GET is recorded when its join point is known, before any body byte.

Live GET and jump events carry `media_time_us` and the full `CastStart`. The source
timestamp is `timestamp_origin_us + media_time_us`; the time since presentation
start is that value minus `source_start_us` and can include the decode lead of B
frames.

`diagnostics()` returns a snapshot of the last 256 stages with `dropped_stages`,
byte, rejection and mismatch counters, and `first_get_written` and
`delivery_complete` for the current generation. A subscriber that lagged can recover
from it. For the session's decisions the endpoint also reports whether the receiver
probes the end of a file before playing (`reads_file_tail`), how it reads a live URI
(`live_consumption`), and, after `retire()`, whether a request for the withdrawn URI
still arrives within 30 seconds. No capability, URI, raw address or OS error text is
kept. Export and redaction belong to [diagnostics](../diagnostics/README.md).

## Tests

From the repository root, with the native compiler environment:

```text
cargo test --manifest-path rust-runtime/Cargo.toml --locked --features native-host --lib dlna::cast_http::
```

The loopback tests use real sockets for backpressure, stalls, ranges, header limits,
concurrent readers, joins, jumps, bounds and cancellation.

The companion tests need the schema-2 **test** companion, which has the fixture
export. Build it into a private directory with
`xtask libav-companion --prefix <native prefix> --out <owned output> --test`. On
Windows copy `avcodec-63.dll`, `avformat-63.dll`, `avutil-61.dll` and
`swresample-7.dll` from the prefix beside it: the loader does not search PATH. Set
`BILIKARA_TEST_CAST_COMPANION` to the library, then run:

```text
cargo test --manifest-path rust-runtime/Cargo.toml --locked --features native-host --lib dlna::cast_http::tests::companion:: -- --ignored --test-threads=1
```

They serve real TS, MP4 and live TS to loopback clients and check joins, clocks,
continuity and lease cleanup. They do not qualify a physical receiver or another
operating system.
