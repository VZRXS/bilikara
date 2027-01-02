# Local video companion

The Host may supply one authorized, read-only, stable, seekable regular file
and a byte window. The worker API lives in
`rust-runtime/src/experimental_libav/local_video.rs`. Use the same trusted
`LibavMetadataProbe` as the other companion operations. Keep the descriptor
and the platform permission alive until the synchronous call returns. Run
outside the AppState lock. No product process invokes media CLI tools.

## Contract

* `bm_video_info_v1` negotiates local video schema 2 and all structure sizes
  independently of the earlier ABI. Missing symbols or different sizes
  disable only local video.
* `bm_video_probe_v1` reports container and stream facts from custom AVIO.
  The input has no filename. Nested opens are denied. Rust constrains every
  read to the authorized offset and length. The 32-stream limit includes
  subtitles, artwork and attachments. For a split, a bit mask requests the
  first packet of each selected stream to measure preroll and the original
  start. This preflight retains no packet backlog. If an AVC stream has
  no pixel format within the bounded analysis window, read through its first
  access unit to obtain the actual depth and reorder delay, even with a long
  audio introduction. Treat bounded audio tags as untrusted
  display text. The policy in `rust/src/local_video.rs` selects a picture,
  reports local/cast eligibility and assigns one action per original audio
  index. Actual playback still depends on the endpoint decoder.
* `bm_video_split_v1` takes selected stream indices and expected codec names.
  It dispatches packets in one pass to separate ordinary leading-moov MP4
  files. The writable callbacks address only newly created files. Each muxer
  may read back only its own file to relocate moov and check configuration.
  A write cursor can seek beyond the current length to shift a tiny mdat.
  The host checks the shared quota at seek and write and explicitly fills
  any gap with zeroes. A seek alone never extends a readable window.
  Rust checks the aggregate extent, output layout, AAC configuration, single
  stream, codec, start, duration and a clean independent packet scan including
  packet count and payload bytes.
  For HEVC, complete VPS, SPS and PPS arrays select `hvc1`, including in
  Matroska without a sample entry tag. Nonempty configurations with
  incomplete sets select `hev1`. Accept any input array order by comparing
  hvcC arrays by NAL type when reopening the output. Reject repeated types,
  arrays with no entries and trailing bytes. The muxer may reorder arrays
  and normalize completeness bits. The header, other flags, NAL counts,
  order within each array, lengths and bytes must match.
  A 23-byte hvcC with **zero arrays** is a separate case. Require an
  `hev1` sample entry and VPS, SPS and PPS before the first random-access
  slice in the first key packet. Accept a single VPS and SPS and one
  definition per PPS id (0–63). Deduplicate byte-identical copies.
  Conflicting definitions or later changes fail as unsupported layouts.
  Parse the complete sets with the HEVC decoder, move them into a complete
  `hvc1` configuration and remove only matching parameter sets from the
  samples, including later repeats. Missing sets or any sample without
  a slice payload are invalid media. Reopen and check the exact
  synthesized configuration and sample entry. This is the only exception
  to byte-for-byte video packet copying. Every slice, SEI and other NAL
  retains its length field, bytes and sample association.
* `bm_video_frame_v1` returns RGB24 for the decoded picture covering the
  midpoint of the selected presentation interval. When the video duration
  is unknown, traverse just the packet timeline before seeking. Ignore
  longer audio tails and attachments.
  The host creates a new JPEG with a 320-pixel maximum edge and 24 KiB limit.
  Missing decoder, unsupported pixels or no reliable frame yield `Ok(None)`.
  Limit the decoder to 300 video packets and 300 frames after seeking.
  Only when that limit prevents reaching the midpoint, return an already
  decoded preceding key picture with its own PTS and end time. Save its
  small RGB image in the caller's buffer. Keep the cancellation deadline
  and allocation limits even for this fallback. The mobile ceiling is 4096×2160
  in either orientation and 256 MiB estimated frame storage. Desktop uses
  8192×4320 and 512 MiB. Check the aligned plane sizes against the active
  reference count at allocation, with four extra frames for decoder work
  and the retained picture. These estimates exclude unrelated allocations.
  Cover limits do not apply to playback or splitting.
  I/O failure and cancellation remain errors.

A caller owns the private absolute staging parent. Use `SplitRequest::new`
with one picture and/or one or more distinct audio indices. A new child
directory contains `video-p1.mp4` and `audio-pN.m4a`, where N is the one-based
position among **all** original audio streams. Unselected and unavailable
streams leave gaps. The guard returned by `split_local_video` owns the group.
Its `files()` contains only verified tracks. `rejected_audio()` reports
the original stream index, ordinal and reason for each discarded request,
in request order. Use `split_local_video_detailed` to retain these details
on failure too. Check both the native return value and each start/output
status. An audio codec, layout or media failure only rejects that track.
If a failure emerges during muxing or verification, discard the entire
attempt, recompute the origin and re-stage the remaining selection. Each
retry removes a failed track or switches a copied AAC track to conversion
once. Invalid requests, picture or demux failures,
I/O, cancellation and exhausted quotas fail the group. If audio was
requested, at least one track must survive.
Keep it through the cache owner's generation check and whole-group move.
Staging checks file identities without following replacement symlinks. On
Unix the guard pins inodes with read-only descriptors. Windows checks volume,
file index and creation time, closing children before a directory rename.
Dropping the guard on success, error or cancellation removes only the
originally created files left under their original names and an empty child
directory. No cache publication, persistent record or recovery is performed
here. Use a separate `LocalProgress` for each call. Its counters include
re-reads and rewrites. The independent cache scan uses its own descriptor.

## Time and formats

Request all tracks of a program together. Rust takes the earliest selected
`source_start_us` as the origin, excluding declared decoder preroll. Offsets
of at most 10 ms collapse to zero. Each output has `start_us == 0`, including
after the existing cache reader reopens it. Do not add a playback offset.
Reject an audio prefix over 600 seconds or timing outside the MP4 sample
table range. A required picture over that limit fails the combination.
Unselected and rejected streams never affect the final origin.

Store the selected picture's `StagedTrack.cast_eligible` and
`cast_block_reason.map(CastBlockReason::code)` with its codec and bit depth
in the cache group. `first_frame_duration_us` includes the initial hold.
`max_frame_duration_us` covers every sample at the MP4 output timescale.
If any sample exceeds 4,000,000 µs, keep the local result and report
`frame_too_long`. Exactly four seconds passes this check. Other reasons
are `video_codec` (HEVC or AV1), `video_bit_depth` (non-8-bit AVC) and
`video_chroma` (unconfirmed or non-4:2:0 AVC). The admitted pixel formats
are yuv420p and yuvj420p. Audio tracks carry true and no reason. The picture
determines this gate, and the existing receiver and cast checks still apply.
The Host applies it before sending a local song to the compositor. Desktop
composition can decode HEVC from network caches, including DownKyi output.
The software compositor still requires decoded 8-bit 4:2:0 pictures. Mobile
composition requires AVC. The mobile library has an HEVC decoder for local
media only, so the compositor checks the codec explicitly.
Direct forwarding requires AVC on all platforms.

* Preserve the compressed picture data as described above. For a late
  picture start the first frame at
  zero and extend its display. Shift the remaining PTS and DTS together,
  preserving decode order, composition offsets and variable frame spacing.
  Use signed composition offsets, including with B-pictures.
* AAC and FLAC with one or two channels default to copy. More than two
  channels on **any supported codec**, including AAC and FLAC, always use
  the stereo conversion below. DTS and TrueHD remain unavailable.
  Decode copied audio in the same pass to catch payload errors, including
  FLAC frame CRC failures, even when the demuxer reports no corruption.
  Discard validation PCM and write the original compressed packets for
  intact copies.
  `LocalTrack.stream.channel_count` describes the source and
  `StagedTrack.channel_count` the verified output (None for video).
* An isolated AAC-LC decoder error can stop playback or composited casting.
  The copy reports `BM_VIDEO_RETRY_AAC` (12) in that track's summary.
  Rust discards the staged attempt and requests action 3 for that stream.
  Conversion replaces only the missing input samples with silence before
  resampling. Require a known 1024-sample LC configuration, at least two
  decoded blocks after priming and one second of good samples between
  losses. Charge each loss, even a short final block, as 1024 samples.
  Allow at most 1% of the actual decoded timeline including replacements.
  A single loss requires at least 102,400 audible input samples (about
  2.13 s at 48 kHz or 2.32 s at 44.1 kHz). Keep the exact partial tail
  length. Apply this policy to packet errors from the open AAC decoder,
  including internal parse errors from a partially or fully erased packet.
  Even a decoder reporting unsupported data on every packet rejects only
  that track as invalid media. Keep the original
  numbering and bytes of unaffected copy tracks.
  Never conceal container corruption, changed configuration, ambiguous
  timing, I/O failures, allocation failures or cancellation.
  FLAC still rejects damaged frames.
  Its variable block lengths and CRC failures can leave the missing duration
  uncertain, especially at the end of a track.
* For delayed mono/stereo AAC-LC, generate a silent access unit with the
  original rate, channel layout and 1024-sample block size. Prepend whole
  blocks when the spread of timing errors across the selected group is at
  most 11 ms, leaving 1 ms for source precision. Include any collapsed
  starts in this comparison. Keep the largest number of compatible copies
  independent of selection order.
  With no prefix, keep every original packet and trim any declared priming
  with the media edit. A declared one-block decoder delay (Matroska
  CodecDelay) is compatible with a prefix. If the source needs both a
  prefix and a sample trim beyond declared decoder delay, a
  single leading edit would trim silence and expose discarded samples.
  Apply the source trim on decode and use the sample-accurate conversion
  below for just that track. This is also what a clip needs that was cut
  without encoding: up to 30 seconds lie between its key picture and the cut.
  The pictures before the cut stay, and their sound is silent. Other incompatible AAC needing padding also
  uses this conversion.
* Copy mono/stereo FLAC into a dfLa sample entry unless the consumer requires
  AAC (`flac_to_aac = true`) or the track needs silence. An ordinary FLAC stream
  starts at block/sample zero. Inserting frames would require rewriting
  protected frame numbers, checksums and the stream digest. Use AAC for that
  track only. Consumers must check the actual output codec.
* MP3, AC3, E-AC3, Opus and tracks needing conversion use independent native
  decoders, swresample and AAC-LC at 48 kHz. Mono stays mono. For surround,
  use the decoded labels, falling back to the library's default layout by
  count only when order is unspecified. Reject an unresolvable, unsupported
  or changing layout with `BM_UNSUPPORTED_LAYOUT`. For 5.1 the relative
  matrix feeds FL and FR at unity, center to both and each surround to its
  own side at 1/sqrt(2), with zero LFE. Normalize the matrix to a peak sum
  of 0.92 to leave room for AAC reconstruction. On decoder or resampler
  overshoot, scale both channels of
  the affected block together to preserve stereo balance without clipping.
  Feed the exact silent sample count to the encoder ahead of real audio.
  Preserve the encoder preroll and express its skip with a media edit.
  Count OpusHead pre-skip once, including sources where only the decoder
  sees this value and the container reports no packet skip.
  Compare the running decoded sample count
  against input timestamps with a 1 ms quantization bound.
* Matroska stores PTS in decode order. The first decode slots precede the
  first presentation by the reorder delay. Subsequent DTS follow the least
  outstanding PTS in a bounded reorder window. Do not sort or re-encode
  packets. Keep the VFR intervals after alignment. Reject missing PTS, impossible
  order, non-increasing DTS and configuration changes. MKV/FLV AAC and FLAC
  use known frame sample counts to recover missing or rounded durations.
* These are separate local operations. Ordinary single-stream, durl, packet
  scan and native FLAC normalization keep their original admission rules.

## Offline checks

Run `node media-libav/fixture_local_video.mjs <absolute-new-directory>`
with a full FFmpeg and ffprobe **8.0 or newer** supporting enhanced FLV,
x264, x265, libaom, libmp3lame and libopus. Ubuntu's 6.1 alone cannot
generate or inspect all the FLV fixtures. Set `BILIKARA_TEST_LOCAL_VIDEO` to this directory
and `BILIKARA_TEST_LIBAV_COMPANION` to the absolute freshly built library.
Use the Rust Runtime library tests filtered to `local_video::tests` with
`--ignored --nocapture --test-threads=1 --skip measure_split_and_cancel`.
Repeat with the `portable-loudness` feature for the portable decoder.
The 5.1 fixtures isolate FL, FR, FC, LFE, BL/SL and BR/SR in turn, then
drive all six nearly to full scale. Decode the resulting AAC as float to
measure channel routing, relative gain, onset and the reconstruction peak.
The development ffprobe hashes ordinary copy packets in order, skipping
only a generated silent prefix. For zero-array `hev1`, check the moved
sets, all remaining NALs, packet timing and flags independently.
Decoder tests use synthetic tones.
Generate the optional large copy benchmarks in another fresh directory
with `--bench`. Set `BILIKARA_TEST_LOCAL_BENCH` to this path and select
`measure_split_and_cancel` alone. These files are disposable synthetic data.

The existing `test:libav-prerequisites` CI gate builds the Runtime test
binary first, checks its ignored cases against
`tests/local_video_companion_tests.txt`, then checks every success and
the total including the large-file cancellation case. On Linux it uses
the distro FFmpeg (6.1 or newer) for fixture encoders and independent PCM
decoding. `scripts/ci_local_video_tools.sh` builds test-only FFmpeg 9.0.1
front ends against the prepared prefix in temporary storage. The muxer
copies packets into enhanced FLV and the matching ffprobe inspects them.
Neither tool is installed, placed in the prefix or used by the product.
