// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use reqwest::blocking::RequestBuilder;
use serde::Deserialize;
use std::time::Instant;

pub(super) enum MirrorUse {
    Restore,
    AfterDelete,
    CheckOnly,
}

#[derive(Clone, Copy)]
pub(super) struct Operation {
    pub g: u64,
    pub action: &'static str,
}

#[derive(Clone, Copy, PartialEq)]
enum Cause {
    Backoff,
    Limited,
    Rejected,
    Connect,
    Network,
    Timeout,
    Invalid,
    Unknown,
}

impl Cause {
    fn fields(self) -> (u16, &'static str, &'static str) {
        match self {
            Self::Backoff => (429, "backoff", "请稍后重试"),
            Self::Limited => (429, "user_sync_rate_limited", "同步服务限流"),
            Self::Rejected => (502, "user_sync_rejected", "同步服务拒绝请求"),
            Self::Connect | Self::Network => (503, "user_sync_network", "同步服务连接失败"),
            Self::Timeout => (504, "user_sync_timeout", "同步请求超时"),
            Self::Invalid => (502, "user_sync_invalid_data", "云端数据异常"),
            Self::Unknown => (503, "user_sync_delete_pending", "删除结果待确认"),
        }
    }
    fn error(self, wait: u64) -> ApiError {
        let (status, code, message) = self.fields();
        let mut error = ApiError::new(status, code, message);
        if wait > 0 {
            error.extra["retry_after_seconds"] = json!(wait.div_ceil(1000));
        }
        error
    }
}

/// The answer for a deletion without a result, and when to ask again.
pub(super) fn undecided(wait: Duration) -> ApiError {
    // Never "at once", or whoever asks would not stop asking.
    Cause::Unknown.error((wait.as_millis() as u64).max(1))
}

// v1 has exactly one non-paginated response. Deserialize directly from the
// bounded bytes so duplicate fields, missing arrays and trailing data fail.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Evidence {
    singers: Vec<SingerId>,
    songs: Vec<SingerId>,
    sources: Vec<serde::de::IgnoredAny>,
    favlists: Vec<serde::de::IgnoredAny>,
}
#[derive(Deserialize)]
struct SingerId {
    singer_id: String,
}
impl Evidence {
    /// Settle the open deletion with a complete mirror that was requested at
    /// `started`. What the service does not have is deleted, also when it never
    /// got there. The question stays open while an upload without an answer
    /// could still bring it back.
    fn settle(&self, s: &mut Store, started: Instant) -> Option<String> {
        let id = s.pending_target()?.to_owned();
        let removed = self.absent(&id);
        // The complete GET proved connectivity. A manual check can beat
        // this deadline; keep the server and background gates independent.
        s.account_mut()?.network_retry_at = 0;
        if removed && s.hold_delete(started) {
            return None;
        }
        s.finish_delete(removed)
    }

    pub(super) fn parse(bytes: &[u8]) -> Option<Self> {
        // serde structs also accept positional arrays. v1 only sends objects.
        let value: Value = serde_json::from_slice(bytes).ok()?;
        for key in ["singers", "songs"] {
            if !value.get(key)?.as_array()?.iter().all(Value::is_object) {
                return None;
            }
        }
        let proof: Self = serde_json::from_slice(bytes).ok()?;
        let mut seen = std::collections::HashSet::new();
        for row in &proof.singers {
            if !uuid4(&row.singer_id) || !seen.insert(&row.singer_id) {
                return None;
            }
        }
        // A dangling song contradicts the purportedly complete profile list.
        // No other song fields are needed to settle an uncertain deletion.
        if proof
            .songs
            .iter()
            .any(|song| !seen.contains(&song.singer_id))
        {
            return None;
        }
        Some(proof)
    }
    pub(super) fn absent(&self, id: &str) -> bool {
        if id.is_empty() {
            self.singers.is_empty()
                && self.songs.is_empty()
                && self.sources.is_empty()
                && self.favlists.is_empty()
        } else {
            !self.singers.iter().any(|s| s.singer_id == id)
        }
    }
}

/// The mirror as records, only when every row of it is valid.
fn rows(bytes: &[u8]) -> Option<Rows> {
    serde_json::from_slice::<Rows>(bytes)
        .ok()
        .filter(Rows::valid)
}

#[test]
fn settlement_only_releases_the_local_network_deadline() {
    let mut s = Store::default();
    s.login(Some("42".into()), "retry");
    let a = s.account_mut().unwrap();
    let now = ms();
    let gate = Instant::now() + Duration::from_secs(60);
    a.failed(now, 60_000);
    a.background_until = Some(gate);
    let proof = Evidence::parse(
        br#"{"singers":[{"singer_id":"00000000-0000-4000-8000-000000000001"}],"songs":[],"favlists":[],"sources":[]}"#,
    )
    .unwrap();
    proof.settle(&mut s, Instant::now());
    assert!(s.accounts["42"].network_retry_at > now);
    s.begin_delete("00000000-0000-4000-8000-000000000001");
    proof.settle(&mut s, Instant::now());
    let a = &s.accounts["42"];
    assert_eq!(a.network_retry_at, 0);
    assert_eq!(a.retry_at, now + 60_000);
    assert!(a.server_wait(now) > 0);
    assert_eq!(a.background_until, Some(gate));
    assert_eq!(a.failures, 1);
}

#[test]
fn an_absent_target_is_deleted_unless_an_upload_may_still_bring_it_back() {
    const ID: &str = "00000000-0000-4000-8000-000000000001";
    const OTHER: &str = "00000000-0000-4000-8000-000000000002";
    let mirror = |text: &str| Evidence::parse(text.as_bytes()).unwrap();
    let empty = mirror(r#"{"singers":[],"songs":[],"favlists":[],"sources":[]}"#);
    let full = mirror(&format!(
        r#"{{"singers":[{{"singer_id":"{ID}"}}],"songs":[],"favlists":[],"sources":[]}}"#
    ));
    let folder = mirror(r#"{"singers":[],"songs":[],"favlists":[{}],"sources":[]}"#);
    let rows = |id: &str| -> Rows {
        serde_json::from_value(json!({
            "singers":[{"singer_id":id,"display_name":id,"name_updated_at":1,"last_used_at":1}],
            "songs":[{"singer_id":id,"event_id":id,"bvid":"BV1xx411c7mD","page":1,"ended_at":1}],
            "favlists":[{"media_id":"1","imported_at":1}],"sources":[]
        }))
        .unwrap()
    };
    let at = Instant::now();
    // The singer in a batch that was sent, how long before the read, and
    // whether the Host has stopped since then.
    for (sent, elapsed, restart) in [
        (None, 0, false),
        (None, 0, true),
        (None, 120, true),
        (None, 121, true),
        (Some(ID), 0, false),
        (Some(ID), 120, false),
        (Some(ID), 121, false),
        (Some(ID), 120, true),
        (Some(ID), 121, true),
        (Some(OTHER), 0, false),
        (Some(OTHER), 0, true),
    ] {
        for (target, known) in [(ID, false), ("", false), (ID, true), ("", true)] {
            let mut s = Store::default();
            s.root = "https://fixture.invalid".into();
            s.login(Some("42".into()), "ready");
            let a = s.account_mut().unwrap();
            if known {
                a.restore(rows(ID));
            }
            // A login since the upload has asked for a pull that is still due.
            a.needs_pull = true;
            if sent == Some(OTHER) {
                a.record(rows(OTHER));
                a.seal();
            }
            a.record(rows(ID));
            a.bindings.insert("member".into(), ID.into());
            a.seal();
            if sent.is_some() {
                s.mark_upload(at);
            } else if restart {
                // Everything has gone up: nothing of it is left on this Host.
                let batch = s.accounts["42"].sealed[0].clone();
                s.account_mut().unwrap().acknowledge(&batch);
            }
            s.begin_delete(target);
            if restart {
                s = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
                s.root = "https://fixture.invalid".into();
                s.loaded_accounts(at);
                s.login(Some("42".into()), "pending");
            }
            let read = at + Duration::from_secs(elapsed);
            let before = s.accounts["42"].clone();

            // Whatever the service still has is not deleted.
            for present in [Some(&full), target.is_empty().then_some(&folder)] {
                let Some(present) = present else { continue };
                let mut kept = s.clone();
                assert_eq!(present.settle(&mut kept, read), None);
                assert_eq!(kept.deletion.result, Some("kept"));
                assert_eq!(kept.accounts["42"].sealed, before.sealed);
            }

            // After a restart nobody knows what was sent just before it.
            let open = elapsed <= 120
                && (restart || sent == Some(ID) || sent.is_some() && target.is_empty());
            let settled = empty.settle(&mut s, read);
            let case = format!("{sent:?} {elapsed} {restart} {target} {known}");
            let a = &s.accounts["42"];
            if open {
                assert_eq!(settled, None, "{case}");
                assert_eq!(s.pending_target(), Some(target), "{case}");
                assert_eq!(s.deletion.result, None, "{case}");
                let next = s.deletion.next.unwrap();
                assert!(
                    next > read && next <= at + Duration::from_secs(121),
                    "{case}"
                );
                assert_eq!(*a, before, "{case}");
                continue;
            }
            assert_eq!(settled.as_deref(), Some(target), "{case}");
            assert_eq!(s.pending_target(), None, "{case}");
            assert_eq!(s.deletion.result, Some("removed"), "{case}");
            assert!(a.bindings.is_empty(), "{case}");
            let left = usize::from(sent == Some(OTHER));
            assert_eq!(a.view.singers.len(), left, "{case}");
            assert_eq!(a.pending_songs().count(), left, "{case}");
            assert!(a.pending_songs().all(|song| song.singer_id != ID), "{case}");
        }
    }
}

#[test]
fn only_an_upload_without_an_answer_holds_a_deletion() {
    const ID: &str = "00000000-0000-4000-8000-000000000001";
    let at = Instant::now();
    // What became of the first upload and of its repeat.
    for (first, repeat, held) in [
        ("answered", "", false),
        ("unsent", "", false),
        ("lost", "", true),
        ("lost", "answered", true),
        ("lost", "unsent", true),
        ("unsent", "answered", false),
    ] {
        let mut s = Store::default();
        s.root = "https://fixture.invalid".into();
        s.login(Some("42".into()), "ready");
        let a = s.account_mut().unwrap();
        a.record(
            serde_json::from_value(json!({
                "singers":[{"singer_id":ID,"display_name":"new","name_updated_at":1,"last_used_at":1}]
            }))
            .unwrap(),
        );
        a.seal();
        for step in [first, repeat] {
            if !step.is_empty() {
                s.mark_upload(at);
            }
            match step {
                "answered" => s.upload_resolved(),
                "unsent" => s.upload_not_sent(),
                _ => {}
            }
        }
        for target in [ID, "", "00000000-0000-4000-8000-000000000002"] {
            let mut s = s.clone();
            assert_eq!(s.held_until(at), None, "nothing is deleted");
            s.begin_delete(target);
            let case = format!("{first} {repeat} {target}");
            assert_eq!(
                s.held_until(at).is_some(),
                held && !target.ends_with('2'),
                "{case}"
            );
            assert_eq!(s.held_until(at + Duration::from_secs(121)), None, "{case}");
            s.login(Some("43".into()), "ready");
            s.begin_delete(target);
            assert_eq!(s.held_until(at), None, "{case}: another account");
        }
    }
    // The Host stopped with a deletion open. That one came to nothing; the batch
    // that is still here may have been sent just before the stop all the same.
    let mut s = Store::default();
    s.login(Some("42".into()), "ready");
    let a = s.account_mut().unwrap();
    a.record(
        serde_json::from_value(json!({
            "singers":[{"singer_id":ID,"display_name":"new","name_updated_at":1,"last_used_at":1}]
        }))
        .unwrap(),
    );
    a.seal();
    a.needs_pull = true;
    s.begin_delete("00000000-0000-4000-8000-000000000002");
    let mut s: Store = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    s.loaded_accounts(at);
    s.login(Some("42".into()), "pending");
    s.finish_delete(false);
    s.begin_delete(ID);
    assert!(s.held_until(at).is_some());
}

impl Operation {
    fn note(self, phase: &'static str, code: &'static str, http_status: Option<u16>, wait: u64) {
        let _ = with_app(|app| {
            let s = app.sync_store()?;
            let pending_batches = s
                .active
                .as_ref()
                .and_then(|id| s.accounts.get(id))
                .filter(|_| self.g == s.generation)
                .map_or(0, |a| a.sealed.len());
            let history = &mut app.native().sync_failures;
            let mut event = SyncFailure {
                at_ms: ms(),
                count: 1,
                action: self.action,
                phase,
                code,
                http_status,
                retry_after_seconds: wait,
                pending_batches,
            };
            if (phase == "gate" || self.action == "reconcile")
                && let Some(last) = history.back_mut()
                && last.phase == phase
                && last.action == self.action
                && last.code == code
                && last.http_status == http_status
            {
                event.count = last.count.saturating_add(1);
                *last = event;
            } else {
                if history.len() == 8 {
                    history.pop_front();
                }
                history.push_back(event);
            }
            Ok(())
        });
    }

    pub fn note_local(self, e: &ApiError) {
        let (phase, code) = match e.code.as_str() {
            "user_sync_changed" => ("identity", "user_sync_changed"),
            "user_sync_save_failed" => ("save", "user_sync_save_failed"),
            "user_sync_delete_busy" => ("gate", "user_sync_delete_busy"),
            _ => return,
        };
        self.note(
            phase,
            code,
            None,
            e.extra["retry_after_seconds"].as_u64().unwrap_or(0),
        );
    }

    pub fn endpoint(self) -> Result<String, ApiError> {
        with_app(|app| {
            let s = app.sync_store()?;
            check(s, self.g)?;
            let uid = s.active.as_ref().unwrap();
            let a = s.accounts.get(uid).ok_or_else(stale)?;
            let now = ms();
            let server_wait = a.server_wait(now);
            if server_wait > 0 {
                return Err(Cause::Limited.error(server_wait));
            }
            if matches!(self.action, "archive" | "login" | "enable" | "reconcile")
                && let Some(until) = a.background_until
                && let Some(left) = until.checked_duration_since(Instant::now())
            {
                return Err(Cause::Backoff.error(left.as_nanos().div_ceil(1_000_000) as u64));
            }
            if !matches!(self.action, "delete" | "clear") && a.network_retry_at > now {
                return Err(Cause::Backoff.error(a.network_retry_at - now));
            }
            Ok(format!("{}/v1/users/{}", s.root, uid))
        })
        .inspect_err(|e| {
            let cause = match e.code.as_str() {
                "backoff" => Cause::Backoff,
                "user_sync_rate_limited" => Cause::Limited,
                _ => return,
            };
            self.note(
                "gate",
                cause.fields().1,
                None,
                e.extra["retry_after_seconds"].as_u64().unwrap_or(0),
            );
        })
    }

    fn failed(
        self,
        phase: &'static str,
        cause: Cause,
        status: Option<u16>,
        after: u64,
    ) -> ApiError {
        let unknown = phase == "delete"
            && !matches!(cause, Cause::Rejected | Cause::Limited)
            && (cause != Cause::Connect || self.action == "reconcile");
        let retryable = unknown
            && matches!(cause, Cause::Network | Cause::Timeout | Cause::Connect)
            && !status.is_some_and(|n| (400..500).contains(&n));
        if phase == "delete" && !retryable {
            // Even if thawing the durable checkpoint fails, a refusal (or
            // malformed acknowledgement) must revoke replay immediately.
            self.disarm();
        }
        let result = change(self.g, |s| {
            if retryable && self.action == "delete" {
                s.deletion.retries_left = 3;
            }
            let retry_refused = phase == "delete" && !unknown && s.deletion.next.is_some();
            if phase == "delete" && !unknown {
                // A failed reconciliation GET never releases the previous intent.
                s.finish_delete(false);
                if retry_refused {
                    s.settled_status();
                }
            }
            let now = ms();
            if phase == "upload" {
                match cause {
                    Cause::Rejected | Cause::Limited => s.upload_resolved(),
                    Cause::Connect => s.upload_not_sent(),
                    _ => {}
                }
            }
            let a = s.account_mut().unwrap();
            if status == Some(422) && phase == "upload" {
                a.needs_pull = true;
            }
            let transient =
                matches!(cause, Cause::Network | Cause::Connect | Cause::Timeout) || unknown;
            if transient {
                a.failed(now, after);
                if a.pending_delete.is_some() {
                    a.network_retry_at = a.network_retry_at.min(now.saturating_add(300_000));
                }
            } else if after > 0 {
                a.set_retry_after(now, after);
            } else if !matches!(self.action, "delete" | "clear") {
                // Login, enable and archive triggers can queue up while HTTP
                // runs. Throttle those only, without inventing a server limit.
                let seconds = if cause == Cause::Limited { 60 } else { 5 };
                a.background_until = Some(Instant::now() + Duration::from_secs(seconds));
            }
            let mut wait = a.server_wait(now);
            if transient {
                wait = wait.max(a.network_retry_at.saturating_sub(now));
            }
            // A failed delivery needs attention even without a retry deadline.
            // A rejected management write leaves the prior sync status intact.
            if !retry_refused && (wait > 0 || !matches!(self.action, "delete" | "clear")) {
                s.status = "retry".into();
            }
            Ok(wait)
        });
        match result {
            Err(error) => error,
            Ok(wait) => {
                self.note(phase, cause.fields().1, status, wait.div_ceil(1000));
                if unknown { Cause::Unknown } else { cause }.error(wait)
            }
        }
    }

    /// The body, and whether the service declares the new statistics.
    fn exchange(
        self,
        phase: &'static str,
        request: RequestBuilder,
    ) -> Result<(Vec<u8>, bool), ApiError> {
        let response = request.send().map_err(|error| {
            let cause = if error.is_connect() {
                Cause::Connect
            } else if error.is_timeout() {
                Cause::Timeout
            } else {
                Cause::Network
            };
            self.failed(phase, cause, None, 0)
        })?;
        let status = response.status().as_u16();
        let after = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| retry_delay(v, ms()))
            .unwrap_or(0);
        let cause = match status {
            200 if !response.headers().contains_key("content-range")
                && !response.headers().contains_key("link") =>
            {
                None
            }
            429 => Some(Cause::Limited),
            408 => Some(Cause::Timeout),
            400..=499 => Some(Cause::Rejected),
            500..=599 => Some(Cause::Network),
            _ => Some(Cause::Invalid),
        };
        if let Some(cause) = cause {
            return Err(self.failed(phase, cause, Some(status), after));
        }
        let declares = service::declares(response.headers());
        let mut bytes = Vec::new();
        response
            .take(2_000_001)
            .read_to_end(&mut bytes)
            .map_err(|e| {
                // Blocking Response::read wraps a timeout in io::Error::other.
                let cause = if e.kind() == std::io::ErrorKind::TimedOut
                    || e.get_ref()
                        .and_then(|err| err.downcast_ref::<reqwest::Error>())
                        .is_some_and(reqwest::Error::is_timeout)
                {
                    Cause::Timeout
                } else {
                    Cause::Network
                };
                self.failed(phase, cause, Some(status), after)
            })?;
        if bytes.len() > 2_000_000 {
            return Err(self.failed(phase, Cause::Invalid, Some(status), after));
        }
        Ok((bytes, declares))
    }

    pub fn write(self, phase: &'static str, request: RequestBuilder) -> Result<(), ApiError> {
        #[derive(Deserialize)]
        struct Receipt {
            ok: bool,
        }
        let (bytes, _) = self.exchange(phase, request)?;
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{')
            || !serde_json::from_slice::<Receipt>(&bytes).is_ok_and(|r| r.ok)
        {
            return Err(self.failed(phase, Cause::Invalid, Some(200), 0));
        }
        Ok(())
    }

    /// The service has confirmed the deletion that was sent at `sent`. That is
    /// the end of it, unless an upload without an answer could arrive after
    /// that: then the mirror is read once more later, and `retries` deletions
    /// may follow.
    pub(super) fn deleted(self, sent: Instant, retries: u8) -> Result<(), ApiError> {
        let open = change(self.g, |s| {
            let open = s.hold_delete(sent);
            if open {
                s.deletion.retries_left = retries;
            } else {
                s.finish_delete(true);
            }
            Ok(open)
        })?;
        if open {
            return Err(Cause::Unknown.error(0));
        }
        Ok(())
    }

    fn disarm(self) {
        let _ = with_app(|app| {
            let s = app.sync_runtime()?;
            check(s, self.g)?;
            s.deletion.retries_left = 0;
            Ok(())
        });
    }

    fn mirror(self, client: &Client, phase: &'static str) -> Result<(Vec<u8>, Evidence), ApiError> {
        let (bytes, declares) = self.exchange(phase, client.get(self.endpoint()?))?;
        let proof = Evidence::parse(&bytes)
            .ok_or_else(|| self.failed(phase, Cause::Invalid, Some(200), 0))?;
        service::heard(self.g, declares);
        Ok((bytes, proof))
    }

    pub(super) fn reconcile(self, stop: &AtomicBool, flight: &Flight) -> Result<(), ApiError> {
        let c = client()?;
        let started = Instant::now();
        let (bytes, proof) = self.mirror(&c, "reconcile")?;
        if stop.load(Ordering::Acquire) {
            return Err(stale());
        }
        let retry = with_app(|app| {
            let s = app.sync_runtime()?;
            check(s, self.g)?;
            let id = s.pending_target().ok_or_else(stale)?;
            // An unconditional account clear could erase unrelated new rows.
            if id.is_empty() || proof.absent(id) || s.deletion.retries_left == 0 {
                return Ok(None);
            }
            let id = id.to_owned();
            s.deletion.retries_left -= 1;
            Ok(Some((id, s.deletion.id, s.deletion.retries_left)))
        })?;
        if let Some((id, number, left)) = retry {
            let url = format!("{}/singers/{id}", self.endpoint()?);
            if stop.load(Ordering::Acquire) {
                return Err(stale());
            }
            let op = if flight.manual.load(Ordering::Acquire) {
                Operation {
                    g: self.g,
                    action: "delete",
                }
            } else {
                self
            };
            let sent = Instant::now();
            op.write("delete", c.delete(url))
                .map_err(|e| numbered(e, number))?;
            self.disarm();
            return self.deleted(sent, left).map_err(|e| numbered(e, number));
        }
        let open = change(self.g, |s| {
            let clear = s.pending_target() == Some("");
            let removed = proof.settle(s, started);
            let open = s.pending_target().is_some();
            if !open && removed.is_none() {
                if let Some(cloud) = rows(&bytes) {
                    if clear {
                        s.keep_unsent(&cloud);
                    }
                    s.restore_account(cloud, started, true);
                    s.note_history_sync(ms());
                }
                s.settled_status();
            }
            Ok(open)
        })?;
        if open {
            return Err(Cause::Unknown.error(0));
        }
        Ok(())
    }

    // A targeted check can settle a deletion despite unrelated corrupt names
    // or events. Never replace the mirror with this partial projection.
    pub fn read(
        self,
        client: &Client,
        reconcile: bool,
        mode: MirrorUse,
    ) -> Result<Option<String>, ApiError> {
        let install = !matches!(mode, MirrorUse::CheckOnly);
        let phase = if reconcile { "reconcile" } else { "pull" };
        let started = Instant::now();
        let (bytes, proof) = self.mirror(client, phase)?;
        let cloud = install.then(|| rows(&bytes)).flatten();
        let invalid = install && cloud.is_none();
        let removed = change(self.g, |s| {
            let clear = s.pending_target() == Some("");
            let removed = proof.settle(s, started);
            if s.pending_target().is_some() {
                return Ok(removed);
            }
            if reconcile && removed.is_none() && !install {
                s.settled_status();
            }
            if let Some(cloud) = cloud {
                if clear && removed.is_none() {
                    s.keep_unsent(&cloud);
                }
                s.restore_account(
                    cloud,
                    started,
                    reconcile || matches!(mode, MirrorUse::AfterDelete),
                );
                s.settled_status();
                s.note_history_sync(ms());
            }
            Ok(removed)
        })?;
        if invalid {
            return Err(self.failed("validate", Cause::Invalid, Some(200), 0));
        }
        Ok(removed)
    }
}
