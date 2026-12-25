// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The whole database at once: a copy of it, and another in its place.
//!
//! The one that comes in is first made ready in its own file, with the folders of this machine,
//! and then goes over the current one in a single transaction. A crash leaves one or the other.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::PoisonError;

use ishell_core::history::{ListeningHistory, TimeRange};
use ishell_core::library::{
    Library as Index, LibraryError, ScannedTrack, SourceDescriptor, SourceKind,
};
use ishell_proto::backup::Contents;

use super::{Error, Library, rules, scan};

/// The folders of this machine and what is known of their files, to not read them again.
pub(crate) struct Machine {
    folders: Vec<(String, Vec<ScannedTrack>)>,
    /// By the URI of a file.
    tracks: HashMap<String, Known>,
}

struct Known {
    recording_id: String,
    added_at: i64,
}

impl Machine {
    pub fn folders(&self) -> Vec<String> {
        self.folders.iter().map(|(root, _)| root.clone()).collect()
    }
}

/// A database that nobody else has open, being made ready.
pub(crate) struct Staged(Index);

impl Staged {
    /// An older one is brought up to date. One of a newer version, or damaged, is refused.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let index = Index::open(utf8(path)?)?;
        let is_whole = {
            let connection = index.shared_connection();
            let connection = connection.lock().unwrap_or_else(PoisonError::into_inner);
            let whole = connection
                .query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))
                .map_err(LibraryError::from)?;
            // Nothing may point to what isn't there.
            let query = "SELECT EXISTS (SELECT 1 FROM pragma_foreign_key_check)";
            let loose = connection.query_row(query, [], |row| row.get::<_, bool>(0));
            whole == "ok" && !loose.map_err(LibraryError::from)?
        };
        if !is_whole {
            return Err(Error::Database("o banco está danificado".to_owned()));
        }
        Ok(Self(index))
    }

    pub fn contents(&self) -> Result<Contents, Error> {
        Ok(contents(&self.0)?)
    }

    /// Puts the folders of this machine in, and takes the ones of the other out. What the queue,
    /// the playlists and the history have goes to the files that are here, by their tags; what is
    /// not here is missing, and comes back when a file does.
    ///
    /// Answers the new id of each track of this machine, by the old one.
    pub fn adopt(&self, machine: Machine) -> Result<HashMap<String, String>, Error> {
        let index = &self.0;
        let mut kept = Vec::new();
        for (root, tracks) in machine.folders {
            let scan = index.begin_scan(SourceDescriptor {
                kind: SourceKind::File,
                root: root.clone(),
            })?;
            for batch in tracks.chunks(scan::BATCH) {
                index.upsert_batch(&scan, batch.to_vec())?;
            }
            index.finish_scan(scan)?;
            kept.push(root);
        }
        for source in index.sources()? {
            let root = Path::new(&source.root);
            let is_here = source.kind == SourceKind::File && {
                kept.contains(&source.root)
                    || root.is_dir()
                        && kept
                            .iter()
                            .all(|other| rules::overlap(root, Path::new(other)).is_none())
            };
            if !is_here {
                index.remove_source(&source.id)?;
            } else if !kept.contains(&source.root) {
                kept.push(source.root);
            }
        }
        let connection = index.shared_connection();
        let connection = connection.lock().unwrap_or_else(PoisonError::into_inner);
        let mut renamed = HashMap::new();
        for (uri, known) in machine.tracks {
            let query = "SELECT recording_id FROM location WHERE uri = ?1 LIMIT 1";
            let found = connection.query_row(query, [&uri], |row| row.get::<_, String>(0));
            // A file that changed place while this was read has none.
            let Ok(id) = found else { continue };
            // It didn't come in today.
            connection
                .execute(
                    "UPDATE recording SET added_at = MIN(added_at, ?1) WHERE id = ?2",
                    (known.added_at, &id),
                )
                .map_err(LibraryError::from)?;
            renamed.insert(known.recording_id, id);
        }
        Ok(renamed)
    }
}

impl Library {
    /// Now, in the clock of this place, as SQLite writes it with `format`.
    pub(crate) fn local_time(&self, format: &str) -> Result<String, Error> {
        let connection = self.shared.index.shared_connection();
        let connection = connection.lock().unwrap_or_else(PoisonError::into_inner);
        let query = "SELECT strftime(?1, 'now', 'localtime')";
        let text = connection.query_row(query, [format], |row| row.get(0));
        Ok(text.map_err(LibraryError::from)?)
    }

    pub(crate) fn contents(&self) -> Result<Contents, Error> {
        Ok(contents(&self.shared.index)?)
    }

    /// Writes a copy of the database, whole in one file. There can't be one at `path` yet.
    pub(crate) fn copy_to(&self, path: &Path) -> Result<(), Error> {
        let failed = |error: std::io::Error| Error::Database(error.to_string());
        // SQLite accepts an empty file, and would create it for everyone to read.
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(failed)?;
        let connection = self.shared.index.shared_connection();
        let connection = connection.lock().unwrap_or_else(PoisonError::into_inner);
        let copied = utf8(path).and_then(|path| {
            let copied = connection.execute("VACUUM INTO ?1", [path]);
            Ok(copied.map(drop).map_err(LibraryError::from)?)
        });
        let copied = copied.and_then(|()| file.sync_all().map_err(failed));
        if copied.is_err() {
            let _ = std::fs::remove_file(path);
        }
        copied
    }

    pub(crate) fn machine(&self) -> Result<Machine, Error> {
        let index = &self.shared.index;
        let mut folders = Vec::new();
        let mut positions = HashMap::new();
        let mut hashes = HashMap::new();
        for folder in self.shared.folders()? {
            let files = index.files(&folder.id)?.into_iter();
            hashes.extend(files.map(|file| (file.uri, file.audio_hash)));
            positions.insert(folder.id, folders.len());
            folders.push((folder.root, Vec::new()));
        }
        let mut tracks = HashMap::new();
        for track in self.shared.tracks()?.iter() {
            for location in index.locations(&track.row.id)? {
                let Some(position) = positions.get(&location.source_id) else {
                    continue;
                };
                let mut scanned = scan::known_track(&track.row, &location);
                scanned.audio_hash = hashes.get(&location.uri).cloned().flatten();
                scanned.genres = Some(track.row.genres.clone());
                let known = Known {
                    recording_id: track.row.id.clone(),
                    added_at: track.row.added_at,
                };
                tracks.insert(location.uri, known);
                folders[*position].1.push(scanned);
            }
        }
        Ok(Machine { folders, tracks })
    }

    /// Does `work` with no scan and nothing else reading the files. What was running is stopped,
    /// and a scan follows.
    pub(crate) fn still<T>(&self, work: impl FnOnce() -> T) -> T {
        let shared = &self.shared;
        let mut jobs = shared.jobs();
        loop {
            jobs.waiting = None;
            if let Some(scan) = &mut jobs.running {
                scan.cancelled = true;
            }
            if let Some(details) = &mut jobs.details {
                details.cancelled = true;
            }
            if jobs.running.is_none() && jobs.details.is_none() {
                break;
            }
            let waited = shared.jobs_changed.wait(jobs);
            jobs = waited.unwrap_or_else(PoisonError::into_inner);
        }
        jobs.details_wanted = false;
        shared.tell_jobs(&jobs);
        let done = work();
        if !shared
            .folders()
            .is_ok_and(|folders| folders.is_empty() || jobs.stopping)
        {
            shared.enqueue(&mut jobs, false);
        }
        done
    }

    /// Puts what is in the database of `path` in the place of everything in this one, or nothing.
    /// It has to be of the same version, as [`Staged::open`] leaves it, and closed.
    pub(crate) fn take_from(&self, path: &Path) -> Result<(), Error> {
        {
            let connection = self.shared.index.shared_connection();
            let connection = connection.lock().unwrap_or_else(PoisonError::into_inner);
            connection
                .execute("ATTACH DATABASE ?1 AS staged", [utf8(path)?])
                .map_err(LibraryError::from)?;
            let tables = "SELECT group_concat(
                    printf('DELETE FROM main.\"%w\"; INSERT INTO main.\"%w\" SELECT * FROM staged.\"%w\";',
                           name, name, name), '')
                 FROM main.sqlite_schema
                 WHERE type = 'table' AND (name NOT LIKE 'sqlite\\_%' ESCAPE '\\')";
            // The tables come in any order. In the transaction, the pragma would do nothing.
            let swapped = connection
                .execute_batch("PRAGMA foreign_keys = OFF")
                .and_then(|()| connection.query_row(tables, [], |row| row.get::<_, String>(0)))
                .and_then(|tables| {
                    connection.execute_batch(&format!(
                        "BEGIN IMMEDIATE; {tables}
                         DELETE FROM main.sqlite_sequence;
                         INSERT INTO main.sqlite_sequence SELECT * FROM staged.sqlite_sequence;
                         COMMIT;"
                    ))
                });
            if swapped.is_err() {
                // It fails if the transaction didn't begin.
                let _ = connection.execute_batch("ROLLBACK");
            }
            let left = connection.execute_batch("DETACH DATABASE staged; PRAGMA foreign_keys = ON");
            swapped.and(left).map_err(LibraryError::from)?;
        }
        self.shared.forget_tracks();
        self.shared.tell_library()?;
        Ok(())
    }
}

fn contents(index: &Index) -> Result<Contents, LibraryError> {
    let plays = ListeningHistory::new(index.shared_connection()).play_count(TimeRange::ALL);
    let plays = plays.map_err(|error| LibraryError::Database(error.to_string()))?;
    let connection = index.shared_connection();
    let connection = connection.lock().unwrap_or_else(PoisonError::into_inner);
    let count = |table: &str| {
        let query = format!("SELECT count(*) FROM {table}");
        connection.query_row(&query, [], |row| row.get::<_, u32>(0))
    };
    Ok(Contents {
        playlists: count("playlist")?,
        commits: count("playlist_commit")?,
        queue: count("worktree_item")?,
        plays,
    })
}

fn utf8(path: &Path) -> Result<&str, Error> {
    let text = path.to_str();
    text.ok_or_else(|| Error::Database("o caminho precisa ser UTF-8".to_owned()))
}
