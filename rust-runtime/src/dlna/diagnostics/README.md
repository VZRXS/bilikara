# Cast session trace

`SessionTrace` collects the facts of one cast session or one compatibility test. It
does not own playback, change AppState, log its inputs or start background tasks. The
[cast session](../../../../docs/cast-media-output.md#诊断) and its self-test feed it and
join their workers before calling `finish(cancelled)`. Unknown facts are JSON `null`; a
missing measurement is never a success.

## Report

`report().json()` returns
`{ "diagnostics": { "cast": ..., "cast_self_test": ... } }`. `cast` has
`schema_version` 1 and `cast_self_test` has `schema_version` 2. `report().text()` is
the readable summary. `report().artifact(&DiagnosticRequest)` adds
`diagnostics.cast.json` and `diagnostics.cast.txt` to the diagnostic ZIP. The
attachment can only be an immutable `Report`, never JSON from a page.

## Collection

1. `SessionTrace::new(platform, target_kind, app_version, os_version)` fails when the
   system gives no entropy. A version may hold one to three numeric components and
   optionally `preview`, `alpha`, `beta` or `rc` with a number; anything else is
   dropped.
2. `begin_connection()` returns the ID of a connection attempt. Forward each
   `DiscoveryUpdate` to `discovery(id, &update)`. `StagesDropped(n)` is cumulative per
   scan. `discovery_facts` takes the scan duration and whether the target was present
   before and after authorization.
3. `discovery_target_facts` takes the target's context and only those discovered
   contexts that the caller has matched by device identity. The trace stores three
   cross-references (`target_device_key`, `matched_before_device_key`,
   `matched_after_device_key`) and never infers a match itself. An unknown match stays
   null.
4. Pure K phases arrive through `record_purek_operation` or `purek`. Parsing,
   resolution, route, description, registration, confirmation and revocation stay
   separate. Services keep their known kind and version; unknown ones get a digest. QR
   fields keep presence, length and address class only.
5. `renderer(&renderer)` stores route, address class, subnet relation and bounded
   metadata of a device.
6. `begin_output(context, config)` returns an output ID. Send control results through
   `record_operation(connection, Some(output), &op)`, the typed transport state through
   `transport`, and the GetProtocolInfo result through `capabilities`, which keeps MIME
   categories only.
7. Subscribe to the endpoint before publishing. Feed its first listener record once,
   then every event through `http_at(output, completion_offset, &event)` and broadcast
   lag through `lagged(n)`. Never replay a snapshot that already arrived through the
   subscription. Shut the endpoint down and drain the receiver before completing the
   output, so that late byte counts and disconnects are kept. Endpoint uptime is
   exported as `facts.endpoint_elapsed_ms`; it is not a request duration.
8. `first_ts_packet`, `failure`, `sample`, `environment`, `self_test_step`,
   `observations`, `receiver_end` and `complete_output` record what the media worker and
   the self-test know. Complete a test cell before starting the next: its timing is
   frozen, so a later cell cannot turn an earlier result into a timeout.

Use either the live callback or the batch adapter for an operation, never both. Control
stages have no absolute time: `record_operation` reconstructs sequential completions
from durations, while live callers may use `record_stage_at`. Events are sorted by
completion offset, then by sequence number.

## Limits and losses

| Kept | Limit |
| --- | --- |
| Events | the first 512, configurable up to 4096 |
| Devices | 128 |
| Connections | the last 6 |
| Full outputs | the current and the previous one |
| Output summaries | the last 32, each with 16 trailing polls, 32 end decisions and 16 states after EOF |
| Test cells | 6, independent of the ordinary outputs |
| Per output | 24 actions, 16 disconnects, 32 transport states, 16 controls of a composited cast |
| Previous sessions | 3, each with its last 20 stages and last two output summaries |
| Problem markers | the last 32: elapsed time, output ID and playback generation only |
| Interface kinds, test steps | 32, and one result each for S0 to S7 |

Counters saturate. Aggregates and the classification of an output go on after event
retention is full.

- `dropped_stages`: events beyond the retention limit.
- `source_dropped_stages`: stages that discovery or control left out of its return
  value. Live events may still have arrived.
- `delivery_lagged_stages`: endpoint events lost to broadcast lag.
- `dropped_device_observations` counts omitted observations and `dropped_devices` the
  distinct devices, deduplicated up to 4096 keys. Above that the exact number is unknown:
  `dropped_devices` becomes null and `dropped_devices_lower_bound` stays 4097.

## Privacy

Device keys (including URL-derived keys of devices without USN) and UDN digests are
HMAC-SHA256 values under one random 32-byte key that lives in memory for the Host
process. The first 16 bytes identify a device across traces and exports until restart.
Pure K uses the description location and the canonical UDN as input, independent of the
keys of a pairing. Unknown services and free text use a separate random key per trace.
Domains keep the namespaces apart. No key is stored or exported.

Before identification or hashing, manufacturer, model name, model description and
SERVER lose Unicode control and format characters and are cut to 256 characters, the
friendly name to 64. The texts shown in the app are not changed. Metadata fields contain
only `{digest, characters, truncated, controls_removed}`. The readable part of a device
is `identification`:

| Field | Content |
| --- | --- |
| `brands` | Names from a fixed whitelist, or `["unknown"]`. |
| `brand_matches` | `{field, rule}` pairs: which of manufacturer, model name or SERVER matched which rule, without its text. |
| `model` | A cautious ASCII projection of at most 48 characters; see below. |
| `server_products` | Known product or stack names with the main version, e.g. `{name:"Platinum",major:1}`. Linux never has a version. Unknown products are omitted. |
| `rules` | `is_purek_room`, `is_lebo_receiver`, `has_avtransport`, `has_rendering_control`, `declares_ts`, `server_stack`. |

- Only manufacturer, model name and SERVER are product evidence. The friendly name can
  hold a room, shop or user name: neither it nor the free model description influences
  brands or rules, and only their metadata digests are exported.
- Service and capability facts come from structured observations. Unknown facts stay
  null, a truncated service list proves no absence, and a failed or missing
  GetProtocolInfo query does not make `declares_ts` false.
- The whitelist is the `RULES` table in `identification.rs`. Matching ignores case and
  needs whole words for Latin spellings; Chinese spellings may adjoin Chinese text. A
  SERVER version has at most three digits directly after a known product and `/`.
- Brand rules are diagnostic evidence, not admission policy. `vendor_class` is kept
  beside them.

`model` keeps public product words, one name per brand, short uppercase product codes
with letters and digits (at most four leading letters) and `MiTV-` followed by such a
code. Every other word, including a bare number, becomes `*`; empty input is `unknown`.
Masking comes first and applies to `MiTV-` too: six digits in a row, eight hexadecimal
digits, address, UUID or MAC shapes (also with `-`, `.` or `_` and glued to a prefix),
sensitive labels and the word after them, words over 24 characters and decodable
payloads. Path, URL, e-mail, percent-encoding or key/value syntax masks the whole field.

Short codes such as `A12345` stay readable, because they are ordinary model names. The
syntax cannot tell such a code from a room or asset number with the same spelling. This
exception applies to the model name only. It is not a general sanitizer for private text.

## Classification of an output

The first matching row wins. A confirmed `receiver_end` comes before all of them
(`natural_end`, `receiver_stalled`, `receiver_lost` or `transport_stopped`).

| `stage` | When | `code` |
| --- | --- | --- |
| `skipped` | A test cell was not run | none |
| `media_preparation` | Codec, preparation or companion failure before media existed | `cast_media_unsupported_codec`, `cast_media_prepare_failed`, `cast_backend_unavailable` |
| `control` | The last applied SetAVTransportURI or Play failed | the control code |
| `media_pipeline` | The pipeline failed later | `cast_media_pipeline_failed` |
| `starting`, `before_play` | Play has not succeeded yet, or never did | none |
| `not_requested` | No request; the code appears 10 seconds after Play | `cast_not_requested` |
| `request_rejected_or_interrupted` | A request, but no media byte | `cast_request_rejected`, or `cast_no_delivery` 10 seconds after the first GET |
| `transport_stopped` | Write stall, peer close, read or write failure | `cast_interrupted` |
| `delivered_unverified` | Media was written | none |

- A failed Stop is kept with its status and Fault but never becomes a control failure.
  Ignored and retried failures do not override a later success. EOF, cancellation and
  replacement prove no receiver failure.
- An action's `result` is `ok`, `fault:<number>` or `fault:unknown`, `http:<class>xx`,
  `timeout`, `unreachable`, `cancelled` or `failed`. A SOAP Fault takes precedence over
  the HTTP status. An action without a record was not attempted.
- `last_media_time_us` is a DTS watermark, not a PTS, and may lead the presentation by
  the decode delay of B frames. It is stored unchanged with its `live_start` basis.
- Until a connection ends, `bytes_written` is a lower bound from its first write.
  `bytes_observed_ms` is the arrival of the final count, not the last socket write.
- Request observations that the caller does not supply stay null. The requested ranges,
  concurrent GETs, jumps and a 10-second byte timeline of each endpoint are in
  `session_evidence.http`, up to 512 records each.
- `session_evidence.reach` is about the bare connection before the first request:
  `outcome` (`answered`, `refused`, `silent`, `no_route` or `unknown`) and `elapsed_ms` of
  the last one, `retries` that a change of the network caused, and the `trigger` of the
  last. The stages are `reach`, or `purek_reach` with a scanned code; a refusal is
  `ignored` there, because the connection goes on.
- A sink counts as MPEG-TS for `video/mp2t`, `video/vnd.dlna.mpeg-tts`,
  `video/x-mpegts`, `video/mpeg_ts`, `video/mpegts` and `video/mpeg-ts`, in any case.
  `video/mpeg` and `video/x-mpeg` also denote program streams, so they count only with a
  `DLNA.ORG_PN` that begins `MPEG_TS_`, `AVC_TS_`, `HEVC_TS_` or `VC1_TS_`. These
  categories are hints for the reader, not playback admission.

## Result of the compatibility test

`cast_self_test.receiver` says for composited pictures, a size change, live, file and
MP4 whether the receiver plays them. Only media that arrived, or the receiver's own
refusal, counts against it; everything else stays null. The rules that turn this into
abilities are in `rust/src/cast_capability.rs`. The report itself changes no preference.

`conclusion` names the first cell that worked, with picture and sound confirmed by the
user, in the order live A, file A, MP4 A, live B, file B. A is a cached song, B the
bundled sample. Without one, `decision_row` gives the first reason that applies:

| Row | Meaning |
| --- | --- |
| 1, 2, 5 | File, live or MP4 works with the song |
| 3, 4 | File or live works only with sample B |
| 6 | Media arrived, but the picture was black or unsupported |
| 7 | The receiver never requested the media |
| 8 | Requests were rejected, got no media or were interrupted |
| 9 | Stop, SetAVTransportURI or Play returned a SOAP Fault |
| 10 | Pure K rejected the authorization |
| 11 | The device appeared only after authorization |
| 12 | No device was found |

Unanswered or uncertain questions never count as "received but not shown".

## Tests

```text
cargo test --manifest-path rust-runtime/Cargo.toml --locked --features native-host --lib dlna::diagnostics::
```

These run a loopback flow from discovery through registration, control, delivery and
revocation, and check the ZIP, schemas, privacy, limits and stage priority. They need no
companion and qualify no physical receiver.
