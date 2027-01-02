// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Display-only join. Retain the authenticated Host's mirror snapshot without
//! changing the v1 store or creating profiles or events for upload.
use super::*;
use crate::app_state::user_sync::{Account, past_name_key};
use std::collections::BTreeMap;

pub(super) struct Mirror {
    account: Arc<Account>,
    ids: BTreeMap<String, String>,
}

fn display_id(a: Option<&stats_v2::Account>, id: &str, name: &str) -> String {
    let Some(a) = a else {
        return format!("v1:{id}");
    };
    let key = past_name_key(name);
    let mut matches = a
        .profiles
        .iter()
        .filter(|(_, p)| past_name_key(&p.display_name) == key);
    if !key.is_empty()
        && let Some((id, _)) = matches.next()
        && matches.next().is_none()
    {
        return id.clone();
    }
    format!("v1:{id}")
}

impl Mirror {
    pub(super) fn capture(account: Arc<Account>, a: Option<&stats_v2::Account>) -> Self {
        let ids = account
            .view
            .singers
            .iter()
            .filter(|s| {
                account
                    .pending_delete
                    .as_ref()
                    .is_none_or(|d| !d.is_empty() && d != &s.singer_id)
            })
            .map(|s| {
                (
                    s.singer_id.clone(),
                    display_id(a, &s.singer_id, &s.display_name),
                )
            })
            .collect();
        Self { account, ids }
    }

    pub(super) fn lookup(&self, revision: u64, key: &str) -> Option<String> {
        self.ids
            .values()
            .find(|id| access::handle(revision, id) == key)
            .cloned()
    }

    pub(super) fn project<'a>(
        &'a self,
        input: &mut policy::Account<'a>,
        extras: &mut BTreeMap<&'a str, &'a str>,
    ) {
        let mut unmapped = BTreeMap::new();
        for singer in &self.account.view.singers {
            if let Some(id) = self.ids.get(&singer.singer_id)
                && !input.profiles.contains_key(id.as_str())
            {
                unmapped.insert(id.as_str(), singer.display_name.as_str());
            }
        }
        for song in &self.account.view.songs {
            let Some(id) = self.ids.get(&song.singer_id) else {
                continue;
            };
            if let Some(label) = unmapped.remove(id.as_str()) {
                input.profiles.insert(
                    id,
                    policy::Profile {
                        label,
                        confirmed_plays: 0,
                    },
                );
                extras.insert(id.as_str(), label);
            }
            let offset_min = i64::try_from(song.ended_at)
                .ok()
                .and_then(chrono::DateTime::from_timestamp_millis)
                .map(|d| (d.with_timezone(&Local).offset().local_minus_utc() / 60) as i16);
            input.legacy.push(policy::LegacyPlay {
                uid: input.uid,
                event_id: &song.event_id,
                singer_id: id,
                bvid: &song.bvid,
                ended_ms: song.ended_at,
                offset_min,
            });
        }
    }

    pub(super) fn annotate(&self, out: &mut Value, s: &policy::Summary<'_>, history_only: bool) {
        let capped = self.account.view.songs.len() >= policy::DETAIL_LIMIT;
        if history_only || s.legacy_plays != 0 || capped {
            out["legacy"] =
                json!({"songs":s.legacy_plays,"songs_in_range":s.legacy_in_range,"capped":capped});
        }
        if s.legacy_in_range != 0 {
            out["availability"]["sessions"] = if s.stats.sessions.is_some() {
                json!("partial")
            } else {
                json!("unavailable")
            };
        }
        if self.account.pending_delete.is_some() {
            out["legacy_delete_pending"] = json!(true)
        }
    }
}

pub(super) struct History {
    pub(super) uid: String,
    pub(super) token: String,
    as_of: Option<u64>,
    offline: bool,
}

impl History {
    pub(super) fn prepare(app: &AppState, fields: &[(&str, &str)]) -> Result<Pending, ApiError> {
        let current = app.account_history()?;
        let mut args = Vec::new();
        let mut expected = None;
        for &(k, v) in fields {
            if k == "access_revision" {
                if expected.replace(v).is_some()
                    || v.is_empty()
                    || !v.bytes().all(|b| b.is_ascii_digit())
                {
                    return Err(invalid());
                }
            } else {
                args.push((k, v));
            }
        }
        if expected.ok_or_else(invalid)? != current.access.to_string() {
            return Err(changed());
        }
        let access = policy::Access {
            viewer: Viewer::Host,
            account_ready: current.account.is_some(),
            shared: false,
            revision: current.access,
        };
        let request = policy::request(access, current.access, &args).map_err(query_error)?;
        if !matches!(request.view, View::Account(_)) {
            return Err(invalid());
        }
        let uid = current.uid.ok_or_else(changed)?.to_owned();
        let mirror = Mirror::capture(current.account.ok_or_else(changed)?.clone(), None);
        let singer = request
            .singer
            .map(|key| mirror.lookup(current.access, key).ok_or_else(invalid))
            .transpose()?;
        Ok(Pending {
            records: super::RecordScope::Host,
            viewer: Viewer::Host,
            version: Version {
                generation: current.generation,
                session: 0,
                room: String::new(),
                revision: current.revision,
                access: current.access,
            },
            view: request.view,
            singer,
            room: None,
            account: None,
            mirror: Some(mirror),
            local_revision: None,
            history: Some(Self {
                uid,
                token: current.token,
                as_of: current.as_of,
                offline: current.offline,
            }),
        })
    }

    pub(super) fn check(&self, app: &AppState, access: u64) -> Result<(), ApiError> {
        let current = app.account_history()?;
        if app.stats_enabled()
            || current.account.is_none()
            || current.uid != Some(self.uid.as_str())
            || current.access != access
            || current.token != self.token
        {
            return Err(changed());
        }
        Ok(())
    }

    pub(super) fn annotate(
        &self,
        mirror: &Mirror,
        out: &mut Value,
        filter: Option<&str>,
        now: u64,
    ) {
        let a = &mirror.account;
        let pending: std::collections::BTreeSet<_> =
            a.pending_songs().map(|song| &song.event_id).collect();
        let count = a
            .view
            .songs
            .iter()
            .filter(|song| {
                song.ended_at <= now
                    && pending.contains(&song.event_id)
                    && mirror
                        .ids
                        .get(&song.singer_id)
                        .is_some_and(|id| filter.is_none_or(|f| f == id))
            })
            .count();
        out["account_revision"] = json!(self.token);
        out["sync"] = json!({"offline":self.offline,"pending":count});
        if let Some(t) = self.as_of {
            out["sync"]["as_of"] = json!(t as f64 / 1000.);
        }
        for key in ["sessions", "streak"] {
            out["availability"][key] = json!("unavailable");
            out["totals"][key] = Value::Null;
        }
    }
}
