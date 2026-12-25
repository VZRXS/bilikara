//! The account scope of the statistics, for the Host's own page only. It ranks
//! the synced records with the rules of the device scope.
pub(in crate::native_host) mod titles;

use super::*;
use crate::app_state::{AppState, user_sync::Account};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The most songs that sync keeps for an account.
const LIMIT: usize = 10_000;

fn invalid() -> ApiError {
    ApiError::new(400, "invalid_stats_query", "Invalid stats query")
}
fn changed() -> ApiError {
    ApiError::new(409, "access_changed", "账号记录已变更")
}

pub(super) fn requested(query: &str) -> bool {
    url::form_urlencoded::parse(query.as_bytes()).any(|(k, v)| k == "scope" && v == "account")
}

struct Request {
    monthly: bool,
    access: String,
    /// The records that the page shows, if it asks about them.
    mark: Option<String>,
    singer: Option<String>,
}

impl Request {
    fn parse(query: &str) -> Result<Self, ApiError> {
        let mut fields = BTreeMap::new();
        for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
            if !matches!(
                name.as_ref(),
                "scope" | "range" | "access_revision" | "singer"
            ) || fields.insert(name, value.into_owned()).is_some()
            {
                return Err(invalid());
            }
        }
        Ok(Self {
            monthly: match fields.remove("range").as_deref() {
                Some("all") => false,
                Some("30d") => true,
                _ => return Err(invalid()),
            },
            access: fields.remove("access_revision").ok_or_else(invalid)?,
            mark: None,
            singer: fields.remove("singer"),
        })
    }
}

/// The records as they were under the lock. They are ranked outside it.
pub(super) struct Read {
    monthly: bool,
    account: Arc<Account>,
    uid: String,
    access: String,
    mark: String,
    offline: bool,
    synced: Option<u64>,
    singer: Option<String>,
}

/// `None` for a Remote, which gets the answer to any unknown query.
pub(super) fn prepare(
    app: &AppState,
    identity: &Identity,
    query: &str,
) -> Result<Option<Read>, ApiError> {
    if !app.native_authorize(identity, false)? {
        return Ok(None);
    }
    Read::take(app, Request::parse(query)?).map(Some)
}

impl Read {
    fn take(app: &AppState, request: Request) -> Result<Self, ApiError> {
        let now = app.account_history()?;
        if request.access != now.access {
            return Err(changed());
        }
        let (Some(account), Some(uid)) = (now.account, now.uid) else {
            return Err(ApiError::new(
                503,
                "account_unavailable",
                "账号记录暂不可用",
            ));
        };
        if request.mark.is_some_and(|mark| mark != now.mark) {
            return Err(changed());
        }
        let mut read = Self {
            monthly: request.monthly,
            account: account.clone(),
            uid: uid.to_owned(),
            access: now.access,
            mark: now.mark,
            offline: now.offline,
            synced: now.synced,
            singer: None,
        };
        if let Some(handle) = request.singer {
            let id = read
                .names()
                .into_keys()
                .find(|id| read.handle(id) == handle)
                .ok_or_else(invalid)?
                .to_owned();
            read.singer = Some(id);
        }
        Ok(read)
    }

    /// Everyone except a singer whose deletion is not settled yet.
    fn names(&self) -> BTreeMap<&str, &str> {
        self.account
            .view
            .singers
            .iter()
            .filter(|s| self.account.pending_delete.as_ref() != Some(&s.singer_id))
            .map(|s| (s.singer_id.as_str(), s.display_name.as_str()))
            .collect()
    }

    /// The page selects a singer by this. The stored id stays in the Host.
    fn handle(&self, id: &str) -> String {
        format!(
            "{:x}",
            Sha256::digest(format!("account-singer/{}/{id}", self.access))
        )
    }

    pub(super) fn summary(&self, clock: &Clock, catalog: Option<&gatcha::Snapshot>) -> Value {
        let names = self.names();
        let now = (clock.now * 1000.0) as u64;
        let visible = |id: &str| {
            names.contains_key(id) && self.singer.as_deref().is_none_or(|singer| singer == id)
        };
        let events: Vec<_> = self
            .account
            .view
            .songs
            .iter()
            .filter(|s| visible(&s.singer_id))
            .map(|s| play_stats::Event {
                session: 0,
                song_key: s.bvid.clone(),
                page: s.page,
                bvid: s.bvid.clone(),
                title: String::new(),
                cover_url: String::new(),
                owner_name: String::new(),
                singer_key: s.singer_id.clone(),
                singer_name: names[s.singer_id.as_str()].to_owned(),
                at: s.ended_at as f64 / 1000.0,
                threshold: true,
            })
            .collect();
        let summary = clock.summarize(&events, self.monthly, catalog);
        let mut value = json!(summary);
        clock.describe(&mut value, "account", self.monthly);
        // A record has one time and no session.
        value["totals"]["sessions"] = Value::Null;
        value["access_revision"] = json!(self.access);
        value["account_revision"] = json!(self.mark);
        let played: BTreeSet<_> = self
            .account
            .view
            .songs
            .iter()
            .map(|s| s.singer_id.as_str())
            .collect();
        let mut profiles: Vec<_> = names
            .iter()
            .filter(|(id, _)| played.contains(*id))
            .map(|(id, label)| (*label, self.handle(id)))
            .collect();
        profiles.sort();
        value["profiles"] = profiles
            .into_iter()
            .map(|(label, handle)| json!({"label":label,"handle":handle}))
            .collect();
        value["records"] = json!({
            "plays": events.iter().filter(|e| e.at <= clock.now).count(),
            "capped": self.account.view.songs.len() >= LIMIT,
            "delete_pending": self.account.pending_delete.is_some(),
        });
        let pending: BTreeSet<_> = self
            .account
            .pending_songs()
            .filter(|s| visible(&s.singer_id) && s.ended_at <= now)
            .map(|s| &s.event_id)
            .collect();
        value["sync"] = json!({"offline":self.offline,"pending":pending.len()});
        if let Some(at) = self.synced {
            value["sync"]["as_of"] = json!(at as f64 / 1000.0);
        }
        value
    }

    /// Whether the Host still may show what this read saw.
    fn check(&self, app: &AppState, identity: &Identity) -> Result<(), ApiError> {
        app.native_authorize(identity, true)?;
        let now = app.account_history()?;
        if now.account.is_none()
            || now.uid != Some(self.uid.as_str())
            || now.access != self.access
            || now.mark != self.mark
        {
            return Err(changed());
        }
        Ok(())
    }

    /// Check again, then add the titles known here.
    pub(super) fn publish(
        &self,
        app: &AppState,
        identity: &Identity,
        mut value: Value,
    ) -> Result<Value, ApiError> {
        self.check(app, identity)?;
        let mut wanted = BTreeSet::new();
        songs(&mut value, &mut |song| {
            wanted.extend(song["bvid"].as_str().map(str::to_owned));
        });
        let known = app.known_songs(&wanted);
        songs(&mut value, &mut |song| {
            if let Some(text) = song["bvid"].as_str().and_then(|id| known.get(id)) {
                name_song(song, text.title, text.owner_name, text.cover_url);
            }
        });
        Ok(value)
    }
}

/// Fill only what is still blank. Not every place shows the uploader. A song
/// that was once saved under its number still has no title.
fn name_song(song: &mut Value, title: &str, owner: &str, cover: &str) {
    let title = if song["bvid"] == title { "" } else { title };
    for (key, text) in [
        ("title", title),
        ("owner_name", owner),
        ("cover_url", cover),
    ] {
        if let Some(field) = song.get_mut(key)
            && *field == ""
        {
            *field = json!(text);
        }
    }
}

/// Every place of a summary that names a song.
fn songs(value: &mut Value, visit: &mut impl FnMut(&mut Value)) {
    for song in value["top_songs"].as_array_mut().into_iter().flatten() {
        visit(song);
    }
    for king in value["karaoke_king"].as_array_mut().into_iter().flatten() {
        visit(&mut king["favorite_song"]);
    }
    if value["night_owl"].is_object() {
        visit(&mut value["night_owl"]["song"]);
    }
}

#[cfg(test)]
mod tests;
