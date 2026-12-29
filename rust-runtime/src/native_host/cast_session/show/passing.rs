// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A song in its own pictures inside the show's one stream. Only parts of it
//! are composed: from a start between two key pictures to the next one, and
//! while something has to be drawn over it.
use super::*;
use crate::{cast_compositor::telemetry::Passed, experimental_libav::copied::CopiedFacts};

/// The size of the screens around a song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Screens {
    /// One size, and only songs of that size pass: the receiver lost the
    /// picture when it changed.
    Fixed,
    /// The song's width if it is as high as the usual screen, like the many
    /// songs of 1906x1080. Every other song is composed: what is drawn over a
    /// small one would be as coarse as the song.
    AsHigh,
    /// The song's, and a song of any size passes.
    Song,
}

/// Which songs pass and when they are composed all the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Passes {
    pub screens: Screens,
    /// Requests and feedback are drawn over the song.
    pub notices: bool,
    /// Composed pictures may need the level of 60 a second.
    pub fast: bool,
}

impl Passes {
    /// Every H.264 song can pass that pure media would send too. Where composed
    /// pictures may follow at any time, a receiver should not notice more than
    /// new parameters. The error is the reason for the diagnostics.
    pub(super) fn admits(self, song: &CopiedFacts, screen: (u32, u32)) -> Result<(), &'static str> {
        let same_size = (song.width, song.height) == screen;
        let like_ours = song.common_format
            && !song.full_range
            && song.rotation == 0
            && matches!(song.profile, 66 | 77 | 100)
            && song.level <= if self.fast { 42 } else { 41 };
        if self.screens != Screens::Song && !same_size {
            Err("size")
        } else if self.notices && !like_ours {
            Err("format")
        } else {
            Ok(())
        }
    }
}

/// A receiver need not scale the screens around an ordinary wide song. Every
/// other shape gets the usual ones.
pub(super) fn screen_size(screens: Screens, song: (u32, u32), usual: (u32, u32)) -> (u32, u32) {
    let (width, height) = song;
    match screens {
        Screens::Fixed => return usual,
        Screens::AsHigh if height != usual.1 => return usual,
        Screens::AsHigh | Screens::Song => {}
    }
    let wide = (width * 9).abs_diff(height * 16) <= height;
    let even = width.is_multiple_of(2) && height.is_multiple_of(2);
    if wide && even && width >= 640 && width <= usual.0 && height <= usual.1 {
        song
    } else {
        usual
    }
}

pub(super) trait Pictures {
    /// In decoding order.
    fn next(&mut self) -> Result<Option<EncodedUnit>, ProbeError>;
    /// Shown time of the first key picture at or after `from_us`.
    fn key_after(&mut self, from_us: i64) -> Result<Option<i64>, ProbeError>;
}
impl Pictures for CopiedVideo<'_> {
    fn next(&mut self) -> Result<Option<EncodedUnit>, ProbeError> {
        let unit = self.next_unit()?;
        #[cfg(test)]
        tests::break_off(unit.as_ref())?;
        Ok(unit)
    }
    fn key_after(&mut self, from_us: i64) -> Result<Option<i64>, ProbeError> {
        CopiedVideo::key_after(self, from_us)
    }
}

/// Composed pictures, each decoded when it is shown.
pub(super) trait Composer {
    /// The next one before `until_us`. A platform keeps the end it began with.
    fn next(&mut self, until_us: i64) -> Result<Option<EncodedUnit>, ProbeError>;
}
/// Opens one for the pictures from the first time to the second.
pub(super) type Compose<'a> =
    Box<dyn FnMut(i64, i64) -> Result<Box<dyn Composer + 'a>, ProbeError> + 'a>;

/// Shorter parts cost more to begin than they are worth.
const LEAST_US: i64 = 1_000_000;
/// An encoder holds some pictures: a new end has to be known this much before.
const EXTEND_US: i64 = 1_000_000;
/// A platform can round the time of the same picture the other way.
const ROUNDING_US: i64 = 1_000;
/// After a composer failed.
const RETRY_US: i64 = 20_000_000;

struct Part<'a> {
    composer: Box<dyn Composer + 'a>,
    /// A key picture of the song, or its end.
    until_us: i64,
    first: Option<EncodedUnit>,
}

pub(super) struct Passing<'a, P> {
    song: P,
    compose: Compose<'a>,
    /// Where to begin when that is no key picture.
    begin_us: Option<i64>,
    /// The key picture where the song was taken up last. Pictures shown
    /// before it need others that the receiver does not have.
    key_us: i64,
    end_us: i64,
    /// The song's own lead of decoding over showing. Composed pictures take
    /// it too, so that decoding times go on across every change.
    reorder_us: i64,
    part: Option<Part<'a>>,
    ahead: Option<EncodedUnit>,
    retry_us: i64,
    newest_us: i64,
    last_dts_us: i64,
    /// Not reported yet.
    counts: Passed,
}
impl<'a, P: Pictures> Passing<'a, P> {
    /// `song` begins with the key picture at `first_us`, at or before
    /// `start_us`.
    pub fn new(
        song: P,
        (first_us, start_us, end_us): (i64, i64, i64),
        reorder_us: i64,
        compose: Compose<'a>,
    ) -> Self {
        Self {
            song,
            compose,
            // Less than a picture's time is the same picture.
            begin_us: (start_us - first_us > 10_000).then_some(start_us),
            key_us: first_us,
            end_us,
            reorder_us,
            part: None,
            ahead: None,
            retry_us: i64::MIN,
            newest_us: i64::MIN,
            last_dts_us: i64::MIN,
            counts: Passed {
                segments: 1,
                ..Passed::default()
            },
        }
    }

    /// What happened since the last call: about once a second, or `all`.
    pub fn counts(&mut self, all: bool) -> Option<Passed> {
        let Passed {
            segments,
            copied,
            composed,
            ..
        } = self.counts;
        let due = all || segments + (copied + composed) / 30 > 0;
        due.then(|| std::mem::take(&mut self.counts))
    }

    /// `leave`: a new decision waits; `Cancelled` once every picture before
    /// the newest is out. `wanted`: something is drawn over the song now.
    pub fn next(&mut self, leave: bool, wanted: bool) -> Result<Option<EncodedUnit>, ProbeError> {
        loop {
            if self.part.is_some() {
                if leave {
                    return Err(ProbeError::Cancelled);
                }
                if let Some(unit) = self.composed(wanted)? {
                    return Ok(Some(unit));
                }
                // The song goes on by itself at its next key picture.
                self.part = None;
                loop {
                    match self.song.next()? {
                        Some(unit) if unit.key && unit.pts_us > self.newest_us => {
                            self.key_us = unit.pts_us;
                            self.ahead = Some(unit);
                            break;
                        }
                        Some(_) => {}
                        None => return Ok(None),
                    }
                }
                continue;
            }
            let unit = match self.ahead.take() {
                Some(unit) => unit,
                None => match self.song.next()? {
                    Some(unit) => unit,
                    None => return Ok(None),
                },
            };
            if unit.pts_us < self.key_us {
                continue;
            }
            // Others are shown before the newest one: nothing can change there.
            if unit.pts_us > self.newest_us {
                if leave {
                    return Err(ProbeError::Cancelled);
                }
                // The first picture nobody has sent, not the first one decoded.
                let missing = match self.newest_us {
                    i64::MIN => unit.pts_us,
                    newest => newest + ROUNDING_US,
                };
                let from = self.begin_us.take().or(wanted.then_some(missing));
                if let Some(from) = from.filter(|from| *from >= self.retry_us)
                    && self.begin(from)?
                {
                    continue;
                }
            }
            self.counts.copied += 1;
            return Ok(Some(self.send(unit)));
        }
    }

    /// Whether composed pictures follow now. Without them the song's own do.
    fn begin(&mut self, from_us: i64) -> Result<bool, ProbeError> {
        let until_us = self.key_after(from_us + LEAST_US)?;
        let end_us = until_us - ROUNDING_US;
        let opened = (self.compose)(from_us, end_us).and_then(|mut composer| {
            let first = composer.next(end_us)?;
            Ok((composer, first))
        });
        match opened {
            Ok((composer, Some(first))) => {
                self.counts.parts += 1;
                self.part = Some(Part {
                    composer,
                    until_us,
                    first: Some(first),
                });
                Ok(true)
            }
            Err(ProbeError::Cancelled) => Err(ProbeError::Cancelled),
            refused => {
                if let Err(error) = refused {
                    eprintln!("[cast] song stays in its own pictures: {error}");
                }
                self.retry_us = from_us + RETRY_US;
                Ok(false)
            }
        }
    }

    fn composed(&mut self, wanted: bool) -> Result<Option<EncodedUnit>, ProbeError> {
        let until_us = self.part.as_ref().expect("composing").until_us;
        let near = until_us.saturating_sub(self.newest_us) < EXTEND_US;
        let until_us = match wanted && near && until_us < self.end_us {
            true => self.key_after(until_us + 1)?,
            false => until_us,
        };
        let part = self.part.as_mut().expect("composing");
        part.until_us = until_us;
        let unit = match part.first.take() {
            Some(unit) => Ok(Some(unit)),
            None => part.composer.next(part.until_us - ROUNDING_US),
        };
        match unit {
            Ok(Some(mut unit)) => {
                unit.dts_us -= self.reorder_us;
                self.counts.composed += 1;
                Ok(Some(self.send(unit)))
            }
            Ok(None) => Ok(None),
            Err(ProbeError::Cancelled) => Err(ProbeError::Cancelled),
            Err(error) => {
                // The last picture stands until the song's next key picture.
                eprintln!("[cast] song goes on in its own pictures: {error}");
                self.retry_us = self.newest_us + RETRY_US;
                Ok(None)
            }
        }
    }

    /// The next key picture of the song, or its end.
    fn key_after(&mut self, from_us: i64) -> Result<i64, ProbeError> {
        let key = self.song.key_after(from_us)?;
        Ok(key.map_or(self.end_us, |key| key.min(self.end_us)))
    }

    fn send(&mut self, mut unit: EncodedUnit) -> EncodedUnit {
        // One tick of the stream's clock; a song with uneven pictures can
        // have less where a part ends.
        let least = self.last_dts_us.saturating_add(12);
        unit.dts_us = unit.dts_us.max(least).min(unit.pts_us);
        self.last_dts_us = unit.dts_us;
        self.newest_us = self.newest_us.max(unit.pts_us);
        unit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// The end-to-end test names a time where a file breaks off, once.
    pub(super) fn break_off(unit: Option<&EncodedUnit>) -> Result<(), ProbeError> {
        static DONE: AtomicBool = AtomicBool::new(false);
        let at = std::env::var("BILIKARA_TEST_CAST_PASSING_BREAKS_US");
        let at = at.ok().and_then(|us| us.parse::<i64>().ok());
        let reached = at.zip(unit).is_some_and(|(at, unit)| unit.pts_us >= at);
        if reached && !DONE.swap(true, Ordering::AcqRel) {
            return Err(ProbeError::BackendFailure("test break".into()));
        }
        Ok(())
    }

    /// 25 pictures a second, a key picture every two seconds, decoded as
    /// I P B B P B B and two pictures ahead.
    struct Song(Vec<EncodedUnit>, usize);
    const PICTURE_US: i64 = 40_000;
    const GROUP: i64 = 50;
    const REORDER_US: i64 = 2 * PICTURE_US;
    fn unit(tag: u8, key: bool, pts: i64, dts: i64) -> EncodedUnit {
        EncodedUnit {
            data: vec![tag],
            key,
            pts_us: pts * PICTURE_US,
            dts_us: dts * PICTURE_US,
        }
    }
    impl Song {
        fn new(groups: i64, first: i64) -> Self {
            let mut order = vec![0];
            for forward in (3..GROUP).step_by(3) {
                order.extend([forward, forward - 2, forward - 1]);
            }
            order.push(GROUP - 1);
            Self::of(groups, first, order)
        }
        /// Two pictures of every group are shown before its key picture and
        /// need the group before: `open-gop` of x264.
        fn open(groups: i64, first: i64) -> Self {
            let forward = (2..GROUP).step_by(3);
            let mut order: Vec<_> = forward.flat_map(|f| [f, f - 2, f - 1]).collect();
            order.extend([GROUP - 1, GROUP - 2]);
            Self::of(groups, first, order)
        }
        fn of(groups: i64, first: i64, order: Vec<i64>) -> Self {
            assert_eq!(order.len() as i64, GROUP);
            let mut units = Vec::new();
            for base in (first..groups).map(|group| group * GROUP) {
                for (index, shown) in order.iter().enumerate() {
                    let dts = base + index as i64 - 2;
                    units.push(unit(b'c', index == 0, base + shown, dts));
                }
            }
            Self(units, 0)
        }
    }
    impl Pictures for Song {
        fn next(&mut self) -> Result<Option<EncodedUnit>, ProbeError> {
            self.1 += 1;
            Ok(self.0.get(self.1 - 1).cloned())
        }
        fn key_after(&mut self, from_us: i64) -> Result<Option<i64>, ProbeError> {
            let mut keys = self.0.iter().filter(|u| u.key).map(|u| u.pts_us);
            Ok(keys.find(|key| *key >= from_us))
        }
    }
    /// One that has handed `held` more pictures to its encoder than are out.
    struct Drawn {
        next: i64,
        until: i64,
        held: i64,
        fixed: bool,
        fails_at: i64,
    }
    impl Composer for Drawn {
        fn next(&mut self, until_us: i64) -> Result<Option<EncodedUnit>, ProbeError> {
            let taken = (self.next + self.held) * PICTURE_US;
            if !self.fixed && taken < self.until {
                self.until = until_us;
            }
            if self.next == self.fails_at {
                return Err(ProbeError::BackendFailure("encoder".into()));
            }
            if self.next * PICTURE_US >= self.until {
                return Ok(None);
            }
            self.next += 1;
            Ok(Some(unit(b'n', false, self.next - 1, self.next - 1)))
        }
    }

    type Log = Rc<RefCell<Vec<(i64, i64)>>>;
    use std::rc::Rc;
    struct Case {
        start: i64,
        /// Pictures during which something is drawn.
        wanted: std::ops::Range<i64>,
        fixed: bool,
        fails_at: i64,
        refuses: bool,
        leave_at: i64,
        open: bool,
    }
    impl Default for Case {
        fn default() -> Self {
            Self {
                start: 0,
                wanted: 0..0,
                fixed: false,
                fails_at: -1,
                refuses: false,
                leave_at: i64::MAX,
                open: false,
            }
        }
    }
    fn play(case: Case) -> (String, Vec<EncodedUnit>, Vec<(i64, i64)>) {
        let groups = 5;
        let (first, end) = (case.start / GROUP, groups * GROUP);
        let opened = Log::default();
        let log = opened.clone();
        let (fixed, fails_at, refuses) = (case.fixed, case.fails_at, case.refuses);
        let compose: Compose<'_> = Box::new(move |from, until| {
            let picture = |us: i64| us.div_euclid(PICTURE_US) + i64::from(us % PICTURE_US > 0);
            let next = picture(from);
            log.borrow_mut().push((next, picture(until)));
            if refuses {
                return Err(ProbeError::Unavailable("no encoder".into()));
            }
            Ok(Box::new(Drawn {
                next,
                until,
                held: 5,
                fixed,
                fails_at,
            }))
        });
        let source = match case.open {
            true => Song::open(groups, first),
            false => Song::new(groups, first),
        };
        let times = (
            source.0[0].pts_us,
            case.start * PICTURE_US,
            end * PICTURE_US,
        );
        let mut song = Passing::new(source, times, REORDER_US, compose);
        let mut sent: Vec<EncodedUnit> = Vec::new();
        loop {
            let newest = sent
                .iter()
                .map(|u| u.pts_us / PICTURE_US)
                .max()
                .unwrap_or(-1);
            let wanted = case.wanted.contains(&(newest + 1));
            match song.next(newest >= case.leave_at, wanted) {
                Ok(Some(unit)) => sent.push(unit),
                Ok(None) => break,
                Err(ProbeError::Cancelled) if newest >= case.leave_at => break,
                Err(error) => panic!("{error}"),
            }
        }
        let counts = song.counts(true).unwrap();
        assert_eq!((counts.copied + counts.composed) as usize, sent.len());
        assert_eq!(
            counts.parts as usize,
            if refuses { 0 } else { opened.borrow().len() }
        );
        // What a decoder needs: rising decoding times before the shown ones.
        assert!(sent.windows(2).all(|u| u[0].dts_us < u[1].dts_us));
        assert!(sent.iter().all(|u| u.dts_us <= u.pts_us));
        // Which kind each shown picture is, `-` for a missing one.
        let mut shown = sent.clone();
        shown.sort_by_key(|u| u.pts_us);
        assert!(shown.windows(2).all(|u| u[0].pts_us < u[1].pts_us));
        let last = shown.last().map_or(-1, |u| u.pts_us / PICTURE_US);
        let kinds = (case.start.min(shown[0].pts_us / PICTURE_US)..=last).map(|at| {
            let found = shown.iter().find(|u| u.pts_us == at * PICTURE_US);
            found.map_or('-', |u| u.data[0] as char)
        });
        let opened = opened.borrow().clone();
        (runs(kinds), sent, opened)
    }
    fn runs(kinds: impl Iterator<Item = char>) -> String {
        let mut runs: Vec<(char, usize)> = Vec::new();
        for kind in kinds {
            match runs.last_mut() {
                Some((last, count)) if *last == kind => *count += 1,
                _ => runs.push((kind, 1)),
            }
        }
        let parts: Vec<_> = runs.iter().map(|(k, n)| format!("{n}{k}")).collect();
        parts.join(" ")
    }

    #[test]
    fn a_song_without_notices_keeps_every_picture_of_its_own() {
        let (shown, sent, opened) = play(Case::default());
        assert_eq!((shown.as_str(), opened.len()), ("250c", 0));
        let own = Song::new(5, 0).0;
        assert_eq!(sent, own);
    }

    #[test]
    fn a_start_between_key_pictures_is_composed_up_to_the_next_one() {
        let case = |start| {
            play(Case {
                start,
                ..Case::default()
            })
        };
        let (shown, _, opened) = case(70);
        assert_eq!((shown.as_str(), opened), ("30n 150c", vec![(70, 100)]));
        // Too short a part goes on to the key picture after that.
        let (shown, _, opened) = case(90);
        assert_eq!((shown.as_str(), opened), ("60n 100c", vec![(90, 150)]));
        // The last group has no further one.
        let (shown, _, opened) = case(210);
        assert_eq!((shown.as_str(), opened), ("40n", vec![(210, 250)]));
        // Without an encoder the song starts where it can.
        let (shown, _, _) = play(Case {
            start: 70,
            refuses: true,
            ..Case::default()
        });
        assert_eq!(shown, "200c");
    }

    #[test]
    fn a_notice_is_composed_from_the_next_picture_and_as_long_as_it_stands() {
        let case = |wanted, fixed| {
            let (shown, _, opened) = play(Case {
                wanted,
                fixed,
                ..Case::default()
            });
            (shown, opened)
        };
        // From a picture that nothing before is missing for, to a key picture.
        let (shown, opened) = case(60..75, false);
        assert_eq!((shown.as_str(), opened), ("60c 40n 150c", vec![(60, 100)]));
        // Within a second of it nobody knows yet: one group more.
        let (shown, _) = case(60..80, false);
        assert_eq!(shown, "60c 90n 100c");
        // It still stands there: one composer goes on.
        let (shown, opened) = case(60..120, false);
        assert_eq!((shown.as_str(), opened), ("60c 90n 100c", vec![(60, 100)]));
        // A platform has to begin again.
        let (shown, opened) = case(60..120, true);
        let again = vec![(60, 100), (100, 150)];
        assert_eq!((shown.as_str(), opened), ("60c 90n 100c", again));
        let (shown, _) = case(0..1000, false);
        assert_eq!(shown, "250n");
    }

    #[test]
    fn pictures_shown_before_a_key_picture_are_left_out_only_where_it_starts() {
        let case = |start, wanted| {
            let (shown, _, _) = play(Case {
                start,
                wanted,
                open: true,
                ..Case::default()
            });
            shown
        };
        // The first two need a group that nobody has. The later ones do not.
        assert_eq!(case(2, 0..0), "248c");
        assert_eq!(case(52, 0..0), "198c");
        // Composed up to a key picture at 102: 100 and 101 are out by then.
        assert_eq!(case(70, 0..0), "32n 148c");
        // 61 is decoded before 59 and 60, so the notice comes from 62 on.
        assert_eq!(case(2, 60..75), "60c 40n 148c");
    }

    #[test]
    fn a_composer_that_breaks_leaves_the_song_to_itself() {
        let (shown, _, opened) = play(Case {
            wanted: 60..120,
            fails_at: 70,
            ..Case::default()
        });
        // Nobody tries again at once.
        assert_eq!((shown.as_str(), opened.len()), ("60c 10n 30- 150c", 1));
        let (shown, _, opened) = play(Case {
            wanted: 60..120,
            refuses: true,
            ..Case::default()
        });
        assert_eq!((shown.as_str(), opened.len()), ("250c", 1));
    }

    #[test]
    fn a_song_is_left_only_after_every_picture_before_the_newest() {
        for leave_at in [0, 2, 3, 30, 49, 50, 61, 70, 130] {
            for wanted in [0..0, 60..80] {
                let (shown, sent, _) = play(Case {
                    wanted,
                    leave_at,
                    ..Case::default()
                });
                assert!(!shown.contains('-'), "{leave_at}: {shown}");
                assert!(sent.len() as i64 <= leave_at + 4, "{leave_at}: {shown}");
            }
        }
    }

    #[test]
    fn songs_pass_where_the_receiver_can_follow() {
        let wide = CopiedFacts {
            width: 1920,
            height: 1080,
            profile: 100,
            level: 40,
            full_range: false,
            rotation: 0,
            common_format: true,
            bit_rate: 3_000_000,
            start_us: 0,
            reorder_us: 80_000,
        };
        let screen = (1920, 1080);
        let small = CopiedFacts {
            width: 1280,
            height: 720,
            ..wide
        };
        let fast = CopiedFacts { level: 42, ..wide };
        let turned = CopiedFacts {
            rotation: 90,
            ..wide
        };
        let passes = |screens, notices| Passes {
            screens,
            notices,
            fast: false,
        };
        let (size, format) = (Err("size"), Err("format"));
        for (rule, admitted) in [
            (passes(Screens::Song, false), [Ok(()); 4]),
            (
                passes(Screens::Fixed, false),
                [Ok(()), size, Ok(()), Ok(())],
            ),
            (
                passes(Screens::AsHigh, true),
                [Ok(()), size, format, format],
            ),
        ] {
            let found = [wide, small, fast, turned].map(|song| rule.admits(&song, screen));
            assert_eq!(found, admitted, "{rule:?}");
        }
        let faster = Passes {
            fast: true,
            ..passes(Screens::AsHigh, true)
        };
        assert_eq!(faster.admits(&fast, screen), Ok(()));
    }

    #[test]
    fn screens_take_the_size_of_an_ordinary_song() {
        let usual = (1920, 1080);
        for size in [
            (1920, 1080),
            (1280, 720),
            (852, 480),
            (854, 480),
            (640, 360),
        ] {
            assert_eq!(screen_size(Screens::Song, size, usual), size, "{size:?}");
            assert_eq!(screen_size(Screens::Fixed, size, usual), usual, "{size:?}");
        }
        // Upright, square, old, odd, tiny or larger than the encoder's.
        for size in [
            (1080, 1920),
            (720, 720),
            (960, 720),
            (853, 480),
            (426, 240),
            (3840, 2160),
        ] {
            for screens in [Screens::Fixed, Screens::AsHigh, Screens::Song] {
                assert_eq!(screen_size(screens, size, usual), usual, "{size:?}");
            }
        }
        // Under a picture that something may be drawn over at any time, only the
        // width gives way.
        for (size, taken) in [
            ((1906, 1080), true),
            ((1920, 1080), true),
            ((1440, 1080), false),
            ((1280, 720), false),
            ((854, 480), false),
        ] {
            let screen = screen_size(Screens::AsHigh, size, usual);
            assert_eq!(screen, if taken { size } else { usual }, "{size:?}");
        }
    }
}
