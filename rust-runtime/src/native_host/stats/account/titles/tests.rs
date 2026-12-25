use super::super::tests::{A, change, install, query, setup, song};
use super::*;
use std::cell::Cell;

const ONE: &str = "BV0000000001";
const TWO: &str = "BV0000000002";

struct Dir(std::path::PathBuf);
impl Dir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("stats-titles-{}", token().unwrap()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|id| id.to_string()).collect()
}

fn found(title: &str) -> Outcome {
    Outcome::Found(Text::clean(title, "Uploader", "//i0.hdslb.com/a.jpg#x"))
}

fn video(bvid: &str, title: &str) -> Value {
    json!({"code":0,"data":{"bvid":bvid,"title":title,"owner":{"name":"Uploader","mid":123456},
        "pic":"//i0.hdslb.com/a.jpg#x"}})
}

fn failed(status: Option<u16>, api: Option<i64>) -> Outcome {
    classify(
        ONE,
        Err(BilibiliServiceError {
            kind: "network".into(),
            message: String::new(),
            status_code: status,
            api_code: api,
        }),
    )
}

/// Let the next lookup start now.
fn hurry(titles: &Titles) {
    titles.state().next = None;
}

fn body(app: &AppState, bvids: Value) -> Value {
    let state = app.native_snapshot(true).unwrap()["capabilities"]["account_history"].clone();
    json!({"access_revision":state["access_revision"],
        "account_revision":state["account_revision"],"range":"all","bvids":bvids})
}

#[test]
fn only_ranked_songs_of_the_shown_records_are_accepted() {
    let (mut app, host) = setup();
    install(&mut app);
    let good = body(&app, json!([TWO, ONE]));
    let lan = Identity {
        loopback: false,
        client: "phone".into(),
        token: app.native_join_remote("", "test-lan".into()).unwrap(),
    };
    let ask = Ask::parse(good.clone()).unwrap();
    assert!(ask.read(&app, &lan).is_err_and(|e| e.status == 403));
    let read = ask.read(&app, &host).unwrap();
    let mut summary = read.summary(&Clock::local(), None);
    summary = read.publish(&app, &host, summary).unwrap();
    let named = ask.named(&mut summary).unwrap();
    assert_eq!(named[ONE].title, "From this Host");
    assert_eq!(named[TWO], Text::default());
    let other = Ask::parse(body(&app, json!([ONE, "BV0000000009"]))).unwrap();
    assert!(other.named(&mut summary).is_err_and(|e| e.status == 400));

    let twelve: Vec<_> = (0..12).map(|n| format!("BV{n:010}")).collect();
    for (field, value) in [
        ("bvids", json!([])),
        ("bvids", json!([ONE, ONE])),
        ("bvids", json!(["BV00000000/1"])),
        ("bvids", json!(twelve)),
        ("range", json!("7d")),
        ("uid", json!("42")),
    ] {
        let mut bad = good.clone();
        bad[field] = value;
        assert!(Ask::parse(bad).is_err_and(|e| e.status == 400), "{field}");
    }
    for (field, value, expected) in [
        ("access_revision", "0", (409, "access_changed")),
        ("account_revision", "old", (409, "access_changed")),
        ("singer", "unknown", (400, "invalid_stats_query")),
    ] {
        let mut stale = good.clone();
        stale[field] = json!(value);
        let error = Ask::parse(stale).unwrap().read(&app, &host).err().unwrap();
        assert_eq!((error.status, error.code.as_str()), expected, "{field}");
    }
    // The records change while a video is looked up.
    change(&mut app, |s| s.account_mut().unwrap().prepare_delete(A));
    assert!(read.check(&app, &host).is_err_and(|e| e.status == 409));
}

#[test]
fn one_lookup_a_second_and_failed_videos_take_turns() {
    let dir = Dir::new();
    let titles = Titles::default();
    let both = ids(&[ONE, TWO]);
    let (named, pending, wait) = titles.resolve(&dir.0, &both, |id| {
        assert_eq!(id, ONE);
        // Another page asks meanwhile. It neither waits nor starts a second one.
        let (_, pending, wait) = titles.resolve(&dir.0, &both, |_| panic!("second lookup"));
        assert_eq!((pending.len(), wait), (2, 1000));
        failed(Some(503), None)
    });
    assert!(named.is_empty() && pending.len() == 2);
    assert!((29_000..=30_000).contains(&wait), "{wait}");
    titles.resolve(&dir.0, &both, |_| panic!("too early"));
    let mut order = Vec::new();
    for _ in 0..3 {
        hurry(&titles);
        titles.resolve(&dir.0, &both, |id| {
            order.push(id.to_owned());
            failed(Some(503), None)
        });
    }
    assert_eq!(order, ids(&[TWO, ONE, TWO]));
    hurry(&titles);
    let (named, pending, wait) = titles.resolve(&dir.0, &both, |id| {
        assert_eq!(id, ONE);
        found("Song")
    });
    assert_eq!(named[0].1.title, "Song");
    assert_eq!(pending.into_iter().collect::<Vec<_>>(), [TWO]);
    assert!((1..=1000).contains(&wait), "{wait}");
}

#[test]
fn refusals_wait_longer_and_missing_videos_are_not_asked_again() {
    let dir = Dir::new();
    let titles = Titles::default();
    let one = ids(&[ONE]);
    for (status, seconds) in [(429, 60), (503, 60), (412, 240), (503, 240), (503, 300)] {
        hurry(&titles);
        let (_, pending, wait) = titles.resolve(&dir.0, &one, |_| failed(Some(status), None));
        assert_eq!(pending.len(), 1);
        let limit = seconds * 1000;
        assert!((limit - 1000..=limit).contains(&wait), "{status} {wait}");
    }
    for code in [-400, -403, -404, 62002, 62004, 62012] {
        assert!(
            matches!(failed(None, Some(code)), Outcome::Missing),
            "{code}"
        );
    }
    for code in [-352, -412, -509, -799] {
        assert!(
            matches!(failed(None, Some(code)), Outcome::Limited),
            "{code}"
        );
    }
    hurry(&titles);
    let (named, pending, _) = titles.resolve(&dir.0, &one, |_| failed(Some(404), None));
    assert!(named.is_empty() && pending.is_empty());
    hurry(&titles);
    titles.resolve(&dir.0, &one, |_| panic!("asked for a missing video"));
}

#[test]
fn an_answer_must_be_the_requested_video() {
    assert!(matches!(
        classify(ONE, Ok(video(TWO, "Other"))),
        Outcome::Retry
    ));
    assert!(matches!(classify(ONE, Ok(Value::Null)), Outcome::Retry));
    assert!(matches!(
        classify(ONE, Ok(json!({"code":0,"data":{"v_voucher":"x"}}))),
        Outcome::Limited
    ));
    assert!(matches!(
        classify(ONE, Ok(video(ONE, " \n"))),
        Outcome::Missing
    ));
    let Outcome::Found(text) = classify(ONE, Ok(video(ONE, &format!(" 歌\n{}", "名".repeat(600)))))
    else {
        panic!("a title");
    };
    assert_eq!(text.title, format!("歌{}", "名".repeat(511)));
    assert_eq!(text.cover_url, "https://i0.hdslb.com/a.jpg");
    let foreign = Text::clean("a", "b", "https://other.example/a.jpg");
    assert_eq!(foreign.cover_url, "");
}

#[test]
fn names_survive_a_restart_until_the_cache_is_cleared() {
    let dir = Dir::new();
    let titles = Titles::default();
    let one = ids(&[ONE]);
    titles.resolve(&dir.0, &one, |id| classify(id, Ok(video(id, "Song"))));
    let saved = fs::read_to_string(dir.0.join(FILE)).unwrap();
    assert!(saved.contains("Song") && !saved.contains("123456"));

    let next = Titles::default();
    let (named, _, _) = next.resolve(&dir.0, &one, |_| panic!("already known"));
    assert_eq!(named[0].1.owner_name, "Uploader");
    next.clear(&dir.0);
    assert!(!dir.0.join(FILE).exists());
    // Clearing also covers a lookup that is still running.
    next.resolve(&dir.0, &one, |_| {
        next.clear(&dir.0);
        found("Late")
    });
    assert!(!dir.0.join(FILE).exists());

    let day = now() as u64;
    let entries: Entries = (0..LIMIT as u64 + 1)
        .map(|n| {
            let song = Text::clean("Song", "", "");
            let fetched = if n == 0 { day - KEEP } else { day - 1000 + n };
            (format!("BV{n:010}"), Entry { fetched, song })
        })
        .collect();
    save(&dir.0, &entries).unwrap();
    assert!(load(&dir.0, day).is_none(), "more than the limit");
    let entries: Entries = entries.into_iter().take(LIMIT).collect();
    save(&dir.0, &entries).unwrap();
    let full = Titles::default();
    full.resolve(&dir.0, &ids(&["BV9000000001"]), |_| found("New"));
    let mut state = full.state();
    let kept = state.refresh(&dir.0);
    assert_eq!(kept.len(), LIMIT);
    assert!(!kept.contains_key("BV0000000000"), "expired");
    drop(state);
    fs::write(dir.0.join(FILE), b"{broken").unwrap();
    assert!(load(&dir.0, day).is_none());
}

#[test]
fn a_summary_uses_the_catalog_and_the_saved_names_for_blanks_only() {
    let dir = Dir::new();
    let titles = Titles::default();
    titles.resolve(&dir.0, &ids(&[TWO]), |_| found("Looked up"));
    let catalog = gatcha::Snapshot::fixture();
    let blank = |id: &str| json!({"bvid":id,"title":"","cover_url":"","owner_name":""});
    let mut summary = json!({
        "top_songs":[blank("BV1234567890"), blank(TWO), blank("BV0000000003"),
            {"bvid":TWO,"title":"Mine","cover_url":"","owner_name":""}],
        "karaoke_king":[{"favorite_song":{"bvid":TWO,"title":"","cover_url":""}}],
        "night_owl":{"song":{"bvid":TWO,"title":"","cover_url":""}}
    });
    titles.fill(&dir.0, Some(&catalog), &mut summary);
    let top = &summary["top_songs"];
    assert_eq!(top[0]["title"], "Idol song");
    assert_eq!(top[1]["title"], "Looked up");
    assert_eq!(top[2], blank("BV0000000003"));
    assert_eq!(top[3]["title"], "Mine");
    assert_eq!(top[3]["owner_name"], "Uploader");
    let favorite = &summary["karaoke_king"][0]["favorite_song"];
    assert_eq!(favorite["title"], "Looked up");
    assert!(favorite.get("owner_name").is_none());
    assert_eq!(summary["night_owl"]["song"]["title"], "Looked up");
    let mut numbered = blank(ONE);
    name_song(&mut numbered, ONE, "", "");
    assert_eq!(numbered["title"], "", "a number is not a title");
}

/// The whole route on a running Host.
#[test]
fn the_host_page_gets_a_name_and_keeps_its_records() {
    use crate::app_state::{AppStateRequest, native_session::GLOBAL_APP_TEST_LOCK};
    let _owned = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
    let seed = serde_json::from_value(
        json!({"session_started_at":1,"updated_at":1,"session_played_file":"s.json"}),
    )
    .unwrap();
    let started = crate::execute_app_state(AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(seed),
    });
    assert!(started.error().is_none());
    let dir = Dir::new();
    let mut context = crate::native_host::transport_concurrency_tests::http_context(
        9124,
        std::sync::Arc::new(|_| None),
    );
    std::sync::Arc::get_mut(&mut context).unwrap().cache_root = dir.0.clone();
    let host = Identity {
        token: "test-host".into(),
        client: "host".into(),
        loopback: true,
    };
    let (ask, page) = with_app(|app| {
        app.native().host_token = "test-host".into();
        app.native().state_epoch = "titles".into();
        change(app, |s| {
            s.root = "https://fixture.invalid".into();
            s.login(Some("42".into()), "pending");
        });
        install(app);
        Ok((body(app, json!([TWO, ONE])), query(app)))
    })
    .unwrap();
    let read = || crate::native_host::stats::http(&context, &host, &page).unwrap();
    let before = read();
    let answer = serve(&context, &host, "", ask.clone(), |id| {
        assert_eq!(id, TWO, "the order of the page");
        // The state is not locked during the request.
        with_app(|app| app.native_snapshot(true)).unwrap();
        Ok(video(id, "Song"))
    })
    .unwrap();
    assert_eq!(
        answer["songs"],
        json!([{"bvid":TWO,"title":"Song","owner_name":"Uploader",
            "cover_url":"https://i0.hdslb.com/a.jpg"}])
    );
    assert_eq!(answer["pending"], json!([ONE]));
    assert!(answer["retry_after_ms"].as_u64().unwrap() > 0);
    let after = read();
    assert_eq!(after["account_revision"], before["account_revision"]);
    assert_eq!(after["totals"], before["totals"]);
    assert!(after.to_string().contains("\"Song\""));
    assert!(serve(&context, &host, "a=1", ask.clone(), |_| panic!()).is_err());

    context.stats.titles.clear(&dir.0);
    hurry(&context.stats.titles);
    let looked = Cell::new(false);
    let late = serve(&context, &host, "", ask, |id| {
        looked.set(true);
        with_app(|app| {
            change(app, |s| {
                s.account_mut()
                    .unwrap()
                    .record(crate::app_state::user_sync::Rows {
                        songs: vec![song(A, 9, 1234)],
                        ..Default::default()
                    })
            });
            Ok(())
        })
        .unwrap();
        Ok(video(id, "Song"))
    });
    assert!(looked.get() && late.is_err_and(|e| e.code == "access_changed"));
    crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
}

#[test]
fn the_page_fixture_matches_the_answers() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/account_history.json"
    )))
    .unwrap();
    let names = &fixture["song_names"];
    let ask = Ask::parse(names["request"].clone()).unwrap();
    let song = Text::clean("Song", "Uploader", "https://i0.hdslb.com/cover.jpg");
    let other = Text::clean("Another song", "", "");
    for (name, songs, pending, wait) in [
        ("partial", vec![(ONE, song.clone())], vec![TWO], 1000),
        ("offline", vec![], vec![ONE, TWO], 30_000),
        ("complete", vec![(ONE, song), (TWO, other)], vec![], 500),
        ("missing", vec![], vec![], 0),
    ] {
        let named = songs.into_iter().map(|(id, t)| (id.into(), t)).collect();
        let pending = pending.into_iter().map(str::to_owned).collect();
        assert_eq!(
            ask.reply(&named, &pending, wait),
            names["replies"][name],
            "{name}"
        );
    }
}
