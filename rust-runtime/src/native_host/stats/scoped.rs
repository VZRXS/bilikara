// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The peer relay is a transport, never a Host principal. Freeze a read under
//! AppState, aggregate outside it and check the same lease even on cache hits.
use super::super::*;
use super::RecordScope;
use crate::{
    app_state::{
        AppState,
        stats_v2::{self, access},
    },
    shared_catalog::gatcha,
};
use bilikara_rust::account_stats::{self as policy, Denial, Period, RequestError, View, Viewer};
use chrono::Local;
use std::sync::Mutex;

pub(in crate::native_host) mod display;
mod history;
mod projection;
// A peer is authenticated by the typed dispatch while AppState is locked.
// The loopback identity relaying the request is never its statistics principal.
#[derive(Clone, Copy)]
enum Caller<'a> {
    Http(&'a Identity),
    Peer(&'a str),
}
#[derive(PartialEq)]
enum Binding {
    Host,
    Lan(Option<(String, String, u64)>),
    Peer((u64, String, Option<String>)),
}
impl Caller<'_> {
    fn bind(self, app: &AppState) -> Result<(Viewer, Binding), ApiError> {
        Ok(match self {
            Self::Http(id) if app.native_authorize(id, false)? => (Viewer::Host, Binding::Host),
            Self::Http(id) => (Viewer::Lan, Binding::Lan(app.native_ktv_identity(id))),
            Self::Peer(id) => (
                Viewer::Peer,
                Binding::Peer(
                    app.stats_peer_binding(id)
                        .ok_or_else(|| denied(Denial::Forbidden))?,
                ),
            ),
        })
    }
}
pub(in crate::native_host) struct Read<'a> {
    caller: Caller<'a>,
    binding: Binding,
    pending: Pending,
}
impl<'a> Read<'a> {
    fn start(
        app: &mut AppState,
        caller: Caller<'a>,
        revision: Option<u64>,
        fields: &[(&str, &str)],
    ) -> Result<Self, ApiError> {
        let (viewer, binding) = caller.bind(app)?;
        let pending = if viewer == Viewer::Host && !app.stats_enabled() {
            history::History::prepare(app, fields)?
        } else {
            prepare(app, viewer, revision, fields)?
        };
        Ok(Self {
            caller,
            binding,
            pending,
        })
    }
    pub(super) fn render(self, cache: &Cache) -> Result<Reply<'a>, ApiError> {
        let rendered = render(cache, self.pending)?;
        Ok(Reply {
            caller: self.caller,
            binding: self.binding,
            rendered,
        })
    }
    pub(in crate::native_host) fn finish(self, context: &HostContext) -> Result<Value, ApiError> {
        let cache = &context.stats.scoped;
        let mut reply = self.render(cache)?;
        reply.rendered.load_hints(context);
        with_app(|app| {
            if context.stop.load(Ordering::Acquire) {
                return Err(changed());
            }
            reply.publish(app, cache)
        })
    }
}
pub(super) struct Reply<'a> {
    caller: Caller<'a>,
    binding: Binding,
    rendered: Rendered,
}
impl Reply<'_> {
    #[cfg(test)]
    pub(super) fn hit(&self) -> bool {
        self.rendered.replacement.is_none()
    }
    pub(super) fn publish(self, app: &AppState, cache: &Cache) -> Result<Value, ApiError> {
        if self.caller.bind(app)?.1 != self.binding {
            return Err(changed());
        }
        self.rendered.finish(app, cache)
    }
}

pub(in crate::native_host) fn http<'a>(
    app: &mut AppState,
    id: &'a Identity,
    query: &str,
) -> Result<Read<'a>, ApiError> {
    let pairs = url::form_urlencoded::parse(query.as_bytes()).collect::<Vec<_>>();
    let fields = pairs
        .iter()
        .map(|(k, v)| (k.as_ref(), v.as_ref()))
        .collect::<Vec<_>>();
    Read::start(app, Caller::Http(id), None, &fields)
}
pub(in crate::native_host) fn peer<'a>(
    app: &mut AppState,
    id: &'a str,
    effect: &Value,
) -> Result<Read<'a>, ApiError> {
    let fields = ["scope", "range", "singer"]
        .into_iter()
        .filter_map(|k| effect[k].as_str().map(|v| (k, v)))
        .collect::<Vec<_>>();
    let revision = effect["access_revision"]
        .as_str()
        .and_then(|v| v.parse().ok())
        .ok_or_else(invalid)?;
    Read::start(app, Caller::Peer(id), Some(revision), &fields)
}
fn invalid() -> ApiError {
    ApiError::new(400, "invalid_stats_query", "Invalid stats query")
}
fn changed() -> ApiError {
    ApiError::new(409, "access_changed", "Statistics access changed")
}
fn denied(d: Denial) -> ApiError {
    match d {
        Denial::Forbidden => ApiError::new(403, "stats_forbidden", "Statistics unavailable"),
        Denial::AccountUnavailable => {
            ApiError::new(503, "account_unavailable", "Account statistics unavailable")
        }
        Denial::AccessChanged => changed(),
    }
}
fn query_error(e: RequestError) -> ApiError {
    match e {
        RequestError::Denied(d) => denied(d),
        RequestError::InvalidQuery => invalid(),
        RequestError::UpgradeRequired => {
            ApiError::new(426, "stats_upgrade_required", "Upgrade required")
        }
    }
}

#[derive(Clone, PartialEq)]
struct Version {
    session: u64,
    room: String,
    generation: u64,
    revision: u64,
    access: u64,
}
impl From<&access::Context<'_>> for Version {
    fn from(c: &access::Context<'_>) -> Self {
        Self {
            session: c.session,
            room: c.store.room.session_id.clone(),
            generation: c.generation,
            revision: c.store.revision,
            access: c.access.revision,
        }
    }
}
fn record_scope(app: &AppState, viewer: Viewer) -> RecordScope {
    match viewer {
        Viewer::Host => RecordScope::Host,
        Viewer::Lan => app.record_scope(false),
        Viewer::Peer | Viewer::Unadmitted | Viewer::Audience => RecordScope::Public,
    }
}

struct Pending {
    records: RecordScope,
    mirror: Option<history::Mirror>,
    local_revision: Option<u64>,
    viewer: Viewer,
    version: Version,
    view: View,
    singer: Option<String>,
    room: Option<Arc<stats_v2::Room>>,
    history: Option<history::History>,
    account: Option<(String, Arc<stats_v2::Account>)>,
}
impl Pending {
    fn check(&self, app: &AppState) -> Result<(), ApiError> {
        if let Some(history) = &self.history {
            return history.check(app, self.version.access);
        }
        let viewer = self.viewer;
        if self.records != record_scope(app, viewer)
            && self.view == View::Session
            && self.room.as_ref().is_some_and(|room| {
                room.rows
                    .values()
                    .any(|r| bilikara_rust::media_source::is_local_key(&r.key))
            })
        {
            return Err(changed());
        }
        let c = app.stats_context(viewer)?;
        c.access
            .authorize(self.view, self.version.access)
            .map_err(denied)?;
        if self
            .local_revision
            .is_some_and(|v| v != app.stats_mirror_revision())
            || self.version != Version::from(&c)
            || self.account.as_ref().is_some_and(|(uid, account)| {
                c.uid != Some(uid.as_str()) || c.account.is_none_or(|a| a.epoch != account.epoch)
            })
        {
            return Err(changed());
        }
        Ok(())
    }
}

fn prepare(
    app: &mut AppState,
    viewer: Viewer,
    revision: Option<u64>,
    fields: &[(&str, &str)],
) -> Result<Pending, ApiError> {
    prepare_read(app, viewer, revision, fields, true)
}

fn prepare_read(
    app: &mut AppState,
    viewer: Viewer,
    revision: Option<u64>,
    fields: &[(&str, &str)],
    refresh: bool,
) -> Result<Pending, ApiError> {
    let c = app.stats_context(viewer)?;
    let mut access = c.access;
    let expected = revision.unwrap_or(access.revision);
    // A signed-out Host can still see syntax errors. A denied Remote cannot
    // use syntax or singer lookup to distinguish account states.
    if viewer == Viewer::Host {
        access.account_ready = true;
    }
    let request = policy::request(access, expected, fields).map_err(query_error)?;
    c.access.authorize(request.view, expected).map_err(denied)?;
    if refresh && viewer == Viewer::Host && matches!(request.view, View::Account(_)) {
        app.stats_refresh(c.generation, (now() * 1000.0) as u64)
            .map_err(|_| changed())?;
    }
    let c = app.stats_context(viewer)?;
    let local_revision = (viewer == Viewer::Host && matches!(request.view, View::Account(_)))
        .then(|| app.stats_mirror_revision());
    let mut mirror = None;
    let (account, singer) = match request.view {
        View::Session => (None, None),
        View::Account(_) => {
            let a = c.account.ok_or_else(changed)?;
            let uid = c.uid.ok_or_else(changed)?;
            if local_revision.is_some() {
                mirror = app
                    .sync_store()?
                    .accounts
                    .get(uid)
                    .map(|v1| history::Mirror::capture(v1.clone(), Some(a)));
            }
            let singer = request
                .singer
                .map(|s| {
                    access::lookup(a, expected, s)
                        .or_else(|| mirror.as_ref()?.lookup(expected, s))
                        .ok_or_else(invalid)
                })
                .transpose()?;
            (Some((uid.to_owned(), a.clone())), singer)
        }
    };
    Ok(Pending {
        records: record_scope(app, viewer),
        mirror,
        local_revision,
        viewer,
        version: Version::from(&c),
        view: request.view,
        singer,
        room: Some(c.store.room.clone()),
        history: None,
        account,
    })
}

#[derive(PartialEq)]
struct Key {
    include_local: bool,
    local_revision: Option<u64>,
    version: Version,
    uid: Option<String>,
    history_token: Option<String>,
    view: View,
    singer: Option<String>,
    index: Option<(String, u64)>,
    day: chrono::NaiveDate,
    timezone: String,
    offset: i32,
}
pub(super) struct Cached {
    key: Key,
    created: u64,
    expires: Option<u64>,
    value: Arc<Value>,
}
// One bounded entry per view. Never cache peer-specific cover URLs.
pub(super) type Cache = Mutex<[Option<Cached>; 5]>;

// Only authenticated adapters may supply a Viewer. They must verify the
// live transport binding again when accepting the result under AppState.
fn render(cache: &Cache, pending: Pending) -> Result<Rendered, ApiError> {
    let clock = Local::now();
    let now = clock.timestamp_millis() as u64;
    let catalog = gatcha::local_snapshot();
    let key = Key {
        include_local: pending.view == View::Session && pending.records.includes_local(),
        local_revision: pending.local_revision,
        version: pending.version.clone(),
        history_token: pending.history.as_ref().map(|h| h.token.clone()),
        uid: pending
            .account
            .as_ref()
            .map(|(uid, _)| uid.clone())
            .or_else(|| pending.history.as_ref().map(|h| h.uid.clone())),
        view: pending.view,
        singer: pending.singer.clone(),
        day: clock.date_naive(),
        offset: clock.offset().local_minus_utc(),
        timezone: iana_time_zone::get_timezone().unwrap_or_else(|_| clock.offset().to_string()),
        index: catalog.as_ref().map(|s| {
            let (name, v) = s.version();
            (name.to_owned(), v)
        }),
    };
    // V2 Host account slots may include the private v1 mirror. Remote slots never do.
    let slot = usize::from(key.local_revision.is_some()) * 2
        + match key.view {
            View::Session => 0,
            View::Account(Period::All) => 1,
            View::Account(Period::Last30Days) => 2,
        };
    let hit = {
        let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
        for entry in cache.iter_mut() {
            if entry.as_ref().is_some_and(|v| v.key.version != key.version) {
                *entry = None;
            }
        }
        cache[slot]
            .as_ref()
            .filter(|v| v.key == key && now >= v.created && v.expires.is_none_or(|t| now < t))
            .map(|v| v.value.clone())
    };
    let (value, replacement) = if let Some(hit) = hit {
        (hit, None)
    } else {
        let (value, expires) = projection::render(&pending, &key, now, catalog.as_ref())?;
        let value = Arc::new(value);
        (
            value.clone(),
            Some(Cached {
                key,
                created: now,
                expires,
                value,
            }),
        )
    };
    Ok(Rendered {
        hints: Default::default(),
        pending,
        catalog,
        slot,
        replacement,
        value: (*value).clone(),
    })
}
struct Rendered {
    hints: display::Hints,
    pending: Pending,
    catalog: Option<gatcha::Snapshot>,
    slot: usize,
    replacement: Option<Cached>,
    value: Value,
}
impl Rendered {
    // Neither the disk cache nor the personal library mutex belongs under
    // AppState. Keep hints out of the shared ranking cache and peer responses.
    fn load_hints(&mut self, context: &HostContext) {
        if self.pending.viewer == Viewer::Host && matches!(self.pending.view, View::Account(_)) {
            self.hints = context.stats.display.hints(
                &context.cache_root,
                &context.directory,
                &mut self.value,
            );
        }
    }

    fn finish(mut self, app: &AppState, cache: &Cache) -> Result<Value, ApiError> {
        self.pending.check(app)?;
        if self.pending.account.is_some() || self.pending.history.is_some() {
            projection::enrich(&mut self.value, app, self.catalog.as_ref(), &self.hints);
        }
        if matches!(self.pending.viewer, Viewer::Peer) {
            internet::stats_assets(&mut self.value);
        }
        if let Some(entry) = self.replacement {
            cache.lock().unwrap_or_else(|e| e.into_inner())[self.slot] = Some(entry);
        }
        Ok(self.value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_legacy_only_songs_contribute_to_catalog_tags() {
        use crate::app_state::user_sync::{Singer, Song};
        let (mut app, _, _) = super::super::tests::display::library(0);
        app.sync_change(|s| {
            let a = s.account_mut().unwrap();
            let singer_id = "77000000-0000-4000-8000-000000000001".to_owned();
            a.view.singers.push(Singer {
                singer_id: singer_id.clone(),
                display_name: "Former".into(),
                name_updated_at: 1,
                last_used_at: 1,
            });
            a.view.songs.push(Song {
                singer_id,
                event_id: "77000000-0000-4000-8001-000000000001".into(),
                bvid: "BV1234567890".into(),
                page: 1,
                ended_at: 1000,
            });
            Ok(())
        })
        .unwrap();
        let pending = prepare(
            &mut app,
            Viewer::Host,
            None,
            &[("scope", "account"), ("range", "all")],
        )
        .unwrap();
        let rendered = render(&Cache::default(), pending).unwrap();
        let key = &rendered.replacement.as_ref().unwrap().key;
        let (value, _) = projection::render(
            &rendered.pending,
            key,
            2000,
            Some(&gatcha::Snapshot::fixture()),
        )
        .unwrap();
        assert_eq!(value["legacy"]["songs"], 1);
        assert_eq!(value["tag_coverage"], 1.0);
        assert!(
            value["top_tags"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tag| tag["tag"] == "偶像" && tag["count"] == 1)
        );
    }

    #[test]
    fn scoped_only_account_rankings_are_enriched_from_local_catalog() {
        let (mut app, _, g) = super::super::tests::display::library(3);
        app.stats_share("42", g, true).unwrap();
        let cache = Cache::default();
        for scope in ["account", "session"] {
            let mut fields = vec![("scope", scope)];
            if scope == "account" {
                fields.push(("range", "all"));
            }
            let pending = prepare(&mut app, Viewer::Lan, None, &fields).unwrap();
            let mut result = render(&cache, pending).unwrap();
            // Same sparse ranking on both paths. Keep this catalog isolated
            // from the process-wide snapshot used by parallel Host tests.
            result.catalog = Some(gatcha::Snapshot::fixture());
            result.value = json!({"top_songs":[{"bvid":"BV1234567890"}]});
            let value = result.finish(&app, &cache).unwrap();
            let song = &value["top_songs"][0];
            if scope == "account" {
                assert_eq!(song["title"], "Idol song");
                assert_eq!(song["owner_name"], "A");
            } else {
                assert_eq!(song, &json!({"bvid":"BV1234567890"}));
            }
        }
    }
    #[test]
    fn sharing_and_access_revision_are_rechecked_on_hits_misses_and_restart() {
        let mut app = AppState::default();
        let mut seed: crate::app_state::AppStateSeed = serde_json::from_value(
            json!({"session_started_at":1,"updated_at":1,"session_played_file":"demo.json"}),
        )
        .unwrap();
        seed.stats_v2 = Some(Default::default());
        seed.user_sync.root = "https://fixture.invalid".into();
        seed.user_sync.login(Some("42".into()), "pending");
        let g = seed.user_sync.generation;
        app.native_execute(crate::app_state::AppStateRequest::Initialize {
            schema_version: 1,
            state: Box::new(seed),
        })
        .unwrap();
        app.admit_stats_fixture();
        app.native().state_epoch = "first".into();
        app.stats_v2_change("42", g, |a| {
            a.epoch = Some("1".into());
            a.rev = Some("0".into());
            a.last_pull_ms = Some(1000);
            Ok(())
        })
        .unwrap();
        let cache = Cache::default();
        let fields = [("scope", "account"), ("range", "all")];
        let prepare_remote = |app: &mut AppState| prepare(app, Viewer::Lan, None, &fields);
        assert!(prepare_remote(&mut app).is_err());
        app.stats_share("42", g, true).unwrap();
        let request = prepare_remote(&mut app).unwrap();
        let revision = request.version.access;
        let result = render(&cache, request)
            .unwrap()
            .finish(&app, &cache)
            .unwrap();
        assert_eq!(result["lifetime"]["confirmed_plays"], 0);
        for private in [
            "uid",
            "member_id",
            "profile_rev",
            "granted_ms",
            "issue",
            "cursor",
            "session_id",
        ] {
            assert!(!result.to_string().contains(private));
        }
        // Seed a cached catalog result without reaching any external catalog.
        let covers = json!({"top_songs":[{"cover_url":"http://i1.hdslb.com/song.jpg#private"}],
            "karaoke_king":[{"favorite_song":{"cover_url":"file:///local"}}],
            "night_owl":{"song":{"cover_url":"https://fixture.invalid/cover"}}});
        cache.lock().unwrap()[1].as_mut().unwrap().value = Arc::new(covers.clone());
        app.native_execute(serde_json::from_value(json!({"command":"open_internet_remote_peer",
            "schema_version":1,"peer_id":"test-peer","epoch":"abcdefghijklmnopqrstuv","profile":"viewer"})).unwrap()).unwrap();
        let request =
            json!({"scope":"account","range":"all","access_revision":revision.to_string()});
        let public = peer(&mut app, "test-peer", &request)
            .unwrap()
            .render(&cache)
            .unwrap()
            .publish(&app, &cache)
            .unwrap();
        assert_eq!(
            public["top_songs"][0]["cover_url"],
            "https://i1.hdslb.com/song.jpg"
        );
        assert_eq!(public["karaoke_king"][0]["favorite_song"]["cover_url"], "");
        assert_eq!(public["night_owl"]["song"]["cover_url"], "");
        let hit = render(&cache, prepare_remote(&mut app).unwrap()).unwrap();
        assert_eq!(hit.value, covers);
        assert!(hit.replacement.is_none());
        let fresh = render(
            &cache,
            prepare(
                &mut app,
                Viewer::Peer,
                None,
                &[("scope", "account"), ("range", "30d")],
            )
            .unwrap(),
        )
        .unwrap();
        assert!(fresh.replacement.is_some());
        assert!(
            !app.stats_v2_store().unwrap().accounts["42"]
                .delivery
                .needs_pull
        );
        app.stats_share("42", g, false).unwrap();
        app.stats_share("42", g, true).unwrap();
        assert!(hit.finish(&app, &cache).is_err());
        assert!(fresh.finish(&app, &cache).is_err());
        assert!(prepare(&mut app, Viewer::Lan, Some(revision), &fields).is_err());
        let old = prepare_remote(&mut app).unwrap();
        let old_stats = prepare_remote(&mut app).unwrap();
        app.stats_v2_change("42", g, |a| {
            a.last_pull_ms = Some(2000);
            Ok(())
        })
        .unwrap();
        assert!(old_stats.check(&app).is_err());
        let _ = render(&cache, prepare_remote(&mut app).unwrap()).unwrap();
        assert!(cache.lock().unwrap().iter().all(Option::is_none));
        let before_restart = app.stats_context(Viewer::Lan).unwrap().access.revision;
        app.native().state_epoch = "another".into();
        assert_ne!(
            app.stats_context(Viewer::Lan).unwrap().access.revision,
            before_restart
        );
        assert!(prepare(&mut app, Viewer::Lan, Some(before_restart), &fields).is_err());
        assert!(old.check(&app).is_err());
        assert!(prepare(&mut app, Viewer::Audience, None, &fields).is_err());
        let singers = [
            "11111111-0000-4000-8000-000000000001",
            "11111111-0000-4000-8000-000000000002",
        ];
        app.stats_v2_change("42", g, |a| {
            for (id, n) in singers.into_iter().zip([3, 7]) {
                a.profiles.insert(
                    id.into(),
                    stats_v2::Profile {
                        display_name: format!("s{n}"),
                        profile_rev: "1".into(),
                        last_used_ms: 1,
                        ..Default::default()
                    },
                );
                a.totals.insert(id.into(), n);
            }
            a.confirmed_plays = 10;
            Ok(())
        })
        .unwrap();
        let revision = app.stats_context(Viewer::Lan).unwrap().access.revision;
        for (i, total) in [(0, 3), (1, 7), (0, 3)] {
            let key = access::handle(revision, singers[i]);
            let query = [fields[0], fields[1], ("singer", key.as_str())];
            let item = prepare(&mut app, Viewer::Lan, Some(revision), &query).unwrap();
            let v = render(&cache, item).unwrap().finish(&app, &cache).unwrap();
            assert_eq!(v["lifetime"]["confirmed_plays"], total);
        }
        let _ = prepare(&mut app, Viewer::Host, None, &fields).unwrap();
        assert!(
            app.stats_v2_store().unwrap().accounts["42"]
                .delivery
                .needs_pull
        );
    }
}
