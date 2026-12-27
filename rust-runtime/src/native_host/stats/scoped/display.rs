// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Optional display data for a live Host ranking. No queue, sync wakeup,
//! provider credentials or per-song diagnostics.
use super::*;
use projection::DisplaySong;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

mod cache;
pub(in crate::native_host) use cache::Cache;
pub(super) type Hints = BTreeMap<String, Option<DisplaySong>>;

fn valid(id: &str) -> bool {
    id.len() == 12 && id.starts_with("BV") && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    access_revision: String,
    account_revision: String,
    range: String,
    singer: Option<String>,
    bvids: Vec<String>,
}

impl Query {
    fn parse(body: Value) -> Result<Self, ApiError> {
        if body.get("singer").is_some_and(|s| !s.is_string()) {
            return Err(invalid());
        }
        let q: Self = serde_json::from_value(body).map_err(|_| invalid())?;
        let mut seen = BTreeSet::new();
        if !(1..=11).contains(&q.bvids.len())
            || !matches!(q.range.as_str(), "all" | "30d")
            || q.bvids.iter().any(|id| !valid(id) || !seen.insert(id))
        {
            return Err(invalid());
        }
        Ok(q)
    }

    fn check(&self, app: &AppState, id: &Identity) -> Result<(), ApiError> {
        app.native_authorize(id, true)?;
        let (access, token) = if app.stats_enabled() {
            let c = app.stats_capability(true)?;
            (
                c["access_revision"].as_str().unwrap_or_default().to_owned(),
                c["account_revision"].as_str().map(str::to_owned),
            )
        } else {
            let c = app.account_history()?;
            (c.access.to_string(), c.account.map(|_| c.token))
        };
        if access != self.access_revision {
            return Err(changed());
        }
        match token {
            None => Err(denied(Denial::AccountUnavailable)),
            Some(t) if t != self.account_revision => Err(changed()),
            _ => Ok(()),
        }
    }

    fn read<'a>(&self, app: &mut AppState, id: &'a Identity) -> Result<Read<'a>, ApiError> {
        self.check(app, id)?;
        let mut fields = vec![("scope", "account"), ("range", self.range.as_str())];
        if let Some(handle) = &self.singer {
            fields.push(("singer", handle));
        }
        let pending = if app.stats_enabled() {
            prepare_read(app, Viewer::Host, None, &fields, false)?
        } else {
            fields.push(("access_revision", &self.access_revision));
            history::History::prepare(app, &fields)?
        };
        Ok(Read {
            caller: Caller::Http(id),
            binding: Binding::Host,
            pending,
        })
    }

    fn ranked(
        &self,
        app: &AppState,
        reply: Reply<'_>,
        cache: &super::Cache,
    ) -> Result<Hints, ApiError> {
        let blocked: BTreeSet<_> = reply
            .rendered
            .hints
            .iter()
            .filter(|(_, v)| v.is_none())
            .map(|(bv, _)| bv.clone())
            .collect();
        let mut value = reply.publish(app, cache)?;
        let mut ranked = Hints::new();
        projection::visit(&mut value, |row, bv| {
            let song = if blocked.contains(bv) {
                None
            } else {
                let mut song = DisplaySong::default();
                song.fill(
                    text(&row["title"]),
                    text(&row["owner_name"]),
                    text(&row["cover_url"]),
                );
                if song.title == bv {
                    song.title.clear();
                }
                Some(song)
            };
            ranked.insert(bv.to_owned(), song);
        });
        if self.bvids.iter().any(|bv| !ranked.contains_key(bv)) {
            return Err(invalid());
        }
        Ok(ranked)
    }

    fn response(
        &self,
        app: &AppState,
        id: &Identity,
        ranked: &Hints,
        delay: u64,
    ) -> Result<Value, ApiError> {
        self.check(app, id)?;
        let mut songs = Vec::new();
        let mut pending = Vec::new();
        for bv in &self.bvids {
            if let Some(Some(song)) = ranked.get(bv) {
                if song.title.is_empty() {
                    pending.push(bv);
                } else {
                    songs.push(json!({
                        "bvid":bv, "title":song.title,
                        "owner_name":song.owner, "cover_url":song.cover
                    }));
                }
            }
        }
        Ok(
            json!({"access_revision":self.access_revision,"account_revision":self.account_revision,
            "songs":songs,"pending":pending,"retry_after_ms":if pending.is_empty(){0}else{delay.max(1)}}),
        )
    }
}

pub(in crate::native_host) fn http(
    context: &HostContext,
    id: &Identity,
    query: &str,
    body: Value,
) -> Result<Value, ApiError> {
    serve(context, id, query, body, lookup)
}

pub(in crate::native_host) fn serve(
    context: &HostContext,
    id: &Identity,
    query: &str,
    body: Value,
    fetch: impl FnOnce(&str) -> Result<Value, crate::bilibili_service::BilibiliServiceError>,
) -> Result<Value, ApiError> {
    with_app(|app| app.native_authorize(id, true))?;
    if !query.is_empty() {
        return Err(invalid());
    }
    let q = Query::parse(body)?;
    let read = with_app(|app| q.read(app, id))?;
    let cache = &context.stats;
    let mut reply = read.render(&cache.scoped)?;
    reply.rendered.load_hints(context);
    let mut ranked = with_app(|app| {
        q.check(app, id)?;
        q.ranked(app, reply, &cache.scoped)
    })?;
    let delay = cache
        .display
        .resolve(&context.cache_root, &q.bvids, &mut ranked, |bv| {
            classify(bv, fetch(bv))
        });
    with_app(|app| {
        if context.stop.load(Ordering::Acquire) {
            return Err(changed());
        }
        q.response(app, id, &ranked, delay)
    })
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

enum ResultKind {
    Found(DisplaySong),
    Missing,
    Retry,
    Limited,
}

fn classify(
    bv: &str,
    result: Result<Value, crate::bilibili_service::BilibiliServiceError>,
) -> ResultKind {
    let payload = match result {
        Ok(p) => p,
        Err(e)
            if matches!(e.status_code, Some(412 | 429))
                || e.kind == "risk_control"
                || matches!(e.api_code, Some(-352 | -412 | -509 | -799 | 412 | 429)) =>
        {
            return ResultKind::Limited;
        }
        Err(e)
            if matches!(e.status_code, Some(404 | 410))
                || matches!(e.api_code, Some(-400 | -403 | -404 | 62002 | 62004 | 62012)) =>
        {
            return ResultKind::Missing;
        }
        Err(_) => return ResultKind::Retry,
    };
    let data = &payload["data"];
    if data.get("v_voucher").is_some() {
        return ResultKind::Limited;
    }
    if payload["code"] != 0 || data["bvid"] != bv {
        return ResultKind::Retry;
    }
    let mut song = DisplaySong::default();
    song.fill(
        text(&data["title"]),
        text(&data["owner"]["name"]),
        text(&data["pic"]),
    );
    if song.title.is_empty() || song.title == bv {
        ResultKind::Missing
    } else {
        ResultKind::Found(song)
    }
}

#[cfg(not(test))]
fn lookup(bv: &str) -> Result<Value, crate::bilibili_service::BilibiliServiceError> {
    crate::bilibili_service::BilibiliHttpClient::for_video(
        "",
        crate::native_video::USER_AGENT,
        "https://www.bilibili.com/",
        5000,
    )
    .and_then(|client| {
        client.get_video_json(&format!("{}?bvid={bv}", crate::native_video::VIEW_ENDPOINT))
    })
}

#[cfg(test)]
fn lookup(_: &str) -> Result<Value, crate::bilibili_service::BilibiliServiceError> {
    Ok(Value::Null)
}

#[test]
fn song_display_uses_v2_ranking_without_triggering_a_pull() {
    let (mut app, lan, _) = super::super::tests::display::library(10);
    let id = Identity {
        token: "test-host".into(),
        client: "fixture".into(),
        loopback: true,
    };
    let c = app.stats_capability(true).unwrap();
    let q = Query::parse(json!({
        "access_revision":c["access_revision"],"account_revision":c["account_revision"],
        "range":"all","bvids":["BV0000000001","BV0000000003"]
    }))
    .unwrap();
    let cache = super::Cache::default();
    assert!(q.read(&mut app, &lan).is_err());
    let reply = q.read(&mut app, &id).unwrap().render(&cache).unwrap();
    let rows = q.ranked(&app, reply, &cache).unwrap();
    let next = q.read(&mut app, &id).unwrap().render(&cache).unwrap();
    assert!(next.hit(), "rank validation should reuse the summary");
    let response = q.response(&app, &id, &rows, 1000).unwrap();
    assert_eq!(response["songs"][0]["title"], "Room title");
    assert_eq!(response["pending"], json!(["BV0000000003"]));
    assert!(
        !app.stats_v2_store().unwrap().accounts["42"]
            .delivery
            .needs_pull
    );
}
