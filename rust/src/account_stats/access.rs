// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::Period;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Viewer {
    Host,
    Lan,
    Peer,
    Unadmitted,
    Audience,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Session,
    Account(Period),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denial {
    Forbidden,
    AccountUnavailable,
    AccessChanged,
}

/// Lan and Peer denote admitted members only. Use Unadmitted after loss of admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access {
    pub viewer: Viewer,
    pub account_ready: bool,
    pub shared: bool,
    /// Host invalidates this on grant, identity, session or peer changes.
    pub revision: u64,
}

/// Device history uses the Host's original API, outside the schema 2 parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitialView {
    Device,
    Scoped(View),
}

impl Access {
    pub fn initial(self) -> Option<InitialView> {
        match self.viewer {
            Viewer::Host if self.account_ready => {
                Some(InitialView::Scoped(View::Account(Period::All)))
            }
            Viewer::Host => Some(InitialView::Device),
            Viewer::Lan | Viewer::Peer => Some(InitialView::Scoped(View::Session)),
            Viewer::Audience | Viewer::Unadmitted => None,
        }
    }

    pub fn settings(self) -> bool {
        self.viewer == Viewer::Host
    }

    /// Run again before publishing a result computed outside the state lock.
    pub fn authorize(self, view: View, revision: u64) -> Result<(), Denial> {
        match (self.viewer, view) {
            (Viewer::Unadmitted | Viewer::Audience, _) => return Err(Denial::Forbidden),
            (Viewer::Lan | Viewer::Peer, View::Account(_))
                if !self.shared || !self.account_ready =>
            {
                return Err(Denial::Forbidden);
            }
            (Viewer::Host, View::Account(_)) if !self.account_ready => {
                return Err(Denial::AccountUnavailable);
            }
            _ => {}
        }
        if self.revision != revision {
            return Err(Denial::AccessChanged);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request<'a> {
    pub view: View,
    /// Opaque, unresolved handle. Only the authorized Host may look it up.
    pub singer: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestError {
    Denied(Denial),
    InvalidQuery,
    UpgradeRequired,
}

/// Decoded fields, with duplicates preserved. Never resolve a singer before admission.
pub fn request<'a>(
    access: Access,
    revision: u64,
    fields: &[(&str, &'a str)],
) -> Result<Request<'a>, RequestError> {
    use RequestError::*;
    let check = if fields.contains(&("scope", "account")) {
        View::Account(Period::All)
    } else {
        View::Session
    };
    access.authorize(check, revision).map_err(Denied)?;
    let (mut scope, mut range, mut singer) = (None, None, None);
    for &(name, value) in fields {
        let slot = match name {
            "scope" => &mut scope,
            "range" => &mut range,
            "singer" => &mut singer,
            _ => return Err(InvalidQuery),
        };
        if value.is_empty() || slot.replace(value).is_some() {
            return Err(InvalidQuery);
        }
    }
    let view = match (scope, range, singer) {
        (None, None | Some("all" | "30d"), None) => return Err(UpgradeRequired),
        (Some("session"), None, None) => View::Session,
        (Some("account"), Some("all"), _) => View::Account(Period::All),
        (Some("account"), Some("30d"), _) => View::Account(Period::Last30Days),
        _ => return Err(InvalidQuery),
    };
    Ok(Request { view, singer })
}
