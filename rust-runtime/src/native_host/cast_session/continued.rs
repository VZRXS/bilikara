// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Keeps the Host of an iPhone going while a receiver plays and the phone is
//! locked or shows another app.
//!
//! Since version 26 iOS lets work that a person began go on in the background,
//! with the network but without the graphics device, as long as it gets on and
//! nobody ends it. The system shows it as a card with its progress. The shell
//! owns that task (`ios_continued.rs`); this says when to ask for one and what
//! the card tells: the receiver, the song and how much of the queue was played.
//! Elsewhere the App is suspended about half a minute after it left the screen.
use super::*;
use std::{
    sync::{Mutex, OnceLock},
    time::Instant,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    pub detail: String,
    /// Seconds played, of all that are known.
    pub done: u64,
    pub total: u64,
}

/// The shell's side. Neither call blocks.
pub trait Task: Send + Sync {
    /// `begin`: ask the system for the task if there is none. Without a card it ends.
    fn show(&self, card: Option<Card>, begin: bool);
    /// For the diagnostic report: numbers and fixed words only.
    fn report(&self) -> Value;
}

/// A monitor's look is late by more than this only when nothing ran.
const LONGEST_LOOK: Duration = Duration::from_secs(5);

#[derive(Default)]
struct State {
    shown: bool,
    played: Duration,
    looked: Option<Instant>,
    /// The song, and whether it played, at the last look.
    song: Option<(u64, bool)>,
}
#[derive(Default)]
pub(in crate::native_host) struct Continued {
    task: OnceLock<Box<dyn Task>>,
    ask: AtomicBool,
    state: Mutex<State>,
}

struct Playing {
    receiver: String,
    title: String,
    song: u64,
    moving: bool,
    left: f64,
}

fn playing(app: &mut crate::app_state::AppState) -> Result<Option<Playing>, ApiError> {
    let cast = &app.native().cast;
    if !cast.output_enabled || !(cast.owns_playback || cast.reconnect.is_some()) {
        return Ok(None);
    }
    let moving = cast.phase == Phase::Active && cast.delivered && !cast.paused;
    let left = (cast.duration - cast.position).max(0.0);
    let receiver = (cast.room.as_ref())
        .map(|room| room.name.clone())
        .unwrap_or_default();
    let program = app.current_program()?;
    let state = app.native_core_snapshot()?;
    let waiting: f64 = state.playlist.iter().map(worker::item_duration).sum();
    let song = program.current_item.as_ref();
    Ok(Some(Playing {
        receiver,
        title: song.map(|s| s.display_title.clone()).unwrap_or_default(),
        song: program.playback_generation,
        moving: moving && song.is_some(),
        left: waiting + if song.is_some() { left } else { 0.0 },
    }))
}

impl Continued {
    pub(in crate::native_host) fn install(&self, task: Box<dyn Task>) -> bool {
        self.task.set(task).is_ok()
    }
    /// The App is on the screen: a person is there to have asked for it.
    pub(in crate::native_host) fn ask(&self) {
        self.ask.store(true, Ordering::Release);
    }
    /// The monitor's look, once a second.
    pub(in crate::native_host) fn tick(&self, on_screen: bool) {
        if self.task.get().is_some() {
            // Without the state this look is left out.
            if let Ok(playing) = with_app(playing) {
                self.look(playing, on_screen, Instant::now());
            }
        }
    }
    fn look(&self, playing: Option<Playing>, on_screen: bool, now: Instant) {
        let Some(task) = self.task.get() else {
            return;
        };
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let Some(playing) = playing else {
            if std::mem::take(&mut *state).shown {
                task.show(None, false);
            }
            return;
        };
        let since = state.looked.replace(now).map_or(Duration::ZERO, |last| {
            now.saturating_duration_since(last).min(LONGEST_LOOK)
        });
        if playing.moving {
            state.played += since;
        }
        // The system may have ended a task that got on no more, in a long pause for
        // example. What a person does with the cast is a reason to ask again.
        let began = !state.shown
            || state
                .song
                .is_none_or(|(song, moving)| song != playing.song || !moving && playing.moving);
        state.shown = true;
        state.song = Some((playing.song, playing.moving));
        if began {
            self.ask();
        }
        let begin = on_screen && self.ask.swap(false, Ordering::AcqRel);
        let done = state.played.as_secs();
        let card = Card {
            title: playing.receiver,
            detail: playing.title,
            done,
            // Never complete while the output is on.
            total: done + (playing.left as u64).max(1),
        };
        task.show(Some(card), begin);
    }
    pub(in crate::native_host) fn close(&self) {
        if let Some(task) = self.task.get() {
            *self.state.lock().unwrap_or_else(|p| p.into_inner()) = State::default();
            task.show(None, false);
        }
    }
    pub(in crate::native_host) fn report(&self) -> Value {
        self.task.get().map_or(Value::Null, |task| task.report())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Told = (Option<Card>, bool);
    #[derive(Clone, Default)]
    struct Shell(Arc<Mutex<Vec<Told>>>);
    impl Task for Shell {
        fn show(&self, card: Option<Card>, begin: bool) {
            self.0.lock().unwrap().push((card, begin));
        }
        fn report(&self) -> Value {
            json!({"running": true})
        }
    }
    impl Shell {
        fn last(&self) -> Told {
            self.0.lock().unwrap().last().cloned().unwrap()
        }
    }
    fn at(song: u64, moving: bool) -> Option<Playing> {
        Some(Playing {
            receiver: "TV".into(),
            title: format!("Song {song}"),
            song,
            moving,
            left: 100.0,
        })
    }

    #[test]
    fn a_card_counts_what_was_played_and_asks_only_on_the_screen() {
        let (continued, shell) = (Continued::default(), Shell::default());
        assert_eq!(continued.report(), Value::Null);
        assert!(continued.install(Box::new(shell.clone())));
        let mut now = Instant::now();
        let mut look = |playing, on_screen, seconds: u64| {
            now += Duration::from_secs(seconds);
            continued.look(playing, on_screen, now);
        };
        look(None, true, 1);
        assert!(shell.0.lock().unwrap().is_empty(), "nothing plays");
        look(at(1, true), true, 1);
        let first = Card {
            title: "TV".into(),
            detail: "Song 1".into(),
            done: 0,
            total: 100,
        };
        assert_eq!(shell.last(), (Some(first), true));
        for second in 1..=3 {
            look(at(1, true), true, 1);
            let (card, begin) = shell.last();
            assert_eq!((card.unwrap().done, begin), (second, false));
        }
        // Not while it stands, and never for the time in which nothing ran.
        look(at(1, false), true, 1);
        look(at(1, true), false, 60);
        let (card, begin) = shell.last();
        assert_eq!((card.unwrap().done, begin), (8, false), "away nobody asks");
        look(at(1, true), true, 1);
        assert!(shell.last().1, "but on the return");
        look(at(2, true), true, 1);
        assert_eq!(shell.last().0.unwrap().detail, "Song 2");
        assert!(shell.last().1, "another song");
        look(at(2, true), true, 1);
        assert!(!shell.last().1);
        continued.ask();
        look(at(2, true), true, 1);
        assert!(shell.last().1, "the App came back to the screen");
        look(None, true, 1);
        assert_eq!(shell.last(), (None, false));
        let told = shell.0.lock().unwrap().len();
        look(None, true, 1);
        assert_eq!(shell.0.lock().unwrap().len(), told, "it is told once");
    }
}
