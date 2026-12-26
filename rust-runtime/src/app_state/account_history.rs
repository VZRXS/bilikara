//! What the signed-in Host may show of its own account. It reads the records
//! that account sync already keeps here and starts no request of its own.
use super::user_sync::{Account, Rows};
use super::{AppState, AppStateData};
use crate::native_host::ApiError;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) struct History<'a> {
    /// Present only while the records may be shown.
    pub account: Option<&'a Arc<Account>>,
    pub uid: Option<&'a str>,
    /// Changes with the login, the sync switch and the Host process.
    pub access: String,
    /// Changes with the records that a summary shows.
    pub mark: String,
    pub offline: bool,
    /// Milliseconds of the last successful sync in this process.
    pub synced: Option<u64>,
    status: &'static str,
    deleting_one: bool,
}

/// Text of a song that this Host has already seen.
#[derive(Default)]
pub(crate) struct SongText<'a> {
    pub title: &'a str,
    pub owner_name: &'a str,
    pub cover_url: &'a str,
}

impl History<'_> {
    pub(super) fn capability(&self) -> Value {
        let mut value = json!({"account":self.account.is_some(),"status":self.status,
            "access_revision":self.access});
        if self.account.is_some() {
            value["account_revision"] = json!(self.mark);
        }
        if self.deleting_one {
            value["delete_pending"] = json!(true);
        }
        value
    }
}

impl AppState {
    pub(crate) fn account_history(&self) -> Result<History<'_>, ApiError> {
        let sync = self.sync_store()?;
        let uid = sync.active.as_deref().filter(|_| sync.enabled());
        let account = uid.and_then(|id| sync.accounts.get(id));
        let synced = uid.and_then(|id| sync.history_sync.get(id)).copied();
        let label = sync.label();
        let deleting = account.and_then(|a| a.pending_delete.as_deref());
        let status = match label {
            "unconfigured" => "unconfigured",
            // The label calls it signed out, but the reader still has an account
            // and learns what brings it back.
            _ if sync.login_expired => "expired",
            "disabled" => "disabled",
            "conflict" => "conflict",
            "signedOut" => "signedOut",
            _ if deleting.is_some() => "deleting",
            "retry" => "retry",
            "pending" => "pending",
            _ if uid.is_none() => "signedOut",
            _ if account.is_none_or(|a| a.needs_pull) => "pending",
            _ => "ready",
        };
        let readable = account.filter(|a| {
            // An empty key clears the whole account.
            deleting != Some("")
                && !matches!(
                    status,
                    "disabled" | "unconfigured" | "conflict" | "signedOut" | "expired"
                )
                // Before the first restore an empty account proves nothing.
                && (status == "ready"
                    || synced.is_some()
                    || !a.confirmed_singers.is_empty()
                    || !a.view.songs.is_empty())
        });
        let epoch = &self.native_session.state_epoch;
        let digest = |text: String| {
            let bytes = Sha256::digest(text);
            u128::from_be_bytes(bytes[..16].try_into().expect("digest length"))
        };
        Ok(History {
            account: readable,
            uid,
            access: (digest(format!("account-access/{epoch}/{}", sync.generation)) >> 65)
                .to_string(),
            mark: format!(
                "{:032x}",
                digest(format!(
                    "account-records/{epoch}/{}/{}",
                    sync.generation, self.native_session.account_records
                ))
            ),
            offline: label == "retry",
            synced,
            status,
            deleting_one: status == "deleting" && deleting.is_some_and(|id| !id.is_empty()),
        })
    }

    /// Called with every commit, before it replaces the current state.
    pub(super) fn note_account_records(&mut self, next: &AppStateData) {
        let Some(current) = &self.data else { return };
        let (before, after) = (&current.user_sync, &next.user_sync);
        if before.active != after.active
            || before.status != after.status
            || after.active.as_ref().is_some_and(|uid| {
                before.history_sync.get(uid) != after.history_sync.get(uid)
                    || !same_records(before.accounts.get(uid), after.accounts.get(uid))
            })
        {
            self.native_session.account_records += 1;
        }
    }

    /// Sync keeps no titles. Look in what this Host played, asked for or queued.
    pub(crate) fn known_songs<'a>(
        &'a self,
        wanted: &BTreeSet<String>,
    ) -> BTreeMap<&'a str, SongText<'a>> {
        let mut found = BTreeMap::<&str, SongText>::new();
        let Some(data) = &self.data else { return found };
        let mut add = |bvid: &'a str, title: &'a str, display: &'a str, owner, cover| {
            if !wanted.contains(bvid) {
                return;
            }
            let song = found.entry(bvid).or_default();
            let title = if title.trim().is_empty() {
                display
            } else {
                title
            };
            for (to, from) in [
                (&mut song.title, title),
                (&mut song.owner_name, owner),
                (&mut song.cover_url, cover),
            ] {
                if to.trim().is_empty() {
                    *to = from;
                }
            }
        };
        let archives = data.session_archives.iter().rev().map(|a| &a.items);
        for s in std::iter::once(&data.session_played)
            .chain(archives)
            .flat_map(|items| items.iter().rev())
        {
            add(
                &s.bvid,
                &s.title,
                &s.display_title,
                &s.owner_name,
                &s.cover_url,
            );
        }
        for s in data.current_item.iter().chain(&data.playlist) {
            add(
                &s.bvid,
                &s.title,
                &s.display_title,
                &s.owner_name,
                &s.cover_url,
            );
        }
        for h in &data.history {
            // Both forms of the key name the video before its page.
            if let Some((bvid, _)) = h.key.split_once(":p").or_else(|| h.key.split_once("_p")) {
                add(bvid, &h.title, &h.display_title, &h.owner_name, "");
            }
        }
        found
    }
}

fn same_records(a: Option<&Arc<Account>>, b: Option<&Arc<Account>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            Arc::ptr_eq(a, b)
                || (a.pending_delete == b.pending_delete
                    && a.disabled == b.disabled
                    && a.needs_pull == b.needs_pull
                    && a.pending_songs().eq(b.pending_songs())
                    && a.view.songs == b.view.songs
                    && same_played_names(&a.view, &b.view))
        }
        _ => false,
    }
}

// Every request reorders the singers, but a summary names only those with
// plays. Compare the short name lists before walking the songs again.
fn same_played_names(a: &Rows, b: &Rows) -> bool {
    fn names(rows: &Rows) -> BTreeMap<&str, &str> {
        rows.singers
            .iter()
            .map(|s| (s.singer_id.as_str(), s.display_name.as_str()))
            .collect()
    }
    let (before, after) = (names(a), names(b));
    before == after
        || a.songs.iter().all(|song| {
            let id = song.singer_id.as_str();
            before.get(id) == after.get(id)
        })
}
