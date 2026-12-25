// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The queue, the playlists and what plays next, with the rules of ishell-android.
//!
//! The queue is the worktree of the playlists of `ishell-core`, so a restart keeps it. A
//! playlist that is checked out gets its changes by a commit; a loose queue belongs to
//! none, and is lost when another takes its place.
//!
//! One operation at a time: every one of them holds the same lock from start to end, the
//! wait for the player included. The player and the library never take it: they leave a
//! [`Signals`], and the thread of the queue does the rest.

mod error;
mod order;
mod saved;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fs;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ishell_core::playlist::{
    CommitRow, DiffLineKind, ItemRow, PlaylistError, PlaylistRef, PlaylistRow, PlaylistSource,
    PlaylistStore, SqlitePlaylistStore, Worktree,
};
use ishell_proto::command::parser::Direction;
use ishell_proto::error::IshellError;
use ishell_proto::event::{
    Changes, Echo, Job, JobState, Level, PlaylistHead, PlaylistState, QueueItem, QueueState,
    RemovedItem, Repeat,
};
use ishell_proto::playlist::{Change, Commit, Commits, Diff, DiffLine, Playlist, Playlists};
use serde::Serialize;

use crate::jobs::{JobList, Owner};
use crate::library::{self, Library};
use crate::player::{self, Player, Why};
use crate::{Listener, News, config};
pub use error::Error;
use order::{Order, Place, Step};
use saved::Saved;

/// What an operation did: the echo, and what it answers besides.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub echo: Echo,
    pub output: Option<Output>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Output {
    Commit(Commit),
    Commits(Commits),
    Diff(Diff),
}

/// Tells the queue what happened elsewhere. It never waits, so any thread may do it.
#[derive(Clone)]
pub struct Signals(Sender<Signal>);

enum Signal {
    /// The track played to the end.
    Ended,
    /// The tracks may be others.
    LibraryChanged,
    /// `autosave` may have changed.
    ConfigChanged,
    /// The autosave has another time to run at.
    Rescheduled,
    Stop,
}

/// Where the signals wait for the queue to exist.
pub struct Inbox {
    signals: Signals,
    inbox: Receiver<Signal>,
}

/// Made before the player and the library, which are what the queue needs to open.
pub fn signals() -> (Signals, Inbox) {
    let (sender, inbox) = mpsc::channel();
    let signals = Signals(sender);
    (signals.clone(), Inbox { signals, inbox })
}

impl Signals {
    /// To be called with the news of everyone, before they go to the clients.
    pub fn hear(&self, news: &News) {
        let signal = match news {
            News::Ended => Signal::Ended,
            News::Library(_) => Signal::LibraryChanged,
            News::Config(_) => Signal::ConfigChanged,
            _ => return,
        };
        // It fails when the queue has stopped.
        let _ = self.0.send(signal);
    }
}

pub struct Queue {
    shared: Arc<Shared>,
    /// Closed when the thread ends.
    ended: Mutex<Receiver<()>>,
}

/// How long the changes to a playlist wait. `None`: they are not saved by themselves.
type Autosave = dyn Fn() -> Option<Duration> + Send + Sync;

struct Shared {
    store: SqlitePlaylistStore,
    library: Arc<Library>,
    player: Arc<Player>,
    autosave: Box<Autosave>,
    jobs: Arc<JobList>,
    news: Arc<Listener>,
    signals: Signals,
    file: PathBuf,
    state: Mutex<State>,
}

struct State {
    /// How many times the queue was told. It is the revision of the topic `queue`, since
    /// nobody else tells it.
    rev: u64,
    told_queue: Option<QueueState>,
    told_playlist: Option<PlaylistState>,
    /// What the playlist had when it was last saved. `None` for a loose queue, and until
    /// it is needed after a start with changes.
    base: Option<Vec<ItemRow>>,
    place: Place,
    /// The player has had a track since this started.
    loaded: bool,
    order: Order,
    saved: Saved,
    /// What is in the file.
    written: String,
    pending: Option<Pending>,
}

/// An autosave that waits. A burst of changes is only one.
struct Pending {
    number: u32,
    at: Instant,
}

/// What `:co` and `playlist/diff` take.
enum Target {
    Playlist(PlaylistRow),
    Commit {
        row: CommitRow,
        /// The id of the one it is of.
        playlist: String,
    },
}

impl Queue {
    /// `file` is `state.toml`, in a directory that exists.
    pub fn open(
        inbox: Inbox,
        library: Arc<Library>,
        player: Arc<Player>,
        autosave: impl Fn() -> Option<Duration> + Send + Sync + 'static,
        file: PathBuf,
        news: impl Fn(News) + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let store = library.playlists();
        let worktree = store.worktree()?;
        let written = fs::read_to_string(&file).unwrap_or_default();
        let known = Saved::read(&written).filter(|_| !written.is_empty());
        let saved = known.unwrap_or_else(|| Saved {
            // Not known without the file. Better to ask than to lose it, unless it is
            // still the same as a commit.
            edited: worktree.checked_out.is_none() && worktree.dirty,
            ..Saved::default()
        });
        player.set_volume(saved.volume.into(), false)?;
        player.set_modes(saved.repeat, saved.shuffle, None)?;
        let Inbox { signals, inbox } = inbox;
        let shared = Arc::new(Shared {
            store,
            jobs: library.jobs(),
            library,
            player,
            autosave: Box::new(autosave),
            news: Arc::new(news),
            signals,
            file,
            state: Mutex::new(State {
                rev: 0,
                told_queue: None,
                told_playlist: None,
                base: None,
                place: Place::default(),
                loaded: false,
                order: Order::default(),
                saved,
                written,
                pending: None,
            }),
        });
        {
            let mut state = shared.state();
            let ids = ids(&worktree);
            if state.saved.shuffle {
                let current = state.saved.item.clone();
                let random = &mut random();
                state.order.shuffle(&ids, current.as_deref(), random);
            }
            if let Some(item) = state.saved.item.clone().filter(|id| ids.contains(id)) {
                state.place = Place::at(&item, state.order.of(&ids));
            }
            shared.settle(&mut state, &worktree);
            shared.schedule(&mut state, &worktree);
        }
        let (alive, ended) = mpsc::channel();
        let worker = Arc::clone(&shared);
        thread::Builder::new()
            .name("queue".to_owned())
            .spawn(move || {
                worker.work(&inbox);
                drop(alive);
            })
            .map_err(|error| library::Error::Thread(error.to_string()))?;
        Ok(Self {
            shared,
            ended: Mutex::new(ended),
        })
    }

    /// Saves what the autosave had left to save, and stops, waiting up to `patience`.
    pub fn stop(&self, patience: Duration) {
        let _ = self.shared.signals.0.send(Signal::Stop);
        let ended = self.ended.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = ended.recv_timeout(patience);
    }

    /// Reads the queue again, after a change made in the library.
    pub fn refresh(&self) -> Result<(), Error> {
        self.shared.refresh()
    }

    /// Reads something with no operation halfway: it waits for the one that is running, and the
    /// next one waits for it. `read` must not call the queue.
    pub fn at_rest<T>(&self, read: impl FnOnce() -> T) -> T {
        let _state = self.shared.state();
        read()
    }

    /// Does `work`, which puts another queue in the database, with the music stopped and nobody
    /// changing this one. What the new one has is ready, and waits for `:play`.
    pub(crate) fn replace<E>(&self, work: impl FnOnce() -> Result<(), E>) -> Result<(), Error>
    where
        Error: From<E>,
    {
        let shared = &self.shared;
        let mut state = shared.state();
        let state = &mut *state;
        shared.player.unload()?;
        work()?;
        // What was waiting to be saved is of the playlist that left.
        if state.pending.take().is_some() {
            shared.jobs.show(Owner::Autosave, Vec::new());
        }
        let worktree = shared.store.worktree()?;
        state.base = None;
        state.saved.commit = None;
        state.saved.edited = worktree.checked_out.is_none() && worktree.dirty;
        shared.start_over(state, &worktree);
        shared.settle(state, &worktree);
        shared.schedule(state, &worktree);
        Ok(())
    }

    /// Goes on from where it is or, with nothing loaded, starts the queue.
    pub fn play(&self) -> Result<Done, Error> {
        let mut state = self.shared.state();
        self.shared.resume(&mut state)?;
        Ok(info(": play"))
    }

    pub fn toggle(&self) -> Result<Done, Error> {
        let mut state = self.shared.state();
        if self.shared.player.is_playing() {
            self.shared.player.pause()?;
            return Ok(info(": pause"));
        }
        self.shared.resume(&mut state)?;
        Ok(info(": play"))
    }

    pub fn play_item(&self, id: &str, rev: u64) -> Result<Done, Error> {
        let mut state = self.shared.state();
        state.check(Some(rev))?;
        let worktree = self.shared.store.worktree()?;
        let item = find(&worktree, id).ok_or(IshellError::UnknownItem)?;
        self.shared.load(&mut state, &worktree, item, Why::Pick)?;
        self.shared.player.play()?;
        Ok(info(format!(": play {}", item.title)))
    }

    /// Puts tracks of the library in the place of the queue, which stays loose, and plays
    /// them from `start`. Refused when it would lose something, unless `force`.
    pub fn play_tracks(
        &self,
        recording_ids: &[String],
        start: u32,
        force: bool,
    ) -> Result<Done, Error> {
        let mut state = self.shared.state();
        let store = &self.shared.store;
        let last = recording_ids.len().checked_sub(1);
        let start = (start as usize).min(last.ok_or(IshellError::UnknownTrack)?);
        // Before anything changes: the queue is emptied first.
        for id in recording_ids {
            self.shared.library.track(id)?;
        }
        if (self.shared.autosave)().is_some() {
            self.shared.save_playlist(&mut state)?;
        }
        let before = store.worktree()?;
        match before.checked_out {
            _ if force => {}
            Some(_) if before.dirty => return Err(IshellError::UnsavedChanges.into()),
            None if state.saved.edited => return Err(IshellError::UnsavedQueue.into()),
            _ => {}
        }
        store.detach()?;
        // In two steps: to replace one with the other, the core compares every item of
        // both, and a whole library has too many.
        store.worktree_replace(Vec::new())?;
        store.worktree_insert(None, recording_ids.to_vec())?;
        state.saved.edited = false;
        state.saved.commit = None;
        let worktree = store.worktree()?;
        state.place = Place::default();
        if state.saved.shuffle {
            let first = worktree.items.get(start);
            let first = first.map(|item| item.item_id.as_str());
            let ids = ids(&worktree);
            state.order.shuffle(&ids, first, &mut random());
        }
        let played = self.shared.play_from(&mut state, &worktree, start);
        self.shared.settle(&mut state, &worktree);
        self.shared.schedule(&mut state, &worktree);
        Ok(info(format!(": play {}", played?)))
    }

    /// At the end of the queue there is nothing to go to, and nothing changes.
    pub fn next(&self) -> Result<Done, Error> {
        self.step(Step::Next)?;
        Ok(info(": next"))
    }

    pub fn previous(&self) -> Result<Done, Error> {
        self.step(Step::Previous)?;
        Ok(info(": prev"))
    }

    fn step(&self, step: Step) -> Result<(), Error> {
        let mut state = self.shared.state();
        let playing = self.shared.player.is_playing();
        // Repeating one track doesn't hold whoever wants another.
        let wrap = state.saved.repeat == Repeat::All;
        self.shared.step(&mut state, step, wrap, playing)?;
        Ok(())
    }

    /// Off, all, one.
    pub fn cycle_repeat(&self) -> Result<Done, Error> {
        let mut state = self.shared.state();
        let (repeat, name) = match state.saved.repeat {
            Repeat::Off => (Repeat::All, "all"),
            Repeat::All => (Repeat::One, "one"),
            Repeat::One => (Repeat::Off, "off"),
        };
        let worktree = self.shared.store.worktree()?;
        let next = next(&worktree, &state.place, &state.order, repeat);
        let shuffle = state.saved.shuffle;
        self.shared.player.set_modes(repeat, shuffle, next)?;
        state.saved.repeat = repeat;
        self.shared.save(&mut state);
        Ok(info(format!(": repeat {name}")))
    }

    /// The queue stays in its order: only what plays next changes.
    pub fn toggle_shuffle(&self) -> Result<Done, Error> {
        let mut state = self.shared.state();
        let state = &mut *state;
        let worktree = self.shared.store.worktree()?;
        let ids = ids(&worktree);
        let shuffle = !state.saved.shuffle;
        let mut order = state.order.clone();
        if shuffle {
            let current = state.place.current.as_deref();
            order.shuffle(&ids, current, &mut random());
        } else {
            order.straighten();
        }
        let repeat = state.saved.repeat;
        let next = next(&worktree, &state.place, &order, repeat);
        self.shared.player.set_modes(repeat, shuffle, next)?;
        state.saved.shuffle = shuffle;
        state.order = order;
        self.shared.settle(state, &worktree);
        let name = if shuffle { "on" } else { "off" };
        Ok(info(format!(": shuffle {name}")))
    }

    /// From 0 to 100. A restart keeps it.
    pub fn set_volume(&self, percent: i16, relative: bool) -> Result<Done, Error> {
        let mut state = self.shared.state();
        let volume = self.shared.player.set_volume(percent, relative)?;
        state.saved.volume = volume;
        self.shared.save(&mut state);
        Ok(info(format!(": vol {volume}")))
    }

    /// Adds tracks of the library to the end.
    pub fn add(&self, recording_ids: &[String], rev: Option<u64>) -> Result<Done, Error> {
        let mut state = self.shared.state();
        state.check(rev)?;
        self.shared.add(&mut state, recording_ids)
    }

    /// If it is playing, it goes on to its end, and then comes what was after it.
    pub fn remove(&self, id: &str, rev: u64) -> Result<Done, Error> {
        let mut state = self.shared.state();
        state.check(Some(rev))?;
        self.shared.edit(&mut state, |store, _| {
            store.worktree_remove(id)?;
            Ok(())
        })?;
        Ok(info(": rm"))
    }

    /// At the edge it stays where it is.
    pub fn shift(&self, id: &str, rev: u64, direction: Direction) -> Result<Done, Error> {
        let mut state = self.shared.state();
        state.check(Some(rev))?;
        self.shared.edit(&mut state, |store, before| {
            let ids = ids(before);
            let at = ids.iter().position(|other| other == id);
            let at = at.ok_or(IshellError::UnknownItem)?;
            let after = match direction {
                Direction::Up if at == 0 => return Ok(()),
                Direction::Up => at.checked_sub(2).map(|at| ids[at].clone()),
                Direction::Down if at + 1 == ids.len() => return Ok(()),
                Direction::Down => Some(ids[at + 1].clone()),
            };
            store.worktree_move(id, after)?;
            Ok(())
        })?;
        Ok(info(match direction {
            Direction::Up => ": mv up",
            Direction::Down => ": mv down",
        }))
    }

    /// Empties the queue. The playlist stays checked out, and what plays goes on to its
    /// end.
    pub fn clear(&self) -> Result<Done, Error> {
        let mut state = self.shared.state();
        self.shared.edit(&mut state, |store, _| {
            store.worktree_replace(Vec::new())?;
            Ok(())
        })?;
        Ok(info(": queue clear"))
    }

    /// `target` is `queue` or a playlist. One that is not checked out gets a commit of its
    /// own, and the queue stays as it is.
    pub fn add_to(
        &self,
        target: &str,
        recording_ids: &[String],
        rev: Option<u64>,
    ) -> Result<Done, Error> {
        let mut state = self.shared.state();
        state.check(rev)?;
        if target == "queue" {
            return self.shared.add(&mut state, recording_ids);
        }
        let playlist = self
            .shared
            .playlist(target)?
            .ok_or_else(|| Error::TargetNotFound(target.to_owned()))?;
        let current = self.shared.store.worktree()?.checked_out;
        if current.is_some_and(|current| current.id == playlist.id) {
            return self.shared.add(&mut state, recording_ids);
        }
        let ids = recording_ids.to_vec();
        let row = self.shared.store.append_to_playlist(&playlist.id, ids)?;
        Ok(Done {
            echo: echo(format!(": add-to {target}"), Level::Ok),
            output: Some(Output::Commit(commit(row))),
        })
    }

    /// Makes a commit of the changes to the playlist. Without a message, it is `+N -M`.
    pub fn write(&self, message: Option<&str>) -> Result<Done, Error> {
        let mut state = self.shared.state();
        let row = self.shared.store.commit(message.unwrap_or_default())?;
        let worktree = self.shared.store.worktree()?;
        self.shared.settle(&mut state, &worktree);
        self.shared.schedule(&mut state, &worktree);
        Ok(Done {
            output: Some(Output::Commit(commit(row))),
            ..info(": w")
        })
    }

    /// Saves the queue in a new playlist, which stays checked out.
    pub fn branch(&self, name: &str) -> Result<Done, Error> {
        let mut state = self.shared.state();
        let source = PlaylistSource::Worktree;
        let row = self.shared.store.create_playlist(name, source)?;
        state.saved.edited = false;
        state.saved.commit = None;
        let worktree = self.shared.store.worktree()?;
        self.shared.settle(&mut state, &worktree);
        self.shared.schedule(&mut state, &worktree);
        Ok(info(format!(": branch {}", row.name)))
    }

    /// A playlist with no tracks. The queue is not touched.
    pub fn create_empty(&self, name: &str) -> Result<Done, Error> {
        let _state = self.shared.state();
        let source = PlaylistSource::Empty;
        let row = self.shared.store.create_playlist(name, source)?;
        let text = format!("playlist {} criada vazia", row.name);
        let echo = echo(text, Level::Ok);
        Ok(Done { echo, output: None })
    }

    /// Puts a playlist in the queue or, by the short hash, a commit of the current one.
    /// Refused when it would lose something, unless `force`.
    pub fn checkout(&self, target: &str, force: bool) -> Result<Done, Error> {
        let mut state = self.shared.state();
        let store = &self.shared.store;
        let current = store.worktree()?.checked_out;
        let target = self.shared.target(target, current.as_ref())?;

        if (self.shared.autosave)().is_some() {
            self.shared.save_playlist(&mut state)?;
        }
        let (label, commit) = match target {
            Target::Playlist(playlist) => {
                // To the core, a loose queue has changes even if nobody made them.
                let unedited = current.is_none() && !state.saved.edited;
                match store.checkout(&playlist.id, force || unedited) {
                    // `:w` can't save it.
                    Err(PlaylistError::DirtyWorktree) if current.is_none() => {
                        return Err(IshellError::UnsavedQueue.into());
                    }
                    outcome => outcome?,
                }
                (playlist.name, None)
            }
            Target::Commit { row, playlist } => {
                if force {
                    // The core has no force for a commit.
                    store.checkout(&playlist, true)?;
                }
                store.checkout_commit(&row.id)?;
                (row.short.clone(), Some(row.short))
            }
        };
        state.saved.edited = false;
        state.saved.commit = commit;
        let worktree = store.worktree()?;
        self.shared.start_over(&mut state, &worktree);
        self.shared.settle(&mut state, &worktree);
        self.shared.schedule(&mut state, &worktree);
        Ok(info(format!(": co {label}")))
    }

    /// The commits of the current playlist, the last one first. A loose queue has none.
    pub fn log(&self) -> Result<Done, Error> {
        Ok(Done {
            output: Some(Output::Commits(self.commits()?)),
            ..info(": log")
        })
    }

    /// What `:log` answers.
    pub fn commits(&self) -> Result<Commits, Error> {
        let _state = self.shared.state();
        let commits = match self.shared.store.worktree()?.checked_out {
            Some(playlist) => self.shared.store.log(&playlist.id)?,
            None => Vec::new(),
        };
        let commits = commits.into_iter().map(commit).collect();
        Ok(Commits { commits })
    }

    /// What another playlist has that the current one, as it was last saved, doesn't.
    pub fn diff(&self, name: &str) -> Result<Done, Error> {
        let _state = self.shared.state();
        let other = self
            .shared
            .playlist(name)?
            .ok_or(IshellError::UnknownPlaylist)?;
        let current = self.shared.store.worktree()?.checked_out;
        let diff = self
            .shared
            .compare(current.as_ref(), PlaylistRef::Head(other.id))?;
        Ok(Done {
            output: Some(Output::Diff(diff)),
            ..info(format!(": diff {name}"))
        })
    }

    /// The same as [`Queue::diff`], with anything that [`Queue::checkout`] takes.
    pub fn compare(&self, target: &str) -> Result<Diff, Error> {
        let _state = self.shared.state();
        let current = self.shared.store.worktree()?.checked_out;
        let other = match self.shared.target(target, current.as_ref())? {
            Target::Playlist(playlist) => PlaylistRef::Head(playlist.id),
            Target::Commit { row, .. } => PlaylistRef::Commit(row.id),
        };
        self.shared.compare(current.as_ref(), other)
    }

    /// Of the playlist that is checked out.
    pub fn rename(&self, name: &str) -> Result<Done, Error> {
        let mut state = self.shared.state();
        let current = self.shared.checked_out()?;
        self.shared.store.rename_playlist(&current.id, name)?;
        let worktree = self.shared.store.worktree()?;
        self.shared.settle(&mut state, &worktree);
        Ok(info(format!(": rename {name}")))
    }

    /// A copy of the last commit of the playlist that is checked out. The queue stays with
    /// the original.
    pub fn duplicate(&self, name: &str) -> Result<Done, Error> {
        let _state = self.shared.state();
        let store = &self.shared.store;
        let commits = store.log(&self.shared.checked_out()?.id)?;
        let head = commits.into_iter().next();
        let head = head.ok_or(IshellError::UnknownPlaylist)?.id;
        let row = store.create_playlist(name, PlaylistSource::Commit(head))?;
        Ok(info(format!(": dup {}", row.name)))
    }

    /// The queue of the playlist that is checked out goes on, loose.
    pub fn delete(&self, name: &str) -> Result<Done, Error> {
        let mut state = self.shared.state();
        let playlist = self
            .shared
            .playlist(name)?
            .ok_or_else(|| Error::PlaylistNotFound(name.to_owned()))?;
        let before = self.shared.store.worktree()?;
        self.shared.store.delete_playlist(&playlist.id)?;
        if before.checked_out.is_some_and(|row| row.id == playlist.id) {
            state.saved.edited = before.dirty;
        }
        let worktree = self.shared.store.worktree()?;
        self.shared.settle(&mut state, &worktree);
        self.shared.schedule(&mut state, &worktree);
        Ok(info(format!(": delete! {name}")))
    }

    pub fn playlists(&self) -> Result<Playlists, Error> {
        let _state = self.shared.state();
        let current = self.shared.store.worktree()?.checked_out;
        let current = current.map(|row| row.id);
        let rows = self.shared.store.playlists()?.into_iter();
        let playlists = rows.map(|row| Playlist {
            checked_out: current.as_ref() == Some(&row.id),
            id: row.id,
            name: row.name,
            tracks: row.track_count,
            head: row.head_short,
            updated_at_ms: unsigned(row.updated_at),
        });
        Ok(Playlists {
            playlists: playlists.collect(),
        })
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        let _ = self.shared.signals.0.send(Signal::Stop);
    }
}

impl State {
    fn check(&self, rev: Option<u64>) -> Result<(), Error> {
        match rev {
            Some(rev) if rev != self.rev => Err(Error::Stale(self.rev)),
            _ => Ok(()),
        }
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        // Everything that matters is in the database, which has its transactions.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn playlist(&self, name: &str) -> Result<Option<PlaylistRow>, Error> {
        let playlists = self.store.playlists()?;
        Ok(playlists.into_iter().find(|row| row.name == name))
    }

    /// The playlist with this name or, by the short hash, a commit of the current one.
    fn target(&self, name: &str, current: Option<&PlaylistRow>) -> Result<Target, Error> {
        if let Some(playlist) = self.playlist(name)? {
            return Ok(Target::Playlist(playlist));
        }
        if let Some(current) = current {
            let mut commits = self.store.log(&current.id)?.into_iter();
            if let Some(row) = commits.find(|row| row.short.starts_with(name)) {
                let playlist = current.id.clone();
                return Ok(Target::Commit { row, playlist });
            }
        }
        Err(Error::TargetNotFound(name.to_owned()))
    }

    fn compare(&self, current: Option<&PlaylistRow>, other: PlaylistRef) -> Result<Diff, Error> {
        let from = match current {
            Some(current) => PlaylistRef::Head(current.id.clone()),
            None => PlaylistRef::Worktree,
        };
        let diff = self.store.diff(from, other)?;
        let lines = diff.lines.into_iter().map(|line| DiffLine {
            kind: match line.kind {
                DiffLineKind::Added => Change::Added,
                DiffLineKind::Removed => Change::Removed,
                DiffLineKind::Moved => Change::Moved,
            },
            title: line.item.title,
            artist: line.item.artist,
        });
        Ok(Diff {
            lines: lines.collect(),
            unchanged: diff.unchanged,
        })
    }

    /// What the playlist has now and didn't have when it was last saved, and the opposite.
    fn changes(&self, state: &mut State, worktree: &Worktree) -> Changes {
        let Some(playlist) = &worktree.checked_out else {
            state.base = None;
            return Changes::default();
        };
        if !worktree.dirty {
            state.base = Some(worktree.items.clone());
            return Changes::default();
        }
        let base = state.base.get_or_insert_with(|| {
            // It started with changes. The core says which, but not where the removed ones
            // were: they go to the end.
            let from = PlaylistRef::Head(playlist.id.clone());
            let diff = self.store.diff(from, PlaylistRef::Worktree);
            let lines = diff.map(|diff| diff.lines).unwrap_or_default();
            let of = |kind| lines.iter().filter(move |line| line.kind == kind);
            let added: HashSet<_> = of(DiffLineKind::Added)
                .map(|line| line.item.item_id.as_str())
                .collect();
            let mut base = worktree.items.clone();
            base.retain(|item| !added.contains(item.item_id.as_str()));
            base.extend(of(DiffLineKind::Removed).map(|line| line.item.clone()));
            base
        });
        changes(base, &worktree.items)
    }

    fn checked_out(&self) -> Result<PlaylistRow, Error> {
        let current = self.store.worktree()?.checked_out;
        Ok(current.ok_or(IshellError::NoPlaylist)?)
    }

    /// Changes the items, and notes whether that is something to lose.
    fn edit(
        &self,
        state: &mut State,
        change: impl FnOnce(&SqlitePlaylistStore, &Worktree) -> Result<(), Error>,
    ) -> Result<Worktree, Error> {
        let before = self.store.worktree()?;
        change(&self.store, &before)?;
        let after = self.store.worktree()?;
        if ids(&before) != ids(&after) {
            state.saved.commit = None;
            // Nobody misses an empty queue.
            state.saved.edited = after.checked_out.is_none() && !after.items.is_empty();
        }
        self.settle(state, &after);
        self.schedule(state, &after);
        Ok(after)
    }

    fn add(&self, state: &mut State, recording_ids: &[String]) -> Result<Done, Error> {
        let after = self.edit(state, |store, before| {
            let last = before.items.last().map(|item| item.item_id.clone());
            store.worktree_insert(last, recording_ids.to_vec())?;
            Ok(())
        })?;
        Ok(info(match (recording_ids.len(), after.items.last()) {
            (1, Some(item)) => format!(": queue add {}", item.title),
            (count, _) => format!(": queue add {count} faixas"),
        }))
    }

    /// Tells and saves what is new, after any operation that may have changed something.
    fn settle(&self, state: &mut State, worktree: &Worktree) {
        let ids = ids(worktree);
        let current = state.place.current.as_deref();
        state.order.follow(&ids, current, &mut random());
        state.place.follow(state.order.of(&ids));
        let repeat = state.saved.repeat;
        let next = next(worktree, &state.place, &state.order, repeat);
        self.player.set_next(next);

        let queue = QueueState {
            items: worktree.items.iter().map(item).collect(),
            order: state.order.shuffled().to_vec(),
        };
        if state.told_queue.as_ref() != Some(&queue) {
            state.rev += 1;
            state.told_queue = Some(queue.clone());
            (self.news)(News::Queue(queue));
        }
        let playlist = PlaylistState {
            changes: self.changes(state, worktree),
            checked_out: worktree.checked_out.as_ref().map(|row| PlaylistHead {
                id: row.id.clone(),
                name: row.name.clone(),
                head: row.head_short.clone(),
            }),
            dirty: match worktree.checked_out {
                Some(_) => worktree.dirty,
                None => state.saved.edited,
            },
            commit: state.saved.commit.clone(),
        };
        if state.told_playlist.as_ref() != Some(&playlist) {
            state.told_playlist = Some(playlist.clone());
            let id = playlist.checked_out.as_ref().map(|row| row.id.clone());
            self.player.set_playlist(id);
            (self.news)(News::Playlist(playlist));
        }
        self.save(state);
    }

    fn save(&self, state: &mut State) {
        let current = state.place.current.clone();
        state.saved.item = current;
        let text = state.saved.write();
        if text == state.written {
            return;
        }
        match config::replace(&self.file, &text) {
            Ok(()) => state.written = text,
            // The queue itself is safe in the database.
            Err(error) => tracing::error!(%error, "could not write state.toml"),
        }
    }

    fn refresh(&self) -> Result<(), Error> {
        let mut state = self.state();
        let worktree = self.store.worktree()?;
        self.settle(&mut state, &worktree);
        Ok(())
    }
}

/// What plays.
impl Shared {
    /// Changes the track of the player, without playing it.
    fn load(
        &self,
        state: &mut State,
        worktree: &Worktree,
        row: &ItemRow,
        why: Why,
    ) -> Result<(), Error> {
        let recording = row.recording_id.as_deref();
        let recording = recording.ok_or(library::Error::TrackUnavailable)?;
        let (_, path) = self.library.file(recording)?;
        let place = Place::at(&row.item_id, state.order.of(&ids(worktree)));
        let next = next(worktree, &place, &state.order, state.saved.repeat);
        self.player.load(item(row), path, why, next)?;
        state.loaded = true;
        state.place = place;
        self.save(state);
        Ok(())
    }

    /// Loads the first of `candidates` that can play. The ones that are unavailable are
    /// skipped with nothing said, and the ones that are damaged with an echo.
    fn load_first(
        &self,
        state: &mut State,
        worktree: &Worktree,
        candidates: &[String],
        why: Why,
    ) -> Result<bool, Error> {
        for id in candidates {
            let Some(row) = find(worktree, id) else {
                continue;
            };
            match self.load(state, worktree, row, why) {
                Ok(()) => return Ok(true),
                Err(Error::Library(
                    library::Error::TrackUnavailable | library::Error::UnknownTrack,
                )) => {}
                Err(Error::Player(error @ player::Error::Track(..))) => {
                    self.echo(error.to_string(), Level::Error);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(false)
    }

    /// Plays this item or, if it can't, the first one after it that can. Answers its title.
    fn play_from(
        &self,
        state: &mut State,
        worktree: &Worktree,
        start: usize,
    ) -> Result<String, Error> {
        let first = worktree.items.get(start).ok_or(IshellError::UnknownItem)?;
        let ids = ids(worktree);
        let mut candidates = vec![first.item_id.clone()];
        let place = Place::at(&first.item_id, state.order.of(&ids));
        candidates.extend(place.step(state.order.of(&ids), Step::Next, false));
        if !self.load_first(state, worktree, &candidates, Why::Pick)? {
            // What played before is not in the queue any more.
            self.player.unload()?;
            return Err(library::Error::TrackUnavailable.into());
        }
        self.player.play()?;
        let current = state.place.current.as_deref();
        let playing = current.and_then(|id| find(worktree, id)).unwrap_or(first);
        Ok(playing.title.clone())
    }

    fn step(&self, state: &mut State, step: Step, wrap: bool, play: bool) -> Result<bool, Error> {
        let worktree = self.store.worktree()?;
        let ids = ids(&worktree);
        let candidates = state.place.step(state.order.of(&ids), step, wrap);
        let found = self.load_first(state, &worktree, &candidates, Why::Skip)?;
        if found && play {
            self.player.play()?;
        }
        Ok(found)
    }

    fn resume(&self, state: &mut State) -> Result<(), Error> {
        match self.player.play() {
            Err(player::Error::NothingLoaded) => {}
            outcome => return Ok(outcome?),
        }
        let worktree = self.store.worktree()?;
        let ids = ids(&worktree);
        let mut candidates: Vec<_> = state.place.current.iter().cloned().collect();
        candidates.extend(state.place.step(state.order.of(&ids), Step::Next, false));
        if self.load_first(state, &worktree, &candidates, Why::Replace)? {
            return Ok(self.player.play()?);
        }
        Err(if ids.is_empty() {
            player::Error::NothingLoaded.into()
        } else {
            library::Error::TrackUnavailable.into()
        })
    }

    /// Loads the track of the last time, unless someone was faster and chose one.
    fn restore(&self) -> Result<(), Error> {
        let mut state = self.state();
        let current = state.place.current.clone().filter(|_| !state.loaded);
        let worktree = self.store.worktree()?;
        if let Some(row) = current.and_then(|id| find(&worktree, &id)) {
            // Its disk may be out: `:play` tries again, and says so.
            if let Err(error) = self.load(&mut state, &worktree, row, Why::Replace) {
                tracing::debug!(%error, "the last track is not there");
            }
        }
        Ok(())
    }

    /// The queue is another: its first track is ready, and waits for `:play`.
    fn start_over(&self, state: &mut State, worktree: &Worktree) {
        let ids = ids(worktree);
        state.place = Place::default();
        if state.saved.shuffle {
            state.order.shuffle(&ids, None, &mut random());
        }
        let order = state.order.of(&ids).to_vec();
        let loaded = self.load_first(state, worktree, &order, Why::Replace);
        // The checkout is done, whatever the player says.
        let ready = match loaded {
            Ok(true) => Ok(()),
            Ok(false) => self.player.unload().map_err(Error::from),
            Err(error) => Err(error),
        };
        if let Err(error) = ready {
            self.echo(error.to_string(), Level::Error);
        }
    }

    /// The track that plays ended.
    fn go_on(&self) -> Result<(), Error> {
        let mut state = self.state();
        // Someone may have asked for something else meanwhile.
        if !self.player.take_ended()? {
            return Ok(());
        }
        if state.saved.repeat == Repeat::One {
            return Ok(self.player.play()?);
        }
        let wrap = state.saved.repeat == Repeat::All;
        self.step(&mut state, Step::Next, wrap, true)?;
        Ok(())
    }

    fn echo(&self, text: String, level: Level) {
        (self.news)(News::Echo(echo(text, level)));
    }
}

/// The thread of the queue, and the autosave.
impl Shared {
    fn work(&self, inbox: &Receiver<Signal>) {
        self.guard("restore", || self.restore());
        loop {
            let at = self.state().pending.as_ref().map(|pending| pending.at);
            let signal = match at {
                Some(at) => inbox.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match signal {
                Ok(Signal::Ended) => self.guard("next", || self.go_on()),
                Ok(Signal::LibraryChanged) => self.guard("refresh", || self.refresh()),
                Ok(Signal::ConfigChanged) => self.guard("autosave", || {
                    let mut state = self.state();
                    let worktree = self.store.worktree()?;
                    self.schedule(&mut state, &worktree);
                    Ok(())
                }),
                Ok(Signal::Rescheduled) => {}
                Err(RecvTimeoutError::Timeout) => self.guard("autosave", || {
                    let mut state = self.state();
                    // A change may have come while this waited for the lock.
                    let due = |pending: &Pending| pending.at <= Instant::now();
                    if state.pending.as_ref().is_some_and(due) {
                        self.save_playlist(&mut state)?;
                    }
                    Ok(())
                }),
                Ok(Signal::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    self.guard("autosave", || {
                        let mut state = self.state();
                        if state.pending.is_some() {
                            self.save_playlist(&mut state)?;
                        }
                        Ok(())
                    });
                    return;
                }
            }
        }
    }

    /// Nobody waits for the answer of what is done here, so an error is an echo. A bug must
    /// not be the end of the thread.
    fn guard(&self, what: &str, work: impl FnOnce() -> Result<(), Error>) {
        match catch_unwind(AssertUnwindSafe(work)) {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::error!(what, "the queue could not go on");
                self.echo(error.to_string(), Level::Error);
            }
            Err(_) => tracing::error!(what, "the queue failed"),
        }
    }

    /// Starts the wait of the autosave again, or forgets it when there is nothing to save.
    fn schedule(&self, state: &mut State, worktree: &Worktree) {
        let unsaved = worktree.checked_out.is_some() && worktree.dirty;
        let Some(wait) = (self.autosave)().filter(|_| unsaved) else {
            if state.pending.take().is_some() {
                self.jobs.show(Owner::Autosave, Vec::new());
            }
            return;
        };
        let at = Instant::now() + wait;
        if let Some(pending) = &mut state.pending {
            pending.at = at;
        } else {
            let number = self.jobs.next_number();
            state.pending = Some(Pending { number, at });
            self.show_autosave(number, JobState::Wait);
        }
        let _ = self.signals.0.send(Signal::Rescheduled);
    }

    fn show_autosave(&self, number: u32, state: JobState) {
        let job = Job {
            number,
            kind: "autosave".to_owned(),
            state,
            percent: None,
            killable: false,
        };
        self.jobs.show(Owner::Autosave, vec![job]);
    }

    /// Makes a commit of what the playlist has unsaved now, if anything.
    fn save_playlist(&self, state: &mut State) -> Result<(), Error> {
        let pending = state.pending.take();
        let worktree = self.store.worktree()?;
        let saved = if worktree.checked_out.is_some() && worktree.dirty {
            let number = pending.map_or_else(|| self.jobs.next_number(), |pending| pending.number);
            self.show_autosave(number, JobState::Run);
            let saved = self.store.commit("");
            if saved.is_ok() {
                self.show_autosave(number, JobState::Done);
            }
            saved.map(Some)
        } else {
            Ok(None)
        };
        self.jobs.show(Owner::Autosave, Vec::new());
        if saved?.is_some() {
            let worktree = self.store.worktree()?;
            self.settle(state, &worktree);
            self.echo(": w (auto)".to_owned(), Level::Info);
        }
        Ok(())
    }
}

fn echo(text: impl Into<String>, level: Level) -> Echo {
    let text = text.into();
    Echo { text, level }
}

fn info(text: impl Into<String>) -> Done {
    let echo = echo(text, Level::Info);
    Done { echo, output: None }
}

fn ids(worktree: &Worktree) -> Vec<String> {
    let ids = worktree.items.iter().map(|item| item.item_id.clone());
    ids.collect()
}

fn find<'a>(worktree: &'a Worktree, id: &str) -> Option<&'a ItemRow> {
    worktree.items.iter().find(|item| item.item_id == id)
}

/// What the queue has after the current item that can play, as far as the library knows. An
/// item that repeats is known to the player.
fn next(worktree: &Worktree, place: &Place, order: &Order, repeat: Repeat) -> Option<QueueItem> {
    let ids = ids(worktree);
    let candidates = place.step(order.of(&ids), Step::Next, repeat == Repeat::All);
    let mut rows = candidates.iter().filter_map(|id| find(worktree, id));
    rows.find(|row| row.available).map(item)
}

/// By the id of the items, so a new order is not a change.
fn changes(base: &[ItemRow], now: &[ItemRow]) -> Changes {
    let ids = |items: &[ItemRow]| -> HashSet<String> {
        items.iter().map(|item| item.item_id.clone()).collect()
    };
    let (before, after) = (ids(base), ids(now));
    let mut changes = Changes::default();
    for item in now {
        if !before.contains(&item.item_id) {
            changes.added.push(item.item_id.clone());
        }
    }
    let mut last = None;
    for item in base {
        if after.contains(&item.item_id) {
            last = Some(item.item_id.clone());
        } else {
            changes.removed.push(RemovedItem {
                item_id: item.item_id.clone(),
                title: item.title.clone(),
                artist: item.artist.clone(),
                after: last.clone(),
            });
        }
    }
    changes
}

fn item(row: &ItemRow) -> QueueItem {
    QueueItem {
        item_id: row.item_id.clone(),
        recording_id: row.recording_id.clone(),
        identity_id: row.identity_id.clone().filter(|_| !row.available),
        title: row.title.clone(),
        artist: row.artist.clone(),
        album: row.album.clone(),
        duration_ms: row.duration_ms.map(unsigned),
    }
}

fn commit(row: CommitRow) -> Commit {
    Commit {
        id: row.id,
        short: row.short,
        message: row.message,
        created_at_ms: unsigned(row.created_at),
        added: row.added,
        removed: row.removed,
    }
}

fn unsigned(number: i64) -> u64 {
    u64::try_from(number).unwrap_or(0)
}

/// Random enough to shuffle: what `HashMap` is seeded with.
fn random() -> impl FnMut(usize) -> usize {
    let seed = RandomState::new();
    let mut count = 0_u64;
    move |below| {
        count += 1;
        let mut hasher = seed.build_hasher();
        hasher.write_u64(count);
        (hasher.finish() % below as u64) as usize
    }
}
