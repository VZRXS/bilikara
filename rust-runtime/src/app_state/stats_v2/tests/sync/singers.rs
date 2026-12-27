// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Several Hosts and one account, with the rules of the Worker in memory.
mod deletions;
mod left_behind;
mod outage;
mod past_names;
use super::*;
use cloud::{Error, Image, Op, Reply};
use delivery::Job;
use schedule::Plan;

const M: &str = ALICE;
const LEE: &str = "11111111-0000-4000-8000-000000000003";
const OTHER: &str = "11111111-0000-4000-8000-000000000002";

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/account_stats_v2/delivery.json"
    ))
    .unwrap()
}

/// What `POST /v2/merge`, `/v2/erase` and the reads do with one account.
#[derive(Default)]
struct Cloud {
    deletions: u64,
    rev: u64,
    erased_ms: u64,
    since: BTreeMap<String, u64>,
    profiles: BTreeMap<String, Profile>,
    events: BTreeMap<String, Event>,
    tombs: BTreeSet<String>,
    refuse: BTreeMap<String, Failure>,
    receipts: BTreeMap<String, Receipt>,
    merges: usize,
    /// Reads of the account, and all requests and waits of all Hosts.
    pulls: usize,
    turns: u32,
    /// The next merge gets no reply. True: it arrived all the same.
    lose: Option<bool>,
    /// The replies of these requests, and whether the next one is lost.
    jobs: BTreeMap<String, Job>,
    lose_erase: bool,
    /// How many more requests the next deletion takes, and the running one,
    /// and how many came. True: the Worker has forgotten its jobs.
    long: u32,
    steps: u32,
    stepped: u32,
    forgot: bool,
    /// No songs are taken before this time, and how many writes came all the
    /// same. True: nothing else is taken either.
    paused_until: u64,
    closed: bool,
    refused: u32,
    /// No room for songs, and none for deletions and names either.
    full: bool,
    stuck: bool,
    /// The clock of the Host less that of the Worker, and how long a request
    /// is on its way.
    clock_off: i64,
    delay: u64,
    /// Another Host uploads something right before every deletion.
    restless: bool,
    /// Names of the v1 deletions, and whether v1 answers.
    v1: Vec<Option<String>>,
    v1_down: bool,
}
impl Cloud {
    fn with(people: &[(&str, &str)]) -> Self {
        let mut c = Self::default();
        for (id, name) in people {
            c.profiles.insert((*id).into(), person(name));
        }
        c
    }
    fn epoch(&self) -> String {
        (self.deletions + 1).to_string()
    }
    fn songs(&self) -> Vec<&str> {
        self.events.keys().map(String::as_str).collect()
    }
    fn job(&self, id: &str) -> Job {
        Job {
            job_id: id.into(),
            status: if self.steps > 0 { "running" } else { "done" }.into(),
            rev: self.rev.to_string(),
            epoch: self.epoch(),
            removed: 1,
            last_error: None,
        }
    }
    fn erase(&mut self, kind: &str, key: Option<&str>, now: u64) -> Result<(), Error> {
        let known = match (kind, key) {
            ("account", None) => true,
            ("profile", Some(id)) => self.profiles.contains_key(id),
            ("event", Some(id)) => self.events.contains_key(id),
            _ => panic!("invalid request"),
        };
        if !known {
            return Err(Error::Reject(Failure::NotFound));
        }
        let gone = |id: &str, singer: &str| key.is_none_or(|k| k == id || k == singer);
        for (id, e) in &self.events {
            if gone(id, &e.singer_id) {
                self.tombs.insert(id.clone());
            }
        }
        for id in self.profiles.keys().filter(|id| gone(id, id)) {
            self.tombs.insert(id.clone());
        }
        let tombs = &self.tombs;
        self.events.retain(|id, _| !tombs.contains(id));
        self.profiles.retain(|id, _| !tombs.contains(id));
        if kind != "event" {
            self.erased_ms = self.erased_ms.max(now);
        }
        self.deletions += 1;
        self.rev += 1;
        Ok(())
    }
    /// All or nothing.
    fn merge(&mut self, b: &Batch) -> Result<Receipt, Failure> {
        self.merges += 1;
        if let Some(r) = self.receipts.get(&b.batch_id) {
            return Ok(r.clone());
        }
        if b.epoch != self.epoch() {
            return Err(Failure::EpochChanged);
        }
        let mut profiles = self.profiles.clone();
        let mut since = self.since.clone();
        let rev = self.rev + 1;
        for p in &b.parents.profiles {
            if self.tombs.contains(&p.singer_id) {
                return Err(Failure::ConsentRevoked);
            }
            if let Some(old) = profiles.get_mut(&p.singer_id) {
                if old.display_name != p.display_name {
                    if old.profile_rev != p.expected_profile_rev {
                        return Err(Failure::RevisionChanged);
                    }
                    old.display_name = p.display_name.clone();
                    old.profile_rev = rev.to_string();
                }
                old.last_used_ms = old.last_used_ms.max(p.last_used_ms);
            } else {
                if profiles.len() >= PROFILE_LIMIT {
                    return Err(Failure::ProfileCapacity);
                }
                let mut new = person(&p.display_name);
                (new.profile_rev, new.granted_ms) = (rev.to_string(), 0);
                new.last_used_ms = p.last_used_ms;
                profiles.insert(p.singer_id.clone(), new);
            }
        }
        for g in &b.parents.consents {
            let p = profiles.get_mut(&g.singer_id).expect("singer of the grant");
            if p.granted_ms == 0 {
                p.granted_ms = g.granted_ms;
                since.insert(g.singer_id.clone(), self.erased_ms);
            } else if p.granted_ms != g.granted_ms {
                return Err(Failure::RevisionChanged);
            }
        }
        let mut receipt = Receipt {
            receipt_rev: rev.to_string(),
            epoch: b.epoch.clone(),
            accepted: vec![],
            duplicate: vec![],
            evicted: vec![],
        };
        for e in &b.events {
            if let Some(reason) = self.refuse.get(&e.event_id) {
                return Err(*reason);
            }
            if self.tombs.contains(&e.event_id) {
                return Err(Failure::ConsentRevoked);
            }
            if e.started_ms < since.get(&e.singer_id).copied().unwrap_or_default() {
                return Err(Failure::InvalidEvent);
            }
            match self.events.get(&e.event_id) {
                Some(old) if old != e => return Err(Failure::EventConflict),
                Some(_) => receipt.duplicate.push(e.event_id.clone()),
                None => receipt.accepted.push(e.event_id.clone()),
            }
        }
        for e in &b.events {
            self.events.insert(e.event_id.clone(), e.clone());
        }
        (self.profiles, self.since, self.rev) = (profiles, since, rev);
        self.receipts.insert(b.batch_id.clone(), receipt.clone());
        Ok(receipt)
    }
    fn serve(&mut self, w: &cloud::Work, now: u64) -> Result<Reply, Error> {
        let songs = matches!(&w.op, Op::Merge(b) if !b.events.is_empty());
        let write = !matches!(w.op, Op::Pull | Op::Status(_));
        if now < self.paused_until && (songs || self.closed && write) {
            self.refused += 1;
            return Err(Error::Paused(self.paused_until - now));
        }
        if match w.op {
            Op::Merge(ref b) if !b.events.is_empty() => self.full,
            Op::Merge(_) => self.stuck,
            Op::Erase(_) | Op::Step(_) => self.stuck,
            _ => false,
        } {
            self.refused += 1;
            return Err(Error::StorageFull(0));
        }
        match &w.op {
            Op::Pull => {
                assert_eq!(self.steps, 0, "read during a deletion");
                self.pulls += 1;
                if w.account.epoch.as_ref().is_some_and(|e| *e != self.epoch()) {
                    return Err(Error::Reject(Failure::EpochChanged));
                }
                let image = Image::fixture(&self.epoch(), self.profiles.clone())
                    .filled(self.rev, self.events.clone());
                Ok(Reply::Image(Box::new(image)))
            }
            Op::Merge(_) if self.steps > 0 => panic!("upload during a deletion"),
            Op::Merge(b) => match self.lose.take() {
                Some(arrived) => {
                    if arrived {
                        self.merge(b).unwrap();
                    }
                    Err(Error::Retry(0))
                }
                None => self.merge(b).map(Reply::Ack).map_err(Error::Reject),
            },
            Op::Erase(e) => {
                if self.jobs.contains_key(&e.request_id) {
                    return Ok(Reply::Job(self.job(&e.request_id)));
                }
                self.rev += u64::from(self.restless);
                if e.epoch != self.epoch() {
                    return Err(Error::Reject(Failure::EpochChanged));
                }
                // In this order: an account without records wants revision 0.
                if e.expected_rev != self.rev.to_string() {
                    return Err(Error::Reject(Failure::RevisionChanged));
                }
                if e.key.as_ref().is_some_and(|id| {
                    !self.profiles.contains_key(id) && !self.events.contains_key(id)
                }) {
                    return Err(Error::Reject(Failure::NotFound));
                }
                // `now` is the time of the Host, which may be wrong.
                let body = e.body(now);
                let [sent, confirmed] = ["sent_ms", "confirmed_ms"].map(|k| body[k].as_u64());
                let waited = sent.unwrap().saturating_sub(confirmed.unwrap());
                let worker = (now + self.delay)
                    .checked_add_signed(-self.clock_off)
                    .unwrap();
                let end = worker.saturating_sub(waited);
                self.erase(&e.kind, e.key.as_deref(), end)?;
                self.steps = std::mem::take(&mut self.long);
                let job = self.job(&e.request_id);
                self.jobs.insert(e.request_id.clone(), job.clone());
                if std::mem::take(&mut self.lose_erase) {
                    return Err(Error::Retry(0));
                }
                Ok(Reply::Job(job))
            }
            Op::Status(_) | Op::Step(_) if std::mem::take(&mut self.forgot) => {
                self.steps = 0;
                Err(Error::Reject(Failure::NotFound))
            }
            Op::Status(id) => Ok(Reply::Job(self.job(id))),
            Op::Step(id) => {
                self.stepped += 1;
                self.steps = self.steps.saturating_sub(1);
                Ok(Reply::Job(self.job(id)))
            }
        }
    }
}

/// One step of the upload worker. False when it would sleep for long.
fn step(s: &mut AppState, c: &mut Cloud, now: &mut u64) -> bool {
    c.turns += 1;
    assert!(c.turns < 3000, "the upload worker never comes to an end");
    match s.stats_plan(*now).unwrap() {
        Plan::Send(w) => {
            let r = c.serve(&w, *now);
            s.stats_commit(&w, r, *now).unwrap();
        }
        Plan::Legacy(i) if c.v1_down => s.stats_legacy_failed(&i, *now, 0),
        Plan::Legacy(i) => {
            let names = account(s).delivery.legacy.as_ref().unwrap().names.clone();
            c.v1.push(names.map(|n| n.into_iter().collect::<Vec<_>>().join("+")));
            s.stats_legacy_gone(&i, None).unwrap();
        }
        Plan::Wait(Some(delay)) if delay <= 60_000 => *now += delay,
        Plan::Wait(_) => return false,
    }
    true
}
/// Seals what was sung and works until nothing is left to do.
fn online(s: &mut AppState, c: &mut Cloud, mut now: u64) -> u64 {
    s.stats_v2_change("42", 5, |a| {
        a.delivery.needs_pull = true;
        a.seal()
    })
    .unwrap();
    for _ in 0..400 {
        if !step(s, c, &mut now) {
            return now;
        }
    }
    panic!("unexpected sync loop");
}
/// The real Worker, which stops the songs of the day after the first one and
/// until the deletion.
pub(super) fn loopback(client: &cloud::Transport) {
    let port = std::env::var("BILIKARA_TEST_STATS_DAILY_PORT").unwrap();
    let mut s = admitted(seed());
    s.sync_runtime().unwrap().root = format!("http://127.0.0.1:{port}");
    s.admit_stats_fixture();
    let work = |s: &mut AppState, now: &mut u64| {
        s.stats_recover().unwrap();
        for _ in 0..100 {
            match s.stats_plan(*now).unwrap() {
                Plan::Send(w) => {
                    let r = w.send(client, || s.stats_current(&w));
                    s.stats_commit(&w, r, *now).unwrap();
                }
                Plan::Legacy(i) => s.stats_legacy_gone(&i, None).unwrap(),
                Plan::Wait(Some(delay)) if delay <= 60_000 => *now += delay,
                Plan::Wait(_) => return,
            }
        }
        panic!("unexpected sync loop");
    };
    let mut now = 100_000;
    sing(&mut s, M, "A", 10_000);
    work(&mut s, &mut now);
    assert_eq!(account(&s).confirmed_plays, 1);
    let song = sing(&mut s, BOB, "B", 20_000);
    let id = singer(&s, "A");
    s.stats_erase_at(5, "profile", Some(id), "", now).unwrap();
    work(&mut s, &mut now);
    let a = account(&s);
    let until = a.delivery.paused_until.unwrap();
    assert!((1..=87_000_000).contains(&(until - now)));
    assert!(!a.delivery.deleting());
    assert!(a.confirmed.is_empty() && !a.profiles[&singer(&s, "B")].local());
    now = until;
    work(&mut s, &mut now);
    assert!(account(&s).confirmed.contains_key(&song));
    assert_eq!(account(&s).delivery.paused_until, None);
}
/// The real Worker and its own clock, over a slow line. Somebody new is
/// singing while somebody else is deleted.
pub(super) fn clocks(client: &cloud::Transport) {
    let ports = std::env::var("BILIKARA_TEST_STATS_CLOCK_PORTS").unwrap();
    let mut done = 0;
    for (port, off) in ports.split(',').zip([-5000, 5000]) {
        let clock = || {
            let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as u64;
            now.checked_add_signed(off).unwrap()
        };
        let work = |s: &mut AppState| {
            s.stats_recover().unwrap();
            for _ in 0..100 {
                match s.stats_plan(clock()).unwrap() {
                    Plan::Send(w) => {
                        let r = w.send(client, || s.stats_current(&w));
                        s.stats_commit(&w, r, clock()).unwrap();
                    }
                    Plan::Legacy(i) => s.stats_legacy_gone(&i, None).unwrap(),
                    Plan::Wait(Some(delay)) if delay <= 10_000 => {
                        std::thread::sleep(std::time::Duration::from_millis(delay))
                    }
                    Plan::Wait(_) => return,
                }
            }
            panic!("unexpected sync loop");
        };
        let mut s = admitted(seed());
        s.sync_runtime().unwrap().root = format!("http://127.0.0.1:{port}");
        s.admit_stats_fixture();
        sing(&mut s, M, "A", clock() - 600_000);
        let kept = sing(&mut s, BOB, "B", clock() - 500_000);
        sing(&mut s, "d", "D", clock() - 400_000);
        work(&mut s);
        assert_eq!(account(&s).confirmed_plays, 3);
        play(&mut s, LEE, "C", clock() - 240_000);
        let id = singer(&s, "A");
        s.stats_erase_at(5, "profile", Some(id), "", clock())
            .unwrap();
        work(&mut s);
        assert!(!account(&s).delivery.deleting());
        let song = stop(&mut s, "C", clock()).unwrap();
        work(&mut s);
        let a = account(&s);
        assert_eq!(a.delivery.dropped, 0);
        assert!(a.confirmed.contains_key(&song));
        assert_eq!(a.confirmed.len(), 3);
        // Two in a row. The version that the first one has left is enough.
        for name in ["C", "D"] {
            let id = singer(&s, name);
            s.stats_erase_at(5, "profile", Some(id), "", clock())
                .unwrap();
        }
        work(&mut s);
        let a = account(&s);
        assert!(!a.delivery.deleting() && a.delivery.rejected_erase.is_none());
        assert_eq!(a.confirmed.keys().collect::<Vec<_>>(), [&kept]);
        assert_eq!(a.epoch.as_deref(), Some("4"));
        done += 1;
    }
    assert_eq!(done, 2);
}
fn restart(s: &AppState) -> AppState {
    let mut seed = s.data.as_ref().unwrap().native_checkpoint();
    // As the Host does when it opens a checkpoint.
    seed.user_sync.loaded_accounts(std::time::Instant::now());
    let mut s = restart_seed(seed);
    if s.sync_store().unwrap().enabled() {
        s.stats_recover().unwrap();
    }
    s
}
fn restart_seed(seed: AppStateSeed) -> AppState {
    let epoch = seed.stats_v2.as_ref().unwrap().accounts["42"].epoch.clone();
    let mut s = admitted(seed);
    // The fixture always starts in epoch 1.
    s.stats_v2_change("42", 5, |a| {
        a.epoch = epoch;
        Ok(())
    })
    .unwrap();
    s
}
fn host(c: &mut Cloud) -> AppState {
    let mut s = admitted(seed());
    online(&mut s, c, 1);
    s
}

fn play(s: &mut AppState, member: &str, name: &str, from: u64) {
    let d = s.data.as_ref().unwrap();
    let mut item = d.current_item.clone().unwrap();
    item.requester_name = name.into();
    let sync = d.user_sync.clone();
    s.change_stats("42", 5, |store| {
        store.start(&sync, Some(member), &item, "song", 7, from as f64 / 1000.);
        assert!(store.qualify(&item, 7));
        Ok(())
    })
    .unwrap();
}
/// Ends the song. Returns its ID if it counts for the account.
fn stop(s: &mut AppState, name: &str, to: u64) -> Option<String> {
    let d = s.data.as_ref().unwrap();
    let mut item = d.current_item.clone().unwrap();
    item.requester_name = name.into();
    let sync = d.user_sync.clone();
    let id = s.stats_v2_store().unwrap().room.open.clone().unwrap();
    s.change_stats("42", 5, |store| {
        store.finish(&sync, &item, 7, to as f64 / 1000.);
        Ok(())
    })
    .unwrap();
    account(s).draft.contains_key(&id).then_some(id)
}
fn sing(s: &mut AppState, member: &str, name: &str, from: u64) -> String {
    play(s, member, name, from);
    stop(s, name, from + 1000).unwrap()
}
fn singer(s: &AppState, name: &str) -> String {
    let mut ids = account(s)
        .profiles
        .iter()
        .filter(|(_, p)| p.display_name == name);
    let id = ids.next().unwrap().0.clone();
    assert!(ids.next().is_none(), "two singers named {name}");
    id
}
fn erase(s: &mut AppState, kind: &str, key: Option<String>) {
    let rev = account(s).rev.clone().unwrap();
    s.stats_erase(5, kind, key, &rev).unwrap();
}
fn manage(s: &mut AppState, action: &str, mut body: Value) {
    let mut v = json!({});
    s.stats_settings(&mut v).unwrap();
    body["confirmed"] = json!(true);
    body["expected_access_revision"] = v["access_revision"].clone();
    s.stats_manage(5, action, &body, 1_000_000).unwrap();
}
fn rename(s: &mut AppState, id: &str, to: &str) {
    let mut v = json!({});
    s.stats_settings(&mut v).unwrap();
    let revision = s
        .stats_context(bilikara_rust::account_stats::Viewer::Host)
        .unwrap()
        .access
        .revision;
    let expected = account(s).profiles[id].profile_rev.clone();
    manage(
        s,
        "stats_rename",
        json!({"profile":access::handle(revision, id),"display_name":to,"expected_profile_rev":expected}),
    );
}
/// The room member is this singer.
fn bind(s: &mut AppState, member: &str, id: &str) {
    s.stats_v2_change("42", 5, |a| {
        a.bindings.insert(member.into(), id.into());
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_host_that_was_offline_never_brings_back_a_deleted_singer() {
    for kind in ["profile", "account"] {
        for (had_it, late_restart) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut c = Cloud::default();
            let mut one = host(&mut c);
            let mut two = host(&mut c);
            sing(&mut one, M, "M", 10_000);
            online(&mut one, &mut c, 20_000);
            if had_it {
                online(&mut two, &mut c, 20_000);
            }
            let offline = sing(&mut two, M, "M", 30_000);
            two.stats_recover().unwrap();
            let key = (kind == "profile").then(|| singer(&one, "M"));
            erase(&mut one, kind, key);
            online(&mut one, &mut c, 50_000);
            assert!(c.events.is_empty() && c.profiles.is_empty());
            assert_eq!(c.v1, [(kind == "profile").then(|| "M".to_owned())]);
            let later = sing(&mut one, M, "M", 60_000);
            online(&mut one, &mut c, 70_000);
            assert_eq!(c.songs(), [&later]);

            if late_restart {
                two = restart(&two);
            }
            online(&mut two, &mut c, 80_000);
            assert_eq!(c.songs(), [&later], "{kind} {had_it}");
            let a = account(&two);
            assert!(a.unsent().next().is_none() && !a.confirmed.contains_key(&offline));
            assert_eq!((a.confirmed_plays, a.delivery.dropped), (1, 1));
            // Whoever sings there from now on is the new singer.
            sing(&mut two, M, "M", 90_000);
            online(&mut two, &mut c, 100_000);
            assert_eq!((c.events.len(), c.profiles.len()), (2, 1));
        }
    }
}

#[test]
fn same_name_songs_from_before_a_deletion_follow_the_shared_cases() {
    let cases = fixture()["same_name"].as_array().unwrap().clone();
    assert_eq!(cases.len(), 5);
    for case in cases {
        let ids: Vec<_> = (1..=2)
            .map(|i| format!("22222222-0000-4000-8000-{i:012}"))
            .collect();
        let mut c = Cloud::default();
        let mut two = host(&mut c);
        for (id, name) in ids.iter().zip(case["cloud"].as_array().unwrap()) {
            c.profiles
                .insert(id.clone(), person(name.as_str().unwrap()));
        }
        c.rev += 1;
        let mut one = host(&mut c);
        let sent = case["sent"] == true;
        if sent {
            online(&mut two, &mut c, 1000);
            bind(&mut two, M, &ids[0]);
        }
        let offline = sing(&mut two, M, "M", 30_000);
        two.stats_recover().unwrap();
        assert_eq!(account(&two).sealed.len(), 1);
        let kind = case["erase"].as_str().unwrap();
        let key = if kind == "event" {
            let song = sing(&mut one, BOB, "X", 31_000);
            online(&mut one, &mut c, 32_000);
            song
        } else {
            ids[0].clone()
        };
        c.erase(kind, Some(&key), 50_000).unwrap();
        if let Some(name) = case["rename"].as_str() {
            c.profiles.get_mut(&ids[1]).unwrap().display_name = name.into();
            c.rev += 1;
        }
        let merges = c.merges;
        online(&mut two, &mut c, 80_000);
        let accepted = u64::from(c.events.contains_key(&offline));
        assert_eq!(accepted, case["accepted"], "{case}");
        assert_eq!(c.merges > merges, case["action"] == "send", "{case}");
        assert_eq!(account(&two).delivery.dropped, 1 - accepted, "{case}");
        assert!(account(&two).unsent().next().is_none());
        // Nobody is stuck: the next song counts.
        let later = sing(&mut two, M, "M", 90_000);
        online(&mut two, &mut c, 100_000);
        assert!(c.events.contains_key(&later), "{case}");
    }
}

#[test]
fn a_permanent_refusal_costs_only_the_refused_songs() {
    for case in fixture()["permanent_rejection"].as_array().unwrap() {
        let mut c = Cloud::with(&[(SINGER, "M")]);
        let mut s = host(&mut c);
        let count = case["events"].as_u64().unwrap();
        for i in 0..count {
            sing(&mut s, M, "M", 10_000 + i * 2000);
        }
        s.stats_recover().unwrap();
        let songs = account(&s).sealed[0].events.clone();
        assert_eq!(songs.len() as u64, count);
        let reason: Failure = serde_json::from_value(case["code"].clone()).unwrap();
        let refused = case["refused"].as_array().unwrap();
        for i in refused {
            let song = &songs[i.as_u64().unwrap() as usize];
            c.refuse.insert(song.event_id.clone(), reason);
        }
        online(&mut s, &mut c, 100_000);
        assert_eq!(c.events.len() as u64, case["accepted"], "{case}");
        assert!(
            songs.iter().all(|e| {
                c.refuse.contains_key(&e.event_id) != c.events.contains_key(&e.event_id)
            })
        );
        let a = account(&s);
        assert_eq!(a.delivery.dropped, refused.len() as u64);
        assert!(a.unsent().next().is_none() && a.profiles.contains_key(SINGER));
        assert_eq!(a.delivery.issue, None);
        assert!(c.merges < 2 * count as usize);
        assert_eq!(
            s.native_diagnostics()["stats_v2"]["dropped"],
            refused.len() as u64
        );
    }
}

#[test]
fn a_new_name_is_one_singer_unless_both_hosts_send_it_at_once() {
    let mut c = Cloud::default();
    let (mut one, mut two) = (host(&mut c), host(&mut c));
    sing(&mut one, M, "M", 10_000);
    sing(&mut two, BOB, "M", 11_000);
    online(&mut one, &mut c, 20_000);
    online(&mut two, &mut c, 40_000);
    assert_eq!((c.profiles.len(), c.events.len()), (1, 2));
    assert_eq!(singer(&one, "M"), singer(&two, "M"));

    // Both have read the account when neither had sent this name yet.
    sing(&mut one, "c", "N", 50_000);
    sing(&mut two, "c", "N", 51_000);
    for s in [&mut one, &mut two] {
        s.stats_manual(5).unwrap();
        let w = send(s, 60_000);
        assert!(matches!(w.op, Op::Pull));
        let r = c.serve(&w, 60_000);
        s.stats_commit(&w, r, 60_000).unwrap();
    }
    for s in [&mut one, &mut two] {
        let mut now = 60_000;
        while step(s, &mut c, &mut now) {}
    }
    assert_eq!((c.profiles.len(), c.events.len()), (3, 4));
    // From then on each Host goes on with its own, and a third one with the
    // most recently used.
    online(&mut one, &mut c, 70_000);
    let mut three = host(&mut c);
    let last = c
        .profiles
        .iter()
        .filter(|(_, p)| p.display_name == "N")
        .max_by_key(|(id, p)| (p.last_used_ms, *id))
        .map(|(id, _)| id.clone())
        .unwrap();
    let song = sing(&mut three, "c", "N", 80_000);
    online(&mut three, &mut c, 90_000);
    assert_eq!(c.events[&song].singer_id, last);
    assert_eq!(c.profiles.len(), 3);
}

#[test]
fn a_lost_reply_keeps_the_singer_and_counts_the_song_once() {
    for (arrived, again) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut c = Cloud::default();
        let mut s = host(&mut c);
        let song = sing(&mut s, M, "M", 10_000);
        let id = singer(&s, "M");
        c.lose = Some(arrived);
        s.stats_recover().unwrap();
        let mut now = 20_000;
        while account(&s).delivery.failures == 0 {
            assert!(step(&mut s, &mut c, &mut now));
        }
        if again {
            s = restart(&s);
        }
        online(&mut s, &mut c, now);
        assert_eq!(c.songs(), [&song]);
        assert_eq!(c.profiles.keys().collect::<Vec<_>>(), [&id]);
        assert_eq!(account(&s).confirmed_plays, 1);
        assert_eq!(account(&s).delivery.dropped, 0);
    }
}

#[test]
fn a_deleted_singer_is_deleted_in_v1_even_if_the_cloud_never_had_them() {
    for sent in [false, true] {
        let mut c = Cloud::default();
        let mut s = host(&mut c);
        sing(&mut s, M, "M", 10_000);
        let kept = sing(&mut s, BOB, "B", 12_000);
        let mut now = 20_000;
        if sent {
            // The first songs were lost on the way. Nobody can know that.
            s.stats_recover().unwrap();
            while account(&s).delivery.failures == 0 {
                c.lose = Some(false);
                assert!(step(&mut s, &mut c, &mut now));
            }
            c.lose = None;
        }
        let id = account(&s)
            .profiles
            .iter()
            .find(|(_, p)| p.sent == sent && (sent || p.display_name == "M"))
            .unwrap()
            .0
            .clone();
        let name = account(&s).profiles[&id].display_name.clone();
        erase(&mut s, "profile", Some(id.clone()));
        assert_eq!(account(&s).delivery.erase.is_some(), sent);
        online(&mut s, &mut c, now);
        assert_eq!(c.v1, [Some(name.clone())]);
        assert_eq!(c.epoch(), "1");
        assert_eq!(c.events.len(), 1);
        assert_eq!(c.events.contains_key(&kept), name == "M");
        assert!(!c.profiles.contains_key(&id));
        assert_eq!(account(&s).delivery.dropped, 0);
        assert!(account(&s).delivery.rejected_erase.is_none());
    }
}

#[test]
fn a_deletion_is_finished_only_when_v1_has_answered_too() {
    let mut c = Cloud::default();
    let mut s = host(&mut c);
    sing(&mut s, M, "M", 10_000);
    sing(&mut s, BOB, "B", 12_000);
    let now = online(&mut s, &mut c, 20_000);
    let status =
        |s: &AppState| s.native_snapshot(true).unwrap()["user_sync"]["stats_v2_status"].clone();
    let id = singer(&s, "M");
    erase(&mut s, "profile", Some(id));
    c.v1_down = true;
    let now = online(&mut s, &mut c, now);
    assert_eq!(c.epoch(), "2");
    assert_eq!(status(&s), "deleting");
    assert!(!account(&s).readable());
    let failures = account(&s).delivery.legacy.as_ref().unwrap().failures;
    assert!((2..10).contains(&failures));
    assert_eq!(account(&s).epoch.as_deref(), Some("2"));
    let mut s = restart(&s);
    assert_eq!(status(&s), "deleting");
    // The songs of the others go on in the meantime.
    let song = sing(&mut s, BOB, "B", now + 1000);
    let now = online(&mut s, &mut c, now + 5000);
    assert!(c.events.contains_key(&song));
    assert_eq!(status(&s), "deleting");
    assert!(c.v1.is_empty());
    c.v1_down = false;
    s.stats_manual(5).unwrap();
    online(&mut s, &mut c, now);
    assert_eq!(c.v1, [Some("M".to_owned())]);
    assert_eq!(status(&s), "ready");
}

#[test]
fn a_deletion_waits_for_its_account_through_sign_out_switch_and_sync_off() {
    for way in ["sign out", "switch", "sync off"] {
        let mut c = Cloud::default();
        let mut s = host(&mut c);
        sing(&mut s, M, "M", 10_000);
        online(&mut s, &mut c, 20_000);
        let id = singer(&s, "M");
        erase(&mut s, "profile", Some(id));
        let request = account(&s).delivery.erase.clone();
        assert!(request.is_some());
        s.sync_change(|sync| {
            match way {
                "sign out" => sync.login(None, "signedOut"),
                "switch" => sync.login(Some("43".into()), "ready"),
                _ => Arc::make_mut(sync.accounts.entry("42".into()).or_default()).disabled = true,
            }
            Ok(())
        })
        .unwrap();
        let checkpoint = s.data.as_ref().unwrap().native_checkpoint();
        assert_eq!(account(&s).delivery.erase, request, "{way}");
        match s.stats_plan(30_000).unwrap() {
            Plan::Wait(None) => {}
            Plan::Send(w) => assert_eq!(w.identity.uid, "43"),
            _ => panic!("{way}"),
        }
        assert_eq!(c.epoch(), "1");
        // Back on the same account, and with sync switched on again.
        let mut seed = checkpoint;
        if let Some(a) = seed.user_sync.accounts.get_mut("42") {
            Arc::make_mut(a).disabled = false;
        }
        let mut s = restart_seed(seed);
        online(&mut s, &mut c, 40_000);
        assert_eq!(c.epoch(), "2", "{way}");
        assert!(c.events.is_empty());
        assert_eq!(c.v1, [Some("M".to_owned())]);
    }
}

#[test]
fn the_song_playing_during_a_deletion_does_not_count_but_the_next_one_does() {
    let mut c = Cloud::default();
    let mut s = host(&mut c);
    sing(&mut s, M, "M", 10_000);
    online(&mut s, &mut c, 20_000);
    let id = singer(&s, "M");
    play(&mut s, M, "M", 25_000);
    erase(&mut s, "profile", Some(id.clone()));
    let now = online(&mut s, &mut c, 30_000);
    assert_eq!(stop(&mut s, "M", now), None);
    let song = sing(&mut s, M, "M", now + 1000);
    online(&mut s, &mut c, now + 5000);
    assert_eq!(c.songs(), [&song]);
    assert_ne!(singer(&s, "M"), id);
}

#[test]
fn a_full_account_keeps_the_new_singer_waiting_and_goes_on_with_the_others() {
    let mut c = Cloud::default();
    let mut s = host(&mut c);
    let waiting = sing(&mut s, M, "M", 10_000);
    c.profiles = remote_profiles(PROFILE_LIMIT);
    c.rev += 1;
    let song = sing(&mut s, BOB, "P7", 12_000);
    let now = online(&mut s, &mut c, 20_000);
    assert_eq!(c.songs(), [&song]);
    assert_eq!(account(&s).delivery.issue, Some(Failure::ProfileCapacity));
    assert_eq!(account(&s).unsent().next().unwrap().event_id, waiting);
    assert_eq!(host_sync(&s)["stats_v2_full"], true);
    // Another new name finds no place on this Host either.
    play(&mut s, "c", "new", now);
    assert_eq!(stop(&mut s, "new", now + 1000), None);
    assert_eq!(account(&s).delivery.dropped, 1);
    // Somebody is deleted. The Worker takes nothing from before that for a
    // new singer, but everything afterwards.
    let id = singer(&s, "P9");
    erase(&mut s, "profile", Some(id));
    let now = online(&mut s, &mut c, now + 2000);
    assert_eq!(account(&s).delivery.issue, None);
    assert_eq!(host_sync(&s)["stats_v2_full"], false);
    assert_eq!(account(&s).delivery.dropped, 2);
    let later = sing(&mut s, M, "M", now + 1000);
    online(&mut s, &mut c, now + 5000);
    assert!(c.events.contains_key(&later) && !c.events.contains_key(&waiting));
    assert_eq!(c.profiles.len(), PROFILE_LIMIT);
}

#[test]
fn a_chosen_name_never_joins_somebody_else() {
    // A new singer is renamed to a name that the cloud already has.
    let mut c = Cloud::with(&[(SINGER, "N")]);
    let mut s = host(&mut c);
    let song = sing(&mut s, BOB, "M", 10_000);
    s.stats_recover().unwrap();
    let id = singer(&s, "M");
    rename(&mut s, &id, "N");
    online(&mut s, &mut c, 30_000);
    assert_eq!(c.events[&song].singer_id, id);
    assert_eq!(c.profiles[&id].display_name, "N");
    assert_eq!(c.profiles.len(), 2);

    // A singer of the cloud gets the name of a new one who still waits.
    let mut c = Cloud::with(&[(SINGER, "X"), (OTHER, "Y")]);
    let mut s = host(&mut c);
    let song = sing(&mut s, BOB, "M", 10_000);
    let id = singer(&s, "M");
    rename(&mut s, SINGER, "M");
    online(&mut s, &mut c, 30_000);
    assert_eq!(c.profiles[SINGER].display_name, "M");
    assert_eq!(c.events[&song].singer_id, id);
    assert_eq!(c.profiles.len(), 3);
}

#[test]
fn a_rename_that_lost_to_a_deletion_or_another_name_is_reported() {
    let mut c = Cloud::with(&[(SINGER, "X")]);
    let mut s = host(&mut c);
    rename(&mut s, SINGER, "Y");
    let p = c.profiles.get_mut(SINGER).unwrap();
    (p.display_name, p.profile_rev) = ("Z".into(), "2".into());
    c.rev += 2;
    online(&mut s, &mut c, 30_000);
    let mut v = json!({});
    s.stats_settings(&mut v).unwrap();
    assert_eq!(v["stats_v2"]["rename_conflict"], true);
    assert_eq!(v["stats_v2"]["profiles"][0]["label"], "Z");
    assert_eq!(c.profiles[SINGER].display_name, "Z");
    rename(&mut s, SINGER, "Y");
    online(&mut s, &mut c, 60_000);
    assert_eq!(c.profiles[SINGER].display_name, "Y");
    assert!(!account(&s).delivery.rename_conflict);

    // The deletion of somebody else does not undo a rename.
    let mut c = Cloud::with(&[(SINGER, "X"), (OTHER, "Y")]);
    let mut s = host(&mut c);
    rename(&mut s, SINGER, "N");
    c.erase("profile", Some(OTHER), 20_000).unwrap();
    online(&mut s, &mut c, 30_000);
    assert_eq!(c.profiles[SINGER].display_name, "N");
    assert!(!account(&s).delivery.rename_conflict);
}

#[test]
fn songs_of_the_others_survive_a_deletion_in_every_state() {
    let shared = &fixture()["epoch_change"];
    for kind in ["event", "profile"] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut one = host(&mut c);
        let songs = [10_000, 12_000].map(|at| sing(&mut one, M, "A", at));
        online(&mut one, &mut c, 20_000);
        let mut two = host(&mut c);
        // Acknowledged but not read back, sealed, and still in the draft.
        let awaiting = sing(&mut two, BOB, "B", 21_000);
        two.stats_recover().unwrap();
        let mut now = 22_000;
        while account(&two).awaiting_pull.is_empty() {
            assert!(step(&mut two, &mut c, &mut now));
        }
        let sealed = sing(&mut two, BOB, "B", 23_000);
        let of_a = sing(&mut two, M, "A", 25_000);
        two.stats_recover().unwrap();
        let old: Vec<_> = account(&two)
            .sealed
            .iter()
            .map(|b| b.batch_id.clone())
            .collect();
        assert_eq!(old.len(), 2);
        let draft = sing(&mut two, BOB, "B", 27_000);
        assert_eq!(account(&two).draft.len(), 1);

        let key = if kind == "event" { &songs[0] } else { SINGER };
        c.erase(kind, Some(key), 50_000).unwrap();
        while account(&two).epoch.as_deref() != Some("2") {
            assert!(step(&mut two, &mut c, &mut now));
        }
        let a = account(&two);
        assert_eq!(a.epoch.as_deref(), shared["epoch_after"].as_str());
        assert!(a.awaiting_pull.is_empty() && a.draft.is_empty());
        assert!(
            a.sealed
                .iter()
                .all(|b| b.epoch == "2" && !old.contains(&b.batch_id))
        );
        while step(&mut two, &mut c, &mut now) {}
        for id in [&awaiting, &sealed, &draft] {
            assert!(c.events.contains_key(id), "{kind}");
        }
        // Only the deletion of the singer concerns the other songs of A.
        assert_eq!(c.events.contains_key(&of_a), kind == "event");
        assert_eq!(c.events.contains_key(&songs[1]), kind == "event");
        assert!(!c.events.contains_key(&songs[0]));
        let count = shared["confirmed_after_reseal"].as_u64().unwrap();
        assert_eq!(
            account(&two).confirmed_plays,
            if kind == "event" { count + 1 } else { 3 }
        );
        assert_eq!(account(&two).delivery.dropped, u64::from(kind == "profile"));
    }
}

#[test]
fn a_new_singer_is_sent_only_after_a_fresh_read() {
    let mut c = Cloud::default();
    let (mut one, mut two) = (host(&mut c), host(&mut c));
    sing(&mut one, M, "M", 10_000);
    online(&mut one, &mut c, 20_000);
    // Nothing tells the second Host that its image is out of date.
    let song = sing(&mut two, M, "M", 30_000);
    two.stats_recover().unwrap();
    assert!(!account(&two).delivery.needs_pull);
    let mut now = 40_000;
    while step(&mut two, &mut c, &mut now) {}
    assert_eq!(c.profiles.len(), 1);
    assert!(c.events.contains_key(&song));
}

#[test]
fn songs_from_before_the_first_read_belong_to_the_singer_of_that_name() {
    let mut c = Cloud::with(&[(SINGER, "M")]);
    let mut s = admitted(seed());
    s.stats_v2_change("42", 5, |a| {
        a.epoch = None;
        Ok(())
    })
    .unwrap();
    let song = sing(&mut s, M, "M", 10_000);
    online(&mut s, &mut c, 20_000);
    assert_eq!(c.events[&song].singer_id, SINGER);
    assert_eq!((c.profiles.len(), account(&s).delivery.dropped), (1, 0));
}

#[test]
fn two_people_of_the_room_stay_two_singers() {
    let mut c = Cloud::with(&[(OTHER, "B")]);
    let mut s = host(&mut c);
    sing(&mut s, BOB, "B", 10_000);
    online(&mut s, &mut c, 20_000);
    let song = sing(&mut s, M, "M", 30_000);
    // Another Host gives B the name that somebody else has here.
    c.profiles.get_mut(OTHER).unwrap().display_name = "M".into();
    c.rev += 1;
    online(&mut s, &mut c, 40_000);
    assert_ne!(c.events[&song].singer_id, OTHER);
    assert_eq!(c.profiles.len(), 2);
}

#[test]
fn a_singer_deleted_before_the_next_read_stays_deleted() {
    let mut c = Cloud::default();
    let (mut one, mut two) = (host(&mut c), host(&mut c));
    sing(&mut two, M, "M", 10_000);
    two.stats_recover().unwrap();
    let mut now = 20_000;
    while account(&two).awaiting_pull.is_empty() {
        assert!(step(&mut two, &mut c, &mut now));
    }
    sing(&mut two, M, "M", now + 1000);
    online(&mut one, &mut c, now + 3000);
    let id = singer(&one, "M");
    erase(&mut one, "profile", Some(id));
    online(&mut one, &mut c, now + 5000);
    let merges = c.merges;
    online(&mut two, &mut c, now + 9000);
    // This Host knows that the Worker had them. It does not even ask.
    assert_eq!(c.merges, merges);
    assert!(c.events.is_empty() && c.profiles.is_empty());
    let a = account(&two);
    assert!(a.profiles.is_empty() && a.unsent().next().is_none());
    assert_eq!(a.delivery.dropped, 1);
}

#[test]
fn the_next_song_of_a_refused_singer_counts() {
    let mut c = Cloud::default();
    let (mut one, mut two) = (host(&mut c), host(&mut c));
    sing(&mut two, M, "M", 10_000);
    two.stats_recover().unwrap();
    let mut now = 20_000;
    while account(&two).delivery.failures == 0 {
        // It arrived, but this Host does not know that.
        c.lose = Some(true);
        assert!(step(&mut two, &mut c, &mut now));
    }
    c.lose = None;
    let id = singer(&two, "M");
    online(&mut one, &mut c, now);
    erase(&mut one, "profile", Some(id.clone()));
    let now = online(&mut one, &mut c, now + 1000);
    let now = online(&mut two, &mut c, now + 5000);
    assert!(c.events.is_empty());
    assert_eq!(account(&two).delivery.dropped, 1);
    let later = sing(&mut two, M, "M", now + 1000);
    online(&mut two, &mut c, now + 5000);
    assert_eq!(c.songs(), [&later]);
    assert_ne!(singer(&two, "M"), id);
}

#[test]
fn a_song_that_only_the_request_spoiled_is_kept() {
    let mut c = Cloud::default();
    let mut s = host(&mut c);
    let song = sing(&mut s, M, "M", 10_000);
    c.refuse.insert(song.clone(), Failure::InvalidRecord);
    s.stats_recover().unwrap();
    let mut now = 20_000;
    while account(&s).delivery.failures < 2 {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert_eq!(account(&s).unsent().count(), 1);
    c.refuse.clear();
    online(&mut s, &mut c, now);
    assert_eq!(c.songs(), [&song]);
    assert_eq!(account(&s).delivery.dropped, 0);
}

#[test]
fn switching_sync_off_withdraws_what_was_not_sent() {
    let mut c = Cloud::default();
    let mut s = host(&mut c);
    let sync = |s: &mut AppState, off: bool| {
        s.sync_change(|v1| {
            Arc::make_mut(v1.accounts.entry("42".into()).or_default()).disabled = off;
            Ok(())
        })
        .unwrap();
    };
    sing(&mut s, M, "M", 10_000);
    s.stats_recover().unwrap();
    sing(&mut s, M, "M", 12_000);
    sync(&mut s, true);
    let a = account(&s);
    assert!(a.unsent().next().is_none() && a.profiles.is_empty());
    // Nothing is recorded now, and nothing comes back later.
    play(&mut s, M, "M", 14_000);
    assert!(s.stats_v2_store().unwrap().room.open.is_none() || stop(&mut s, "M", 15_000).is_none());
    sync(&mut s, false);
    online(&mut s, &mut c, 20_000);
    assert!(c.events.is_empty() && c.profiles.is_empty());
    let later = sing(&mut s, M, "M", 30_000);
    online(&mut s, &mut c, 40_000);
    assert_eq!(c.songs(), [&later]);
}

#[test]
fn a_singer_that_may_have_arrived_keeps_their_id() {
    for deleted in [false, true] {
        let mut c = Cloud::with(&[(OTHER, "X")]);
        let (mut one, mut two) = (host(&mut c), host(&mut c));
        let of_x = sing(&mut one, BOB, "X", 8000);
        let song = sing(&mut two, M, "M", 10_000);
        let id = singer(&two, "M");
        two.stats_recover().unwrap();
        let mut now = 20_000;
        while account(&two).delivery.failures == 0 {
            c.lose = Some(false);
            assert!(step(&mut two, &mut c, &mut now));
        }
        c.lose = None;
        sing(&mut one, M, "M", 12_000);
        online(&mut one, &mut c, 20_000);
        if deleted {
            c.erase("event", Some(&of_x), 30_000).unwrap();
        }
        online(&mut two, &mut c, 40_000);
        assert_eq!(c.events[&song].singer_id, id);
        assert_eq!(c.profiles.len(), 3);
        assert_eq!(account(&two).delivery.dropped, 0);
    }
}

#[test]
fn a_song_from_before_a_deletion_joins_nobody_who_appears_later() {
    let mut c = Cloud::with(&[(OTHER, "X")]);
    let (mut one, mut two) = (host(&mut c), host(&mut c));
    let of_x = sing(&mut one, BOB, "X", 8000);
    online(&mut one, &mut c, 9000);
    let song = sing(&mut two, M, "M", 10_000);
    c.erase("event", Some(&of_x), 20_000).unwrap();
    two.stats_manual(5).unwrap();
    let mut now = 30_000;
    while account(&two).epoch.as_deref() != Some("2") {
        assert!(step(&mut two, &mut c, &mut now));
    }
    sing(&mut one, "c", "M", 31_000);
    online(&mut one, &mut c, 40_000);
    let id = singer(&one, "M");
    online(&mut two, &mut c, 60_000);
    assert_ne!(c.events[&song].singer_id, id);
    assert_eq!(c.profiles.len(), 3);
}

/// Previous names of the older service with some songs each, not sent yet.
fn legacy(s: &mut AppState, people: &[(&str, usize)]) {
    let (mut singers, mut songs) = (vec![], vec![]);
    for (i, (name, count)) in people.iter().enumerate() {
        let who = format!("22222222-0000-4000-8000-{i:012}");
        singers.push(
            json!({"singer_id":who,"display_name":name,"name_updated_at":1,"last_used_at":1}),
        );
        songs.extend((0..*count).map(|n| {
            json!({"event_id":format!("33333333-0000-4000-8000-{i:06}{n:06}"),"singer_id":who,
                "bvid":"BV1z84y1p7oS","page":1,"ended_at":1000})
        }));
    }
    let rows = json!({"singers":singers,"songs":songs});
    s.sync_change(|v1| {
        let a = json!({"view":rows,"draft":rows});
        let a = serde_json::from_value(a).unwrap();
        v1.accounts.insert("42".into(), Arc::new(a));
        v1.account_mut();
        Ok(())
    })
    .unwrap();
}
fn host_sync(s: &AppState) -> Value {
    s.native_snapshot(true).unwrap()["user_sync"].clone()
}

#[test]
fn unsent_songs_are_what_switching_sync_off_loses_in_both_services() {
    let mut c = Cloud::default();
    let mut s = host(&mut c);
    legacy(&mut s, &[("Old", 2)]);
    assert_eq!(host_sync(&s)["unsent_songs"], 2);
    // One song is accepted but not read back, one sealed and one a draft.
    sing(&mut s, M, "M", 10_000);
    s.stats_recover().unwrap();
    assert_eq!(host_sync(&s)["unsent_songs"], 3);
    let mut now = 11_000;
    while account(&s).awaiting_pull.is_empty() {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert_eq!(host_sync(&s)["unsent_songs"], 2);
    sing(&mut s, M, "M", 12_000);
    s.stats_recover().unwrap();
    sing(&mut s, BOB, "B", 14_000);
    assert_eq!(host_sync(&s)["unsent_songs"], 4);
    let mut settings = json!({"unsent_songs":2});
    s.stats_settings(&mut settings).unwrap();
    assert_eq!(settings["unsent_songs"], 4);

    // Switching off drops the same songs at a service that cannot take them.
    let closed = app(s.data.as_ref().unwrap().native_checkpoint());
    assert!(!closed.stats_enabled());
    let closed = host_sync(&closed);
    assert_eq!(closed["unsent_songs"], 4);
    assert!(closed.get("allow_remote_account_records").is_none());

    // Signing out keeps the songs of the account, so nobody has to be asked.
    s.sync_change(|v1| {
        v1.login(None, "signedOut");
        Ok(())
    })
    .unwrap();
    assert!(host_sync(&s).get("unsent_songs").is_none());
    assert_eq!(account(&s).unsent().count(), 2);
    s.sync_change(|v1| {
        v1.login(Some("42".into()), "ready");
        Ok(())
    })
    .unwrap();
    assert_eq!(host_sync(&s)["unsent_songs"], 4);
    s.sync_change(|v1| {
        v1.account_mut().unwrap().disable();
        Ok(())
    })
    .unwrap();
    assert!(host_sync(&s).get("unsent_songs").is_none());
    assert_eq!(account(&s).unsent().count(), 0);
}

#[test]
fn only_the_host_reads_whether_the_account_is_shared() {
    let mut s = host(&mut Cloud::default());
    for enabled in [false, true] {
        s.stats_share("42", 5, enabled).unwrap();
        assert_eq!(host_sync(&s)["allow_remote_account_records"], enabled);
        let remote = s.native_snapshot(false).unwrap().to_string();
        assert!(!remote.contains("allow_remote_account_records"));
        assert!(!remote.contains("unsent_songs"));
    }
}

#[test]
fn the_songs_of_a_singer_are_what_a_deletion_removes() {
    let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
    let mut one = host(&mut c);
    sing(&mut one, M, "A", 10_000);
    sing(&mut one, M, "A", 12_000);
    online(&mut one, &mut c, 20_000);
    let mut s = host(&mut c);
    // Two records of the older service have the name, one is somebody else.
    legacy(&mut s, &[("A", 2), ("A", 1), ("a", 4)]);
    let read = |s: &AppState, name: &str| {
        let mut v = json!({});
        s.stats_settings(&mut v).unwrap();
        let list = v["stats_v2"]["profiles"].as_array().unwrap().clone();
        let p = list.into_iter().find(|p| p["label"] == name).unwrap();
        (
            p["plays"].clone(),
            p["legacy_plays"].clone(),
            p["last_used_at"].clone(),
        )
    };
    let used = |s: &AppState, id: &str| json!(account(s).profiles[id].last_used_ms);
    assert_eq!(read(&s, "A"), (json!(2), json!(3), used(&s, SINGER)));
    assert_eq!(read(&s, "B"), (json!(0), json!(0), json!(100)));

    // The reply to this song is lost, but the next image shows it.
    sing(&mut s, M, "A", 21_000);
    s.stats_recover().unwrap();
    assert_eq!(read(&s, "A").0, 3);
    let mut now = 22_000;
    c.lose = Some(true);
    while c.lose.is_some() {
        assert!(step(&mut s, &mut c, &mut now));
    }
    assert_eq!(account(&s).unsent().count(), 1);
    assert_eq!(read(&s, "A").0, 3);
    let shown = Arc::new(c.events.clone());
    s.stats_v2_change("42", 5, |a| {
        a.confirmed = shown;
        a.totals.insert(SINGER.into(), 3);
        Ok(())
    })
    .unwrap();
    assert_eq!(read(&s, "A").0, 3);

    // Accepted, sealed and in the draft.
    while account(&s).awaiting_pull.is_empty() {
        assert!(step(&mut s, &mut c, &mut now));
    }
    sing(&mut s, M, "A", now + 1000);
    s.stats_recover().unwrap();
    sing(&mut s, M, "A", now + 3000);
    sing(&mut s, BOB, "B", now + 5000);
    let (plays, old, last) = read(&s, "A");
    assert_eq!((plays, old), (json!(5), json!(3)));
    assert!(last.as_u64().unwrap() > 21_000);
    assert_eq!(read(&s, "B").0, 1);

    // A v1 record that is being deleted already is not counted again.
    s.sync_change(|v1| {
        v1.begin_delete("22222222-0000-4000-8000-000000000000");
        Ok(())
    })
    .unwrap();
    assert_eq!(read(&s, "A").1, 1);
}

fn previous_names(s: &AppState) -> Vec<String> {
    let v1 = &s.sync_store().unwrap().accounts["42"];
    let mut names: Vec<_> = v1
        .view
        .singers
        .iter()
        .map(|s| s.display_name.clone())
        .collect();
    names.sort();
    names
}
/// What the settings say about the previous names of this singer.
fn followed(s: &AppState, id: &str) -> Value {
    let mut v = json!({});
    s.stats_settings(&mut v).unwrap();
    let viewer = bilikara_rust::account_stats::Viewer::Host;
    let key = access::handle(s.stats_context(viewer).unwrap().access.revision, id);
    let list = v["stats_v2"]["profiles"].as_array().unwrap().clone();
    let p = list.into_iter().find(|p| p["handle"] == key).unwrap();
    p["legacy_rename"].clone()
}
/// Another Host renames the singer.
fn renamed_elsewhere(c: &mut Cloud, name: &str) {
    let p = c.profiles.get_mut(SINGER).unwrap();
    (p.display_name, p.profile_rev) = (name.into(), (c.rev + 2).to_string());
    c.rev += 2;
}

#[test]
fn previous_names_follow_a_rename_of_any_host_in_the_same_checkpoint() {
    for way in ["here", "elsewhere", "lost"] {
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, "B")]);
        let mut s = host(&mut c);
        legacy(&mut s, &[("A", 2), ("A", 1), ("C", 1)]);
        assert!(followed(&s, SINGER).is_null());
        match way {
            "here" => rename(&mut s, SINGER, "N"),
            "lost" => rename(&mut s, SINGER, "Y"),
            _ => {}
        }
        if way != "here" {
            renamed_elsewhere(&mut c, "N");
        }
        // Nothing happens before the cloud has decided.
        assert_eq!(previous_names(&s), ["A", "A", "C"], "{way}");
        assert_eq!(s.stats_take_names(), None);
        online(&mut s, &mut c, 30_000);
        assert_eq!(account(&s).profiles[SINGER].display_name, "N");
        let check = |s: &AppState| {
            assert_eq!(previous_names(s), ["C", "N", "N"], "{way}");
            let note = json!({"old_name":"A","renamed":true});
            assert_eq!(followed(s, SINGER), note);
            assert!(followed(s, OTHER).is_null());
            // One batch of its own, before the songs of the draft.
            let sync = s.sync_store().unwrap();
            let sealed = &sync.accounts["42"].sealed;
            assert_eq!(sealed.len(), 1);
            assert_eq!((sealed[0].singers.len(), sealed[0].songs.len()), (2, 0));
            assert!(!sync.names_settled());
        };
        check(&s);
        assert_eq!(s.stats_take_names(), Some(5));
        assert_eq!(s.stats_take_names(), None);
        s.stats_keep_names();
        assert_eq!(s.stats_take_names(), Some(5));

        // The program ends before v1 has sent anything.
        let mut s = restart(&s);
        check(&s);
        online(&mut s, &mut c, 60_000);
        check(&s);
        // Confirmed by v1. The next rename can follow as well.
        s.sync_change(|v1| {
            let batch = v1.accounts["42"].sealed[0].clone();
            v1.account_mut().unwrap().acknowledge(&batch);
            v1.names_sent(&batch);
            assert!(v1.names_settled());
            Ok(())
        })
        .unwrap();
        renamed_elsewhere(&mut c, "O");
        online(&mut s, &mut c, 90_000);
        assert_eq!(previous_names(&s), ["C", "O", "O"], "{way}");
        assert_eq!(followed(&s, SINGER)["old_name"], "N");
    }
}

#[test]
fn a_singer_only_known_here_takes_the_previous_names_along_at_once() {
    let mut c = Cloud::default();
    let mut s = host(&mut c);
    legacy(&mut s, &[("M", 2)]);
    sing(&mut s, M, "M", 10_000);
    let id = singer(&s, "M");
    rename(&mut s, &id, "N");
    assert_eq!(previous_names(&s), ["N"]);
    assert_eq!(followed(&s, &id)["renamed"], true);
    online(&mut s, &mut c, 20_000);
    assert_eq!(c.profiles[&id].display_name, "N");
    assert_eq!(followed(&s, &id)["renamed"], true);
}

#[test]
fn previous_names_stay_when_v1_is_busy_or_the_name_is_not_clear() {
    const C: &str = "22222222-0000-4000-8000-000000000001";
    for way in [
        "deleting",
        "renaming",
        "unread",
        "taken in v1",
        "taken",
        "shared",
    ] {
        let other = match way {
            "taken" => "N",
            "shared" => "A",
            _ => "B",
        };
        let mut c = Cloud::with(&[(SINGER, "A"), (OTHER, other)]);
        let mut s = host(&mut c);
        let second = if way == "taken in v1" { "N" } else { "C" };
        legacy(&mut s, &[("A", 2), (second, 1)]);
        s.sync_change(|v1| {
            match way {
                "deleting" => {
                    v1.begin_delete(C);
                }
                "renaming" => assert!(v1.rename_profile(C, "D", 9)),
                "unread" => v1.account_mut().unwrap().needs_pull = true,
                _ => {}
            }
            Ok(())
        })
        .unwrap();
        let before = previous_names(&s);
        rename(&mut s, SINGER, "N");
        online(&mut s, &mut c, 30_000);
        assert_eq!(account(&s).profiles[SINGER].display_name, "N");
        assert_eq!(previous_names(&s), before, "{way}");
        assert!(s.sync_store().unwrap().accounts["42"].sealed.is_empty());
        assert_eq!(s.stats_take_names(), None);
        // A name that somebody else has now is theirs.
        let left = match way {
            "shared" => Value::Null,
            _ => json!({"old_name":"A","renamed":false}),
        };
        assert_eq!(followed(&s, SINGER), left, "{way}");
        if way != "deleting" {
            continue;
        }
        // The next name does not hide what the first one left behind.
        rename(&mut s, SINGER, "O");
        online(&mut s, &mut c, 60_000);
        assert_eq!(followed(&s, SINGER), left);
        // With the old name back, nothing is left behind.
        rename(&mut s, SINGER, "A");
        online(&mut s, &mut c, 90_000);
        assert!(followed(&s, SINGER).is_null());
        assert_eq!(previous_names(&s), before);
    }
}

#[test]
fn without_admission_a_rename_leaves_v1_alone() {
    let mut s = app(seed());
    legacy(&mut s, &[("A", 1)]);
    for name in ["A", "N"] {
        s.stats_v2_change("42", 5, |a| {
            a.profiles.insert(SINGER.into(), person(name));
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(previous_names(&s), ["A"]);
    assert!(account(&s).delivery.old_names.is_empty());
    assert!(s.sync_store().unwrap().accounts["42"].sealed.is_empty());
}
