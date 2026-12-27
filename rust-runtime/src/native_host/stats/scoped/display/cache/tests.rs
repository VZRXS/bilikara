// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

const BV: &str = "BV9000000001";

fn error(status: u16) -> ResultKind {
    classify(
        BV,
        Err(crate::bilibili_service::BilibiliServiceError {
            kind: "network".into(),
            message: String::new(),
            status_code: Some(status),
            api_code: None,
        }),
    )
}
fn target() -> Hints {
    BTreeMap::from([(BV.to_owned(), Some(DisplaySong::default()))])
}
struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("stats-display-{}", token().unwrap()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn song_display_even_a_fast_miss_reserves_one_second_between_starts() {
    let dir = Dir::new();
    let cache = Cache::default();
    let before = Instant::now();
    cache.resolve(&dir.0, &[BV.into()], &mut target(), |_| ResultKind::Missing);
    let next = cache.state().next.expect("Host-wide lookup deadline");
    assert!(next >= before + Duration::from_secs(1));
    let other = "BV9000000002".to_owned();
    let mut rows = Hints::from([(other.clone(), Some(DisplaySong::default()))]);
    cache.resolve(&dir.0, &[other], &mut rows, |_| {
        assert!(Instant::now() >= next, "second page started too early");
        ResultKind::Missing
    });
}

#[test]
fn song_display_each_retry_returns_to_the_tail_even_when_all_eleven_fail() {
    let dir = Dir::new();
    let cache = Cache::default();
    let ids = (0..11).map(|i| format!("BV{i:010}")).collect::<Vec<_>>();
    for round in 1..=3 {
        let mut attempts = Vec::new();
        for _ in &ids {
            cache.state().next = None;
            let mut rows = ids
                .iter()
                .map(|id| (id.clone(), Some(DisplaySong::default())))
                .collect::<Hints>();
            cache.resolve(&dir.0, &ids, &mut rows, |bv| {
                attempts.push(bv.to_owned());
                error(503)
            });
        }
        assert_eq!(attempts, ids, "round {round}");
    }
}

#[test]
fn song_display_fetched_metadata_only_enriches_host_even_when_shared() {
    use crate::native_host::{
        stats::{scoped, tests},
        transport_concurrency_tests::http_context,
    };
    use std::sync::Arc;
    let dir = Dir::new();
    let mut context = http_context(9123, Arc::new(|_| None));
    let context = Arc::get_mut(&mut context).unwrap();
    context.directory = dir.0.clone();
    context.cache_root = dir.0.clone();
    let (mut app, lan, g) = tests::display::library(10);
    tests::peer(&mut app, true);
    app.stats_share("42", g, true).unwrap();
    let host = Identity {
        token: "test-host".into(),
        client: "fixture".into(),
        loopback: true,
    };
    let id = "BV0000000003";
    let mut rows = Hints::from([(id.into(), Some(DisplaySong::default()))]);
    context.stats.display.resolve(&dir.0,&[id.into()],&mut rows,|bv|{
        classify(bv,Ok(json!({"code":0,"data":{"bvid":bv,"title":"Guest lookup","owner":{"name":"Guest author"},"pic":"https://i0.hdslb.com/guest.jpg"}})))
    });
    let query = json!({"scope":"account","range":"all","access_revision":app.stats_capability(false).unwrap()["access_revision"]});
    let cache = &context.stats.scoped;
    for viewer in [Viewer::Host, Viewer::Lan, Viewer::Peer, Viewer::Host] {
        let read = match viewer {
            Viewer::Host => scoped::http(&mut app, &host, "scope=account&range=all"),
            Viewer::Lan => scoped::http(&mut app, &lan, "scope=account&range=all"),
            Viewer::Peer => scoped::peer(&mut app, "test-peer", &query),
            _ => unreachable!(),
        }
        .unwrap();
        let mut reply = read.render(cache).unwrap();
        reply.rendered.load_hints(context);
        let value = reply.publish(&app, cache).unwrap();
        let song = value["top_songs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["bvid"] == id)
            .unwrap();
        if viewer == Viewer::Host {
            assert_eq!(song["title"], "Guest lookup");
            assert_eq!(song["owner_name"], "Guest author");
            assert_eq!(song["cover_url"], "https://i0.hdslb.com/guest.jpg");
        } else {
            for field in ["title", "owner_name", "cover_url"] {
                assert!(song.get(field).is_none(), "{field}");
            }
        }
    }
}

#[test]
fn song_display_video_refusals_and_rate_limits_are_distinct() {
    for code in [-400, -403, -404, 62002, 62004, 62012] {
        assert!(matches!(api_failure(code), ResultKind::Missing), "{code}");
    }
    for code in [-352, -412, -509, -799, 429] {
        assert!(matches!(api_failure(code), ResultKind::Limited), "{code}");
    }
    assert!(matches!(error(412), ResultKind::Limited));
    assert!(matches!(api_failure(-99999), ResultKind::Retry));
}

fn api_failure(code: i64) -> ResultKind {
    classify(
        BV,
        crate::bilibili_service::ensure_api_success(&json!({"code":code}), "fixture")
            .map(|_| Value::Null),
    )
}

#[test]
fn song_display_private_or_persistently_failing_first_id_cannot_starve_the_next_song() {
    const SECOND: &str = "BV9000000002";
    let dir = Dir::new();
    for private in [true, false] {
        let cache = Cache::default();
        cache.clear(&dir.0);
        let ids = [BV.to_owned(), SECOND.to_owned()];
        let blank = || {
            ids.iter()
                .map(|id| (id.clone(), Some(DisplaySong::default())))
                .collect::<Hints>()
        };
        let mut first = blank();
        cache.resolve(&dir.0, &ids, &mut first, |id| {
            assert_eq!(id, BV);
            if private {
                api_failure(-403)
            } else {
                error(503)
            }
        });
        assert_eq!(first[BV].is_none(), private);
        if !private {
            assert!(cache.resolve(&dir.0, &ids, &mut blank(), |_| panic!("backoff")) > 0);
        }
        cache.state().next = None;
        let mut second = blank();
        cache.resolve(&dir.0, &ids, &mut second, |id| {
            assert_eq!(id, SECOND);
            ResultKind::Found(DisplaySong {
                title: "second".into(),
                ..Default::default()
            })
        });
        assert_eq!(second[SECOND].as_ref().unwrap().title, "second");
        cache.state().next = None;
        let mut third = blank();
        cache.resolve(&dir.0, &ids, &mut third, |id| {
            assert!(!private);
            assert_eq!(id, BV);
            error(503)
        });
        assert_eq!(third[BV].is_none(), private);
        assert_eq!(third[SECOND].as_ref().unwrap().title, "second");
    }
}

#[test]
fn song_display_expired_favorites_and_misses_keep_local_titles() {
    let (app, _, _) = crate::native_host::stats::tests::display::library(10);
    let dir = Dir::new();
    let catalog = gatcha::Snapshot::fixture();
    let ids = ["BV0000000001", "BV9000000003", "BV1234567890"].map(str::to_owned);
    for mode in ["expired", "missing"] {
        let cache = Cache::default();
        let mut rows = Vec::new();
        for id in &ids {
            rows.push(json!({"bvid":id,"title":""}));
            if mode != "expired" {
                cache.state().store(&dir.0, id, api_failure(-403));
            }
        }
        let mut summary = json!({"top_songs":rows});
        let hints = cache.collect_hints(&dir.0, &mut summary, |visit| {
            visit(&ids[1], &json!({"title":"Personal"}), false);
            if mode == "expired" {
                for id in &ids {
                    visit(id, &json!({"title":"已失效视频"}), true);
                }
            }
        });
        projection::enrich(&mut summary, &app, Some(&catalog), &hints);
        for (i, title) in ["Room title", "Personal", "Idol song"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(summary["top_songs"][i]["title"], title, "{mode} {i}");
        }
        let mut ranked = ids
            .iter()
            .map(|id| (id.clone(), Some(DisplaySong::default())))
            .collect::<Hints>();
        cache.resolve(&dir.0, &ids, &mut ranked, |_| {
            panic!("no lookup for {mode}")
        });
        assert!(ranked.values().all(Option::is_none));
    }
}

#[test]
fn song_display_offline_and_rate_limits_back_off_across_pages_without_caching_misses() {
    let dir = Dir::new();
    let cache = Cache::default();
    let ids = [BV.to_owned()];
    for (status, minimum) in [(503, 30), (500, 60), (504, 120), (429, 300), (500, 300)] {
        let mut rows = target();
        let delay = cache.resolve(&dir.0, &ids, &mut rows, |_| error(status));
        assert!(
            (minimum * 1000 - 1000..=minimum * 1000 + 1).contains(&delay),
            "{status}: {delay}"
        );
        assert!(rows[BV].as_ref().unwrap().title.is_empty());
        assert!(cache.resolve(&dir.0, &ids, &mut target(), |_| panic!("too early")) > 0);
        assert!(cache.state().misses.is_empty());
        cache.state().next = Some(Instant::now() - Duration::from_secs(1));
    }
    let mut rows = target();
    cache.resolve(&dir.0, &ids, &mut rows, |_| error(404));
    assert!(rows[BV].is_none());
    assert_eq!(cache.state().failures, 0);
    cache.state().next = None;
    cache.resolve(&dir.0, &ids, &mut target(), |_| panic!("reopened panel"));
    *cache.state().misses.get_mut(BV).unwrap() = Instant::now();
    assert!(cache.resolve(&dir.0, &ids, &mut target(), |_| error(429)) > 59_000);
}

#[test]
fn song_display_public_cache_is_bounded_sanitized_and_disposable() {
    let dir = Dir::new();
    let root = &dir.0;
    let t = now() as u64;
    let cache = Cache::default();
    let mut entries = Entries::new();
    for n in 0..LIMIT {
        entries.insert(
            format!("BV{n:010}"),
            Entry {
                fetched: t - 1000 + n as u64,
                song: DisplaySong {
                    title: "ok".into(),
                    ..Default::default()
                },
            },
        );
    }
    write(root, &entries).unwrap();
    cache.resolve(root,&[BV.into()],&mut target(),|bv|{
        classify(bv,Ok(json!({"code":0,"data":{"title":"Public","bvid":bv,"owner":{"name":"UP","mid":"12345678"},
        "pic":"https://example.invalid/private","uid":"discard me","extra":"not for the cache"}})))
    });
    let bytes = fs::read_to_string(root.join(FILE)).unwrap();
    for secret in [
        "12345678",
        "discard me",
        "not for the cache",
        "private",
        "singer",
        "revision",
    ] {
        assert!(!bytes.contains(secret));
    }
    let loaded = read(root, t + 1).unwrap();
    assert_eq!(loaded.len(), LIMIT);
    assert!(!loaded.contains_key("BV0000000000"));
    assert_eq!(loaded[BV].song.title, "Public");
    assert!(read(root, t + TTL + 2).unwrap().is_empty());
    let fresh = Cache::default();
    fresh.resolve(root, &[BV.into()], &mut target(), |_| {
        panic!("cold cache hit")
    });
    fresh.clear(root);
    assert!(!root.join(FILE).exists());
    fs::write(root.join(FILE), b"malformed").unwrap();
    let next = Cache::default();
    let mut rows = target();
    next.resolve(root, &[BV.into()], &mut rows, |_| ResultKind::Missing);
    assert!(rows[BV].is_none());
    for n in 0..=LIMIT {
        next.state()
            .store(root, &format!("BV{n:010}"), ResultKind::Missing);
    }
    assert_eq!(next.state().misses.len(), LIMIT);
}

#[test]
fn song_display_clearing_during_lookup_keeps_cooldown_without_repopulating_disk() {
    let dir = Dir::new();
    let cache = Cache::default();
    let mut rows = target();
    cache.resolve(&dir.0, &[BV.into()], &mut rows, |_| {
        cache.clear(&dir.0);
        ResultKind::Found(DisplaySong {
            title: "discard".into(),
            ..Default::default()
        })
    });
    assert!(!dir.0.join(FILE).exists());
    assert!(cache.state().public.as_ref().unwrap().is_empty());
    cache.state().next = None;
    assert!(
        cache.resolve(&dir.0, &[BV.into()], &mut rows, |_| {
            cache.clear(&dir.0);
            error(429)
        }) > 59_000
    );
    // An answer ends the growing waits even when its text is dropped.
    cache.state().next = None;
    cache.resolve(&dir.0, &[BV.into()], &mut rows, |_| {
        cache.clear(&dir.0);
        ResultKind::Missing
    });
    assert!(cache.state().misses.is_empty());
    cache.state().next = None;
    let wait = cache.resolve(&dir.0, &[BV.into()], &mut rows, |_| error(429));
    assert!((59_000..=60_001).contains(&wait), "{wait}");
}

#[test]
fn song_display_empty_and_challenged_answers_are_not_a_title() {
    let answer = |data: Value| classify(BV, Ok(json!({"code":0,"data":data})));
    assert!(matches!(classify(BV, Ok(Value::Null)), ResultKind::Retry));
    assert!(matches!(
        answer(json!({"v_voucher":"x"})),
        ResultKind::Limited
    ));
    // A blank title or the number itself says nothing more than the page has.
    for title in [" \n", BV] {
        assert!(matches!(
            answer(json!({"bvid":BV,"title":title})),
            ResultKind::Missing
        ));
    }
}

#[test]
fn song_display_file_over_the_limit_is_not_read() {
    let dir = Dir::new();
    let t = now() as u64;
    let mut entries: Entries = (0..=LIMIT)
        .map(|n| {
            let song = DisplaySong {
                title: "ok".into(),
                ..Default::default()
            };
            (format!("BV{n:010}"), Entry { fetched: t, song })
        })
        .collect();
    write(&dir.0, &entries).unwrap();
    assert!(read(&dir.0, t).is_none());
    entries.pop_last();
    write(&dir.0, &entries).unwrap();
    assert_eq!(read(&dir.0, t).unwrap().len(), LIMIT);
}

#[test]
fn song_display_fills_only_what_this_host_does_not_know() {
    let (app, _, _) = crate::native_host::stats::tests::display::library(3);
    let hint = |title: &str| {
        Some(DisplaySong {
            title: title.into(),
            owner: "Uploader".into(),
            cover: "https://i0.hdslb.com/a.jpg".into(),
        })
    };
    let hints = Hints::from([
        ("BV0000000002".to_owned(), hint("Looked up")),
        (BV.to_owned(), hint("Looked up")),
    ]);
    let mut summary = json!({"top_songs":[{"bvid":"BV0000000002","title":""},{"bvid":BV,"title":""},
        {"bvid":"BV9000000002","title":""}]});
    projection::enrich(&mut summary, &app, None, &hints);
    let top = &summary["top_songs"];
    assert_eq!(top[0]["title"], "History 2");
    assert_eq!(top[1]["title"], "Looked up");
    assert_eq!(top[1]["owner_name"], "Uploader");
    assert_eq!(top[2]["title"], "", "a number is not a title");
}

#[test]
fn song_display_rejects_wrong_metadata() {
    assert!(matches!(
        classify(
            BV,
            Ok(json!({"code":0,"data":{"bvid":"BV9000000002","title":"Other"}}))
        ),
        ResultKind::Retry
    ));
}

#[test]
fn song_display_favorites_and_night_owl_are_eligible_but_tag_covers_are_not() {
    let mut summary = json!({"top_songs":[{"bvid":"BV0000000001"}],
        "karaoke_king":[{"favorite_song":{"bvid":"BV0000000002"}}],
        "night_owl":{"song":{"bvid":"BV0000000003"}},
        "top_tags":[{"cover_bvids":["BV0000000004"]}]});
    let dir = Dir::new();
    let hints = Cache::default().hints(&dir.0, &dir.0, &mut summary);
    assert_eq!(
        hints.keys().map(String::as_str).collect::<Vec<_>>(),
        ["BV0000000001", "BV0000000002", "BV0000000003"]
    );
}
