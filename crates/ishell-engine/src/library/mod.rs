// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The folders of the library and what is in them.
//!
//! The index is the database of `ishell-core`. Here is what fills it: one scan at a
//! time, in a thread of its own, as a job that everyone can follow and stop. When there is
//! no scan, another thread reads the files whose audio hash is missing.

mod cover;
mod details;
mod error;
mod file;
pub mod rules;
mod scan;
mod swap;
pub mod tags;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
pub(crate) mod watch;

use std::fs;
use std::io::ErrorKind;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use ishell_core::history::ListeningHistory;
use ishell_core::library::{
    Library as Index, LibraryError, RelinkReason, SourceDescriptor, SourceKind, SourceRow, TrackRow,
};
use ishell_core::playlist::SqlitePlaylistStore;
use ishell_proto::event::{Echo, Job, JobState, Level, LibraryState};
use ishell_proto::library::{
    Album, Artist, Candidate, Candidates, Counts, Cover, CoverParams, Folder, Ids, IdsParams,
    Listing, MissingTrack, Page, Reason, Track, TrackCover, TrackFile, TracksParams, fold,
};

use crate::jobs::{JobList, Owner};
use crate::{Listener, News};
use cover::Covers;
pub use error::Error;
use rules::Overlap;
use scan::{Reader, Shelved, Summary};
pub(crate) use swap::Staged;
use watch::Watch;

/// The name of the database, the same as on Android.
pub const DATABASE: &str = "library.sqlite3";

/// How many files are read before what was found is written: what stopping can waste.
const DETAILS_BATCH: usize = 16;

/// What an echo ends with when tracks that were missing are found.
const BACK: &str = " · há faixas de volta às playlists";

/// What asking for a scan did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Started,
    /// There is one already, and it goes on.
    AlreadyRunning,
}

/// The library. The scan stops when this is dropped.
pub struct Library {
    shared: Arc<Shared>,
    home: Option<PathBuf>,
}

struct Shared {
    index: Index,
    read: Box<Reader>,
    /// `None` leaves the audio hash out.
    details: Option<Box<details::Reader>>,
    news: Arc<Listener>,
    /// What everyone sees of the jobs, along with those of the queue.
    list: Arc<JobList>,
    /// Held while the list of folders changes, so that no scan starts meanwhile.
    jobs: Mutex<Jobs>,
    jobs_changed: Condvar,
    /// Only the scan uses it. `None` if the system can't watch folders.
    watch: Mutex<Option<Watch>>,
    /// Every track, in memory, for what the core doesn't answer. Made when someone needs
    /// it, and dropped when the index changes.
    tracks: Mutex<Option<Arc<Vec<Shelved>>>>,
    covers: Covers,
}

#[derive(Default)]
struct Jobs {
    running: Option<Scan>,
    /// What was asked for during a scan, all in one.
    waiting: Option<Scan>,
    /// A scan ended since the last time the details were read.
    details_wanted: bool,
    details: Option<Details>,
    stopping: bool,
    /// How many of the threads that work are still there.
    working: usize,
}

impl Jobs {
    fn scanning(&self) -> bool {
        self.running.is_some() || self.waiting.is_some()
    }
}

/// The job that reads what is missing in [`FileDetails`](ishell_core::library::FileDetails).
struct Details {
    number: u32,
    percent: u8,
    cancelled: bool,
}

struct Scan {
    number: u32,
    /// Someone asked for it and wants to know the result, whatever it is.
    asked: bool,
    percent: Option<u8>,
    cancelled: bool,
}

impl Scan {
    fn job(&self, state: JobState) -> Job {
        Job {
            number: self.number,
            kind: "scan".to_owned(),
            state,
            percent: self.percent,
            killable: state != JobState::Done,
        }
    }
}

impl Library {
    /// Opens the database, or creates it. `home` is what `~` means in a path.
    pub fn open(
        database: &Path,
        home: Option<PathBuf>,
        news: impl Fn(News) + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let (read, details) = (Box::new(tags::read), Box::new(details::read));
        let news = Arc::new(news);
        Self::open_with(database, home, watch::QUIET, read, Some(details), news)
    }

    pub(crate) fn open_with(
        database: &Path,
        home: Option<PathBuf>,
        quiet: Duration,
        read: Box<Reader>,
        details: Option<Box<details::Reader>>,
        news: Arc<Listener>,
    ) -> Result<Self, Error> {
        let database = database
            .to_str()
            .ok_or_else(|| Error::Database("o caminho precisa ser UTF-8".to_owned()))?;
        let (changed, changes) = mpsc::channel();
        let lyrics = Arc::clone(&news);
        let watch = Watch::new(changed, move || lyrics(News::LyricsFiles))
            .inspect_err(|error| tracing::warn!(kind = ?error.kind, "can't watch folders"))
            .ok();
        let shared = Arc::new(Shared {
            index: Index::open(database)?,
            read,
            details,
            list: Arc::new(JobList::new(Arc::clone(&news))),
            news,
            jobs: Mutex::default(),
            jobs_changed: Condvar::new(),
            watch: Mutex::new(watch),
            tracks: Mutex::default(),
            covers: Covers::default(),
        });
        shared.tell_library()?;
        // Weak: this one ends when nobody else has the library.
        let watcher = Arc::downgrade(&shared);
        spawn("watch", move || {
            watch::debounce(&changes, quiet, || {
                if let Some(shared) = watcher.upgrade()
                    && let Err(error) = shared.scan(false)
                {
                    tracing::error!(%error, "could not scan after a change");
                }
            });
        })?;
        let library = Self { shared, home };
        library.start("scan", Shared::work)?;
        if library.shared.details.is_some() {
            library.start("audio-hash", Shared::work_on_details)?;
        }
        Ok(library)
    }

    fn start(&self, name: &str, work: fn(&Shared)) -> Result<(), Error> {
        let worker = Arc::clone(&self.shared);
        self.shared.jobs().working += 1;
        spawn(name, move || {
            work(&worker);
            worker.jobs().working -= 1;
            worker.jobs_changed.notify_all();
        })
        .inspect_err(|_| self.shared.jobs().working -= 1)
    }

    /// The list that has the jobs of the library, for whoever has others.
    pub fn jobs(&self) -> Arc<JobList> {
        Arc::clone(&self.shared.list)
    }

    /// The playlists, which are in the same database.
    pub(crate) fn playlists(&self) -> SqlitePlaylistStore {
        SqlitePlaylistStore::new(self.shared.index.shared_connection())
    }

    /// The listening history, in the same database too.
    pub(crate) fn history(&self) -> ListeningHistory {
        ListeningHistory::new(self.shared.index.shared_connection())
    }

    /// How many minutes the clock of this place is from UTC, at this instant. The standard library
    /// doesn't say it, and SQLite does.
    pub(crate) fn utc_offset_minutes(&self, now_ms: i64) -> Result<i32, Error> {
        let connection = self.shared.index.shared_connection();
        let connection = connection.lock().unwrap_or_else(PoisonError::into_inner);
        let query = "SELECT CAST(strftime('%s', ?1, 'unixepoch', 'localtime') AS INTEGER) - ?1";
        let seconds = connection.query_row(query, [now_ms / 1000], |row| row.get::<_, i64>(0));
        let seconds = seconds.map_err(|error| Error::Database(error.to_string()))?;
        Ok((seconds / 60) as i32)
    }

    /// Looks for new, changed and deleted files. `asked` is whether someone wants to
    /// know the result; otherwise it is only told if something changed.
    pub fn scan(&self, asked: bool) -> Result<Asked, Error> {
        self.shared.scan(asked)
    }

    /// Adds a folder and scans it. During a scan, that waits for its turn.
    pub fn add_folder(&self, typed: &str) -> Result<(), Error> {
        let path = rules::expand_home(typed, self.home.as_deref())
            .ok_or_else(|| Error::RelativePath(typed.to_owned()))?;
        let shown = path.display().to_string();
        // Without links, the same folder has only one path.
        let path = fs::canonicalize(&path).map_err(|error| match error.kind() {
            ErrorKind::NotFound => Error::FolderNotFound(shown.clone()),
            _ => Error::FolderUnreadable(shown.clone(), error.to_string()),
        })?;
        if !path.is_dir() {
            return Err(Error::NotAFolder(shown));
        }
        fs::read_dir(&path)
            .map_err(|error| Error::FolderUnreadable(shown.clone(), error.to_string()))?;
        let root = path.to_str().ok_or(Error::FolderNotUtf8(shown))?.to_owned();

        let mut jobs = self.shared.jobs();
        for other in self.shared.folders()? {
            match rules::overlap(&path, Path::new(&other.root)) {
                None => {}
                Some(Overlap::Same) => return Err(Error::AlreadyInLibrary(other.root)),
                Some(Overlap::Inside) => return Err(Error::InsideOther(other.root)),
                Some(Overlap::Contains) => return Err(Error::ContainsOther(other.root)),
            }
        }
        let kind = SourceKind::File;
        self.shared
            .index
            .add_source(SourceDescriptor { kind, root })?;
        self.shared.enqueue(&mut jobs, true);
        Ok(())
    }

    /// Takes a folder out of the library, and only that: no file is touched. Answers
    /// its path.
    pub fn remove_folder(&self, number: u32) -> Result<String, Error> {
        let jobs = self.shared.jobs();
        if let Some(scan) = &jobs.running {
            return Err(Error::ScanRunning(scan.number));
        }
        let folder = (1..)
            .zip(self.shared.folders()?)
            .find_map(|(position, folder)| (position == number).then_some(folder))
            .ok_or(Error::UnknownFolder(number))?;
        self.shared.index.remove_source(&folder.id)?;
        self.shared.forget_tracks();
        self.shared.tell_library()?;
        Ok(folder.root)
    }

    pub fn folders(&self) -> Result<Vec<Folder>, Error> {
        let tracks = self.shared.tracks()?;
        let folders = self.shared.folders()?.into_iter().zip(1..);
        Ok(folders
            .map(|(folder, number)| {
                let uri = rules::file_uri(Path::new(&folder.root));
                let inside = |track: &&Shelved| track.is_in(Some(&uri));
                Folder {
                    number,
                    tracks: tracks.iter().filter(inside).count() as u32,
                    available: fs::read_dir(&folder.root).is_ok(),
                    path: folder.root,
                }
            })
            .collect())
    }

    /// Stops a job, or takes it out of the line.
    pub fn kill(&self, number: u32) -> Result<(), Error> {
        let mut jobs = self.shared.jobs();
        if let Some(scan) = jobs.running.as_mut().filter(|scan| scan.number == number) {
            scan.cancelled = true;
            return Ok(());
        }
        if jobs.waiting.take_if(|scan| scan.number == number).is_some() {
            self.shared.tell_jobs(&jobs);
            return Ok(());
        }
        if let Some(details) = jobs.details.as_mut().filter(|job| job.number == number) {
            details.cancelled = true;
            return Ok(());
        }
        if self.shared.list.has(number) {
            return Err(Error::NotKillable(number));
        }
        Err(Error::UnknownJob(number))
    }

    /// Whether there is a job running or about to.
    pub fn is_busy(&self) -> bool {
        let jobs = self.shared.jobs();
        jobs.scanning() || jobs.details.is_some() || jobs.details_wanted
    }

    /// Stops the jobs and waits for them, up to `patience`. No other starts.
    pub fn stop(&self, patience: Duration) {
        let mut jobs = self.shared.jobs();
        jobs.stopping = true;
        self.shared.jobs_changed.notify_all();
        let waited = self
            .shared
            .jobs_changed
            .wait_timeout_while(jobs, patience, |jobs| jobs.working > 0);
        drop(waited);
    }

    pub fn counts(&self) -> Result<Counts, Error> {
        let artists = self.shared.index.artists()?;
        let durations = self.shared.tracks()?;
        let durations = durations.iter().filter_map(|track| track.row.duration_ms);
        Ok(Counts {
            folders: self.shared.folders()?.len() as u32,
            artists: artists.len() as u32,
            albums: artists.iter().map(|artist| artist.album_count).sum(),
            tracks: artists.iter().map(|artist| artist.track_count).sum(),
            duration_ms: durations.map(unsigned).sum(),
        })
    }

    pub fn artists(&self, folder: Option<&str>, page: Page) -> Result<Listing<Artist>, Error> {
        let Some(folder) = folder.map(folder_uri) else {
            let artists = self.shared.index.artists()?.into_iter();
            return Ok(page.of(artists.map(|row| Artist {
                name: row.name,
                albums: row.album_count,
                tracks: row.track_count,
            })));
        };
        let tracks = self.shared.tracks()?;
        let inside: Vec<_> = tracks.iter().filter(|t| t.is_in(Some(&folder))).collect();
        let artists = inside.chunk_by(|a, b| a.artist == b.artist);
        let artists: Vec<_> = artists
            .map(|tracks| Artist {
                name: tracks[0].artist.to_string(),
                albums: tracks
                    .chunk_by(|a, b| a.album == b.album)
                    .filter(|album| album[0].album.is_some())
                    .count() as u32,
                tracks: tracks.len() as u32,
            })
            .collect();
        Ok(page.of(artists.into_iter()))
    }

    pub fn albums(
        &self,
        folder: Option<&str>,
        artist: &str,
        page: Page,
    ) -> Result<Listing<Album>, Error> {
        let Some(folder) = folder.map(folder_uri) else {
            let albums = self.shared.index.albums(artist)?.into_iter();
            return Ok(page.of(albums.map(|row| Album {
                title: row.title,
                year: row.year,
                tracks: row.track_count,
                duration_ms: unsigned(row.duration_ms),
            })));
        };
        let tracks = self.shared.tracks()?;
        let inside: Vec<_> = tracks
            .iter()
            .filter(|track| is_same(&track.artist, artist) && track.is_in(Some(&folder)))
            .collect();
        let albums = inside.chunk_by(|a, b| a.album == b.album);
        let albums: Vec<_> = albums
            .map(|tracks| Album {
                title: tracks[0].album.as_deref().map(str::to_owned),
                year: tracks.iter().filter_map(|track| track.row.year).max(),
                tracks: tracks.len() as u32,
                duration_ms: tracks
                    .iter()
                    .filter_map(|track| track.row.duration_ms)
                    .map(unsigned)
                    .sum(),
            })
            .collect();
        Ok(page.of(albums.into_iter()))
    }

    pub fn tracks(&self, params: &TracksParams) -> Result<Listing<Track>, Error> {
        let tracks = self
            .shared
            .index
            .tracks(&params.artist, params.album.as_deref())?;
        let folder = params.folder.as_deref().map(folder_uri);
        let inside = |row: &&TrackRow| {
            let folder = folder.as_deref();
            folder.is_none_or(|folder| rules::is_inside(&row.uri, folder))
        };
        let tracks: Vec<_> = tracks.iter().filter(inside).map(track).collect();
        Ok(params.page.of(tracks.into_iter()))
    }

    pub fn track(&self, recording_id: &str) -> Result<Track, Error> {
        let row = self.shared.index.track(recording_id)?;
        Ok(track(&row.ok_or(Error::UnknownTrack)?))
    }

    /// Every track in a folder, of an artist or in an album, by artist, album and number.
    pub fn ids(&self, params: &IdsParams) -> Result<Ids, Error> {
        let folder = params.folder.as_deref().map(folder_uri);
        let tracks = self.shared.tracks()?;
        let wanted = tracks.iter().filter(|track| {
            let artist = params.artist.as_deref();
            let album = params.album.as_ref().map(|album| album.title.as_deref());
            let is_album = |album: Option<&str>| match (track.album.as_deref(), album) {
                (Some(one), Some(other)) => is_same(one, other),
                (one, other) => one == other,
            };
            artist.is_none_or(|artist| is_same(&track.artist, artist))
                && album.is_none_or(is_album)
                && track.is_in(folder.as_deref())
        });
        Ok(Ids {
            recording_ids: wanted.map(|track| track.row.id.clone()).collect(),
        })
    }

    /// The tracks that have every word of `query`, by artist, album and number.
    pub fn search(&self, query: &str, page: Page) -> Result<Listing<Track>, Error> {
        let query = fold(query);
        let words: Vec<_> = query.split_whitespace().collect();
        if words.is_empty() {
            return Ok(page.of(std::iter::empty()));
        }
        let tracks = self.shared.tracks()?;
        let found: Vec<_> = tracks
            .iter()
            .map(|track| &track.row)
            .filter(|track| {
                let fields = [&track.artist, &track.album, &track.album_artist];
                let mut text = fold(&track.title);
                for field in fields.into_iter().flatten() {
                    text.push('\n');
                    text.push_str(&fold(field));
                }
                words.iter().all(|word| text.contains(word))
            })
            .collect();
        Ok(page.of(found.into_iter().map(track)))
    }

    /// The last tracks added, newest first.
    pub fn recent(&self, page: Page) -> Result<Listing<Track>, Error> {
        let tracks = self.shared.tracks()?;
        let mut tracks: Vec<_> = tracks.iter().map(|track| &track.row).collect();
        tracks.sort_by_key(|track| std::cmp::Reverse(track.added_at));
        Ok(page.of(tracks.into_iter().map(track)))
    }
}

impl Library {
    /// A track and the file to play it from.
    pub fn file(&self, recording_id: &str) -> Result<(Track, PathBuf), Error> {
        let index = &self.shared.index;
        let row = index.track(recording_id)?.ok_or(Error::UnknownTrack)?;
        let path = self.paths(recording_id)?.into_iter().next();
        let path = path.filter(|path| path.is_file());
        Ok((track(&row), path.ok_or(Error::TrackUnavailable)?))
    }

    /// Every file of a track, first the ones that are there: the same track may be in more
    /// than one folder, and one of them on a disk that is out.
    pub(crate) fn paths(&self, recording_id: &str) -> Result<Vec<PathBuf>, Error> {
        let locations = self.shared.index.locations(recording_id)?.into_iter();
        let files = locations.filter(|location| location.source_kind == SourceKind::File);
        let mut paths: Vec<_> = files
            .filter_map(|location| rules::file_path(&location.uri))
            .collect();
        paths.sort_by_cached_key(|path| !path.is_file());
        Ok(paths)
    }
}

impl Library {
    pub fn cover(&self, params: &CoverParams) -> Result<TrackCover, Error> {
        let (_, path) = self.file(&params.recording_id)?;
        let side = params.side.unwrap_or(Cover::SIDE);
        let cover = self.shared.covers.of(&path, side);
        Ok(TrackCover { cover })
    }

    /// The picture that is the cover, when it is a file of its own, in the folder of the track.
    /// One that is only in the tags has none.
    pub fn cover_file(&self, recording_id: &str) -> Result<Option<PathBuf>, Error> {
        let (_, path) = self.file(recording_id)?;
        Ok(cover::in_folder(&path))
    }

    pub fn details(&self, recording_id: &str) -> Result<TrackFile, Error> {
        let (_, path) = self.file(recording_id)?;
        // It was there a moment ago.
        file::read(&path).map_err(|_| Error::TrackUnavailable)
    }

    /// The tracks that the queue, the playlists and the history have, and that are gone.
    pub fn missing(&self, page: Page) -> Result<Listing<MissingTrack>, Error> {
        let missing = self.shared.index.missing_tracks()?;
        Ok(page.of(missing.into_iter().map(|track| MissingTrack {
            identity_id: track.identity_id,
            title: track.title,
            artist: track.artist,
            album: track.album,
            duration_ms: track.duration_ms.map(unsigned),
            place: track.place,
            in_queue: track.in_queue,
            playlists: track.playlists,
            plays: track.plays,
            candidates: track.candidates,
        })))
    }

    /// The tracks that a missing one may be now, the most likely first.
    pub fn candidates(&self, identity_id: &str) -> Result<Candidates, Error> {
        let index = &self.shared.index;
        let mut candidates = Vec::new();
        for found in index.relink_candidates(identity_id)? {
            let path = index
                .locations(&found.track.id)?
                .iter()
                .find_map(|location| rules::file_path(&location.uri))
                .map(|path| path.to_string_lossy().into_owned());
            candidates.push(Candidate {
                track: track(&found.track),
                path,
                reason: match found.reason {
                    RelinkReason::Mbid => Reason::Mbid,
                    RelinkReason::AudioHash => Reason::AudioHash,
                    RelinkReason::Tags => Reason::Tags,
                    RelinkReason::Place => Reason::Place,
                    RelinkReason::Title => Reason::Title,
                    RelinkReason::FileName => Reason::FileName,
                },
            });
        }
        Ok(Candidates { candidates })
    }

    /// Makes the missing track be this one wherever it appears, in old commits too.
    /// Answers the new one. If it was the wrong one, it can be done again.
    pub fn relink(&self, identity_id: &str, recording_id: &str) -> Result<Track, Error> {
        let index = &self.shared.index;
        let row = index.track(recording_id)?.ok_or(Error::UnknownTrack)?;
        index.relink(identity_id, recording_id).map_err(|error| {
            tracing::error!(%error, "could not relink");
            Error::CannotRelink
        })?;
        Ok(track(&row))
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        self.stop(Duration::ZERO);
    }
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), Error> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(work)
        .map(drop)
        .map_err(|error| Error::Thread(error.to_string()))
}

/// Of the path that a [`Folder`] has.
fn folder_uri(path: &str) -> String {
    rules::file_uri(Path::new(path))
}

fn unsigned(number: i64) -> u64 {
    u64::try_from(number).unwrap_or(0)
}

/// Names that only differ in case and accents are of the same artist or album, as in the index:
/// the history may have another spelling than the library.
fn is_same(one: &str, other: &str) -> bool {
    one == other || fold(one.trim()) == fold(other.trim())
}

fn track(row: &TrackRow) -> Track {
    Track {
        recording_id: row.id.clone(),
        title: row.title.clone(),
        artist: row.artist.clone(),
        album: row.album.clone(),
        album_artist: row.album_artist.clone(),
        disc_no: row.disc_no,
        track_no: row.track_no,
        year: row.year,
        duration_ms: row.duration_ms.map(unsigned),
        codec: row.codec.clone(),
        bitrate: row.bitrate.and_then(|rate| u32::try_from(rate / 1000).ok()),
        sample_rate: row.sample_rate.and_then(|rate| u32::try_from(rate).ok()),
        added_at_ms: unsigned(row.added_at),
    }
}

impl Shared {
    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn watch(&self) -> MutexGuard<'_, Option<Watch>> {
        self.watch.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The folders of this machine, in the order they were added. A database that came
    /// from a phone also has sources of other kinds.
    fn folders(&self) -> Result<Vec<SourceRow>, LibraryError> {
        let mut sources = self.index.sources()?;
        sources.retain(|source| source.kind == SourceKind::File);
        Ok(sources)
    }

    fn tracks(&self) -> Result<Arc<Vec<Shelved>>, LibraryError> {
        // Locked until it is ready: a change meanwhile waits, and then drops it.
        let mut tracks = self.tracks.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tracks) = &*tracks {
            return Ok(Arc::clone(tracks));
        }
        let every = Arc::new(scan::every_track(&self.index)?);
        *tracks = Some(Arc::clone(&every));
        Ok(every)
    }

    fn forget_tracks(&self) {
        *self.tracks.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn tell_library(&self) -> Result<(), LibraryError> {
        let artists = self.index.artists()?;
        let tracks = artists.iter().map(|a| u64::from(a.track_count)).sum();
        (self.news)(News::Library(LibraryState { tracks }));
        Ok(())
    }

    /// With the lock held, so that nobody sees them out of order.
    fn tell_jobs(&self, jobs: &Jobs) {
        let running = jobs.running.iter().map(|scan| scan.job(JobState::Run));
        self.show_scans(running, jobs);
    }

    fn show_scans(&self, current: impl Iterator<Item = Job>, jobs: &Jobs) {
        let waiting = jobs.waiting.iter().map(|scan| scan.job(JobState::Wait));
        self.list
            .show(Owner::Scan, current.chain(waiting).collect());
    }

    fn echo(&self, text: String, level: Level) {
        (self.news)(News::Echo(Echo { text, level }));
    }

    fn scan(&self, asked: bool) -> Result<Asked, Error> {
        let mut jobs = self.jobs();
        if asked && jobs.running.is_some() {
            return Ok(Asked::AlreadyRunning);
        }
        if self.folders()?.is_empty() {
            return if asked {
                Err(Error::NoFolders)
            } else {
                Ok(Asked::Started)
            };
        }
        self.enqueue(&mut jobs, asked);
        Ok(Asked::Started)
    }

    fn enqueue(&self, jobs: &mut Jobs, asked: bool) {
        if let Some(waiting) = &mut jobs.waiting {
            waiting.asked |= asked;
            return;
        }
        jobs.waiting = Some(Scan {
            number: self.list.next_number(),
            asked,
            percent: None,
            cancelled: false,
        });
        // Otherwise it starts right away, and that is told.
        if jobs.running.is_some() {
            self.tell_jobs(jobs);
        }
        self.jobs_changed.notify_all();
    }

    /// The thread of the scans.
    fn work(&self) {
        loop {
            {
                let jobs = self.jobs();
                let mut jobs = self
                    .jobs_changed
                    .wait_while(jobs, |jobs| jobs.waiting.is_none() && !jobs.stopping)
                    .unwrap_or_else(PoisonError::into_inner);
                if jobs.stopping {
                    return;
                }
                jobs.running = jobs.waiting.take();
                self.tell_jobs(&jobs);
            }
            // A bug in one scan must not be the end of all of them.
            let result = catch_unwind(AssertUnwindSafe(|| {
                scan::scan(&self.index, &self.read, &self.folders()?, self)
            }))
            .unwrap_or_else(|_| Err(LibraryError::Database("o scan falhou".to_owned())));
            self.finish(result);
        }
    }

    fn finish(&self, result: Result<Option<Summary>, LibraryError>) {
        if matches!(result, Ok(Some(_)))
            && let Some(watch) = &mut *self.watch()
        {
            watch.forget_the_others();
        }
        // Unless it is known that nothing changed.
        if !matches!(&result, Ok(Some(summary)) if !summary.changed()) {
            self.forget_tracks();
            if let Err(error) = self.tell_library() {
                tracing::error!(%error, "could not count the tracks");
            }
        }
        // A folder in the network may not tell about its changes.
        (self.news)(News::LyricsFiles);
        let (asked, stopping) = {
            let mut jobs = self.jobs();
            let ended = jobs.running.take();
            if matches!(result, Ok(Some(_)))
                && let Some(scan) = &ended
            {
                self.show_scans(std::iter::once(scan.job(JobState::Done)), &jobs);
            }
            self.tell_jobs(&jobs);
            jobs.details_wanted = self.details.is_some();
            self.jobs_changed.notify_all();
            (ended.is_some_and(|scan| scan.asked), jobs.stopping)
        };
        match result {
            Ok(Some(summary)) => {
                // Without the paths, as everything in the log.
                tracing::info!(
                    added = summary.added,
                    updated = summary.updated,
                    removed = summary.removed,
                    unreadable = summary.unreadable,
                    offline = summary.offline.len(),
                    "scanned"
                );
                if asked || summary.changed() {
                    let (text, level) = describe(&summary);
                    self.echo(text, level);
                }
            }
            Ok(None) if stopping => {}
            Ok(None) => self.echo(": scan cancelado".to_owned(), Level::Warn),
            Err(error) => {
                tracing::error!(%error, "the scan failed");
                self.echo(format!("scan: {}", Error::from(error)), Level::Error);
            }
        }
    }
}

/// The audio hash.
impl Shared {
    /// Its thread. A scan comes first: it may change which files there are.
    fn work_on_details(&self) {
        loop {
            {
                let mut jobs = self
                    .jobs_changed
                    .wait_while(self.jobs(), |jobs| {
                        !jobs.stopping && (!jobs.details_wanted || jobs.scanning())
                    })
                    .unwrap_or_else(PoisonError::into_inner);
                if jobs.stopping {
                    return;
                }
                jobs.details_wanted = false;
                // Busy from here on, even before it is known if there is something to do.
                jobs.details = Some(Details {
                    number: 0,
                    percent: 0,
                    cancelled: false,
                });
            }
            let result = catch_unwind(AssertUnwindSafe(|| self.read_details()));
            match result {
                Ok(Ok(())) => {}
                // Nothing depends on this, and it is tried again after the next scan.
                Ok(Err(error)) => tracing::error!(%error, "could not keep the audio hashes"),
                Err(_) => tracing::error!("the job of the audio hash failed"),
            }
            let mut jobs = self.jobs();
            jobs.details = None;
            self.list.show(Owner::Details, Vec::new());
            self.jobs_changed.notify_all();
        }
    }

    /// Reads the files one at a time, with no lock held. What was read stays when it is
    /// stopped, and the next time goes on from there.
    fn read_details(&self) -> Result<(), LibraryError> {
        let Some(read) = &self.details else {
            return Ok(());
        };
        let mut pending = Vec::new();
        for folder in self.folders()? {
            let files = self.index.files_needing_details(&folder.id, u32::MAX)?;
            pending.push((folder.id, files));
        }
        let total: usize = pending.iter().map(|(_, files)| files.len()).sum();
        if total == 0 {
            return Ok(());
        }
        if let Some(details) = &mut self.jobs().details {
            details.number = self.list.next_number();
        }
        self.details_progress(0);
        let cancelled = || {
            let jobs = self.jobs();
            let killed = jobs.details.as_ref().is_some_and(|job| job.cancelled);
            // Also after a scan that came and went since the last time this was asked.
            jobs.stopping || killed || jobs.scanning() || jobs.details_wanted
        };
        let (mut done, mut hashed) = (0, 0);
        for (folder, files) in pending {
            for batch in files.chunks(DETAILS_BATCH) {
                let mut found = Vec::new();
                for file in batch {
                    if cancelled() {
                        break;
                    }
                    found.extend(read(file, &cancelled));
                    done += 1;
                    self.details_progress((done * 100 / total) as u8);
                }
                hashed += found
                    .iter()
                    .filter(|file| file.audio_hash.is_some())
                    .count();
                if !found.is_empty() && self.index.add_file_details(&folder, found)? > 0 {
                    // As a scan would.
                    self.forget_tracks();
                    self.tell_library()?;
                }
                if cancelled() {
                    tracing::info!(done, total, hashed, "the audio hash stopped");
                    return Ok(());
                }
            }
        }
        tracing::info!(total, hashed, "the audio hash ended");
        self.details_job(100, JobState::Done);
        Ok(())
    }

    fn details_progress(&self, percent: u8) {
        self.details_job(percent, JobState::Run);
    }

    fn details_job(&self, percent: u8, state: JobState) {
        let mut jobs = self.jobs();
        if let Some(details) = &mut jobs.details {
            details.percent = percent;
            let job = Job {
                number: details.number,
                kind: "audio hash".to_owned(),
                state,
                percent: Some(percent),
                killable: state != JobState::Done,
            };
            self.list.show(Owner::Details, vec![job]);
        }
    }
}

impl scan::Caller for Shared {
    fn cancelled(&self) -> bool {
        let jobs = self.jobs();
        jobs.stopping || jobs.running.as_ref().is_some_and(|scan| scan.cancelled)
    }

    fn visiting(&self, folder: &Path) {
        let watched = self
            .watch()
            .as_mut()
            .is_none_or(|watch| watch.visit(folder));
        if !watched {
            tracing::warn!("the limit of inotify was reached");
            let text = "só parte da biblioteca é vigiada (limite do inotify) · use :scan";
            self.echo(text.to_owned(), Level::Warn);
        }
    }

    fn progress(&self, percent: Option<u8>) {
        let mut jobs = self.jobs();
        if let Some(scan) = &mut jobs.running
            && scan.percent != percent
        {
            scan.percent = percent;
            self.tell_jobs(&jobs);
        }
    }
}

/// `: scan +12 ~1 -2`, with only the counts that are not zero.
fn describe(summary: &Summary) -> (String, Level) {
    let Summary {
        added,
        updated,
        removed,
        relinked,
        doubtful,
        unreadable,
        offline,
    } = summary;
    let mut text = ": scan".to_owned();
    for (sign, count) in [('+', added), ('~', updated), ('-', removed)] {
        if *count > 0 {
            text += &format!(" {sign}{count}");
        }
    }
    if *relinked > 0 {
        // Not how many: the core counts rows of the database, several for each track.
        text += BACK;
    }
    if *doubtful > 0 {
        text += &format!(" · {doubtful} em dúvida, :relink");
    }
    if *unreadable > 0 {
        text += &format!(" · sem tags legíveis: {unreadable}");
    }
    if !offline.is_empty() {
        text += &format!(" · fora do ar: {}", offline.join(", "));
    }
    if text == ": scan" {
        text += " · nada mudou";
    }
    let level = if *unreadable > 0 || !offline.is_empty() {
        Level::Warn
    } else {
        Level::Ok
    };
    (text, level)
}
