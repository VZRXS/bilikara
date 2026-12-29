// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Host network snapshots and change notifications. All collectors run outside AppState.
use super::host_network_store::{HostNetworkFile, Port, Settings};
use super::*;
use crate::app_state::native_session::NativeSession;
use serde::Serialize;
use std::sync::{Mutex, OnceLock, Weak, mpsc};
use std::time::Instant;
use tokio::sync::watch;
mod facts;
#[cfg(test)]
mod tests;
use facts::{Fingerprint, Observation};

const POLL: Duration = Duration::from_secs(5);
const COALESCE: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RefreshReason {
    #[default]
    Startup,
    Manual,
    Poll,
    AndroidCallback,
    WindowsNotify,
    Switch,
    /// Back from the background: addresses may have changed meanwhile.
    Resume,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NetworkChange {
    pub generation: u64,
    pub lan_available: bool,
    pub last_reason: RefreshReason,
}

#[derive(Default)]
pub(crate) struct State {
    pub(super) wifi: network_switch::State,
    change: NetworkChange,
    pub(super) port: Port,
    pub(super) preferences: HostNetworkFile,
    fingerprint: Option<Fingerprint>,
    facts: Value,
}
impl State {
    pub(super) fn lan_available(&self) -> bool {
        self.change.lan_available
    }
    pub(super) fn generation(&self) -> u64 {
        self.change.generation
    }
    pub(super) fn change(&self) -> NetworkChange {
        self.change
    }
    pub(crate) fn snapshot(&self) -> Value {
        json!({
            "generation": self.change.generation,
            "lan_available": self.change.lan_available,
            "last_reason": self.change.last_reason,
            "port": self.port,
            "settings": {"auto_switch_same_ssid": self.preferences.auto_switch_same_ssid},
            "switch_capability": self.wifi.capability,
            "same_ssid": self.wifi.same_ssid(Instant::now()),
            "switch": self.wifi.progress(Instant::now())
        })
    }
    pub(super) fn diagnostics(&self) -> Value {
        json!({
            "generation": self.change.generation,
            "lan_available": self.change.lan_available,
            "last_reason": self.change.last_reason,
            "port_status": self.port.status,
            "network_facts": self.facts,
            "discovery_outcome": null,
            "switch_result": self.wifi.last_result
        })
    }
}

#[derive(Default)]
pub(super) struct Control {
    pub(super) listener: Arc<listener::Health>,
    pub(super) lifecycle: lifecycle::Log,
    pub(super) continued: cast_session::continued::Continued,
    #[cfg(any(target_os = "ios", test))]
    pub(super) background: native_output::background::Background,
    salt: String,
    refresh: Mutex<()>,
    settings: Mutex<()>,
    ready: AtomicBool,
    signal: OnceLock<MonitorSignal>,
    changes: watch::Sender<NetworkChange>,
}

struct MonitorSignal {
    sender: mpsc::SyncSender<RefreshReason>,
    worker: Weak<()>,
}

impl HostContext {
    #[cfg(test)]
    pub(super) fn test_android_network(&self, lan_available: bool) {
        let change = with_app(|app| {
            let change = &mut app.native().network.change;
            change.generation += 1;
            change.lan_available = lan_available;
            change.last_reason = RefreshReason::AndroidCallback;
            Ok(*change)
        })
        .unwrap();
        self.network.changes.send_replace(change);
    }

    pub(super) fn subscribe_network(&self) -> watch::Receiver<NetworkChange> {
        self.network.changes.subscribe()
    }
}

impl Control {
    pub(super) fn new() -> Result<Self, ApiError> {
        Ok(Self {
            salt: token()?,
            ..Self::default()
        })
    }
    pub(super) fn wake(&self, reason: RefreshReason) {
        if let Some(signal) = self.signal.get() {
            let _ = signal.sender.try_send(reason);
        }
    }
    fn check_ready(&self, stopped: bool) -> Result<(), ApiError> {
        if self.ready.load(Ordering::Acquire)
            && !stopped
            && self
                .signal
                .get()
                .is_some_and(|signal| signal.worker.strong_count() > 0)
        {
            Ok(())
        } else {
            Err(unavailable())
        }
    }
    fn enter_refresh(
        &self,
        reason: RefreshReason,
    ) -> Result<std::sync::MutexGuard<'_, ()>, ApiError> {
        if reason == RefreshReason::Manual {
            match self.refresh.try_lock() {
                Ok(guard) => Ok(guard),
                Err(std::sync::TryLockError::Poisoned(p)) => Ok(p.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => Err(ApiError::new(
                    409,
                    "network_refresh_busy",
                    "网络刷新正在进行",
                )),
            }
        } else {
            Ok(self.refresh.lock().unwrap_or_else(|p| p.into_inner()))
        }
    }
}

fn unavailable() -> ApiError {
    ApiError::new(503, "network_unavailable", "Host 网络监测不可用")
}
static ACTIVE: Mutex<Weak<HostContext>> = Mutex::new(Weak::new());

/// Android adapter callback. All ConnectivityManager event kinds invalidate the same facts.
pub fn network_changed(_kind: i32) {
    signal_platform(RefreshReason::AndroidCallback);
}
/// Windows adapter callback. Never enumerate adapters or render QR on the callback thread.
pub fn windows_network_changed() {
    signal_platform(RefreshReason::WindowsNotify);
}
fn signal_platform(reason: RefreshReason) {
    if let Some(ctx) = ACTIVE.lock().unwrap_or_else(|p| p.into_inner()).upgrade()
        && ctx
            .network
            .check_ready(ctx.stop.load(Ordering::Acquire))
            .is_ok()
    {
        ctx.network.wake(reason);
    }
}

pub(super) fn ready(context: &Arc<HostContext>) {
    let file = with_app(|app| {
        let state = &mut app.native().network;
        Ok(state
            .preferences
            .remember(state.port)
            .then(|| state.preferences.clone()))
    });
    if let Ok(Some(file)) = file
        && file.save(&context.directory).is_err()
    {
        eprintln!("[host-network] could not save listener preferences");
    }
    *ACTIVE.lock().unwrap_or_else(|p| p.into_inner()) = Arc::downgrade(context);
    context.network.lifecycle.recall(&context.directory);
    context.network.ready.store(true, Ordering::Release);
}

// Fixed window from the first event: a callback storm cannot postpone refresh indefinitely.
fn wait_reason(
    rx: &mpsc::Receiver<RefreshReason>,
    poll: Duration,
    window: Duration,
) -> Option<RefreshReason> {
    match rx.recv_timeout(poll) {
        Err(mpsc::RecvTimeoutError::Timeout) => Some(RefreshReason::Poll),
        Err(mpsc::RecvTimeoutError::Disconnected) => None,
        Ok(first) => {
            let end = Instant::now() + window;
            while Instant::now() < end {
                if rx
                    .recv_timeout(end.saturating_duration_since(Instant::now()))
                    .is_err()
                {
                    break;
                }
            }
            Some(first)
        }
    }
}

pub(super) fn start_monitor(context: &Arc<HostContext>) -> Result<(), ApiError> {
    let (tx, rx) = mpsc::sync_channel(1);
    let lifetime = Arc::new(());
    context
        .network
        .signal
        .set(MonitorSignal {
            sender: tx,
            worker: Arc::downgrade(&lifetime),
        })
        .map_err(|_| unavailable())?;
    let ctx = context.clone();
    context
        .spawn("native-lan-monitor", move || {
            let _lifetime = lifetime;
            #[cfg(windows)]
            let _interface_events = ctx
                .desktop
                .then(crate::networking::windows_events::subscribe);
            let mut next_refresh = Instant::now() + POLL;
            while !ctx.stop.load(Ordering::Acquire) {
                let wait = next_refresh
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(1));
                let Some(reason) = wait_reason(&rx, wait, COALESCE) else {
                    break;
                };
                if ctx.stop.load(Ordering::Acquire) {
                    break;
                }
                if ctx.network.ready.load(Ordering::Acquire) {
                    ctx.network.lifecycle.tick(&ctx.directory, now());
                    ctx.network.continued.tick(!ctx.network.lifecycle.away());
                }
                crate::app_state::native_session::pacing::refresh_link();
                // Not every system tells about changes, and a new network can
                // give the old address: only a look at every moment of it sees
                // that there was none in between.
                let awaited = with_app(|app| Ok(app.native().cast.awaits_network()));
                // The private PHY sample doesn't advance the network generation
                // or cause additional QR and network snapshot refreshes.
                if reason != RefreshReason::Poll
                    || awaited.unwrap_or(false)
                    || Instant::now() >= next_refresh
                {
                    let _ = refresh_now(&ctx, reason);
                    next_refresh = Instant::now() + POLL;
                }
            }
        })
        .map_err(|_| unavailable())
}

#[derive(Serialize)]
pub(super) struct NetworkSnapshot {
    network: Value,
    remote_access: Value,
}

pub(super) fn refresh_now(
    context: &HostContext,
    reason: RefreshReason,
) -> Result<NetworkSnapshot, ApiError> {
    if reason != RefreshReason::Startup {
        context
            .network
            .check_ready(context.stop.load(Ordering::Acquire))?;
    }
    let _guard = context.network.enter_refresh(reason)?;
    let seen = Observation::collect(context);
    let capability = crate::network_platform::wifi()
        .map(|p| p.capability())
        .unwrap_or_default();
    *context
        .allowed_hosts
        .write()
        .unwrap_or_else(|p| p.into_inner()) = seen.fingerprint.addresses.clone();
    let urls = lan_urls(context.port, &seen.fingerprint.lan);
    let need_qr = with_app(|app| Ok(app.native().remote_access["lan_urls"] != json!(urls)))?;
    let access = need_qr
        .then(|| remote_access(context.port, urls))
        .transpose()?;
    let (snapshot, change) = with_app(|app| {
        if context.stop.load(Ordering::Acquire) {
            return Err(unavailable());
        }
        let session = app.native();
        if session.network.wifi.expire(Instant::now())
            || session.network.wifi.capability != capability
        {
            session.network.wifi.capability = capability;
            session.revision += 1;
        }
        let available = session.network.change.lan_available;
        let changed = publish(session, seen, access, reason);
        let recovered = !available && session.network.change.lan_available;
        let snapshot = NetworkSnapshot {
            network: session.network.snapshot(),
            remote_access: session.host_remote_access(),
        };
        let change = changed.then_some(session.network.change);
        if recovered {
            super::user_sync::network_recovered(app);
        }
        Ok((snapshot, change))
    })?;
    if let Some(change) = change {
        context.network.changes.send_replace(change);
    }
    Ok(snapshot)
}

fn publish(
    session: &mut NativeSession,
    seen: Observation,
    access: Option<Value>,
    reason: RefreshReason,
) -> bool {
    let state = &mut session.network;
    state.facts = seen.report;
    let changed =
        state.fingerprint.as_ref() != Some(&seen.fingerprint) || reason == RefreshReason::Manual;
    if changed {
        state.change.generation += 1;
        state.change.lan_available = !seen.fingerprint.lan.is_empty();
        state.change.last_reason = reason;
        state.fingerprint = Some(seen.fingerprint);
    }
    if changed || access.is_some() {
        session.revision += 1;
    }
    if let Some(access) = access {
        session.remote_access = access;
    }
    changed
}

pub(super) fn settings(context: &HostContext, body: Value) -> Result<Value, ApiError> {
    let requested: Settings = serde_json::from_value(body)
        .map_err(|_| ApiError::new(400, "invalid", "Expected auto_switch_same_ssid boolean"))?;
    let _guard = context
        .network
        .settings
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    context
        .network
        .check_ready(context.stop.load(Ordering::Acquire))?;
    if requested.auto_switch_same_ssid
        && with_app(|app| {
            Ok(app.native().network.wifi.capability
                == crate::network_platform::Capability::Unsupported)
        })?
    {
        return Err(ApiError::new(
            409,
            "network_switch_unsupported",
            "Wi-Fi switching unavailable",
        ));
    }
    let mut file = with_app(|app| Ok(app.native().network.preferences.clone()))?;
    if file.auto_switch_same_ssid != requested.auto_switch_same_ssid {
        file.auto_switch_same_ssid = requested.auto_switch_same_ssid;
        file.save(&context.directory)
            .map_err(|e| ApiError::io("network_settings_write", "无法保存网络设置", e))?;
        with_app(|app| {
            let session = app.native();
            session.network.preferences = file;
            session.revision += 1;
            Ok(())
        })?;
    }
    Ok(json!({"settings": requested}))
}

fn lan_urls(port: u16, addresses: &[String]) -> Vec<String> {
    addresses
        .iter()
        .map(|ip| format!("http://{ip}:{port}/remote"))
        .collect()
}
fn remote_access(port: u16, urls: Vec<String>) -> Result<Value, ApiError> {
    let local = format!("http://127.0.0.1:{port}/remote");
    let preferred = urls.first().unwrap_or(&local);
    let qr = access_qr_image(preferred)?;
    Ok(json!({"local_url":local,"preferred_url":preferred,"lan_urls":urls,"qr_image":qr}))
}
