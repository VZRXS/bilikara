// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! One search from its first question to its last stage. Everything runs in one
//! future, except for the loads of descriptions, so nothing outlives it.

use super::places::{Heard, Places};
use super::search::{
    DATAGRAM_BYTES, Datagram, Ears, GROUP, SEARCH_WINDOW, question_time, questions,
};
use super::*;
use dlna_policy::{Announcement, announced_at, read_notify, read_search_reply};
use std::hash::{BuildHasher, Hash, RandomState};
use std::net::SocketAddr;
use tokio::task::JoinSet;
use tokio::time::sleep_until;

pub(super) const MAX_STAGES: usize = 512;
/// Real ones have less than 100 bytes. All of them are kept in memory.
const MAX_LOCATION_BYTES: usize = 2048;
/// As in [`DeviceContext`].
const MAX_SERVER_CHARS: usize = 256;
const MAX_REFUSALS: usize = 512;
/// Not longer, because the way to a device may be there after a while.
const REFUSAL_TTL: Duration = Duration::from_secs(10);

/// What a test replaces.
#[derive(Clone, Copy)]
pub(super) struct Options {
    pub(super) window: Duration,
    pub(super) destination: SocketAddr,
    pub(super) notify_port: u16,
    pub(super) route_lookup: fn(Ipv4Addr) -> Result<Ipv4Addr, DlnaError>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            window: SEARCH_WINDOW,
            destination: GROUP.into(),
            notify_port: GROUP.port(),
            route_lookup: system_route_source,
        }
    }
}

#[derive(Default)]
pub(super) struct StageLog {
    pub(super) entries: Vec<StageResult>,
    pub(super) dropped: usize,
}

#[cfg(test)]
impl std::ops::Deref for StageLog {
    type Target = [StageResult];
    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

pub(super) fn record(
    stage: StageResult,
    publish: &mut impl FnMut(DiscoveryUpdate),
    stages: &mut StageLog,
) {
    // Bound retained storage without hiding later devices from live consumers.
    publish(DiscoveryUpdate::Stage(stage.clone()));
    if stages.entries.len() < MAX_STAGES - 1 {
        stages.entries.push(stage);
    } else {
        stages.dropped += 1;
        publish(DiscoveryUpdate::StagesDropped(stages.dropped));
    }
}

pub(super) async fn discover_on(
    interfaces: Vec<Ipv4Addr>,
    scope: AddressScope,
    options: Options,
    cancel: &CancellationToken,
    mut publish: impl FnMut(DiscoveryUpdate),
) -> Operation<Vec<Renderer>> {
    let since = Instant::now();
    let mut log = StageLog::default();
    let result = if cancel.is_cancelled() {
        Err(DlnaError::new(ErrorCode::Cancelled))
    } else if interfaces.is_empty() {
        Err(DlnaError::new(ErrorCode::NoInterfaces))
    } else {
        let ears = Ears::open(&interfaces, options.notify_port, &mut |stage| {
            record(stage, &mut publish, &mut log)
        });
        if ears.list.is_empty() {
            Err(DlnaError::new(ErrorCode::DiscoveryUnavailable))
        } else {
            Scan::new(&interfaces, scope, options, &mut publish, &mut log)
                .run(ears, since, cancel)
                .await
        }
    };
    // The log keeps a place for this one.
    let whole = StageResult::new(Stage::Discovery, since, None, &result);
    publish(DiscoveryUpdate::Stage(whole.clone()));
    log.entries.push(whole);
    Operation {
        result,
        stages: log.entries,
        dropped_stages: log.dropped,
    }
}

/// Messages that were refused a moment ago. One device with a wrong address
/// sends dozens of them, which must not fill the log.
#[derive(Default)]
struct Refusals {
    until: HashMap<u64, Instant>,
    keys: RandomState,
}

impl Refusals {
    fn key(&self, heard: &(impl Hash, Ipv4Addr, Option<Ipv4Addr>)) -> u64 {
        self.keys.hash_one(heard)
    }

    fn contains(&self, key: u64, now: Instant) -> bool {
        self.until.get(&key).is_some_and(|until| now < *until)
    }

    fn insert(&mut self, key: u64, now: Instant) {
        if self.until.len() >= MAX_REFUSALS {
            self.until.clear();
        }
        self.until.insert(key, now + REFUSAL_TTL);
    }
}

struct Loaded {
    location: String,
    id: u64,
    operation: Operation<Renderer>,
}

pub(super) struct Scan<'a, P> {
    interfaces: &'a [Ipv4Addr],
    scope: AddressScope,
    options: Options,
    publish: &'a mut P,
    log: &'a mut StageLog,
    places: Places,
    refusals: Refusals,
    loads: JoinSet<Loaded>,
    /// One per own address, because building one takes a while.
    clients: HashMap<Ipv4Addr, reqwest::Client>,
    renderers: Vec<Renderer>,
    gated: Vec<GatedReceiver>,
}

impl<'a, P: FnMut(DiscoveryUpdate)> Scan<'a, P> {
    pub(super) fn new(
        interfaces: &'a [Ipv4Addr],
        scope: AddressScope,
        options: Options,
        publish: &'a mut P,
        log: &'a mut StageLog,
    ) -> Self {
        Self {
            interfaces,
            scope,
            options,
            publish,
            log,
            places: Places::default(),
            refusals: Refusals::default(),
            loads: JoinSet::new(),
            clients: HashMap::new(),
            renderers: Vec::new(),
            gated: Vec::new(),
        }
    }

    pub(super) async fn run(
        mut self,
        mut ears: Ears,
        since: Instant,
        cancel: &CancellationToken,
    ) -> Result<Vec<Renderer>, DlnaError> {
        let mut questions = questions(self.options.window).into_iter().peekable();
        let mut asked = None;
        let mut buffer = vec![0; DATAGRAM_BYTES];
        let end = sleep_until((since + self.options.window).into());
        tokio::pin!(end);
        let ended_by = loop {
            let question = questions
                .peek()
                .map(|(planned, _)| question_time(since + *planned, asked));
            let wake = [
                question,
                self.places.wake_at(Instant::now()),
                ears.wake_at(),
            ]
            .into_iter()
            .flatten()
            .min();
            // In this order a flood of datagrams delays nothing else.
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break ErrorCode::Cancelled,
                _ = &mut end => break ErrorCode::Timeout,
                Some(loaded) = self.loads.join_next() => self.loaded(loaded),
                Some(()) = sleep_until_some(wake) => {
                    let now = Instant::now();
                    if question.is_some_and(|at| at <= now)
                        && let Some((_, message)) = questions.next()
                    {
                        asked = Some(now);
                        ears.ask(&message, self.options.destination, &mut |stage| {
                            record(stage, self.publish, self.log)
                        });
                    }
                    ears.end_rests(now);
                    self.places.expire(now);
                    for (heard, attempt) in self.places.due_again(now) {
                        self.admit(heard, attempt);
                    }
                }
                datagram = ears.receive(&mut buffer) => {
                    if let Some(datagram) = datagram {
                        self.read(&buffer[..datagram.length], &datagram);
                    }
                }
            }
            self.start_loads();
            self.record_ended(ErrorCode::Cancelled);
            self.publish_lists();
        };
        drop(ears);
        self.finish(ended_by).await
    }

    async fn finish(mut self, ended_by: ErrorCode) -> Result<Vec<Renderer>, DlnaError> {
        if ended_by == ErrorCode::Timeout {
            // An answer that came in the last moment counts.
            while let Some(loaded) = self.loads.try_join_next() {
                self.loaded(loaded);
            }
            self.publish_lists();
        }
        for load in self.places.end_loads() {
            self.record_end(load, ended_by);
        }
        self.loads.shutdown().await;
        let gated = self.places.gated();
        (self.publish)(DiscoveryUpdate::AuthorizationRequired(gated));
        match ended_by {
            ErrorCode::Timeout => Ok(self.places.renderers()),
            code => Err(DlnaError::new(code)),
        }
    }

    fn read(&mut self, packet: &[u8], from: &Datagram) {
        let SocketAddr::V4(sender) = from.sender else {
            return;
        };
        let sender = *sender.ip();
        let (source, message) = match from.reply_on {
            Some(_) => (DiscoverySource::SearchResponse, read_search_reply(packet)),
            None => (DiscoverySource::Notify, read_notify(packet)),
        };
        match message {
            None => {}
            Some(Announcement::Gone { udn }) => self.places.leave(sender, &udn),
            Some(Announcement::Present {
                location,
                udn,
                server,
            }) => {
                let since = Instant::now();
                let refusal = self.refusals.key(&(&location, sender, from.reply_on));
                if self.refusals.contains(refusal, since) {
                    return;
                }
                let server: String = server.chars().take(MAX_SERVER_CHARS).collect();
                let checked = if location.len() > MAX_LOCATION_BYTES {
                    Err(PolicyError::InvalidUrl)
                } else {
                    announced_at(&location, sender, self.scope)
                };
                match checked.map_err(DlnaError::from) {
                    Err(error) => {
                        self.refusals.insert(refusal, since);
                        let context = DeviceContext::new(source, &location, &udn, &server);
                        let refused =
                            StageResult::new::<()>(Stage::Advertisement, since, None, &Err(error));
                        self.record(refused.for_device(&context));
                    }
                    Ok((url, host)) => {
                        let heard = Heard {
                            location: url.into(),
                            host,
                            udn,
                            server,
                            source,
                            reply_on: from.reply_on,
                        };
                        if let Some((heard, attempt)) = self.places.hear(heard, since)
                            && !self.admit(heard, attempt)
                        {
                            self.refusals.insert(refusal, since);
                        }
                    }
                }
            }
        }
    }

    /// Finds our address towards the device and gives it a place. False if
    /// there is no way to it.
    fn admit(&mut self, heard: Heard, attempt: u8) -> bool {
        if !self.places.has_room_for(heard.host) {
            return true;
        }
        let since = Instant::now();
        let mut context =
            DeviceContext::new(heard.source, &heard.location, &heard.udn, &heard.server);
        let route = choose_source(
            heard.host,
            heard.reply_on,
            self.interfaces,
            self.scope,
            self.options.route_lookup,
            &mut context,
        );
        self.record(StageResult::new(Stage::Route, since, None, &route).for_device(&context));
        let Ok(local) = route else {
            return false;
        };
        self.places.admit(heard, local, context, attempt, since);
        true
    }

    fn start_loads(&mut self) {
        let Self {
            places,
            clients,
            loads,
            scope,
            ..
        } = self;
        let scope = *scope;
        while places.start_next(Instant::now(), |request, id| {
            let client = client_for(clients, request.local);
            loads.spawn(async move {
                let location = request.location.clone();
                // Dropping the task is what ends it early.
                let operation =
                    load_description(client, request, scope, &CancellationToken::new()).await;
                Loaded {
                    location,
                    id,
                    operation,
                }
            })
        }) {}
    }

    fn loaded(&mut self, loaded: Result<Loaded, tokio::task::JoinError>) {
        let now = Instant::now();
        let Loaded {
            location,
            id,
            operation,
        } = match loaded {
            Ok(loaded) => loaded,
            // Either its end is in the log already, or a description broke the
            // reader. That one must not keep its place.
            Err(error) => return self.places.lost(error.id(), now),
        };
        if self.places.finished(&location, id, &operation.result, now) {
            for stage in operation.stages {
                self.record(stage);
            }
        }
    }

    fn record(&mut self, stage: StageResult) {
        record(stage, self.publish, self.log);
    }

    fn record_ended(&mut self, code: ErrorCode) {
        for load in self.places.take_ended() {
            self.record_end(load, code);
        }
    }

    fn record_end(&mut self, load: places::EndedLoad, code: ErrorCode) {
        let result = Err::<(), _>(DlnaError::new(code));
        let mut stage = StageResult::new(Stage::Description, load.since, None, &result)
            .for_device(&load.context);
        stage.attempt = load.attempt;
        self.record(stage);
    }

    fn publish_lists(&mut self) {
        if !self.places.take_changed() {
            return;
        }
        let renderers = self.places.renderers();
        if renderers != self.renderers {
            self.renderers.clone_from(&renderers);
            (self.publish)(DiscoveryUpdate::Renderers(renderers));
        }
        let gated = self.places.gated();
        if gated != self.gated {
            self.gated.clone_from(&gated);
            (self.publish)(DiscoveryUpdate::AuthorizationRequired(gated));
        }
    }
}

async fn sleep_until_some(at: Option<Instant>) -> Option<()> {
    sleep_until(at?.into()).await;
    Some(())
}

fn client_for(
    clients: &mut HashMap<Ipv4Addr, reqwest::Client>,
    local: Ipv4Addr,
) -> Result<reqwest::Client, DlnaError> {
    if let Some(client) = clients.get(&local) {
        return Ok(client.clone());
    }
    let client = http_client(local, HTTP_TIMEOUT)?;
    clients.insert(local, client.clone());
    Ok(client)
}

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;
