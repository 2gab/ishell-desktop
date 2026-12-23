// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What plays, and what the others know about it.
//!
//! Three threads, and no lock between them:
//!
//! ```text
//! commands → [channel] → player: state, decoder, resampler → [ring] → callback: volume
//! ```
//!
//! The player thread owns everything. It decodes two seconds ahead, so a slow disk or a
//! burst of commands is not heard, and the callback only reads the ring.

mod backend;
mod convert;
mod decode;
mod error;
mod gauge;
mod mixer;
mod output;
mod ring;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ishell_core::history::EndReason;
use ishell_proto::event::{Echo, Level, PlayerState, QueueItem, Repeat};

use crate::News;
use crate::history::tracker::{Now, Tracker};
use backend::{AudioBackend, Engine, Event};
pub use error::Error;
pub use gauge::Gauge;
pub use mixer::Tap;
pub use output::{Alsa, Null, Output};

/// How long a command waits. Opening a device may take a while, but one that hangs must
/// not take the client with it.
const PATIENCE: Duration = Duration::from_secs(10);

/// How far the position may be from what the last event says before there is another.
const DRIFT_MS: u64 = 250;

/// Why another track is loaded, which is what the history says of the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Someone went to the next or to the previous.
    Skip,
    /// Someone chose it. If it is the same item, it only goes back to the start.
    Pick,
    /// The queue is another, or nothing was playing.
    Replace,
}

type Request = Box<dyn FnOnce(&mut Core) + Send>;

/// The player. Its methods wait for the thread that does the work. The music stops when
/// this is dropped.
pub struct Player {
    requests: Sender<Request>,
    playing: Arc<AtomicBool>,
    tap: Arc<Tap>,
    gauge: Arc<Gauge>,
    /// Closed when the thread ends.
    ended: Mutex<Receiver<()>>,
}

impl Player {
    /// `news` is called from the player thread, and must not call the player back.
    pub fn start(
        output: impl Output + 'static,
        news: impl Fn(News) + Send + 'static,
    ) -> Result<Self, Error> {
        let engine = Engine::new(Box::new(output));
        let (tap, gauge) = (engine.tap(), engine.gauge());
        let player = Self::with_backend(Box::new(engine), tap, Box::new(news))?;
        Ok(Self { gauge, ..player })
    }

    fn with_backend(
        backend: Box<dyn AudioBackend>,
        tap: Arc<Tap>,
        news: Box<dyn Fn(News) + Send>,
    ) -> Result<Self, Error> {
        let (requests, asked) = mpsc::channel();
        let (alive, ended) = mpsc::channel();
        let playing = Arc::new(AtomicBool::new(false));
        let mut core = Core {
            backend,
            news,
            playing: Arc::clone(&playing),
            item: None,
            next: None,
            stopped: true,
            ended: false,
            repeat: Repeat::Off,
            shuffle: false,
            volume: 100,
            told: None,
            quit: false,
            tracker: Tracker::default(),
            playlist_id: None,
            started: Instant::now(),
        };
        core.tell(true);
        thread::Builder::new()
            .name("player".to_owned())
            .spawn(move || {
                core.run(&asked);
                drop(alive);
            })
            .map_err(|error| Error::Output(error.to_string()))?;
        Ok(Self {
            requests,
            playing,
            tap,
            gauge: Arc::default(),
            ended: Mutex::new(ended),
        })
    }

    fn ask<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Core) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let (answer, answered) = mpsc::channel();
        let request = Box::new(move |core: &mut Core| {
            let _ = answer.send(work(core));
        });
        self.requests.send(request).map_err(|_| Error::NoAnswer)?;
        answered
            .recv_timeout(PATIENCE)
            .map_err(|_| Error::NoAnswer)?
    }

    /// Changes the track, and stops at its start. `next` is what comes after it.
    pub fn load(
        &self,
        item: QueueItem,
        path: PathBuf,
        why: Why,
        next: Option<QueueItem>,
    ) -> Result<QueueItem, Error> {
        self.ask(move |core| core.load(item, &path, why, next))
    }

    /// Leaves it with no track.
    pub fn unload(&self) -> Result<(), Error> {
        self.ask(|core| {
            core.stop();
            core.item = None;
            core.tell(true);
            Ok(())
        })
    }

    /// Whether the track ended by itself since the last time this was asked, with nothing
    /// asked of the player meanwhile.
    pub fn take_ended(&self) -> Result<bool, Error> {
        self.ask(|core| Ok(std::mem::take(&mut core.ended)))
    }

    /// What the state says about the queue.
    pub fn set_modes(
        &self,
        repeat: Repeat,
        shuffle: bool,
        next: Option<QueueItem>,
    ) -> Result<(), Error> {
        self.ask(move |core| {
            (core.repeat, core.shuffle, core.next) = (repeat, shuffle, next);
            core.tell(false);
            Ok(())
        })
    }

    /// The same, when the queue changed. It doesn't wait.
    pub fn set_next(&self, next: Option<QueueItem>) {
        // It fails if the thread has ended, and then nothing plays.
        let _ = self.requests.send(Box::new(move |core| {
            core.next = next;
            core.tell(false);
        }));
    }

    /// The playlist that is checked out, for the history. It doesn't wait.
    pub fn set_playlist(&self, id: Option<String>) {
        // It fails if the thread has ended, and then nothing plays.
        let _ = self
            .requests
            .send(Box::new(move |core| core.playlist_id = id));
    }

    pub fn play(&self) -> Result<(), Error> {
        self.ask(Core::play)
    }

    pub fn pause(&self) -> Result<(), Error> {
        self.ask(Core::pause)
    }

    pub fn stop(&self) -> Result<(), Error> {
        self.ask(|core| {
            core.stop();
            Ok(())
        })
    }

    /// From the start of the track or, if `relative`, from where it is. Answers where it
    /// went, which is never out of the track.
    pub fn seek(&self, ms: i64, relative: bool) -> Result<u64, Error> {
        self.ask(move |core| core.seek(ms, relative))
    }

    /// The same for the volume, from 0 to 100.
    pub fn set_volume(&self, percent: i16, relative: bool) -> Result<u8, Error> {
        self.ask(move |core| Ok(core.set_volume(percent, relative)))
    }

    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    /// The samples for the visualizer. Off until it is turned on.
    pub fn tap(&self) -> Arc<Tap> {
        Arc::clone(&self.tap)
    }

    /// How the output is doing.
    pub fn gauge(&self) -> Arc<Gauge> {
        Arc::clone(&self.gauge)
    }

    /// Stops the music and waits for it, up to `patience`.
    pub fn shut_down(&self, patience: Duration) {
        // It fails if the thread has ended, and so does the other.
        let _ = self.requests.send(Box::new(|core| core.quit = true));
        let ended = self.ended.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = ended.recv_timeout(patience);
    }
}

/// What the player thread owns.
struct Core {
    backend: Box<dyn AudioBackend>,
    news: Box<dyn Fn(News) + Send>,
    /// For who only wants to know that.
    playing: Arc<AtomicBool>,
    item: Option<QueueItem>,
    stopped: bool,
    /// The track played to the end, and nobody asked for anything since.
    ended: bool,
    /// Only told, as the two after it: the queue is the one that repeats and shuffles.
    next: Option<QueueItem>,
    repeat: Repeat,
    shuffle: bool,
    volume: u8,
    /// What the last event said.
    told: Option<PlayerState>,
    quit: bool,
    tracker: Tracker,
    playlist_id: Option<String>,
    started: Instant,
}

impl Core {
    fn run(&mut self, requests: &Receiver<Request>) {
        let mut wait = None;
        loop {
            let request = match wait {
                Some(wait) => requests.recv_timeout(wait),
                None => requests.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match request {
                Ok(request) => self.guard(request),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => self.quit = true,
            }
            if self.quit {
                self.end(EndReason::Stopped);
                return;
            }
            self.guard(|core| {
                let (event, next) = core.backend.work();
                wait = next;
                if let Some(event) = event {
                    core.handle(event);
                }
                core.tell(false);
                if let Some(record) = core.tracker.checkpoint(core.now()) {
                    (core.news)(News::Hearing(record));
                }
            });
        }
    }

    fn now(&self) -> Now {
        Now {
            wall_ms: i64::try_from(now_ms()).unwrap_or(i64::MAX),
            elapsed: self.started.elapsed(),
        }
    }

    /// Nothing more will be heard of the track, unless it plays again.
    fn end(&mut self, reason: EndReason) {
        if let Some(record) = self.tracker.end(self.now(), reason) {
            (self.news)(News::Heard(record));
        }
    }

    /// A file that breaks a decoder must not be the end of the player.
    fn guard(&mut self, work: impl FnOnce(&mut Self)) {
        if catch_unwind(AssertUnwindSafe(|| work(self))).is_ok() {
            return;
        }
        tracing::error!("the player failed");
        let recovered = catch_unwind(AssertUnwindSafe(|| {
            self.handle(Event::Failed(Error::NoAnswer));
        }));
        if recovered.is_err() {
            tracing::error!("the player could not stop");
        }
    }

    fn load(
        &mut self,
        mut item: QueueItem,
        path: &Path,
        why: Why,
        next: Option<QueueItem>,
    ) -> Result<QueueItem, Error> {
        let duration = self
            .backend
            .load(path)
            .map_err(|error| error.of(&item.title))?;
        item.duration_ms = duration.or(item.duration_ms);
        let same = self
            .item
            .as_ref()
            .is_some_and(|old| old.item_id == item.item_id);
        match why {
            Why::Pick if same => {}
            Why::Pick | Why::Skip => self.end(EndReason::Skipped),
            Why::Replace => self.end(EndReason::Stopped),
        }
        self.item = Some(item.clone());
        self.next = next;
        self.stopped = true;
        self.ended = false;
        self.tell(true);
        Ok(item)
    }

    fn play(&mut self) -> Result<(), Error> {
        if self.item.is_none() {
            return Err(Error::NothingLoaded);
        }
        self.ended = false;
        self.backend.play().map_err(|error| self.name(error))?;
        self.stopped = false;
        self.tell(false);
        Ok(())
    }

    fn pause(&mut self) -> Result<(), Error> {
        if self.item.is_none() {
            return Err(Error::NothingLoaded);
        }
        self.backend.pause();
        self.tell(false);
        Ok(())
    }

    fn stop(&mut self) {
        self.backend.stop();
        self.end(EndReason::Stopped);
        self.ended = false;
        self.stopped = true;
        self.tell(false);
    }

    fn seek(&mut self, ms: i64, relative: bool) -> Result<u64, Error> {
        if self.item.is_none() {
            return Err(Error::NothingLoaded);
        }
        let from = if relative {
            i64::try_from(self.backend.position_ms()).unwrap_or(i64::MAX)
        } else {
            0
        };
        let to = u64::try_from(from.saturating_add(ms)).unwrap_or(0);
        self.backend.seek(to).map_err(|error| self.name(error))?;
        self.stopped = false;
        self.ended = false;
        self.tell(true);
        Ok(self.backend.position_ms())
    }

    fn set_volume(&mut self, percent: i16, relative: bool) -> u8 {
        let from = if relative { self.volume.into() } else { 0 };
        self.volume = percent.saturating_add(from).clamp(0, 100) as u8;
        self.backend.set_volume(self.volume);
        self.tell(false);
        self.volume
    }

    fn handle(&mut self, event: Event) {
        let (text, level) = match event {
            Event::Ended => {
                self.end(EndReason::Completed);
                self.stopped = true;
                self.ended = true;
                self.tell(false);
                (self.news)(News::Ended);
                return;
            }
            Event::Failed(error) => {
                self.end(EndReason::Error);
                self.stop();
                (self.name(error).to_string(), Level::Error)
            }
            Event::OutputLost(_) => {
                let text = "a saída de áudio caiu · :play continua daqui";
                (text.to_owned(), Level::Warn)
            }
            Event::OutputBack => {
                let text = "a saída de áudio voltou · :play continua daqui";
                (text.to_owned(), Level::Ok)
            }
        };
        self.tell(false);
        (self.news)(News::Echo(Echo { text, level }));
    }

    /// Says which track, when the problem is in it.
    fn name(&self, error: Error) -> Error {
        match (&self.item, &error) {
            (None, _) | (_, Error::Output(_) | Error::NothingLoaded | Error::NoAnswer) => error,
            (Some(item), _) => error.of(&item.title),
        }
    }

    /// Tells the state if it is not what the last event leads to. `moved`: the position
    /// jumped, even if only a little.
    fn tell(&mut self, moved: bool) {
        let state = PlayerState {
            playing: self.backend.is_playing(),
            stopped: self.stopped,
            position_ms: self.backend.position_ms(),
            at_ms: now_ms(),
            item: self.item.clone(),
            next: match (&self.item, self.repeat) {
                // The queue may know where it is, but there is nothing to come after.
                (None, _) => None,
                (item, Repeat::One) => item.clone(),
                _ => self.next.clone(),
            },
            volume: self.volume,
            repeat: self.repeat,
            shuffle: self.shuffle,
        };
        self.playing.store(state.playing, Ordering::Relaxed);
        let now = self.now();
        match &self.item {
            Some(item) if state.playing => {
                self.tracker.play(now, item, self.playlist_id.as_deref());
            }
            _ => self.tracker.pause(now),
        }
        if let Some(told) = &self.told
            && !moved
        {
            // The clock may go back too.
            let expected = if told.playing {
                (told.position_ms + state.at_ms).saturating_sub(told.at_ms)
            } else {
                told.position_ms
            };
            let same = PlayerState {
                position_ms: told.position_ms,
                at_ms: told.at_ms,
                ..state.clone()
            } == *told;
            if same && expected.abs_diff(state.position_ms) <= DRIFT_MS {
                return;
            }
        }
        self.told = Some(state.clone());
        (self.news)(News::Player(state));
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |now| now.as_millis() as u64)
}
