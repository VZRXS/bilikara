// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What a search knows about each announced description, and which one is
//! loaded next. It opens no sockets and is told the time.
//!
//! A sender can only announce its own address, so the address is what a flood
//! cannot change. Places and loads are therefore shared out between addresses
//! first, and only then the one that was heard last comes first.

use super::*;
use std::cmp::Reverse;
use tokio::task::AbortHandle;

/// A receiver that stays silent this long has left several rounds of questions
/// without an answer.
pub(super) const CANDIDATE_TTL: Duration = Duration::from_secs(60);
/// Longer than the pauses between the attempts, and as long as a search: what
/// is no receiver is asked once.
pub(super) const FAILURE_TTL: Duration = Duration::from_secs(45);
const MAX_DESCRIPTION_ATTEMPTS: u8 = 3;
/// Doubles with each attempt. A device that has just started needs seconds.
const DESCRIPTION_RETRY: Duration = Duration::from_secs(1);

/// Far more devices than a home has.
pub(super) const MAX_PLACES: usize = 256;
/// Enough for a bridge that offers a renderer for each room of a house.
pub(super) const MAX_PLACES_PER_HOST: usize = 32;
pub(super) const MAX_FAILURES: usize = 512;
/// So many slow devices at once do not hold up the others.
pub(super) const MAX_LOADS: usize = 16;
/// Receivers have small HTTP servers.
pub(super) const MAX_LOADS_PER_HOST: usize = 4;
/// Much more than a device needs that is awake. After this time a load may have
/// to make room for one that waits; it goes on if nothing does.
pub(super) const LOAD_PATIENCE: Duration = Duration::from_millis(400);

/// A device that says where its description is.
#[derive(Clone)]
pub(super) struct Heard {
    /// The normalized URL, so that one description has one place.
    pub(super) location: String,
    /// The address in it, which is also the sender's.
    pub(super) host: Ipv4Addr,
    pub(super) udn: String,
    pub(super) server: String,
    pub(super) source: DiscoverySource,
    pub(super) reply_on: Option<Ipv4Addr>,
}

pub(super) struct Candidate {
    host: Ipv4Addr,
    local: Ipv4Addr,
    udn: String,
    server: String,
    context: DeviceContext,
    attempt: u8,
    /// Grows with every message, so the largest was heard last.
    heard: u64,
    expires: Instant,
    state: State,
}

enum State {
    Waiting,
    Loading(Load),
    /// The number tells which of two descriptions of one device is newer.
    Described(Box<Renderer>, u64),
    /// Refused with a 204 until the receiver is paired.
    Gated,
}

struct Load {
    id: u64,
    since: Instant,
    task: AbortHandle,
}

/// Whatever takes a load away also ends its request.
impl Drop for Load {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Candidate {
    fn is_receiver(&self) -> bool {
        matches!(self.state, State::Described(..) | State::Gated)
    }

    fn load(&self) -> Option<&Load> {
        match &self.state {
            State::Loading(load) => Some(load),
            _ => None,
        }
    }

    fn renderer(&self) -> Option<&Renderer> {
        match &self.state {
            State::Described(renderer, _) => Some(renderer),
            _ => None,
        }
    }
}

/// A SERVER field that came after the description still tells the vendor.
fn add_server(renderer: &mut Renderer, server: &str) {
    renderer.context.server = server.to_owned();
    let description = &mut renderer.description;
    description.vendor_class = dlna_policy::vendor_class(&[
        &description.manufacturer,
        &description.model_name,
        &description.model_description,
        &description.name,
        server,
    ]);
}

pub(super) struct Failure {
    pub(super) attempt: u8,
    terminal: bool,
    pub(super) retry_at: Instant,
    pub(super) expires: Instant,
}

impl Failure {
    pub(super) fn new(error: &DlnaError, attempt: u8, now: Instant) -> Self {
        // Only transport and temporary server failures can change on retry.
        let transient = error.is_network()
            || error
                .http_status
                .is_some_and(|s| s == 408 || s == 429 || (500..600).contains(&s));
        Self {
            attempt,
            terminal: !transient || attempt >= MAX_DESCRIPTION_ATTEMPTS,
            retry_at: now + DESCRIPTION_RETRY * (1 << (attempt.saturating_sub(1).min(5))),
            expires: now + FAILURE_TTL,
        }
    }
    pub(super) fn permits(&self, now: Instant) -> bool {
        !self.terminal && now >= self.retry_at
    }
}

pub(super) struct Failed {
    host: Ipv4Addr,
    failure: Failure,
    /// A message that came during the pause. A device that only announces
    /// itself says so a few times at once and then nothing for minutes.
    again: Option<Heard>,
}

/// A load that ended without an answer, for the log.
pub(super) struct EndedLoad {
    pub(super) context: DeviceContext,
    pub(super) attempt: u8,
    pub(super) since: Instant,
}

#[derive(Default)]
pub(super) struct Places {
    pub(super) candidates: HashMap<String, Candidate>,
    pub(super) failures: HashMap<String, Failed>,
    ended: Vec<EndedLoad>,
    /// Source of all numbers that only have to grow.
    count: u64,
    changed: bool,
}

impl Places {
    fn next_number(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    /// Gives the message back if its description has to be loaded, with the
    /// number of the attempt.
    pub(super) fn hear(&mut self, heard: Heard, now: Instant) -> Option<(Heard, u8)> {
        let number = self.next_number();
        if let Some(candidate) = self.candidates.get_mut(&heard.location) {
            candidate.heard = number;
            candidate.expires = now + CANDIDATE_TTL;
            if candidate.udn.is_empty() && !heard.udn.is_empty() {
                candidate.udn = heard.udn;
                self.changed = true;
            }
            if candidate.server.is_empty() && !heard.server.is_empty() {
                candidate.server = heard.server;
                candidate.context.server = candidate.server.clone();
                if let State::Described(renderer, _) = &mut candidate.state {
                    add_server(renderer, &candidate.server);
                }
                self.changed = true;
            }
            return None;
        }
        match self.failures.get_mut(&heard.location) {
            Some(failed) if now < failed.failure.expires => {
                if failed.failure.permits(now) {
                    let attempt = failed.failure.attempt + 1;
                    return Some((heard, attempt));
                }
                if !failed.failure.terminal {
                    failed.again = Some(heard);
                }
                None
            }
            _ => Some((heard, 1)),
        }
    }

    /// Messages that came during a pause which is over now.
    pub(super) fn due_again(&mut self, now: Instant) -> Vec<(Heard, u8)> {
        self.failures
            .values_mut()
            .filter(|failed| failed.failure.permits(now))
            .filter_map(|failed| Some((failed.again.take()?, failed.failure.attempt + 1)))
            .collect()
    }

    /// Whether [`Self::admit`] would take a description of this address.
    pub(super) fn has_room_for(&self, host: Ipv4Addr) -> bool {
        let receivers = self
            .candidates
            .values()
            .filter(|c| c.host == host && c.is_receiver());
        receivers.count() < MAX_PLACES_PER_HOST
    }

    /// Takes a place, if necessary that of another one.
    pub(super) fn admit(
        &mut self,
        heard: Heard,
        local: Ipv4Addr,
        context: DeviceContext,
        attempt: u8,
        now: Instant,
    ) {
        let own = self.candidates.values().filter(|c| c.host == heard.host);
        if own.count() >= MAX_PLACES_PER_HOST {
            // An address over its share gives up one of its own places. Its
            // receivers stay, or they would push out each other for ever.
            if !self.push_out(|c| c.host == heard.host && !c.is_receiver()) {
                return;
            }
        } else if self.candidates.len() >= MAX_PLACES {
            self.push_out(|_| true);
        }
        self.failures.remove(&heard.location);
        let candidate = Candidate {
            host: heard.host,
            local,
            udn: heard.udn,
            server: heard.server,
            context,
            attempt,
            heard: self.next_number(),
            expires: now + CANDIDATE_TTL,
            state: State::Waiting,
        };
        self.candidates.insert(heard.location, candidate);
    }

    /// Receivers go last. Before them the address with the most places loses
    /// one, first a description that still waits, and the one not heard of for
    /// the longest time.
    fn push_out(&mut self, may_go: impl Fn(&Candidate) -> bool) -> bool {
        let mut places = HashMap::<Ipv4Addr, usize>::new();
        for candidate in self.candidates.values() {
            *places.entry(candidate.host).or_default() += 1;
        }
        let Some(location) = self
            .candidates
            .iter()
            .filter(|(_, c)| may_go(c))
            .min_by_key(|(_, c)| {
                (
                    c.is_receiver(),
                    Reverse(places[&c.host]),
                    c.load().is_some(),
                    c.heard,
                )
            })
            .map(|(location, _)| location.clone())
        else {
            return false;
        };
        self.remove(&location);
        true
    }

    fn remove(&mut self, location: &str) {
        if let Some(candidate) = self.candidates.remove(location) {
            self.changed |= candidate.is_receiver();
            self.ended.extend(ended_load(&candidate));
        }
    }

    fn remove_if(&mut self, goes: impl Fn(&Candidate) -> bool) {
        let gone: Vec<_> = self
            .candidates
            .iter()
            .filter(|(_, c)| goes(c))
            .map(|(location, _)| location.clone())
            .collect();
        for location in gone {
            self.remove(&location);
        }
    }

    /// Starts one load if there is one to start; `spawn` gets the request and
    /// the number that [`Self::finished`] wants back.
    pub(super) fn start_next(
        &mut self,
        now: Instant,
        spawn: impl FnOnce(DescriptionRequest, u64) -> AbortHandle,
    ) -> bool {
        let Some((location, replaced)) = self.next_load(now) else {
            return false;
        };
        if let Some(replaced) = replaced.and_then(|r| self.candidates.get_mut(&r)) {
            // It keeps its place and gets another chance when there is time.
            self.ended.extend(ended_load(replaced));
            replaced.state = State::Waiting;
        }
        let id = self.next_number();
        let Some(candidate) = self.candidates.get_mut(&location) else {
            return false;
        };
        let request = DescriptionRequest {
            location,
            usn: candidate.udn.clone(),
            server: candidate.server.clone(),
            local: candidate.local,
            context: candidate.context.clone(),
            attempt: candidate.attempt,
        };
        candidate.state = State::Loading(Load {
            id,
            since: now,
            task: spawn(request, id),
        });
        true
    }

    /// The description to load now, and the load that has to end for it.
    fn next_load(&self, now: Instant) -> Option<(String, Option<String>)> {
        let mut waiting: Vec<_> = self
            .candidates
            .iter()
            .filter(|(_, c)| matches!(c.state, State::Waiting))
            .collect();
        if waiting.is_empty() {
            return None;
        }
        let loading: Vec<_> = self
            .candidates
            .iter()
            .filter_map(|(location, c)| Some((location, c, c.load()?)))
            .collect();
        let loads_of = |host| loading.iter().filter(|(_, c, _)| c.host == host).count();
        waiting.sort_by_cached_key(|(_, c)| (loads_of(c.host), Reverse(c.heard)));
        waiting.into_iter().find_map(|(location, next)| {
            let own = loads_of(next.host);
            let own_full = own >= MAX_LOADS_PER_HOST;
            if !own_full && loading.len() < MAX_LOADS {
                return Some((location.clone(), None));
            }
            let (replaced, loser, _) = loading
                .iter()
                .filter(|(_, c, _)| !own_full || c.host == next.host)
                .filter(|(.., load)| now >= load.since + LOAD_PATIENCE)
                .max_by_key(|(_, c, _)| (loads_of(c.host), Reverse(c.heard)))?;
            // Compared as if neither of the two were loading.
            let others = own - usize::from(next.host == loser.host);
            let wins =
                (others, Reverse(next.heard)) < (loads_of(loser.host) - 1, Reverse(loser.heard));
            wins.then(|| (location.clone(), Some((*replaced).clone())))
        })
    }

    /// Stores an answer. False if nobody waits for it any more.
    pub(super) fn finished(
        &mut self,
        location: &str,
        id: u64,
        result: &Result<Renderer, DlnaError>,
        now: Instant,
    ) -> bool {
        let number = self.next_number();
        let Some(candidate) = self
            .candidates
            .get_mut(location)
            .filter(|c| c.load().is_some_and(|load| load.id == id))
        else {
            return false;
        };
        match result {
            Ok(renderer) => {
                let mut renderer = Box::new(renderer.clone());
                add_server(&mut renderer, &candidate.server);
                candidate.state = State::Described(renderer, number);
                self.changed = true;
            }
            Err(error) if error.code == ErrorCode::AuthorizationRequired => {
                candidate.state = State::Gated;
                self.changed = true;
            }
            Err(error) => {
                let failed = Failed {
                    host: candidate.host,
                    failure: Failure::new(error, candidate.attempt, now),
                    again: None,
                };
                self.candidates.remove(location);
                self.remember(location, failed, now);
            }
        }
        true
    }

    /// A load whose task ended without a result.
    pub(super) fn lost(&mut self, task: tokio::task::Id, now: Instant) {
        let lost = self.candidates.iter().find_map(|(location, c)| {
            let load = c.load().filter(|load| load.task.id() == task)?;
            Some((location.clone(), load.id, ended_load(c)))
        });
        if let Some((location, id, ended)) = lost {
            self.ended.extend(ended);
            let failure = Err(DlnaError::new(ErrorCode::Unavailable));
            self.finished(&location, id, &failure, now);
        }
    }

    fn remember(&mut self, location: &str, failed: Failed, now: Instant) {
        if self.failures.len() >= MAX_FAILURES {
            self.failures.retain(|_, f| now < f.failure.expires);
        }
        if self.failures.len() >= MAX_FAILURES {
            let mut failures = HashMap::<Ipv4Addr, usize>::new();
            for failed in self.failures.values() {
                *failures.entry(failed.host).or_default() += 1;
            }
            let oldest = self
                .failures
                .iter()
                .min_by_key(|(_, f)| (Reverse(failures[&f.host]), f.failure.expires))
                .map(|(location, _)| location.clone());
            if let Some(oldest) = oldest {
                self.failures.remove(&oldest);
            }
        }
        self.failures.insert(location.to_owned(), failed);
    }

    /// UDA 1.1 1.2.3: after a byebye all of the device is gone, but only where
    /// it said so. Another address of the same device stays.
    pub(super) fn leave(&mut self, host: Ipv4Addr, udn: &str) {
        self.remove_if(|c| {
            c.host == host
                && (c.udn == udn
                    || c.renderer()
                        .is_some_and(|r| device_udn(&r.description.id) == udn))
        });
        for failed in self.failures.values_mut() {
            failed.again = failed
                .again
                .take()
                .filter(|heard| heard.host != host || heard.udn != udn);
        }
    }

    pub(super) fn expire(&mut self, now: Instant) {
        self.remove_if(|c| c.expires <= now);
        self.failures.retain(|_, f| now < f.failure.expires);
    }

    /// When something has to happen without a message: a pause is over, a load
    /// has had its time while others wait, or a place expires.
    pub(super) fn wake_at(&self, now: Instant) -> Option<Instant> {
        let waits = |c: &Candidate| matches!(c.state, State::Waiting);
        let patience = self
            .candidates
            .values()
            .any(waits)
            .then(|| self.candidates.values().filter_map(Candidate::load))
            .into_iter()
            .flatten()
            .map(|load| load.since + LOAD_PATIENCE)
            // One that could not be replaced then waits for the next event.
            .filter(|at| now < *at);
        let pauses = self
            .failures
            .values()
            .filter(|f| f.again.is_some())
            .map(|f| f.failure.retry_at);
        let expiry = self.candidates.values().map(|c| c.expires);
        patience.chain(pauses).chain(expiry).min()
    }

    /// The loads that ended without an answer since the last call.
    pub(super) fn take_ended(&mut self) -> Vec<EndedLoad> {
        std::mem::take(&mut self.ended)
    }

    /// Ends all loads and gives up the descriptions that still wait.
    pub(super) fn end_loads(&mut self) -> Vec<EndedLoad> {
        self.remove_if(|c| !c.is_receiver());
        self.take_ended()
    }

    /// Whether one of the lists may be different since the last call.
    pub(super) fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// One row per device. If it has several descriptions, the newest counts:
    /// a receiver that has restarted may use another port.
    pub(super) fn renderers(&self) -> Vec<Renderer> {
        let mut described: Vec<_> = self
            .candidates
            .values()
            .filter_map(|c| match &c.state {
                State::Described(renderer, number) => Some((renderer, Reverse(*number))),
                _ => None,
            })
            .collect();
        described.sort_by_key(|(_, newest)| *newest);
        let mut seen = HashSet::new();
        described.retain(|(renderer, _)| seen.insert(&renderer.description.id));
        let mut renderers: Vec<_> = described
            .into_iter()
            .map(|(renderer, _)| Renderer::clone(renderer))
            .collect();
        renderers
            .sort_by_cached_key(|r| (r.description.name.to_lowercase(), r.description.id.clone()));
        renderers
    }

    /// One entry per device identity (UDN, else host:port); none for a device
    /// that another LOCATION already described as a renderer.
    pub(super) fn gated(&self) -> Vec<GatedReceiver> {
        let renderers: Vec<_> = self
            .candidates
            .values()
            .filter_map(Candidate::renderer)
            .collect();
        let mut gated: Vec<_> = self
            .candidates
            .iter()
            .filter(|(_, c)| matches!(c.state, State::Gated))
            .filter_map(|(location, c)| {
                Some(GatedReceiver {
                    authority: url_authority(location)?,
                    udn: c.udn.clone(),
                    server: c.server.clone(),
                    local_address: c.local,
                    device_key: c.context.device_key.clone(),
                })
            })
            .collect();
        gated.retain(|g| !renderers.iter().any(|r| g.same_device(r)));
        gated.sort_by(|a, b| {
            (a.authority.as_str(), a.identity()).cmp(&(b.authority.as_str(), b.identity()))
        });
        let mut seen = HashSet::new();
        gated.retain(|g| seen.insert(g.identity().to_owned()));
        gated
    }
}

fn ended_load(candidate: &Candidate) -> Option<EndedLoad> {
    let load = candidate.load()?;
    Some(EndedLoad {
        context: candidate.context.clone(),
        attempt: candidate.attempt,
        since: load.since,
    })
}

#[cfg(test)]
#[path = "places_tests.rs"]
mod tests;
