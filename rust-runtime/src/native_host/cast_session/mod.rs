// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Casting to one receiver. Every session has a thread of its own that talks to
//! the receiver and never holds the AppState lock while it waits. All that a
//! page, a Remote or a report can see lies in `State`, which AppState owns.
use super::*;
use crate::app_state::cast::{LearnedMode, Mode, Picture, Variant, profiles};
use crate::app_state::native_session::text;
use crate::dlna::{
    CancellationToken, Renderer,
    diagnostics::{self, SessionTrace},
};
use bilikara_rust::cast_capability::{Shown, recommended};
use machine::Machine;
use profiles::{FRAME_RATES, Quality};
use show::passing::Screens;
use std::sync::Arc;

// Only the iOS shell has such a task to offer.
#[cfg_attr(not(any(target_os = "ios", test)), allow(dead_code))]
pub mod continued;
mod diagnostic_context;
mod early_switch;
#[cfg(test)]
pub(super) use early_switch::test_gap;
mod handoff;
mod l1;
mod machine;
mod media;
pub(super) use media::l1_track_ids;
mod network_retry;
pub(crate) mod overlay;
pub(super) mod pipeline;
mod projection;
mod qr_retry;
mod receiver_volume;
pub(crate) use receiver_volume::Level as ReceiverLevel;
pub(super) mod self_test;
mod show;
mod splice;
mod wifi_search;
mod worker;
pub(crate) use projection::output_command;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    #[default]
    Idle,
    Discovering,
    Connecting,
    Active,
    Yielded,
    Recovering,
    WaitingNetwork,
}

#[derive(Clone)]
pub(crate) struct Assisted {
    pub remote: String,
    pub request: String,
    pub epoch: String,
    pub generation: u64,
}

pub(crate) enum PairingRoom {
    Raw(String),
    Prepared(Box<crate::dlna::purek::Room>),
}

pub(crate) enum Request {
    Discover(Option<String>),
    Reconnect,
    WaitNetwork,
    Connect {
        output: crate::cast_platform::OutputLease,
        renderer: Option<Box<Renderer>>,
        qr: Option<PairingRoom>,
        confirmed: bool,
        location: Option<String>,
        assisted: Option<Assisted>,
    },
    Disconnect,
}

#[derive(Clone)]
pub(crate) struct Reconnect {
    /// Identifies this recovery to clients: actions must name it.
    id: u64,
    cause: String,
    failure_context: crate::app_state::cast::session_ends::FailureContext,
    generation: u64,
    room_generation: u64,
    device: String,
    position: f64,
    // Keep the original handback target stable across failed attempts.
    // Only the new receiver output uses the local player's progress.
    local_progress: Option<f64>,
    handback_position_observed: bool,
    was_paused: bool,
    replay: Replay,
    attempt: usize,
    /// The last attempt that ended by itself found a receiver that answered
    /// and stayed stopped.
    stopped: bool,
    /// What the running attempt last read of its receiver was not that it is
    /// stopped or without media.
    alive: bool,
    deadline: std::time::Instant,
    wait: Option<WaitNetwork>,
}

const WAIT_NETWORK_LIMIT: Duration = Duration::from_secs(600);
/// The last seconds of a song that a receiver without a clock played, or did
/// not, before it stopped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Replay {
    #[default]
    None,
    /// The new output plays them once more.
    Now,
    /// It did, in a recovery with this many attempts. Another loss goes on
    /// counting, or a receiver that always stops would get them for ever.
    Done(usize),
}

#[derive(Clone)]
struct WaitNetwork {
    wake: Arc<tokio::sync::Notify>,
    attempts: u32,
    last_attempt: std::time::Instant,
    network_generation: u64,
    // Evidence from the last failed automatic route check, not a claim
    // that the receiver has moved or a reason to bypass address policy.
    route_lan_available: Option<bool>,
}
const RECONNECT_BACKOFF: [u64; 3] = [1, 2, 4];
#[derive(Clone, Debug)]
pub(crate) enum Control {
    Pause,
    Play,
    Next,
    Seek(f64),
    Restart,
    ProgramChanged,
    FileTrack {
        playback_generation: u64,
        variant: String,
    },
    Probe,
}

pub(super) struct FileSample {
    key: (u64, u64, u64),
    at: std::time::Instant,
    advancing_since: std::time::Instant,
    position: f64,
    advancing: Option<bool>,
}

// Keep only negotiated flags in AppState. Library handles are thread-affine,
// and an external compositor can be registered after the Host starts.
#[derive(Default)]
pub(super) struct DeliverySupport {
    // A failed load can recover on the next explicit Connect. A successful
    // negotiation with no live mux is definitive for this Host.
    probe_failed: bool,
    live: bool,
    composite_kinds: u32,
}

#[cfg(test)]
static DELIVERY_PROBES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl DeliverySupport {
    fn probe() -> Option<Self> {
        #[cfg(test)]
        DELIVERY_PROBES.fetch_add(1, Ordering::SeqCst);
        let probe = media::probe().ok()?;
        Some(Self {
            probe_failed: false,
            live: probe.cast_mux_available(),
            composite_kinds: if probe.live_l1_available() {
                probe.composite_kinds()
            } else {
                0
            },
        })
    }
}

#[derive(Default)]
pub(crate) struct State {
    pub(super) recent: diagnostic_context::RecentActions,
    /// What the running composited cast may do, for its generator.
    pub(super) show: Option<show::host::Lease>,
    /// The composited output, by generation, at which the receiver itself
    /// stands still: `paused` then changes nothing in its stream.
    pub(super) held_show: Option<u64>,
    /// This receiver did not fetch the new address of a composited cast: later
    /// controls go into the stream it has. Kept like `seek_unreliable`.
    pub(super) one_address: bool,
    pub(super) file_sample: Option<FileSample>,
    pub(super) file_origin: f64,
    pub(super) handoff: handoff::Handoff,
    /// Last recovery identifier issued (Reconnect::id).
    pub(super) recovery_seq: u64,
    /// A recovery exit or superseded network wait that already handed back to
    /// local playback: it and every older operation must not hand back again.
    pub(super) local_handback: Option<u64>,
    pub self_test: self_test::State,
    pub self_test_handoff_active: bool,
    pub delivered: bool,
    pub protocol_state: Option<crate::dlna::diagnostics::ProtocolState>,
    pub protocol_error: Option<String>,
    pub capability_probe_running: bool,
    pub sink_protocols: Vec<String>,
    pub auto_discovery: bool,
    pub room_generation: u64,
    // Bind an explicit re-add to its room, including prepare -> connect.
    // No preference is touched until the real receiver has been admitted.
    pub(super) reset_pause_room: Option<u64>,
    pub room_busy: bool,
    pub room: Option<super::purek::Room>,
    pub room_error: Option<String>,
    // Sanitized next-compatible code/stage derived from the failed transport operation.
    pub room_failure: Option<(String, &'static str)>,
    pub(super) qr_retry: qr_retry::Retry,
    /// A receiver that this network does not reach.
    pub(super) network_retry: network_retry::Slot,
    // Local output failures do not revoke the receiver connection or room lease.
    pub output_failure: Option<(String, &'static str)>,
    /// The output is off because of this song (its incarnation), which only
    /// the Host can play. It goes on by itself with the next one it can take.
    pub(super) aside: Option<String>,
    /// Nonterminal track-switch result for the current output.
    pub track_error: Option<&'static str>,
    pub(super) switching_track: bool,
    pub connection_id: Option<String>,
    pub reconnect: Option<Reconnect>,
    #[cfg(test)]
    pub(super) fixture_network_wait: Option<Duration>,
    pub(super) held_output: Option<crate::cast_platform::OutputLease>,
    pub(super) discovery_outcome: Option<&'static str>,
    pub(super) discovery_hint: Option<&'static str>,
    pub(super) address_confirmed: bool,
    pub connection_cancel: Option<CancellationToken>,
    pub offset_mode: bilikara_rust::output_audio::OffsetMode,
    pub observation_sequence: u64,
    pub published_resume: Option<Value>,
    /// The handback still owns local intent until both delivery and observation.
    pub resume_status_pending: bool,
    /// Last command in the automatic seek + play/pause pair. The FIFO's
    /// sequence survives ACKs and generation changes.
    pub(super) resume_control_seq: u64,
    /// A matching Web observation may arrive before the final ACK.
    pub(super) resume_observed_seq: Option<u64>,
    /// Latest Host-reported logical play intent: (playback generation, item, playing).
    pub local_play_intent: Option<(u64, String, bool)>,
    pub network_facts: crate::cast_platform::NetworkFacts,
    pub platform_output_id: Option<u64>,
    pub platform_stop_error: Option<&'static str>,
    pub phase: Phase,
    pub owns_playback: bool,
    /// Admitted gain path, retained while the same connection redelivers media.
    pub(super) volume_host_gain: bool,
    pub(super) receiver_volume: receiver_volume::ReceiverVolume,
    /// Actual admitted live L1 pipeline; never inferred from receiver metadata.
    pub l1: bool,
    /// Why the admitted output cannot apply L1 audio processing.
    pub l1_refusal: Option<&'static str>,
    /// Encoder of the admitted composited (L2) video; None when not composited.
    pub composited: Option<&'static str>,
    /// Admission fallback that kept L2 with a different encoder.
    pub composite_fallback: Option<&'static str>,
    /// Why a composited picture fell back (`composite_unavailable`,
    /// `composite_source_size`, `l1_unavailable`).
    pub composite_refusal: Option<&'static str>,
    /// The song during which the App left the screen (`composite_off_screen`).
    pub left_screen: Option<u64>,
    /// This connection's composited picture failed at the higher picture rate.
    pub composite_slower: bool,
    // A suspended output retains its worker, renderer and Pure K registration.
    // Existing clients continue to use owns_playback/local_media for playback.
    pub connected: bool,
    // Desired output; owns_playback changes only after awaited output cleanup.
    pub output_enabled: bool,
    pub pipeline_running: bool,
    pub pipeline_result: Option<Value>,
    pub operation: u64,
    pub generation: u64,
    pub playback_generation: u64,
    pub renderers: Vec<Renderer>,
    /// Receivers that refused their description to this unpaired Host. Host-
    /// only; they open the scan flow and never pair or connect from here.
    pub authorization_required: Vec<crate::dlna::GatedReceiver>,
    pub selected: Option<String>,
    pub session_devices: std::collections::BTreeMap<String, crate::app_state::cast::Device>,
    /// What tests found out about receivers, and their encoding choices.
    pub profiles: profiles::Profiles,
    /// Receivers whose user lets a song end a moment early, and the gap.
    pub early_settings: crate::app_state::cast::early_switch::Settings,
    pub early: early_switch::EarlySwitch,
    // One refusal is insufficient evidence. Never persist the first strike.
    pub(super) live_pause_rejection: Option<(String, &'static str)>,
    pub receiver_state: Option<&'static str>,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub error_code: Option<String>,
    pub resume: Option<Value>,
    pub mode: Mode,
    /// The delivery the device uses when its picture is pure media; the
    /// fallback when a composited cast is refused.
    pub pure_mode: Mode,
    pub(super) requested_mode: Mode,
    pub(super) delivery_support: Option<DeliverySupport>,
    pub(super) delivery_probe_requested: bool,
    // Scoped to the receiver connection. Never written to cast-devices.json.
    pub(super) auto_fallback: Option<diagnostics::DeliveryReason>,
    /// The device's self-test result: live streams play (or not).
    pub learned_live: Option<bool>,
    /// Picture of the connected device's output (`composited` implies live).
    pub picture: Picture,
    /// Overlay view-model the Host publishes for composited output.
    pub overlay: Arc<overlay::Hub>,
    pub pending: Option<Request>,
    pub control: Option<Control>,
    pub control_busy: bool,
    pub cancel: CancellationToken,
    pub(super) late_get_cancel: CancellationToken,
    pub mux_stop: Arc<AtomicBool>,
    pub trace: Option<Arc<SessionTrace>>,
    pub worker_started: bool,
    pub worker_mutation: bool,
    /// This receiver could not be positioned by Seek on this connection:
    /// restarted files start at the keyframe before the target instead.
    /// Cleared by a new explicit connection; an automatic reconnect to the
    /// same receiver keeps it.
    pub seek_unreliable: bool,
    /// One-shot local position independent of the display clock during a
    /// file Seek check or after a pure-media receiver is lost.
    pub handback_position: Option<f64>,
    /// Written by a loss for the reconnect that follows it.
    pub(super) replay: Replay,
    /// Last positive live RelTime and its receipt, consumed by the next
    /// output only to identify stale readings (including across reconnect).
    pub(super) last_live_relative: Option<(f64, std::time::Instant)>,
    /// How long the last T3 copy on this connection took to prepare: the
    /// lead for a keyframe start (cleared with seek_unreliable).
    pub t3_prep: Option<std::time::Duration>,
    /// File delivery: Host DSP settings differ from the file being played
    /// and a regenerated file is pending.
    pub file_regenerating: bool,
    /// File delivery: delay (ms) and pitch rendered into the current file.
    pub file_settings: Option<(i32, i32)>,
    /// File delivery: the last settings rebuild committed on this connection.
    pub file_applied: Option<FileApplied>,
    /// Monotonic number of committed settings rebuilds (this Host process).
    pub file_applied_sequence: u64,
}

/// A committed file rebuild that put new Host DSP settings on the receiver.
/// The Host confirms it once, for its connection and item only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileApplied {
    pub sequence: u64,
    /// Connection operation that committed it.
    pub connection: u64,
    pub item_id: String,
    pub av_offset_ms: i32,
    pub key_shift: i32,
}
impl State {
    pub(crate) fn stats_active(&self, generation: u64) -> bool {
        self.owns_playback
            && self.connected
            && self.output_enabled
            && self.delivered
            && self.phase == Phase::Active
            && self.playback_generation == generation
            && self.reconnect.is_none()
            && self.error_code.is_none()
            && !self.room_held()
    }
    /// `stands`: the receiver itself, else its stream shows a still picture.
    pub(crate) fn pause_show(&mut self, stands: bool) {
        self.paused = true;
        self.held_show = stands.then_some(self.generation);
    }
    pub(crate) fn receiver_stands(&self) -> bool {
        self.held_show == Some(self.generation)
    }
    fn file_sample_key(&self) -> (u64, u64, u64) {
        (self.operation, self.generation, self.playback_generation)
    }

    fn fresh_file_sample(&self, now: std::time::Instant) -> Option<&FileSample> {
        self.file_sample.as_ref().filter(|sample| {
            sample.key == self.file_sample_key()
                && now.saturating_duration_since(sample.at) < Duration::from_secs(6)
        })
    }

    // Store the source position (file origin + positive receiver RelTime)
    // from eligible PLAYING polls, never the extrapolated Host clock.
    fn observe_file_position(&mut self, now: std::time::Instant, measured: Option<f64>) {
        self.file_sample = measured.map(|position| {
            let old = self.fresh_file_sample(now);
            FileSample {
                key: self.file_sample_key(),
                at: now,
                advancing_since: old
                    .filter(|s| position > s.position)
                    .map_or(now, |s| s.advancing_since),
                position,
                advancing: old.map(|s| position > s.position),
            }
        });
    }

    /// Two fresh source positions for the same file, independent of HTTP activity.
    /// True means forward progress, false means unchanged or backwards.
    /// None means inactive, interrupted, missing or stale (three poll periods).
    /// A single false sample is not evidence enough to reconnect.
    pub(crate) fn file_playback_progressing(&self, now: std::time::Instant) -> Option<bool> {
        if self.mode != Mode::File
            || self.phase != Phase::Active
            || !self.output_enabled
            || !self.owns_playback
            || self.paused
            || self.room_held()
            || self.control_busy
            || self.control.is_some()
            || self.cancel.is_cancelled()
        {
            return None;
        }
        self.fresh_file_sample(now)?.advancing
    }

    pub(crate) fn advancing_file_age(&self, now: std::time::Instant) -> Option<Duration> {
        if self.file_playback_progressing(now) != Some(true) {
            return None;
        }
        Some(now.saturating_duration_since(self.file_sample.as_ref()?.at))
    }

    /// Convert source duration and position to the delivered file's timeline
    /// once, so they can be compared with its contiguous HTTP byte range.
    pub(crate) fn file_delivery_clock(&self, now: std::time::Instant) -> Option<(f64, f64, u64)> {
        if self.file_playback_progressing(now) != Some(true) {
            return None;
        }
        let sample = self.fresh_file_sample(now)?;
        Some((
            self.duration - self.file_origin,
            sample.position - self.file_origin,
            sample
                .at
                .saturating_duration_since(sample.advancing_since)
                .as_millis() as u64,
        ))
    }

    fn configure_delivery(&mut self, device: &crate::app_state::cast::Device) {
        self.requested_mode = device.mode;
        // A test asks about live delivery itself; what automatic chose then
        // is only a hint.
        let tested = (self.selected.as_deref()).and_then(|key| self.profiles.get(key));
        self.learned_live = tested
            .and_then(|p| p.test(chrono::Utc::now().timestamp()))
            .and_then(|t| t.evidence().any_live())
            .or(device.learned_mode.map(|m| m == LearnedMode::Live));
        self.pure_mode = if device.mode == Mode::Auto
            && (self.auto_fallback.is_some()
                || !self.delivery_support.as_ref().is_some_and(|s| s.live))
        {
            Mode::File
        } else {
            device.pure_mode()
        };
        self.picture = self.picture_of(self.selected.as_deref().unwrap_or(""), device);
        self.mode = if self.composite_refusal.is_none() {
            self.picture.delivery(self.pure_mode)
        } else {
            self.pure_mode
        };
    }

    fn delivery_reason(&self) -> diagnostics::DeliveryReason {
        use diagnostics::DeliveryReason::*;
        if self.picture.continuous() && self.composite_refusal.is_none() {
            Composited
        } else if self.requested_mode != Mode::Auto {
            Manual
        } else if let Some(reason) = self.auto_fallback {
            reason
        } else if self.learned_live == Some(false) {
            Learned
        } else if !self.delivery_support.as_ref().is_some_and(|s| s.live) {
            LiveUnavailable
        } else if self.learned_live.is_some() {
            Learned
        } else {
            AutoDefaultLive
        }
    }

    fn fallback_to_file(&mut self, reason: diagnostics::DeliveryReason) -> bool {
        if self.requested_mode != Mode::Auto
            || self.mode != Mode::Live
            || self.delivery_reason() == diagnostics::DeliveryReason::Composited
        {
            return false;
        }
        self.auto_fallback = Some(reason);
        self.mode = Mode::File;
        self.pure_mode = Mode::File;
        true
    }

    fn clear_pause_rejection(&mut self, key: &str) {
        if self
            .live_pause_rejection
            .as_ref()
            .is_some_and(|(k, _)| k == key)
        {
            self.live_pause_rejection = None;
        }
    }

    fn admit_renderer(&mut self, renderer: &Renderer) {
        let key = renderer_key(renderer);
        self.authorization_required
            .retain(|row| !row.same_device(renderer));
        if let Some(existing) = self.renderers.iter_mut().find(|r| renderer_key(r) == key) {
            *existing = renderer.clone();
        } else {
            self.renderers.push(renderer.clone());
        }
        self.meet(renderer);
        self.selected = Some(key);
        self.discovery_outcome = None;
        self.discovery_hint = None;
        self.connected = true;
    }
    /// What to try when something is wrong with the present output: less for
    /// the receiver to do, and for this machine.
    fn safer(&self) -> Option<Value> {
        if !self.owns_playback || !self.connected {
            None
        } else if self.composited.is_some() && self.quality().frame_rate > FRAME_RATES[0] {
            Some(json!({"frame_rate": FRAME_RATES[0]}))
        } else if self.composited.is_some() {
            Some(json!({"picture": Picture::Pure}))
        } else if self.mode == Mode::Live {
            Some(json!({"mode": Mode::File}))
        } else {
            None
        }
    }

    fn meet(&mut self, renderer: &Renderer) {
        self.profiles
            .meet(&renderer_key(renderer), &receiver_fingerprint(renderer));
    }
    pub(super) fn discovered_pairing_location(&self, key: Option<&str>) -> Option<&str> {
        let key = key.or(self.selected.as_deref());
        let mut matches = self.renderers.iter().filter(|renderer| {
            renderer.description.vendor_class == crate::dlna::dlna_policy::VendorClass::Dolphinstar
                && key.is_none_or(|key| renderer_key(renderer) == key)
        });
        let receiver = matches.next()?;
        matches
            .next()
            .is_none()
            .then_some(receiver.description.location.as_str())
    }

    /// `None` is automatic.
    fn chosen_picture(
        &self,
        key: &str,
        device: &crate::app_state::cast::Device,
    ) -> Option<Picture> {
        if !device.picture.is_pure() {
            return Some(device.picture);
        }
        match self.profiles.get(key)? {
            profile if profile.transitions => Some(Picture::Transitions),
            profile if profile.pure => Some(Picture::Pure),
            _ => None,
        }
    }

    fn picture_of(&self, key: &str, device: &crate::app_state::cast::Device) -> Picture {
        self.chosen_picture(key, device).unwrap_or_else(|| {
            let now = chrono::Utc::now().timestamp();
            let test = self.profiles.get(key).and_then(|p| p.test(now));
            let evidence = test.map(profiles::Tested::evidence).unwrap_or_default();
            match recommended(&evidence, Machine::of(&self.profiles, now).speed()) {
                // The songs pass as H.264, and so must what joins them.
                Shown::Transitions if show::expected_codec() == "h264" => Picture::Transitions,
                Shown::Songs | Shown::Transitions => Picture::Pure,
            }
        })
    }

    /// Which songs join the show in their own pictures. Someone who wants
    /// only the screens between them composed chose that for this receiver. A
    /// composited picture does it where nothing is drawn over the song, once a
    /// test showed that the receiver follows such changes.
    pub(super) fn passes(&self) -> Option<show::passing::Passes> {
        let key = self.selected.as_deref().unwrap_or("");
        let test = (self.profiles.get(key)).and_then(|p| p.test(chrono::Utc::now().timestamp()));
        let follows = test.and_then(|t| t.size_change);
        let fast = self.quality().frame_rate > FRAME_RATES[0];
        match self.picture {
            Picture::Transitions => Some(show::passing::Passes {
                screens: match follows {
                    Some(false) => Screens::Fixed,
                    _ => Screens::Song,
                },
                notices: false,
                fast,
            }),
            Picture::Composited if follows == Some(true) => Some(show::passing::Passes {
                screens: Screens::AsHigh,
                notices: true,
                fast,
            }),
            _ => None,
        }
    }

    /// Of the selected receiver's composited picture.
    pub(super) fn quality(&self) -> Quality {
        let key = self.selected.as_deref().unwrap_or("");
        let most = if self.composite_slower {
            FRAME_RATES[0]
        } else {
            u32::MAX
        };
        if self.picture == Picture::Transitions {
            return self.profiles.quality_at_full_size(key, most);
        }
        self.profiles.quality_up_to(key, most)
    }

    /// For reports: what tests found out about the selected receiver and
    /// about this machine.
    pub(crate) fn abilities(&self) -> Value {
        let key = self.selected.as_deref().unwrap_or("");
        let now = chrono::Utc::now().timestamp();
        let checked = self.pipeline_result.as_ref().map(|r| &r["machine"]);
        json!({"receiver": self.profiles.report(key, now), "machine": checked,
            "machine_known": Machine::of(&self.profiles, now).snapshot(),
            "lost_call": crate::cast_compositor::lost_call()})
    }

    /// A test showed that this receiver does not play composited pictures.
    /// The connection starts with pure media instead of a failure.
    fn tested_refusal(&self) -> Option<&'static str> {
        let profile = self.profiles.get(self.selected.as_deref()?)?;
        profile
            .refuses_composited(chrono::Utc::now().timestamp())
            .then_some("receiver_tested")
    }

    pub fn visible(&self) -> bool {
        // The R1 link check also runs from next's pipeline test on a Host that
        // has never cast; its progress/result must still reach the Host UI.
        self.operation != 0
            || !self.session_devices.is_empty()
            || self.pipeline_running
            || self.pipeline_result.is_some()
    }
    pub fn snapshot(&self, preferences: &crate::app_state::cast::Preferences) -> Value {
        let preference = self
            .selected
            .as_ref()
            .and_then(|k| {
                preferences
                    .devices
                    .get(k)
                    .or_else(|| self.session_devices.get(k))
            })
            .cloned()
            .unwrap_or_default();
        // Disconnect retains the selection, but a new connection retries
        // composition and clears any fallback from the previous receiver.
        let in_use = self.connected
            || self.owns_playback
            || self.reconnect.is_some()
            || self.phase == Phase::WaitingNetwork;
        // Offline estimates stay optimistic until the cast worker publishes
        // its first result. Reading a snapshot never opens the companion.
        let support = self.delivery_support.as_ref();
        let can_composite = support.is_none_or(|s| {
            s.live && show::plan(s.composite_kinds, crate::cast_compositor::installed()).is_ok()
        });
        let now = chrono::Utc::now().timestamp();
        let refused = |key: &str| {
            let profile = self.profiles.get(key);
            profile.is_some_and(|p| p.refuses_composited(now))
        };
        // A test may be all that is known about a listed receiver.
        let untouched = crate::app_state::cast::Device::default();
        let mut tested: Vec<_> = self.renderers.iter().map(renderer_key).collect();
        tested.retain(|key| {
            let stored = preferences.devices.contains_key(key);
            !stored && !self.session_devices.contains_key(key) && self.profiles.get(key).is_some()
        });
        // Nothing but the early song change can be said about the others yet:
        // the page keeps its own defaults for what their rows leave out.
        let mut listed: Vec<_> = self.renderers.iter().map(renderer_key).collect();
        listed.retain(|key| {
            let stored = preferences.devices.contains_key(key);
            !stored && !self.session_devices.contains_key(key) && !tested.contains(key)
        });
        let devices = preferences
            .devices
            .iter()
            .chain(self.session_devices.iter())
            .chain(tested.iter().map(|key| (key, &untouched)))
            .map(|entry| (entry, true))
            .chain(listed.iter().map(|key| ((key, &untouched), false)))
            .map(|((key, device), known)| {
                let picture = self.picture_of(key, device);
                let (effective_mode, locked) = if in_use && self.selected.as_ref() == Some(key) {
                    (
                        self.mode,
                        self.delivery_reason() == diagnostics::DeliveryReason::Composited,
                    )
                } else if can_composite && picture.continuous() && !refused(key) {
                    (Mode::Live, true)
                } else if device.mode == Mode::Auto && support.is_some_and(|s| !s.live) {
                    (Mode::File, false)
                } else {
                    (device.pure_mode(), false)
                };
                let mut row = self.early_row(key, locked.then_some(picture));
                if known {
                    row.extend([
                        ("mode".into(), json!(device.mode)),
                        ("learned_mode".into(), json!(device.learned_mode)),
                        ("picture".into(), json!(picture)),
                        (
                            "picture_automatic".into(),
                            json!(self.chosen_picture(key, device).is_none()),
                        ),
                        ("effective_mode".into(), json!(effective_mode)),
                        ("delivery_locked".into(), json!(locked.then_some(picture))),
                    ]);
                }
                (key.clone(), Value::Object(row))
            })
            .collect::<serde_json::Map<_, _>>();
        json!({"self_test":self.self_test.snapshot(),"phase":self.projected_phase(),"owns_playback":self.owns_playback,
            "handoff_binding":self.handoff_binding(),
            "auto_reconnect":self.auto_reconnect_snapshot(),"waiting_network":self.wait_snapshot(),
            "discovery_outcome":self.discovery_outcome,"discovery_hint":self.discovery_hint,
            "network_hint":self.network_facts.network_hint(),"network_facts":self.network_facts,
            "connected":self.connected,"output_enabled":self.output_enabled,
            "pipeline_running":self.pipeline_running,"pipeline_result":self.pipeline_result,
            "operation_id":self.operation,"generation":self.generation,
            "renderers":self.renderers.iter().map(|r| json!({"device_key":renderer_key(r),"preferences_persisted":preference_key(r).is_some(),"label":r.description.name.chars().take(100).collect::<String>()})).collect::<Vec<_>>(),
            "authorization_required":self.authorization_required.iter().map(|r| json!({"device_key":r.device_key,"address":r.authority,"reason":"authorization_required"})).collect::<Vec<_>>(),
            // Host-only: the scanned code's receiver, compared in the Host page
            // with a listed receiver that asked for scan authorization.
            "room_target":self.room.as_ref().and_then(|r| Some(format!("{}:{}", r.description.host_str()?, r.description.port_or_known_default()?))),
            "devices":devices,"profiles":self.profiles.snapshot(now),"machine":Machine::of(&self.profiles, now).snapshot(),"bit_rates":profiles::BIT_RATES,"heights":if show::expected_codec() == "h264" {&profiles::HEIGHTS[..]} else {&profiles::HEIGHTS[1..]},"frame_rates":if show::expected_codec() == "h264" {&FRAME_RATES[..]} else {&FRAME_RATES[..1]},
            "selected":self.selected,"receiver_state":self.receiver_state,"position":self.position,
            "duration":self.duration,"is_paused":self.paused,"error_code":self.error_code.as_deref().or(self.track_error),"resume":self.resume,
            "resume_pending":self.resume_status_pending && self.resume.is_some() && self.published_resume == self.resume,
            "mode":preference.mode,"learned_mode":preference.learned_mode,"effective_mode":self.mode,
            "picture":self.picture_of(self.selected.as_deref().unwrap_or(""), &preference),"compositing":crate::cast_compositor::capability(),
            "song_gap":self.song_gap(),
            "busy":self.busy(),"local_media":if self.owns_playback {"retain_paused_muted"} else {"host"}})
    }
    pub(super) fn busy(&self) -> bool {
        self.phase != Phase::WaitingNetwork
            && (self.reconnect.is_some()
                || self.control_busy
                || self.pending.is_some()
                || self.pipeline_running)
    }
    fn projected_phase(&self) -> Phase {
        if self.phase != Phase::WaitingNetwork && self.reconnect.is_some() {
            Phase::Recovering
        } else {
            self.phase
        }
    }
    fn auto_reconnect_snapshot(&self) -> Option<Value> {
        self.reconnect
            .as_ref()
            .filter(|r| r.wait.is_none())
            .map(|r| json!({"attempt":r.attempt,"limit":RECONNECT_BACKOFF.len()}))
    }
    fn network_wait_limit(&self) -> Duration {
        #[cfg(test)]
        if let Some(limit) = self.fixture_network_wait {
            return limit;
        }
        WAIT_NETWORK_LIMIT
    }
    pub(super) fn wait_route_status(&self) -> Option<&'static str> {
        self.reconnect
            .as_ref()?
            .wait
            .as_ref()?
            .route_lan_available
            .map(|lan| {
                if lan {
                    "no_route_to_receiver"
                } else {
                    "no_host_lan"
                }
            })
    }
    fn wait_snapshot(&self) -> Option<Value> {
        let retry = self.reconnect.as_ref()?;
        let wait = retry.wait.as_ref()?;
        Some(
            json!({"remaining_ms":retry.deadline.saturating_duration_since(std::time::Instant::now()).as_millis() as u64,
            "limit_ms":self.network_wait_limit().as_millis() as u64,"attempts":wait.attempts,"cause":retry.cause}),
        )
    }
    pub(super) fn update_discovery_hint(&mut self, count: Option<u16>) {
        self.discovery_hint = matches!(self.discovery_outcome, Some("empty" | "failed")).then_some(
            if count.is_some_and(|n| n >= 2) {
                "same_ssid_multi_ap"
            } else {
                "generic"
            },
        );
    }

    pub(crate) fn prepare_blocked_by_request(&self) -> bool {
        match self.pending.as_ref() {
            None | Some(Request::Discover(_)) => false,
            Some(Request::WaitNetwork) => self.phase != Phase::WaitingNetwork,
            Some(_) => true,
        }
    }

    /// Runs after every action on the state: a show whose output ended must
    /// learn it even while the next action holds the lock.
    pub(crate) fn review_show(
        &mut self,
        program: u64,
        current: Option<&crate::app_state::PlaylistItem>,
    ) {
        use show::host::Standing;
        let Some(identity) = self.show.as_ref().map(|show| show.identity) else {
            return;
        };
        let standing =
            if (self.operation, self.generation) != identity || self.cancel.is_cancelled() {
                Standing::Retired
            } else if !self.output_enabled || self.handoff.retiring() {
                Standing::Held
            } else {
                Standing::Sending
            };
        if let Some(show) = &mut self.show {
            show.publish(standing, program, current);
        }
    }

    /// Only after validating the new room. Opening the scanner or rejecting a
    /// code must leave the existing recovery and its retained lease intact.
    pub(crate) fn cancel_for_prepare(&mut self) {
        if self.phase != Phase::WaitingNetwork {
            self.cancel_discovery();
            return;
        }
        self.cancel.cancel();
        self.pending = None;
        self.local_handback = Some(self.operation);
        self.operation += 1;
        self.reconnect = None;
        self.platform_output_id = None;
        self.held_output = None;
        self.phase = Phase::Idle;
    }

    pub(crate) fn cancel_discovery(&mut self) {
        if self.phase != Phase::Discovering || self.prepare_blocked_by_request() {
            return;
        }
        // Fence results from queued and running discovery alike. A running
        // worker still drains and releases its discovery resources in order.
        self.cancel.cancel();
        self.pending = None;
        self.operation += 1;
        self.phase = Phase::Idle;
        self.discovery_outcome = Some("cancelled");
        self.discovery_hint = None;
    }

    fn replace(&mut self, request: Request, phase: Phase) {
        self.recent = Default::default();
        if matches!(request, Request::Discover(_)) {
            // A late platform callback for the waiting lease cannot cancel a scan.
            self.platform_output_id = None;
            self.discovery_outcome = None;
            self.discovery_hint = None;
            self.renderers.clear();
            self.authorization_required.clear();
        } else if self.phase == Phase::Discovering {
            self.discovery_outcome = Some("cancelled");
            self.discovery_hint = None;
        }
        self.held_output = None;
        self.handoff = Default::default();
        self.network_retry = Default::default();
        self.reconnect = None;
        // A draining wait must not publish a second local seek for the new owner.
        self.local_handback = (self.phase == Phase::WaitingNetwork).then_some(self.operation);
        if matches!(&request, Request::Connect { .. }) {
            self.recent.connection =
                Some(crate::app_state::cast::session_ends::ConnectionPath::Initial);
            // Automatic recovery queues its request directly, bypassing replace.
            self.delivery_probe_requested = self
                .delivery_support
                .as_ref()
                .is_none_or(|s| s.probe_failed);
            self.duration = 0.0;
            self.receiver_state = None;
        }
        if let Some(trace) = &self.trace
            && self.platform_stop_error.is_none()
        {
            trace.end_mechanism(if matches!(request, Request::Disconnect) {
                diagnostics::EndMechanism::User
            } else {
                diagnostics::EndMechanism::Superseded
            });
        }
        self.late_get_cancel.cancel();
        self.self_test.cancel.cancel();
        self.cancel.cancel();
        self.cancel = CancellationToken::new();
        self.mux_stop.store(true, Ordering::Release);
        self.operation += 1;
        self.volume_host_gain = false;
        self.receiver_volume.reset_connection(false);
        self.pending = Some(request);
        self.phase = phase;
        self.control = None;
        self.control_busy = false;
        self.error_code = None;
        self.room_error = None;
        self.room_failure = None;
        self.output_failure = None;
        self.aside = None;
        self.track_error = None;
        self.switching_track = false;
        self.capability_probe_running = false;
        self.protocol_state = None;
        self.protocol_error = None;
        self.sink_protocols.clear();
        self.resume = None;
        self.clear_published_resume();
        self.delivered = false;
        self.l1 = false;
    }

    fn clear_published_resume(&mut self) {
        self.published_resume = None;
        self.resume_status_pending = false;
        self.resume_observed_seq = None;
    }

    /// A document restart retires its FIFO, not the intent the next document
    /// needs to mount. Even an already ACKed user control supersedes that intent.
    pub(crate) fn roll_handback(
        &mut self,
        previous: u64,
        generation: u64,
        restart_item: Option<&str>,
        explicit_next: bool,
        last_seq: u64,
    ) {
        if !self.resume_status_pending {
            return;
        }
        self.resume_observed_seq = None;
        if let Some(item) = restart_item
            && self.resume_control_seq == last_seq
            && self.resume == self.published_resume
            && let Some(resume) = &mut self.resume
            && resume["playback_generation"] == previous
            && resume["item_id"].as_str() == Some(item)
        {
            resume["playback_generation"] = json!(generation);
            self.published_resume = Some(resume.clone());
        } else {
            // Next keeps the old program's historical resume in the Host
            // snapshot. Retire its publication so it cannot guide playback.
            if !explicit_next {
                self.resume = None;
            }
            self.clear_published_resume();
        }
    }

    /// Status and ACK use separate requests. Keep evidence only for the
    /// latest accepted Web sample and the command it could have applied.
    pub(crate) fn observe_queued_handback(
        &mut self,
        command: &Value,
        report: &Value,
        play_intent: Option<bool>,
    ) {
        self.resume_observed_seq = None;
        let Some(resume) = self.published_resume.as_ref() else {
            return;
        };
        let Some(seq) = command["seq"].as_u64() else {
            return;
        };
        let Some(position) = report["current_time"].as_f64() else {
            return;
        };
        let paused = report["is_paused"] == true;
        if report["playback_generation"] != resume["playback_generation"]
            || report["item_id"] != resume["item_id"]
            || report["transition_hold"] == true
            || !matches!(
                report["observed_phase"].as_str(),
                Some("playing" | "paused" | "ready-paused")
            )
            || play_intent == Some(paused)
        {
            return;
        }
        let at_target =
            |target: &Value| target.as_f64().is_some_and(|t| (position - t).abs() <= 1.0);
        // The restore seek includes the intent, so its observation can also
        // confirm the trailing compatibility play/pause once both are ACKed.
        if seq == self.resume_control_seq
            || (seq.checked_add(1) == Some(self.resume_control_seq)
                && command["play_intent"].is_boolean())
        {
            if resume["is_paused"] == paused && at_target(&resume["position"]) {
                self.resume_observed_seq = Some(self.resume_control_seq);
            }
        } else if seq > self.resume_control_seq {
            // A later absolute seek can replace the handback position. Do
            // not accept a pre-seek sample just because it has play_intent.
            let applied = match command["action"].as_str() {
                Some("seek-absolute") => at_target(&command["target_seconds"]),
                Some("play") => !paused,
                Some("pause") => paused,
                _ => false,
            };
            self.resume_observed_seq = applied.then_some(seq);
        }
    }

    pub(crate) fn confirm_handback_on_ack(&mut self, seq: u64) {
        if self.resume_status_pending && self.resume_observed_seq.take() == Some(seq) {
            self.resume_status_pending = false;
        }
    }

    pub(crate) fn observe_playing_handback(&mut self, generation: u64, position: f64) {
        if let Some(retry) = &mut self.reconnect
            && retry.generation == generation
            && !retry.was_paused
            // A pre-seek sample can arrive after the handback ACKs.
            && position >= retry.position
        {
            retry.local_progress = Some(position);
        }
    }

    pub(crate) fn observe_paused_handback(&mut self, generation: u64, position: f64) -> bool {
        let Some(retry) = self
            .reconnect
            .as_mut()
            .filter(|r| r.generation == generation)
        else {
            return false;
        };
        // ACK and status travel separately. Once the Host reports the seek
        // target, status_sequence validation fences off all earlier samples.
        if (position - retry.position).abs() <= 1.0 {
            retry.handback_position_observed = true;
            return false;
        }
        retry.handback_position_observed
    }

    /// A network wait survives rediscovery, even while its phase is Recovering.
    #[cfg(any(target_os = "ios", test))]
    pub(crate) fn in_network_wait(&self) -> bool {
        self.reconnect.as_ref().is_some_and(|r| r.wait.is_some())
    }

    /// Whether the Host itself plays this song while its receiver is lost.
    /// Its end is then the end of the song, not a control for the receiver.
    pub(crate) fn plays_on_host(&self, generation: u64) -> bool {
        !self.owns_playback
            && (self.reconnect.as_ref()).is_some_and(|retry| retry.generation == generation)
    }

    pub(crate) fn prefer_local_playback(&mut self) {
        if self.reconnect.is_some() {
            // Fence a sleeping retry and a connection already awaiting SOAP.
            // Keep the user's local command and position when the worker drains.
            self.replace(Request::Disconnect, Phase::Recovering);
            self.resume_status_pending = false;
        }
    }

    /// The automatic recovery the session is in and the time left in its
    /// current stage (the reconnect window, or the wait for the network). Only
    /// a network wait accepts an immediate retry.
    /// The first recovery id of a process starts at a random point (kept below
    /// 2^52, a JavaScript safe integer) instead of a fixed one, so a page of an
    /// earlier Host process no longer certainly names this process's first
    /// recovery. A collision stays possible but extremely unlikely (about
    /// 2^-51 per pair of processes; a failing entropy source falls back to the
    /// clock).
    pub(super) fn next_recovery_id(&mut self) -> u64 {
        if self.recovery_seq == 0 {
            let mut bytes = [0_u8; 8];
            let seed = if getrandom::fill(&mut bytes).is_ok() {
                u64::from_le_bytes(bytes)
            } else {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(1, |d| d.as_nanos() as u64)
            };
            self.recovery_seq = seed & ((1 << 51) - 1);
        }
        self.recovery_seq += 1;
        self.recovery_seq
    }

    pub(crate) fn download_released(&self) {
        if self.phase == Phase::WaitingNetwork
            && let Some(wait) = self.reconnect.as_ref().and_then(|r| r.wait.as_ref())
        {
            // Same coalescing wake as retry-now. No new attempt budget,
            // deadline or permit for a future recovery.
            wait.wake.notify_one();
        }
    }

    /// The next song may go to a receiver: one that plays, one that stands
    /// aside for a song of the Host, or one that is just being tried again.
    /// Whoever waits for a network can wait long, and prepares nothing.
    pub(crate) fn needs_next_song(&self) -> bool {
        self.connected && (self.output_enabled || self.aside.is_some())
            || self.reconnect.as_ref().is_some_and(|r| r.wait.is_none())
    }

    /// The states between two outputs, for tests of the local preparation.
    #[cfg(test)]
    pub(crate) fn test_between_outputs(&mut self, state: &str) {
        let now = std::time::Instant::now();
        self.connected = state == "aside";
        self.output_enabled = false;
        self.aside = (state == "aside").then(|| "test".into());
        self.reconnect = matches!(state, "retrying" | "waiting").then(|| Reconnect {
            id: 1,
            cause: "cast_receiver_unreachable".into(),
            failure_context: self.failure_context(now),
            generation: self.playback_generation,
            room_generation: self.room_generation,
            device: "tv".into(),
            position: 0.0,
            local_progress: None,
            handback_position_observed: false,
            was_paused: false,
            replay: Replay::None,
            attempt: 1,
            stopped: false,
            alive: false,
            deadline: now + WAIT_NETWORK_LIMIT,
            wait: (state == "waiting").then(|| WaitNetwork {
                wake: Arc::default(),
                attempts: 0,
                last_attempt: now,
                network_generation: 0,
                route_lan_available: None,
            }),
        });
    }

    pub(crate) fn recovery(&self) -> Option<Value> {
        let retry = self.reconnect.as_ref()?;
        let waiting = self.phase == Phase::WaitingNetwork;
        Some(
            json!({"id":retry.id,"phase":if waiting {"waiting_network"} else {"recovering"},
            "remaining_ms":retry.deadline.saturating_duration_since(std::time::Instant::now()).as_millis() as u64,
            "retry_available":waiting}),
        )
    }

    /// Playback controls cannot reach a receiver that is reconnecting. Report
    /// the recovery instead of silently giving up the cast or dropping the
    /// command; the user chooses local playback or an immediate retry.
    pub(crate) fn recovery_error(&self) -> Option<ApiError> {
        if self.handoff.blocked() {
            return Some(handoff::held_error());
        }
        let recovery = self.recovery()?;
        let mut error = ApiError::new(409, "cast_recovering", "投屏正在恢复连接");
        error.extra = json!({"recovery":recovery});
        Some(error)
    }

    pub(crate) fn volume_control(&self) -> Option<&'static str> {
        if self.handoff.blocked() {
            return None;
        }
        self.owns_playback.then(|| {
            if self.volume_host_gain {
                "host_gain"
            } else if self.output_enabled && self.receiver_volume.can_write() {
                "receiver"
            } else {
                "unavailable"
            }
        })
    }

    pub(crate) fn admit_volume_delivery(&mut self, mode: Mode) {
        self.note_delivery(mode);
        let host_gain = self.composited.is_some() || (self.l1 && mode == Mode::Live);
        if host_gain && !self.volume_host_gain {
            self.receiver_volume.suspend_output();
        }
        self.volume_host_gain = host_gain;
    }

    pub(crate) fn receiver_volume_connection(&self) -> Option<u64> {
        (self.owns_playback
            && !self.handoff.blocked()
            && self.output_enabled
            && !self.volume_host_gain
            && self.receiver_volume.declared())
        .then_some(self.operation)
    }

    pub(crate) fn requested_receiver_volume(&self) -> Option<receiver_volume::Level> {
        (self.volume_control() == Some("receiver"))
            .then(|| self.receiver_volume.requested_level())
            .flatten()
    }

    pub(crate) fn enqueue_receiver_volume(&mut self, level: receiver_volume::Level) -> bool {
        self.receiver_volume.enqueue(level)
    }
}

/// Persistence identity is independent of T2 URL fallbacks and T9 trace salts.
/// How this receiver's composited picture is made, and whether to try it
/// against a test's result. A running composited output starts again.
fn change_profile(
    app: &mut crate::app_state::AppState,
    context: &Arc<HostContext>,
    key: &str,
    persistent: bool,
    body: &Value,
) -> Result<Value, ApiError> {
    // `Some(None)` is the choice of automatic.
    let chosen = |field: &str, offered: &[u32]| {
        if body[field] == "auto" {
            return Ok(None);
        }
        let rate = body[field].as_u64();
        let known = offered
            .iter()
            .find(|offer| rate == Some(u64::from(**offer)));
        known
            .map(|rate| Some(*rate))
            .ok_or_else(|| ApiError::invalid("Invalid value"))
    };
    let (mut bit_rate, mut frame_rate, mut height) = (None, None, None);
    match body["command"].as_str() {
        Some("cast.set_device_bit_rate") => {
            bit_rate = Some(chosen("bit_rate", &profiles::BIT_RATES)?)
        }
        Some("cast.set_device_frame_rate") => {
            frame_rate = Some(chosen("frame_rate", &FRAME_RATES)?)
        }
        Some("cast.set_device_height") => height = Some(chosen("height", &profiles::HEIGHTS)?),
        _ => {}
    }
    // With a choice: it is wanted although it is known not to work here.
    let insists =
        bit_rate.is_none() && frame_rate.is_none() && height.is_none() || body["anyway"] == true;
    // Whether to try again what this connection gave up.
    let slower = app.native().cast.composite_slower;
    let (selected, before) = {
        let cast = &app.native().cast;
        let selected = cast.owns_playback && cast.selected.as_deref() == Some(key);
        (selected, (cast.quality(), cast.composite_refusal))
    };
    if selected && app.native().cast.control_busy {
        return Err(ApiError::new(
            409,
            "cast_busy",
            "Wait for the current cast operation",
        ));
    }
    app.cast_change_profile(&context.directory, key, |profile, _| {
        profile.transient = !persistent;
        profile.bit_rate = bit_rate.unwrap_or(profile.bit_rate);
        profile.frame_rate = frame_rate.unwrap_or(profile.frame_rate);
        profile.height = height.unwrap_or(profile.height);
        profile.anyway |= insists;
    })?;
    let preference = app.cast_preferences()?.devices.get(key).cloned();
    let state = &mut app.native().cast;
    if (state.connected || state.owns_playback) && state.selected.as_deref() == Some(key) {
        if frame_rate.is_some() {
            state.composite_slower = false;
        }
        if insists && state.composite_refusal == Some("receiver_tested") {
            state.composite_refusal = None;
            let session = state.session_devices.get(key).cloned();
            state.configure_delivery(&preference.or(session).unwrap_or_default());
        }
        let composited = state.picture.continuous() && state.composite_refusal.is_none();
        let changed = before != (state.quality(), state.composite_refusal) || slower;
        if composited && changed && state.owns_playback {
            state.control = Some(Control::Restart);
            state.control_busy = true;
        }
    }
    app.native_snapshot(true)
}

fn preference_key(renderer: &Renderer) -> Option<String> {
    use sha2::{Digest, Sha256};
    let udn = crate::dlna::dlna_policy::device_udn(&renderer.description.id);
    if !udn.starts_with("uuid:")
        || udn.len() <= 5
        || udn == renderer.description.location.to_ascii_lowercase()
        || udn.starts_with("http:")
        || udn.starts_with("https:")
    {
        return None;
    }
    Some(
        Sha256::digest(udn.as_bytes())[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}
/// The connected receiver passed its test: it follows every change.
#[cfg(test)]
pub(super) fn learn_fixture(directory: &std::path::Path) {
    let evidence = bilikara_rust::cast_capability::Evidence {
        composited: Some(true),
        size_change: Some(true),
        live: Some(true),
        ..Default::default()
    };
    with_app(|app| {
        let cast = &app.native().cast;
        let key = cast.selected.clone().expect("connected");
        let receiver = cast.renderers.iter().find(|r| renderer_key(r) == key);
        let receiver = receiver_fingerprint(receiver.expect("listed"));
        app.cast_change_profile(directory, &key, |profile, now| {
            profile.tested = Some(profiles::Tested::new(&evidence, receiver, now));
        })
    })
    .unwrap();
}

/// Of what a receiver says about itself, besides its name and address: other
/// firmware may play other things.
fn receiver_fingerprint(renderer: &Renderer) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let about = &renderer.description;
    for text in [
        &about.manufacturer,
        &about.model_name,
        &about.model_description,
        &renderer.context.server,
    ] {
        hash.update(text.as_bytes());
        hash.update([0]);
    }
    hash.finalize()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn renderer_key(renderer: &Renderer) -> String {
    preference_key(renderer).unwrap_or_else(|| renderer.context.device_key.clone())
}
fn rediscovered_receiver(devices: Vec<Renderer>, expected: &str) -> Option<Renderer> {
    devices
        .into_iter()
        .find(|r| preference_key(r).as_deref() == Some(expected))
}

/// Disconnect's room policy. Only a Host-prepared, authorized Pure K room may
/// survive a `retain_room` request (device self-test). A room still staged by
/// a Remote assistance candidate is released with that candidate first: its
/// credential was never checked by the Host and must not outlive the
/// candidate that owns it, nor be adopted by a later self-test or connect.
pub(crate) fn disconnect_room(
    state: &mut crate::app_state::native_session::NativeSession,
    retain_room: bool,
) {
    let staged = crate::native_host::purek::assistance::release_staged_room(state);
    state.cast.room_generation += 1;
    if !retain_room
        || staged
        || state
            .cast
            .room
            .as_ref()
            .is_none_or(|room| room.authorization.is_none())
    {
        state.cast.room = None;
    }
}

/// Local paused state captured before the session takes playback. Until the
/// Host reports a status consistent with this session's own handback, a report
/// can still describe the session's hold or an unapplied handback seek
/// (stabilization item 2); the published handback is the intent then.
pub(super) fn pending_local_resume<'a>(state: &'a State, snapshot: &Value) -> Option<&'a Value> {
    state.published_resume.as_ref().filter(|resume| {
        state.resume_status_pending
            && resume["playback_generation"] == snapshot["playback_generation"]
            && resume["item_id"] == snapshot["current_item"]["id"]
    })
}

fn local_position(state: &State, snapshot: &Value) -> f64 {
    pending_local_resume(state, snapshot)
        .and_then(|resume| resume["position"].as_f64())
        .or_else(|| snapshot["player_status"]["current_time"].as_f64())
        .unwrap_or(0.0)
}

pub(crate) fn local_paused(state: &State, snapshot: &Value) -> bool {
    let observed = snapshot["player_status"]["is_paused"]
        .as_bool()
        .unwrap_or(false);
    match pending_local_resume(state, snapshot) {
        Some(resume) => resume["is_paused"].as_bool().unwrap_or(observed),
        // The observed phase is "paused" during transient split-player holds
        // (for example WebKit waiting for its audio clock); intent is not.
        _ => match &state.local_play_intent {
            Some((generation, item, playing))
                if snapshot["playback_generation"].as_u64() == Some(*generation)
                    && snapshot["current_item"]["id"].as_str() == Some(item.as_str()) =>
            {
                !playing
            }
            _ => observed,
        },
    }
}

pub(super) fn route(
    context: &Arc<HostContext>,
    identity: &Identity,
    method: &Method,
    path: &str,
    body: &Value,
) -> Result<Value, ApiError> {
    if path.starts_with("/api/cast/self-test/") {
        return self_test::route(context, identity, method, path, body);
    }
    // The Host page publishes the Audience view-model for composited output.
    // Accepted in any phase; producers read the latest at frame time.
    if path == "/api/cast/overlay" && method == Method::POST {
        return with_app(|app| {
            app.native_authorize(identity, true)?;
            let model = overlay::Model::parse(body, overlay::now_ms())?;
            app.native().cast.overlay.set(model);
            Ok(json!({"accepted":true}))
        });
    }
    if path == "/api/cast/capabilities" && method == Method::GET {
        with_app(|app| app.native_authorize(identity, true))?;
        return Ok(media::capabilities());
    }
    if path == "/api/cast/report" && method == Method::GET {
        with_app(|app| app.native_authorize(identity, true))?;
        let current_network = crate::cast_platform::network_facts();
        return with_app(|app| {
            let cast = &app.native().cast;
            cast.trace.as_ref().map(|t| {
                    let report = t.report();
                    json!({"diagnostics":report.diagnostics(),"text":report.text(),
                        "lifecycle": {"platform":current_network,"host_http_available":true,
                            "phase":cast.phase,"connection_retained":cast.connected,
                            "owns_playback":cast.owns_playback,"receiver_state":cast.receiver_state},
                        "delivery": {"pipeline_level":cast.pipeline_level(),
                            "pipeline_reason":cast.pipeline_reason(),
                            "composite_encoder":cast.composited,
                            "abilities":cast.abilities(),
                            "generation":cast.owns_playback.then_some(cast.generation),
                            "first_get_written":cast.owns_playback && cast.delivered}})
                })
                .ok_or_else(|| {
                    ApiError::new(404, "cast_report_unavailable", "No cast report yet")
                })
        });
    }
    if path == "/api/cast/connect" {
        return connect(context, identity, method, body);
    }
    with_app(|app| {
        app.native_authorize(identity, path != "/api/cast/command")?;
        if path == "/api/cast/retry-now" && !body.as_object().is_some_and(serde_json::Map::is_empty)
        {
            return Err(ApiError::new(
                400,
                "invalid",
                "Expected an empty retry request",
            ));
        }
        validate_cast_request(app, context, method, body)?;
        if matches!(path, "/api/cast/yield" | "/api/cast/resume") {
            return handoff::request(app, path, body);
        }
        if app.native().cast.handoff.blocked()
            && !matches!(path, "/api/cast/disconnect" | "/api/cast/mark-problem")
        {
            return Err(handoff::held_error());
        }
        if path == "/api/cast/mark-problem" {
            if !body.as_object().is_some_and(serde_json::Map::is_empty) {
                return Err(ApiError::invalid("Expected an empty problem marker"));
            }
            let output = app
                .native()
                .cast
                .trace
                .as_ref()
                .and_then(|t| t.mark_problem())
                .ok_or_else(|| {
                    ApiError::new(409, "cast_report_unavailable", "No cast output yet")
                })?;
            let safer = app.native().cast.safer();
            return Ok(json!({"accepted":true,"output":output,"safer":safer}));
        }
        if path == "/api/cast/command"
            && matches!(
                body["command"].as_str(),
                Some(
                    "cast.set_device_mode"
                        | "cast.set_device_learning"
                        | "cast.set_device_picture"
                        | "cast.set_device_bit_rate"
                        | "cast.set_device_frame_rate"
                        | "cast.set_device_height"
                        | "cast.set_device_early_switch"
                        | "cast.use_anyway"
                )
            )
        {
            app.native_authorize(identity, true)?;
            let key = text(body, "device_key")?;
            if !crate::app_state::cast::valid_key(&key) {
                return Err(ApiError::invalid("Invalid device key"));
            }
            let persistent = app.cast_preferences()?.devices.contains_key(&key)
                || app
                    .native()
                    .cast
                    .renderers
                    .iter()
                    .any(|r| preference_key(r).as_deref() == Some(&key));
            if !persistent
                && !app
                    .native()
                    .cast
                    .renderers
                    .iter()
                    .any(|r| renderer_key(r) == key)
            {
                return Err(ApiError::new(
                    409,
                    "cast_device_preferences_unavailable",
                    "Discover the receiver first",
                ));
            }
            if matches!(
                body["command"].as_str(),
                Some(
                    "cast.set_device_bit_rate"
                        | "cast.set_device_frame_rate"
                        | "cast.set_device_height"
                        | "cast.use_anyway"
                )
            ) {
                return change_profile(app, context, &key, persistent, body);
            }
            let revision = body["revision"]
                .as_u64()
                .ok_or_else(|| ApiError::invalid("Missing revision"))?;
            if body["command"] == "cast.set_device_early_switch" {
                let enabled = body["enabled"]
                    .as_bool()
                    .ok_or_else(|| ApiError::invalid("Invalid early switch"))?;
                app.cast_set_early_switch(&context.directory, &key, persistent, revision, enabled)?;
                return app.native_snapshot(true);
            }
            let mut device = app
                .cast_preferences()?
                .devices
                .get(&key)
                .cloned()
                .or_else(|| app.native().cast.session_devices.get(&key).cloned())
                .unwrap_or_default();
            // Whether the profile says transitions, or pure media by choice.
            let mut picked = None;
            if body["command"] == "cast.set_device_mode" {
                device.mode = serde_json::from_value(body["mode"].clone())
                    .map_err(|_| ApiError::invalid("Invalid mode"))?;
                device.live_pause = Default::default();
            } else if body["command"] == "cast.set_device_picture" {
                let name = body["picture"].as_str().unwrap_or("");
                picked = Some((name == "transitions", name == "pure"));
                device.picture = match name {
                    "transitions" | "auto" => Picture::Pure,
                    _ => serde_json::from_value(body["picture"].clone())
                        .map_err(|_| ApiError::invalid("Invalid picture"))?,
                };
            } else {
                device.learned_mode =
                    serde_json::from_value::<Option<LearnedMode>>(body["learned_mode"].clone())
                        .map_err(|_| ApiError::invalid("Invalid learned mode"))?;
                device.learned_variant =
                    serde_json::from_value::<Option<Variant>>(body["learned_variant"].clone())
                        .map_err(|_| ApiError::invalid("Invalid learned variant"))?;
                let learned = device.learned_mode.is_some() || device.learned_variant.is_some();
                device.learned_at = learned.then(|| chrono::Utc::now().to_rfc3339());
                device.self_test_report_version = learned.then_some(1);
            }
            device.last_used = chrono::Utc::now().timestamp_millis().max(0) as u64;
            let preference = device.clone();
            if app.native().cast.owns_playback
                && app.native().cast.selected.as_deref() == Some(&key)
                && app.native().cast.control_busy
            {
                return Err(ApiError::new(
                    409,
                    "cast_busy",
                    "Wait for the current cast operation",
                ));
            }
            if app.native().cast.delivery_support.is_none() {
                ensure_worker(app, context)?;
            }
            if persistent {
                app.cast_set_device(&key, revision, device)?;
            } else {
                app.cast_set_session_device(&key, revision, device)?;
            }
            let known = app.native().cast.profiles.get(&key);
            let known = known.map_or((false, false), |p| (p.transitions, p.pure));
            let insists = body["anyway"] == true;
            let picked = picked.filter(|picked| *picked != known);
            if picked.is_some() || insists {
                app.cast_change_profile(&context.directory, &key, |profile, _| {
                    profile.transient = !persistent;
                    profile.anyway |= insists;
                    if let Some(picked) = picked {
                        (profile.transitions, profile.pure) = picked;
                    }
                })?;
            }
            let state = &mut app.native().cast;
            let picture = state.picture_of(&key, &preference);
            state.delivery_probe_requested |= state.delivery_support.is_none();
            if body["command"] == "cast.set_device_mode" {
                state.clear_pause_rejection(&key);
            }
            if (state.connected || state.owns_playback) && state.selected.as_deref() == Some(&key) {
                let picture_changed = state.picture != picture;
                let retry_composited = body["command"] == "cast.set_device_picture"
                    && picture.continuous()
                    && state.composite_refusal.is_some();
                if picture_changed || retry_composited {
                    state.composite_refusal = state.tested_refusal();
                }
                let previous_mode = state.mode;
                state.configure_delivery(&preference);
                let restart = picture_changed || retry_composited || state.mode != previous_mode;
                if restart && state.owns_playback {
                    state.control = Some(Control::Restart);
                    state.control_busy = true;
                }
            }
            return app.native_snapshot(true);
        }
        if path == "/api/cast/retry-now" && app.native().cast.phase != Phase::WaitingNetwork {
            return Err(ApiError::new(
                409,
                "cast_not_waiting",
                "Cast is not waiting for a network",
            ));
        }
        if (app.native().cast.pipeline_running || app.native().cast.self_test.running)
            && path != "/api/cast/disconnect"
        {
            return Err(ApiError::new(409, "cast_busy", "Pipeline test is running"));
        }
        match path {
            "/api/cast/retry-now" => {
                let state = &app.native().cast;
                let wait = state
                    .reconnect
                    .as_ref()
                    .and_then(|r| r.wait.as_ref())
                    .ok_or_else(|| {
                        ApiError::new(409, "cast_not_waiting", "Cast is not waiting for a network")
                    })?;
                wait.wake.notify_one();
            }
            "/api/cast/output" => {
                let enabled = body["enabled"]
                    .as_bool()
                    .ok_or_else(|| ApiError::invalid("Missing output selection"))?;
                let s = &mut app.native().cast;
                if !s.connected || s.phase != Phase::Active || s.control_busy {
                    return Err(ApiError::new(
                        409,
                        "cast_renderer_unavailable",
                        "No connected receiver",
                    ));
                }
                if s.aside.take().is_some() && !enabled {
                    // It stood aside for one song; now it stays off.
                    s.output_failure = None;
                    s.error_code = None;
                }
                if s.output_enabled != enabled {
                    if enabled && s.output_failure.take().is_some() {
                        s.error_code = None;
                    }
                    s.output_enabled = enabled;
                    if !enabled {
                        s.receiver_volume.suspend_output();
                    }
                    s.control_busy = true;
                }
            }
            "/api/cast/preferences" => {
                if body.as_object().is_none_or(|o| o.len() != 1) {
                    return Err(ApiError::invalid("auto_discovery must be the only field"));
                }
                let enabled = body["auto_discovery"]
                    .as_bool()
                    .ok_or_else(|| ApiError::invalid("auto_discovery must be a boolean"))?;
                let session = app.native();
                super::preferences::save(
                    &context.directory,
                    &session.cache_policy,
                    session.ui_language,
                    enabled,
                    session.network_diagnostics,
                    &session.user_sync_base_url,
                )?;
                session.cast.auto_discovery = enabled;
            }
            "/api/cast/probe" => {
                if body.as_object().is_none_or(|o| !o.is_empty()) {
                    return Err(ApiError::invalid("probe requires an empty object"));
                }
                let state = &mut app.native().cast;
                if !state.connected || state.phase != Phase::Active || state.control_busy {
                    return Err(ApiError::new(
                        409,
                        "cast_busy",
                        "Connect and wait for current operation",
                    ));
                }
                state.control = Some(Control::Probe);
                state.control_busy = true;
            }
            "/api/cast/discover" => {
                if app.native().cast.connected
                    || app.native().cast.owns_playback
                    || app.native().cast.room_busy
                    || (app.native().cast.reconnect.is_some()
                        && app.native().cast.phase != Phase::WaitingNetwork)
                {
                    return Err(ApiError::new(
                        409,
                        "cast_busy",
                        "Disconnect before discovery",
                    ));
                }
                let location = body
                    .get("description_url")
                    .map(|_| text(body, "description_url"))
                    .transpose()?;
                if let Some(location) = &location {
                    crate::dlna::dlna_policy::local_url(
                        location,
                        crate::dlna::dlna_policy::AddressScope::Lan,
                    )
                    .map_err(|_| ApiError::invalid("Discovery requires a LAN IPv4 URL"))?;
                }
                // Only explicit discovery counts as demand. Opt-in automatic
                // discovery may run during startup with saved preferences.
                let state = &mut app.native().cast;
                state.delivery_probe_requested |= state.delivery_support.is_none();
                state.replace(Request::Discover(location), Phase::Discovering);
                app.native().cast.network_facts = crate::cast_platform::network_facts();
            }
            "/api/cast/disconnect" => {
                if let Some(operation) = body.get("discovery_operation_id") {
                    let operation = operation
                        .as_u64()
                        .filter(|_| body.as_object().is_some_and(|fields| fields.len() == 1))
                        .ok_or_else(|| ApiError::invalid("Invalid discovery operation ID"))?;
                    let session = app.native();
                    let current = session.cast.operation == operation
                        && session.cast.phase == Phase::Discovering;
                    if current {
                        session.cast.cancel_discovery();
                        session.revision += 1;
                    }
                    return Ok(
                        json!({"accepted":true,"operation_id":session.cast.operation,"superseded":!current}),
                    );
                }
                // The compatibility test disconnects the ordinary session first
                // (its registration is still revoked by replace below) but needs
                // the prepared Pure K credential afterwards.
                let retain_room = match body.get("retain_room") {
                    None | Some(Value::Null) => false,
                    Some(Value::Bool(retain)) => *retain,
                    Some(_) => return Err(ApiError::invalid("Invalid retain_room")),
                };
                disconnect_room(app.native(), retain_room);
                app.native().cast.room_busy = false;
                app.native().cast.protocol_state = None;
                app.native().cast.protocol_error = None;
                app.native().cast.sink_protocols.clear();
                app.native()
                    .cast
                    .replace(Request::Disconnect, Phase::Recovering);
            }
            "/api/cast/command" => {
                enqueue(app, body)?;
            }
            _ => return Err(ApiError::new(404, "not_found", "Unknown cast route")),
        }
        app.native().revision += 1;
        ensure_worker(app, context)?;
        Ok(json!({"accepted":true,"operation_id":app.native().cast.operation}))
    })
}

fn validate_cast_request(
    app: &mut crate::app_state::AppState,
    context: &HostContext,
    method: &Method,
    body: &Value,
) -> Result<(), ApiError> {
    app.native_remote_mode_guard()?;
    if method != Method::POST || !body.is_object() {
        return Err(ApiError::invalid("Cast requires POST JSON"));
    }
    if app.native_session_choice_pending() {
        return Err(ApiError::new(
            409,
            "session_choice_pending",
            "Choose a session first",
        ));
    }
    if context.stop.load(Ordering::Acquire) {
        return Err(ApiError::new(503, "stopped", "Host stopped"));
    }
    Ok(())
}

pub(super) struct NativeHandoff {
    deadline: std::time::Instant,
    room_generation: Option<u64>,
}

impl NativeHandoff {
    pub(super) fn ready(&mut self, app: &mut crate::app_state::AppState) -> Result<bool, ApiError> {
        let session = app.native();
        if !session.local_output.controller.owns_playback {
            return Ok(true);
        }
        if std::time::Instant::now() >= self.deadline {
            return Err(ApiError::new(
                409,
                "cast_native_output_active",
                "本机原生输出正在停止，请稍后重新连接。",
            )
            .with_reason(app, "native_output"));
        }
        self.room_generation = Some(session.cast.room_generation);
        super::native_output::controller::release_for_connect(app);
        Ok(false)
    }
}

/// Revalidate admission and claim the receiver under the same lock. The
/// native controller needs that lock to publish its completed local handback.
pub(super) fn with_connect_handoff(
    mut attempt: impl FnMut(
        &mut crate::app_state::AppState,
        &mut NativeHandoff,
    ) -> Result<Option<Value>, ApiError>,
) -> Result<Value, ApiError> {
    let mut handoff = NativeHandoff {
        deadline: std::time::Instant::now() + Duration::from_secs(3),
        room_generation: None,
    };
    loop {
        if let Some(value) = with_app(|app| {
            app.native_remote_mode_guard()?;
            if handoff
                .room_generation
                .is_some_and(|generation| generation != app.native().cast.room_generation)
            {
                return Err(ApiError::new(
                    409,
                    "cast_cancelled",
                    "Receiver changed during output handoff",
                ));
            }
            attempt(app, &mut handoff)
        })? {
            return Ok(value);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn connect(
    context: &Arc<HostContext>,
    identity: &Identity,
    method: &Method,
    body: &Value,
) -> Result<Value, ApiError> {
    with_connect_handoff(|app, handoff| {
        app.native_authorize(identity, true)?;
        validate_cast_request(app, context, method, body)?;
        let cast = &app.native().cast;
        if cast.room_held() {
            return Err(handoff::held_error());
        }
        if cast.pipeline_running || cast.self_test.running {
            let reason = if cast.self_test.running {
                "self_test"
            } else {
                "pipeline"
            };
            return Err(ApiError::new(409, "cast_busy", "Pipeline test is running")
                .with_reason(app, reason));
        }
        let session = app.native();
        if session.cast.room_busy
            || (session.cast.connected
                && session.cast.room.as_ref().and_then(|room| room.room_kind()) == Some("home"))
        {
            let reason = if session.cast.room_busy {
                "room_busy"
            } else {
                "receiver_connected"
            };
            return Err(
                ApiError::new(409, "cast_busy", "Stop the current output operation first")
                    .with_reason(app, reason),
            );
        }
        let same_prepared_receiver = body["device_key"].as_str().is_some_and(|key| {
            !session.cast.connected
                && body.get("url").is_none()
                && body.get("description_url").is_none()
                && session.cast.selected.as_deref() == Some(key)
                && session.cast.room.as_ref().is_some_and(|room| {
                    room.authorization.is_some()
                        && session.cast.renderers.iter().any(|renderer| {
                            renderer_key(renderer) == key
                                && url::Url::parse(&renderer.description.location)
                                    .ok()
                                    .as_ref()
                                    == Some(&room.description)
                        })
                })
        });
        if body.get("purek_qr").is_none()
            && (body.get("device_key").is_none() || same_prepared_receiver)
        {
            let room = if let Some(url) = body["url"].as_str().or(body["description_url"].as_str())
            {
                let session = app.native();
                let scanned = super::purek::Room::from_input_at(
                    url,
                    session.cast.discovered_pairing_location(None),
                )?;
                session
                    .cast
                    .check_scan(scanned.authorization.as_ref(), session.network.generation())?;
                scanned
            } else {
                if super::purek::assistance::staged_room(app.native()) {
                    return Err(ApiError::new(
                        409,
                        "ktv_scan_required",
                        "Use the current Remote assistance grant to check this room",
                    ));
                }
                app.native()
                    .cast
                    .room
                    .clone()
                    .ok_or_else(|| ApiError::invalid("Prepare or discover a receiver first"))?
            };
            if !handoff.ready(app)? {
                return Ok(None);
            }
            let output = crate::cast_platform::OutputLease::acquire_retained()
                .map_err(|e| ApiError::new(409, e.code(), e.code()))?;
            let cast = &mut app.native().cast;
            let supplied = body.get("url").is_some() || body.get("description_url").is_some();
            let fresh = supplied || cast.reset_pause_room == Some(cast.room_generation);
            // A refused check retains the pause-reset marker until admission.
            // Checking that same prepared room again is still a manual retry.
            let recheck = !supplied && (!fresh || cast.room_error.is_some());
            cast.room_generation += 1;
            cast.reset_pause_room = fresh.then_some(cast.room_generation);
            admit_prepared(
                app,
                context,
                room,
                output,
                body["address_confirmed"] == true,
                None,
            )?;
            if recheck {
                app.native().cast.recent.connection =
                    Some(crate::app_state::cast::session_ends::ConnectionPath::ManualRecheck);
            }
            return Ok(Some(
                json!({"accepted":true,"operation_id":app.native().cast.operation}),
            ));
        }
        let qr = body
            .get("purek_qr")
            .map(|_| text(body, "purek_qr"))
            .transpose()?;
        let discovered = app
            .native()
            .cast
            .discovered_pairing_location(body["device_key"].as_str());
        let qr = match (qr, discovered) {
            (Some(raw), Some(location)) => super::purek::Room::parse_at(&raw, Some(location))?
                .authorization
                .map(|room| PairingRoom::Prepared(Box::new(room))),
            (Some(raw), None) => Some(
                super::purek::Room::parse_at(&raw, None)
                    .ok()
                    .and_then(|room| room.authorization)
                    .map_or(PairingRoom::Raw(raw), |room| {
                        PairingRoom::Prepared(Box::new(room))
                    }),
            ),
            (None, _) => None,
        };
        if let Some(PairingRoom::Prepared(room)) = &qr {
            let session = app.native();
            session
                .cast
                .check_scan(Some(room), session.network.generation())?;
        }
        let renderer = if qr.is_some() {
            None
        } else {
            let key = text(body, "device_key")?;
            Some(Box::new(
                app.native()
                    .cast
                    .renderers
                    .iter()
                    .find(|r| renderer_key(r) == key)
                    .cloned()
                    .ok_or_else(|| {
                        ApiError::new(
                            409,
                            "cast_renderer_unavailable",
                            "Discover the receiver again",
                        )
                    })?,
            ))
        };
        if !handoff.ready(app)? {
            return Ok(None);
        }
        let output = crate::cast_platform::OutputLease::acquire_retained()
            .map_err(|error| ApiError::new(409, error.code(), error.code()))?;
        let confirmed = body["address_confirmed"] == true;
        admit_chosen(app, context, renderer, qr, output, confirmed)?;
        Ok(Some(
            json!({"accepted":true,"operation_id":app.native().cast.operation}),
        ))
    })
}

/// Connects to a listed receiver, or with a code that nobody prepared before.
fn admit_chosen(
    app: &mut crate::app_state::AppState,
    context: &Arc<HostContext>,
    renderer: Option<Box<Renderer>>,
    qr: Option<PairingRoom>,
    output: crate::cast_platform::OutputLease,
    confirmed: bool,
) -> Result<(), ApiError> {
    let snapshot = app.native_snapshot(true)?;
    let scanned = qr.is_some();
    let ktv = matches!(&qr, Some(PairingRoom::Prepared(room))
        if room.kind() == crate::dlna::purek::RoomKind::Ktv);
    app.native().cast.platform_output_id = Some(output.id());
    app.native().cast.platform_stop_error = None;
    app.native().cast.network_facts = crate::cast_platform::network_facts();
    if !app.native().cast.owns_playback
        || Some(app.native().cast.playback_generation) != snapshot["playback_generation"].as_u64()
    {
        app.native().cast.position = local_position(&app.native().cast, &snapshot);
        app.native().cast.paused = local_paused(&app.native().cast, &snapshot);
    }
    app.native().cast.playback_generation = snapshot["playback_generation"].as_u64().unwrap_or(0);
    app.native().cast.replace(
        Request::Connect {
            output,
            renderer,
            qr,
            confirmed,
            location: None,
            assisted: None,
        },
        Phase::Connecting,
    );
    let cast = &mut app.native().cast;
    cast.room = None;
    cast.room_generation += 1;
    cast.reset_pause_room = scanned.then_some(cast.room_generation);
    app.native().cast.room_busy = true;
    app.native().cast.room_error = None;
    let cast = &mut app.native().cast;
    let defer_output = ktv && !cast.owns_playback;
    cast.owns_playback = snapshot["current_item"].is_object() && !defer_output;
    cast.output_enabled = !defer_output;
    app.native().revision += 1;
    ensure_worker(app, context)
}

/// Fixed native callback. Never trust a stale service/notification to stop a
/// newer output. Both paths retain the existing awaited Pure K cleanup.
pub fn platform_stopped(lease_id: u64, reason: i32) {
    use crate::cast_platform::stop_reason;
    if !stop_reason::is_known(reason) {
        return;
    }
    let _ = with_app(|app| {
        let cast = &mut app.native().cast;
        if cast.platform_output_id != Some(lease_id) {
            return Ok(());
        }
        cast.platform_output_id = None;
        cast.platform_stop_error = match reason {
            stop_reason::SERVICE_FAILURE => Some("cast_platform_unavailable"),
            stop_reason::THERMAL_CRITICAL => Some("cast_output_thermal"),
            _ => None,
        };
        cast.replace(Request::Disconnect, Phase::Recovering);
        app.native().revision += 1;
        Ok(())
    });
}

pub(crate) fn enqueue(app: &mut crate::app_state::AppState, body: &Value) -> Result<(), ApiError> {
    let snapshot = app.native_core_snapshot()?;
    if body
        .get("expected_queue_version")
        .is_some_and(|v| !v.is_null() && !v.is_string())
    {
        return Err(ApiError::invalid("Invalid queue version"));
    }
    if body
        .get("item_id")
        .is_some_and(|v| v.as_str() != snapshot.current_item.as_ref().map(|i| i.id.as_str()))
        || body["playback_generation"].as_u64() != Some(snapshot.playback_generation)
    {
        return Err(ApiError::new(409, "stale_player", "Playback changed"));
    }
    if matches!(body["action"].as_str(), Some("next" | "next-track"))
        && body
            .get("expected_queue_version")
            .and_then(Value::as_str)
            .is_some_and(|v| v != snapshot.queue_version)
    {
        return Err(ApiError::new(
            409,
            "queue_version_conflict",
            "Queue changed",
        ));
    }
    let state = &mut app.native().cast;
    // An output reacquired by a reconnect owns playback before it is Active.
    if let Some(error) = state.recovery_error() {
        return Err(error);
    }
    if !state.owns_playback || state.phase != Phase::Active {
        return Err(ApiError::new(409, "cast_not_active", "Cast is not active"));
    }
    if state.control_busy {
        return Err(ApiError::new(409, "cast_busy", "Cast command is pending"));
    }
    let action = body["action"]
        .as_str()
        .ok_or_else(|| ApiError::invalid("Missing action"))?;
    state.control = Some(match action {
        "pause" => Control::Pause,
        "play" | "resume" => Control::Play,
        "toggle-pause" | "toggle-play" => {
            if state.paused {
                Control::Play
            } else {
                Control::Pause
            }
        }
        "next" | "next-track" => Control::Next,
        // File delivery seeks the receiver over SOAP on the same URI; live
        // delivery restarts its producer at the target (worker.rs).
        "seek-absolute" | "seek-relative" => {
            let v = if action == "seek-relative" {
                body["delta_seconds"].as_f64().map(|d| state.position + d)
            } else {
                body["target_seconds"].as_f64()
            };
            Control::Seek(
                v.filter(|v| v.is_finite() && v.abs() <= 86400.0)
                    .ok_or_else(|| ApiError::invalid("Invalid seek"))?
                    .max(0.0)
                    .min(state.duration.max(0.0)),
            )
        }
        _ => {
            return Err(ApiError::new(
                400,
                "cast_command_unsupported",
                "Unsupported cast command",
            ));
        }
    });
    use crate::app_state::cast::session_ends::TransportAction;
    // Only accepted controls. Internal retries also queue Control::Seek.
    match &state.control {
        Some(Control::Seek(_)) => state.note_transport(if action == "seek-relative" {
            TransportAction::SeekRelative
        } else {
            TransportAction::SeekAbsolute
        }),
        Some(Control::Play) => state.note_transport(TransportAction::Play),
        Some(Control::Pause) => state.note_transport(TransportAction::Pause),
        Some(Control::Next) => state.note_transport(TransportAction::Next),
        _ => {}
    }
    state.control_busy = true;
    app.native().revision += 1;
    Ok(())
}

/// The two ways out of an automatic recovery, for the Host and LAN Remotes:
/// `local` ends the cast (keeping an authorized room for a later connection)
/// and continues locally in the state the receiver was in; `retry` wakes a
/// network wait at once. Both are refused outside a recovery, so a late tap
/// after the other action or after recovery ended changes nothing.
pub(crate) fn recovery_action(
    app: &mut crate::app_state::AppState,
    context: &Arc<HostContext>,
    identity: &Identity,
    body: &Value,
) -> Result<(), ApiError> {
    let action = match body.as_object() {
        Some(fields) if fields.len() == 2 => body["action"].as_str(),
        _ => None,
    }
    .filter(|action| matches!(*action, "local" | "retry"))
    .ok_or_else(|| ApiError::invalid("Invalid recovery action"))?
    .to_owned();
    let recovery_id = body["recovery_id"]
        .as_u64()
        .ok_or_else(|| ApiError::invalid("Invalid recovery action"))?;
    {
        app.native_authorize(identity, false)?;
        app.native_remote_mode_guard()?;
        let state = &mut app.native().cast;
        // A late action for an earlier recovery must not end or wake a newer one.
        let Some(retry) = state.reconnect.as_ref().filter(|r| r.id == recovery_id) else {
            return Err(ApiError::new(
                409,
                "cast_not_recovering",
                "Casting is not reconnecting",
            ));
        };
        if action == "retry" {
            let wake = retry
                .wait
                .as_ref()
                .filter(|_| state.phase == Phase::WaitingNetwork)
                .map(|wait| wait.wake.clone());
            let Some(wake) = wake else {
                return Err(state.recovery_error().unwrap_or_else(|| {
                    ApiError::new(409, "cast_not_waiting", "Cast is not waiting for a network")
                }));
            };
            wake.notify_one();
            return Ok(());
        }
        let (was_paused, generation, position) =
            (retry.was_paused, retry.generation, retry.position);
        disconnect_room(app.native(), true);
        let state = &mut app.native().cast;
        state.room_busy = false;
        state.protocol_state = None;
        state.protocol_error = None;
        state.sink_protocols.clear();
        state.replace(Request::Disconnect, Phase::Recovering);
        // A reconnect may already have reacquired the output (owning playback
        // while not yet Active). Local playback is the user's choice now: the
        // handback below must reach the Host player, not the receiver. The
        // Disconnect drain releases the output lease and receiver volume.
        state.owns_playback = false;
        state.l1 = false;
        state.volume_host_gain = false;
        // Hand back now, once, at the recovery position and in the receiver's
        // last play state. resume_local checks the recovery's program.
        // The cancelled request and this Disconnect drain without handing
        // back again, preserving later commands and program changes.
        state.position = position;
        state.paused = was_paused;
        state.resume_status_pending = false;
        let operation = state.operation;
        state.local_handback = Some(operation);
        let item = app.current_program()?.current_item.map(|item| item.id);
        app.native().cast.resume = Some(json!({"playback_generation":generation,"item_id":item,
            "position":position,"is_paused":was_paused,"operation_id":operation}));
        projection::resume_local(app)?;
        app.native().revision += 1;
        ensure_worker(app, context)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) fn test_pin_group(
    item: &crate::app_state::PlaylistItem,
    l1: bool,
) -> Result<(), ApiError> {
    let mut leases = media::Leases::default();
    with_app(|app| leases.pin(app, item, l1))
}

fn ensure_worker(
    app: &mut crate::app_state::AppState,
    context: &Arc<HostContext>,
) -> Result<(), ApiError> {
    if !app.native().cast.worker_started {
        let ctx = context.clone();
        if context
            .spawn("dlna-session", move || worker::run(ctx))
            .is_err()
        {
            let input = app.current_program()?;
            let state = &mut app.native().cast;
            state.pending = None;
            state.room_busy = false;
            state.connection_cancel = None;
            state.phase = Phase::Idle;
            state.owns_playback = false;
            state.platform_output_id = None;
            state.connected = false;
            state.output_enabled = false;
            state.pipeline_running = false;
            state.error_code = Some("cast_worker_unavailable".into());
            state.resume = Some(
                json!({"item_id":input.current_item.as_ref().map(|i|&i.id),"playback_generation":input.playback_generation,"position":state.position,"is_paused":state.paused,"operation_id":state.operation}),
            );
            return Err(ApiError::new(
                503,
                "cast_worker_unavailable",
                "Cannot start cast worker",
            ));
        }
        app.native().cast.worker_started = true;
    }
    Ok(())
}

pub(crate) fn admit_prepared(
    app: &mut crate::app_state::AppState,
    context: &Arc<HostContext>,
    room: super::purek::Room,
    output: crate::cast_platform::OutputLease,
    confirmed: bool,
    assisted: Option<Assisted>,
) -> Result<(), ApiError> {
    if context.stop.load(Ordering::Acquire) {
        return Err(ApiError::new(503, "stopped", "Host stopped"));
    }
    if app.native().cast.self_test.running {
        return Err(ApiError::new(
            409,
            "cast_busy",
            "Compatibility test is running",
        ));
    }
    let snapshot = app.native_snapshot(true)?;
    let has_media = app.current_program()?.current_item.is_some();
    let check_receiver_first = room.room_kind() != Some("home");
    let state = &mut app.native().cast;
    state.platform_output_id = Some(output.id());
    state.position = local_position(state, &snapshot);
    state.paused = local_paused(state, &snapshot);
    state.playback_generation = snapshot["playback_generation"].as_u64().unwrap_or(0);
    let qr = room
        .authorization
        .clone()
        .map(|room| PairingRoom::Prepared(Box::new(room)));
    let location = qr.is_none().then(|| room.description.to_string());
    state.platform_stop_error = None;
    state.room = Some(room);
    let is_assisted = assisted.is_some();
    state.replace(
        Request::Connect {
            output,
            renderer: None,
            qr,
            confirmed,
            location,
            assisted,
        },
        Phase::Connecting,
    );
    if is_assisted {
        state.recent.connection =
            Some(crate::app_state::cast::session_ends::ConnectionPath::Assisted);
    }
    state.room_busy = true;
    state.room_error = None;
    state.connection_cancel = Some(state.cancel.clone());
    // A manual description or KTV authorization check can fail before the
    // receiver accepts control. Keep local playback until admission succeeds.
    let defer_output = check_receiver_first && !state.owns_playback;
    state.output_enabled = !defer_output;
    state.owns_playback = has_media && !defer_output;
    app.native().revision += 1;
    ensure_worker(app, context)
}

/// Preserve next's opt-in discovery without creating another network worker.
pub(super) fn auto_discover(context: &Arc<HostContext>) -> Result<(), ApiError> {
    with_app(|app| {
        if !app.native().cast.auto_discovery || app.native_session_choice_pending() {
            return Ok(());
        }
        let state = &mut app.native().cast;
        if state.connected
            || state.room_busy
            || state.room.is_some()
            || state.pending.is_some()
            || state.phase != Phase::Idle
            // A search would forget the receiver that the next network may reach.
            || state.awaits_network()
        {
            return Ok(());
        }
        state.replace(Request::Discover(None), Phase::Discovering);
        app.native().revision += 1;
        ensure_worker(app, context)
    })
}
