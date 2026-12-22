// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What can only be known by reading a whole file: the hash of its audio, by which
//! `ishell-core` knows it under another name or with other tags.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::panic::{AssertUnwindSafe, catch_unwind};

use ishell_audiohash::{HashError, audio_hash};
use ishell_core::library::{FileDetails, FileRow};

use super::rules::{Stamp, file_path};
use super::tags;

/// `None` is a file to try again another time: it can't be read now, or is not the one
/// that the index knows. `cancelled` is asked while it is read.
pub type Reader = dyn Fn(&FileRow, &dyn Fn() -> bool) -> Option<FileDetails> + Send + Sync;

/// A file that has no hash, because of its format or of damage, is told as such, and not
/// read again until it changes. No failure is shown: it plays and is found as before.
pub fn read(row: &FileRow, cancelled: &dyn Fn() -> bool) -> Option<FileDetails> {
    let path = file_path(&row.uri)?;
    let file = File::open(&path).ok()?;
    let data = file.metadata().ok()?;
    let stamp = Stamp::new(data.len(), data.mtime(), data.mtime_nsec());
    if stamp.changed_since(row.size, row.mtime) {
        return None; // The next scan sees it.
    }
    let reader = BufReader::with_capacity(1 << 16, Interruptible { file, cancelled });
    // As with the tags, a damaged file must not end the job.
    let hash = catch_unwind(AssertUnwindSafe(|| audio_hash(reader)));
    let audio_hash = match hash {
        Ok(Ok(hash)) => Some(hash.to_string()),
        Ok(Err(HashError::Io(_))) => return None,
        Ok(Err(error)) => {
            tracing::debug!(%error, "a file has no audio hash");
            None
        }
        Err(_) => {
            tracing::warn!("the hash of a file failed");
            None
        }
    };
    Some(FileDetails {
        uri: row.uri.clone(),
        size: row.size,
        mtime: row.mtime,
        audio_hash,
        mbid: None,
        // What was scanned by an older version has none yet.
        genres: tags::read(&path).ok().map(|tags| tags.genres),
    })
}

/// A long file must not hold whoever is waiting for the job to stop.
struct Interruptible<'a> {
    file: File,
    cancelled: &'a dyn Fn() -> bool,
}

impl Read for Interruptible<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if (self.cancelled)() {
            return Err(io::Error::other("cancelled"));
        }
        self.file.read(buffer)
    }
}

impl Seek for Interruptible<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}
