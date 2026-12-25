// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What `:lyrics offset` set for each track, in a file of ishell: the `.lrc` is never
//! touched. The format is the one of ishell-android: the id, a tab and the milliseconds.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::PathBuf;

use crate::config;

pub struct Offsets {
    file: PathBuf,
    by_track: BTreeMap<String, i64>,
    /// It is there and can't be read: writing would lose what it has.
    is_unreadable: bool,
}

impl Offsets {
    pub fn read(file: PathBuf) -> Self {
        let found = fs::read(&file);
        let is_unreadable = match &found {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                tracing::error!(%error, "could not read the offsets of the lyrics");
                true
            }
            _ => false,
        };
        let text = found.unwrap_or_default();
        let by_track = String::from_utf8_lossy(&text)
            .lines()
            .filter_map(|line| {
                let (id, ms) = line.split_once('\t')?;
                let ms = ms.trim().parse().ok()?;
                (!id.is_empty() && ms != 0).then(|| (id.to_owned(), ms))
            })
            .collect();
        Self {
            file,
            by_track,
            is_unreadable,
        }
    }

    pub fn get(&self, recording_id: &str) -> i64 {
        self.by_track.get(recording_id).copied().unwrap_or(0)
    }

    /// Even if it can't be written, it counts until the daemon ends.
    pub fn set(&mut self, recording_id: &str, ms: i64) -> io::Result<()> {
        if ms == 0 {
            self.by_track.remove(recording_id);
        } else {
            self.by_track.insert(recording_id.to_owned(), ms);
        }
        self.write()
    }

    /// The same tracks, with other ids. One that has no new id keeps its old one: it may come back.
    pub fn rename(&mut self, ids: &HashMap<String, String>) -> io::Result<()> {
        let new = |id: &String| ids.get(id).unwrap_or(id).clone();
        let renamed = self.by_track.iter().map(|(id, ms)| (new(id), *ms));
        let renamed: BTreeMap<_, _> = renamed.collect();
        if renamed == self.by_track {
            return Ok(());
        }
        self.by_track = renamed;
        self.write()
    }

    fn write(&self) -> io::Result<()> {
        if self.is_unreadable {
            return Err(io::Error::other("the file could not be read"));
        }
        let mut text = String::new();
        for (id, ms) in &self.by_track {
            let _ = writeln!(text, "{id}\t{ms}");
        }
        config::replace(&self.file, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_are_there_the_next_time() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("lyrics_offsets.tsv");
        let mut offsets = Offsets::read(file.clone());
        assert_eq!(offsets.get("r1"), 0);
        offsets.set("r1", 120).unwrap();
        offsets.set("r2", -80).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "r1\t120\nr2\t-80\n");
        let mut offsets = Offsets::read(file.clone());
        assert_eq!([offsets.get("r1"), offsets.get("r2")], [120, -80]);
        // Zero is what a track without one has.
        offsets.set("r1", 0).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "r2\t-80\n");
    }

    #[test]
    fn they_follow_the_tracks_to_their_new_ids() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("lyrics_offsets.tsv");
        fs::write(&file, "r1\t120\nr2\t-80\nr3\t5\n").unwrap();
        let mut offsets = Offsets::read(file.clone());
        let ids = [("r1", "r2"), ("r2", "r9")];
        let ids = ids.map(|(old, new)| (old.to_owned(), new.to_owned()));
        offsets.rename(&ids.into()).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(text, "r2\t120\nr3\t5\nr9\t-80\n");
    }

    #[test]
    fn a_line_that_is_not_valid_is_skipped_alone() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("lyrics_offsets.tsv");
        fs::write(&file, b"r1\tabc\n\t5\nr2\nr3\t 40 \nr\xff\t1\nr4\t-7").unwrap();
        let offsets = Offsets::read(file);
        assert_eq!(
            ["r1", "r2", "r3", "r4"].map(|id| offsets.get(id)),
            [0, 0, 40, -7]
        );
    }

    #[test]
    fn a_file_that_could_not_be_read_is_not_written_over() {
        let directory = tempfile::tempdir().unwrap();
        // A directory can't be read as a file, whoever runs the test.
        let file = directory.path().join("lyrics_offsets.tsv");
        fs::create_dir(&file).unwrap();
        let mut offsets = Offsets::read(file.clone());
        assert!(offsets.set("r1", 120).is_err());
        assert_eq!(offsets.get("r1"), 120);
        assert!(file.is_dir());
    }
}
