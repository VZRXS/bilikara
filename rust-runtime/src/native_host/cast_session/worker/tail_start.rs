// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What proves the end of a song that begins to play shortly before it.
//!
//! A seek, another track, a resume or a reconnect in the last seconds leaves
//! no time for the readings that prove an ordinary end: the receiver has
//! stopped and reset its clock before two of them can advance. This keeps the
//! place from which the receiver plays and when it was seen to play and to
//! stop. It never ends a song by itself; the monitor asks it once the receiver
//! says STOPPED without a position of its own.
use super::*;

/// Only a start this close to the end counts, as for an ordinary stop. A wrong
/// answer can never cost more than these seconds.
const WINDOW: f64 = END_GRACE_MAX;
/// From the start to the first STOPPED is the longest the receiver can have
/// played, so the time between two polls is already in it. The second is for
/// lengths that are rounded up; three seconds would accept a receiver that
/// stopped at once.
const TOO_SHORT: f64 = 1.0;
/// From the first to the last PLAYING is the shortest it can have played. Three
/// seconds of buffering and one ordinary poll of two seconds on top of the rest
/// are possible; more means that it never followed the Seek. Only for a
/// receiver without a clock, the others say where they are.
const TOO_LONG: f64 = 3.0 + 2.0;
/// A reading of whole seconds that is up to one poll old.
const READING: f64 = 1.5;
/// The rest of the song can be shorter than one ordinary poll.
const INTERVAL: Duration = Duration::from_millis(500);
/// The window and as long again for a slow start. Then the ordinary interval
/// returns, whatever the receiver says.
const MOST_POLLS: u32 = 24;
/// Three stops begin a recovery. They are counted at the ordinary interval.
const COUNTED: Duration = Duration::from_millis(1900);

#[derive(Default)]
pub(super) struct TailStart {
    held: bool,
    reconnected: bool,
    /// They were played once more, in a recovery with this many attempts.
    replayed: Option<usize>,
    run: Option<Run>,
}

struct Run {
    /// Song time from which the receiver plays, and since when at the earliest.
    from: f64,
    began: Instant,
    /// The later of that and the last reply that was not PLAYING yet.
    idle: Instant,
    /// Seconds since then without playing, up to the last reply that said so.
    waited: f64,
    waiting: Option<Instant>,
    /// The first and the last PLAYING.
    playing: Option<(Instant, Instant)>,
    /// The first STOPPED since then and the last reply while it lasted.
    stopped: Option<(Instant, Instant)>,
    /// Its own last position in the song, and what it had waited until then.
    reading: Option<(f64, Instant, f64)>,
    polls: u32,
    counted: Option<Instant>,
}

impl Run {
    fn new(from: f64, at: Instant) -> Self {
        Self {
            from,
            began: at,
            idle: at,
            waited: 0.0,
            waiting: None,
            playing: None,
            stopped: None,
            reading: None,
            polls: 0,
            counted: None,
        }
    }

    /// It neither plays nor has stopped. A change to PLAYING can have come right
    /// after the last such reply, a stop is no sign that it played before.
    fn wait(&mut self, at: Instant) {
        if let Some(since) = self.waiting.replace(at) {
            self.waited += seconds(since, at);
        }
    }
}

fn seconds(from: Instant, to: Instant) -> f64 {
    to.saturating_duration_since(from).as_secs_f64()
}

impl TailStart {
    /// The receiver was told at `at` to play from `from`. What a reconnect
    /// repeated before counts no more.
    pub(super) fn anchor(&mut self, from: f64, end: f64, at: Instant) {
        self.reconnected = false;
        self.replayed = None;
        self.start(from, end, at);
    }

    pub(super) fn near(from: f64, end: f64) -> bool {
        from > 0.0 && (0.0..=WINDOW).contains(&(end - from))
    }

    fn start(&mut self, from: f64, end: f64, at: Instant) {
        self.run = Self::near(from, end).then(|| Run::new(from, at));
    }

    /// The song stands still at `position`. A seek during the pause has
    /// already named another place.
    pub(super) fn hold(&mut self, position: f64, end: f64, at: Instant) {
        if self.held {
            self.restart(at);
        } else {
            self.held = true;
            self.start(position, end, at);
        }
    }

    pub(super) fn resume(&mut self, at: Instant) {
        self.held = false;
        self.restart(at);
    }

    fn restart(&mut self, at: Instant) {
        if let Some(run) = &mut self.run {
            *run = Run::new(run.from, at);
        }
    }

    pub(super) fn near_end(&self) -> bool {
        self.run.is_some()
    }

    /// Another receiver or medium took over.
    pub(super) fn forget(&mut self) {
        self.run = None;
    }

    /// The output is the second try of these last seconds.
    pub(super) fn reconnected(&mut self, replayed: Option<usize>) {
        self.reconnected = self.run.is_some();
        self.replayed = replayed;
    }

    /// After a loss, whether and from where these seconds have to come again. A
    /// receiver without a clock has stopped, but nothing proves that it played
    /// them out. The estimate went on to the end of the song meanwhile, and
    /// from there it would only stop again. Once is enough.
    pub(super) fn replay(&self) -> (Replay, Option<f64>) {
        if let Some(attempts) = self.replayed {
            return (Replay::Done(attempts), None);
        }
        self.run
            .as_ref()
            .filter(|run| !self.held && run.reading.is_none())
            .filter(|run| run.stopped.is_some() || run.playing.is_none())
            .map_or((Replay::None, None), |run| (Replay::Now, Some(run.from)))
    }

    /// One reply of a receiver that is not paused. `position` is a reading of
    /// its own in song time, never an estimate or a clock at zero.
    pub(super) fn observe(&mut self, state: TransportState, position: Option<f64>, at: Instant) {
        self.held = false;
        let Some(run) = &mut self.run else { return };
        match state {
            TransportState::Playing => {
                if let Some((_, still)) = run.stopped.take() {
                    // Nothing from before the stop says where it plays now.
                    run.idle = still;
                    run.waited = 0.0;
                    run.playing = None;
                    run.reading = None;
                }
                run.waiting = None;
                run.playing = Some((run.playing.map_or(at, |(first, _)| first), at));
                if let Some(p) = position {
                    // A Seek often lands on an earlier picture, and the old
                    // place can still be shown for a moment.
                    if p < run.from - READING || p > run.from + seconds(run.began, at) + READING {
                        (run.from, run.began, run.idle) = (p, at, at);
                        run.waited = 0.0;
                    }
                    run.reading = Some((p, at, run.waited));
                }
            }
            TransportState::Stopped | TransportState::NoMedia if run.playing.is_some() => {
                if run.stopped.is_none() && run.waiting.is_some() {
                    run.wait(at);
                }
                run.stopped.get_or_insert((at, at)).1 = at;
            }
            _ if run.playing.is_none() => run.idle = at,
            _ => {
                if let Some((_, still)) = &mut run.stopped {
                    *still = at;
                } else {
                    run.wait(at);
                }
            }
        }
    }

    /// The receiver played what was left up to `end` and then stopped.
    pub(super) fn played_out(&self, end: f64) -> bool {
        let Some(run) = &self.run else { return false };
        let (Some((first, last)), Some((stopped, _))) = (run.playing, run.stopped) else {
            return false;
        };
        let rest = end - run.from;
        rest <= WINDOW
            && seconds(run.idle, stopped) - run.waited >= rest - TOO_SHORT
            && match run.reading {
                Some((p, at, waited)) => {
                    p + seconds(at, stopped) - (run.waited - waited) >= end - END_POSITION_MARGIN
                }
                None => seconds(first, last) <= rest + TOO_LONG,
            }
    }

    /// Whether the rest of the file was sent, `sent_from` being the part of it
    /// at which the unbroken stretch up to its last byte begins. A receiver
    /// that jumped never asks for what it skipped. Bytes follow time only
    /// roughly, so half of the rest is enough; a look at the very end for the
    /// length is not.
    pub(super) fn sent(&self, sent_from: Option<f64>, origin: f64, end: f64) -> bool {
        self.run.as_ref().zip(sent_from).is_some_and(|(run, sent)| {
            let from = ((run.from - origin) / (end - origin)).clamp(0.0, 1.0);
            sent <= (1.0 + from) / 2.0
        })
    }

    /// How the delivery allows the end, if it does. Nobody knows how every
    /// receiver reads. One that already got these seconds twice and played
    /// them out does not get them a third time.
    pub(super) fn delivery(&self, sent: bool, started: bool) -> Option<Vec<EndGrace>> {
        if sent {
            Some(vec![EndGrace::TailStart])
        } else if self.reconnected && started {
            Some(vec![EndGrace::TailStart, EndGrace::DeliveryWaived])
        } else {
            None
        }
    }

    /// When to ask next: often until the last seconds were seen to end, and as
    /// soon as an observed stop can be judged.
    pub(super) fn next_poll(
        &self,
        planned: Instant,
        last: Option<Instant>,
        settles: Instant,
    ) -> Instant {
        let Some(run) = self.run.as_ref().filter(|_| !self.held) else {
            return planned;
        };
        if run.stopped.is_some() {
            return if last.is_some_and(|last| last < settles) {
                planned.min(settles)
            } else {
                planned
            };
        }
        if run.polls >= MOST_POLLS {
            return planned;
        }
        planned.min(last.map_or(planned, |last| last + INTERVAL))
    }

    pub(super) fn polled(&mut self) {
        if let Some(run) = &mut self.run {
            run.polls = run.polls.saturating_add(1);
        }
    }

    /// Whether this STOPPED counts towards a recovery.
    pub(super) fn counts_stop(&mut self, at: Instant, settles: Instant) -> bool {
        let Some(run) = &mut self.run else {
            return true;
        };
        if run.stopped.is_some() && at < settles
            || run
                .counted
                .is_some_and(|last| at.saturating_duration_since(last) < COUNTED)
        {
            return false;
        }
        run.counted = Some(at);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TransportState::{Playing, Stopped, Transitioning};

    const END: f64 = 200.0;

    /// A start `rest` seconds before the end, then replies at these seconds.
    fn run(rest: f64, replies: &[(f64, TransportState, Option<f64>)]) -> TailStart {
        let began = Instant::now();
        let mut tail = TailStart::default();
        tail.anchor(END - rest, END, began);
        for &(at, state, position) in replies {
            tail.observe(state, position, began + Duration::from_secs_f64(at));
        }
        tail
    }
    fn ends(rest: f64, replies: &[(f64, TransportState, Option<f64>)]) -> bool {
        run(rest, replies).played_out(END)
    }

    #[test]
    fn the_rest_of_a_song_played_out() {
        for rest in [0.5, 1.0, 2.0, 3.0, 6.0] {
            assert!(
                ends(
                    rest,
                    &[
                        (0.2, Playing, None),
                        (rest, Playing, None),
                        (rest + 0.4, Stopped, None)
                    ]
                ),
                "{rest}"
            );
        }
        // Too far from the end, or the length is unknown.
        assert!(!ends(6.5, &[(0.2, Playing, None), (7.0, Stopped, None)]));
        let mut tail = TailStart::default();
        tail.anchor(20.0, 0.0, Instant::now());
        assert!(!tail.near_end() && !tail.played_out(END));
    }

    #[test]
    fn a_stop_counts_only_after_enough_playing() {
        // Never seen to play.
        assert!(!ends(4.0, &[(4.2, Stopped, None)]));
        // Three seconds were left and it stopped at once.
        assert!(!ends(3.0, &[(0.2, Playing, None), (0.7, Stopped, None)]));
        assert!(!ends(3.0, &[(0.2, Playing, None), (1.9, Stopped, None)]));
        assert!(ends(3.0, &[(0.2, Playing, None), (2.1, Stopped, None)]));
        // It still says so later. The first stop counts.
        assert!(!ends(
            3.0,
            &[
                (0.2, Playing, None),
                (0.7, Stopped, None),
                (4.2, Stopped, None)
            ]
        ));
        // Buffering before the first PLAYING is not playing.
        assert!(!ends(
            4.0,
            &[
                (0.5, Transitioning, None),
                (3.5, Transitioning, None),
                (3.9, Playing, None),
                (4.4, Stopped, None)
            ]
        ));
        // STOPPED before the first PLAYING, and for a moment after it.
        assert!(ends(
            3.0,
            &[
                (0.2, Stopped, None),
                (0.7, Playing, None),
                (3.4, Stopped, None)
            ]
        ));
        let hiccup = [
            (0.2, Playing, None),
            (0.7, Stopped, None),
            (1.2, Playing, None),
        ];
        assert!(!ends(3.0, &[&hiccup[..], &[(2.2, Stopped, None)]].concat()));
        assert!(ends(3.0, &[&hiccup[..], &[(3.9, Stopped, None)]].concat()));
        // A longer one is not playing either, whatever it is called.
        for still in [Stopped, Transitioning] {
            let pause = [
                (0.2, Playing, None),
                (0.7, Stopped, None),
                (1.2, Stopped, None),
                (1.7, still, None),
                (2.2, Playing, None),
            ];
            assert!(!ends(3.0, &[&pause[..], &[(3.0, Stopped, None)]].concat()));
            assert!(ends(3.0, &[&pause[..], &[(3.8, Stopped, None)]].concat()));
        }
    }

    #[test]
    fn loading_is_not_playing() {
        // It played a little, loaded for long and gave up, with a clock or not.
        for position in [None, Some(END - 4.0)] {
            let still = [
                (0.2, Playing, position),
                (0.7, Transitioning, None),
                (2.2, Transitioning, None),
                (3.7, Transitioning, None),
            ];
            assert!(!ends(4.0, &[&still[..], &[(4.2, Stopped, None)]].concat()));
            assert!(!ends(
                4.0,
                &[&still[..], &[(4.2, Playing, None), (5.9, Stopped, None)]].concat()
            ));
            assert!(ends(
                4.0,
                &[&still[..], &[(4.2, Playing, None), (7.4, Stopped, None)]].concat()
            ));
        }
        // It loads for more once all of it was played.
        assert!(ends(
            3.0,
            &[
                (0.2, Playing, None),
                (2.9, Playing, None),
                (3.4, Transitioning, None),
                (6.0, Transitioning, None),
                (6.5, Stopped, None)
            ]
        ));
        // Where it was before a stop says nothing about later.
        assert!(!ends(
            6.0,
            &[
                (0.2, Playing, Some(END - 6.0)),
                (1.0, Playing, Some(END - 5.0)),
                (1.5, Stopped, None),
                (4.5, Stopped, None),
                (5.0, Playing, None),
                (6.0, Stopped, None)
            ]
        ));
    }

    #[test]
    fn a_receiver_without_a_clock_gets_the_end_once_more() {
        let from = Some(END - 3.0);
        // Stopped too soon, never seen to play, or not sent.
        for replies in [
            &[(0.2, Playing, None), (0.7, Stopped, None)][..],
            &[(0.2, Stopped, None)],
            &[(0.2, Playing, None), (3.4, Stopped, None)],
        ] {
            let mut tail = run(3.0, replies);
            assert_eq!(tail.replay(), (Replay::Now, from));
            tail.reconnected(Some(1));
            assert_eq!(tail.replay(), (Replay::Done(1), None));
            // The user went there again.
            tail.anchor(END - 3.0, END, Instant::now());
            assert_eq!(tail.replay(), (Replay::Now, from));
            tail.hold(END - 1.0, END, Instant::now());
            assert_eq!(tail.replay(), (Replay::None, None));
        }
        // It still plays, says where it is, or is elsewhere.
        for (rest, replies) in [
            (3.0, &[(0.2, Playing, None)][..]),
            (
                3.0,
                &[(0.2, Playing, Some(END - 3.0)), (0.7, Stopped, None)],
            ),
            (30.0, &[(0.2, Playing, None), (0.7, Stopped, None)]),
        ] {
            assert_eq!(run(rest, replies).replay(), (Replay::None, None));
        }
    }

    #[test]
    fn a_receiver_without_a_clock_must_not_play_much_longer() {
        let until = |last| {
            ends(
                3.0,
                &[
                    (0.2, Playing, None),
                    (last, Playing, None),
                    (last + 0.5, Stopped, None),
                ],
            )
        };
        assert!(until(8.0));
        assert!(!until(8.4));
        // A slow last poll is not a long song.
        assert!(ends(
            3.0,
            &[
                (0.2, Playing, None),
                (3.0, Playing, None),
                (12.0, Stopped, None)
            ]
        ));
        // One with a clock may buffer for longer.
        assert!(ends(
            3.0,
            &[
                (0.2, Playing, Some(END - 3.0)),
                (9.5, Playing, Some(END - 1.0)),
                (10.6, Stopped, None)
            ]
        ));
    }

    #[test]
    fn its_own_reading_names_the_start() {
        let from = END - 4.0;
        let end = (4.4, Stopped, None);
        assert!(ends(
            4.0,
            &[
                (0.2, Playing, Some(from)),
                (3.9, Playing, Some(END - 1.0)),
                end
            ]
        ));
        // The old place first, then the new one.
        assert!(ends(
            4.0,
            &[
                (0.2, Playing, Some(60.0)),
                (0.7, Playing, Some(from)),
                (4.0, Playing, Some(END - 1.0)),
                (4.9, Stopped, None)
            ]
        ));
        assert!(!ends(4.0, &[(0.7, Playing, Some(60.0)), end]));
        // An earlier picture inside the window needs the longer rest.
        let early = [
            (0.2, Playing, Some(END - 5.5)),
            (2.6, Playing, Some(END - 3.0)),
        ];
        assert!(!ends(3.0, &[&early[..], &[(3.0, Stopped, None)]].concat()));
        assert!(ends(3.0, &[&early[..], &[(5.6, Stopped, None)]].concat()));
        assert!(!ends(
            3.0,
            &[(0.2, Playing, Some(END - 7.0)), (7.4, Stopped, None)]
        ));
        // It stood still and gave up.
        assert!(!ends(
            6.0,
            &[
                (0.2, Playing, Some(END - 6.0)),
                (6.0, Playing, Some(END - 5.0)),
                (6.5, Stopped, None)
            ]
        ));
    }

    #[test]
    fn a_pause_starts_again_where_it_ends() {
        let began = Instant::now();
        let at = |s| began + Duration::from_secs_f64(s);
        let mut tail = run(4.0, &[(0.2, Playing, None), (2.0, Playing, None)]);
        tail.hold(END - 2.0, END, at(2.1));
        tail.hold(END - 2.0, END, at(10.0));
        assert!(!tail.played_out(END));
        tail.resume(at(11.0));
        tail.observe(Playing, None, at(11.2));
        tail.observe(Stopped, None, at(13.1));
        assert!(tail.played_out(END));
        // The user paused and the receiver gave up.
        tail.hold(END - 1.0, END, at(14.0));
        tail.hold(END - 1.0, END, at(16.0));
        assert!(!tail.played_out(END));
        // A seek during the pause names another place, whatever the old
        // clock still says.
        tail.anchor(END - 3.0, END, at(17.0));
        tail.hold(60.0, END, at(18.0));
        tail.resume(at(20.0));
        tail.observe(Playing, Some(END - 3.0), at(20.2));
        tail.observe(Stopped, None, at(23.2));
        assert!(tail.played_out(END));
        tail.anchor(60.0, END, at(24.0));
        assert!(!tail.played_out(END));
    }

    #[test]
    fn the_last_part_of_the_file_was_sent() {
        let mut tail = run(4.0, &[]);
        assert!(tail.sent(Some(0.0), 0.0, END));
        assert!(tail.sent(Some(0.98), 0.0, END));
        assert!(!tail.sent(Some(0.995), 0.0, END));
        assert!(!tail.sent(None, 0.0, END));
        // A file that itself starts late in the song.
        assert!(tail.sent(Some(0.4), END - 5.0, END));
        assert!(!tail.sent(Some(0.7), END - 5.0, END));
        assert!(!TailStart::default().sent(Some(0.0), 0.0, END));

        assert_eq!(tail.delivery(true, true), Some(vec![EndGrace::TailStart]));
        assert_eq!(tail.delivery(false, true), None);
        tail.reconnected(None);
        assert_eq!(tail.delivery(false, false), None);
        assert_eq!(
            tail.delivery(false, true),
            Some(vec![EndGrace::TailStart, EndGrace::DeliveryWaived])
        );
        // A pause does not change what was sent twice, a new place does.
        let now = Instant::now();
        tail.hold(END - 3.0, END, now);
        tail.resume(now);
        assert!(tail.delivery(false, true).is_some());
        tail.anchor(END - 3.0, END, now);
        assert_eq!(tail.delivery(false, true), None);
        tail.reconnected(None);
        tail.anchor(60.0, END, now);
        tail.anchor(END - 3.0, END, now);
        assert_eq!(tail.delivery(false, true), None);
        assert_eq!(tail.delivery(true, true), Some(vec![EndGrace::TailStart]));
        let mut elsewhere = TailStart::default();
        elsewhere.reconnected(None);
        assert_eq!(elsewhere.delivery(false, true), None);
    }

    #[test]
    fn polls_often_only_while_it_matters() {
        let now = Instant::now();
        let later = now + Duration::from_secs(2);
        assert_eq!(TailStart::default().next_poll(later, Some(now), now), later);
        let settles = now + Duration::from_secs(1);
        // STOPPED before the first PLAYING keeps it up.
        for replies in [&[][..], &[(0.0, Stopped, None)], &[(0.0, Playing, None)]] {
            let mut tail = run(3.0, replies);
            assert_eq!(tail.next_poll(later, Some(now), settles), now + INTERVAL);
            for _ in 0..MOST_POLLS {
                tail.polled();
            }
            assert_eq!(tail.next_poll(later, Some(now), settles), later);
        }
        let stopped = run(3.0, &[(0.0, Playing, None), (0.1, Stopped, None)]);
        assert_eq!(stopped.next_poll(later, Some(now), settles), settles);
        assert_eq!(stopped.next_poll(later, Some(settles), settles), later);
        let mut held = run(3.0, &[]);
        held.hold(END - 3.0, END, now);
        assert_eq!(held.next_poll(later, Some(now), now), later);
    }

    #[test]
    fn stops_are_counted_at_the_ordinary_interval() {
        let now = Instant::now();
        let at = |s| now + Duration::from_secs_f64(s);
        assert!(TailStart::default().counts_stop(now, at(9.0)));
        let mut waiting = run(3.0, &[(0.0, Playing, None), (0.1, Stopped, None)]);
        assert!(!waiting.counts_stop(at(3.9), at(4.0)));
        assert!(waiting.counts_stop(at(4.0), at(4.0)));
        let mut silent = run(3.0, &[(0.0, Stopped, None)]);
        let counted = (0..9).filter(|i| silent.counts_stop(at(*i as f64 / 2.0), at(4.0)));
        assert_eq!(counted.count(), 3);
    }
}
