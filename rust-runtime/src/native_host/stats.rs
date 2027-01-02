// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

pub(crate) mod scoped;
#[cfg(test)]
mod tests;
use super::*;
use crate::app_state::native_session::RecordScope;
use crate::{app_state::play_stats, shared_catalog::gatcha};
use chrono::{Local, TimeZone};
use std::sync::Mutex;

#[derive(PartialEq)]
struct Key {
    revision: u64,
    index: Option<(String, u64)>,
    day: chrono::NaiveDate,
    timezone: String,
    offset: i32,
}
pub(super) struct Cached {
    key: Key,
    // None preserves the same snapshot and timestamps for network-only libraries.
    local_visibility: Option<bool>,
    created: f64,
    expires_after: f64,
    value: Value,
}
// One entry per period, owned by this Host lifetime.
#[derive(Default)]
pub(super) struct Cache {
    legacy: Mutex<[Option<Cached>; 2]>,
    scoped: scoped::Cache,
    pub(super) display: scoped::display::Cache,
}

fn is_scoped(query: &str) -> bool {
    url::form_urlencoded::parse(query.as_bytes()).any(|(k, _)| k == "scope")
}

pub(super) fn upgrade_required() -> ApiError {
    ApiError::new(426, "stats_upgrade_required", "Upgrade required")
}

pub(super) fn http(context: &HostContext, id: &Identity, query: &str) -> Result<Value, ApiError> {
    // Authenticate the device view before touching its archive cache. Until v2
    // is admitted, only a Host account request takes the mirror path.
    if let Some(read) = with_app(|app| {
        let scoped = is_scoped(query);
        let has_scope = |name: &str| {
            url::form_urlencoded::parse(query.as_bytes()).any(|(k, v)| k == "scope" && v == name)
        };
        if app.stats_enabled() {
            if (!scoped || has_scope("device")) && !app.native_authorize(id, false)? {
                return Err(upgrade_required());
            }
        } else if !scoped || !has_scope("account") || !app.native_authorize(id, false)? {
            return Ok(None);
        }
        scoped.then(|| scoped::http(app, id, query)).transpose()
    })? {
        return read.finish(context);
    }
    let scope = with_app(|app| Ok(app.record_scope(app.native_authorize(id, false)?)))?;
    let report = device_summary(context, query, scope)?;
    // A cache hit can also have waited behind another report. Recheck
    // after leaving the cache lock, as for a rendered playlist export.
    with_app(|app| publish_device(app, id, scope, report))
}

fn publish_device(
    app: &crate::app_state::AppState,
    id: &Identity,
    scope: RecordScope,
    (summary, has_local): (Value, bool),
) -> Result<Value, ApiError> {
    let current = app.record_scope(app.native_authorize(id, false)?);
    if has_local && current != scope {
        return Err(ApiError::new(409, "access_changed", "统计权限已变更"));
    }
    Ok(summary)
}

pub(super) fn read(
    context: &HostContext,
    query: &str,
    scope: RecordScope,
) -> Result<Value, ApiError> {
    device_summary(context, query, scope).map(|(summary, _)| summary)
}

fn device_summary(
    context: &HostContext,
    query: &str,
    scope: RecordScope,
) -> Result<(Value, bool), ApiError> {
    let mut monthly = None;
    for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if name != "range" || monthly.is_some() {
            return Err(ApiError::invalid("Invalid stats query"));
        }
        monthly = Some(match value.as_ref() {
            "all" => false,
            "30d" => true,
            _ => return Err(ApiError::invalid("Invalid stats range")),
        });
    }
    let monthly = monthly.unwrap_or(false);
    let mut cache = context
        .stats
        .legacy
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let slot = &mut cache[usize::from(monthly)];
    let clock = Local::now();
    let now = clock.timestamp_micros() as f64 / 1_000_000.0;
    let catalog = gatcha::local_snapshot();
    let offset = clock.offset().local_minus_utc();
    let timezone = iana_time_zone::get_timezone().unwrap_or_else(|_| clock.offset().to_string());
    let (key, events) = with_app(|app| {
        let key = Key {
            revision: app.stats_revision()?,
            day: clock.date_naive(),
            timezone,
            offset,
            index: catalog.as_ref().map(|s| {
                let (name, v) = s.version();
                (name.to_owned(), v)
            }),
        };
        let hit = slot.as_ref().is_some_and(|v| {
            v.key == key
                && v.local_visibility
                    .is_none_or(|visible| visible == scope.includes_local())
                && now >= v.created
                && now <= v.expires_after
        });
        Ok((key, (!hit).then(|| app.stats_events_for(scope))))
    })?;
    let Some((mut events, has_local)) = events else {
        let hit = slot.as_ref().unwrap();
        return Ok((hit.value.clone(), hit.local_visibility.is_some()));
    };
    for e in &mut events {
        e.singer_key = play_stats::singer_key(&e.singer_name);
    }
    let summary = play_stats::summarize(
        &events,
        now,
        monthly,
        |at| {
            Local
                .timestamp_opt(at.floor() as i64, 0)
                .single()
                .map_or(offset, |d| d.offset().local_minus_utc())
        },
        catalog.is_some(),
        |id| catalog.as_ref()?.tags(id),
    );
    let mut value = json!(summary);
    value["scope"] = json!("device");
    value["range"] = json!(if monthly { "30d" } else { "all" });
    value["to"] = json!(now);
    value["generated_at"] = json!(now);
    value["timezone"] = json!(key.timezone);
    value["utc_offset_minutes"] = json!(offset / 60);
    value["counting"] =
        json!({"threshold_only":true,"merge_pages":true,"day_boundary_local":"05:00"});
    *slot = Some(Cached {
        key,
        local_visibility: has_local.then_some(scope.includes_local()),
        created: now,
        expires_after: summary.expires_after,
        value: value.clone(),
    });
    Ok((value, has_local))
}
