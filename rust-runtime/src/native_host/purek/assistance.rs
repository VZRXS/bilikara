// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Ephemeral, one-time KTV assistance under the authoritative AppState lock.
//! Official URLs travel only in explicit, private connection/Host replies.
use super::*;
use crate::app_state::AppState;
use crate::app_state::native_session::NativeSession;
use bilikara_rust::KtvRequestV1;
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};

const MAX_CONNECTIONS: usize = 128;
const INVITATION_TTL: Duration = Duration::from_secs(60);
const ASSISTANCE_TTL: Duration = Duration::from_secs(300);
/// A resumable page that loses its transport keeps its presence this long. The session's
/// own deadline still bounds the grant; the grace never renews it.
pub(crate) const AWAY_GRACE: Duration = Duration::from_secs(180);
const RESUME_KEY_MAX: usize = 128;
const ENDED_MEMORY: usize = 16;
pub(crate) type RegisteredRemote = (String, String, u64);
pub(crate) type InternetPresence = (String, String, Option<RegisteredRemote>);

#[derive(Clone)]
enum Owner {
    Lan(Identity),
    Internet(String, String),
}
#[derive(Clone)]
struct Presence {
    id: String,
    owner: Owner,
    identity: Option<(String, String, u64)>,
    // Per-document proof bound to the LAN device token or authenticated Internet peer.
    // Empty means the presence can never be rebound and closes with its stream.
    resume_key: String,
    streams: usize,
    // The page reported that it is hidden while its stream is still open.
    hidden: bool,
    // The page's visibility sequence last applied. It only increases; odd
    // values are foreground and even values background, so any delivery order
    // of streams, requests and beacons converges on the newest page state.
    seq: u64,
    // The document reported that it is unloading; it can never rebind.
    leaving: bool,
    // Set on transport loss or an Internet background report during assistance.
    away_deadline: Option<Instant>,
}
impl Presence {
    fn away(&self) -> bool {
        self.hidden || self.away_deadline.is_some()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    PendingRemote,
    PendingHost,
    Accepted,
    AuthorizationPending,
    Connecting,
    Error,
    Completed,
    Declined,
    Canceled,
    Expired,
    Disconnected,
}
impl Phase {
    fn label(self) -> &'static str {
        match self {
            Self::PendingRemote => "pending",
            Self::PendingHost => "approval_pending",
            Self::Accepted => "accepted",
            Self::AuthorizationPending => "authorization_pending",
            Self::Connecting => "connecting",
            Self::Error => "error",
            Self::Completed => "completed",
            Self::Declined => "declined",
            Self::Canceled => "canceled",
            Self::Expired => "expired",
            Self::Disconnected => "disconnected",
        }
    }
    fn active(self) -> bool {
        matches!(
            self,
            Self::PendingRemote
                | Self::PendingHost
                | Self::Accepted
                | Self::AuthorizationPending
                | Self::Connecting
                | Self::Error
        )
    }
}
struct Session {
    id: String,
    connection: String,
    user: String,
    generation: u64,
    room_generation: u64,
    phase: Phase,
    deadline: Instant,
    error: Option<String>,
    replacing: bool,
    resume_candidate: Option<String>,
    // Survives presence removal: only Internet candidates support recovery.
    confidential: bool,
    // Why a Disconnected session ended, when that is more specific.
    end_reason: Option<&'static str>,
}
#[derive(Clone)]
struct CandidateBinding {
    request: String,
    connection: String,
    host_epoch: String,
    user: String,
    session_generation: u64,
    room_generation: u64,
}
impl CandidateBinding {
    fn new(session: &Session, epoch: &str) -> Self {
        Self {
            request: session.id.clone(),
            connection: session.connection.clone(),
            host_epoch: epoch.into(),
            user: session.user.clone(),
            session_generation: session.generation,
            room_generation: session.room_generation,
        }
    }
    fn matches(&self, session: &Session, epoch: &str) -> bool {
        self.request == session.id
            && self.connection == session.connection
            && self.host_epoch == epoch
            && self.user == session.user
            && self.session_generation == session.generation
            && self.room_generation == session.room_generation
    }
}
struct Candidate {
    id: String,
    origin: CandidateBinding,
    binding: CandidateBinding,
    deadline: Instant,
    recoverable: bool,
}
impl Candidate {
    fn owns_room(&self, epoch: &str, room: &RoomState) -> bool {
        self.origin.host_epoch == epoch
            && self.binding.host_epoch == epoch
            && self.binding.room_generation == room.room_generation
            && room.room.is_some()
            && !room.connected
    }
    fn current(&self, epoch: &str, room: &RoomState) -> bool {
        self.owns_room(epoch, room) && Instant::now() < self.deadline
    }
    fn owned(&self, session: &Session, epoch: &str, room: &RoomState) -> bool {
        !self.recoverable
            && session.phase.active()
            && self.binding.matches(session, epoch)
            && self.current(epoch, room)
    }
}
#[derive(Default)]
pub(crate) struct Assistance {
    connections: HashMap<String, Presence>,
    session: Option<Session>,
    candidate: Option<Candidate>,
    pub(crate) connecting: Option<(u64, String)>,
    // One scheduled expiry check at a time for all away presences.
    away_timer: bool,
    // Recently ended away presences, so their own page learns the real reason.
    ended: VecDeque<Ended>,
}
struct Ended {
    id: String,
    token: String,
    key: String,
    reason: &'static str,
}
fn error(code: &str) -> ApiError {
    ApiError::new(
        409,
        &format!("ktv_{code}"),
        "KTV assistance request is no longer available",
    )
}
fn random_id() -> Result<String, ApiError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| error("entropy"))?;
    Ok(bytes.iter().map(|v| format!("{v:02x}")).collect())
}
impl Assistance {
    fn add(&mut self, owner: Owner, resume_key: &str) -> Result<String, ApiError> {
        if self.connections.len() >= MAX_CONNECTIONS {
            return Err(error("connection_limit"));
        }
        let id = random_id()?;
        self.connections.insert(
            id.clone(),
            Presence {
                id: id.clone(),
                owner,
                identity: None,
                resume_key: resume_key.into(),
                streams: 1,
                hidden: false,
                seq: 0,
                leaving: false,
                away_deadline: None,
            },
        );
        Ok(id)
    }
    fn presence_label(&self, connection: &str) -> &'static str {
        match self.connections.get(connection) {
            Some(p) if p.away() => "away",
            Some(_) => "connected",
            None => "gone",
        }
    }
    pub(crate) fn diagnostic_snapshot(&self) -> Value {
        let phase = self.session.as_ref().map(|session| session.phase.label());
        // The assistance wire calls the current session phase "status".
        json!({"phase":phase,"status":phase,"remaining_seconds":self.session.as_ref()
            .map(|session| session.deadline.saturating_duration_since(Instant::now()).as_secs())})
    }
    fn session_view(&self) -> Value {
        self.session.as_ref().map(|s|json!({"request_id":s.id,"connection_id":s.connection,
            "status":s.phase.label(),"kind":if s.resume_candidate.is_some(){"resume"}else{"scan"},"remaining_seconds":s.deadline.saturating_duration_since(Instant::now()).as_secs(),"error_code":s.error})).unwrap_or(Value::Null)
    }
    /// Only the Host sees the presence label and the end reason.
    fn host_session_view(&self) -> Value {
        let mut value = self.session_view();
        if let Some(s) = self.session.as_ref() {
            value["remote_presence"] = json!(self.presence_label(&s.connection));
            if let Some(reason) = s.end_reason {
                value["end_reason"] = json!(reason);
            }
        }
        value
    }
    fn session_active_on(&self, connection: &str) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.connection == connection && s.phase.active())
    }
    pub(crate) fn host_snapshot(&self) -> Value {
        // An away page cannot answer an invitation; its own session reports
        // remote_presence instead of keeping it in the chooser.
        let devices:Vec<_>=self.connections.values().filter(|p|!p.away()).filter_map(|p|p.identity.as_ref().map(|(name,_,_)|
            json!({"connection_id":p.id,"name":name,"transport":if matches!(p.owner,Owner::Lan(_)){"lan"}else{"internet"},"label":&p.id[..6],"scan_eligible":true}))).collect();
        let recovery = self
            .candidate
            .as_ref()
            .filter(|c| c.recoverable && Instant::now() < c.deadline);
        json!({"devices":devices,"session":self.host_session_view(),"recovery":{"available":recovery.is_some(),"source_label":recovery.map(|c|&c.origin.connection[..6]),"remaining_seconds":recovery.map(|c|c.deadline.saturating_duration_since(Instant::now()).as_secs())}})
    }
    fn private_snapshot(
        &self,
        connection: &str,
        epoch: &str,
        room: &RoomState,
        revision: u64,
    ) -> Value {
        let registered = self
            .connections
            .get(connection)
            .is_some_and(|p| p.identity.is_some());
        let available = !room.connected;
        let secure = self
            .connections
            .get(connection)
            .is_some_and(|p| matches!(p.owner, Owner::Internet(..)));
        let owned = self
            .session
            .as_ref()
            .filter(|s| s.connection == connection)
            .is_some_and(|s| {
                self.candidate
                    .as_ref()
                    .is_some_and(|c| c.owned(s, epoch, room))
            });
        let mut session = if self
            .session
            .as_ref()
            .is_some_and(|s| s.connection == connection)
        {
            self.session_view()
        } else {
            Value::Null
        };
        if owned && room.awaits_network() {
            session["network_retry"] = json!(true);
        }
        let recovery = secure
            && registered
            && self
                .candidate
                .as_ref()
                .is_some_and(|c| c.recoverable && c.current(epoch, room));
        json!({"connection_id":connection,"host_epoch":epoch,"revision":revision,"confidential":secure,
            "transport":if secure{"internet"}else{"lan"},
            "capabilities":{"scan":registered&&available,"submit":registered&&available,"resume":secure&&registered&&available,"limitation":if !registered{json!("identity_required")}else if !available{json!("receiver_connected")}else{Value::Null}},
            "candidate_owned":owned,"recovery_available":recovery,
            "session":session,"room":room_status(room,self)})
    }
}
pub(crate) fn room_status(room: &RoomState, assistance: &Assistance) -> Value {
    let recovery = assistance
        .candidate
        .as_ref()
        .is_some_and(|c| c.recoverable && c.binding.room_generation == room.room_generation);
    let status = if room.connected && room.capability_unverified() {
        "capability_unverified"
    } else if room.connected {
        let output = &room.room_snapshot()["output"];
        match output["status"].as_str() {
            Some("unsupported") => "unsupported",
            Some("unverified" | "probing") => "capability_unverified",
            Some("error")
                if !output["last_error"]
                    .as_str()
                    .is_some_and(|code| code.starts_with("cast_output_")) =>
            {
                "capability_unverified"
            }
            Some("error") => "error",
            _ => "connected",
        }
    } else if room.room_busy && room.room.is_some() {
        "connecting"
    } else if room.room_error.is_some() {
        "error"
    } else if room.room.is_some() && !recovery {
        "authorization_pending"
    } else {
        "disconnected"
    };
    // Do not project names, addresses, UDNs, raw SOAP errors or authorization URLs.
    json!({"status":status,"connected":room.connected,"connection_type":room.room.as_ref().map(Room::connection_type),
        "room_kind":room.room.as_ref().and_then(Room::room_kind)})
}
pub(crate) fn host_snapshot(state: &NativeSession) -> Value {
    let mut value = state.ktv.host_snapshot();
    value["host_epoch"] = json!(state.state_epoch);
    value["revision"] = json!(state.revision);
    let owned = state.ktv.session.as_ref().is_some_and(|session| {
        state
            .ktv
            .candidate
            .as_ref()
            .is_some_and(|candidate| candidate.owned(session, &state.state_epoch, &state.cast))
    });
    value["candidate_owned"] = json!(owned);
    value["authorization_link_available"] = json!(
        owned
            && state
                .ktv
                .session
                .as_ref()
                .is_some_and(|s| matches!(s.phase, Phase::AuthorizationPending | Phase::Error))
            && state
                .cast
                .room
                .as_ref()
                .is_some_and(|room| room.authorization.is_some())
    );
    value
}
/// An unresumable presence, as for a stream without a page key.
#[cfg(test)]
pub(crate) fn open_lan(app: &mut AppState, identity: &Identity) -> Result<String, ApiError> {
    open_lan_stream(app, identity, "", 0)
}
/// A page key is only a rebinding hint: it never grants anything by itself.
/// The returning stream must carry the same device token as the presence.
pub(crate) fn valid_resume_key(key: &str) -> bool {
    (8..=RESUME_KEY_MAX).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
/// Applies a page visibility report if it is newer than the last one. Zero
/// means no report (older clients); parity carries the visibility.
fn apply_seq(p: &mut Presence, seq: u64) -> bool {
    if seq == 0 || seq <= p.seq {
        return false;
    }
    p.seq = seq;
    let hidden = seq.is_multiple_of(2);
    let changed = p.hidden != hidden;
    p.hidden = hidden;
    changed
}
/// Same-page proof for a LAN presence: the device cookie and, for a resumable
/// presence, the page key it was opened with. Knowing a connection ID alone, or
/// sharing the device cookie from another tab, is not enough.
fn same_page(p: &Presence, identity: &Identity, page_key: &str) -> bool {
    matches!(&p.owner, Owner::Lan(owner) if owner.token == identity.token)
        && (p.resume_key.is_empty() || p.resume_key == page_key)
}
/// A detached presence exists only for its active grant. A hidden page on a
/// live channel can still receive the session's terminal state on that channel.
fn expire_away(app: &mut AppState) {
    let now = Instant::now();
    let assistance = &mut app.native().ktv;
    let active = assistance.session.as_ref().filter(|s| s.phase.active());
    let expired: Vec<_> = assistance
        .connections
        .values_mut()
        .filter_map(|p| {
            let deadline = p.away_deadline?;
            let session = active.filter(|s| s.connection == p.id);
            if p.streams != 0 && session.is_none_or(|s| s.deadline <= now && s.deadline <= deadline)
            {
                // If the grant itself expired first, refresh() publishes Expired.
                p.away_deadline = None;
                None
            } else if now >= deadline {
                Some((p.id.clone(), Some("remote_away_timeout")))
            } else if session.is_none() {
                Some((p.id.clone(), None))
            } else {
                None
            }
        })
        .collect();
    for (id, reason) in expired {
        close_with(app, &id, reason);
    }
}
/// Opens a LAN event stream presence. A stream returning with the same device
/// token and page key while its presence is still kept (including the away
/// grace) rebinds to it, so an active assistance session continues unchanged.
pub(crate) fn open_lan_stream(
    app: &mut AppState,
    identity: &Identity,
    resume_key: &str,
    seq: u64,
) -> Result<String, ApiError> {
    if app.native_authorize(identity, false)? {
        return Err(error("remote_only"));
    }
    let resume_key = if valid_resume_key(resume_key) {
        resume_key
    } else {
        ""
    };
    // Admission never counts presences whose grace already ended.
    expire_away(app);
    if !resume_key.is_empty() {
        let state = app.native();
        if let Some(p) = state.ktv.connections.values_mut().find(|p| {
            !p.leaving && p.resume_key == resume_key && same_page(p, identity, resume_key)
        }) {
            let was_away = p.away();
            p.streams += 1;
            p.away_deadline = None;
            apply_seq(p, seq);
            let id = p.id.clone();
            if was_away != p.away() {
                state.revision += 1;
            }
            refresh(app);
            return Ok(id);
        }
    }
    let id = app
        .native()
        .ktv
        .add(Owner::Lan(identity.clone()), resume_key)?;
    apply_seq(app.native().ktv.connections.get_mut(&id).unwrap(), seq);
    refresh(app);
    Ok(id)
}
/// One event stream of a LAN presence ended. A resumable page with an active
/// assistance session becomes away; everything else closes at once as before.
/// Returns a delay only when the caller must schedule the single expiry check.
pub(crate) fn detach_lan(app: &mut AppState, id: &str) -> Option<Duration> {
    let state = app.native();
    let p = state.ktv.connections.get_mut(id)?;
    p.streams = p.streams.saturating_sub(1);
    if p.streams > 0 {
        return None;
    }
    let keep = !p.resume_key.is_empty() && !p.leaving;
    if !keep || !state.ktv.session_active_on(id) {
        close(app, id);
        return None;
    }
    let p = state.ktv.connections.get_mut(id).unwrap();
    p.away_deadline = Some(Instant::now() + AWAY_GRACE);
    state.revision += 1;
    if state.ktv.away_timer {
        return None;
    }
    state.ktv.away_timer = true;
    Some(AWAY_GRACE)
}
/// The scheduled expiry check. Retires expired presences and returns the delay
/// to the next away deadline, if any, so only one check is ever pending.
pub(crate) fn away_tick(app: &mut AppState) -> Option<Duration> {
    app.native().ktv.away_timer = false;
    refresh(app);
    let now = Instant::now();
    let state = app.native();
    let next = state
        .ktv
        .connections
        .values()
        .filter_map(|p| p.away_deadline)
        .min()?;
    state.ktv.away_timer = true;
    Some(next.saturating_duration_since(now))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AwayRequest {
    connection_id: String,
    // The page key; sendBeacon cannot carry the client header.
    #[serde(default)]
    client_id: String,
    seq: u64,
    // The document is being unloaded (non-persisted pagehide). Its per-document
    // key can never return, so the presence closes with its stream as before.
    #[serde(default)]
    leaving: bool,
}
/// The page reports it is being hidden (pagehide/background). This is not a
/// disconnect: nothing is revoked, the Host only shows the Remote as away.
pub(crate) fn report_away(
    app: &mut AppState,
    identity: &Identity,
    body: &Value,
) -> Result<Value, ApiError> {
    let request: AwayRequest = serde_json::from_value(body.clone())
        .map_err(|_| ApiError::invalid("Invalid KTV presence report"))?;
    let state = app.native();
    let p = state
        .ktv
        .connections
        .get_mut(&request.connection_id)
        .filter(|p| same_page(p, identity, &request.client_id))
        .ok_or_else(|| error("offline"))?;
    if request.leaving {
        p.leaving = true;
        if p.streams == 0 {
            close(app, &request.connection_id);
            return Ok(json!({}));
        }
    }
    if apply_seq(p, request.seq) {
        state.revision += 1;
    }
    Ok(json!({}))
}
/// A same-page request carries the page's current visibility sequence.
fn mark_present(app: &mut AppState, id: &str, seq: Option<u64>) {
    let state = app.native();
    if let Some(p) = state.ktv.connections.get_mut(id)
        && apply_seq(p, seq.unwrap_or(0))
    {
        state.revision += 1;
    }
}
/// The error for a same-page request naming a connection that no longer
/// exists. Only that page (cookie and key) learns why its away record ended.
fn ended_error(app: &mut AppState, id: &str, identity: &Identity) -> ApiError {
    ended_page_error(app, id, &identity.token, &identity.client)
}
fn ended_page_error(app: &mut AppState, id: &str, token: &str, key: &str) -> ApiError {
    let reason = app
        .native()
        .ktv
        .ended
        .iter()
        .rev()
        .find(|e| e.id == id && e.token == token && e.key == key)
        .map(|e| e.reason);
    match reason {
        Some("remote_away_timeout") => error("away_expired"),
        Some("host_cancelled") => error("host_cancelled"),
        _ => error("offline"),
    }
}
pub(crate) fn close(app: &mut AppState, id: &str) {
    close_with(app, id, None);
}
fn close_with(app: &mut AppState, id: &str, reason: Option<&'static str>) {
    let state = app.native();
    if let Some(p) = state.ktv.connections.get(id)
        && p.away_deadline.is_some()
    {
        // Remember why this away page's record ended for its own return.
        let ended = match state.ktv.session.as_ref().filter(|s| s.connection == id) {
            Some(s) if matches!(s.phase, Phase::Canceled | Phase::Declined) => "host_cancelled",
            _ => reason.unwrap_or("session_ended"),
        };
        let record = Ended {
            id: id.into(),
            token: match &p.owner {
                Owner::Lan(owner) => owner.token.clone(),
                Owner::Internet(peer, _) => peer.clone(),
            },
            key: p.resume_key.clone(),
            reason: ended,
        };
        state.ktv.ended.push_back(record);
        while state.ktv.ended.len() > ENDED_MEMORY {
            state.ktv.ended.pop_front();
        }
    }
    if app.native().ktv.connections.remove(id).is_some() {
        if app
            .native()
            .ktv
            .session
            .as_ref()
            .is_some_and(|s| s.connection == id && s.phase.active())
        {
            retire(app, Phase::Disconnected);
            if let Some(s) = app.native().ktv.session.as_mut() {
                s.end_reason = reason;
            }
        }
        app.native().revision += 1;
    }
}
fn retire(app: &mut AppState, phase: Phase) {
    let state = app.native();
    state.cast.forget_assisted_retry();
    if let Some(s) = &state.ktv.session {
        let owns = state
            .ktv
            .candidate
            .as_ref()
            .is_some_and(|c| c.binding.matches(s, &state.state_epoch));
        if owns {
            let keep = phase == Phase::Disconnected
                && s.confidential
                && s.phase != Phase::Connecting
                && !state.cast.room_busy
                && state
                    .ktv
                    .candidate
                    .as_ref()
                    .is_some_and(|c| c.current(&state.state_epoch, &state.cast));
            if keep {
                // This is an explicitly owned, bounded recovery record, not a
                // live authorization capability. Only approve_resume can rebind.
                state.ktv.candidate.as_mut().unwrap().recoverable = true;
                state.cast.room_error = None;
            } else {
                discard_candidate(state);
            }
        }
        let s = state.ktv.session.as_mut().unwrap();
        if s.phase == Phase::Connecting
            && !state.cast.connected
            && state
                .ktv
                .connecting
                .as_ref()
                .is_some_and(|(generation, epoch)| {
                    *generation == state.cast.room_generation && *epoch == state.state_epoch
                })
        {
            if let Some(cancel) = state.cast.connection_cancel.take() {
                cancel.cancel();
            }
            state.cast.room_generation += 1;
        }
        s.phase = phase;
        s.error = None;
        state.revision += 1;
    }
}
/// A room staged by a Remote assistance candidate was never checked or
/// adopted by the Host. When such a candidate still owns the current
/// unconnected room it is discarded together with that room; returns whether
/// this happened. Used before a room-generation change (disconnect) so the
/// Remote's credential can never outlive the candidate that staged it.
/// Expiry revokes the grant, not ownership of a room awaiting cleanup.
pub(crate) fn release_staged_room(state: &mut NativeSession) -> bool {
    let staged = staged_room(state);
    if staged {
        discard_candidate(state);
        state.revision += 1;
    }
    staged
}

pub(crate) fn staged_room(state: &NativeSession) -> bool {
    state
        .ktv
        .candidate
        .as_ref()
        .is_some_and(|candidate| candidate.owns_room(&state.state_epoch, &state.cast))
}

fn discard_candidate(state: &mut NativeSession) {
    let Some(candidate) = state.ktv.candidate.take() else {
        return;
    };
    let owned_io = state
        .ktv
        .connecting
        .as_ref()
        .is_some_and(|(generation, epoch)| {
            *generation == candidate.binding.room_generation
                && *epoch == candidate.binding.host_epoch
        });
    if candidate.binding.host_epoch == state.state_epoch
        && !state.cast.connected
        && state.cast.room_generation == candidate.binding.room_generation
        && (!state.cast.room_busy || owned_io)
    {
        if let Some(cancel) = state.cast.connection_cancel.take() {
            cancel.cancel();
        }
        state.cast.room = None;
        state.cast.room_error = None;
        state.cast.room_generation += 1;
    }
    // Never release busy/connecting here: a retired worker owns its rollback.
}
pub(crate) fn refresh(app: &mut AppState) {
    expire_away(app);
    let peers = app.native_ktv_internet();
    let old: Vec<_> = app.native().ktv.connections.values().cloned().collect();
    for p in old {
        let identity = match &p.owner {
            Owner::Lan(identity) => app.native_ktv_identity(identity),
            Owner::Internet(peer, epoch) => {
                if p.streams == 0 {
                    if !p
                        .identity
                        .as_ref()
                        .is_some_and(|(_, id, g)| app.native_ktv_user_exists(id, *g))
                    {
                        close(app, &p.id);
                    }
                    continue;
                }
                match peers.iter().find(|(id, e, _)| id == peer && e == epoch) {
                    Some((_, _, identity)) => identity.clone(),
                    None => {
                        if !p.resume_key.is_empty()
                            && !p.leaving
                            && app.native().ktv.session_active_on(&p.id)
                        {
                            app.native().ktv.connections.get_mut(&p.id).unwrap().streams = 0;
                            start_internet_grace(app, &p.id);
                        } else {
                            close(app, &p.id);
                        }
                        continue;
                    }
                }
            }
        };
        if app.native().ktv.connections[&p.id].identity != identity {
            app.native()
                .ktv
                .connections
                .get_mut(&p.id)
                .unwrap()
                .identity = identity;
            app.native().revision += 1;
        }
    }
    for (peer, epoch, identity) in peers {
        if !app.native().ktv.connections.values().any(|p| {
            p.streams != 0 && matches!(&p.owner,Owner::Internet(id,e) if *id==peer&&*e==epoch)
        }) && let Ok(id) = app.native().ktv.add(Owner::Internet(peer, epoch), "")
        {
            app.native().ktv.connections.get_mut(&id).unwrap().identity = identity;
            app.native().revision += 1;
        }
    }
    let state = app.native();
    let invalid = state
        .ktv
        .session
        .as_ref()
        .filter(|s| s.phase.active())
        .and_then(|s| {
            if Instant::now() >= s.deadline {
                Some(Phase::Expired)
            } else if !state
                .ktv
                .connections
                .get(&s.connection)
                .and_then(|p| p.identity.as_ref())
                .is_some_and(|(_, id, g)| *id == s.user && *g == s.generation)
            {
                Some(Phase::Disconnected)
            } else if !s.replacing && s.room_generation != state.cast.room_generation {
                Some(Phase::Canceled)
            } else {
                None
            }
        });
    if let Some(phase) = invalid {
        retire(app, phase);
    }
    refresh_candidate(app);
}
fn refresh_candidate(app: &mut AppState) {
    let owner = app
        .native()
        .ktv
        .candidate
        .as_ref()
        .map(|c| (c.binding.user.clone(), c.binding.session_generation));
    let valid_user =
        owner.is_some_and(|(id, generation)| app.native_ktv_user_exists(&id, generation));
    let state = app.native();
    let Some(candidate) = &state.ktv.candidate else {
        return;
    };
    if valid_user && candidate.current(&state.state_epoch, &state.cast) {
        return;
    }
    let phase = if Instant::now() >= candidate.deadline {
        Phase::Expired
    } else {
        Phase::Canceled
    };
    let affected = state.ktv.session.as_ref().is_some_and(|s| {
        s.phase.active()
            && (candidate.binding.matches(s, &state.state_epoch)
                || s.resume_candidate.as_ref() == Some(&candidate.id))
    });
    let cause = if valid_user
        && phase == Phase::Canceled
        && candidate.binding.room_generation == state.cast.room_generation
    {
        if state.cast.connected {
            Some("ktv_receiver_connected")
        } else if state.cast.room.is_none() {
            Some("ktv_scan_required")
        } else {
            None
        }
    } else {
        None
    };
    discard_candidate(state);
    if affected {
        let session = state.ktv.session.as_mut().unwrap();
        session.phase = phase;
        session.error = cause.map(str::to_owned);
    }
    state.revision += 1;
}
pub(crate) fn connection_frame(app: &mut AppState, id: &str) -> Value {
    refresh(app);
    let state = app.native();
    state
        .ktv
        .private_snapshot(id, &state.state_epoch, &state.cast, state.revision)
}
pub(crate) fn internet_events(app: &mut AppState) -> Value {
    refresh(app);
    let state = app.native();
    json!(state.ktv.connections.values().filter_map(|p|match &p.owner {
        Owner::Internet(peer,epoch) if p.streams != 0 =>Some(json!({"peer_id":peer,"peer_epoch":epoch,"data":state.ktv.private_snapshot(&p.id,&state.state_epoch,&state.cast,state.revision)})),_=>None,
    }).collect::<Vec<_>>())
}
fn start(app: &mut AppState, connection: &str, phase: Phase) -> Result<(), ApiError> {
    refresh(app);
    let state = app.native();
    if state.ktv.session.as_ref().is_some_and(|s| s.phase.active()) {
        return Err(error("busy"));
    }
    if state.cast.connected {
        return Err(error("receiver_connected"));
    }
    let presence = state
        .ktv
        .connections
        .get(connection)
        .filter(|p| !p.away())
        .ok_or_else(|| error("offline"))?;
    let confidential = matches!(presence.owner, Owner::Internet(..));
    if phase == Phase::PendingRemote && state.cast.room_busy {
        return Err(busy(app, "room_busy"));
    }
    let (_, user, generation) = state
        .ktv
        .connections
        .get(connection)
        .and_then(|p| p.identity.clone())
        .ok_or_else(|| error("offline"))?;
    state.ktv.session = Some(Session {
        id: random_id()?,
        connection: connection.into(),
        user,
        generation,
        room_generation: state.cast.room_generation,
        phase,
        deadline: Instant::now() + INVITATION_TTL,
        error: None,
        replacing: false,
        resume_candidate: None,
        confidential,
        end_reason: None,
    });
    state.revision += 1;
    Ok(())
}
fn permission<'a>(
    app: &'a mut AppState,
    connection: &str,
    binding: (&str, &str),
) -> Result<&'a mut Session, ApiError> {
    refresh(app);
    let state = app.native();
    if binding.1 != state.state_epoch {
        return Err(error("stale"));
    }
    state
        .ktv
        .session
        .as_mut()
        .filter(|s| s.connection == connection && s.id == binding.0 && s.phase.active())
        .ok_or_else(|| error("stale"))
}
fn accept(app: &mut AppState, connection: &str, binding: (&str, &str)) -> Result<(), ApiError> {
    let s = permission(app, connection, binding)?;
    if s.phase != Phase::PendingRemote {
        return Err(error("stale"));
    }
    s.phase = Phase::PendingHost;
    let room = &app.native().cast;
    if !room.connected && !room.room_busy && !room.owns_playback && !room.owns_playback {
        activate_scan(app.native());
    }
    app.native().revision += 1;
    Ok(())
}
fn secure_required() -> ApiError {
    ApiError::new(
        403,
        "ktv_secure_transport_required",
        "Cross-connection candidate recovery requires Internet Remote and a new Host approval",
    )
}
fn activate_scan(state: &mut NativeSession) {
    // Starting a freshly approved scan never inherits a previous candidate.
    discard_candidate(state);
    let session = state.ktv.session.as_mut().unwrap();
    session.room_generation = state.cast.room_generation;
    session.phase = Phase::Accepted;
    session.deadline = Instant::now() + ASSISTANCE_TTL;
}
fn request_resume(app: &mut AppState, connection: &str) -> Result<(), ApiError> {
    refresh(app);
    let candidate = app
        .native()
        .ktv
        .candidate
        .as_ref()
        .filter(|c| c.recoverable)
        .map(|c| c.id.clone())
        .ok_or_else(|| error("resume_unavailable"))?;
    start(app, connection, Phase::PendingHost)?;
    app.native().ktv.session.as_mut().unwrap().resume_candidate = Some(candidate);
    Ok(())
}
pub(super) fn missing_room(app: &mut AppState) -> ApiError {
    error("scan_required").with_reason(app, "room_missing")
}

// Check only the requesting grant. Refresh may retire its candidate when
// the receiver connects or the room disappears; neither case permits I/O.
fn receiver_admission(
    app: &mut AppState,
    connection: &str,
    binding: (&str, &str),
    require_room: bool,
) -> Result<(), ApiError> {
    let state = app.native();
    let session = state
        .ktv
        .session
        .as_ref()
        .filter(|s| {
            state.state_epoch == binding.1 && s.connection == connection && s.id == binding.0
        })
        .ok_or_else(|| error("stale"))?;
    if !session.phase.active() {
        return Err(match session.error.as_deref() {
            Some("ktv_receiver_connected") => {
                error("receiver_connected").with_reason(app, "receiver_connected")
            }
            Some("ktv_scan_required") => missing_room(app),
            _ => error("stale"),
        });
    }
    if state.cast.room_busy {
        return Err(busy(app, "room_busy"));
    }
    if state.cast.connected || state.cast.owns_playback {
        return Err(error("receiver_connected").with_reason(app, "receiver_connected"));
    }
    if require_room && state.cast.room.is_none() {
        return Err(missing_room(app));
    }
    Ok(())
}

pub(super) fn validate_connect(
    app: &mut AppState,
    connection: &str,
    binding: (&str, &str),
) -> Result<(), ApiError> {
    receiver_admission(app, connection, binding, true)?;
    validate_check(app, connection, binding)
}

fn approve_resume(app: &mut AppState, binding: (&str, &str)) -> Result<Value, ApiError> {
    let connection = app
        .native()
        .ktv
        .session
        .as_ref()
        .map(|s| s.connection.clone())
        .ok_or_else(|| error("stale"))?;
    receiver_admission(app, &connection, binding, true)?;
    let session = permission(app, &connection, binding)?;
    if session.phase != Phase::PendingHost || session.resume_candidate.is_none() {
        return Err(error("stale"));
    }
    let state = app.native();
    let candidate = state
        .ktv
        .candidate
        .as_ref()
        .filter(|c| {
            c.recoverable
                && Some(&c.id)
                    == state
                        .ktv
                        .session
                        .as_ref()
                        .unwrap()
                        .resume_candidate
                        .as_ref()
                && c.current(&state.state_epoch, &state.cast)
        })
        .ok_or_else(|| error("resume_unavailable"))?;
    let deadline = candidate.deadline;
    state.cast.room_generation += 1;
    let session = state.ktv.session.as_mut().unwrap();
    session.room_generation = state.cast.room_generation;
    session.phase = Phase::AuthorizationPending;
    session.deadline = deadline.min(Instant::now() + ASSISTANCE_TTL);
    let new_binding = CandidateBinding::new(session, &state.state_epoch);
    let candidate = state.ktv.candidate.as_mut().unwrap();
    candidate.binding = new_binding;
    candidate.recoverable = false;
    state.revision += 1;
    Ok(host_snapshot(state))
}
#[derive(Deserialize)]
#[serde(tag = "operation", deny_unknown_fields)]
enum HostRequest {
    #[serde(rename = "authorization_link")]
    AuthorizationLink {
        request_id: String,
        host_epoch: String,
    },
    #[serde(rename = "check")]
    Check {
        request_id: String,
        host_epoch: String,
    },
    #[serde(rename = "invite")]
    Invite { connection_id: String },
    #[serde(rename = "approve")]
    Approve {
        request_id: String,
        host_epoch: String,
        #[serde(default)]
        replace_connected: bool,
    },
    #[serde(rename = "approve_resume")]
    ApproveResume {
        request_id: String,
        host_epoch: String,
    },
    #[serde(rename = "decline")]
    Decline {
        request_id: String,
        host_epoch: String,
    },
    #[serde(rename = "cancel")]
    Cancel {
        request_id: String,
        host_epoch: String,
    },
}
pub(crate) fn host_route(
    context: &Arc<HostContext>,
    identity: &Identity,
    method: &Method,
    body: &Value,
) -> Result<Value, ApiError> {
    with_app(|app| app.native_authorize(identity, true))?;
    if method == Method::GET {
        return with_app(|app| {
            refresh(app);
            Ok(host_snapshot(app.native()))
        });
    }
    if method != Method::POST {
        return Err(ApiError::invalid("KTV commands require POST"));
    }
    let request: HostRequest = serde_json::from_value(body.clone())
        .map_err(|_| ApiError::invalid("Invalid KTV Host command"))?;
    if let HostRequest::AuthorizationLink {
        request_id,
        host_epoch,
    } = request
    {
        return with_app(|app| {
            host_candidate_connection(app, (&request_id, &host_epoch))?;
            let authorization = app
                .native()
                .cast
                .room
                .as_ref()
                .and_then(|room| room.authorization.as_ref())
                .ok_or_else(|| error("scan_required"))?;
            // Read-only: no deadline renewal, receiver I/O, event or persistence.
            Ok(json!({"authorization_url":authorization.authorization_url()}))
        });
    }
    if let HostRequest::Check {
        request_id,
        host_epoch,
    } = request
    {
        let connection = with_app(|app| {
            app.native()
                .ktv
                .session
                .as_ref()
                .map(|s| s.connection.clone())
                .ok_or_else(|| error("stale"))
        })?;
        super::assisted_connect(context, &connection, (&request_id, &host_epoch))?;
        return with_app(|app| {
            refresh(app);
            Ok(host_snapshot(app.native()))
        });
    }
    if let HostRequest::ApproveResume {
        request_id,
        host_epoch,
    } = request
    {
        return with_app(|app| approve_resume(app, (&request_id, &host_epoch)));
    }
    if let HostRequest::Approve {
        request_id,
        host_epoch,
        replace_connected,
    } = request
    {
        let disconnect = with_app(|app| {
            refresh(app);
            let connection = app
                .native()
                .ktv
                .session
                .as_ref()
                .map(|s| s.connection.clone())
                .ok_or_else(|| error("stale"))?;
            let s = permission(app, &connection, (&request_id, &host_epoch))?;
            if s.phase != Phase::PendingHost {
                return Err(error("stale"));
            }
            if s.resume_candidate.is_some() {
                return Err(error("confirmation_required"));
            }
            if app.native().cast.room_busy {
                return Err(busy(app, "room_busy"));
            }
            let room = &app.native().cast;
            let disconnect = room.connected || room.owns_playback;
            if disconnect && !replace_connected {
                return Err(error("confirmation_required"));
            }
            app.native().ktv.session.as_mut().unwrap().replacing = disconnect;
            Ok(disconnect)
        })?;
        if disconnect
            && let Err(error) = super::super::cast_session::route(
                context,
                identity,
                &Method::POST,
                "/api/cast/disconnect",
                &json!({}),
            )
        {
            with_app(|app| {
                retire(app, Phase::Canceled);
                Ok(())
            })?;
            return Err(error);
        }
        if disconnect {
            // T9 release owns a three-second budget; leave time for publication.
            let deadline = Instant::now() + Duration::from_secs(4);
            while with_app(|app| {
                let cast = &app.native().cast;
                let reason = if cast.owns_playback || cast.connected {
                    Some("receiver_connected")
                } else {
                    cast.pending.is_some().then_some("pending")
                };
                if let Some(reason) = reason
                    && Instant::now() >= deadline
                {
                    return Err(busy(app, reason));
                }
                Ok(reason.is_some())
            })? {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        return with_app(|app| {
            // The safe disconnect advances the room generation; only this
            // explicit approval may rebase the still-pending grant afterward.
            let state = app.native();
            let s = state
                .ktv
                .session
                .as_mut()
                .filter(|s| {
                    s.id == request_id
                        && s.phase == Phase::PendingHost
                        && state.state_epoch == host_epoch
                })
                .ok_or_else(|| error("stale"))?;
            s.room_generation = state.cast.room_generation;
            s.replacing = false;
            refresh(app);
            let state = app.native();
            state
                .ktv
                .session
                .as_mut()
                .filter(|s| s.phase == Phase::PendingHost)
                .ok_or_else(|| error("stale"))?;
            activate_scan(state);
            state.revision += 1;
            Ok(host_snapshot(state))
        });
    }
    with_app(|app| {
        match request {
            HostRequest::Invite { connection_id } => {
                start(app, &connection_id, Phase::PendingRemote)?
            }
            HostRequest::Cancel {
                request_id,
                host_epoch,
            }
            | HostRequest::Decline {
                request_id,
                host_epoch,
            } => {
                let id = app
                    .native()
                    .ktv
                    .session
                    .as_ref()
                    .map(|s| s.connection.clone())
                    .ok_or_else(|| error("stale"))?;
                permission(app, &id, (&request_id, &host_epoch))?;
                retire(
                    app,
                    if body["operation"] == "decline" {
                        Phase::Declined
                    } else {
                        Phase::Canceled
                    },
                );
            }
            HostRequest::Approve { .. }
            | HostRequest::ApproveResume { .. }
            | HostRequest::AuthorizationLink { .. }
            | HostRequest::Check { .. } => unreachable!(),
        }
        Ok(host_snapshot(app.native()))
    })
}
fn host_candidate_connection(
    app: &mut AppState,
    binding: (&str, &str),
) -> Result<String, ApiError> {
    refresh(app);
    let connection = app
        .native()
        .ktv
        .session
        .as_ref()
        .map(|session| session.connection.clone())
        .ok_or_else(|| error("stale"))?;
    validate_check(app, &connection, binding)?;
    Ok(connection)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LanRequest {
    connection_id: String,
    request: KtvRequestV1,
    // The page's visibility sequence; absent for clients without the grace.
    #[serde(default)]
    presence_seq: Option<u64>,
}
pub(crate) fn lan_route(
    context: &Arc<HostContext>,
    identity: &Identity,
    body: &Value,
) -> Result<Value, ApiError> {
    let request: LanRequest = serde_json::from_value(body.clone())
        .map_err(|_| ApiError::invalid("Invalid KTV assistance request"))?;
    with_app(|app| {
        refresh(app);
        if !app
            .native()
            .ktv
            .connections
            .get(&request.connection_id)
            .is_some_and(|p| same_page(p, identity, &identity.client))
        {
            return Err(ended_error(app, &request.connection_id, identity));
        }
        mark_present(app, &request.connection_id, request.presence_seq);
        Ok(())
    })?;
    remote(context, &request.connection_id, request.request, false)
}
pub(crate) fn bind_internet(app: &mut AppState, peer: &str) -> Result<String, ApiError> {
    refresh(app);
    app.native()
        .ktv
        .connections
        .values()
        .find(|p| p.streams != 0 && matches!(&p.owner,Owner::Internet(id,_) if id==peer))
        .map(|p| p.id.clone())
        .ok_or_else(|| error("offline"))
}
fn start_internet_grace(app: &mut AppState, id: &str) {
    let state = app.native();
    let p = state.ktv.connections.get_mut(id).unwrap();
    if p.away_deadline.is_none() {
        p.away_deadline = Some(Instant::now() + AWAY_GRACE);
        state.revision += 1;
        if !state.ktv.away_timer {
            state.ktv.away_timer = true;
            crate::native_host::schedule_away_expiry(AWAY_GRACE);
        }
    }
}

// Called under the lock that admitted the controller's envelope and identity.
// A new epoch has its own presence until it proves ownership of the old one.
pub(crate) fn internet_presence(
    app: &mut AppState,
    peer: &str,
    current: &str,
    previous: Option<&str>,
    key: &str,
    seq: u64,
    leaving: bool,
) -> Result<Value, ApiError> {
    let id = previous.unwrap_or(current);
    let state = app.native();
    let live = state
        .ktv
        .connections
        .get(current)
        .ok_or_else(|| error("offline"))?;
    let identity = live
        .identity
        .clone()
        .ok_or_else(|| error("identity_required"))?;
    let owner = live.owner.clone();
    if id != current {
        let Some(old) = state.ktv.connections.get(id) else {
            return Err(ended_page_error(app, id, peer, key));
        };
        if old.streams != 0
            || old.leaving
            || old.resume_key != key
            || seq <= old.seq
            || !matches!(&old.owner, Owner::Internet(old_peer, _) if old_peer == peer)
            || !old.identity.as_ref().is_some_and(|(_, user, generation)| {
                *user == identity.1 && *generation == identity.2
            })
            || state.ktv.session_active_on(current)
        {
            return Err(error("offline"));
        }
        state.ktv.connections.remove(current);
        let p = state.ktv.connections.get_mut(id).unwrap();
        p.owner = owner;
        p.identity = Some(identity);
        p.streams = 1;
        state.revision += 1;
    }
    let p = state.ktv.connections.get_mut(id).unwrap();
    if p.leaving || (!p.resume_key.is_empty() && p.resume_key != key) {
        return Err(error("offline"));
    }
    if seq > p.seq {
        if p.resume_key.is_empty() {
            p.resume_key = key.to_owned();
        }
        let was_away = p.away();
        apply_seq(p, seq);
        p.leaving = leaving;
        if !p.hidden {
            p.away_deadline = None;
        }
        if was_away != p.away() {
            state.revision += 1;
        }
        if p.hidden && state.ktv.session_active_on(id) {
            start_internet_grace(app, id);
        }
    }
    let state = app.native();
    Ok(state
        .ktv
        .private_snapshot(id, &state.state_epoch, &state.cast, state.revision))
}
pub(crate) fn internet(
    context: &Arc<HostContext>,
    peer: &str,
    connection: &str,
    request: KtvRequestV1,
) -> Result<Value, ApiError> {
    let id = with_app(|app| {
        let id = bind_internet(app, peer)?;
        if id != connection {
            return Err(error("stale"));
        }
        Ok(id)
    })?;
    remote(context, &id, request, true)
}
fn remote(
    context: &Arc<HostContext>,
    connection: &str,
    request: KtvRequestV1,
    confidential: bool,
) -> Result<Value, ApiError> {
    if !request.valid() {
        return Err(ApiError::invalid("Invalid KTV assistance request"));
    }
    if !confidential && matches!(request, KtvRequestV1::Resume {}) {
        return Err(secure_required());
    }
    if matches!(request, KtvRequestV1::Check { .. }) {
        let binding = request.binding().unwrap();
        return super::assisted_connect(context, connection, binding);
    }
    with_app(|app| {
        refresh(app);
        if !matches!(request, KtvRequestV1::Status {})
            && app
                .native()
                .ktv
                .connections
                .get(connection)
                .and_then(|p| p.identity.as_ref())
                .is_none()
        {
            return Err(error("identity_required"));
        }
        match &request {
            KtvRequestV1::Status {} => {}
            KtvRequestV1::Request {} => start(app, connection, Phase::PendingHost)?,
            KtvRequestV1::Resume {} => request_resume(app, connection)?,
            KtvRequestV1::Link { .. } => {
                validate_check(app, connection, request.binding().unwrap())?;
                let state = app.native();
                return Ok(json!({"authorization_url":state.cast.room.as_ref()
                    .and_then(Room::authorization_url)}));
            }
            KtvRequestV1::Accept { .. } => {
                accept(app, connection, request.binding().unwrap())?;
            }
            KtvRequestV1::Decline { .. } | KtvRequestV1::Cancel { .. } => {
                permission(app, connection, request.binding().unwrap())?;
                retire(
                    app,
                    if matches!(request, KtvRequestV1::Decline { .. }) {
                        Phase::Declined
                    } else {
                        Phase::Canceled
                    },
                );
            }
            KtvRequestV1::Submit { url, .. } => {
                return stage_candidate(app, connection, request.binding().unwrap(), url);
            }
            KtvRequestV1::Presence { .. } => return Err(error("invalid_request")),
            KtvRequestV1::Check { .. } => unreachable!(),
        }
        let state = app.native();
        Ok(state
            .ktv
            .private_snapshot(connection, &state.state_epoch, &state.cast, state.revision))
    })
}
fn stage_candidate(
    app: &mut AppState,
    connection: &str,
    binding: (&str, &str),
    url: &str,
) -> Result<Value, ApiError> {
    receiver_admission(app, connection, binding, false)?;
    if permission(app, connection, binding)?.phase != Phase::Accepted {
        return Err(error("stale"));
    }
    let room = Room::from_input_at(url, app.native().cast.discovered_pairing_location(None))?;
    let candidate_id = random_id()?;
    let state = app.native();
    let authorization = room.authorization_url().map(str::to_owned);
    if let Err(error) = state
        .cast
        .check_scan(room.authorization.as_ref(), state.network.generation())
    {
        // Permission and the still-accepted connection were checked above.
        // Publish only the allowlisted result, never the candidate or its key.
        if error.code == "purek_qr_unchanged" {
            state.ktv.session.as_mut().unwrap().error = Some(error.code.clone());
            state.revision += 1;
        }
        return Err(error);
    }
    state.cast.cancel_discovery();
    state.cast.room_generation += 1;
    state.cast.room_error = None;
    state.cast.room = Some(room);
    let session = state.ktv.session.as_mut().unwrap();
    session.room_generation = state.cast.room_generation;
    session.phase = Phase::AuthorizationPending;
    session.error = None;
    let owner = CandidateBinding::new(session, &state.state_epoch);
    state.ktv.candidate = Some(Candidate {
        id: candidate_id,
        origin: owner.clone(),
        binding: owner,
        deadline: session.deadline,
        recoverable: false,
    });
    state.revision += 1;
    let mut value =
        state
            .ktv
            .private_snapshot(connection, &state.state_epoch, &state.cast, state.revision);
    value["authorization_url"] = json!(authorization);
    Ok(value)
}
pub(super) fn validate_check(
    app: &mut AppState,
    connection: &str,
    binding: (&str, &str),
) -> Result<(), ApiError> {
    let s = permission(app, connection, binding)?;
    if s.phase == Phase::Accepted {
        return Err(error("scan_required"));
    }
    if !matches!(s.phase, Phase::AuthorizationPending | Phase::Error) {
        return Err(error("stale"));
    }
    validate_candidate(app, connection)
}
fn validate_candidate(app: &mut AppState, connection: &str) -> Result<(), ApiError> {
    let state = app.native();
    if state
        .ktv
        .session
        .as_ref()
        .filter(|s| s.connection == connection)
        .is_some_and(|s| {
            state
                .ktv
                .candidate
                .as_ref()
                .is_some_and(|c| c.owned(s, &state.state_epoch, &state.cast))
        })
    {
        Ok(())
    } else {
        Err(error("scan_required"))
    }
}
pub(super) fn begin_check(
    app: &mut AppState,
    connection: &str,
    binding: (&str, &str),
) -> Result<(), ApiError> {
    validate_check(app, connection, binding)?;
    let state = app.native();
    let s = state.ktv.session.as_mut().unwrap();
    s.phase = Phase::Connecting;
    s.error = None;
    state.cast.room_error = None;
    s.room_generation = state.cast.room_generation + 1;
    state
        .ktv
        .candidate
        .as_mut()
        .unwrap()
        .binding
        .room_generation = s.room_generation;
    state.revision += 1;
    Ok(())
}
pub(crate) fn check_current(
    app: &mut AppState,
    connection: &str,
    binding: (&str, &str),
) -> Result<(), ApiError> {
    if permission(app, connection, binding)?.phase != Phase::Connecting {
        return Err(error("stale"));
    }
    validate_candidate(app, connection)
}
pub(crate) fn checked(
    app: &mut AppState,
    connection: &str,
    success: bool,
    code: Option<String>,
) -> Value {
    let state = app.native();
    if let Some(s) = state
        .ktv
        .session
        .as_mut()
        .filter(|s| s.connection == connection && s.phase == Phase::Connecting)
    {
        s.phase = if success {
            Phase::Completed
        } else {
            Phase::Error
        };
        s.error = code;
        if success {
            // The connected receiver is now owned by RoomState, not a staged
            // assistance candidate. Retiring a grant must not disconnect it.
            state.ktv.candidate = None;
        }
        state.revision += 1;
    }
    state
        .ktv
        .private_snapshot(connection, &state.state_epoch, &state.cast, state.revision)
}
pub(crate) fn release_io(app: &mut AppState, generation: u64, epoch: &str) {
    let state = app.native();
    if state.state_epoch == epoch
        && state
            .ktv
            .connecting
            .as_ref()
            .is_some_and(|(g, e)| *g == generation && e == epoch)
    {
        state.ktv.connecting = None;
        state.cast.connection_cancel = None;
        state.cast.room_busy = false;
        state.revision += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::{AppStateRequest, AppStateSeed};
    fn setup() -> AppState {
        let mut app = AppState::default();
        let seed:AppStateSeed=serde_json::from_value(json!({"session_users":["Alice"],"session_started_at":1.0,"session_played_file":"native.json","updated_at":1.0})).unwrap();
        app.native_execute(AppStateRequest::Initialize {
            schema_version: 1,
            state: Box::new(seed),
        })
        .unwrap();
        app.native().state_epoch = "host-epoch".into();
        app
    }
    fn lan(app: &mut AppState, token: &str, registered: bool) -> (Identity, String) {
        let token = app.native_join_remote("", token.into()).unwrap();
        let identity = Identity {
            token,
            loopback: false,
            client: "fixture-tab".into(),
        };
        if registered {
            app.native_register(&identity, &json!({"name":"Alice","claim":true}), false, 2.0)
                .unwrap();
        }
        let id = open_lan(app, &identity).unwrap();
        (identity, id)
    }
    fn secure(app: &mut AppState, peer: &str) -> String {
        secure_epoch(app, peer, "abcdefghijklmnopqrstuv")
    }
    fn secure_epoch(app: &mut AppState, peer: &str, epoch: &str) -> String {
        app.native_execute(AppStateRequest::OpenInternetRemotePeer {
            schema_version: 1,
            peer_id: peer.into(),
            epoch: epoch.into(),
            profile: bilikara_rust::RemoteProfile::Controller,
        })
        .unwrap();
        app.native_execute(AppStateRequest::DispatchInternetRemoteMessage{schema_version:1,peer_id:peer.into(),lane:bilikara_rust::RemoteLane::Control,
            message:json!({"v":1,"lane":"control","epoch":epoch,"seq":1,"id":"123e4567-e89b-42d3-a456-426614174000","kind":"session.set_identity","body":{"name":"Alice"}}).to_string(),reset_av_delay:false,now:3.0}).unwrap();
        bind_internet(app, peer).unwrap()
    }
    #[test]
    fn internet_rebinds_only_the_original_page_and_orders_visibility_across_epochs() {
        let mut app = setup();
        let peer = "original-phone";
        let key = "a".repeat(43);
        let original = secure(&mut app, peer);
        internet_presence(&mut app, peer, &original, None, &key, 1, false).unwrap();
        let request = staged(&mut app, &original);
        internet_presence(&mut app, peer, &original, Some(&original), &key, 2, false).unwrap();
        let deadline = app.native().ktv.connections[&original].away_deadline;
        assert!(deadline.is_some());
        assert_eq!(
            host_snapshot(app.native())["session"]["remote_presence"],
            "away"
        );
        let replacement = secure_epoch(&mut app, peer, "zyxwvutsrqponmlkjihgfe");
        assert_ne!(replacement, original);
        assert_eq!(
            app.native().ktv.connections[&original].away_deadline,
            deadline
        );
        assert!(!internet_events(&mut app).to_string().contains(&original));
        let other = secure(&mut app, "other-phone");
        for (p, id, k, seq) in [
            ("other-phone", &other, key.as_str(), 3),
            (peer, &replacement, "wrong-key", 3),
            (peer, &replacement, key.as_str(), 1),
        ] {
            assert_eq!(
                internet_presence(&mut app, p, id, Some(&original), k, seq, false)
                    .unwrap_err()
                    .code,
                "ktv_offline"
            );
        }
        let view = internet_presence(
            &mut app,
            peer,
            &replacement,
            Some(&original),
            &key,
            3,
            false,
        )
        .unwrap();
        assert_eq!(view["session"]["request_id"], request);
        assert_eq!(view["connection_id"], original);
        assert_eq!(view["candidate_owned"], true);
        assert!(!view.to_string().contains(&key));
        assert!(view["session"].get("remote_presence").is_none());
        internet_presence(&mut app, peer, &original, Some(&original), &key, 2, true).unwrap();
        assert_eq!(
            host_snapshot(app.native())["session"]["remote_presence"],
            "connected"
        );
        assert!(!app.native().ktv.connections[&original].leaving);
        validate_check(&mut app, &original, (&request, "host-epoch")).unwrap();
    }

    #[test]
    fn internet_return_reports_private_cancel_or_timeout() {
        for canceled in [false, true] {
            let mut app = setup();
            let peer = "phone";
            let key = "b".repeat(43);
            let id = secure(&mut app, peer);
            internet_presence(&mut app, peer, &id, None, &key, 1, false).unwrap();
            staged(&mut app, &id);
            let next = secure_epoch(&mut app, peer, "zyxwvutsrqponmlkjihgfe");
            if canceled {
                retire(&mut app, Phase::Canceled);
            }
            app.native()
                .ktv
                .connections
                .get_mut(&id)
                .unwrap()
                .away_deadline = Some(Instant::now());
            refresh(&mut app);
            let code = if canceled {
                "ktv_host_cancelled"
            } else {
                "ktv_away_expired"
            };
            assert_eq!(
                internet_presence(&mut app, peer, &next, Some(&id), &key, 3, false)
                    .unwrap_err()
                    .code,
                code
            );
            assert_eq!(
                internet_presence(&mut app, peer, &next, Some(&id), "other", 3, false)
                    .unwrap_err()
                    .code,
                "ktv_offline"
            );
            assert_eq!(app.native().ktv.candidate.is_none(), canceled);
        }
    }
    #[test]
    fn replaced_internet_document_requires_host_recovery_with_or_without_its_leaving_frame() {
        for leaving_delivered in [true, false] {
            let mut app = setup();
            let peer = "replaced-document";
            let key = "c".repeat(43);
            let id = secure(&mut app, peer);
            internet_presence(&mut app, peer, &id, None, &key, 1, false).unwrap();
            let original = staged(&mut app, &id);
            let deadline = app.native().ktv.candidate.as_ref().unwrap().deadline;
            if leaving_delivered {
                internet_presence(&mut app, peer, &id, Some(&id), &key, 2, true).unwrap();
            }
            app.native_execute(AppStateRequest::CloseInternetRemotePeer {
                schema_version: 1,
                peer_id: peer.into(),
            })
            .unwrap();
            refresh(&mut app);
            let next = secure(&mut app, "new-document");
            if !leaving_delivered {
                assert!(app.native().ktv.connections[&id].away_deadline.is_some());
                assert!(request_resume(&mut app, &next).is_err());
                app.native()
                    .ktv
                    .connections
                    .get_mut(&id)
                    .unwrap()
                    .away_deadline = Some(Instant::now());
                refresh(&mut app);
            }
            assert!(!app.native().ktv.connections.contains_key(&id));
            assert!(app.native().ktv.candidate.as_ref().unwrap().recoverable);
            assert!(validate_check(&mut app, &id, (&original, "host-epoch")).is_err());
            request_resume(&mut app, &next).unwrap();
            let request = app.native().ktv.session.as_ref().unwrap().id.clone();
            assert!(validate_check(&mut app, &next, (&request, "host-epoch")).is_err());
            approve_resume(&mut app, (&request, "host-epoch")).unwrap();
            validate_check(&mut app, &next, (&request, "host-epoch")).unwrap();
            assert_eq!(
                app.native().ktv.candidate.as_ref().unwrap().deadline,
                deadline
            );
        }
    }

    #[test]
    fn hidden_live_internet_page_receives_terminal_status_on_its_original_connection() {
        for phase in [
            Phase::Completed,
            Phase::Canceled,
            Phase::Declined,
            Phase::Expired,
        ] {
            let mut app = setup();
            let peer = "hidden-phone";
            let key = "d".repeat(43);
            let id = secure(&mut app, peer);
            internet_presence(&mut app, peer, &id, None, &key, 1, false).unwrap();
            let request = staged(&mut app, &id);
            internet_presence(&mut app, peer, &id, Some(&id), &key, 2, false).unwrap();
            assert!(app.native().ktv.connections[&id].away_deadline.is_some());
            match phase {
                Phase::Completed => {
                    begin_check(&mut app, &id, (&request, "host-epoch")).unwrap();
                    checked(&mut app, &id, true, None);
                }
                Phase::Expired => {
                    app.native().ktv.session.as_mut().unwrap().deadline = Instant::now();
                }
                _ => retire(&mut app, phase),
            }
            // The next refresh is delayed until both deadlines have passed.
            app.native()
                .ktv
                .connections
                .get_mut(&id)
                .unwrap()
                .away_deadline = Some(Instant::now());
            let frames = internet_events(&mut app);
            assert_eq!(frames[0]["data"]["connection_id"], id);
            assert_eq!(frames[0]["data"]["session"]["status"], phase.label());
            assert!(app.native().ktv.connections[&id].away_deadline.is_none());
            let view = internet_presence(&mut app, peer, &id, Some(&id), &key, 3, false).unwrap();
            assert_eq!(view["session"]["request_id"], request);
            assert_eq!(view["session"]["status"], phase.label());
        }
    }
    fn staged(app: &mut AppState, id: &str) -> String {
        staged_url(app, id, "http://192.168.1.8/description.xml")
    }
    fn staged_url(app: &mut AppState, id: &str, url: &str) -> String {
        start(app, id, Phase::PendingRemote).unwrap();
        let request = app.native().ktv.session.as_ref().unwrap().id.clone();
        accept(app, id, (&request, "host-epoch")).unwrap();
        stage_candidate(app, id, (&request, "host-epoch"), url).unwrap();
        request
    }
    #[test]
    fn bound_candidate_reports_receiver_room_and_busy_reasons() {
        for (cause, code) in [
            ("receiver_connected", "ktv_receiver_connected"),
            ("room_missing", "ktv_scan_required"),
            ("room_busy", "cast_busy"),
        ] {
            let mut app = setup();
            let (_, id) = lan(&mut app, "phone", true);
            let request = staged(&mut app, &id);
            let binding = (&request[..], "host-epoch");
            match cause {
                "receiver_connected" => app.native().cast.connected = true,
                "room_missing" => app.native().cast.room = None,
                _ => app.native().cast.room_busy = true,
            }
            refresh(&mut app);
            let err = validate_connect(&mut app, &id, binding).unwrap_err();
            assert_eq!(err.code, code);
            assert_eq!(err.extra["diagnostic"]["reason"], cause);
        }
    }

    #[test]
    fn host_handoff_remains_bound_and_never_renews_the_candidate() {
        let mut inner = Url::parse("https://conn.dolphinstar.cn/Remote").unwrap();
        inner.query_pairs_mut().extend_pairs([
            ("url", "http://192.168.1.8"),
            ("token", "synthetic-handoff-token"),
            ("name", "Fixture room"),
        ]);
        let mut official = Url::parse("https://wx.chunk.cn/projection/login").unwrap();
        official
            .query_pairs_mut()
            .append_pair("place_code", "fixture");
        official.query_pairs_mut().append_pair(
            "projection_url",
            &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(inner.as_str()),
        );
        for internet in [false, true] {
            for invalidation in ["expiry", "epoch", "generation"] {
                let mut app = setup();
                let id = if internet {
                    secure(&mut app, "phone")
                } else {
                    lan(&mut app, "phone", true).1
                };
                let request = staged_url(&mut app, &id, official.as_str());
                let deadline = app.native().ktv.candidate.as_ref().unwrap().deadline;
                assert_eq!(
                    host_candidate_connection(&mut app, (&request, "host-epoch")).unwrap(),
                    id
                );
                assert!(host_candidate_connection(&mut app, (&request, "obsolete")).is_err());
                assert!(host_candidate_connection(&mut app, ("obsolete", "host-epoch")).is_err());
                assert_eq!(
                    app.native().ktv.candidate.as_ref().unwrap().deadline,
                    deadline
                );
                let view = host_snapshot(app.native());
                assert_eq!(view["authorization_link_available"], true);
                assert!(!view.to_string().contains("projection_url"));
                match invalidation {
                    "expiry" => {
                        app.native().ktv.candidate.as_mut().unwrap().deadline = Instant::now()
                    }
                    "epoch" => app.native().state_epoch = "new-host".into(),
                    "generation" => app.native().cast.room_generation += 1,
                    _ => unreachable!(),
                }
                assert_eq!(
                    host_snapshot(app.native())["authorization_link_available"],
                    false
                );
                assert!(host_candidate_connection(&mut app, (&request, "host-epoch")).is_err());
            }
        }
    }

    #[test]
    fn home_candidate_supports_lan_and_internet_host_handoff_without_place_code() {
        for internet in [false, true] {
            let mut app = setup();
            let id = if internet {
                secure(&mut app, "phone")
            } else {
                lan(&mut app, "phone", true).1
            };
            let raw = "http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=1234abcd-5678&name=%B2%E2%CA%D4";
            let request = staged_url(&mut app, &id, raw);
            assert_eq!(
                host_candidate_connection(&mut app, (&request, "host-epoch")).unwrap(),
                id
            );
            let state = app.native();
            assert_eq!(room_status(&state.cast, &state.ktv)["room_kind"], "home");
            let link = state
                .cast
                .room
                .as_ref()
                .unwrap()
                .authorization_url()
                .unwrap();
            assert!(!link.contains("place_code"));
            assert_eq!(Room::from_input(link).unwrap().room_kind(), Some("home"));
            begin_check(&mut app, &id, (&request, "host-epoch")).unwrap();
            assert_eq!(
                app.native().ktv.session.as_ref().unwrap().phase,
                Phase::Connecting
            );
            let diag = app.native().ktv.diagnostic_snapshot();
            assert_eq!(diag["phase"], "connecting");
            assert_eq!(diag["status"], "connecting");
            assert!(diag["remaining_seconds"].is_u64());
            assert_eq!(diag.as_object().unwrap().len(), 3);
        }
    }
    fn resumable(app: &mut AppState, token: &str, key: &str) -> (Identity, String) {
        let (identity, _) = lan(app, token, true);
        let id = open_lan_stream(app, &identity, key, 1).unwrap();
        // The page itself sends its key as the client header.
        let page = Identity {
            client: key.into(),
            ..identity
        };
        (page, id)
    }
    fn away_body(id: &str, key: &str, seq: u64) -> Value {
        json!({"connection_id":id,"client_id":key,"seq":seq})
    }
    #[test]
    fn background_stream_loss_keeps_the_session_and_the_same_page_rebinds() {
        let mut app = setup();
        let (page, id) = resumable(&mut app, "phone", "page-key-0001");
        let request = staged(&mut app, &id);
        let session_deadline = app.native().ktv.session.as_ref().unwrap().deadline;
        let candidate_deadline = app.native().ktv.candidate.as_ref().unwrap().deadline;
        assert_eq!(detach_lan(&mut app, &id), Some(AWAY_GRACE));
        refresh(&mut app);
        let view = host_snapshot(app.native());
        assert_eq!(view["session"]["status"], "authorization_pending");
        assert_eq!(view["session"]["remote_presence"], "away");
        assert!(view["session"]["end_reason"].is_null());
        assert!(
            view["devices"]
                .as_array()
                .unwrap()
                .iter()
                .all(|d| d["connection_id"] != id.as_str()),
            "an away page is not offered for new invitations"
        );
        // The Remote's own private frame keeps its original fields.
        let private = connection_frame(&mut app, &id);
        assert!(private["session"].get("remote_presence").is_none());
        assert!(private["session"].get("end_reason").is_none());
        // Another device token or another page key cannot take the presence.
        let (stranger, _) = lan(&mut app, "other", true);
        assert_ne!(
            open_lan_stream(&mut app, &stranger, "page-key-0001", 3).unwrap(),
            id
        );
        assert_ne!(
            open_lan_stream(&mut app, &page, "page-key-0002", 3).unwrap(),
            id
        );
        assert_eq!(
            open_lan_stream(&mut app, &page, "page-key-0001", 3).unwrap(),
            id
        );
        let view = host_snapshot(app.native());
        assert_eq!(view["session"]["remote_presence"], "connected");
        assert_eq!(view["candidate_owned"], true);
        validate_check(&mut app, &id, (&request, "host-epoch")).unwrap();
        // Rebinding never renews the grant.
        assert_eq!(
            app.native().ktv.session.as_ref().unwrap().deadline,
            session_deadline
        );
        assert_eq!(
            app.native().ktv.candidate.as_ref().unwrap().deadline,
            candidate_deadline
        );
        begin_check(&mut app, &id, (&request, "host-epoch")).unwrap();
    }
    #[test]
    fn overlapping_streams_only_go_away_after_the_last_one_ends() {
        let mut app = setup();
        let (page, id) = resumable(&mut app, "phone", "page-key-0001");
        staged(&mut app, &id);
        // A watchdog reconnect can open the new stream before the old one ends.
        assert_eq!(
            open_lan_stream(&mut app, &page, "page-key-0001", 1).unwrap(),
            id
        );
        assert_eq!(detach_lan(&mut app, &id), None);
        assert_eq!(app.native().ktv.presence_label(&id), "connected");
        assert_eq!(detach_lan(&mut app, &id), Some(AWAY_GRACE));
        assert_eq!(app.native().ktv.presence_label(&id), "away");
    }
    #[test]
    fn same_page_proof_is_required_for_commands_and_away_reports() {
        let mut app = setup();
        let (page, id) = resumable(&mut app, "phone", "page-key-0001");
        staged(&mut app, &id);
        detach_lan(&mut app, &id).unwrap();
        // Another tab of the same device (same cookie, its own key) knows the
        // connection ID but is not the page that owns it.
        let other_tab = Identity {
            client: "page-key-0002".into(),
            ..page.clone()
        };
        let owned = |app: &mut AppState, identity: &Identity, key: &str| {
            app.native()
                .ktv
                .connections
                .get(&id)
                .is_some_and(|p| same_page(p, identity, key))
        };
        assert!(owned(&mut app, &page, "page-key-0001"));
        assert!(!owned(&mut app, &other_tab, "page-key-0002"));
        assert!(
            !owned(&mut app, &page, ""),
            "a connection ID alone is not enough"
        );
        let (stranger, _) = lan(&mut app, "other", true);
        assert!(!owned(&mut app, &stranger, "page-key-0001"));
        for (identity, key) in [(&other_tab, "page-key-0002"), (&stranger, "page-key-0001")] {
            let mut body = away_body(&id, key, 9);
            body["leaving"] = json!(true);
            assert_eq!(
                report_away(&mut app, identity, &body).unwrap_err().code,
                "ktv_offline"
            );
        }
        assert!(app.native().ktv.connections.contains_key(&id));
        assert!(app.native().ktv.session.as_ref().unwrap().phase.active());
        // The owning page's own unload report retires the zero-stream presence.
        let mut body = away_body(&id, "page-key-0001", 2);
        body["leaving"] = json!(true);
        report_away(&mut app, &page, &body).unwrap();
        assert!(!app.native().ktv.connections.contains_key(&id));
        assert_eq!(
            app.native().ktv.session.as_ref().unwrap().phase,
            Phase::Disconnected
        );
    }
    #[test]
    fn late_away_reports_never_override_a_newer_foreground() {
        let mut app = setup();
        let (page, id) = resumable(&mut app, "phone", "page-key-0001");
        report_away(&mut app, &page, &away_body(&id, "page-key-0001", 2)).unwrap();
        assert_eq!(app.native().ktv.presence_label(&id), "away");
        assert_eq!(
            start(&mut app, &id, Phase::PendingRemote).unwrap_err().code,
            "ktv_offline",
            "a stale chooser cannot invite an away page"
        );
        mark_present(&mut app, &id, Some(2));
        assert_eq!(app.native().ktv.presence_label(&id), "away", "same epoch");
        mark_present(&mut app, &id, Some(3));
        assert_eq!(app.native().ktv.presence_label(&id), "connected");
        // The beacon from the earlier hide arrives late.
        report_away(&mut app, &page, &away_body(&id, "page-key-0001", 2)).unwrap();
        assert_eq!(app.native().ktv.presence_label(&id), "connected");
        start(&mut app, &id, Phase::PendingRemote).unwrap();
        // A stream reopened while still hidden keeps the newer hidden report;
        // one opened after the page returned clears it.
        report_away(&mut app, &page, &away_body(&id, "page-key-0001", 4)).unwrap();
        open_lan_stream(&mut app, &page, "page-key-0001", 4).unwrap();
        assert_eq!(app.native().ktv.presence_label(&id), "away");
        open_lan_stream(&mut app, &page, "page-key-0001", 5).unwrap();
        assert_eq!(app.native().ktv.presence_label(&id), "connected");
        // Hidden with a live stream never expires by itself.
        report_away(&mut app, &page, &away_body(&id, "page-key-0001", 6)).unwrap();
        refresh(&mut app);
        assert!(app.native().ktv.connections.contains_key(&id));
    }
    #[test]
    fn visibility_follows_the_newest_sequence_in_any_delivery_order() {
        let mut app = setup();
        let (page, id) = resumable(&mut app, "phone", "page-key-0001");
        staged(&mut app, &id);
        detach_lan(&mut app, &id).unwrap();
        // Still hidden: a background stream retry (seq 2) arrives before the
        // hide beacon of the same sequence. Both say hidden.
        open_lan_stream(&mut app, &page, "page-key-0001", 2).unwrap();
        assert_eq!(app.native().ktv.presence_label(&id), "away");
        report_away(&mut app, &page, &away_body(&id, "page-key-0001", 2)).unwrap();
        assert_eq!(app.native().ktv.presence_label(&id), "away");
        // The page returns (3): a foreground stream marks it present even if
        // its first status read failed and never arrived.
        open_lan_stream(&mut app, &page, "page-key-0001", 3).unwrap();
        assert_eq!(app.native().ktv.presence_label(&id), "connected");
        // Late reports from older epochs, and requests without a sequence,
        // change nothing.
        report_away(&mut app, &page, &away_body(&id, "page-key-0001", 2)).unwrap();
        mark_present(&mut app, &id, Some(2));
        mark_present(&mut app, &id, None);
        assert_eq!(app.native().ktv.presence_label(&id), "connected");
        // A newer hide wins over an older foreground stream reopened later.
        report_away(&mut app, &page, &away_body(&id, "page-key-0001", 4)).unwrap();
        open_lan_stream(&mut app, &page, "page-key-0001", 3).unwrap();
        assert_eq!(app.native().ktv.presence_label(&id), "away");
        mark_present(&mut app, &id, Some(5));
        assert_eq!(app.native().ktv.presence_label(&id), "connected");
    }
    #[test]
    fn a_returning_page_learns_why_its_away_record_ended() {
        for cause in ["timeout", "host_cancel", "other_tab"] {
            let mut app = setup();
            let (page, id) = resumable(&mut app, "phone", "page-key-0001");
            staged(&mut app, &id);
            detach_lan(&mut app, &id).unwrap();
            match cause {
                "timeout" | "other_tab" => {
                    app.native()
                        .ktv
                        .connections
                        .get_mut(&id)
                        .unwrap()
                        .away_deadline = Some(Instant::now() - Duration::from_secs(1));
                }
                _ => {
                    let request = app.native().ktv.session.as_ref().unwrap().id.clone();
                    permission(&mut app, &id, (&request, "host-epoch")).unwrap();
                    retire(&mut app, Phase::Canceled);
                }
            }
            refresh(&mut app);
            assert!(!app.native().ktv.connections.contains_key(&id));
            let asker = if cause == "other_tab" {
                Identity {
                    client: "page-key-0002".into(),
                    ..page.clone()
                }
            } else {
                page.clone()
            };
            let code = ended_error(&mut app, &id, &asker).code;
            let expected = match cause {
                "timeout" => "ktv_away_expired",
                "host_cancel" => "ktv_host_cancelled",
                _ => "ktv_offline",
            };
            assert_eq!(code, expected, "{cause}");
            let session = app.native().ktv.session.as_ref().unwrap();
            if cause == "host_cancel" {
                assert_eq!(session.phase, Phase::Canceled);
                assert_eq!(session.end_reason, None);
            } else {
                assert_eq!(session.end_reason, Some("remote_away_timeout"));
            }
        }
    }
    #[test]
    fn only_an_active_assistance_keeps_an_away_presence() {
        let mut app = setup();
        let (identity, _) = lan(&mut app, "phone", true);
        // Closed pages without assistance never occupy the shared table.
        for n in 0..MAX_CONNECTIONS * 2 {
            let key = format!("page-key-{n:04}");
            let id = open_lan_stream(&mut app, &identity, &key, 1).unwrap();
            assert_eq!(detach_lan(&mut app, &id), None);
            assert!(!app.native().ktv.connections.contains_key(&id));
        }
        let (page, id) = resumable(&mut app, "phone-2", "page-key-active");
        staged(&mut app, &id);
        assert_eq!(detach_lan(&mut app, &id), Some(AWAY_GRACE));
        // One pending expiry check at a time, however often the page drops.
        open_lan_stream(&mut app, &page, "page-key-active", 3).unwrap();
        assert_eq!(detach_lan(&mut app, &id), None);
        assert!(app.native().ktv.away_timer);
        let next = away_tick(&mut app).unwrap();
        assert!(next <= AWAY_GRACE && app.native().ktv.away_timer);
        // When the Host ends the session, the away record is released at once.
        let request = app.native().ktv.session.as_ref().unwrap().id.clone();
        permission(&mut app, &id, (&request, "host-epoch")).unwrap();
        retire(&mut app, Phase::Canceled);
        assert_eq!(away_tick(&mut app), None);
        assert!(!app.native().ktv.connections.contains_key(&id));
        assert!(!app.native().ktv.away_timer);
    }
    #[test]
    fn away_grace_expiry_disconnects_with_a_reason_and_revokes_lan_staging() {
        let mut app = setup();
        let (page, id) = resumable(&mut app, "phone", "page-key-0001");
        let request = staged(&mut app, &id);
        detach_lan(&mut app, &id).unwrap();
        app.native()
            .ktv
            .connections
            .get_mut(&id)
            .unwrap()
            .away_deadline = Some(Instant::now() - Duration::from_secs(1));
        // Admission cleans up first: the expired presence cannot be revived.
        let fresh = open_lan_stream(&mut app, &page, "page-key-0001", 2).unwrap();
        assert_ne!(fresh, id);
        let session = app.native().ktv.session.as_ref().unwrap();
        assert_eq!(session.phase, Phase::Disconnected);
        assert_eq!(session.end_reason, Some("remote_away_timeout"));
        assert_eq!(
            host_snapshot(app.native())["session"]["end_reason"],
            "remote_away_timeout"
        );
        assert!(app.native().ktv.candidate.is_none());
        assert!(app.native().cast.room.is_none());
        assert!(validate_check(&mut app, &id, (&request, "host-epoch")).is_err());
        assert!(connection_frame(&mut app, &fresh)["session"].is_null());
    }
    #[test]
    fn unresumable_streams_and_internet_sessions_keep_their_rules() {
        let mut app = setup();
        let (_, id) = lan(&mut app, "phone", true);
        start(&mut app, &id, Phase::PendingHost).unwrap();
        assert_eq!(detach_lan(&mut app, &id), None);
        let session = app.native().ktv.session.as_ref().unwrap();
        assert_eq!(session.phase, Phase::Disconnected);
        assert_eq!(session.end_reason, None);
        // Older Internet clients still disconnect immediately without a key.
        let internet = secure(&mut app, "internet-phone");
        start(&mut app, &internet, Phase::PendingHost).unwrap();
        let view = host_snapshot(app.native());
        assert_eq!(view["session"]["remote_presence"], "connected");
        assert!(view["session"].get("end_reason").is_none());
        assert!(!valid_resume_key("short"));
        assert!(!valid_resume_key("page key with spaces"));
        assert!(valid_resume_key("123e4567-e89b-42d3-a456-426614174000"));
    }
    #[test]
    fn same_device_tabs_and_same_username_have_distinct_targeted_presence() {
        let mut app = setup();
        let (identity, first) = lan(&mut app, "first", true);
        let second = open_lan(&mut app, &identity).unwrap();
        let (_, third) = lan(&mut app, "third", true);
        let (_, unregistered) = lan(&mut app, "unregistered", false);
        assert_ne!(first, second);
        assert_ne!(second, third);
        assert_eq!(
            app.native().ktv.host_snapshot()["devices"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert!(start(&mut app, &unregistered, Phase::PendingRemote).is_err());
        let target = second.clone();
        start(&mut app, &target, Phase::PendingRemote).unwrap();
        assert_eq!(
            connection_frame(&mut app, &target)["session"]["status"],
            "pending"
        );
        assert!(connection_frame(&mut app, &third)["session"].is_null());
        assert_eq!(
            connection_frame(&mut app, &second)["capabilities"]["scan"],
            true
        );
        assert!(connection_frame(&mut app, &first)["session"].is_null());
        assert!(connection_frame(&mut app, &third)["session"].is_null());
        let public = app.native_snapshot(false).unwrap().to_string();
        assert!(!public.contains(&app.native().ktv.session.as_ref().unwrap().id));
        assert!(!public.contains("connection_id"));
        assert!(!public.contains("ktv_assistance"));
        close(&mut app, &first);
        assert_eq!(
            app.native().ktv.session.as_ref().unwrap().phase,
            Phase::PendingRemote
        );
        close(&mut app, &target);
        assert_eq!(
            app.native().ktv.session.as_ref().unwrap().phase,
            Phase::Disconnected
        );
    }
    #[test]
    fn lan_permission_is_independent_of_confidentiality_and_disconnect_discards_candidate() {
        let mut app = setup();
        let (_, id) = lan(&mut app, "phone", true);
        let (_, stranger) = lan(&mut app, "other", true);
        let (_, guest) = lan(&mut app, "guest", false);
        let view = connection_frame(&mut app, &id);
        assert_eq!(view["confidential"], false);
        assert_eq!(view["capabilities"]["scan"], true);
        assert_eq!(view["capabilities"]["submit"], true);
        assert_eq!(view["capabilities"]["resume"], false);
        assert_eq!(
            connection_frame(&mut app, &guest)["capabilities"]["scan"],
            false
        );
        start(&mut app, &id, Phase::PendingHost).unwrap();
        let request = app.native().ktv.session.as_ref().unwrap().id.clone();
        assert!(
            stage_candidate(
                &mut app,
                &id,
                (&request, "host-epoch"),
                "http://192.168.1.8/a.xml"
            )
            .is_err()
        );
        assert!(accept(&mut app, &stranger, (&request, "host-epoch")).is_err());
        retire(&mut app, Phase::Canceled);
        let request = staged(&mut app, &id);
        assert!(validate_check(&mut app, &stranger, (&request, "host-epoch")).is_err());
        app.native().ktv.session.as_mut().unwrap().deadline = Instant::now();
        assert!(validate_check(&mut app, &id, (&request, "host-epoch")).is_err());
        assert!(app.native().cast.room.is_none());
        staged(&mut app, &id);
        close(&mut app, &id);
        assert!(app.native().ktv.candidate.is_none());
        assert!(app.native().cast.room.is_none());
        assert_eq!(
            app.native().ktv.session.as_ref().unwrap().phase,
            Phase::Disconnected
        );
        assert!(request_resume(&mut app, &stranger).is_err());
    }
    #[test]
    fn connected_receiver_closes_new_scan_grants_until_host_disconnects() {
        let mut app = setup();
        let (_, lan_id) = lan(&mut app, "phone", true);
        let internet_id = secure(&mut app, "internet-phone");
        let room = Room::from_input("http://192.168.1.8/description.xml").unwrap();
        app.native().cast.connected = true;
        app.native().cast.room = Some(room);
        for id in [&lan_id, &internet_id] {
            let view = connection_frame(&mut app, id);
            assert_eq!(view["room"]["connected"], true);
            assert_eq!(view["capabilities"]["scan"], false);
            assert_eq!(view["capabilities"]["submit"], false);
            assert_eq!(view["capabilities"]["resume"], false);
            assert_eq!(
                start(&mut app, id, Phase::PendingHost).unwrap_err().code,
                "ktv_receiver_connected"
            );
            assert_eq!(
                start(&mut app, id, Phase::PendingRemote).unwrap_err().code,
                "ktv_receiver_connected"
            );
        }
        app.native().cast.connected = false;
        for id in [&lan_id, &internet_id] {
            assert_eq!(connection_frame(&mut app, id)["capabilities"]["scan"], true);
        }
        start(&mut app, &lan_id, Phase::PendingHost).unwrap();
    }
    #[test]
    fn acceptance_is_one_time_and_has_a_separate_bounded_session_deadline() {
        let mut app = setup();
        let id = secure(&mut app, "phone");
        start(&mut app, &id, Phase::PendingRemote).unwrap();
        let request = app.native().ktv.session.as_ref().unwrap().id.clone();
        assert!(
            app.native().ktv.session.as_ref().unwrap().deadline <= Instant::now() + INVITATION_TTL
        );
        assert!(start(&mut app, &id, Phase::PendingRemote).is_err());
        assert!(accept(&mut app, &id, (&request, "another-host")).is_err());
        accept(&mut app, &id, (&request, "host-epoch")).unwrap();
        assert!(
            app.native().ktv.session.as_ref().unwrap().deadline
                > Instant::now() + Duration::from_secs(290)
        );
        assert!(accept(&mut app, &id, (&request, "host-epoch")).is_err());
        app.native().ktv.session.as_mut().unwrap().deadline =
            Instant::now() - Duration::from_secs(1);
        assert!(permission(&mut app, &id, (&request, "host-epoch")).is_err());
        assert_eq!(
            app.native().ktv.session.as_ref().unwrap().phase,
            Phase::Expired
        );
        // A failed/waiting TV output can still own playback after connection
        // loss. Accepting an invitation must request explicit Host replacement.
        app.native().cast.owns_playback = true;
        start(&mut app, &id, Phase::PendingRemote).unwrap();
        let request = app.native().ktv.session.as_ref().unwrap().id.clone();
        accept(&mut app, &id, (&request, "host-epoch")).unwrap();
        assert_eq!(
            app.native().ktv.session.as_ref().unwrap().phase,
            Phase::PendingHost
        );
        assert!(validate_check(&mut app, &id, (&request, "host-epoch")).is_err());
    }
    #[test]
    fn canceled_network_work_holds_io_lease_until_rollback_and_never_clears_a_new_host_lease() {
        let mut app = setup();
        let id = secure(&mut app, "phone");
        let request = staged(&mut app, &id);
        begin_check(&mut app, &id, (&request, "host-epoch")).unwrap();
        app.native().cast.room_generation += 1;
        app.native().cast.room_busy = true;
        let g = app.native().cast.room_generation;
        app.native().ktv.connecting = Some((g, "host-epoch".into()));
        let cancel = crate::dlna::CancellationToken::new();
        app.native().cast.connection_cancel = Some(cancel.clone());
        retire(&mut app, Phase::Canceled);
        assert!(
            cancel.is_cancelled(),
            "retiring the grant cancels its T9 registration"
        );
        assert!(app.native().ktv.candidate.is_none());
        assert!(app.native().cast.room.is_none());
        assert!(check_current(&mut app, &id, (&request, "host-epoch")).is_err());
        assert!(
            app.native().cast.room_busy,
            "no new receiver registration may race the retired rollback"
        );
        release_io(&mut app, g, "other-epoch");
        assert!(app.native().cast.room_busy);
        release_io(&mut app, g, "host-epoch");
        assert!(!app.native().cast.room_busy);
        assert!(!app.native().cast.connected);
    }
    #[test]
    fn room_generation_change_or_restart_revokes_the_old_permission() {
        let mut app = setup();
        let id = secure(&mut app, "phone");
        let request = staged(&mut app, &id);
        app.native().cast.room_generation += 1;
        app.native().cast.room = Some(Room::dlna("http://192.168.1.9/new.xml").unwrap());
        refresh(&mut app);
        assert!(app.native().ktv.candidate.is_none());
        assert_eq!(
            app.native()
                .cast
                .room
                .as_ref()
                .unwrap()
                .description
                .as_str(),
            "http://192.168.1.9/new.xml"
        );
        assert_eq!(
            app.native().ktv.session.as_ref().unwrap().phase,
            Phase::Canceled
        );
        let mut restarted = setup();
        let replacement = secure(&mut restarted, "phone");
        assert_ne!(id, replacement);
        assert!(permission(&mut restarted, &id, (&request, "host-epoch")).is_err());
        let state = restarted.native();
        assert_eq!(
            room_status(&state.cast, &state.ktv)["status"],
            "disconnected"
        );
    }
    #[test]
    fn internet_presence_requires_identity_and_excludes_viewers_and_retired_epochs() {
        let mut app = setup();
        for (peer, profile) in [
            ("one", bilikara_rust::RemoteProfile::Controller),
            ("two", bilikara_rust::RemoteProfile::Controller),
            ("viewer", bilikara_rust::RemoteProfile::Viewer),
        ] {
            app.native_execute(AppStateRequest::OpenInternetRemotePeer {
                schema_version: 1,
                peer_id: peer.into(),
                epoch: "abcdefghijklmnopqrstuv".into(),
                profile,
            })
            .unwrap();
            if peer != "viewer" {
                app.native_execute(AppStateRequest::DispatchInternetRemoteMessage{schema_version:1,peer_id:peer.into(),lane:bilikara_rust::RemoteLane::Control,message:json!({"v":1,"lane":"control","epoch":"abcdefghijklmnopqrstuv","seq":1,"id":"123e4567-e89b-42d3-a456-426614174000","kind":"session.set_identity","body":{"name":"Alice"}}).to_string(),reset_av_delay:false,now:3.0}).unwrap();
            }
        }
        refresh(&mut app);
        let devices = app.native().ktv.host_snapshot()["devices"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(devices.len(), 2);
        assert!(
            devices
                .iter()
                .all(|p| p["name"] == "Alice" && p["transport"] == "internet")
        );
        let one = bind_internet(&mut app, "one").unwrap();
        start(&mut app, &one, Phase::Accepted).unwrap();
        app.native_execute(AppStateRequest::CloseInternetRemotePeer {
            schema_version: 1,
            peer_id: "one".into(),
        })
        .unwrap();
        refresh(&mut app);
        assert_eq!(
            app.native().ktv.session.as_ref().unwrap().phase,
            Phase::Disconnected
        );
        assert!(bind_internet(&mut app, "one").is_err());
        assert!(bind_internet(&mut app, "two").is_ok());
        assert!(bind_internet(&mut app, "viewer").is_err());
    }
    #[test]
    fn connection_table_is_bounded_and_shared_status_never_projects_room_urls_or_tokens() {
        let mut app = setup();
        let (identity, _) = lan(&mut app, "phone", true);
        for _ in 1..MAX_CONNECTIONS {
            open_lan(&mut app, &identity).unwrap();
        }
        assert_eq!(
            open_lan(&mut app, &identity).unwrap_err().code,
            "ktv_connection_limit"
        );
        let inner = "https://conn.dolphinstar.cn/Remote?url=http%3A%2F%2F192.168.1.8&token=private-credential&name=Private";
        let raw = format!(
            "https://wx.chunk.cn/projection/login?place_code=fixture&projection_url={}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(inner)
        );
        app.native().cast.room = Some(Room::parse(&raw).unwrap());
        let public = app.native_snapshot(false).unwrap().to_string();
        for private in [
            "wx.chunk.cn",
            "projection_url",
            "private-credential",
            "192.168.1.8",
            "Private",
        ] {
            assert!(!public.contains(private));
        }
        let state = app.native();
        assert_eq!(
            room_status(&state.cast, &state.ktv)["status"],
            "authorization_pending"
        );
    }
    #[test]
    fn canceled_candidate_cannot_be_inherited_by_a_same_user_tab_or_fresh_scan_grant() {
        let mut app = setup();
        let a = secure(&mut app, "tab-a");
        let b = secure(&mut app, "tab-b");
        let original = staged(&mut app, &a);
        let room_generation = app.native().cast.room_generation;
        let candidate = app.native().ktv.candidate.as_ref().unwrap();
        assert_eq!(candidate.origin.request, original);
        assert_eq!(candidate.origin.connection, a);
        assert_eq!(candidate.origin.host_epoch, "host-epoch");
        assert_eq!(candidate.origin.room_generation, room_generation);
        assert!(validate_check(&mut app, &b, (&original, "host-epoch")).is_err());
        retire(&mut app, Phase::Canceled);
        assert!(app.native().cast.room.is_none());
        assert!(app.native().ktv.candidate.is_none());
        start(&mut app, &b, Phase::PendingRemote).unwrap();
        let next = app.native().ktv.session.as_ref().unwrap().id.clone();
        accept(&mut app, &b, (&next, "host-epoch")).unwrap();
        assert_eq!(
            validate_check(&mut app, &b, (&next, "host-epoch"))
                .unwrap_err()
                .code,
            "ktv_scan_required"
        );
        assert!(request_resume(&mut app, &b).is_err());
    }
    #[test]
    fn disconnected_candidate_requires_separate_host_resume_and_never_extends_its_deadline() {
        let mut app = setup();
        let a = secure(&mut app, "tab-a");
        let b = secure(&mut app, "tab-b");
        let original = staged(&mut app, &a);
        let deadline = app.native().ktv.candidate.as_ref().unwrap().deadline;
        retire(&mut app, Phase::Disconnected);
        assert!(app.native().ktv.candidate.as_ref().unwrap().recoverable);
        assert!(validate_check(&mut app, &a, (&original, "host-epoch")).is_err());
        assert_eq!(
            connection_frame(&mut app, &b)["room"]["status"],
            "disconnected"
        );
        assert_eq!(connection_frame(&mut app, &b)["candidate_owned"], false);
        request_resume(&mut app, &b).unwrap();
        let next = app.native().ktv.session.as_ref().unwrap().id.clone();
        assert!(validate_check(&mut app, &b, (&next, "host-epoch")).is_err());
        approve_resume(&mut app, (&next, "host-epoch")).unwrap();
        validate_check(&mut app, &b, (&next, "host-epoch")).unwrap();
        let candidate = app.native().ktv.candidate.as_ref().unwrap();
        assert_eq!(candidate.origin.request, original);
        assert_eq!(candidate.origin.connection, a);
        assert_eq!(candidate.binding.connection, b);
        assert_eq!(candidate.binding.request, next);
        assert_eq!(candidate.deadline, deadline);
        assert!(app.native().ktv.session.as_ref().unwrap().deadline <= deadline);
    }
    #[test]
    fn candidate_expiry_and_generation_change_clear_only_the_owned_staged_room() {
        let mut app = setup();
        let id = secure(&mut app, "phone");
        staged(&mut app, &id);
        app.native().ktv.candidate.as_mut().unwrap().deadline =
            Instant::now() - Duration::from_secs(1);
        refresh(&mut app);
        assert!(app.native().cast.room.is_none());
        assert!(app.native().ktv.candidate.is_none());
        assert_eq!(
            app.native().ktv.session.as_ref().unwrap().phase,
            Phase::Expired
        );
        staged(&mut app, &id);
        retire(&mut app, Phase::Disconnected);
        request_resume(&mut app, &id).unwrap();
        let request = app.native().ktv.session.as_ref().unwrap().id.clone();
        app.native().cast.room_generation += 1;
        app.native().cast.room = Some(Room::dlna("http://192.168.1.9/host-owned.xml").unwrap());
        refresh(&mut app);
        assert!(approve_resume(&mut app, (&request, "host-epoch")).is_err());
        assert_eq!(
            app.native()
                .cast
                .room
                .as_ref()
                .unwrap()
                .description
                .as_str(),
            "http://192.168.1.9/host-owned.xml"
        );
    }
    fn purek_qr() -> String {
        let mut inner = Url::parse("https://conn.dolphinstar.cn/Remote").unwrap();
        inner.query_pairs_mut().extend_pairs([
            ("url", "http://192.168.1.8"),
            ("token", "synthetic-retain-token"),
            ("name", "Fixture room"),
        ]);
        let mut official = Url::parse("https://wx.chunk.cn/projection/login").unwrap();
        official
            .query_pairs_mut()
            .append_pair("place_code", "fixture");
        official.query_pairs_mut().append_pair(
            "projection_url",
            &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(inner.as_str()),
        );
        official.to_string()
    }
    // v0.9 P1 (requirement 4.8): retaining the room for the device self-test
    // must never retain a Remote's staged, unchecked Pure K credential.
    #[test]
    fn retain_room_disconnect_releases_a_remote_staged_credential_with_its_candidate() {
        for internet in [false, true] {
            for phase in ["staged", "checking", "check-failed"] {
                let mut app = setup();
                let id = if internet {
                    secure(&mut app, "phone")
                } else {
                    lan(&mut app, "phone", true).1
                };
                let request = staged_url(&mut app, &id, &purek_qr());
                assert!(
                    app.native()
                        .cast
                        .room
                        .as_ref()
                        .unwrap()
                        .authorization
                        .is_some()
                );
                // Mirror purek::assisted_connect: the check takes the next room
                // generation and owns the receiver I/O under the same lock.
                let mut cancel = None;
                if phase != "staged" {
                    begin_check(&mut app, &id, (&request, "host-epoch")).unwrap();
                    app.native().cast.room_generation += 1;
                    app.native().cast.room_busy = true;
                    let g = app.native().cast.room_generation;
                    app.native().ktv.connecting = Some((g, "host-epoch".into()));
                    let token = crate::dlna::CancellationToken::new();
                    app.native().cast.connection_cancel = Some(token.clone());
                    cancel = Some(token);
                    if phase == "check-failed" {
                        app.native().cast.room_error = Some("purek_authorization".into());
                        checked(&mut app, &id, false, Some("purek_authorization".into()));
                        release_io(&mut app, g, "host-epoch");
                    }
                }
                // The Host starts a device self-test while the Remote's
                // credential is still staged.
                crate::native_host::cast_session::disconnect_room(app.native(), true);
                assert!(
                    app.native().cast.room.is_none(),
                    "{internet} {phase}: no orphaned credential"
                );
                assert!(
                    app.native().ktv.candidate.is_none(),
                    "{internet} {phase}: candidate released"
                );
                if phase == "checking" {
                    assert!(
                        cancel.as_ref().is_some_and(|c| c.is_cancelled()),
                        "{internet} {phase}: the in-flight check is canceled"
                    );
                }
                // The stale assistance session cannot keep control and the
                // Remote must scan again before any new staging.
                refresh(&mut app);
                let session = app.native().ktv.session.as_ref().unwrap();
                assert!(
                    !session.phase.active()
                        || session.room_generation == app.native().cast.room_generation
                );
                assert!(host_candidate_connection(&mut app, (&request, "host-epoch")).is_err());
                assert!(begin_check(&mut app, &id, (&request, "host-epoch")).is_err());
            }
        }
    }
    #[test]
    fn retain_room_keeps_host_prepared_or_adopted_credentials_only() {
        let mut app = setup();
        // Host-prepared room (no assistance candidate): kept for the self-test.
        app.native().cast.room = Some(Room::parse(&purek_qr()).unwrap());
        crate::native_host::cast_session::disconnect_room(app.native(), true);
        assert!(app.native().cast.room.is_some());
        // Without retain_room every room is forgotten.
        crate::native_host::cast_session::disconnect_room(app.native(), false);
        assert!(app.native().cast.room.is_none());
        // A recovery record for a disconnected Remote is a staged credential
        // as well; retaining the room releases it rather than adopting it.
        let id = secure(&mut app, "phone");
        staged_url(&mut app, &id, &purek_qr());
        retire(&mut app, Phase::Disconnected);
        assert!(
            app.native()
                .ktv
                .candidate
                .as_ref()
                .is_some_and(|c| c.recoverable)
        );
        crate::native_host::cast_session::disconnect_room(app.native(), true);
        assert!(app.native().cast.room.is_none());
        assert!(app.native().ktv.candidate.is_none());
        assert!(request_resume(&mut app, &id).is_ok() || app.native().ktv.candidate.is_none());
    }

    #[test]
    fn retain_room_disconnect_releases_an_expired_candidate_before_refresh() {
        for source in ["lan", "internet", "recovery"] {
            let mut app = setup();
            let id = if source == "lan" {
                lan(&mut app, "phone", true).1
            } else {
                secure(&mut app, "phone")
            };
            let request = staged_url(&mut app, &id, &purek_qr());
            if source == "recovery" {
                retire(&mut app, Phase::Disconnected);
            }
            app.native().ktv.candidate.as_mut().unwrap().deadline =
                Instant::now() - Duration::from_secs(1);
            // No refresh between expiry and disconnect: the credential still
            // belongs to this candidate even though its grant is no longer live.
            crate::native_host::cast_session::disconnect_room(app.native(), true);
            assert!(
                app.native().cast.room.is_none(),
                "{source}: expired credential retained"
            );
            assert!(
                app.native().ktv.candidate.is_none(),
                "{source}: expired candidate retained"
            );
            refresh(&mut app);
            assert!(host_candidate_connection(&mut app, (&request, "host-epoch")).is_err());
            assert!(begin_check(&mut app, &id, (&request, "host-epoch")).is_err());
        }
    }

    #[test]
    fn retain_room_disconnect_preserves_a_new_host_room_after_candidate_expiry() {
        for internet in [false, true] {
            let mut app = setup();
            let id = if internet {
                secure(&mut app, "phone")
            } else {
                lan(&mut app, "phone", true).1
            };
            let request = staged_url(&mut app, &id, &purek_qr());
            app.native().ktv.candidate.as_mut().unwrap().deadline =
                Instant::now() - Duration::from_secs(1);
            // Host preparation replaces the room in a newer generation. Use
            // identical credentials to prove ownership is not URL equality.
            app.native().cast.room_generation += 1;
            app.native().cast.room = Some(Room::parse(&purek_qr()).unwrap());
            let host_generation = app.native().cast.room_generation;
            crate::native_host::cast_session::disconnect_room(app.native(), true);
            assert_eq!(app.native().cast.room_generation, host_generation + 1);
            assert!(
                app.native()
                    .cast
                    .room
                    .as_ref()
                    .unwrap()
                    .authorization
                    .is_some()
            );
            refresh(&mut app);
            assert!(app.native().ktv.candidate.is_none());
            assert!(
                app.native()
                    .cast
                    .room
                    .as_ref()
                    .unwrap()
                    .authorization
                    .is_some()
            );
            assert!(host_candidate_connection(&mut app, (&request, "host-epoch")).is_err());
        }
    }

    #[test]
    fn explicit_retry_clears_the_old_failure_without_replacing_candidate_ownership() {
        let mut app = setup();
        let id = secure(&mut app, "phone");
        let request = staged(&mut app, &id);
        let deadline = app.native().ktv.candidate.as_ref().unwrap().deadline;
        begin_check(&mut app, &id, (&request, "host-epoch")).unwrap();
        let state = app.native();
        state.cast.room_generation += 1;
        state.cast.room_error = Some("purek_authorization".into());
        checked(&mut app, &id, false, Some("purek_authorization".into()));
        assert!(app.native().ktv.session.as_ref().unwrap().error.is_some());
        begin_check(&mut app, &id, (&request, "host-epoch")).unwrap();
        let state = app.native();
        assert_eq!(state.ktv.session.as_ref().unwrap().phase, Phase::Connecting);
        assert!(state.ktv.session.as_ref().unwrap().error.is_none());
        assert!(state.cast.room_error.is_none());
        let candidate = state.ktv.candidate.as_ref().unwrap();
        assert_eq!(candidate.binding.connection, id);
        assert_eq!(candidate.binding.request, request);
        assert_eq!(candidate.deadline, deadline);
    }
}
