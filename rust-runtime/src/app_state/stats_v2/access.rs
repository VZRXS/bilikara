// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Host-side access fence. The aggregate never owns credentials or session state.
use super::*;
use crate::native_host::ApiError;
use bilikara_rust::account_stats::{Access, Period, View, Viewer};
use sha2::{Digest, Sha256};

pub(crate) struct Context<'a> {
    pub access: Access,
    pub generation: u64,
    pub session: u64,
    pub uid: Option<&'a str>,
    pub account: Option<&'a Arc<Account>>,
    pub store: &'a Store,
    /// The first access revision of this Host lifetime.
    base: u64,
    expired: bool,
}

fn unread() -> ApiError {
    let message = "还没有读到账号统计，联网更新后再试";
    ApiError::new(409, "account_not_read", message)
}
impl Context<'_> {
    /// Completes what v1 says about the account sync of this Host. Only for
    /// the pages of the Host itself.
    pub(in crate::app_state) fn project_sync(&self, value: &mut Value) {
        value["allow_remote_account_records"] = json!(self.access.shared);
        // The 30 names of v1 are no limit any more.
        value["singer_capacity_reached"] = json!(false);
        value["stats_v2_full"] = json!(self.account.is_some_and(|a| a.full()));
        value["stats_v2_storage_full"] = json!(self.storage_full());
        value["stats_v2_paused_until"] = json!(self.account.and_then(|a| a.delivery.paused_until));
        // Switching sync off drops the unsent songs of both services. Those of
        // a deleted singer are no loss.
        if let Some(count) = value.get_mut("unsent_songs") {
            let kept = |a: &Account, id: &str| a.profiles.get(id).is_none_or(|p| !p.leaving);
            let unsent = self
                .account
                .map_or(0, |a| a.unsent().filter(|e| kept(a, &e.singer_id)).count());
            *count = json!(count.as_u64().unwrap_or_default() + unsent as u64);
        }
    }
    /// Songs stay on this Host because the service has no room for them.
    fn storage_full(&self) -> bool {
        self.account
            .is_some_and(|a| a.delivery.full_until.is_some() && a.unsent().next().is_some())
    }
    fn deleting(&self) -> bool {
        self.account.is_some_and(|a| a.delivery.deleting())
    }
    pub(in crate::app_state) fn erase_rejected(&self) -> bool {
        self.account
            .is_some_and(|a| a.delivery.rejected_erase.is_some())
    }
    pub(in crate::app_state) fn status(&self) -> &'static str {
        if self.expired {
            // As in `account_history`: `user_sync.status` says signed out.
            "expired"
        } else if self.account.is_some_and(|a| {
            a.delivery.issue == Some(delivery::Failure::Blocked)
                || a.delivery
                    .job
                    .as_ref()
                    .is_some_and(|job| job.status == "blocked")
        }) {
            "blocked"
        } else if self.deleting() {
            "deleting"
        } else if !self.access.account_ready {
            "unavailable"
        } else if self.account.is_some_and(|a| a.offline()) {
            "offline"
        } else {
            "ready"
        }
    }
}

pub(crate) fn handle(revision: u64, id: &str) -> String {
    // The input is a private random UUID. No stable singer IDs on either wire.
    format!("{:x}", Sha256::digest(format!("stats-v2/{revision}/{id}")))
}
pub(crate) fn profiles(account: &Account, revision: u64) -> Vec<Value> {
    account
        .profiles
        .iter()
        .map(|(id, p)| json!({"handle":handle(revision,id),"label":p.display_name}))
        .collect()
}
pub(crate) fn lookup(account: &Account, revision: u64, key: &str) -> Option<String> {
    account
        .profiles
        .keys()
        .find(|id| handle(revision, id) == key)
        .cloned()
}
impl Account {
    pub(super) fn readable(&self) -> bool {
        self.epoch.is_some()
            && self.rev.is_some()
            && self.last_pull_ms.is_some()
            && !self.delivery.deleting()
            && !self.delivery.unavailable
    }
    pub(crate) fn offline(&self) -> bool {
        self.delivery.failures > 0
    }
}
impl AppState {
    // Borrow only local display text. Never copy playback history or consult
    // a downloader to answer an aggregate read.
    pub(crate) fn stats_song_sources(&self) -> impl Iterator<Item = (&str, &str, &str, &str)> {
        const LIMIT: usize = 10_000;
        fn label<'a>(title: &'a str, display: &'a str) -> &'a str {
            if title.trim().is_empty() {
                display
            } else {
                title
            }
        }
        self.data.iter().flat_map(|d| {
            let played = d
                .session_played
                .iter()
                .rev()
                .chain(
                    d.session_archives
                        .iter()
                        .rev()
                        .take(LIMIT)
                        .flat_map(|s| s.items.iter().rev()),
                )
                .filter(|s| s.source().is_bilibili())
                .take(LIMIT)
                .map(|s| {
                    (
                        s.bvid.as_str(),
                        label(&s.title, &s.display_title),
                        s.owner_name.as_str(),
                        s.cover_url.as_str(),
                    )
                });
            // History is newest first. Both the native and legacy identity
            // keys have a page suffix. Never search arbitrary links or text.
            let history = d
                .history
                .iter()
                .filter(|h| h.source().is_bilibili())
                .take(LIMIT)
                .filter_map(|h| {
                    let (id, suffix) = h.key.split_once(":p").or_else(|| h.key.split_once("_p"))?;
                    let page = suffix.split(':').next()?.parse().ok()?;
                    if !song(id, page) {
                        return None;
                    }
                    Some((
                        id,
                        label(&h.title, &h.display_title),
                        h.owner_name.as_str(),
                        "",
                    ))
                });
            let cached = d
                .current_item
                .iter()
                .chain(&d.playlist)
                .filter(|s| s.media_source.is_bilibili())
                .take(LIMIT)
                .map(|s| {
                    (
                        s.bvid.as_str(),
                        label(&s.title, &s.display_title),
                        s.owner_name.as_str(),
                        s.cover_url.as_str(),
                    )
                });
            played.chain(history).chain(cached)
        })
    }

    pub(crate) fn stats_context(&self, viewer: Viewer) -> Result<Context<'_>, ApiError> {
        if !self.stats_enabled() {
            return Err(ApiError::new(503, "stats_unavailable", "统计暂不可用"));
        }
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| ApiError::new(503, "state_unavailable", "Host 尚未初始化"))?;
        let sync = &data.user_sync;
        let store = data
            .stats_v2
            .as_ref()
            .ok_or_else(|| ApiError::new(503, "stats_unavailable", "统计暂不可用"))?;
        let uid = sync.active.as_deref().filter(|_| sync.enabled());
        let account = uid.and_then(|id| store.accounts.get(id));
        // Login and session generations restart from the same values. Give each
        // Host lifetime a random 62-bit base, leaving room for monotone counters
        // within the signed 63-bit wire range. Never saturate to a reused value.
        let epoch = Sha256::digest(self.native_session.state_epoch.as_bytes());
        let base = u64::from_be_bytes(epoch[..8].try_into().unwrap()) >> 2;
        let revision = base
            .checked_add(store.access_revision)
            .and_then(|r| r.checked_add(sync.generation))
            .and_then(|r| r.checked_add(data.session_generation))
            .filter(|&r| r <= i64::MAX as u64)
            .ok_or_else(|| ApiError::new(503, "account_unavailable", "账号统计暂不可用"))?;
        let access = Access {
            viewer,
            account_ready: account.is_some_and(|a| a.readable()),
            shared: account.is_some_and(|a| a.allow_remote_account_records),
            revision,
        };
        Ok(Context {
            access,
            generation: sync.generation,
            session: data.session_generation,
            uid,
            account,
            store,
            base,
            expired: sync.login_expired,
        })
    }
    pub(crate) fn stats_peer_binding(&self, id: &str) -> Option<(u64, String, Option<String>)> {
        self.internet_remote_peers.stats_binding(id)
    }

    pub(crate) fn stats_capability(&self, host: bool) -> Result<Value, ApiError> {
        self.stats_capability_for(self.record_scope(host))
    }
    pub(in crate::app_state) fn stats_capability_for(
        &self,
        scope: native_session::RecordScope,
    ) -> Result<Value, ApiError> {
        let host = scope == native_session::RecordScope::Host;
        let c = self.stats_context(if host { Viewer::Host } else { Viewer::Lan })?;
        let access = c.access;
        let account = access
            .authorize(View::Account(Period::All), access.revision)
            .is_ok();
        let epoch = &self.native_session.state_epoch;
        let revisions = &self.native_session.stats_revisions;
        let mut value = json!({"session":true,"account":account,
            "access_revision":access.revision.to_string(),
            "session_revision":revisions.session(epoch,c.session,scope.includes_local())});
        if account {
            value["account_revision"] = json!(revisions.account(epoch, c.generation, host));
        }
        Ok(value)
    }
    pub(crate) fn stats_share(
        &mut self,
        uid: &str,
        g: u64,
        enabled: bool,
    ) -> Result<(), &'static str> {
        self.change_stats(uid, g, |store| {
            let a = Arc::make_mut(store.accounts.get_mut(uid).ok_or("account_unavailable")?);
            if enabled && !a.readable() {
                return Err("account_unavailable");
            }
            if a.allow_remote_account_records != enabled {
                a.allow_remote_account_records = enabled;
                store.access_revision = store.access_revision.saturating_add(1);
            }
            Ok(())
        })
    }
    #[cfg(test)]
    pub(crate) fn stats_settings(&self, value: &mut Value) -> Result<(), ApiError> {
        let snapshot = self.stats_settings_snapshot(value)?;
        snapshot.count(value);
        snapshot.check(self)
    }
    pub(crate) fn stats_settings_snapshot(&self, value: &mut Value) -> Result<Settings, ApiError> {
        let c = self.stats_context(Viewer::Host)?;
        let r = c.access.revision;
        let account = c.account.map(Arc::as_ref);
        let visible = account.filter(|_| c.access.account_ready);
        let deleting = c.deleting();
        let job = account.and_then(|a| a.delivery.job.as_ref());
        let status = c.status();
        // The names stay until the next image is read, to delete somebody else.
        let listed = account
            .filter(|a| c.access.account_ready || a.delivery.deleting() || a.epoch.is_none());
        let begun = account.and_then(|a| a.delivery.begun());
        let rows = value.pointer_mut("/view/singers");
        if let (Some(rows), Some(a)) = (rows.and_then(Value::as_array_mut), account) {
            let going = a.going();
            rows.retain(|s| !s["display_name"].as_str().is_some_and(&going));
        }
        let profiles = listed
            .map(|a| {
                let (plays, legacy) = (a.plays(), self.legacy_plays(c.uid));
                a.profiles
                    .iter()
                    .map(|(id, p)| {
                        let name = user_sync::past_name_key(&p.display_name);
                        let mut owned: BTreeSet<_> = a.left_names(id).collect();
                        if !a.claimed(&name, id) {
                            owned.insert(&name);
                        }
                        let songs = owned.iter().filter_map(|n| legacy.get(*n));
                        let songs: u64 = songs.sum();
                        // One that v1 no longer has was not left behind.
                        let mut left = a.left_names(id);
                        let left = left.find(|n| **n != name && legacy.contains_key(*n));
                        let old = a.delivery.old_names.get(id);
                        let followed = old.filter(|o| o.renamed).map(|o| &o.name);
                        let old = left.or(followed);
                        let old = old.map(|n| json!({"old_name":n,"renamed":left.is_none()}));
                        // Actions take the handle of this revision. The ref stays
                        // while the Host runs, to find a singer in a later list.
                        json!({"handle":handle(r,id),"ref":handle(c.base,id),
                            "label":p.display_name,"profile_rev":p.profile_rev,
                            "legacy_rename":old,
                            "deletion":p.leaving.then(|| {
                                let now = begun.is_some_and(|k| k.is_none_or(|k| k == id));
                                if now { "running" } else { "waiting" }
                            }),
                            // Unknown until the image after a deletion is read.
                            "plays":a.epoch.is_some().then(|| plays.get(id.as_str()).unwrap_or(&0)),
                            "legacy_plays":songs,
                            "last_used_at":p.last_used_ms})
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let deletion = deleting.then(|| {
            let state = if status == "blocked" {
                status
            } else {
                job.map_or("pending", |j| &j.status)
            };
            let d = account.map(|a| &a.delivery);
            let clear = d.and_then(|d| {
                let v1 = d.legacy.as_ref().is_some_and(|l| l.names.is_none());
                let now = v1 || begun == Some(None);
                (now || d.clearing()).then_some(if now { "running" } else { "waiting" })
            });
            let waiting = |d: &delivery::Delivery| d.queue.iter().filter(|w| w.tries == 0).count();
            json!({"status":state,"removed":job.map(|j| self.native_session.stats.removed(j)),
                "waiting":d.map_or(0, waiting),"clear":clear})
        });
        let rejected = account.and_then(|a| a.delivery.rejected_erase.as_ref());
        let rejected = rejected.map(|e| json!({"kind":e.kind,"label":e.name,"reason":e.refused}));
        c.project_sync(value);
        value["access_revision"] = json!(r.to_string());
        value["stats_v2"] = json!({
            "ready":c.access.account_ready,"status":status,"issue":account.and_then(|a|a.delivery.issue),
            "erase_rejected":c.erase_rejected(),
            "storage_full":c.storage_full(),
            "paused_until":account.and_then(|a| a.delivery.paused_until),
            "rename_conflict":account.is_some_and(|a| a.delivery.rename_conflict),
            "revision":c.store.revision.to_string(),"rev":visible.and_then(|a|a.rev.as_ref()),
            "as_of":visible.and_then(|a|a.last_pull_ms).map(|t|t as f64/1000.0),
            "profiles":profiles,"profile_limit":PROFILE_LIMIT,
            "error": c.store.error,
            "deletion":deletion,"rejected":rejected
        });
        Ok(Settings {
            revision: c.store.revision,
            access: r,
            generation: c.generation,
            uid: c.uid.map(str::to_owned),
            account: c.account.filter(|_| c.access.account_ready).cloned(),
        })
    }

    /// The v1 songs by name. A deletion in the account statistics removes every
    /// v1 singer of that name.
    fn legacy_plays(&self, uid: Option<&str>) -> BTreeMap<String, u64> {
        let mut names = BTreeMap::new();
        let sync = self.data.as_ref().map(|d| &d.user_sync);
        let Some(v1) = sync.zip(uid).and_then(|(s, uid)| s.accounts.get(uid)) else {
            return names;
        };
        let mut songs = BTreeMap::<&str, u64>::new();
        for song in &v1.view.songs {
            *songs.entry(&song.singer_id).or_default() += 1;
        }
        let leaving = |id: &String| {
            let target = v1.pending_delete.as_ref();
            target.is_some_and(|d| d.is_empty() || d == id)
        };
        for s in v1.view.singers.iter().filter(|s| !leaving(&s.singer_id)) {
            let count = songs.get(s.singer_id.as_str()).unwrap_or(&0);
            *names
                .entry(user_sync::past_name_key(&s.display_name))
                .or_default() += count;
        }
        names
    }

    /// The actions of the older account page know only the records of v1. Doing
    /// half of what they promise would look like all of it.
    pub(crate) fn stats_refuse_v1(&self, action: &str, id: &str) -> Result<(), ApiError> {
        if !self.stats_enabled() || !matches!(action, "clear" | "delete" | "rename") {
            return Ok(());
        }
        let refuse = || ApiError::new(409, "use_account_stats", "请在账号统计里删除或改名");
        if action == "clear" {
            return Err(refuse());
        }
        let sync = self.sync_store()?;
        let uid = sync.active.as_ref();
        let v1 = uid.and_then(|uid| sync.accounts.get(uid));
        let singer = v1.and_then(|a| a.view.singers.iter().find(|s| s.singer_id == id));
        let Some(singer) = singer else {
            return Ok(());
        };
        let stats = self.stats_v2_store().zip(uid);
        let a = stats.and_then(|(s, uid)| s.accounts.get(uid));
        let a = a.filter(|a| a.epoch.is_some() || a.delivery.deleting());
        let a = a.ok_or_else(unread)?;
        let name = user_sync::past_name_key(&singer.display_name);
        // Records that only v1 has can still go their old way.
        let mut names = a.profiles.values().map(|p| &p.display_name);
        if names.any(|n| user_sync::past_name_key(n) == name) {
            return Err(refuse());
        }
        Ok(())
    }
    // Called inside the same AppState action as native_authorize(host_only).
    pub(crate) fn stats_manage(
        &mut self,
        g: u64,
        action: &str,
        body: &Value,
        now: u64,
    ) -> Result<(), ApiError> {
        let stale = || ApiError::new(409, "access_changed", "账号访问权限已变更");
        let invalid = || ApiError::invalid("无效的统计操作");
        let unavailable = || ApiError::new(503, "account_unavailable", "账号统计暂不可用");
        let pending = || ApiError::new(409, "deletion_pending", "上一个删除还没有完成");
        let c = self.stats_context(Viewer::Host)?;
        let r = c.access.revision;
        let seen = body["expected_access_revision"].as_str();
        let seen = seen.and_then(|r| r.parse::<u64>().ok()).ok_or_else(stale)?;
        // Several deletions in a row come from one list. Its handles name the
        // same singers for as long as this Host runs with this account.
        let by_id = action == "stats_erase" && body["kind"] != "event";
        if g != c.generation || (!by_id && seen != r) || !(c.base..=r).contains(&seen) {
            return Err(stale());
        }
        let uid = c.uid.ok_or_else(unavailable)?.to_owned();
        let a = c.account.ok_or_else(unavailable)?;
        let confirmed = body["confirmed"] == true;
        let result = match action {
            "remote_account_records" => {
                self.stats_share(&uid, g, body["enabled"].as_bool().ok_or_else(invalid)?)
            }
            "stats_sync" => self.stats_manual(g),
            "stats_rename" | "stats_erase" if !by_id && a.delivery.deleting() => {
                return Err(pending());
            }
            _ if !c.access.account_ready && !by_id => {
                return Err(unread());
            }
            "stats_rename" if confirmed => {
                let id = lookup(a, r, body["profile"].as_str().ok_or_else(invalid)?)
                    .ok_or_else(stale)?;
                let name =
                    user_sync::past_name_key(body["display_name"].as_str().ok_or_else(invalid)?);
                if !user_sync::name_ok(&name) {
                    return Err(invalid());
                }
                let expected = body["expected_profile_rev"].as_str().ok_or_else(invalid)?;
                self.stats_v2_change(&uid, g, |a| {
                    let p = a.profiles.get(&id).ok_or("unknown_profile")?;
                    // A sealed name may already be in flight, so never edit its
                    // envelope or enqueue a second rename against the same rev.
                    // The same holds for a new singer whose songs were sent.
                    if p.profile_rev != expected
                        || (p.local() && p.sent)
                        || a.sealed.iter().chain(&a.awaiting_pull).any(|b| {
                            b.events.is_empty()
                                && b.parents.profiles.iter().any(|p| p.singer_id == id)
                        })
                    {
                        return Err("revision_changed");
                    }
                    a.delivery.rename_conflict = false;
                    if p.display_name == name {
                        return Ok(());
                    }
                    if p.local() {
                        a.rename_local(&id, name);
                        return a.seal_waiting();
                    }
                    let parents = delivery::Parents {
                        profiles: vec![delivery::WriteProfile {
                            singer_id: id,
                            display_name: name.clone(),
                            expected_profile_rev: expected.into(),
                            last_used_ms: p.last_used_ms.min(now),
                        }],
                        ..Default::default()
                    };
                    a.keep_apart(&name);
                    a.sealed.push(Batch::new(
                        a.epoch.as_deref().ok_or("epoch_missing")?,
                        parents,
                        vec![],
                    )?);
                    Ok(())
                })
            }
            "stats_erase" if confirmed => {
                let expected = body["expected_rev"].as_str();
                let kind = body["kind"].as_str().ok_or_else(invalid)?;
                let key = body["key"].as_str().unwrap_or_default();
                let target = match kind {
                    "account" if body["confirm_clear"] == true && body["key"].is_null() => None,
                    "profile" => Some(lookup(a, seen, key).ok_or_else(stale)?),
                    "event" => Some(
                        a.confirmed
                            .keys()
                            .find(|id| handle(r, id) == key)
                            .ok_or_else(stale)?
                            .clone(),
                    ),
                    _ => return Err(invalid()),
                };
                let expected = match expected {
                    None if kind == "event" => return Err(invalid()),
                    rev => rev.unwrap_or_default(),
                };
                self.stats_erase_at(g, kind, target, expected, now)
            }
            _ => return Err(invalid()),
        };
        result.map_err(|reason| match reason {
            "account_changed" | "unknown_profile" => stale(),
            "deletion_pending" | "erase_pending" => pending(),
            "revision_changed" => ApiError::new(409, reason, "统计版本已变更"),
            _ => unavailable(),
        })
    }
}

// Snapshot under the Host lock. The common policy does the same deduplication
// as account summaries outside it. Recheck the lease before exposing names.
pub(crate) struct Settings {
    revision: u64,
    access: u64,
    generation: u64,
    uid: Option<String>,
    account: Option<Arc<Account>>,
}
impl Settings {
    pub(crate) fn count(&self, value: &mut Value) {
        use bilikara_rust::account_stats::{Scope, summarize};
        let pending = self
            .account
            .as_deref()
            .zip(self.uid.as_deref())
            .and_then(|(a, uid)| a.project(uid))
            .and_then(|snapshot| {
                let scope = Scope::Account {
                    snapshot: &snapshot,
                    period: Period::All,
                    singer_id: None,
                };
                let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
                summarize(scope, now, None).ok()?.sync
            })
            .map_or(0, |s| s.pending);
        value["stats_v2"]["pending"] = json!(pending);
    }
    pub(crate) fn check(&self, app: &AppState) -> Result<(), ApiError> {
        if self.data_changed(app)? {
            return Err(ApiError::new(409, "access_changed", "账号访问权限已变更"));
        }
        Ok(())
    }

    // A reader may only retake the data under the original access conditions.
    pub(crate) fn data_changed(&self, app: &AppState) -> Result<bool, ApiError> {
        let c = app.stats_context(Viewer::Host)?;
        if self.generation != c.generation
            || self.access != c.access.revision
            || c.uid != self.uid.as_deref()
            || self.account.is_some() != c.access.account_ready
        {
            return Err(ApiError::new(409, "access_changed", "账号访问权限已变更"));
        }
        Ok(c.store.revision != self.revision)
    }
}
