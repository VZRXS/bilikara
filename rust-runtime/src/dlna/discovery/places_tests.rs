// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::dlna::test_support::{description, run};

const TV: Ipv4Addr = Ipv4Addr::new(192, 168, 7, 20);
const FLOOD: Ipv4Addr = Ipv4Addr::new(192, 168, 7, 66);
const OWN: Ipv4Addr = Ipv4Addr::new(192, 168, 7, 2);

fn host(number: usize) -> Ipv4Addr {
    Ipv4Addr::from(u32::from(Ipv4Addr::new(10, 0, 0, 0)) + number as u32)
}

fn at(host: Ipv4Addr, path: &str) -> String {
    format!("http://{host}:49152/{path}")
}

fn renderer(location: &str, name: &str, udn: &str) -> Renderer {
    let description = dlna_policy::read_description(
        &description(name, "").replace("uuid:fixture", udn),
        location,
        "",
        "",
        AddressScope::Lan,
    )
    .unwrap();
    Renderer {
        description,
        local_address: OWN,
        context: DeviceContext::new(DiscoverySource::Notify, location, udn, ""),
    }
}

/// Places with their own clock. Loads are tasks that never end by themselves.
struct Table {
    places: Places,
    now: Instant,
    /// Location, number and task of each load in the order of their start.
    started: Vec<(String, u64, AbortHandle)>,
}

impl Table {
    fn new() -> Self {
        Self {
            places: Places::default(),
            now: Instant::now(),
            started: Vec::new(),
        }
    }

    fn heard(host: Ipv4Addr, path: &str, udn: &str, server: &str) -> Heard {
        Heard {
            location: at(host, path),
            host,
            udn: udn.into(),
            server: server.into(),
            source: DiscoverySource::Notify,
            reply_on: None,
        }
    }

    fn admit(&mut self, (heard, attempt): (Heard, u8)) {
        if self.places.has_room_for(heard.host) {
            let context = DeviceContext::new(heard.source, &heard.location, &heard.udn, "");
            self.places.admit(heard, OWN, context, attempt, self.now);
        }
    }

    /// Like a message in a search. Returns the attempt that it led to.
    fn hear_as(&mut self, host: Ipv4Addr, path: &str, udn: &str, server: &str) -> Option<u8> {
        let new = self
            .places
            .hear(Self::heard(host, path, udn, server), self.now)?;
        let attempt = new.1;
        self.admit(new);
        Some(attempt)
    }

    fn hear(&mut self, host: Ipv4Addr, path: &str) -> Option<u8> {
        self.hear_as(host, path, "", "")
    }

    /// Starts all loads that may start, and names them.
    fn start(&mut self) -> Vec<String> {
        let before = self.started.len();
        while self.places.start_next(self.now, |request, id| {
            let task = tokio::spawn(std::future::pending::<()>()).abort_handle();
            self.started.push((request.location, id, task.clone()));
            task
        }) {}
        self.started[before..].iter().map(|s| s.0.clone()).collect()
    }

    fn pass(&mut self, time: Duration) {
        self.now += time;
    }

    fn finish(&mut self, location: &str, result: Result<Renderer, DlnaError>) -> bool {
        let (_, id, _) = self
            .started
            .iter()
            .rfind(|(started, ..)| started == location)
            .expect("it was loaded");
        self.places.finished(location, *id, &result, self.now)
    }

    fn describe(&mut self, host: Ipv4Addr, path: &str, name: &str, udn: &str) {
        self.hear_as(host, path, udn, "");
        self.start();
        let location = at(host, path);
        assert!(self.finish(&location, Ok(renderer(&location, name, udn))));
    }

    fn names(&self) -> Vec<String> {
        let renderers = self.places.renderers();
        renderers.into_iter().map(|r| r.description.name).collect()
    }

    fn places_of(&self, host: Ipv4Addr) -> usize {
        let candidates = self.places.candidates.values();
        candidates.filter(|c| c.host == host).count()
    }

    fn loads(&self) -> Vec<Ipv4Addr> {
        let candidates = self.places.candidates.values();
        candidates
            .filter(|c| c.load().is_some())
            .map(|c| c.host)
            .collect()
    }
}

#[test]
fn a_description_is_loaded_once() {
    run(async {
        let mut table = Table::new();
        assert_eq!(table.hear(TV, "a"), Some(1));
        assert_eq!(table.hear(TV, "a"), None);
        assert_eq!(table.start(), [at(TV, "a")]);
        assert_eq!(table.hear(TV, "a"), None);
        assert!(table.start().is_empty());
        let location = at(TV, "a");
        assert!(table.finish(&location, Ok(renderer(&location, "TV", "uuid:tv"))));
        assert!(!table.finish(&location, Ok(renderer(&location, "TV", "uuid:tv"))));
        table.pass(Duration::from_secs(30));
        assert_eq!(table.hear(TV, "a"), None);
        assert!(table.start().is_empty());
        assert_eq!(table.names(), ["TV"]);
    });
}

#[test]
fn what_was_heard_last_is_loaded_first_and_loads_are_limited() {
    run(async {
        let mut table = Table::new();
        for path in ["a", "b", "c", "d", "e", "f"] {
            table.hear(TV, path);
        }
        table.hear(TV, "b");
        assert_eq!(table.start(), ["b", "f", "e", "d"].map(|path| at(TV, path)));
        for number in 0..30 {
            table.hear(host(number), "x");
        }
        let started = table.start();
        assert_eq!(started.len(), MAX_LOADS - MAX_LOADS_PER_HOST);
        assert_eq!(started[0], at(host(29), "x"));
        assert_eq!(table.loads().len(), MAX_LOADS);
        // An answer makes room for the next one.
        assert!(table.finish(&at(TV, "b"), Err(PolicyError::NotRenderer.into())));
        assert_eq!(table.start(), [at(host(17), "x")]);
    });
}

#[test]
fn a_slow_load_gives_way_only_to_something_newer() {
    run(async {
        let mut table = Table::new();
        for path in ["old", "a", "b", "c", "d"] {
            table.hear(TV, path);
        }
        assert_eq!(table.start().len(), 4);
        table.pass(LOAD_PATIENCE);
        assert!(table.start().is_empty(), "the old one has no better claim");
        table.hear(TV, "new");
        assert_eq!(table.start(), [at(TV, "new")]);
        assert!(table.started[3].2.id() != table.started[4].2.id());
        let ended = table.places.take_ended();
        assert_eq!(ended.len(), 1);
        // The one that was replaced, "a", keeps its place and comes back.
        for path in ["b", "c"] {
            assert!(table.finish(&at(TV, path), Err(PolicyError::NotRenderer.into())));
        }
        assert_eq!(table.start(), [at(TV, "a"), at(TV, "old")]);
        table.pass(LOAD_PATIENCE * 10);
        assert!(table.start().is_empty(), "nothing waits, so all go on");
        assert_eq!(table.loads().len(), 4);
    });
}

#[test]
fn addresses_share_the_loads() {
    run(async {
        let mut table = Table::new();
        for number in 0..4 {
            for path in 0..8 {
                table.hear(host(number), &path.to_string());
            }
        }
        assert_eq!(table.start().len(), MAX_LOADS);
        table.hear(TV, "tv");
        assert!(table.start().is_empty());
        // The flood goes on and is heard later than the television each time.
        for number in 0..4 {
            table.hear(host(number), "later");
        }
        table.pass(LOAD_PATIENCE);
        assert_eq!(table.start()[0], at(TV, "tv"));
        assert_eq!(table.loads().len(), MAX_LOADS);
    });
}

#[test]
fn a_flood_from_one_address_costs_only_itself() {
    run(async {
        let mut table = Table::new();
        table.describe(TV, "tv", "TV", "uuid:tv");
        table.hear(host(1), "slow");
        table.start();
        table.hear(host(2), "waiting");
        for number in 0..1000 {
            table.hear(FLOOD, &number.to_string());
            table.start();
        }
        assert_eq!(table.places_of(FLOOD), MAX_PLACES_PER_HOST);
        for (host, places) in [(TV, 1), (host(1), 1), (host(2), 1)] {
            assert_eq!(table.places_of(host), places);
        }
        assert_eq!(table.names(), ["TV"]);
        // Its newest one is among those that are still known.
        assert_eq!(table.hear(FLOOD, "999"), None);
        assert_eq!(table.hear(FLOOD, "500"), Some(1));
    });
}

#[test]
fn a_flood_from_many_addresses_leaves_the_receivers() {
    run(async {
        let mut table = Table::new();
        for number in 0..5 {
            let name = format!("TV {number}");
            table.describe(host(number), "tv", &name, &format!("uuid:{number}"));
        }
        for number in 100..1500 {
            table.hear(host(number), "x");
            table.start();
        }
        assert_eq!(table.places.candidates.len(), MAX_PLACES);
        assert_eq!(table.names().len(), 5);
        // The one that was heard last is there.
        assert_eq!(table.places_of(host(1499)), 1);
    });
}

#[test]
fn receivers_go_last_and_the_longest_silent_first() {
    run(async {
        let mut table = Table::new();
        for number in 0..MAX_PLACES {
            table.describe(host(number), "tv", "TV", &format!("uuid:{number}"));
        }
        table.hear(host(0), "tv");
        assert!(!table.places.take_ended().iter().any(|_| true));
        table.places.take_changed();
        assert_eq!(table.hear(TV, "new"), Some(1));
        assert_eq!(table.places.candidates.len(), MAX_PLACES);
        assert_eq!(table.places_of(host(0)), 1);
        assert_eq!(table.places_of(host(1)), 0, "silent for the longest time");
        assert!(table.places.take_changed());
        // The place of a description is taken before that of a receiver.
        assert_eq!(table.hear(host(999), "new"), Some(1));
        assert_eq!(table.places_of(TV), 0);
        assert_eq!(table.names().len(), MAX_PLACES - 1);
    });
}

#[test]
fn receivers_of_one_address_do_not_push_out_each_other() {
    run(async {
        let mut table = Table::new();
        for number in 0..MAX_PLACES_PER_HOST {
            table.describe(TV, &number.to_string(), "Room", &format!("uuid:{number}"));
        }
        assert!(!table.places.has_room_for(TV));
        table.hear(TV, "one more");
        assert_eq!(table.names().len(), MAX_PLACES_PER_HOST);
        assert!(table.start().is_empty());
        assert!(table.places.has_room_for(FLOOD));
    });
}

#[test]
fn whatever_loses_its_place_ends_its_request() {
    run(async {
        let mut table = Table::new();
        // Pushed out: a full table of loads and places of one address each.
        for path in 0..MAX_LOADS_PER_HOST {
            table.hear(TV, &path.to_string());
        }
        table.start();
        table.hear_as(host(1), "leaves", "uuid:leaves", "");
        table.start();
        for path in 0..MAX_PLACES_PER_HOST - MAX_LOADS_PER_HOST {
            table.describe_all_but_loads(path);
        }
        assert!(table.places.take_ended().is_empty());
        table.hear(TV, "new");
        let pushed_out = table.places.take_ended();
        assert_eq!(pushed_out.len(), 1);
        table.places.leave(host(1), "uuid:leaves");
        assert_eq!(table.places.take_ended().len(), 1);
        tokio::task::yield_now().await;
        let ended = |location: String| {
            let task = table.started.iter().find(|s| s.0 == location).unwrap();
            task.2.is_finished()
        };
        assert!(ended(at(TV, "0")));
        assert!(ended(at(host(1), "leaves")));
        assert!(!ended(at(TV, "1")));
        // The end of the search takes the rest.
        assert_eq!(table.places.end_loads().len(), MAX_LOADS_PER_HOST - 1);
        tokio::task::yield_now().await;
        assert!(table.started.iter().all(|(_, _, task)| task.is_finished()));
    });
}

impl Table {
    /// A receiver beside loads that fill the share of its address.
    fn describe_all_but_loads(&mut self, number: usize) {
        let location = at(TV, &format!("receiver {number}"));
        let context = DeviceContext::new(DiscoverySource::Notify, &location, "", "");
        let mut heard = Self::heard(TV, "", "", "");
        heard.location = location.clone();
        self.places.admit(heard, OWN, context, 1, self.now);
        let candidate = self.places.candidates.get_mut(&location).unwrap();
        candidate.state = State::Gated;
    }
}

#[test]
fn a_failure_that_can_pass_is_tried_three_times_with_growing_pauses() {
    run(async {
        let mut table = Table::new();
        let location = at(TV, "a");
        for (attempt, pause) in [(1, 1), (2, 2)] {
            assert_eq!(table.hear(TV, "a"), Some(attempt));
            table.start();
            assert!(table.finish(&location, Err(DlnaError::new(ErrorCode::Connect))));
            table.pass(Duration::from_secs(pause) - Duration::from_millis(1));
            assert!(table.places.due_again(table.now).is_empty());
            table.pass(Duration::from_millis(1));
            assert!(
                table.places.due_again(table.now).is_empty(),
                "nothing was heard since"
            );
        }
        assert_eq!(table.hear(TV, "a"), Some(3));
        table.start();
        assert!(table.finish(&location, Err(DlnaError::new(ErrorCode::Connect))));
        table.pass(Duration::from_secs(20));
        assert_eq!(table.hear(TV, "a"), None);
        assert!(table.places.due_again(table.now).is_empty());
        table.pass(FAILURE_TTL);
        assert_eq!(table.hear(TV, "a"), Some(1));
    });
}

#[test]
fn a_message_during_a_pause_counts_when_it_is_over() {
    run(async {
        let mut table = Table::new();
        for (path, udn) in [("a", "uuid:a"), ("b", "uuid:b")] {
            table.hear_as(TV, path, udn, "");
            table.start();
            let failed = Err(DlnaError::new(ErrorCode::HttpStatus).status(503));
            assert!(table.finish(&at(TV, path), failed));
            assert_eq!(table.hear_as(TV, path, udn, ""), None);
        }
        // This one has left again.
        table.places.leave(TV, "uuid:b");
        let due = table.places.wake_at(table.now).unwrap();
        assert_eq!(due, table.now + DESCRIPTION_RETRY);
        table.pass(DESCRIPTION_RETRY);
        let mut again = table.places.due_again(table.now);
        assert_eq!(again.len(), 1);
        let (heard, attempt) = again.pop().unwrap();
        assert_eq!((heard.location.as_str(), attempt), (&*at(TV, "a"), 2));
        assert!(table.places.due_again(table.now).is_empty());
        table.admit((heard, attempt));
        assert_eq!(table.start(), [at(TV, "a")]);
    });
}

#[test]
fn failures_are_bounded_and_a_flood_forgets_its_own() {
    run(async {
        let mut table = Table::new();
        let fail = |table: &mut Table, host, path: &str| {
            assert_eq!(table.hear(host, path), Some(1));
            table.start();
            assert!(table.finish(&at(host, path), Err(PolicyError::NotRenderer.into())));
        };
        fail(&mut table, TV, "server");
        for number in 0..MAX_FAILURES * 2 {
            table.pass(Duration::from_millis(1));
            fail(&mut table, FLOOD, &number.to_string());
        }
        assert_eq!(table.places.failures.len(), MAX_FAILURES);
        assert_eq!(table.hear(TV, "server"), None, "still known");
        assert_eq!(table.hear(FLOOD, "0"), Some(1), "forgotten");
    });
}

/// UDA 1.1 1.2.3.
#[test]
fn a_byebye_counts_only_for_the_address_that_sent_it() {
    run(async {
        let mut table = Table::new();
        table.describe(TV, "tv", "TV", "uuid:tv");
        table.describe(host(1), "tv", "TV", "uuid:tv");
        table.describe(TV, "other", "Speaker", "uuid:speaker");
        // The message said nothing about the device, but the description did.
        table.hear(TV, "silent");
        table.start();
        let location = at(TV, "silent");
        table.finish(&location, Ok(renderer(&location, "Silent", "uuid:silent")));
        table.places.leave(FLOOD, "uuid:tv");
        assert_eq!(table.places.candidates.len(), 4);
        table.places.leave(TV, "uuid:tv");
        table.places.leave(TV, "uuid:silent");
        assert_eq!(table.names(), ["Speaker", "TV"]);
        assert_eq!(
            table.places.renderers()[1].description.location,
            at(host(1), "tv")
        );
        table.places.leave(host(1), "uuid:tv");
        assert_eq!(table.names(), ["Speaker"]);
    });
}

#[test]
fn the_list_has_one_row_per_device_in_the_order_of_names() {
    run(async {
        let mut table = Table::new();
        table.describe(host(1), "a", "sofa", "uuid:1");
        table.describe(host(2), "a", "Bedroom", "uuid:2");
        table.describe(host(3), "a", "bedroom", "uuid:0");
        table.describe(host(4), "a", "Éclair", "uuid:4");
        assert_eq!(table.names(), ["bedroom", "Bedroom", "sofa", "Éclair"]);
        // The television has restarted on another port.
        table.describe(host(1), "b", "Sofa 2", "uuid:1");
        assert_eq!(table.names(), ["bedroom", "Bedroom", "Sofa 2", "Éclair"]);
        // The other description does not come back by being heard again.
        table.hear(host(1), "a");
        assert_eq!(table.names()[2], "Sofa 2");
        table.pass(CANDIDATE_TTL - Duration::from_secs(1));
        table.hear(host(1), "a");
        table.pass(Duration::from_secs(1));
        table.places.expire(table.now);
        assert_eq!(table.names(), ["sofa"]);
    });
}

#[test]
fn a_server_that_is_named_later_is_kept_and_classified() {
    use dlna_policy::VendorClass;
    run(async {
        let mut table = Table::new();
        table.describe(TV, "tv", "TV", "uuid:tv");
        assert!(table.places.take_changed());
        assert_eq!(
            table.places.renderers()[0].description.vendor_class,
            VendorClass::Generic
        );
        table.hear_as(TV, "tv", "", "");
        assert!(!table.places.take_changed());
        table.hear_as(TV, "tv", "", "Linux/4 UPnP/1.0 HPPLAY/3");
        assert!(table.places.take_changed());
        // The first name stays, or two spellings would change the list for ever.
        table.hear_as(TV, "tv", "", "Other/1");
        assert!(!table.places.take_changed());
        let named = &table.places.renderers()[0];
        assert_eq!(named.description.vendor_class, VendorClass::Lebo);
        assert_eq!(named.context.server, "Linux/4 UPnP/1.0 HPPLAY/3");

        // It may also come while the description is on its way.
        table.hear(host(1), "tv");
        table.start();
        table.hear_as(host(1), "tv", "", "HPPLAY/3");
        let location = at(host(1), "tv");
        assert!(table.finish(&location, Ok(renderer(&location, "Late", "uuid:late"))));
        let late = &table.places.renderers()[0];
        assert_eq!(late.description.vendor_class, VendorClass::Lebo);

        // And for a receiver that wants a code.
        table.hear(host(2), "gate");
        table.start();
        let gate = Err(DlnaError::new(ErrorCode::AuthorizationRequired).status(204));
        assert!(table.finish(&at(host(2), "gate"), gate));
        table.hear_as(host(2), "gate", "uuid:gate", "Gate/1");
        let gated = table.places.gated();
        assert_eq!(gated.len(), 1);
        assert_eq!(gated[0].authority, format!("{}:49152", host(2)));
        assert_eq!((&*gated[0].udn, &*gated[0].server), ("uuid:gate", "Gate/1"));
    });
}

#[test]
fn a_load_that_breaks_its_task_does_not_keep_the_place() {
    run(async {
        let mut table = Table::new();
        table.hear(TV, "a");
        table.start();
        let task = table.started[0].2.id();
        table.places.lost(task, table.now);
        assert!(table.loads().is_empty());
        assert_eq!(table.places.take_ended().len(), 1);
        assert_eq!(table.hear(TV, "a"), None, "it would break the next one too");
    });
}

/// Random events in random order: no limit is ever passed, and after each wake
/// the next one lies in the future, so the search cannot spin.
#[test]
fn limits_hold_and_no_wake_repeats_itself() {
    run(async {
        let mut table = Table::new();
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        for _ in 0..6000 {
            let host = host(random(12) as usize * random(40) as usize);
            let path = random(60).to_string();
            let udn = format!("uuid:{host}-{path}");
            match random(12) {
                0..=6 => {
                    table.hear_as(host, &path, &udn, "");
                }
                7 => table.places.leave(host, &udn),
                8 => table.pass(Duration::from_millis(random(900))),
                kind => {
                    let loading: Vec<_> = table
                        .places
                        .candidates
                        .iter()
                        .filter(|(_, c)| c.load().is_some())
                        .map(|(location, _)| location.clone())
                        .collect();
                    if !loading.is_empty() {
                        let location = &loading[random(loading.len() as u64) as usize];
                        let result = match kind {
                            9 => Err(DlnaError::new(ErrorCode::Timeout)),
                            10 => Err(PolicyError::NotRenderer.into()),
                            _ => Ok(renderer(location, "TV", &format!("uuid:{}", random(200)))),
                        };
                        assert!(table.finish(location, result));
                    }
                }
            }
            if random(2) == 0
                && let Some(wake) = table.places.wake_at(table.now)
            {
                table.now = table
                    .now
                    .max(wake.min(table.now + Duration::from_millis(300)));
            }
            table.places.expire(table.now);
            for again in table.places.due_again(table.now) {
                table.admit(again);
            }
            table.start();
            table.places.take_ended();
            assert!(
                table
                    .places
                    .wake_at(table.now)
                    .is_none_or(|wake| wake > table.now)
            );
            let loads = table.loads();
            assert!(loads.len() <= MAX_LOADS);
            for host in &loads {
                assert!(loads.iter().filter(|h| *h == host).count() <= MAX_LOADS_PER_HOST);
                assert!(table.places_of(*host) <= MAX_PLACES_PER_HOST);
            }
            assert!(table.places.candidates.len() <= MAX_PLACES);
            assert!(table.places.failures.len() <= MAX_FAILURES);
        }
        assert!(table.started.len() > 500, "{}", table.started.len());
    });
}
