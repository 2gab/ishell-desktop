// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The folders of the library and what is in them.
//!
//! The index is the database of `ishell-core`. Here is what fills it: one scan at a
//! time, in a thread of its own, as a job that everyone can follow and stop.

mod error;
pub mod rules;
mod scan;
pub mod tags;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
mod watch;

use std::fs;
use std::io::ErrorKind;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use ishell_core::library::{
    Library as Index, LibraryError, SourceDescriptor, SourceKind, SourceRow, TrackRow,
};
use ishell_proto::event::{Echo, Job, JobState, JobsState, Level, LibraryState};
use ishell_proto::library::{Album, Artist, Counts, Folder, Listing, Page, Track};

use crate::News;
pub use error::Error;
use rules::Overlap;
use scan::{Reader, Summary};
use watch::Watch;

type Listener = dyn Fn(News) + Send + Sync;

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
    news: Box<Listener>,
    /// Held while the list of folders changes, so that no scan starts meanwhile.
    jobs: Mutex<Jobs>,
    jobs_changed: Condvar,
    /// Only the scan uses it. `None` if the system can't watch folders.
    watch: Mutex<Option<Watch>>,
    /// Every track, in memory: the core has no search. Made when someone needs it, and
    /// dropped when the index changes.
    tracks: Mutex<Option<Arc<Vec<TrackRow>>>>,
}

#[derive(Default)]
struct Jobs {
    last_number: u32,
    running: Option<Scan>,
    /// What was asked for during a scan, all in one.
    waiting: Option<Scan>,
    stopping: bool,
    stopped: bool,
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
        let read = Box::new(tags::read);
        Self::open_with(database, home, watch::QUIET, read, Box::new(news))
    }

    fn open_with(
        database: &Path,
        home: Option<PathBuf>,
        quiet: Duration,
        read: Box<Reader>,
        news: Box<Listener>,
    ) -> Result<Self, Error> {
        let database = database
            .to_str()
            .ok_or_else(|| Error::Database("o caminho precisa ser UTF-8".to_owned()))?;
        let (changed, changes) = mpsc::channel();
        let watch = Watch::new(changed)
            .inspect_err(|error| tracing::warn!(kind = ?error.kind, "can't watch folders"))
            .ok();
        let shared = Arc::new(Shared {
            index: Index::open(database)?,
            read,
            news,
            jobs: Mutex::default(),
            jobs_changed: Condvar::new(),
            watch: Mutex::new(watch),
            tracks: Mutex::default(),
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
        let worker = Arc::clone(&shared);
        spawn("scan", move || worker.work())?;
        Ok(Self { shared, home })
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
                let inside = |track: &&TrackRow| rules::is_inside(&track.uri, &uri);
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
        Err(Error::UnknownJob(number))
    }

    /// Whether there is a scan running or about to.
    pub fn is_busy(&self) -> bool {
        let jobs = self.shared.jobs();
        jobs.running.is_some() || jobs.waiting.is_some()
    }

    /// Stops the scan and waits for it, up to `patience`. No other starts.
    pub fn stop(&self, patience: Duration) {
        let mut jobs = self.shared.jobs();
        jobs.stopping = true;
        self.shared.jobs_changed.notify_all();
        let waited = self
            .shared
            .jobs_changed
            .wait_timeout_while(jobs, patience, |jobs| !jobs.stopped);
        drop(waited);
    }

    pub fn counts(&self) -> Result<Counts, Error> {
        let artists = self.shared.index.artists()?;
        let durations = self.shared.tracks()?;
        let durations = durations.iter().filter_map(|track| track.duration_ms);
        Ok(Counts {
            folders: self.shared.folders()?.len() as u32,
            artists: artists.len() as u32,
            albums: artists.iter().map(|artist| artist.album_count).sum(),
            tracks: artists.iter().map(|artist| artist.track_count).sum(),
            duration_ms: durations.map(unsigned).sum(),
        })
    }

    pub fn artists(&self, page: Page) -> Result<Listing<Artist>, Error> {
        let artists = self.shared.index.artists()?.into_iter();
        Ok(page.of(artists.map(|row| Artist {
            name: row.name,
            albums: row.album_count,
            tracks: row.track_count,
        })))
    }

    pub fn albums(&self, artist: &str, page: Page) -> Result<Listing<Album>, Error> {
        let albums = self.shared.index.albums(artist)?.into_iter();
        Ok(page.of(albums.map(|row| Album {
            title: row.title,
            year: row.year,
            tracks: row.track_count,
            duration_ms: unsigned(row.duration_ms),
        })))
    }

    pub fn tracks(
        &self,
        artist: &str,
        album: Option<&str>,
        page: Page,
    ) -> Result<Listing<Track>, Error> {
        let tracks = self.shared.index.tracks(artist, album)?;
        Ok(page.of(tracks.iter().map(track)))
    }

    /// The tracks that have every word of `query`, by artist, album and number.
    pub fn search(&self, query: &str, page: Page) -> Result<Listing<Track>, Error> {
        let query = rules::fold(query);
        let words: Vec<_> = query.split_whitespace().collect();
        if words.is_empty() {
            return Ok(page.of(std::iter::empty()));
        }
        let tracks = self.shared.tracks()?;
        let found: Vec<_> = tracks
            .iter()
            .filter(|track| {
                let fields = [&track.artist, &track.album, &track.album_artist];
                let mut text = rules::fold(&track.title);
                for field in fields.into_iter().flatten() {
                    text.push('\n');
                    text.push_str(&rules::fold(field));
                }
                words.iter().all(|word| text.contains(word))
            })
            .collect();
        Ok(page.of(found.into_iter().map(track)))
    }

    /// The last tracks added, newest first.
    pub fn recent(&self, page: Page) -> Result<Listing<Track>, Error> {
        let tracks = self.shared.tracks()?;
        let mut tracks: Vec<_> = tracks.iter().collect();
        tracks.sort_by_key(|track| std::cmp::Reverse(track.added_at));
        Ok(page.of(tracks.into_iter().map(track)))
    }
}

impl Library {
    /// A track and the file to play it from.
    pub fn file(&self, recording_id: &str) -> Result<(Track, PathBuf), Error> {
        let index = &self.shared.index;
        let row = index.track(recording_id)?.ok_or(Error::UnknownTrack)?;
        // The same track may be in more than one folder, and one of them on a disk that is
        // out.
        let path = index
            .locations(recording_id)?
            .into_iter()
            .filter(|location| location.source_kind == SourceKind::File)
            .filter_map(|location| rules::file_path(&location.uri))
            .find(|path| path.is_file())
            .ok_or(Error::TrackUnavailable)?;
        Ok((track(&row), path))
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

fn unsigned(number: i64) -> u64 {
    u64::try_from(number).unwrap_or(0)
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

    fn tracks(&self) -> Result<Arc<Vec<TrackRow>>, LibraryError> {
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
        let waiting = jobs.waiting.iter().map(|scan| scan.job(JobState::Wait));
        let jobs = running.chain(waiting).collect();
        (self.news)(News::Jobs(JobsState { jobs }));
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
        jobs.last_number += 1;
        jobs.waiting = Some(Scan {
            number: jobs.last_number,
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
                    jobs.stopped = true;
                    self.jobs_changed.notify_all();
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
        let (asked, stopping) = {
            let mut jobs = self.jobs();
            let ended = jobs.running.take();
            if matches!(result, Ok(Some(_)))
                && let Some(scan) = &ended
            {
                let waiting = jobs.waiting.iter().map(|scan| scan.job(JobState::Wait));
                let done = std::iter::once(scan.job(JobState::Done));
                let jobs = done.chain(waiting).collect();
                (self.news)(News::Jobs(JobsState { jobs }));
            }
            self.tell_jobs(&jobs);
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

/// As ishell-android writes it: `: scan +12 ~1 -2`.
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
    let mut text = format!(": scan +{added} ~{updated} -{removed}");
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
    let level = if *unreadable > 0 || !offline.is_empty() {
        Level::Warn
    } else {
        Level::Ok
    };
    (text, level)
}
