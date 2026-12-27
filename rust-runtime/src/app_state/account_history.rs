// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Display-only v1 account state. No implicit pull and no new checkpoint fields.
use super::*;
use std::sync::Arc;

pub(crate) struct History<'a> {
    pub account: Option<&'a Arc<user_sync::Account>>,
    pub uid: Option<&'a str>,
    pub generation: u64,
    pub access: u64,
    pub revision: u64,
    pub token: String,
    pub status: &'static str,
    delete_pending: bool,
    pub offline: bool,
    pub as_of: Option<u64>,
}

impl History<'_> {
    pub(super) fn capability(&self) -> Value {
        let mut value = json!({"account":self.account.is_some(),"status":self.status,
                                "access_revision":self.access.to_string()});
        if self.account.is_some() {
            value["account_revision"] = json!(self.token);
        }
        if self.delete_pending {
            value["delete_pending"] = json!(true);
        }
        value
    }
}

impl AppState {
    pub(crate) fn account_history(&self) -> Result<History<'_>, crate::native_host::ApiError> {
        let sync = self.sync_store()?;
        let uid = sync.active.as_deref().filter(|_| sync.enabled());
        let mirror = uid.and_then(|id| sync.accounts.get(id));
        let as_of = uid.and_then(|id| sync.history_sync.get(id)).copied();
        let label = sync.label();
        let offline = label == "retry";
        let status = match label {
            "unconfigured" => "unconfigured",
            // The label calls it signed out, but the reader still has an account
            // and learns what brings it back.
            _ if sync.login_expired => "expired",
            "disabled" => "disabled",
            "conflict" => "conflict",
            "signedOut" => "signedOut",
            // The mirror lacks what this Host recorded since its upgrade.
            _ if self.stats_unsupported() => "unsupported",
            _ if mirror.is_some_and(|a| a.pending_delete.is_some()) => "deleting",
            "retry" => "retry",
            "pending" => "pending",
            _ if uid.is_none() => "signedOut",
            _ if mirror.is_none_or(|a| a.needs_pull) => "pending",
            _ => "ready",
        };
        // Empty v1 checkpoints have no durable proof of an earlier pull.
        // Never invent a successful empty restore from a default Account.
        let account = mirror.filter(|a| {
            a.pending_delete.as_deref() != Some("")
                && !matches!(
                    status,
                    "disabled"
                        | "unconfigured"
                        | "unsupported"
                        | "conflict"
                        | "signedOut"
                        | "expired"
                )
                && (status == "ready"
                    || as_of.is_some()
                    || !a.confirmed_singers.is_empty()
                    || !a.view.songs.is_empty())
        });
        let epoch = &self.native_session.state_epoch;
        let generation = sync.generation;
        let hash = Sha256::digest(format!("account-history/{epoch}/{generation}"));
        let access = u64::from_be_bytes(hash[..8].try_into().unwrap()) >> 1;
        let revision = self.stats_mirror_revision();
        Ok(History {
            uid,
            account,
            generation,
            access,
            revision,
            status,
            delete_pending: status == "deleting"
                && mirror.is_some_and(|a| a.pending_delete.as_deref() != Some("")),
            offline,
            as_of,
            token: self
                .native_session
                .stats_revisions
                .history(epoch, generation),
        })
    }
}
