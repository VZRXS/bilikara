// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Protocol of the Host page. The Files picker is the only way to name an
//! original. In particular, never forward a page-supplied command verbatim.
use bilikara_runtime::native_host::{Selection, local_source::Cancel};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

pub(super) type Answer = Result<Value, &'static str>;

#[derive(Deserialize)]
struct Header {
    id: String,
}

#[derive(Deserialize)]
struct Request {
    id: String,
    #[serde(flatten)]
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Document {},
    Pick { kind: String },
}

pub(super) enum Action {
    Document,
    Pick(Choice),
    Invalid,
}

pub(super) struct Choice {
    pub kind: Selection,
}

impl Operation {
    fn action(self, id: &str) -> Action {
        match self {
            Self::Document {} if id == "document" => Action::Document,
            Self::Pick { kind } => match kind.as_str() {
                "file" => Action::Pick(Choice {
                    kind: Selection::Files,
                }),
                "folder" => Action::Pick(Choice {
                    kind: Selection::Tree,
                }),
                _ => Action::Invalid,
            },
            _ => Action::Invalid,
        }
    }
}

pub(super) fn parse(body: &str) -> Option<(String, Action)> {
    let (id, action) = match serde_json::from_str::<Request>(body) {
        Ok(Request { id, operation }) if body.encode_utf16().count() <= 4096 => {
            let action = operation.action(&id);
            (id, action)
        }
        _ => (
            serde_json::from_str::<Header>(body).ok()?.id,
            Action::Invalid,
        ),
    };
    ((1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .then_some((id, action))
}

/// WK can evaluate the reply after navigation. Check the platform's own
/// document at execution time too, even if both pages used "video-1".
pub(super) fn script(document: &str, id: &str, answer: Answer) -> String {
    let reply = match answer {
        Ok(data) => json!({"id":id,"ok":true,"data":data}),
        Err(code) => json!({"id":id,"ok":false,"code":public_code(code)}),
    };
    let text = json!(reply.to_string());
    let document = json!(document);
    format!(
        "if(globalThis.BilikaraIosPlatform?.available?.() && globalThis.BilikaraIosPlatform.remoteMode.documentId()==={document}) globalThis.dispatchEvent(new CustomEvent('bilikara:local-video-reply',{{detail:{text}}}))"
    )
}

fn public_code(code: &str) -> &str {
    match code {
        "permission" | "permission_lost" | "forbidden" => "permission",
        "file_gone" | "local_missing" => "file_gone",
        "invalid_file" | "invalid_request" | "unseekable" => "invalid_file",
        "busy" | "too_many_files" | "overlap" => code,
        _ => "unavailable",
    }
}

struct Pending {
    ticket: u64,
    id: String,
    retired: Cancel,
}

#[derive(Default)]
pub(super) struct Requests {
    next: u64,
    pending: Option<Pending>,
    document: Option<String>,
    announced: bool,
}

impl Requests {
    fn retire_requests(&mut self) {
        if let Some(request) = self.pending.take() {
            request.retired.store(true, Ordering::Release);
        }
    }

    pub fn document(&self) -> Option<&str> {
        self.document.as_deref()
    }

    /// The platform retries its document-start handshake at DOMContentLoaded.
    /// The Files script may already have announced the new page by then.
    pub fn platform(&mut self, document: Option<&str>) {
        self.retire_requests();
        self.announced = self.announced && self.document.is_none() && document.is_some();
        self.document = document.map(str::to_owned);
    }

    pub fn announce(&mut self) {
        self.retire_requests();
        self.announced = true;
    }

    pub fn picking(&self) -> bool {
        self.pending.is_some()
    }

    pub fn admit(&mut self, id: &str) -> Result<(u64, Cancel), &'static str> {
        if !self.announced || self.document.is_none() {
            return Err("forbidden");
        }
        if self.picking() {
            return Err("busy");
        }
        self.next = self.next.checked_add(1).ok_or("busy")?;
        let retired = Cancel::default();
        self.pending = Some(Pending {
            ticket: self.next,
            id: id.to_owned(),
            retired: retired.clone(),
        });
        Ok((self.next, retired))
    }

    pub fn finish(&mut self, ticket: u64, answer: Answer) -> Option<(String, Answer)> {
        if self.pending.as_ref()?.ticket != ticket {
            return None;
        }
        let request = self.pending.take()?;
        request.retired.store(true, Ordering::Release);
        Some((request.id, answer))
    }
}
