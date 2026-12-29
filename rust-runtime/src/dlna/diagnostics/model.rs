// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::privacy::AddressClass;
use serde::{Deserialize, Serialize};

macro_rules! choices {
    ($name:ident { $($v:ident),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($v),+ }
    }
}
#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct LivePauseFacts {
    // Only an active hold needs settling if its output ends before Play.
    #[serde(skip)]
    pub active_since: Option<std::time::Instant>,
    pub method: &'static str,
    pub fallback: Option<&'static str>,
    pub duration_ms: u64,
    pub resume_ms: Option<u64>,
    pub learned: crate::app_state::cast::LivePause,
}

choices!(TargetKind {
    Purek,
    Generic,
    Lebo
});
choices!(Platform {
    Windows,
    Macos,
    Linux,
    Android,
    Ios,
    Other
});
choices!(InterfaceKind {
    Ethernet,
    Wireless,
    Virtual,
    Vpn,
    Tun,
    Other
});
choices!(NetworkProfile {
    Private,
    Public,
    Domain,
    NotApplicable,
    Unavailable
});
choices!(SelfTestStage {
    S0,
    S1,
    S2,
    S3,
    S4,
    S5,
    S6,
    S7
});
choices!(StageOutcome {
    Complete,
    Failed,
    Skipped,
    Cancelled
});
// In the order of the test: this machine's own pictures, a song's stream, the
// ways out when that fails, and a neutral sample that tells song and receiver
// apart.
choices!(Cell {
    Composited,
    LiveA,
    FileA,
    FileMp4A,
    LiveB,
    FileB
});
choices!(Variant { A, B });
choices!(Mode {
    File,
    Live,
    FileMp4
});
choices!(DeliveryReason {
    Manual,
    Learned,
    AutoDefaultLive,
    AutoFallbackRejected,
    AutoFallbackNoRequest,
    AutoFallbackUnsupported,
    LiveUnavailable,
    Composited,
    SelfTest
});
choices!(VideoAnswer {
    Normal,
    Stuttering,
    Black,
    Unsupported,
    Uncertain,
    Unanswered
});
choices!(Answer {
    Yes,
    No,
    Uncertain,
    Unanswered
});
choices!(Codec {
    H264,
    Mpeg2,
    Hevc,
    Av1,
    Aac,
    Mp3,
    Flac,
    Opus,
    Other
});
choices!(Mime {
    Ts,
    Mpeg,
    Mp4,
    Audio,
    Wildcard,
    Other
});
choices!(ProtocolState {
    NotChecked,
    Reported,
    Empty,
    Unavailable
});
choices!(Transport {
    Stopped,
    Playing,
    Transitioning,
    PausedPlayback,
    NoMediaPresent,
    Unknown
});
choices!(Failure {
    UnsupportedCodec,
    PrepareFailed,
    BackendUnavailable,
    PipelineFailed,
    Interrupted
});
choices!(ReceiverEnd {
    NaturalEnd,
    Unreachable,
    Stalled,
    EarlyStop
});
choices!(SkipReason {
    NoCachedSong,
    SamplePreparationFailed,
    SampleUnavailable,
    SampleIntegrityFailed,
    SampleStorageInsufficient,
    SampleCopyFailed,
    NoReceiver,
    Cancelled,
    NotNeeded,
    PlatformUnavailable
});

#[derive(Clone, Debug, Default, Serialize)]
pub struct Environment {
    pub android_network: Option<crate::cast_platform::NetworkFacts>,
    pub network_hint: Option<crate::cast_platform::NetworkHint>,
    pub interface_kinds: Vec<InterfaceKind>,
    pub exit_address_class: Option<AddressClass>,
    pub same_subnet_24: Option<bool>,
    pub windows_network_type: Option<NetworkProfile>,
    pub windows_network_reason: Option<NetworkProfileReason>,
    pub vpn_or_tun: Option<bool>,
    pub companion_mpegts: Option<bool>,
    pub companion_aac: Option<bool>,
    pub companion_annexb: Option<bool>,
    pub sample_b_verified: Option<bool>,
    /// Self-test only: a prepared Pure K room was (false) or was not (true)
    /// the tested device. None when no room was prepared.
    pub purek_room_unmatched: Option<bool>,
    pub machine: Option<MachineCheck>,
}
choices!(NetworkProfileReason {
    NoReceiverRoute,
    AdapterUnavailable,
    ComUnavailable,
    QueryFailed,
    NoConnectedNetwork,
    ConflictingCategories
});

#[derive(Clone, Debug, Default, Serialize)]
pub struct MediaPreflight {
    pub video_codec: Option<Codec>,
    pub profile: Option<i32>,
    pub level: Option<i32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_bitrate_bps: Option<u64>,
    pub fps_milli: Option<u32>,
    pub has_b_frames: Option<bool>,
    pub gop_us: Option<i64>,
    pub audio_codec: Option<Codec>,
    pub synthesis_ms: Option<u64>,
    pub file_size: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserAnswers {
    pub video: VideoAnswer,
    pub audio: Answer,
    pub synchronized: Answer,
    /// The highest number seen, for pictures that carry numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numbers: Option<u8>,
}
impl Default for UserAnswers {
    fn default() -> Self {
        Self {
            video: VideoAnswer::Unanswered,
            audio: Answer::Unanswered,
            synchronized: Answer::Unanswered,
            numbers: None,
        }
    }
}

/// Facts unavailable in T4 v1 must stay unknown until T8 measures them.
#[derive(Clone, Debug, Default, Serialize)]
pub struct RequestObservations {
    pub range_requests: Option<u64>,
    pub source_matches_description: Option<bool>,
    pub source_same_subnet_24: Option<bool>,
    pub maximum_concurrent_get: Option<u64>,
    pub over_client_limit: Option<u64>,
    pub last_byte_ms: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SelfTestStep {
    pub stage: SelfTestStage,
    pub outcome: StageOutcome,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug)]
pub struct OutputConfig {
    pub cell: Option<Cell>,
    pub mode: Mode,
    pub reason: DeliveryReason,
    pub mime: Mime,
    pub preflight: MediaPreflight,
}

/// A short run of this machine's own composited pipeline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MachineCheck {
    pub encoder: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bit_rate: u32,
    /// Media time per wall time, in thousandths; decoding included when a
    /// song was cached.
    pub speed_milli: u32,
    pub speed: &'static str,
    pub with_song: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Conclusion {
    pub learned_mode: Option<Mode>,
    pub learned_variant: Option<Variant>,
    pub decision_row: Option<u8>,
}

/// How the receiver read a live output during its start window: plain counts
/// and a fixed outcome code. A receiver that reads live as a seekable file
/// (bounded ranges, closed after each burst) gets file delivery instead.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub(crate) struct LiveConsumption {
    pub requests: u32,
    pub bounded_ranges: u32,
    pub short_closes: u32,
    /// Requests that were bounded, got media bytes and closed right after.
    pub churned: u32,
    pub sustained: bool,
    pub outcome: &'static str,
}

/// L2 producer clock relative to the live session, without receiver buffering.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub(crate) struct CompositeTiming {
    pub lead_ms: i64,
    pub min_lead_ms: Option<i64>,
    pub segments_finished: u64,
    pub silent_cuts: u64,
    pub last_silence_fill_us: i64,
    pub total_silence_fill_us: i64,
    pub last_audio_gap_us: i64,
    pub total_audio_gap_us: i64,
}

choices!(CompositeControlKind {
    Pause,
    Resume,
    Seek,
    // Another song, by hand.
    Change,
    // Another pitch or delay.
    Adjust,
    // Someone used the receiver's own remote control.
    ReceiverPause,
    ReceiverResume,
});
choices!(CompositeControlWay {
    // The receiver's own Pause or Play.
    ReceiverCommand,
    NewAddress,
    // Drawn into the stream that goes on.
    InStream,
});

/// One control during a composited cast and how it reached the receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct CompositeControl {
    pub kind: CompositeControlKind,
    /// `None` where nothing was sent: the receiver did it itself.
    pub way: Option<CompositeControlWay>,
    /// Until the receiver confirmed the command or fetched the new address.
    pub confirmed_ms: Option<u64>,
    /// How far it was behind the session clock then, by its own.
    pub receiver_lag_ms: Option<u64>,
}

/// How a file output reached its start position after a restart: plain
/// seconds and fixed codes, no paths or titles.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub(crate) struct FileRestart {
    /// How the file reached the target: seek (Seek after Play), rebuild (a
    /// file starting at the keyframe before the target, no Seek) or
    /// growing_origin (a growing render plays from its keyframe origin).
    pub strategy: &'static str,
    /// Source second the output had to resume at (after preparation time).
    pub target_s: f64,
    /// Source second at the first keyframe of the published file.
    pub origin_s: f64,
    /// Preparation time added because the receiver kept playing meanwhile.
    pub compensation_ms: u64,
    /// The L1 render was completed before publication (tail-reading receiver).
    pub complete_render: bool,
    pub seek_attempts: u8,
    /// Seek offset inside the file in whole milliseconds, rounded up (so an
    /// offset just over the 3 s RelTime tolerance reads above 3000); 0 when
    /// no Seek was sent.
    pub seek_offset_ms: u64,
    /// not_needed, verified, unconfirmed, ignored, not_playing or
    /// request_failed.
    pub seek: &'static str,
}
