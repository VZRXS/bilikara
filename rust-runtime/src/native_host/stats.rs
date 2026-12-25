pub(super) mod account;

use super::*;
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
    created: f64,
    expires_after: f64,
    value: Value,
}
/// Owned by this Host lifetime.
#[derive(Default)]
pub(super) struct Cache {
    // One entry per period of the device scope.
    summaries: Mutex<[Option<Cached>; 2]>,
    pub(super) titles: account::titles::Titles,
}

/// The wall clock and time zone of one summary.
struct Clock {
    now: f64,
    day: chrono::NaiveDate,
    offset: i32,
    timezone: String,
}

impl Clock {
    fn local() -> Self {
        let clock = Local::now();
        Self {
            now: clock.timestamp_micros() as f64 / 1_000_000.0,
            day: clock.date_naive(),
            offset: clock.offset().local_minus_utc(),
            timezone: iana_time_zone::get_timezone().unwrap_or_else(|_| clock.offset().to_string()),
        }
    }

    fn summarize<'a>(
        &self,
        events: &'a [play_stats::Event],
        monthly: bool,
        catalog: Option<&'a gatcha::Snapshot>,
    ) -> play_stats::Summary<'a> {
        play_stats::summarize(
            events,
            self.now,
            monthly,
            |at| {
                Local
                    .timestamp_opt(at.floor() as i64, 0)
                    .single()
                    .map_or(self.offset, |d| d.offset().local_minus_utc())
            },
            catalog.is_some(),
            |id| catalog?.tags(id),
        )
    }

    fn describe(&self, value: &mut Value, scope: &str, monthly: bool) {
        value["scope"] = json!(scope);
        value["range"] = json!(if monthly { "30d" } else { "all" });
        value["to"] = json!(self.now);
        value["generated_at"] = json!(self.now);
        value["timezone"] = json!(self.timezone);
        value["utc_offset_minutes"] = json!(self.offset / 60);
        value["counting"] =
            json!({"threshold_only":true,"merge_pages":true,"day_boundary_local":"05:00"});
    }
}

pub(super) fn http(
    context: &HostContext,
    identity: &Identity,
    query: &str,
) -> Result<Value, ApiError> {
    if account::requested(query)
        && let Some(read) = with_app(|app| account::prepare(app, identity, query))?
    {
        let catalog = gatcha::local_snapshot();
        let value = read.summary(&Clock::local(), catalog.as_ref());
        let mut value = with_app(|app| read.publish(app, identity, value))?;
        let titles = &context.stats.titles;
        titles.fill(&context.cache_root, catalog.as_ref(), &mut value);
        return Ok(value);
    }
    read(context, query)
}

pub(super) fn read(context: &HostContext, query: &str) -> Result<Value, ApiError> {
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
        .summaries
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let slot = &mut cache[usize::from(monthly)];
    let clock = Clock::local();
    let now = clock.now;
    let catalog = gatcha::local_snapshot();
    let (key, events) = with_app(|app| {
        let key = Key {
            revision: app.stats_revision()?,
            day: clock.day,
            timezone: clock.timezone.clone(),
            offset: clock.offset,
            index: catalog.as_ref().map(|s| {
                let (name, v) = s.version();
                (name.to_owned(), v)
            }),
        };
        let hit = slot
            .as_ref()
            .is_some_and(|v| v.key == key && now >= v.created && now <= v.expires_after);
        Ok((key, (!hit).then(|| app.stats_events())))
    })?;
    let Some(mut events) = events else {
        return Ok(slot.as_ref().unwrap().value.clone());
    };
    for e in &mut events {
        e.singer_key = play_stats::singer_key(&e.singer_name);
    }
    let summary = clock.summarize(&events, monthly, catalog.as_ref());
    let mut value = json!(summary);
    clock.describe(&mut value, "device", monthly);
    *slot = Some(Cached {
        key,
        created: now,
        expires_after: summary.expires_after,
        value: value.clone(),
    });
    Ok(value)
}
