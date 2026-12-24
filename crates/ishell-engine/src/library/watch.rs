// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tells when something changes in the folders of the library.
//!
//! Each folder is watched on its own, as the scan visits it: the recursive mode of
//! `notify` gives up at the first subfolder it can't read, such as `lost+found`.

use std::collections::HashSet;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use notify::event::{AccessKind, AccessMode, CreateKind, Event, EventKind, ModifyKind, RemoveKind};
use notify::{ErrorKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::rules::is_audio;
use crate::lyrics::is_lrc;

/// How long to wait for more changes: an album is copied one file at a time.
pub const QUIET: Duration = Duration::from_secs(2);

/// With changes that never stop, the wait ends after this many times [`QUIET`].
const MAX_QUIETS: u32 = 15;

pub struct Watch {
    watcher: RecommendedWatcher,
    watched: HashSet<PathBuf>,
    /// The folders of the scan that is running.
    visited: HashSet<PathBuf>,
    full: bool,
}

impl Watch {
    /// Every change that matters sends something to `changes`, and `lyrics` is called when
    /// it may be of a `.lrc`. It must not wait.
    pub fn new(changes: Sender<()>, lyrics: impl Fn() + Send + 'static) -> notify::Result<Self> {
        let watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            if event.as_ref().map_or(true, matters_to_lyrics) {
                lyrics();
            }
            // An error means that something may have been missed.
            if event.as_ref().map_or(true, matters) {
                // It only fails when the library is closing.
                let _ = changes.send(());
            }
        })?;
        Ok(Self {
            watcher,
            watched: HashSet::new(),
            visited: HashSet::new(),
            full: false,
        })
    }

    /// Watches a folder, not what is in its subfolders. Again if it was already: it may
    /// be a new one with the same name. `false` if the system watches no more folders,
    /// told only once.
    pub fn visit(&mut self, folder: &Path) -> bool {
        self.visited.insert(folder.to_owned());
        match self.watcher.watch(folder, RecursiveMode::NonRecursive) {
            Ok(()) => true,
            Err(error) if matches!(error.kind, ErrorKind::MaxFilesWatch) => {
                mem::replace(&mut self.full, true)
            }
            Err(error) => {
                tracing::debug!(kind = ?error.kind, "a folder can't be watched");
                true
            }
        }
    }

    /// A whole scan ended: what it did not visit is no longer in the library.
    pub fn forget_the_others(&mut self) {
        let visited = mem::take(&mut self.visited);
        for folder in self.watched.difference(&visited) {
            // A deleted one is no longer watched.
            let _ = self.watcher.unwatch(folder);
        }
        self.watched = visited;
    }
}

/// Whether a scan could find something new after this. Reading must never matter: the
/// scan itself reads.
fn matters(event: &Event) -> bool {
    changes(event, is_audio)
}

/// The same, for the lyrics of a track. They don't wait for a scan, which doesn't read them.
fn matters_to_lyrics(event: &Event) -> bool {
    changes(event, is_lrc)
}

fn changes(event: &Event, is_wanted: fn(&Path) -> bool) -> bool {
    let wanted = || event.paths.iter().any(|path| is_wanted(path));
    event.need_rescan()
        || match event.kind {
            EventKind::Access(AccessKind::Close(AccessMode::Write)) => wanted(),
            EventKind::Create(CreateKind::File) | EventKind::Remove(RemoveKind::File) => wanted(),
            // A folder can have any name.
            EventKind::Create(_)
            | EventKind::Remove(_)
            | EventKind::Modify(ModifyKind::Name(_)) => true,
            // The time of a file.
            EventKind::Modify(ModifyKind::Metadata(_)) => wanted(),
            // The others come before a file is closed, or change nothing.
            _ => false,
        }
}

/// Calls `act` when the changes stop for a while, until nobody can send another.
pub fn debounce(changes: &Receiver<()>, quiet: Duration, act: impl Fn()) {
    while changes.recv().is_ok() {
        let deadline = Instant::now() + quiet * MAX_QUIETS;
        while Instant::now() < deadline {
            match changes.recv_timeout(quiet) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        act();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::mpsc;
    use std::thread;

    use notify::event::{DataChange, Flag, MetadataKind, RenameMode};

    use super::*;

    #[test]
    fn reading_does_not_matter_and_changing_does() {
        let event = |kind, path: &str| Event::new(kind).add_path(path.into());
        let close = |mode| EventKind::Access(AccessKind::Close(mode));
        let metadata = EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any));
        let name = EventKind::Modify(ModifyKind::Name(RenameMode::To));
        for (kind, path) in [
            (close(AccessMode::Write), "/a/b.mp3"),
            (EventKind::Create(CreateKind::File), "/a/b.mp3"),
            (EventKind::Create(CreateKind::Folder), "/a/Vol. 2"),
            (EventKind::Remove(RemoveKind::File), "/a/b.mp3"),
            (EventKind::Remove(RemoveKind::Folder), "/a"),
            (name, "/a/Vol. 2"),
            (metadata, "/a/b.mp3"),
        ] {
            assert!(matters(&event(kind, path)), "{kind:?} {path}");
        }
        let open = EventKind::Access(AccessKind::Open(AccessMode::Any));
        let data = EventKind::Modify(ModifyKind::Data(DataChange::Any));
        for (kind, path) in [
            (open, "/a/b.mp3"),
            (open, "/a"),
            (close(AccessMode::Read), "/a/b.mp3"),
            (data, "/a/b.mp3"),
            (close(AccessMode::Write), "/a/b.jpg"),
            (EventKind::Create(CreateKind::File), "/a/b.mp3.part"),
            (metadata, "/a"),
        ] {
            assert!(!matters(&event(kind, path)), "{kind:?} {path}");
        }
        assert!(matters(
            &Event::new(EventKind::Other).set_flag(Flag::Rescan)
        ));
    }

    #[test]
    fn the_lyrics_have_their_own_files() {
        let event = |kind, path: &str| Event::new(kind).add_path(path.into());
        let written = EventKind::Access(AccessKind::Close(AccessMode::Write));
        let removed = EventKind::Remove(RemoveKind::File);
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::To));
        for kind in [written, removed, renamed] {
            assert!(matters_to_lyrics(&event(kind, "/a/b.lrc")), "{kind:?}");
        }
        assert!(!matters_to_lyrics(&event(written, "/a/b.mp3")));
        assert!(!matters(&event(written, "/a/b.lrc")));
        let read = EventKind::Access(AccessKind::Close(AccessMode::Read));
        assert!(!matters_to_lyrics(&event(read, "/a/b.lrc")));
    }

    #[test]
    fn many_changes_are_one() {
        let (sender, changes) = mpsc::channel();
        let quiet = Duration::from_millis(200);
        let calls = Cell::new(0);
        thread::spawn(move || {
            for _ in 0..5 {
                sender.send(()).unwrap();
                thread::sleep(quiet / 20);
            }
            thread::sleep(quiet * 3);
            sender.send(()).unwrap();
            thread::sleep(quiet * 3);
        });
        debounce(&changes, quiet, || calls.set(calls.get() + 1));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn changes_that_never_stop_do_not_wait_forever() {
        let (sender, changes) = mpsc::channel();
        let (called, calls) = mpsc::channel();
        let quiet = Duration::from_millis(20);
        let debouncer = thread::spawn(move || {
            debounce(&changes, quiet, || {
                let _ = called.send(());
            });
        });
        let patience = Instant::now() + Duration::from_secs(10);
        while calls.try_recv().is_err() {
            assert!(Instant::now() < patience, "it still waits");
            sender.send(()).unwrap();
            thread::sleep(quiet / 20);
        }
        drop(sender);
        debouncer.join().unwrap();
    }
}
