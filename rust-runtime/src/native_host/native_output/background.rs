// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Keeps the Host of an iPhone going while it is locked or shows another app.
//!
//! iOS suspends an app soon after it leaves the screen, and the Remotes lose
//! their Host with it, unless the app plays sound. A page may not: WebKit stops
//! video and Web Audio there. So the Host plays the song itself, from where the
//! page was, until the app is back. It is the song, never silence: while
//! nothing is to be heard, iOS leaves only its short extra time.
//!
//! The shell supplies the sound device. The output controller owns position,
//! controls and the advance to the next song, as for every native output.
use super::{
    controller::{self, BackgroundSound},
    output, *,
};
use crate::experimental_libav::local_pcm::LocalPcm;
use std::{
    fs::File,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::Instant,
};

pub const RATE: f64 = 48_000.0;
/// Stereo frames of one block.
pub const BLOCK: usize = 1024;
/// More than this apart, someone moved the song.
const DRIFT_SECONDS: f64 = 1.0;
const LOOK: Duration = Duration::from_millis(250);
const FEED: Duration = Duration::from_millis(20);
const RETURN_WAIT: Duration = Duration::from_secs(2);
/// A device that takes nothing for this long was interrupted, by a call for
/// example. It is opened again after as long.
const STUCK: Duration = Duration::from_secs(2);
/// What the device still holds after the last block.
const TAIL: Duration = Duration::from_millis(300);

/// A sound device: 48 kHz stereo `f32`. Dropping it closes it.
pub trait Speaker {
    fn space(&self) -> bool;
    fn push(&mut self, samples: &[f32]) -> bool;
    fn start(&mut self) -> bool;
    fn pause(&mut self);
}
/// Called on the thread that keeps the speaker.
pub type OpenSpeaker = Box<dyn Fn() -> Option<Box<dyn Speaker>> + Send + Sync>;
/// Silences the page's own media while the Host plays, or gives it back.
pub type HoldPage = Box<dyn Fn(bool) + Send + Sync>;

type Wanted = controller::BackgroundSong;

#[derive(Default)]
struct Counts {
    runs: u64,
    songs: u64,
    jumps: u64,
    failure: Option<&'static str>,
}
pub(in crate::native_host) struct Background {
    speaker: OnceLock<(OpenSpeaker, HoldPage)>,
    enabled: AtomicBool,
    run: Mutex<Option<Arc<AtomicBool>>>,
    threads: Mutex<Vec<thread::JoinHandle<()>>>,
    speaker_owner: Mutex<()>,
    counts: Mutex<Counts>,
}
impl Default for Background {
    fn default() -> Self {
        Self {
            speaker: OnceLock::new(),
            enabled: AtomicBool::new(true),
            run: Mutex::default(),
            threads: Mutex::default(),
            speaker_owner: Mutex::default(),
            counts: Mutex::default(),
        }
    }
}
fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}
impl Background {
    pub(in crate::native_host) fn install(&self, speaker: OpenSpeaker, page: HoldPage) -> bool {
        self.speaker.set((speaker, page)).is_ok()
    }
    pub(in crate::native_host) fn enable(&self, on: bool) {
        self.enabled.store(on, Ordering::Release);
        if !on {
            self.back();
        }
    }
    /// The app is on the screen again. Never blocks.
    pub(in crate::native_host) fn back(&self) {
        if let Some(stop) = locked(&self.run).take() {
            stop.store(true, Ordering::Release);
        }
    }
    /// The app left the screen. Never blocks: UIKit calls it on the main thread.
    pub(in crate::native_host) fn away(&self, context: &Arc<HostContext>) {
        self.back();
        if self.speaker.get().is_none() || !self.enabled.load(Ordering::Acquire) {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        *locked(&self.run) = Some(stop.clone());
        let context = context.clone();
        // Keep even a slow predecessor joinable at shutdown. A new lock
        // must never block UIKit or start a second speaker.
        let mut threads = locked(&self.threads);
        threads.retain(|worker| !worker.is_finished());
        let started = thread::Builder::new()
            .name("cast-background".into())
            .spawn(move || run(&context, &stop));
        match started {
            Ok(thread) => threads.push(thread),
            Err(_) => locked(&self.counts).failure = Some("thread"),
        }
    }
    /// The Host closes: its files are free afterwards.
    pub(in crate::native_host) fn close(&self) {
        self.back();
        self.join();
    }
    pub(in crate::native_host) fn join(&self) {
        let threads = std::mem::take(&mut *locked(&self.threads));
        for thread in threads {
            let _ = thread.join();
        }
    }
    /// For the diagnostic report: numbers and fixed words only.
    pub(in crate::native_host) fn report(&self) -> Value {
        let counts = locked(&self.counts);
        json!({"supported":self.speaker.get().is_some(),"enabled":self.enabled.load(Ordering::Acquire),
            "active":locked(&self.run).is_some(),"runs":counts.runs,"songs":counts.songs,
            "jumps":counts.jumps,"failure":counts.failure})
    }
    fn note(&self, change: impl FnOnce(&mut Counts)) {
        change(&mut locked(&self.counts));
    }
}

/// The state lock can be held while a checkpoint is written, longer than the
/// speaker's buffers last: looking and feeding are two threads.
fn run(context: &Arc<HostContext>, stop: &Arc<AtomicBool>) {
    let background = &context.network.background;
    // After a quick unlock and lock the page has yet to get the song back, and
    // it may not play it any more: wait for that and take it over again.
    let deadline = Instant::now() + RETURN_WAIT;
    let _owner = loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        if Instant::now() >= deadline {
            background.note(|c| c.failure = Some("return_timeout"));
            return;
        }
        if let Ok(owner) = background.speaker_owner.try_lock()
            && let Ok(result) = crate::app_state::native_session::try_with_app(|app| {
                if stop.load(Ordering::Acquire) {
                    return Ok((false, false));
                }
                Ok((
                    controller::enter_background(app),
                    controller::returning(app),
                ))
            })
        {
            match result {
                Ok((true, _)) => break owner,
                Ok((false, true)) => {}
                _ => return,
            }
        }
        thread::sleep(FEED);
    };
    // Only now: what the page reports of a silenced player no longer counts.
    let hold = |on| {
        if let Some((_, page)) = background.speaker.get() {
            page(on);
        }
    };
    hold(true);
    background.note(|c| c.runs += 1);
    let news = Mutex::new(None);
    thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Acquire) {
                let song = with_app(|app| Ok(controller::background_song(app)));
                *locked(&news) = song.ok().map(|song| (song, Instant::now()));
                thread::sleep(LOOK);
            }
        });
        play(context, stop, &news);
    });
    let _ = with_app(|app| {
        controller::leave_background(app);
        Ok(())
    });
    hold(false);
}

struct Song {
    program: String,
    pcm: LocalPcm,
    end: i64,
    /// The next frame to hand to the speaker.
    cursor: i64,
    ended: bool,
    _reader: output::Readers,
}
fn open(context: &HostContext, wanted: &Wanted, cursor: i64) -> Option<Song> {
    let (path, reader) = output::pinned(context, &wanted.route).ok()?;
    let pcm = LocalPcm::open(&companion()?, File::open(path).ok()?)?;
    Some(Song {
        program: wanted.program.clone(),
        end: pcm.end_frames(),
        cursor,
        ended: false,
        pcm,
        _reader: reader,
    })
}
fn companion() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = std::env::var_os("BILIKARA_TEST_CAST_COMPANION") {
        return Some(path.into());
    }
    #[cfg(target_os = "ios")]
    return super::super::ios_cast_media::companion()
        .ok()
        .map(Into::into);
    #[cfg(not(target_os = "ios"))]
    crate::media_routing::output_companion().map(Into::into)
}
fn tell(program: &str, sound: BackgroundSound) {
    let _ = with_app(|app| {
        controller::background_sound(app, program, sound);
        Ok(())
    });
}

type News = Mutex<Option<(Option<Wanted>, Instant)>>;
fn play(context: &HostContext, stop: &AtomicBool, news: &News) {
    let background = &context.network.background;
    let Some((device, _)) = background.speaker.get() else {
        return;
    };
    let mut speaker: Option<Box<dyn Speaker>> = None;
    let mut song = None::<Song>;
    let (mut key, mut gain) = (0.0, 0.0);
    let mut sounding = false;
    let mut taken = Instant::now();
    let mut lost = None::<Instant>;
    // One unreadable file is not asked for four times a second.
    let mut refused = None::<String>;
    while !stop.load(Ordering::Acquire) {
        let now = locked(news).take();
        match now {
            Some((None, _)) => {
                song = None;
                if let Some(speaker) = speaker.as_mut().filter(|_| sounding) {
                    speaker.pause();
                }
                sounding = false;
            }
            Some((Some(now), seen)) if refused.as_ref() != Some(&now.program) => {
                (key, gain) = (now.key, now.gain);
                let since = if now.running {
                    seen.elapsed().as_secs_f64()
                } else {
                    0.0
                };
                let target = ((now.seconds + since).max(0.0) * RATE) as i64;
                if song.as_ref().is_none_or(|song| song.program != now.program) {
                    song = open(context, &now, target);
                    // The old song's blocks are not played into the new one.
                    speaker = None;
                    sounding = false;
                    if song.is_some() {
                        background.note(|c| c.songs += 1);
                    } else {
                        refused = Some(now.program.clone());
                        background.note(|c| c.failure = Some("media"));
                    }
                } else if let Some(song) = &mut song
                    && (song.cursor - target).abs() as f64 > DRIFT_SECONDS * RATE
                {
                    (song.cursor, song.ended) = (target, false);
                    background.note(|c| c.jumps += 1);
                }
                // A seek stops the controller's clock; the speaker went on.
                if let Some(song) = song.as_ref().filter(|_| sounding && !now.running) {
                    tell(
                        &song.program,
                        BackgroundSound::Started(song.end as f64 / RATE),
                    );
                }
            }
            _ => {}
        }
        let ready = lost.is_none_or(|lost| lost.elapsed() > STUCK);
        if let Some(playing) = song.as_mut().filter(|song| ready && song.cursor < song.end) {
            if speaker.is_none() {
                speaker = device();
                taken = Instant::now();
            }
            let result = match speaker.as_deref_mut() {
                None => Err("speaker"),
                Some(out) => match feed(playing, (key, gain), out, &mut taken, stop) {
                    Ok(()) if !sounding => out.start().then_some(()).ok_or("start"),
                    Ok(()) if taken.elapsed() > STUCK => Err("interrupted"),
                    fed => fed,
                },
            };
            lost = None;
            match result {
                Ok(()) if !sounding => {
                    let length = playing.end as f64 / RATE;
                    tell(&playing.program, BackgroundSound::Started(length));
                }
                Ok(()) => {}
                Err(reason) => {
                    background.note(|c| c.failure = Some(reason));
                    tell(&playing.program, BackgroundSound::Lost);
                    speaker = None;
                    if reason == "media" {
                        refused = song.take().map(|song| song.program);
                    } else {
                        lost = Some(Instant::now());
                    }
                }
            }
            sounding = result.is_ok();
        } else if let Some(over) = song.as_mut()
            && !over.ended
            && taken.elapsed() > TAIL
        {
            over.ended = true;
            tell(&over.program, BackgroundSound::Ended);
        }
        thread::sleep(FEED);
    }
}

/// Hands over what the device takes now.
fn feed(
    song: &mut Song,
    (key, gain): (f32, f32),
    out: &mut dyn Speaker,
    taken: &mut Instant,
    stop: &AtomicBool,
) -> Result<(), &'static str> {
    let mut block = [0.0f32; BLOCK * 2];
    while song.cursor < song.end && out.space() && !stop.load(Ordering::Acquire) {
        let frames = (song.end - song.cursor).min(BLOCK as i64) as usize;
        let block = &mut block[..frames * 2];
        if !song.pcm.read(song.cursor, key, block) {
            return Err("media");
        }
        for sample in block.iter_mut() {
            *sample = (*sample * gain).clamp(-1.0, 1.0);
        }
        if !out.push(block) {
            return Err("sound");
        }
        song.cursor += frames as i64;
        *taken = Instant::now();
    }
    Ok(())
}
