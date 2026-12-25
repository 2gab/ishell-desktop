// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! One scan: the files that are in the folders now, against what the index knows. Only
//! the new and the changed ones are opened.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ishell_core::library::{
    Library as Index, LibraryError, LocationRow, ScannedTrack, SourceDescriptor, SourceKind,
    SourceRow, TrackRow,
};
use walkdir::WalkDir;

use super::rules::{Stamp, file_path, file_uri, is_audio, is_hidden, is_inside};
use super::tags::{Tags, Unreadable};

/// How many files go to the index at a time. Its lock is free between two batches.
pub const BATCH: usize = 100;

pub type Reader = dyn Fn(&Path) -> Result<Tags, Unreadable> + Send + Sync;

/// What the scan needs from whoever runs it.
pub trait Caller {
    fn cancelled(&self) -> bool;
    /// Called for every folder, before what is in it is read.
    fn visiting(&self, folder: &Path);
    /// `None` while the files are being listed.
    fn progress(&self, percent: Option<u8>);
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub added: u32,
    pub updated: u32,
    pub removed: u32,
    /// Playlist items that got their track back, in every commit that has them.
    pub relinked: u32,
    /// Missing tracks that more than one file could be: the user has to say.
    pub doubtful: u32,
    /// Files opened in this scan whose tags could not be read.
    pub unreadable: u32,
    /// Folders that are not there now. Their tracks stay as they were.
    pub offline: Vec<String>,
}

impl Summary {
    pub fn changed(&self) -> bool {
        self.added + self.updated + self.removed + self.relinked > 0
    }
}

struct Found {
    path: PathBuf,
    uri: String,
    stamp: Stamp,
}

#[derive(Default)]
struct Listed {
    files: Vec<Found>,
    /// The URIs of what is there but could not be listed.
    unlisted: Vec<String>,
    /// There is nothing at all in the folder, not even something that is not audio.
    empty: bool,
}

/// What the index has of a folder, by URI.
type Known = HashMap<String, ScannedTrack>;

/// `None` if it was cancelled. What was already read stays in the index, and nothing
/// is taken out of it.
pub fn scan(
    index: &Index,
    read: &Reader,
    folders: &[SourceRow],
    caller: &dyn Caller,
) -> Result<Option<Summary>, LibraryError> {
    let mut summary = Summary::default();
    caller.progress(None);
    let mut known = known(index)?;
    let mut listed = Vec::new();
    for folder in folders {
        let list = list(Path::new(&folder.root), caller);
        if caller.cancelled() {
            return Ok(None);
        }
        let known = known.remove(&folder.id).unwrap_or_default();
        match list {
            // An empty folder that had music is most likely where a disk is mounted.
            Some(list) if !list.empty || known.is_empty() => listed.push((folder, list, known)),
            _ => summary.offline.push(folder.root.clone()),
        }
    }

    let total: usize = listed.iter().map(|(_, list, _)| list.files.len()).sum();
    let mut done = 0;
    for (folder, list, mut known) in listed {
        let scan = index.begin_scan(SourceDescriptor {
            kind: SourceKind::File,
            root: folder.root.clone(),
        })?;
        let mut batch = Vec::new();
        for file in &list.files {
            if caller.cancelled() {
                index.upsert_batch(&scan, batch)?;
                return Ok(None);
            }
            caller.progress(Some((done * 100 / total) as u8));
            batch.extend(track(file, known.remove(&file.uri), read, &mut summary));
            if batch.len() >= BATCH {
                index.upsert_batch(&scan, std::mem::take(&mut batch))?;
            }
            done += 1;
        }
        // Whatever is not seen in a scan leaves the index. These may still be there.
        let unlisted = known.into_values().filter(|track| {
            let mut unlisted = list.unlisted.iter();
            unlisted.any(|uri| track.uri == *uri || is_inside(&track.uri, uri))
        });
        batch.extend(unlisted);
        index.upsert_batch(&scan, batch)?;
        let result = index.finish_scan(scan)?;
        summary.added += result.added;
        summary.updated += result.updated;
        summary.removed += result.removed;
        summary.relinked += result.relinked;
        // Of the whole library, and not only of this folder.
        summary.doubtful = result.doubtful;
    }
    caller.progress(Some(100));
    Ok(Some(summary))
}

/// What to tell the index about a file, or `None` if there is nothing to say yet.
fn track(
    file: &Found,
    known: Option<ScannedTrack>,
    read: &Reader,
    summary: &mut Summary,
) -> Option<ScannedTrack> {
    let known = match known {
        // The index only marks it as seen.
        Some(known) if !file.stamp.changed_since(known.size, known.mtime) => return Some(known),
        known => known,
    };
    let tags = match read(&file.path) {
        Ok(tags) => tags,
        Err(Unreadable::Open(error)) => {
            tracing::debug!(kind = ?error.kind(), "a file did not open");
            // Deleted since it was listed, unless it only can't be opened. In both
            // cases the next scan tries again.
            if error.kind() != ErrorKind::NotFound {
                summary.unreadable += 1;
            }
            return known;
        }
        Err(Unreadable::Format(error)) => {
            tracing::debug!(%error, "a file has no tags that can be read");
            summary.unreadable += 1;
            // It enters with only its name: without it, every scan would open the file.
            Tags::default()
        }
    };
    let name = || file.path.file_stem().unwrap_or_default().to_string_lossy();
    Some(ScannedTrack {
        uri: file.uri.clone(),
        title: tags.title.unwrap_or_else(|| name().into_owned()),
        artist: tags.artist,
        album: tags.album,
        album_artist: tags.album_artist,
        track_no: tags.track_no,
        disc_no: tags.disc_no,
        year: tags.year,
        duration_ms: tags.duration_ms,
        codec: tags.codec.map(str::to_owned),
        bitrate: tags.bitrate,
        sample_rate: tags.sample_rate,
        size: Some(file.stamp.size),
        mtime: Some(file.stamp.mtime),
        mbid: None,
        path: Some(file.path.to_string_lossy().into_owned()),
        // It takes reading the whole file, and comes after the scan.
        audio_hash: None,
        genres: Some(tags.genres),
    })
}

/// `None` if the folder is not there or can't be read.
fn list(root: &Path, caller: &dyn Caller) -> Option<Listed> {
    fs::read_dir(root).ok()?;
    let mut listed = Listed {
        empty: true,
        ..Listed::default()
    };
    let entries = WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_entry(|entry| entry.depth() == 0 || !is_hidden(entry.path()));
    for entry in entries {
        if caller.cancelled() {
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                if error.depth() == 0 {
                    return None;
                }
                listed.empty = false;
                // Neither a link to a folder above it nor one to nowhere has files.
                let kind = error.io_error().map(|error| error.kind());
                if let (Some(kind), Some(path)) = (kind, error.path())
                    && kind != ErrorKind::NotFound
                {
                    tracing::warn!(?kind, "part of a folder can't be read");
                    listed.unlisted.push(file_uri(path));
                }
                continue;
            }
        };
        if entry.file_type().is_dir() {
            caller.visiting(entry.path());
        }
        if entry.depth() == 0 {
            continue;
        }
        listed.empty = false;
        if !entry.file_type().is_file() || !is_audio(entry.path()) {
            continue;
        }
        let uri = file_uri(entry.path());
        match entry.metadata() {
            Ok(data) => listed.files.push(Found {
                uri,
                stamp: Stamp::new(data.len(), data.mtime(), data.mtime_nsec()),
                path: entry.into_path(),
            }),
            Err(_) => listed.unlisted.push(uri),
        }
    }
    listed.files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Some(listed)
}

/// A track, with the artist and the album that the index has it under.
pub struct Shelved {
    pub artist: Arc<str>,
    pub album: Option<Arc<str>>,
    pub row: TrackRow,
}

impl Shelved {
    /// `folder` is the URI of one. Everything is in `None`.
    pub fn is_in(&self, folder: Option<&str>) -> bool {
        folder.is_none_or(|folder| is_inside(&self.row.uri, folder))
    }
}

/// Every track of the index, by artist, album and number.
pub fn every_track(index: &Index) -> Result<Vec<Shelved>, LibraryError> {
    let mut tracks = Vec::new();
    for artist in index.artists()? {
        let name: Arc<str> = artist.name.into();
        for album in index.albums(&name)? {
            let title: Option<Arc<str>> = album.title.map(Into::into);
            let rows = index.tracks(&name, title.as_deref())?.into_iter();
            tracks.extend(rows.map(|row| Shelved {
                artist: Arc::clone(&name),
                album: title.clone(),
                row,
            }));
        }
    }
    Ok(tracks)
}

/// What the index has of a file, as a scan would find it.
pub fn known_track(track: &TrackRow, location: &LocationRow) -> ScannedTrack {
    let track = track.clone();
    ScannedTrack {
        uri: location.uri.clone(),
        title: track.title,
        artist: track.artist,
        album: track.album,
        album_artist: track.album_artist,
        track_no: track.track_no,
        disc_no: track.disc_no,
        year: track.year,
        duration_ms: track.duration_ms,
        codec: track.codec,
        bitrate: track.bitrate,
        sample_rate: track.sample_rate,
        size: location.size,
        mtime: location.mtime,
        mbid: track.mbid,
        path: file_path(&location.uri).map(|path| path.to_string_lossy().into_owned()),
        // The index keeps both while the file is the same.
        audio_hash: None,
        genres: None,
    }
}

/// What the index has of each folder, by the id of its source.
fn known(index: &Index) -> Result<HashMap<String, Known>, LibraryError> {
    let mut folders: HashMap<String, Known> = HashMap::new();
    for Shelved { row: track, .. } in every_track(index)? {
        for location in index.locations(&track.id)? {
            if location.source_kind != SourceKind::File {
                continue;
            }
            let scanned = known_track(&track, &location);
            folders
                .entry(location.source_id)
                .or_default()
                .insert(location.uri, scanned);
        }
    }
    Ok(folders)
}
