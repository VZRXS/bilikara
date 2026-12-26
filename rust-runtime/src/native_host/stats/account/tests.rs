use super::*;
use crate::app_state::{
    AppStateRequest, AppStateSeed,
    user_sync::{Rows, Singer, Song, Store},
};

pub(super) const A: &str = "77000000-0000-4000-8000-000000000001";
const B: &str = "77000000-0000-4000-8000-000000000002";
const DAY: u64 = 86_400_000;

fn now() -> u64 {
    Local::now().timestamp_millis() as u64
}

/// A Host that just signed in and has restored nothing yet.
pub(super) fn setup() -> (AppState, Identity) {
    let mut app = AppState::default();
    let mut seed: AppStateSeed = serde_json::from_value(json!({
        "session_started_at":1,"updated_at":1,"session_played_file":"s.json",
        "history":[{"key":"BV0000000001:p1","title":"From this Host",
            "display_title":"From this Host","original_url":"","resolved_url":"","requested_at":2}]
    }))
    .unwrap();
    seed.user_sync.root = "https://fixture.invalid".into();
    seed.user_sync.login(Some("42".into()), "pending");
    seed.user_sync.account_mut().unwrap().needs_pull = true;
    app.native_execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(seed),
    })
    .unwrap();
    app.native().state_epoch = "test-epoch".into();
    app.native().host_token = "test-host".into();
    let host = Identity {
        token: "test-host".into(),
        client: "host".into(),
        loopback: true,
    };
    (app, host)
}

pub(super) fn change(app: &mut AppState, f: impl FnOnce(&mut Store)) {
    app.sync_change(|s| {
        f(s);
        Ok(())
    })
    .unwrap();
}

fn singer(id: &str, name: &str, at: u64) -> Singer {
    Singer {
        singer_id: id.into(),
        display_name: name.into(),
        name_updated_at: at,
        last_used_at: at,
    }
}

pub(super) fn song(id: &str, n: u64, at: u64) -> Song {
    Song {
        event_id: format!("88000000-0000-4000-8000-{n:012}"),
        singer_id: id.into(),
        bvid: if id == A {
            "BV0000000001"
        } else {
            "BV0000000002"
        }
        .into(),
        page: 1,
        ended_at: at,
    }
}

fn record(app: &mut AppState, songs: Vec<Song>) {
    change(app, |s| {
        s.account_mut().unwrap().record(Rows {
            songs,
            ..Rows::default()
        })
    });
}

/// Two restored songs, one of them older than a month, and one not sent yet.
pub(super) fn install(app: &mut AppState) {
    let now = now();
    change(app, |s| {
        let a = s.account_mut().unwrap();
        a.restore(Rows {
            singers: vec![singer(A, "Alice", 1), singer(B, "Bob", 2)],
            songs: vec![song(A, 1, now - 1000), song(B, 2, now - 31 * DAY)],
            ..Rows::default()
        });
        s.note_history_sync(now - 1000);
        s.status = "ready".into();
    });
    record(app, vec![song(A, 3, now)]);
}

fn capability(app: &AppState) -> Value {
    let remote = app.native_snapshot(false).unwrap();
    assert!(remote["capabilities"].get("account_history").is_none());
    app.native_snapshot(true).unwrap()["capabilities"]["account_history"].clone()
}

pub(super) fn query(app: &AppState) -> String {
    let access = capability(app)["access_revision"].clone();
    format!(
        "scope=account&range=all&access_revision={}",
        access.as_str().unwrap()
    )
}

fn begin(app: &AppState, id: &Identity, query: &str) -> Result<(Read, Value), ApiError> {
    let read = prepare(app, id, query)?.expect("the Host reads its account");
    let value = read.summary(&Clock::local(), None);
    Ok((read, value))
}

fn read(app: &AppState, id: &Identity, query: &str) -> Value {
    let (read, value) = begin(app, id, query).unwrap();
    read.publish(app, id, value).unwrap()
}

fn refused(app: &AppState, id: &Identity, query: &str) -> (u16, String) {
    let error = begin(app, id, query).err().expect("a refusal");
    (error.status, error.code.to_string())
}

fn handle(summary: &Value, name: &str) -> String {
    let profiles = summary["profiles"].as_array().unwrap();
    let row = profiles.iter().find(|p| p["label"] == name).unwrap();
    row["handle"].as_str().unwrap().to_owned()
}

#[test]
fn restored_and_unsent_songs_are_ranked_together() {
    let (mut app, id) = setup();
    install(&mut app);
    let state = capability(&app);
    assert_eq!(state["status"], "ready");
    let q = query(&app);
    let all = read(&app, &id, &q);
    for key in ["access_revision", "account_revision"] {
        assert_eq!(all[key], state[key]);
    }
    assert_eq!(all["scope"], "account");
    assert_eq!(all["totals"]["plays"], 3);
    assert_eq!(all["totals"]["distinct_singers"], 2);
    assert_eq!(all["totals"].get("sessions"), Some(&Value::Null));
    assert_eq!(all["sync"]["pending"], 1);
    assert_eq!(all["sync"]["offline"], false);
    assert_eq!(
        all["records"],
        json!({"plays":3,"capped":false,"delete_pending":false})
    );
    // Only this Host's own history can name a song.
    assert_eq!(all["top_songs"][0]["title"], "From this Host");
    assert_eq!(all["top_songs"][1]["title"], "");
    assert_eq!(
        all["karaoke_king"][0]["favorite_song"]["title"],
        "From this Host"
    );
    let text = all.to_string();
    assert!(!text.contains(A) && !text.contains(B) && !text.contains("\"42\""));

    let month = read(&app, &id, &q.replace("range=all", "range=30d"));
    assert_eq!(month["totals"]["plays"], 2);
    assert_eq!(month["records"]["plays"], 3);
    let bob = format!("{q}&singer={}", handle(&all, "Bob"));
    let one = read(&app, &id, &bob);
    assert_eq!(one["totals"]["plays"], 1);
    assert_eq!(one["sync"]["pending"], 0);
    assert_eq!(one["profiles"], all["profiles"]);
}

#[test]
fn the_account_and_this_device_rank_equal_plays_alike() {
    let clock = Clock::local();
    let mut account = Account::default();
    account.view.singers = vec![singer(A, "Alice", 1), singer(B, "Bob", 2)];
    account.view.songs = (0..12)
        .map(|n| {
            song(
                if n % 3 == 0 { B } else { A },
                n,
                now() - n * 7 * 3_600_000 - 1000,
            )
        })
        .collect();
    let read = Read {
        monthly: false,
        account: Arc::new(account),
        uid: "42".into(),
        access: "1".into(),
        mark: "m".into(),
        offline: false,
        synced: None,
        singer: None,
    };
    let mine = read.summary(&clock, None);
    let device: Vec<_> = read
        .account
        .view
        .songs
        .iter()
        .map(|s| {
            let name = if s.singer_id == A { "Alice" } else { "Bob" };
            play_stats::Event {
                session: 0,
                song_key: s.bvid.clone(),
                page: 1,
                bvid: s.bvid.clone(),
                title: String::new(),
                cover_url: String::new(),
                owner_name: String::new(),
                singer_key: play_stats::singer_key(name),
                singer_name: name.into(),
                at: s.ended_at as f64 / 1000.0,
                threshold: true,
            }
        })
        .collect();
    let device = json!(clock.summarize(&device, false, None));
    for key in [
        "from",
        "top_songs",
        "karaoke_king",
        "night_owl",
        "top_tags",
        "tag_unavailable",
    ] {
        assert_eq!(mine[key], device[key], "{key}");
    }
    assert_eq!(mine["totals"]["nights"], device["totals"]["nights"]);
}

#[test]
fn a_remote_gets_the_answer_to_an_unknown_query() {
    let (mut app, host) = setup();
    install(&mut app);
    let q = query(&app);
    let lan = Identity {
        loopback: false,
        client: "phone".into(),
        token: app.native_join_remote("", "test-lan".into()).unwrap(),
    };
    assert!(prepare(&app, &lan, &q).unwrap().is_none());
    // A copied Host token does not work from another machine.
    let copied = Identity {
        loopback: false,
        ..host
    };
    assert!(prepare(&app, &copied, &q).is_err());
}

#[test]
fn malformed_queries_are_refused() {
    let (mut app, id) = setup();
    install(&mut app);
    let q = query(&app);
    for bad in [
        "scope=account&range=all".to_owned(),
        q.replace("&range=all", ""),
        q.replace("range=all", "range=7d"),
        format!("{q}&access_revision=1"),
        format!("{q}&range=30d"),
        format!("{q}&uid=42"),
        format!("{q}&singer=unknown"),
        format!("{q}&singer={A}"),
    ] {
        assert_eq!(
            refused(&app, &id, &bad),
            (400, "invalid_stats_query".into()),
            "{bad}"
        );
    }
}

#[test]
fn deleting_a_singer_hides_it_at_once_and_clearing_hides_the_account() {
    let (mut app, id) = setup();
    install(&mut app);
    let before = capability(&app);
    let q = query(&app);
    let filter = format!("{q}&singer={}", handle(&read(&app, &id, &q), "Alice"));
    let (late, value) = begin(&app, &id, &filter).unwrap();
    change(&mut app, |s| s.account_mut().unwrap().prepare_delete(A));
    assert!(
        late.publish(&app, &id, value)
            .is_err_and(|e| e.status == 409 && e.code == "access_changed")
    );
    let state = capability(&app);
    assert_eq!(state["account"], true);
    assert_eq!(state["status"], "deleting");
    assert_eq!(state["delete_pending"], true);
    assert_ne!(state["account_revision"], before["account_revision"]);
    let rest = read(&app, &id, &q);
    assert_eq!(rest["records"]["delete_pending"], true);
    assert_eq!(rest["totals"]["plays"], 1);
    assert_eq!(rest["sync"]["pending"], 0);
    assert!(!rest.to_string().contains("Alice"));
    assert_eq!(
        refused(&app, &id, &filter),
        (400, "invalid_stats_query".into())
    );

    // One deletion at a time: the service kept Alice before all are cleared.
    change(&mut app, |s| {
        let account = s.account_mut().unwrap();
        account.finish_delete(false);
        account.prepare_delete("");
    });
    let state = capability(&app);
    assert_eq!(state["account"], false);
    assert_eq!(state["status"], "deleting");
    assert!(state.get("delete_pending").is_none());
    assert!(state.get("account_revision").is_none());
    assert_eq!(refused(&app, &id, &q), (503, "account_unavailable".into()));
}

#[test]
fn unreadable_accounts_name_their_reason_instead_of_a_zero() {
    let (mut app, id) = setup();
    let q = query(&app);
    // An account that was never restored is unknown, not empty.
    for status in ["pending", "retry"] {
        change(&mut app, |s| s.status = status.into());
        assert_eq!(capability(&app)["status"], status);
        assert_eq!(capability(&app)["account"], false);
        assert_eq!(refused(&app, &id, &q), (503, "account_unavailable".into()));
    }
    change(&mut app, |s| {
        s.account_mut().unwrap().restore(Rows::default());
        s.status = "ready".into();
    });
    assert_eq!(read(&app, &id, &q)["totals"]["plays"], 0);
    for status in [
        "expired",
        "signedOut",
        "conflict",
        "disabled",
        "unconfigured",
    ] {
        change(&mut app, |s| match status {
            "expired" => {
                s.login_expired = true;
                s.generation += 1;
            }
            "disabled" => {
                s.login(Some("42".into()), "ready");
                s.account_mut().unwrap().disable();
            }
            "unconfigured" => s.root.clear(),
            _ => s.login(None, status),
        });
        let state = capability(&app);
        assert_eq!(state["status"], status);
        assert_eq!(state["account"], false);
        let q = query(&app);
        assert_eq!(refused(&app, &id, &q), (503, "account_unavailable".into()));
    }
}

#[test]
fn records_stay_readable_offline_and_after_a_restart() {
    let (mut app, id) = setup();
    install(&mut app);
    change(&mut app, |s| {
        s.status = "retry".into();
        s.account_mut().unwrap().needs_pull = true;
    });
    let offline = read(&app, &id, &query(&app));
    assert_eq!(offline["sync"]["offline"], true);
    assert!(offline["sync"]["as_of"].as_f64().unwrap() > 1e9);

    let disk = json!(app.sync_store().unwrap());
    assert!(disk.get("synced").is_none());
    let mut store: Store = serde_json::from_value(disk).unwrap();
    store.root = "https://fixture.invalid".into();
    store.login(Some("42".into()), "retry");
    let old = capability(&app)["access_revision"].clone();
    app.native().state_epoch = "reopened".into();
    change(&mut app, |s| *s = store);
    assert_ne!(capability(&app)["access_revision"], old);
    let again = read(&app, &id, &query(&app));
    assert_eq!(again["totals"]["plays"], 3);
    // This process has not reached the service, so it claims no sync time.
    assert!(again["sync"].get("as_of").is_none());
}

#[test]
fn another_login_refuses_an_unfinished_read() {
    let (mut app, id) = setup();
    install(&mut app);
    let q = query(&app);
    let (late, value) = begin(&app, &id, &q).unwrap();
    change(&mut app, |s| s.login(Some("43".into()), "pending"));
    assert!(
        late.publish(&app, &id, value)
            .is_err_and(|e| e.status == 409)
    );
    assert_eq!(refused(&app, &id, &q), (409, "access_changed".into()));
}

#[test]
fn the_mark_follows_songs_and_played_names_but_not_requests() {
    let (mut app, _) = setup();
    install(&mut app);
    let c = "77000000-0000-4000-8000-000000000003";
    let mark = |app: &AppState| capability(app)["account_revision"].clone();
    let first = mark(&app);
    // A request moves its singer to the front; someone without songs is not shown.
    for row in [
        singer(A, "Alice", 3),
        singer(c, "Carol", 4),
        singer(c, "New", 5),
    ] {
        change(&mut app, |s| {
            s.account_mut().unwrap().record(Rows {
                singers: vec![row],
                ..Rows::default()
            })
        });
        assert_eq!(mark(&app), first);
    }
    record(&mut app, vec![song(c, 4, 1234)]);
    let sung = mark(&app);
    assert_ne!(sung, first);
    change(&mut app, |s| {
        assert!(s.account_mut().unwrap().rename(c, "Carol", 6));
    });
    let renamed = mark(&app);
    assert_ne!(renamed, sung);
    change(&mut app, |s| s.note_history_sync(100));
    assert_ne!(mark(&app), renamed);
}

#[test]
fn a_full_account_says_that_it_keeps_the_latest_songs() {
    let (mut app, id) = setup();
    install(&mut app);
    change(&mut app, |s| {
        s.account_mut().unwrap().view.songs =
            (1..=10_000).map(|n| song(A, n, 10_000 + n)).collect();
    });
    let full = read(&app, &id, &query(&app));
    assert_eq!(full["records"]["capped"], true);
    assert_eq!(full["totals"]["plays"], 10_000);
    let page = &page_fixture()["summaries"]["capped"];
    assert_eq!(page["records"], full["records"]);
    assert_eq!(page["totals"]["plays"], full["totals"]["plays"]);
}

fn page_fixture() -> Value {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/account_history.json"
    )))
    .unwrap()
}

#[test]
fn an_empty_month_still_counts_the_earlier_plays() {
    let (mut app, id) = setup();
    install(&mut app);
    let q = query(&app);
    let bob = handle(&read(&app, &id, &q), "Bob");
    let q = format!("{}&singer={bob}", q.replace("range=all", "range=30d"));
    let real = read(&app, &id, &q);
    let page = &page_fixture()["summaries"]["empty_month"];
    for key in [
        "range",
        "totals",
        "top_songs",
        "karaoke_king",
        "night_owl",
        "top_tags",
        "tag_coverage",
        "tag_unavailable",
        "records",
    ] {
        assert_eq!(page[key], real[key], "{key}");
    }
    assert_eq!(real["totals"]["plays"], 0);
    assert_eq!(real["records"]["plays"], 1);
}

#[test]
fn the_page_fixture_matches_the_reply() {
    let fixture = page_fixture();
    fn keys(value: &Value) -> BTreeSet<&str> {
        value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect()
    }
    let (mut app, id) = setup();
    install(&mut app);
    let real = read(&app, &id, &query(&app));
    for name in ["all", "month", "filtered", "capped"] {
        let page = &fixture["summaries"][name];
        assert_eq!(keys(page), keys(&real), "{name}");
        for part in ["totals", "records", "sync"] {
            assert_eq!(keys(&page[part]), keys(&real[part]), "{name} {part}");
        }
        for list in ["top_songs", "karaoke_king", "profiles"] {
            assert_eq!(keys(&page[list][0]), keys(&real[list][0]), "{name} {list}");
        }
    }
    assert_eq!(
        keys(&fixture["states"]["ready"]),
        keys(&capability(&app)),
        "ready"
    );
}
