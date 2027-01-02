// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use serde_json::Value;

macro_rules! fixture {
    ($file:literal) => {
        serde_json::from_str::<Value>(include_str!(concat!(
            "../../../tests/fixtures/account_stats_v2/",
            $file,
            ".json"
        )))
        .unwrap()
    };
}

const NOW: u64 = 1_793_491_200_000;
fn string(v: &Value) -> &str {
    v.as_str().unwrap()
}
fn number(v: &Value) -> u64 {
    v.as_u64().unwrap()
}

fn sample<'a>(data: &'a Value) -> Account<'a> {
    let mut account = Account {
        uid: string(&data["uid"]),
        epoch: 1,
        confirmed_plays: 6,
        ..Account::default()
    };
    for host in ["A", "B"] {
        let batch = &data[host];
        let p = &batch["profiles"][0];
        let id = string(&p["singer_id"]);
        account.profiles.insert(
            id,
            Profile {
                label: string(&p["display_name"]),
                confirmed_plays: batch["events"].as_array().unwrap().len() as u64,
            },
        );
        for e in batch["events"].as_array().unwrap() {
            let play = Play {
                event_id: string(&e["event_id"]),
                session_id: string(&e["session_id"]),
                started_ms: number(&e["started_ms"]),
                ended_ms: e["ended_ms"].as_u64(),
                qualified: e["qualified"].as_bool().unwrap(),
                end_offset_min: e["end_offset_min"].as_i64().map(|v| v as i16),
                bvid: string(&e["bvid"]),
                page: number(&e["page"]) as u16,
            };
            account.rows.push((
                Source::Confirmed,
                AccountRow {
                    play,
                    uid: account.uid,
                    singer_id: string(&e["singer_id"]),
                    tzid: e["tzid"].as_str(),
                    partial_session: e["partial_session"].as_bool().unwrap(),
                },
            ));
        }
    }
    account
}

fn account<'s, 'a>(
    snapshot: &'s Account<'a>,
    period: Period,
    singer_id: Option<&'a str>,
) -> Scope<'s, 'a> {
    Scope::Account {
        snapshot,
        period,
        singer_id,
    }
}
fn all<'a>(snapshot: &Account<'a>) -> Summary<'a> {
    summarize(account(snapshot, Period::All, None), NOW, None).unwrap()
}
fn session<'s, 'a>(id: &'a str, rows: &'s [SessionRow<'a>]) -> Scope<'s, 'a> {
    Scope::Session {
        session_id: id,
        rows,
        partial: false,
    }
}

fn compare(got: &Summary<'_>, expected: &Value) {
    let stats = &got.stats;
    let totals = &expected["totals"];
    assert_eq!(totals["plays"], stats.plays);
    assert_eq!(totals["distinct_songs"], stats.distinct_songs);
    assert_eq!(totals["distinct_singers"], stats.distinct_singers);
    assert_eq!(totals["unnamed_plays"], stats.unnamed_plays);
    assert_eq!(
        stats.sessions.map(|v| v as u64),
        totals["sessions"].as_u64()
    );
    assert_eq!(stats.nights.map(|v| v as u64), totals["nights"].as_u64());
    assert_eq!(stats.nights_coverage, ClockCoverage::Complete);
    assert_eq!(stats.night_owl_coverage, ClockCoverage::Complete);
    assert_eq!(
        got.from_ms.unwrap() as f64 / 1000.,
        expected["from"].as_f64().unwrap()
    );
    assert_eq!(stats.tag_unavailable, Some(TagUnavailable::NoCatalog));
    let coverage = &expected["coverage"];
    assert_eq!(coverage["trimmed"], got.coverage.trimmed);
    assert_eq!(coverage["partial_30d"], got.coverage.partial_30d);
    assert_eq!(
        coverage["partial_since_upgrade"],
        got.coverage.partial_since_upgrade
    );
    if let Some(sync) = &got.sync {
        assert_eq!(expected["sync"]["pending"], sync.pending);
        assert_eq!(
            expected["lifetime"]["confirmed_plays"],
            sync.confirmed_plays
        );
    } else {
        assert_eq!(expected["scope"], "session");
    }
    let owl = stats.night_owl.as_ref().unwrap();
    let night = &expected["night_owl"];
    assert_eq!(owl.singer.label, string(&night["singer"]));
    assert_eq!(owl.ended_ms / 1000, number(&night["latest_at"]));
    assert_eq!(owl.local_minute, 299);
    assert_eq!(night["song"]["bvid"], owl.song);
    assert_eq!(night["night_minutes"], owl.night_minutes);
    assert_eq!(night["late_night_count"], owl.late_night_count);
    let songs = expected["top_songs"].as_array().unwrap();
    assert_eq!(stats.top_songs.len(), songs.len());
    for (result, want) in stats.top_songs.iter().zip(songs) {
        assert_eq!(want["bvid"], result.song);
        assert_eq!(want["count"], result.count);
        assert_eq!(
            want["last_played_at"].as_f64().unwrap(),
            result.last_end_ms as f64 / 1000.
        );
        assert_eq!(
            result.top_singer.map(|s| s.label),
            want["top_singer"].as_str()
        );
    }
    let kings = expected["karaoke_king"].as_array().unwrap();
    assert_eq!(stats.karaoke_king.len(), kings.len());
    for (result, want) in stats.karaoke_king.iter().zip(kings) {
        assert_eq!(want["singer"], result.singer.label);
        assert_eq!(want["count"], result.count);
        assert_eq!(want["distinct_songs"], result.distinct_songs);
        assert_eq!(want["favorite_song"]["bvid"], result.favorite);
        assert_eq!(want["favorite_song"]["count"], result.favorite_count);
        assert!((want["share"].as_f64().unwrap() - result.share).abs() < 1e-12);
    }
}

#[test]
fn policy_constants_match_contract() {
    let spec = fixture!("contract");
    assert_eq!(spec["clock"]["idle_ms"], IDLE_MS);
    assert_eq!(spec["clock"]["rolling_ms"], MONTH_MS);
    assert_eq!(spec["clock"]["min_progress"], 0.5);
    assert_eq!(spec["clock"]["night_before_minute"], 300);
    assert_eq!(spec["worker"]["limits"]["hot_events"], DETAIL_LIMIT);
}

#[test]
fn end_after_local_midnight_and_real_replay_have_distinct_ids() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    let midnight = NOW - 540 * 60_000;
    let (_, mut row) = a.rows[0];
    row.play.started_ms = midnight - 30_000;
    row.play.ended_ms = Some(midnight);
    let mut replay = row;
    replay.play.event_id = "replay";
    replay.play.started_ms = midnight;
    replay.play.ended_ms = Some(midnight + 60_000);
    a.rows = vec![
        (Source::Draft(1), row),
        (Source::Sealed(1), row),
        (Source::Draft(1), replay),
    ];
    let got = all(&a);
    assert_eq!((got.stats.plays, got.stats.distinct_songs), (2, 1));
    assert_eq!(got.sync.unwrap().pending, 2);
    assert_eq!(got.from_ms, Some(midnight));
    assert_eq!(got.stats.nights, Some(1));
    let owl = got.stats.night_owl.unwrap();
    assert_eq!((owl.local_minute, owl.late_night_count), (1, 2));
    let room: Vec<_> = a
        .rows
        .iter()
        .map(|(_, r)| SessionRow {
            play: r.play,
            member: None,
            fallback_key: "",
        })
        .collect();
    let local = summarize(session(row.play.session_id, &room), NOW, None).unwrap();
    assert_eq!((local.stats.plays, local.stats.nights), (2, Some(1)));
}

#[test]
fn exact_threshold_and_room_visibility() {
    assert!(!reached_half(499, 1000));
    assert!(reached_half(500, 1000));
    assert!(!reached_half(0, 0));
    assert!(!reached_half(u64::MAX / 2, u64::MAX));
    assert!(reached_half(u64::MAX, u64::MAX));
    let data = fixture!("batches");
    let a = sample(&data);
    let cases = fixture!("scenarios");
    let mut rows = Vec::new();
    for (i, v) in cases["local_rows"].as_array().unwrap().iter().enumerate() {
        let mut play = a.rows[i.min(1)].1.play;
        if i >= 2 {
            play.event_id = string(&v["ref"]);
        }
        if v["member"].is_null() {
            play.bvid = string(&v["bvid"]);
            play.ended_ms = v["ended_ms"].as_u64();
        }
        if v["ended"] == false {
            play.ended_ms = None;
        }
        play.qualified = reached_half(number(&v["position_ms"]), number(&v["duration_ms"]));
        let member = v["member"].as_str().map(|id| Singer {
            id,
            label: "テスト甲",
        });
        rows.push(SessionRow {
            play,
            member,
            fallback_key: "",
        });
        let one = summarize(session(play.session_id, &rows[i..]), NOW, None).unwrap();
        assert_eq!(v["session"], one.stats.plays);
        let mut snapshot = sample(&data);
        let mut row = snapshot.rows[0].1;
        row.play = play;
        if v["consented"] != true {
            snapshot.profiles.clear();
        }
        snapshot.rows = vec![(Source::Draft(1), row)];
        assert_eq!(v["account"], all(&snapshot).stats.plays);
    }
    let id = rows[0].play.session_id;
    rows.push(rows[0]);
    rows.push(SessionRow {
        play: a.rows[5].1.play,
        ..rows[0]
    });
    let got = summarize(session(id, &rows), NOW, None).unwrap();
    compare(&got, &fixture!("summaries")["session"]);
    assert!(got.sync.is_none());
    assert_eq!(
        summarize(session("new", &rows), NOW, None)
            .unwrap()
            .stats
            .plays,
        0
    );
}

#[test]
fn end_clock_inclusive_rolling_boundary_and_filter() {
    let data = fixture!("batches");
    let a = sample(&data);
    assert_eq!(NOW, number(&data["now_ms"]));
    let expected = fixture!("summaries");
    let cases = fixture!("scenarios");
    let after = &cases["summaries_after_both_pull"];
    let total = all(&a);
    compare(&total, &expected["all"]);
    let monthly = account(&a, Period::Last30Days, None);
    let got = summarize(monthly, NOW, None).unwrap();
    compare(&got, &expected["30d"]);
    for (range, stats) in [("all", &total.stats), ("30d", &got.stats)] {
        assert_eq!(
            after[range],
            serde_json::json!({
                "plays": stats.plays, "distinct_songs": stats.distinct_songs,
                "distinct_singers": stats.distinct_singers, "sessions": stats.sessions,
                "top_bvid": stats.top_songs[0].song, "top_count": stats.top_songs[0].count,
                "leader_count": stats.karaoke_king[0].count
            })
        );
    }
    assert_eq!(got.next_change_ms, Some(NOW + 1));
    assert_eq!(summarize(monthly, NOW + 1, None).unwrap().stats.plays, 4);
    let singer = a.rows[0].1.singer_id;
    let single = summarize(account(&a, Period::All, Some(singer)), NOW, None).unwrap();
    let minute = single.stats.night_owl.unwrap().local_minute;
    assert_eq!(
        after["singer_A"],
        serde_json::json!({
            "plays": single.stats.plays, "sessions": single.stats.sessions,
            "distinct_songs": single.stats.distinct_songs, "nights": single.stats.nights,
            "latest_local_time": format!("{:02}:{:02}", minute / 60, minute % 60)
        })
    );
    assert_eq!(single.sync.unwrap().confirmed_plays, 2);
    assert_eq!(
        summarize(account(&a, Period::All, Some("absent")), NOW, None),
        Err(InputError::UnknownSinger)
    );
}

#[test]
fn names_never_define_identity_and_order_is_stable() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    for p in a.profiles.values_mut() {
        p.label = "same";
    }
    let first = all(&a).stats;
    assert_eq!(first.distinct_singers, 2);
    assert_ne!(
        first.karaoke_king[0].singer.id,
        first.karaoke_king[1].singer.id
    );
    a.rows.reverse();
    assert_eq!(first, all(&a).stats);
    let b = a.rows[0].1.singer_id;
    a.profiles.get_mut(b).unwrap().label = "renamed";
    let renamed = all(&a).stats;
    assert_eq!(
        renamed.karaoke_king[0].singer,
        Singer {
            id: b,
            label: "renamed"
        }
    );
    assert_eq!(renamed.karaoke_king[0].count, 4);
    let member = |label| Some(Singer { id: "one", label });
    let rows = [
        SessionRow {
            play: a.rows[5].1.play,
            member: member("old"),
            fallback_key: "",
        },
        SessionRow {
            play: a.rows[4].1.play,
            member: member("new"),
            fallback_key: "",
        },
    ];
    let room = summarize(session(rows[0].play.session_id, &rows), NOW, None).unwrap();
    assert_eq!(room.stats.distinct_singers, 1);
    assert_eq!(room.stats.night_owl.unwrap().singer.label, "new");
}

#[test]
fn missing_offset_invalid_clock_and_future_are_distinct() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    a.rows[0].1.play.end_offset_min = None;
    a.rows[2].1.play.ended_ms = Some(1);
    a.rows[3].1.play.ended_ms = Some(NOW + 2);
    let got = all(&a);
    assert_eq!(got.stats.plays, 4);
    assert_eq!(got.next_change_ms, Some(NOW + 2));
    assert!(got.clock_errors.contains(a.rows[2].1.play.event_id));
    assert_eq!(got.stats.nights, Some(0));
    assert_eq!(got.stats.night_owl.unwrap().late_night_count, 0);
    a.rows[0].1.play.end_offset_min = Some(-660);
    assert_eq!(all(&a).stats.nights, Some(0));
    a.rows[0].1.play.ended_ms = Some(1);
    a.rows[0].1.play.started_ms = 1;
    a.rows[0].1.play.end_offset_min = Some(-60);
    a.rows.truncate(1);
    assert_eq!(all(&a).stats.night_owl.unwrap().local_minute, 23 * 60);
}

#[test]
fn night_dates_follow_each_end_offset_and_owl_ties_use_count_then_end() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    let hour = 3_600_000;
    let day = NOW - 24 * hour;
    // One UTC date, two local dates. Both singers finish at 01:00.
    fn timed<'a>(
        mut row: AccountRow<'a>,
        end: u64,
        offset: i16,
        zone: &'a str,
    ) -> (Source, AccountRow<'a>) {
        row.play.started_ms = end - 30_000;
        row.play.ended_ms = Some(end);
        row.play.end_offset_min = Some(offset);
        row.tzid = Some(zone);
        (Source::Confirmed, row)
    }
    let earlier = timed(a.rows[0].1, day + hour, 0, "UTC");
    let later = timed(a.rows[2].1, day + 16 * hour, 540, "Asia/Tokyo");
    let extra = timed(a.rows[1].1, day + 60_000, 0, "UTC");
    // The later singer loses the ID tie break, so end time must decide.
    assert!(later.1.singer_id > earlier.1.singer_id);
    a.rows = vec![earlier, later];
    let stats = all(&a).stats;
    assert_eq!(stats.nights, Some(2));
    assert_eq!(stats.night_owl.unwrap().singer.id, later.1.singer_id);
    a.rows.push(extra);
    let stats = all(&a).stats;
    assert_eq!(stats.nights, Some(2));
    let owl = stats.night_owl.unwrap();
    assert_eq!(owl.singer.id, earlier.1.singer_id);
    assert_eq!(owl.ended_ms, day + hour);
    assert_eq!(owl.late_night_count, 3);
}

#[test]
fn end_equal_to_now_enters_the_rolling_window() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    a.rows.truncate(1);
    a.rows[0].1.play.ended_ms = Some(NOW);
    let scope = account(&a, Period::Last30Days, None);
    let before = summarize(scope, NOW - 1, None).unwrap();
    assert_eq!(before.stats.plays, 0);
    assert_eq!(before.next_change_ms, Some(NOW));
    let at = summarize(scope, NOW, None).unwrap();
    assert_eq!(at.stats.plays, 1);
    assert_eq!(at.next_change_ms, Some(NOW + MONTH_MS + 1));
}

#[test]
fn mixed_clock_rows_keep_measurable_nights_and_all_play_counts() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    a.rows.truncate(2);
    // 04:59 remains measurable even if the more recent 05:00 has no offset.
    a.rows[1].1.play.end_offset_min = None;
    let got = all(&a).stats;
    assert_eq!(got.nights, Some(1));
    assert_eq!(got.nights_coverage, ClockCoverage::Partial);
    assert_eq!(got.night_owl_coverage, ClockCoverage::Partial);
    let owl = got.night_owl.unwrap();
    assert_eq!((owl.local_minute, owl.late_night_count), (299, 1));
    assert_eq!(
        (got.plays, got.top_songs[0].count, got.karaoke_king[0].count),
        (2, 2, 2)
    );

    a.rows[0].1.play.end_offset_min = Some(841);
    let unknown = all(&a).stats;
    assert_eq!(unknown.plays, 2);
    assert_eq!(unknown.nights, None);
    assert!(unknown.night_owl.is_none());
    assert_eq!(unknown.nights_coverage, ClockCoverage::MissingClock);
    assert_eq!(unknown.night_owl_coverage, ClockCoverage::MissingClock);

    // The only reliable clock belongs to an anonymous participant.
    let play = a.rows[0].1.play;
    let rows = [
        SessionRow {
            play: Play {
                end_offset_min: Some(540),
                ..play
            },
            member: None,
            fallback_key: "",
        },
        SessionRow {
            play: a.rows[1].1.play,
            member: Some(Singer {
                id: "m",
                label: "member",
            }),
            fallback_key: "",
        },
    ];
    let room = summarize(session(play.session_id, &rows), NOW, None)
        .unwrap()
        .stats;
    assert_eq!(room.nights, Some(1));
    assert_eq!(room.nights_coverage, ClockCoverage::Partial);
    assert!(room.night_owl.is_none());
    assert_eq!(room.night_owl_coverage, ClockCoverage::MissingClock);
}

#[test]
fn replay_two_hosts_and_ack_loss() {
    let data = fixture!("batches");
    let cases = fixture!("scenarios");
    let mut a = sample(&data);
    a.confirmed_plays = 4;
    for row in &mut a.rows[..2] {
        row.0 = Source::Draft(1);
    }
    let mut b = sample(&data);
    b.rows.drain(0..2);
    b.confirmed_plays = 4;
    let samples = sample(&data);
    let mut room_a: Vec<_> = samples.rows[..2]
        .iter()
        .map(|(_, r)| SessionRow {
            play: r.play,
            member: Some(Singer {
                id: "a",
                label: "A",
            }),
            fallback_key: "",
        })
        .collect();
    room_a.push(SessionRow {
        play: Play {
            event_id: "anonymous",
            ..room_a[0].play
        },
        member: None,
        fallback_key: "",
    });
    let room_b = [SessionRow {
        play: b.rows.last().unwrap().1.play,
        member: None,
        fallback_key: "",
    }];
    let mut room_id = room_a[0].play.session_id;
    for step in cases["two_hosts"].as_array().unwrap() {
        match string(&step["step"]) {
            "B.merge_pull" | "A.pull_then_finish_local_rows" | "A.merge_ack_lost" => {}
            "A.seal" => {
                for row in &mut a.rows[..2] {
                    row.0 = Source::Sealed(1);
                }
            }
            "A.retry_same_batch_both_pull" => {
                a.rows.extend_from_slice(&samples.rows[..2]);
                a.confirmed_plays = 6;
                b = sample(&data);
            }
            "A.new_session" => room_id = "next",
            "B.offline_A.erase_first_event_and_pull" => {
                a.epoch = 2;
                a.confirmed_plays = 5;
                a.hidden_events.insert(samples.rows[0].1.play.event_id);
            }
            "B.replay_old_epoch_rejected_then_rebuild" => {
                b.epoch = 2;
                b.confirmed_plays = 5;
                b.rows[0].0 = Source::Sealed(1);
            }
            other => panic!("unknown step {other}"),
        }
        for (name, snapshot, scope) in [
            ("A", &a, session(room_id, &room_a)),
            ("B", &b, session(room_b[0].play.session_id, &room_b)),
        ] {
            if step[name].is_null() {
                continue;
            }
            let summary = all(snapshot);
            let sync = summary.sync.unwrap();
            let count = summarize(scope, NOW, None).unwrap().stats.plays;
            assert_eq!(
                step[name],
                serde_json::json!([
                    count,
                    summary.stats.plays,
                    sync.confirmed_plays,
                    sync.pending
                ]),
                "{name}: {step}"
            );
        }
    }
}

#[test]
fn dedup_conflicts_unknown_singer_and_partition() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    let mut changed = a.rows[0].1;
    changed.play.page = 4;
    a.rows.push((Source::Draft(1), changed));
    a.rows.push((Source::AwaitingPull(1), a.rows[1].1));
    a.rows.push((Source::Sealed(1), a.rows[1].1));
    let got = all(&a);
    assert_eq!(got.conflicts, BTreeSet::from([changed.play.event_id]));
    assert_eq!(got.stats.plays, 6);
    assert_eq!(got.sync.as_ref().unwrap().pending, 0);
    a.rows.reverse();
    assert_eq!(all(&a), got);
    a.profiles.remove(changed.singer_id);
    assert_eq!(all(&a).stats.plays, 4);
    a.uid = string(&data["other_uid"]);
    a.confirmed_plays = 0;
    let other = all(&a);
    assert_eq!(
        fixture!("scenarios")["summaries_after_both_pull"]["other_uid"],
        serde_json::json!({
            "plays": other.stats.plays, "confirmed_plays": other.sync.unwrap().confirmed_plays
        })
    );
    a.uid = "042";
    assert_eq!(
        summarize(account(&a, Period::All, None), NOW, None),
        Err(InputError::InvalidUid)
    );
}

#[test]
fn new_epoch_hides_pending_songs_until_they_are_sealed_again() {
    let data = fixture!("batches");
    let delivery = fixture!("delivery");
    let change = &delivery["epoch_change"];
    let before = string(&change["epoch_before"]).parse().unwrap();
    let mut a = sample(&data);
    let (erased, offline) = (a.rows[0].1, &mut a.rows[2..5]);
    assert_eq!(change["erase"], "A.events[0]");
    for (i, (source, row)) in offline.iter_mut().enumerate() {
        assert_eq!(change["offline"][i], format!("B.events[{i}]"));
        assert_ne!(row.singer_id, erased.singer_id);
        *source = match string(&change["states"][i]) {
            "draft" => Source::Draft(before),
            "sealed" => Source::Sealed(before),
            "awaiting_pull" => Source::AwaitingPull(before),
            _ => panic!("unexpected pending state"),
        };
    }
    a.epoch = before;
    a.confirmed_plays = 3;
    let prior = all(&a);
    assert_eq!(prior.stats.plays, 6);
    assert_eq!(prior.sync.unwrap().pending, 2);
    a.epoch = string(&change["epoch_after"]).parse().unwrap();
    a.hidden_events.insert(erased.play.event_id);
    a.confirmed_plays -= 1;
    let after = all(&a);
    assert_eq!(change["surviving_confirmed"], after.stats.plays);
    assert_eq!(after.sync.unwrap().pending, 0);
    assert_eq!(after.stats.distinct_singers, 2);
    let mut resealed = 0;
    for (i, (source, _)) in a.rows[2..5].iter_mut().enumerate() {
        if change["after"][i] == "new_batch" {
            *source = Source::Sealed(a.epoch);
            resealed += 1;
        }
    }
    let after = all(&a);
    assert_eq!(change["confirmed_after_reseal"], after.stats.plays);
    assert_eq!(after.sync.unwrap().pending, resealed);
    assert_eq!(resealed, 2);
}

#[test]
fn cut_before_filter_and_no_cold_resurrection() {
    let data = fixture!("batches");
    let ids: Vec<_> = (0..=DETAIL_LIMIT).map(|i| format!("{i:08}")).collect();
    let mut a = sample(&data);
    let mut r = a.rows[0].1;
    let singer = r.singer_id;
    a.rows.clear();
    for id in &ids {
        r.play.event_id = id;
        a.rows.push((Source::Confirmed, r));
    }
    a.confirmed_plays = a.rows.len() as u64;
    let fixtures = fixture!("scenarios");
    let mut first_erase = None;
    for step in fixtures["retention"].as_array().unwrap() {
        match string(&step["action"]) {
            "merge 10001 distinct events" => assert_eq!(a.rows.len(), 10_001),
            "redeliver the evicted event ID" => {
                let cold = a.rows.remove(0).1;
                a.cut = Some((cold.play.ended_ms.unwrap(), cold.play.event_id));
                a.rows.push((Source::Draft(1), cold));
            }
            "erase the evicted event" => {
                // The Worker supplies absolute counts and a new epoch once.
                a.epoch += 1;
                a.hidden_events.insert(&ids[0]);
                a.confirmed_plays -= 1;
            }
            "repeat erase" => {
                // Replay the same authoritative result with no local debit.
                assert!(!a.hidden_events.insert(&ids[0]));
                assert_eq!(a.epoch, 2);
            }
            other => panic!("unknown retention action {other}"),
        }
        a.profiles.get_mut(singer).unwrap().confirmed_plays = a.confirmed_plays;
        let got = all(&a);
        assert_eq!(step["hot"], got.stats.plays);
        assert_eq!(
            step["confirmed"],
            got.sync.as_ref().unwrap().confirmed_plays
        );
        assert!(got.coverage.trimmed && got.coverage.partial_30d);
        assert_eq!(got.stats.distinct_singers, 1);
        let filtered = account(&a, Period::All, Some(singer));
        assert_eq!(got, summarize(filtered, NOW, None).unwrap());
        if let Some(previous) = &first_erase {
            assert_eq!(&got, previous);
        } else if a.epoch == 2 {
            first_erase = Some(got);
        }
    }
    assert!(first_erase.is_some());
    a.rows.remove(0);
    a.hidden_events.clear();
    // Independent cut probe: remove both deletion fences. Only the inclusive
    // cut can exclude this otherwise eligible draft from the vacant slot.
    a.rows.last_mut().unwrap().0 = Source::Draft(a.epoch);
    let equal = all(&a);
    assert_eq!(equal.stats.plays, 9_999);
    assert_eq!(equal.sync.unwrap().pending, 1);
    a.rows.last_mut().unwrap().1.play.ended_ms = Some(NOW - MONTH_MS - 1);
    a.rows.last_mut().unwrap().1.play.started_ms = NOW - MONTH_MS - 2;
    let older = all(&a);
    assert_eq!(older.stats.plays, 9_999);
    assert_eq!(older.sync.unwrap().pending, 1);
}

#[test]
fn local_window_precedes_profile_filter_without_server_cut() {
    let data = fixture!("batches");
    let ids: Vec<_> = (1..=DETAIL_LIMIT).map(|i| format!("{i:08}")).collect();
    let mut a = sample(&data);
    let x = a.rows[0].1;
    let mut y = a.rows[2].1;
    let end = x.play.ended_ms.unwrap();
    a.rows.truncate(1);
    a.confirmed_plays = DETAIL_LIMIT as u64;
    a.profiles.get_mut(x.singer_id).unwrap().confirmed_plays = 1;
    a.profiles.get_mut(y.singer_id).unwrap().confirmed_plays = DETAIL_LIMIT as u64 - 1;
    for (i, id) in ids.iter().enumerate() {
        y.play.event_id = id;
        y.play.started_ms = end;
        y.play.ended_ms = Some(end + i as u64 + 1);
        a.rows.push((Source::Confirmed, y));
    }
    let mut newest = a.rows.pop().unwrap();
    assert!(a.cut.is_none());
    let before = summarize(account(&a, Period::All, Some(x.singer_id)), NOW, None).unwrap();
    assert_eq!(before.stats.plays, 1);
    assert!(!before.coverage.trimmed);

    newest.0 = Source::Draft(a.epoch);
    a.rows.push(newest);
    for period in [Period::All, Period::Last30Days] {
        let got = summarize(account(&a, period, Some(x.singer_id)), NOW, None).unwrap();
        assert_eq!(got.stats.plays, 0);
        assert!(got.coverage.trimmed && got.coverage.partial_30d);
        assert_eq!(
            got.sync.unwrap(),
            SyncCounts {
                pending: 0,
                confirmed_plays: 1
            }
        );
        let other = summarize(account(&a, period, Some(y.singer_id)), NOW, None).unwrap();
        assert_eq!(other.stats.plays, DETAIL_LIMIT);
        assert!(other.coverage.trimmed && other.coverage.partial_30d);
        assert_eq!(other.sync.unwrap().pending, 1);
    }
}

#[test]
fn catalog_coverage_uses_plays_not_tag_count() {
    let data = fixture!("batches");
    let a = sample(&data);
    let mut tags = Catalog::from([("BV0000000002", vec!["folk", "folk"])]);
    let scope = account(&a, Period::All, None);
    let generic = a
        .rows
        .iter()
        .map(|(_, r)| (r.play.bvid, vec!["音乐"]))
        .collect();
    let none = summarize(scope, NOW, Some(&generic)).unwrap().stats;
    assert_eq!(none.tag_coverage, 0.0);
    assert_eq!(none.tag_unavailable, Some(TagUnavailable::LowCoverage));
    assert!(none.top_tags.is_empty());
    let low = summarize(scope, NOW, Some(&tags)).unwrap().stats;
    assert_eq!(low.tag_unavailable, Some(TagUnavailable::LowCoverage));
    tags.insert("BV0000000003", vec!["音乐", "folk"]);
    let half = summarize(scope, NOW, Some(&tags)).unwrap().stats;
    assert_eq!(half.tag_coverage, 0.5);
    assert_eq!(half.top_tags.len(), 1);
    assert_eq!(half.top_tags[0].count, 3);
    assert_eq!(half.top_tags[0].distinct_songs, 2);
    assert_eq!(half.top_tags[0].covers, ["BV0000000002", "BV0000000003"]);
}

#[test]
fn permission_matrix_and_publication_recheck() {
    let matrix = fixture!("access");
    for row in matrix["rows"].as_array().unwrap() {
        let viewer = match string(&row[0]) {
            "host" => Viewer::Host,
            "lan" => Viewer::Lan,
            "peer" => Viewer::Peer,
            "unadmitted" => Viewer::Unadmitted,
            "audience" => Viewer::Audience,
            _ => panic!(),
        };
        let access = Access {
            viewer,
            account_ready: row[1] == true,
            shared: row[2] == true,
            revision: 2,
        };
        for (index, view) in [
            (3, View::Session),
            (4, View::Account(Period::All)),
            (4, View::Account(Period::Last30Days)),
        ] {
            let status = match access.authorize(view, 2) {
                Ok(()) => 200,
                Err(Denial::Forbidden) => 403,
                Err(Denial::AccountUnavailable) => 503,
                Err(Denial::AccessChanged) => panic!(),
            };
            assert_eq!(row[index], status, "{row}");
            if status == 200 {
                assert_eq!(access.authorize(view, 1), Err(Denial::AccessChanged));
            }
        }
        assert_eq!(access.settings(), row[5] == 200);
        let expected = match (row[6].as_str(), row[7].as_str()) {
            (Some("session"), None) => Some(InitialView::Scoped(View::Session)),
            (Some("account"), Some("all")) => Some(InitialView::Scoped(View::Account(Period::All))),
            (Some("device"), Some("all")) => Some(InitialView::Device),
            (None, None) => None,
            _ => panic!("invalid initial view {row}"),
        };
        assert_eq!(access.initial(), expected);
    }
}

#[test]
fn replay_all_fake_clocks() {
    let scenarios = fixture!("scenarios");
    let traces = scenarios["monotonic_traces"].as_array().unwrap();
    assert_eq!(traces.len(), 4);
    for trace in traces {
        let mut state = IdleState::default();
        let mut fired = 0;
        let mut timer = None;
        for step in trace["steps"].as_array().unwrap() {
            let now = number(&step[0]);
            let action = string(&step[1]);
            let (op, n) = action.split_once(':').unwrap_or((action, "0"));
            let cycle = n.parse().unwrap();
            let signal = match op {
                "play" | "resume" | "cast" => Signal::Observe {
                    cycle,
                    generation: cycle,
                    output: Playback::Playing,
                },
                "stop" | "pause" => Signal::Observe {
                    cycle: state.cycle.unwrap(),
                    generation: state.generation,
                    output: Playback::Idle,
                },
                "local_stop" => Signal::Observe {
                    cycle,
                    generation: cycle,
                    output: Playback::Playing,
                },
                "stale_stop" => Signal::Observe {
                    cycle,
                    generation: cycle,
                    output: Playback::Idle,
                },
                "tick" => Signal::Tick {
                    timer: timer.unwrap_or(Timer {
                        cycle: 1,
                        generation: 1,
                        deadline_ms: 0,
                    }),
                    output: Playback::Idle,
                },
                _ => panic!(),
            };
            let t = transition(state, signal, now);
            state = t.state;
            timer = state.timer.or(timer);
            fired += u64::from(t.fire);
            assert_eq!(step[2], fired, "{} {step}", trace["case"]);
        }
    }
}

#[test]
fn deadline_generation_output_and_duplicate_stop() {
    let observe = |generation, output| Signal::Observe {
        cycle: 1,
        generation,
        output,
    };
    let play = transition(IdleState::default(), observe(1, Playback::Playing), 0).state;
    let stopped = transition(play, observe(1, Playback::Idle), 10).state;
    let timer = stopped.timer.unwrap();
    assert_eq!(timer.deadline_ms, 60_010);
    let rebound = transition(stopped, observe(2, Playback::Idle), 50).state;
    assert_eq!(rebound.timer.unwrap().deadline_ms, 60_010);
    let stale = transition(
        rebound,
        Signal::Tick {
            timer,
            output: Playback::Idle,
        },
        60_010,
    );
    assert_eq!(
        stale,
        Transition {
            state: rebound,
            fire: false
        }
    );
    for output in [Playback::Playing, Playback::Unknown] {
        let blocked = transition(
            rebound,
            Signal::Tick {
                timer: rebound.timer.unwrap(),
                output,
            },
            60_010,
        );
        assert!(!blocked.fire);
        assert!(blocked.state.timer.is_none());
    }
}

#[test]
fn unknown_preserves_idle_origin_but_cannot_start_or_confirm_idle() {
    let observe = |generation, output| Signal::Observe {
        cycle: 1,
        generation,
        output,
    };
    let playing = transition(IdleState::default(), observe(1, Playback::Playing), 0).state;
    let unknown = transition(playing, observe(1, Playback::Unknown), 10);
    assert!(!unknown.fire && unknown.state.timer.is_none());
    let stopped = transition(unknown.state, observe(1, Playback::Idle), 20).state;
    let old = stopped.timer.unwrap();
    let gap = transition(stopped, observe(2, Playback::Unknown), 59_000);
    assert!(!gap.fire);
    let timer = Timer {
        generation: 2,
        ..old
    };
    assert_eq!(gap.state.timer, Some(timer));
    let confirmed = transition(gap.state, observe(2, Playback::Idle), 59_999);
    assert!(!confirmed.fire);
    assert_eq!(confirmed.state.timer, Some(timer));
    let tick = |output| Signal::Tick { timer, output };
    assert!(transition(confirmed.state, tick(Playback::Idle), 60_020).fire);

    let early = transition(gap.state, tick(Playback::Unknown), 60_019);
    assert_eq!(early.state, gap.state);
    assert!(!early.fire);
    let due = transition(gap.state, tick(Playback::Unknown), 60_020);
    assert!(due.state.awaiting_confirmation);
    assert!(!due.fire && due.state.timer.is_none());
    let waiting = transition(due.state, observe(3, Playback::Unknown), 61_000);
    assert!(!waiting.fire && waiting.state.timer.is_none());
    assert!(!transition(waiting.state, observe(2, Playback::Idle), 61_001).fire);
    let ready = transition(waiting.state, observe(3, Playback::Idle), 61_002);
    assert!(ready.fire && ready.state.fired && ready.state.timer.is_none());
    assert!(!transition(ready.state, tick(Playback::Idle), 61_003).fire);
    assert!(!transition(ready.state, observe(3, Playback::Idle), 61_004).fire);

    let resumed = transition(waiting.state, observe(3, Playback::Playing), 62_000);
    let paused = transition(resumed.state, observe(3, Playback::Idle), 62_010);
    assert!(!resumed.fire && !paused.fire);
    assert_eq!(paused.state.timer.unwrap().deadline_ms, 122_010);
}

#[test]
fn late_invalid_and_unauthorized_pending_rows_never_win() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    let mut extra = a.rows[0].1;
    extra.play.event_id = "new";
    a.rows.push((Source::Draft(1), extra));
    a.rows.push((Source::Sealed(1), extra));
    assert_eq!(all(&a).sync.unwrap().pending, 1);
    let mut other = extra;
    other.play.page = 2;
    a.rows.push((Source::Draft(1), other));
    let conflict = all(&a);
    assert!(conflict.conflicts.contains("new"));
    assert_eq!(conflict.stats.plays, 6);
    a.rows.reverse();
    assert_eq!(all(&a), conflict);
    a.rows.clear();
    for change in [
        Play {
            event_id: "",
            ..extra.play
        },
        Play {
            session_id: "",
            ..extra.play
        },
        Play {
            qualified: false,
            ..extra.play
        },
        Play {
            ended_ms: None,
            ..extra.play
        },
        Play {
            page: 0,
            ..extra.play
        },
        Play {
            bvid: "",
            ..extra.play
        },
    ] {
        a.rows.push((
            Source::Draft(1),
            AccountRow {
                play: change,
                ..extra
            },
        ));
    }
    a.rows.push((Source::Sealed(0), extra));
    a.rows.push((Source::AwaitingPull(0), extra));
    a.rows.push((
        Source::Draft(1),
        AccountRow {
            singer_id: "unknown",
            ..extra
        },
    ));
    assert_eq!(all(&a).stats.plays, 0);
}

#[test]
fn empty_member_id_is_anonymous_even_with_a_display_name() {
    let data = fixture!("batches");
    let play = sample(&data).rows[0].1.play;
    let rows = [SessionRow {
        play,
        member: Some(Singer {
            id: "",
            label: "Guest",
        }),
        fallback_key: "",
    }];
    let stats = summarize(session(play.session_id, &rows), NOW, None)
        .unwrap()
        .stats;
    assert_eq!(
        (stats.plays, stats.unnamed_plays, stats.distinct_singers),
        (1, 1, 0)
    );
    assert!(stats.karaoke_king.is_empty());
    assert!(stats.top_songs[0].top_singer.is_none());
    assert!(stats.night_owl.is_none());
}

#[test]
fn session_local_plays_count_in_song_and_singer_ranks_without_hiding_tags() {
    let data = fixture!("batches");
    let template = sample(&data).rows[0].1.play;
    let local = "local:host:11111111111111111111111111111111";
    let other = "local:host:22222222222222222222222222222222";
    let row = |event_id, bvid, fallback_key| SessionRow {
        play: Play {
            event_id,
            bvid,
            ..template
        },
        member: Some(Singer {
            id: "member",
            label: "Alice",
        }),
        fallback_key,
    };
    let rows = [
        row("a", "BV1z84y1p7oS", ""),
        row("b", "", local),
        row("c", "", local),
        row("d", "", other),
        row("e", "", "youtube:YE7VzlLtp-4"),
    ];
    let tags = Catalog::from([("BV1z84y1p7oS", vec!["Rock"]), (local, vec!["ignore"])]);
    let stats = |rows| {
        summarize(session(template.session_id, rows), NOW, Some(&tags))
            .unwrap()
            .stats
    };
    let mixed = stats(&rows[..4]);
    assert_eq!(mixed.plays, 4);
    assert_eq!(mixed.distinct_songs, 3);
    assert_eq!(mixed.top_songs[0].song, local);
    assert_eq!(mixed.karaoke_king[0].count, 4);
    assert_eq!(mixed.tag_coverage, 1.);
    assert_eq!(mixed.top_tags.len(), 1);
    assert_eq!((mixed.tag_plays, mixed.top_tags[0].share), (1, 1.));
    let only = stats(&rows[1..4]);
    assert_eq!(only.plays, 3);
    assert_eq!(only.top_songs.len(), 2);
    assert_eq!(only.tag_coverage, 0.);
    assert_eq!(only.tag_unavailable, Some(TagUnavailable::LowCoverage));
    assert_eq!(stats(&rows).tag_coverage, 0.5);
}

#[test]
fn session_local_fallback_anonymous_and_partial_coverage() {
    let data = fixture!("batches");
    let a = sample(&data);
    let play = Play {
        bvid: "",
        ..a.rows[0].1.play
    };
    let rows = [SessionRow {
        play,
        member: None,
        fallback_key: "local-track",
    }];
    let room = Scope::Session {
        session_id: play.session_id,
        rows: &rows,
        partial: true,
    };
    let stats = summarize(room, NOW, None).unwrap();
    assert!(stats.coverage.partial_since_upgrade);
    assert_eq!(stats.stats.top_songs[0].song, "local-track");
    assert_eq!(stats.stats.unnamed_plays, 1);
    assert_eq!(stats.stats.nights, Some(1));
    assert_eq!(stats.stats.sessions, None);
    assert!(stats.stats.night_owl.is_none());
    assert!(stats.stats.karaoke_king.is_empty());
}

#[test]
fn permission_change_always_revokes_a_remote_snapshot() {
    for actor in [Viewer::Lan, Viewer::Peer] {
        let viewer = Access {
            viewer: actor,
            account_ready: true,
            shared: true,
            revision: 7,
        };
        let view = View::Account(Period::Last30Days);
        assert!(viewer.authorize(view, 7).is_ok());
        let closed = Access {
            shared: false,
            revision: 8,
            ..viewer
        };
        assert_eq!(closed.authorize(view, 7), Err(Denial::Forbidden));
        let reopened = Access {
            revision: 9,
            ..viewer
        };
        assert_eq!(reopened.authorize(view, 7), Err(Denial::AccessChanged));
        assert_eq!(
            Access {
                account_ready: false,
                ..viewer
            }
            .authorize(view, 7),
            Err(Denial::Forbidden)
        );
    }
}

#[test]
fn no_idle_without_play_and_no_repeat_on_same_song() {
    let action = |cycle, output| Signal::Observe {
        cycle,
        generation: cycle,
        output,
    };
    let cold = transition(IdleState::default(), action(1, Playback::Idle), 0);
    assert_eq!(cold.state, IdleState::default());
    let start = transition(cold.state, action(1, Playback::Playing), 0).state;
    let stop = transition(start, action(1, Playback::Idle), 1).state;
    assert_eq!(transition(stop, action(1, Playback::Idle), 10).state, stop);
    let fired = transition(
        stop,
        Signal::Tick {
            timer: stop.timer.unwrap(),
            output: Playback::Idle,
        },
        60_001,
    );
    assert!(fired.fire);
    let resume = transition(fired.state, action(1, Playback::Playing), 60_002);
    assert!(
        transition(resume.state, action(1, Playback::Idle), 60_003)
            .state
            .timer
            .is_none()
    );
    let next = transition(fired.state, action(2, Playback::Playing), 60_004).state;
    assert_eq!(
        transition(next, action(1, Playback::Playing), 60_005).state,
        next
    );
}

#[test]
fn query_matrix_and_permission_before_filter_lookup() {
    let host = Access {
        viewer: Viewer::Host,
        account_ready: true,
        shared: false,
        revision: 2,
    };
    let matrix = fixture!("access");
    for q in matrix["queries"].as_array().unwrap() {
        let fields: Vec<_> = string(&q["query"])
            .trim_start_matches('?')
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .collect();
        let result = request(host, 2, &fields);
        let expected = match (number(&q["status"]), q["range"].as_str()) {
            (400, _) => Err(RequestError::InvalidQuery),
            (426, _) => Err(RequestError::UpgradeRequired),
            (200, None) => Ok(Request {
                view: View::Session,
                singer: None,
            }),
            (200, Some("all")) => Ok(Request {
                view: View::Account(Period::All),
                singer: None,
            }),
            (200, Some("30d")) => Ok(Request {
                view: View::Account(Period::Last30Days),
                singer: None,
            }),
            _ => panic!(),
        };
        assert_eq!(result, expected, "{q}");
    }
    let viewer = Access {
        viewer: Viewer::Lan,
        ..host
    };
    let probe = [("scope", "account"), ("range", "all"), ("singer", "secret")];
    assert_eq!(
        request(viewer, 2, &probe),
        Err(RequestError::Denied(Denial::Forbidden))
    );
    assert_eq!(request(host, 2, &probe).unwrap().singer, Some("secret"));
    assert_eq!(
        request(viewer, 2, &[("scope", "account"), ("singer", "")]),
        Err(RequestError::Denied(Denial::Forbidden))
    );
}

#[test]
fn uid_contract_rejects_noncanonical_text() {
    let contract = fixture!("contract");
    for item in contract["uid"]["valid"].as_array().unwrap() {
        assert!(valid_uid(string(item)));
    }
    for value in contract["uid"]["invalid"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
    {
        assert!(!valid_uid(value));
    }
}

#[test]
fn tie_break_is_by_key_and_lists_are_bounded() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    let songs = [
        "BV0000000006",
        "BV0000000005",
        "BV0000000004",
        "BV0000000003",
        "BV0000000002",
        "BV0000000001",
    ];
    let time = a.rows[0].1.play;
    for ((_, row), song) in a.rows.iter_mut().zip(songs) {
        row.play = Play {
            event_id: row.play.event_id,
            bvid: song,
            ..time
        };
    }
    let got = all(&a);
    let top: Vec<_> = got.stats.top_songs.iter().map(|s| s.song).collect();
    assert_eq!(top, songs.into_iter().rev().take(5).collect::<Vec<_>>());
    assert_eq!(got.stats.karaoke_king[0].favorite, songs[5]);
    assert_eq!(got.stats.nights, Some(1));
    assert_eq!(got.stats.night_owl.as_ref().unwrap().late_night_count, 6);
    a.rows.reverse();
    assert_eq!(all(&a), got);
}

#[test]
fn cut_expires_and_receipted_events_are_not_pending() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    a.cut = Some((NOW - MONTH_MS, "zz"));
    let (_, mut row) = a.rows[0];
    row.partial_session = true;
    a.rows = vec![(Source::Sealed(1), row), (Source::AwaitingPull(1), row)];
    let got = all(&a);
    assert_eq!(got.sync.unwrap().pending, 0);
    assert_eq!(got.stats.plays, 1);
    assert!(got.coverage.partial_30d && got.coverage.partial_since_upgrade);
    assert_eq!(got.next_change_ms, Some(NOW + 1));
    let next = summarize(account(&a, Period::All, None), NOW + 1, None).unwrap();
    assert!(next.coverage.trimmed && !next.coverage.partial_30d);
    assert_eq!(next.next_change_ms, None);
}

#[test]
fn five_am_is_the_first_minute_and_not_late() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    a.rows = vec![a.rows[1]];
    let got = all(&a).stats;
    assert_eq!(got.nights, Some(0));
    let owl = got.night_owl.unwrap();
    assert_eq!(
        (owl.local_minute, owl.night_minutes, owl.late_night_count),
        (300, 0, 0)
    );
}

#[test]
fn legacy_rows_require_the_current_uid_and_yield_to_v2_before_filtering() {
    let data = fixture!("batches");
    let mut a = sample(&data);
    let current = all(&a);
    let (_, row) = a.rows[0];
    let old = LegacyPlay {
        uid: a.uid,
        event_id: "old",
        singer_id: row.singer_id,
        bvid: row.play.bvid,
        ended_ms: NOW,
        offset_min: Some(60),
    };
    a.hidden_events.insert("hidden");
    a.legacy = vec![
        LegacyPlay {
            uid: "0",
            event_id: "foreign",
            ..old
        },
        LegacyPlay {
            event_id: "hidden",
            ..old
        },
        LegacyPlay {
            event_id: row.play.event_id,
            ..old
        },
        old,
        old,
        LegacyPlay {
            event_id: "future",
            ended_ms: NOW + 1,
            ..old
        },
    ];
    let got = all(&a);
    assert_eq!(got.legacy_plays, 1);
    assert_eq!(got.legacy_in_range, 1);
    assert_eq!(got.stats.plays, current.stats.plays + 1);
    assert_eq!(got.stats.sessions, current.stats.sessions);
    assert_eq!(got.next_change_ms, Some(NOW + 1));
    let sync = got.sync.unwrap();
    assert_eq!(sync.confirmed_plays, a.confirmed_plays + 1);
    assert_eq!(sync.pending, 0);
}
