// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The lyrics of the current track, only from local files, with the rules of ishell-android:
//! the `.lrc` next to it and then its tags.
//!
//! A thread of its own reads them when the track changes, and again when a `.lrc` may have
//! changed or someone asks. Which line is the current one is not said here: whoever has the
//! position of the track knows it, by [`LyricsState::current`].

mod file;
mod lrc;
mod offsets;
mod tags;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use ishell_proto::event::{Echo, Level, LyricsState, signed_ms};

use crate::library::Library;
use crate::{Listener, News};
pub use file::is_lrc;
use offsets::Offsets;

/// More than this is another song, and not a delay.
const MAX_OFFSET_MS: i64 = 30_000;

/// Tells the lyrics what happened elsewhere. It never waits, so any thread may do it.
#[derive(Clone)]
pub struct Signals {
    sender: Sender<Signal>,
    /// The number of the last [`Signal::Track`].
    last: Arc<AtomicU64>,
    /// There is a [`Signal::Changed`] that nobody read yet.
    changed: Arc<AtomicBool>,
}

enum Signal {
    /// The `recording_id` of the current track, and the number of this signal.
    Track(Option<String>, u64),
    /// The files may be others.
    Changed,
    /// Someone wants what is in the files now.
    Read(Sender<()>),
    /// The new ids of the tracks, by the old ones.
    Renamed(HashMap<String, String>),
    Shift {
        ms: i64,
        relative: bool,
        answer: Sender<Echo>,
    },
    Stop,
}

/// Where the signals wait for the lyrics to exist.
pub struct Inbox {
    signals: Signals,
    inbox: Receiver<Signal>,
}

/// Made before the player and the library, as those of the queue.
pub fn signals() -> (Signals, Inbox) {
    let (sender, inbox) = mpsc::channel();
    let signals = Signals {
        sender,
        last: Arc::default(),
        changed: Arc::default(),
    };
    (signals.clone(), Inbox { signals, inbox })
}

impl Signals {
    /// To be called with the news of everyone.
    pub fn hear(&self, news: &News) {
        match news {
            News::Player(player) => {
                let item = player.item.as_ref();
                let id = item.and_then(|item| item.recording_id.clone());
                let number = self.last.fetch_add(1, Ordering::Relaxed) + 1;
                self.send(Signal::Track(id, number));
            }
            News::Library(_) | News::LyricsFiles => {
                // Many files are often copied together.
                if !self.changed.swap(true, Ordering::Relaxed) {
                    self.send(Signal::Changed);
                }
            }
            _ => {}
        }
    }

    fn send(&self, signal: Signal) {
        // It fails when the thread has ended.
        let _ = self.sender.send(signal);
    }
}

pub struct Lyrics {
    signals: Signals,
}

impl Lyrics {
    /// `file` is `lyrics_offsets.tsv`, in a directory that exists.
    pub fn open(
        inbox: Inbox,
        library: Arc<Library>,
        file: PathBuf,
        news: impl Fn(News) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let Inbox { signals, inbox } = inbox;
        let mut reader = Reader {
            library,
            offsets: Offsets::read(file),
            signals: signals.clone(),
            news: Box::new(news),
            state: LyricsState::default(),
        };
        thread::Builder::new()
            .name("lyrics".to_owned())
            .spawn(move || reader.work(&inbox))?;
        Ok(Self { signals })
    }

    /// Reads the files again and waits for it, up to `patience`: a disk may be slow.
    pub fn reload(&self, patience: Duration) {
        let (answer, answered) = mpsc::channel();
        self.signals.send(Signal::Read(answer));
        let _ = answered.recv_timeout(patience);
    }

    /// The tracks have other ids now, by the old ones.
    pub(crate) fn rename(&self, ids: HashMap<String, String>) {
        self.signals.send(Signal::Renamed(ids));
    }

    /// Sets the offset of the current track, or adds to it, and answers what to tell.
    pub fn offset(&self, ms: i64, relative: bool) -> Echo {
        // In the line of the others: it is for the track that is playing by now.
        let (answer, answered) = mpsc::channel();
        self.signals.send(Signal::Shift {
            ms,
            relative,
            answer,
        });
        answered.recv().unwrap_or_else(|_| Echo {
            text: ": lyrics offset · falhou".to_owned(),
            level: Level::Error,
        })
    }
}

impl Drop for Lyrics {
    fn drop(&mut self) {
        self.signals.send(Signal::Stop);
    }
}

/// What the thread owns.
struct Reader {
    library: Arc<Library>,
    offsets: Offsets,
    signals: Signals,
    news: Box<Listener>,
    /// What the last event said.
    state: LyricsState,
}

impl Reader {
    fn work(&mut self, inbox: &Receiver<Signal>) {
        for signal in inbox {
            if matches!(signal, Signal::Stop) {
                return;
            }
            // A bug must not be the end of the thread.
            if catch_unwind(AssertUnwindSafe(|| self.handle(signal))).is_err() {
                tracing::error!("the lyrics failed");
            }
        }
    }

    fn handle(&mut self, signal: Signal) {
        match signal {
            Signal::Track(id, number) => {
                // Skipping many tracks, only the last one is read.
                let is_last = number == self.signals.last.load(Ordering::Relaxed);
                if is_last && id != self.state.recording_id {
                    self.read(id);
                }
            }
            Signal::Changed => {
                // Before reading: what changes meanwhile is another signal.
                self.signals.changed.store(false, Ordering::Relaxed);
                self.read(self.state.recording_id.clone());
            }
            Signal::Renamed(ids) => {
                if let Err(error) = self.offsets.rename(&ids) {
                    tracing::error!(%error, "could not write the offsets of the lyrics");
                }
                self.read(self.state.recording_id.clone());
            }
            Signal::Read(answer) => {
                self.read(self.state.recording_id.clone());
                let _ = answer.send(());
            }
            Signal::Shift {
                ms,
                relative,
                answer,
            } => {
                let _ = answer.send(self.shift(ms, relative));
            }
            // It ended the loop.
            Signal::Stop => {}
        }
    }

    fn read(&mut self, recording_id: Option<String>) {
        let mut state = LyricsState::default();
        if let Some(id) = &recording_id {
            // One that has left the library has no files.
            let paths = self.library.paths(id).unwrap_or_default();
            let lrc = paths.iter().find_map(|path| file::read_lrc(path));
            let track = paths.first();
            let tags = || track.map(|path| file::read_tags(path)).unwrap_or_default();
            if let Some((source, lyrics)) = tags::choose(lrc.as_deref(), tags) {
                state.source = Some(source);
                state.source_offset_ms = lyrics.offset_ms;
                state.lines = lyrics.lines;
            }
            let name = track.and_then(|path| file::lrc_name(path));
            state.file = name.map(|name| name.to_string_lossy().into_owned());
            state.offset_ms = self.offsets.get(id);
        }
        state.recording_id = recording_id;
        self.tell(state);
    }

    fn tell(&mut self, state: LyricsState) {
        if state != self.state {
            self.state = state;
            (self.news)(News::Lyrics(self.state.clone()));
        }
    }

    /// With the echoes of ishell-android.
    fn shift(&mut self, ms: i64, relative: bool) -> Echo {
        let typed = if relative {
            signed_ms(ms)
        } else {
            ms.to_string()
        };
        let typed = format!(": lyrics offset {typed}");
        let Some(id) = self.state.recording_id.clone() else {
            return unsynced(&typed);
        };
        if !self.state.is_synced() {
            return unsynced(&typed);
        }
        let from = if relative { self.state.offset_ms } else { 0 };
        let to = from.saturating_add(ms);
        let to = to.clamp(-MAX_OFFSET_MS, MAX_OFFSET_MS);
        let written = self.offsets.set(&id, to);
        self.tell(LyricsState {
            offset_ms: to,
            ..self.state.clone()
        });
        let mut echo = Echo {
            text: typed,
            level: Level::Info,
        };
        if relative || to != ms {
            echo.text += &format!(" → {} ms", signed_ms(to));
        }
        if let Err(error) = written {
            tracing::error!(%error, "could not write the offsets of the lyrics");
            echo.text += " · só até o ishelld encerrar: não deu para gravar";
            echo.level = Level::Warn;
        }
        echo
    }
}

fn unsynced(typed: &str) -> Echo {
    Echo {
        text: format!("{typed} · sem letra sincronizada"),
        level: Level::Warn,
    }
}
