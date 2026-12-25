// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The listening history, in the database of `ishell-core`, with the rules of
//! ishell-android.
//!
//! The player says what was heard, and a thread of its own records it, so that the music
//! never waits for the disk. What is heard now is in a file too: if the daemon dies, the
//! next one records it.

mod checkpoint;
#[cfg(test)]
mod tests;
pub(crate) mod tracker;

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use ishell_core::history::{
    EndReason, HistoryError, ListeningHistory, PlayRecord, PlayRow, TimeRange,
};
use ishell_proto::error::IshellError;
use ishell_proto::event::{Echo, HistoryState, Level};
use ishell_proto::history::{Play, PlayEnd, RecentTrack, RecentTracks, TrackPlays};
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject};
use ishell_proto::library::Page;

use crate::library::Library;
use crate::{Listener, News, config};

/// How many plays are read at first to find the last tracks. The same one may be there many
/// times.
const RECENT: u32 = 1_000;

/// `Display` is the text for the echo line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Database(String),
    CannotClear,
    Thread(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(detail) => IshellError::Database(detail.clone()).fmt(f),
            Self::CannotClear => f.write_str(": history clear · falhou"),
            Self::Thread(reason) => write!(f, "não deu para criar uma thread: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<HistoryError> for Error {
    fn from(error: HistoryError) -> Self {
        Self::Database(match error {
            HistoryError::Database(detail) => detail,
            other => other.to_string(),
        })
    }
}

impl From<Error> for ErrorObject {
    fn from(error: Error) -> Self {
        Self::new(ErrorCode::FAILED, error.to_string())
    }
}

/// Tells the history what happened elsewhere. It never waits, so any thread may do it.
#[derive(Clone)]
pub struct Signals {
    sender: Sender<Signal>,
    /// `history` in the config, as it is when a play ends.
    enabled: Arc<AtomicBool>,
}

enum Signal {
    /// Something played, and is over. `None` with the history off.
    Heard(Option<PlayRecord>),
    /// What is playing, so far.
    Hearing(PlayRecord),
    /// The tracks may be others.
    LibraryChanged,
    /// Plays went to another track.
    Relinked,
    Clear(Sender<Result<u32, Error>>),
    /// Answers when everything before it is done.
    Settle(Sender<()>),
    Stop,
}

/// Where the signals wait for the history to exist.
pub struct Inbox {
    signals: Signals,
    inbox: Receiver<Signal>,
}

/// Made before the player and the library, as those of the queue.
pub fn signals() -> (Signals, Inbox) {
    let (sender, inbox) = mpsc::channel();
    let signals = Signals {
        sender,
        enabled: Arc::new(AtomicBool::new(true)),
    };
    (signals.clone(), Inbox { signals, inbox })
}

impl Signals {
    /// To be called with the news of everyone.
    pub fn hear(&self, news: &News) {
        self.send(match news {
            News::Heard(play) => Signal::Heard(self.enabled().then(|| play.clone())),
            News::Hearing(play) if self.enabled() => Signal::Hearing(play.clone()),
            News::Library(_) => Signal::LibraryChanged,
            News::Config(config) => {
                let off = config.values.get("history").is_some_and(|on| on == "off");
                self.enabled.store(!off, Ordering::Relaxed);
                return;
            }
            _ => return,
        });
    }

    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    fn send(&self, signal: Signal) {
        // It fails when the history has stopped.
        let _ = self.sender.send(signal);
    }
}

pub struct History {
    store: ListeningHistory,
    signals: Signals,
    /// Closed when the thread ends.
    ended: Mutex<Receiver<()>>,
}

impl History {
    /// Records what the last daemon left, if it died. `file` is `play-checkpoint.txt`, in a
    /// directory that exists. The config has to be open already.
    pub fn open(
        inbox: Inbox,
        library: &Library,
        file: PathBuf,
        news: impl Fn(News) + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let Inbox { signals, inbox } = inbox;
        let mut recorder = Recorder {
            store: library.history(),
            file,
            news: Box::new(news),
            told: None,
        };
        recorder.recover(signals.enabled());
        recorder.tell(true)?;
        let (alive, ended) = mpsc::channel();
        thread::Builder::new()
            .name("history".to_owned())
            .spawn(move || {
                recorder.work(&inbox);
                drop(alive);
            })
            .map_err(|error| Error::Thread(error.to_string()))?;
        Ok(Self {
            store: library.history(),
            signals,
            ended: Mutex::new(ended),
        })
    }

    /// Records what is left, and stops, waiting up to `patience`. To be called after the
    /// player stops, since that is when it says what was heard.
    pub fn stop(&self, patience: Duration) {
        self.signals.send(Signal::Stop);
        let ended = self.ended.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = ended.recv_timeout(patience);
    }

    /// Tells everyone to read it again, after a relink.
    pub fn relinked(&self) {
        self.signals.send(Signal::Relinked);
    }

    /// Waits for what was already heard to be recorded.
    pub(crate) fn settle(&self) {
        let (answer, answered) = mpsc::channel();
        self.signals.send(Signal::Settle(answer));
        // It fails when the history has stopped.
        let _ = answered.recv();
    }

    /// The plays of a track that count.
    pub fn track(&self, recording_id: &str) -> Result<TrackPlays, Error> {
        let stats = self.store.recording_stats(recording_id)?;
        Ok(TrackPlays {
            plays: stats.play_count,
            last_played_at_ms: stats.last_played_at.map(unsigned),
        })
    }

    /// The last tracks with a play that counts, each one once. The ones that left the
    /// library are not there, since they can't play again.
    pub fn recent(&self, limit: Option<u32>) -> Result<RecentTracks, Error> {
        let limit = limit.unwrap_or(Page::DEFAULT_LIMIT).min(Page::MAX_LIMIT) as usize;
        let mut asked = RECENT;
        loop {
            let rows = self.store.recent_plays(asked)?;
            let every = rows.len() < asked as usize;
            let tracks = last_tracks(rows, limit);
            if every || tracks.len() == limit {
                return Ok(RecentTracks { tracks });
            }
            asked = asked.saturating_mul(8);
        }
    }

    /// Deletes everything, the plays that don't count too. What is playing is recorded when
    /// it ends, as always. Answers how many were deleted.
    pub fn clear(&self) -> Result<u32, Error> {
        // In the line of the others, so that nothing heard before this comes in after it.
        let (answer, answered) = mpsc::channel();
        self.signals.send(Signal::Clear(answer));
        answered.recv().unwrap_or(Err(Error::CannotClear))
    }
}

impl Drop for History {
    fn drop(&mut self) {
        self.signals.send(Signal::Stop);
    }
}

fn last_tracks(rows: Vec<PlayRow>, limit: usize) -> Vec<RecentTrack> {
    let mut seen = HashSet::new();
    rows.into_iter()
        .filter(|row| row.counted)
        .filter_map(|row| {
            let recording_id = row.recording_id?;
            seen.insert(recording_id.clone()).then_some(RecentTrack {
                recording_id,
                title: row.title,
                artist: row.artist,
                album: row.album,
                duration_ms: Some(unsigned(row.track_ms)).filter(|ms| *ms > 0),
                played_at_ms: unsigned(row.started_at),
            })
        })
        .take(limit)
        .collect()
}

/// What the thread owns.
struct Recorder {
    store: ListeningHistory,
    file: PathBuf,
    news: Box<Listener>,
    /// What the last event said.
    told: Option<HistoryState>,
}

impl Recorder {
    fn work(&mut self, inbox: &Receiver<Signal>) {
        for signal in inbox {
            if matches!(signal, Signal::Stop) {
                return;
            }
            // A bug must not be the end of the thread.
            if catch_unwind(AssertUnwindSafe(|| self.handle(signal))).is_err() {
                tracing::error!("the history failed");
            }
        }
    }

    fn handle(&mut self, signal: Signal) {
        match signal {
            Signal::Heard(play) => {
                if let Some(play) = play {
                    self.record(play);
                }
                // Only now: a crash before this would lose the play, and `recover` knows if
                // it was recorded.
                self.forget();
            }
            Signal::Hearing(play) => {
                if let Err(error) = config::replace(&self.file, &checkpoint::write(&play)) {
                    tracing::error!(%error, "could not write the checkpoint");
                }
            }
            Signal::LibraryChanged => self.tell_or_log(false),
            Signal::Relinked => self.tell_or_log(true),
            Signal::Clear(answer) => {
                let deleted = self.store.delete_all_history().map_err(|error| {
                    tracing::error!(%error, "could not clear the history");
                    Error::CannotClear
                });
                if deleted.is_ok() {
                    self.tell_or_log(true);
                }
                let _ = answer.send(deleted);
            }
            Signal::Settle(answer) => {
                let _ = answer.send(());
            }
            // It ended the loop.
            Signal::Stop => {}
        }
    }

    /// What the last daemon was playing when it died. With the history off it is dropped.
    fn recover(&mut self, enabled: bool) {
        let play = match fs::read_to_string(&self.file) {
            Ok(text) => checkpoint::read(&text),
            Err(error) if error.kind() == ErrorKind::NotFound => return,
            Err(error) => {
                tracing::error!(%error, "could not read the checkpoint");
                None
            }
        };
        if let Some(play) = play.filter(|_| enabled) {
            let recorded = self
                .store
                .recent_plays(RECENT)
                .is_ok_and(|rows| rows.iter().any(|row| row.started_at == play.started_at));
            if !recorded {
                self.record(play);
            }
        }
        self.forget();
    }

    fn record(&mut self, play: PlayRecord) {
        match self.store.record_play(play) {
            Ok(_) => self.tell_or_log(true),
            // It left the library meanwhile.
            Err(HistoryError::UnknownRecording) => {
                tracing::info!("a play of a track that is not in the library was not recorded");
            }
            Err(error) => {
                tracing::error!(%error, "could not record a play");
                (self.news)(News::Echo(Echo {
                    text: ": history · falha ao gravar o play".to_owned(),
                    level: Level::Warn,
                }));
            }
        }
    }

    fn forget(&self) {
        match fs::remove_file(&self.file) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                tracing::error!(%error, "could not delete the checkpoint");
            }
            _ => {}
        }
    }

    /// Tells the state if it is another or, with `always`, even if it is the same.
    fn tell(&mut self, always: bool) -> Result<(), Error> {
        let state = HistoryState {
            plays: self.store.play_count(TimeRange::ALL)?,
            last: self.store.recent_plays(1)?.pop().map(play),
        };
        if always || self.told.as_ref() != Some(&state) {
            self.told = Some(state.clone());
            (self.news)(News::History(state));
        }
        Ok(())
    }

    fn tell_or_log(&mut self, always: bool) {
        if let Err(error) = self.tell(always) {
            tracing::error!(%error, "could not read the history");
        }
    }
}

fn play(row: PlayRow) -> Play {
    Play {
        recording_id: row.recording_id,
        title: row.title,
        artist: row.artist,
        album: row.album,
        started_at_ms: unsigned(row.started_at),
        ended_at_ms: unsigned(row.ended_at),
        played_ms: unsigned(row.played_ms),
        track_ms: unsigned(row.track_ms),
        end: match row.end_reason {
            EndReason::Completed => PlayEnd::Completed,
            EndReason::Skipped => PlayEnd::Skipped,
            EndReason::Stopped => PlayEnd::Stopped,
            EndReason::Error => PlayEnd::Error,
        },
        counted: row.counted,
    }
}

fn unsigned(number: i64) -> u64 {
    u64::try_from(number).unwrap_or(0)
}
