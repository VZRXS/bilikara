// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The service is switched off, or taken back to the one that knows only v1,
//! for any length of time. The client talks to a real loopback socket.
use super::*;
use std::io::{Read, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const HOUR: u64 = 3_600_000;

/// What stands at the address instead of v2. The first one is the literal
/// answer of the v1 Worker to every `/v2/` path.
const ANSWERS: &[(&str, &str, &str)] = &[
    (
        "404 Not Found",
        "application/json; charset=utf-8",
        r#"{"error":"not_found"}"#,
    ),
    (
        "503 Service Unavailable",
        "application/json",
        r#"{"code":"unavailable","message":"off"}"#,
    ),
    ("404 Not Found", "text/html", "<h1>Not Found</h1>"),
    (
        "200 OK",
        "text/html",
        "<html>Sign in to this network</html>",
    ),
    ("200 OK", "application/json", "{}"),
    (
        "302 Found\r\nLocation: http://127.0.0.1:9/",
        "text/html",
        "",
    ),
    ("403 Forbidden", "text/html", "error code: 1020"),
    (
        "400 Bad Request",
        "application/json",
        r#"{"error":"invalid_uid"}"#,
    ),
    (
        "405 Method Not Allowed",
        "application/json",
        r#"{"error":"method_not_allowed"}"#,
    ),
    ("502 Bad Gateway", "text/html", "<html></html>"),
];

struct Service {
    root: String,
    asked: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Service {
    fn new(reply: (&str, &str, &str)) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (status, kind, body) = reply;
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let asked = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (seen, ended) = (asked.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if ended.load(Ordering::Acquire) {
                    return;
                }
                let mut stream = stream.unwrap();
                let mut request = Vec::new();
                let mut buffer = [0; 8192];
                loop {
                    let text = String::from_utf8_lossy(&request);
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let head = head.to_ascii_lowercase();
                        let length = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length: "))
                            .map_or(0, |n| n.parse().unwrap());
                        if body.len() >= length {
                            break;
                        }
                    }
                    let n = stream.read(&mut buffer).unwrap();
                    assert!(n > 0);
                    request.extend_from_slice(&buffer[..n]);
                }
                let text = String::from_utf8(request).unwrap();
                let line: Vec<_> = text.lines().next().unwrap().split(' ').collect();
                let path = line[1].split(['?']).next().unwrap();
                seen.lock().unwrap().push(format!("{} {path}", line[0]));
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        Self {
            root: format!("http://{address}"),
            asked,
            stop,
            thread: Some(thread),
        }
    }
    /// Lets the upload worker run into it until `end`. Returns the paths.
    fn meet(&self, s: &mut AppState, now: &mut u64, end: u64) -> Vec<String> {
        let client = cloud::Transport::new(Default::default()).unwrap();
        while *now < end {
            match s.stats_plan(*now).unwrap() {
                Plan::Send(mut w) => {
                    let root = std::mem::replace(&mut w.identity.root, self.root.clone());
                    let reply = w.send(&client, || true);
                    w.identity.root = root;
                    s.stats_commit(&w, reply, *now).unwrap();
                }
                Plan::Legacy(_) => panic!("v1 is asked only after v2 has answered"),
                Plan::Wait(delay) => *now += delay.unwrap_or(HOUR),
            }
        }
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = std::net::TcpStream::connect(self.root.strip_prefix("http://").unwrap());
        let _ = self.thread.take().unwrap().join();
    }
}

fn waiting(s: &AppState) -> BTreeSet<String> {
    let a = account(s);
    let sealed = a.sealed.iter().flat_map(|b| &b.events);
    let ids: Vec<_> = sealed
        .chain(a.draft.values())
        .map(|e| e.event_id.clone())
        .collect();
    let set: BTreeSet<_> = ids.iter().cloned().collect();
    assert_eq!(set.len(), ids.len(), "a song waits twice");
    set
}
fn ids(songs: &[&String]) -> BTreeSet<String> {
    songs.iter().map(|id| (*id).clone()).collect()
}
fn arrived(c: &Cloud) -> BTreeSet<String> {
    c.events.keys().cloned().collect()
}

#[test]
fn two_weeks_without_the_service_lose_no_song() {
    for (n, reply) in ANSWERS.iter().enumerate() {
        let service = Service::new(*reply);
        let mut c = Cloud::default();
        let mut s = host(&mut c);
        let before = sing(&mut s, M, "M", 10_000);
        let mut now = online(&mut s, &mut c, 20_000);
        // The first evening without the service, and a new singer.
        let known = sing(&mut s, M, "M", now);
        let fresh = sing(&mut s, OTHER, "B", now + 2000);
        s.stats_recover().unwrap();
        let days = if n < 2 { 14 } else { 1 };
        now += 10_000;
        let end = now + days * 24 * HOUR;
        let asked = service.meet(&mut s, &mut now, end);
        // About once per hour at most, and it never gives up.
        let count = asked.len() as u64;
        assert!((days * 20..days * 24 + 16).contains(&count), "{count}");
        assert_eq!(waiting(&s), ids(&[&known, &fresh]), "{reply:?}");
        assert_eq!(account(&s).delivery.dropped, 0);
        assert_eq!(arrived(&c), ids(&[&before]));

        // Another evening after a restart, still without it.
        let mut s = restart(&s);
        let late = sing(&mut s, M, "M", now);
        s.stats_recover().unwrap();
        let end = now + 24 * HOUR;
        assert!(!service.meet(&mut s, &mut now, end).is_empty());
        assert_eq!(waiting(&s), ids(&[&known, &fresh, &late]));

        let mut s = restart(&s);
        online(&mut s, &mut c, now + HOUR);
        assert_eq!(arrived(&c), ids(&[&before, &known, &fresh, &late]));
        assert_eq!(account(&s).confirmed_plays, 4);
        assert!(waiting(&s).is_empty() && account(&s).awaiting_pull.is_empty());
    }
}

#[test]
fn a_deletion_or_clearing_waits_for_the_service_and_is_done_once() {
    for kind in ["profile", "account"] {
        for (n, reply) in ANSWERS.iter().enumerate() {
            let service = Service::new(*reply);
            let mut c = Cloud::default();
            let mut s = host(&mut c);
            sing(&mut s, M, "M", 10_000);
            let other = sing(&mut s, OTHER, "B", 12_000);
            let mut now = online(&mut s, &mut c, 20_000);
            let id = singer(&s, "M");
            erase(&mut s, kind, (kind == "profile").then_some(id.clone()));
            let request = account(&s).delivery.erase.clone().unwrap();
            let days = if n < 2 { 14 } else { 1 };
            let end = now + days * 24 * HOUR;
            let asked = service.meet(&mut s, &mut now, end);
            assert!(asked.iter().any(|p| p == "POST /v2/erase"), "{asked:?}");
            // Never reported as done, neither here nor in v1.
            let d = &account(&s).delivery;
            assert_eq!(d.erase.as_ref(), Some(&request), "{reply:?}");
            assert!(d.deleting() && d.legacy.is_none() && d.rejected_erase.is_none());
            assert!(c.v1.is_empty() && c.deletions == 0);

            let mut s = restart(&s);
            assert_eq!(account(&s).delivery.erase.as_ref(), Some(&request));
            let end = now + 6 * HOUR;
            service.meet(&mut s, &mut now, end);
            assert_eq!(account(&s).delivery.erase.as_ref(), Some(&request));
            online(&mut s, &mut c, now + HOUR);
            assert_eq!(c.deletions, 1, "{kind} {reply:?}");
            assert!(!account(&s).delivery.deleting());
            assert!(!account(&s).profiles.contains_key(&id));
            let left = if kind == "profile" {
                ids(&[&other])
            } else {
                BTreeSet::new()
            };
            assert_eq!(arrived(&c), left);
            let name = (kind == "profile").then(|| "M".to_owned());
            assert_eq!(c.v1, [name]);
        }
    }
}

#[test]
fn an_accepted_deletion_is_followed_up_after_the_service_was_away() {
    for reply in ANSWERS {
        let service = Service::new(*reply);
        let mut c = Cloud::default();
        let mut s = host(&mut c);
        sing(&mut s, M, "M", 10_000);
        let mut now = online(&mut s, &mut c, 20_000);
        erase(&mut s, "account", None);
        let w = send(&mut s, now);
        let Op::Erase(e) = &w.op else { panic!() };
        let id = e.request_id.clone();
        // The service has begun, and is gone before it has finished.
        let Ok(Reply::Job(mut job)) = c.serve(&w, now) else {
            panic!()
        };
        job.status = "running".into();
        s.stats_commit(&w, Ok(Reply::Job(job)), now).unwrap();
        v1_done(&mut s, now);
        let end = now + 24 * HOUR;
        let asked = service.meet(&mut s, &mut now, end);
        let path = format!("POST /v2/jobs/{id}");
        assert!(asked.iter().all(|p| *p == path), "{asked:?}");
        assert!(asked.len() >= 20);
        assert_eq!(account(&s).delivery.job.as_ref().unwrap().job_id, id);
        let mut s = restart(&s);
        online(&mut s, &mut c, now + HOUR);
        assert_eq!((c.deletions, arrived(&c).len()), (1, 0));
        assert!(!account(&s).delivery.deleting());
    }
}

/// The code of any path that is not there must not end a deletion. Only this
/// one word says that v2 does not have the singer.
#[test]
fn only_the_code_of_v2_says_that_a_singer_is_gone() {
    for (body, gone) in [
        (r#"{"code":"not_found"}"#, false),
        (r#"{"code":"stats_target_missing"}"#, true),
    ] {
        let service = Service::new(("404 Not Found", "application/json", body));
        let mut c = Cloud::default();
        let mut s = host(&mut c);
        sing(&mut s, M, "M", 10_000);
        let now = online(&mut s, &mut c, 20_000);
        let id = singer(&s, "M");
        erase(&mut s, "profile", Some(id));
        let mut w = send(&mut s, now);
        let root = std::mem::replace(&mut w.identity.root, service.root.clone());
        let client = cloud::Transport::new(Default::default()).unwrap();
        let reply = w.send(&client, || true);
        w.identity.root = root;
        s.stats_commit(&w, reply, now).unwrap();
        assert_eq!(account(&s).delivery.erase.is_none(), gone, "{body}");
    }
}

#[test]
fn thousands_of_waiting_songs_survive_restarts_and_arrive_once() {
    const SONGS: usize = 3000;
    let mut c = Cloud::default();
    let mut s = host(&mut c);
    let first = sing(&mut s, M, "M", 10_000);
    s.stats_v2_change("42", 5, |a| {
        let song = a.draft[&first].clone();
        for n in 1..SONGS as u64 {
            let mut song = song.clone();
            song.event_id = format!("33333333-0000-4000-8000-{n:012}");
            song.started_ms += n;
            song.ended_ms += n;
            a.draft.insert(song.event_id.clone(), song);
        }
        Ok(())
    })
    .unwrap();
    let all = waiting(&s);
    assert_eq!(all.len(), SONGS);
    let mut now = 20_000;
    for _ in 0..2 {
        s = restart(&s);
        assert_eq!(waiting(&s), all);
    }
    // One envelope every two seconds, the oldest first.
    s.stats_recover().unwrap();
    let start = now;
    let mut steps = 0;
    while step(&mut s, &mut c, &mut now) {
        steps += 1;
        assert!(steps < 2000);
        if steps == 100 {
            s = restart(&s);
        }
    }
    assert_eq!(arrived(&c), all);
    assert!(waiting(&s).is_empty());
    assert_eq!(account(&s).delivery.dropped, 0);
    let minutes = (now - start) / 60_000;
    assert!(minutes < 10, "{minutes} minutes");
    eprintln!("{} merges in {} s", c.merges, (now - start) / 1000);
}

/// How large a library becomes, and how long its upgrade and its saves take.
/// `kept` songs are account records of the older format, which an upgrade keeps.
/// It holds 10,000 of them at most.
/// `waiting` songs are new ones that no service has taken yet.
#[test]
#[ignore = "measurement, run in release with --nocapture --test-threads=1"]
fn library_size_upgrade_and_save_time() {
    const RUNS: usize = 5;
    let ms = |start: std::time::Instant| start.elapsed().as_secs_f64() * 1000.;
    let kib = |path: &std::path::Path| {
        let (_, bytes) = crate::native_host_storage::tree::snapshot(path, None, true).unwrap();
        bytes / 1024
    };
    let show = |mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        let (middle, last) = (values[values.len() / 2], values[values.len() - 1]);
        format!("p50 {middle:.0} max {last:.0} ms")
    };
    // An account with one new song, which every other one is a copy of.
    let account = {
        let dir = Fixture::new();
        dir.seed_v5(1).stats_v2.unwrap().accounts["42"].clone()
    };
    let song = account.draft.values().next().unwrap().clone();
    // The end of a song, and a change that has nothing to do with songs.
    let save = |db: &mut NativeHostStorage, state: &mut crate::app_state::AppStateSeed| {
        let (mut songs, mut volumes) = (Vec::new(), Vec::new());
        for n in 0..20 {
            if let Some(store) = &mut state.stats_v2 {
                let account = Arc::make_mut(store.accounts.get_mut("42").unwrap());
                let mut song = song.clone();
                song.event_id = format!("44444444-0000-4000-8000-{n:012}");
                account.draft.insert(song.event_id.clone(), song);
            } else {
                let account = Arc::make_mut(state.user_sync.accounts.get_mut("42").unwrap());
                let mut song = account.view.songs[0].clone();
                song.event_id = format!("44444444-0000-4000-8000-{n:012}");
                account.sealed.back_mut().unwrap().songs.push(song);
            }
            let start = std::time::Instant::now();
            db.save(state.clone()).unwrap();
            songs.push(ms(start));
            state.player_settings.volume_percent = 10 + n;
            let start = std::time::Instant::now();
            db.save(state.clone()).unwrap();
            volumes.push(ms(start));
        }
        (show(songs), show(volumes))
    };
    for kept in [0, 1000, 3000, 10_000] {
        let (mut plain, mut upgrades, mut opens) = (Vec::new(), Vec::new(), Vec::new());
        for run in 0..RUNS {
            let dir = Fixture::new();
            let mut state = dir.seed_with(4, |seed| {
                let account = Arc::make_mut(seed.user_sync.accounts.get_mut("42").unwrap());
                account.disabled = false;
                let song = account.view.songs[0].clone();
                let first = account.view.songs.len() as u64;
                account.view.songs.extend((first..kept).map(|n| {
                    let mut song = song.clone();
                    song.event_id = format!("22222222-0000-4000-8000-{n:012}");
                    song.ended_at += n;
                    song
                }));
            });
            let before = kib(&dir.dir().join("host-records"));
            let start = std::time::Instant::now();
            let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
            plain.push(ms(start));
            let old = (run == 0).then(|| save(&mut db, &mut state));
            drop(db);
            let start = std::time::Instant::now();
            let (db, loaded) =
                NativeHostStorage::open_mode(&dir.dir(), Mode::Upgrade(Some("42"))).unwrap();
            upgrades.push(ms(start));
            assert!(loaded.unwrap().stats_v2.is_some());
            drop(db);
            let after = kib(&dir.dir().join("host-records"));
            let start = std::time::Instant::now();
            let (mut db, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
            opens.push(ms(start));
            if let Some(old) = old {
                let mut state = loaded.unwrap();
                state
                    .stats_v2
                    .as_mut()
                    .unwrap()
                    .accounts
                    .insert("42".into(), account.clone());
                let new = save(&mut db, &mut state);
                println!(
                    "kept {kept}: records {before} -> {after} KiB, copy {} KiB, manifest {} B; save after a song {} -> {}; other save {} -> {}",
                    kib(&dir.dir().join("upgrade-backups")),
                    dir.bytes().len(),
                    old.0,
                    new.0,
                    old.1,
                    new.1
                );
            }
        }
        println!(
            "kept {kept}: open before {}, open with the upgrade {}, open after {}",
            show(plain),
            show(upgrades),
            show(opens)
        );
    }
    for waiting in [0, 1000, 3000, 10_000] {
        let dir = Fixture::new();
        let mut state = dir.seed_v5(waiting);
        let records = kib(&dir.dir().join("host-records"));
        let mut opens = Vec::new();
        for _ in 0..RUNS {
            let start = std::time::Instant::now();
            drop(NativeHostStorage::open(&dir.dir()).unwrap());
            opens.push(ms(start));
        }
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        let (song, other) = save(&mut db, &mut state);
        println!(
            "waiting {waiting}: records {records} KiB, manifest {} B; open {}; save after a song {song}; other save {other}",
            dir.bytes().len(),
            show(opens)
        );
    }
}
