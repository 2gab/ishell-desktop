// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `:export` and `:import`, with the file and the rules of ishell-android: an import replaces
//! the database and the config, and merges nothing. See `docs/export.md`.

mod archive;
#[cfg(test)]
mod tests;

use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

use ishell_core::library::schema_version;
use ishell_proto::backup::Preview;
use ishell_proto::event::{Job, JobState};
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject};

use crate::config::{self, Config};
use crate::history::{self, History};
use crate::jobs::{JobList, Owner};
use crate::library::{self, Library, Staged, rules};
use crate::lyrics::Lyrics;
use crate::queue::{self, Queue};
use archive::Unpacked;

/// How many names with a number are tried for a file that is there already.
const MOST_NAMES: u32 = 1_000;

/// `Display` is the text for the echo line. The ones about the file are of ishell-android.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotAnExport,
    TooNew,
    Incomplete,
    TooBig,
    BadDatabase,
    BadConfig,
    /// Another one is running.
    Busy,
    RelativePath(String),
    NotAFile(String),
    AlreadyThere(String),
    /// What the system says about the files.
    Files(String),
    Library(library::Error),
    Queue(queue::Error),
    History(history::Error),
    Config(config::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnExport => f.write_str("não é um arquivo do :export"),
            Self::TooNew => f.write_str("feito por um ishell mais novo; atualize o ishell"),
            Self::Incomplete => f.write_str("o arquivo está incompleto"),
            Self::TooBig => f.write_str("não é um arquivo do :export: grande demais"),
            Self::BadDatabase => f.write_str("o banco do arquivo não abre"),
            Self::BadConfig => f.write_str("o config.toml do arquivo não abre"),
            Self::Busy => f.write_str("já há um export ou import em andamento"),
            Self::RelativePath(path) => library::Error::RelativePath(path.clone()).fmt(f),
            Self::NotAFile(path) => write!(f, "o arquivo não existe: {path}"),
            Self::AlreadyThere(path) => write!(f, "já existe, e não foi trocado: {path}"),
            Self::Files(reason) => f.write_str(reason),
            Self::Library(error) => error.fmt(f),
            Self::Queue(error) => error.fmt(f),
            Self::History(error) => error.fmt(f),
            Self::Config(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<library::Error> for Error {
    fn from(error: library::Error) -> Self {
        Self::Library(error)
    }
}

impl From<queue::Error> for Error {
    fn from(error: queue::Error) -> Self {
        Self::Queue(error)
    }
}

impl From<history::Error> for Error {
    fn from(error: history::Error) -> Self {
        Self::History(error)
    }
}

impl From<config::Error> for Error {
    fn from(error: config::Error) -> Self {
        Self::Config(error)
    }
}

impl From<Error> for ErrorObject {
    fn from(error: Error) -> Self {
        Self::new(ErrorCode::FAILED, error.to_string())
    }
}

/// What an import changes.
pub struct Parts<'a> {
    pub config: &'a Config,
    pub library: &'a Library,
    pub queue: &'a Queue,
    pub history: &'a History,
    pub lyrics: &'a Lyrics,
}

/// What an import did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// The database as it was.
    pub backup: PathBuf,
    /// What to say of the config, if there is anything. With an error, the database is the one of
    /// the file, and the config could not be changed.
    pub config: Result<Option<String>, config::Error>,
}

pub struct Backup {
    /// Where the database is.
    directory: PathBuf,
    home: Option<PathBuf>,
    /// One at a time.
    running: Mutex<()>,
}

/// What a file has, checked and in a directory of ours.
struct Opened {
    folder: Folder,
    staged: Staged,
    unpacked: Unpacked,
}

impl Backup {
    /// `directory` has the database. `home` is what `~` means in a path, and where an export
    /// goes without one.
    pub fn new(directory: PathBuf, home: Option<PathBuf>) -> Self {
        Self {
            directory,
            home,
            running: Mutex::default(),
        }
    }

    /// A path for the echo, which has to fit in a line.
    pub fn shown(&self, path: &Path) -> String {
        let inside = self
            .home
            .as_ref()
            .and_then(|home| path.strip_prefix(home).ok());
        match inside {
            Some(rest) => format!("~/{}", rest.display()),
            None => path.display().to_string(),
        }
    }

    /// Writes everything in a new file, and answers where. `typed` may be a folder, and then the
    /// name has the date.
    pub fn export(
        &self,
        library: &Library,
        config: &Config,
        typed: Option<&str>,
    ) -> Result<PathBuf, Error> {
        let _one = self.one_at_a_time()?;
        let mut work = Work::start(library.jobs(), "export");
        // Another ishell would refuse it.
        let config = config.whole()?;
        let (path, mut out) = self.create(library, typed)?;
        let written = (|| {
            let folder = Folder::new(self.directory.join("export.part"))?;
            let copy = folder.0.join(library::DATABASE);
            library.copy_to(&copy)?;
            let copy = File::open(copy).map_err(files)?;
            let size = copy.metadata().map_err(files)?.len();
            let progress = |done| work.at(done, size);
            archive::write(&mut out, schema_version(), &config, copy, progress).map_err(files)?;
            out.sync_all().map_err(files)
        })();
        if let Err(error) = written {
            // It was created here.
            let _ = fs::remove_file(&path);
            return Err(error);
        }
        work.done();
        Ok(path)
    }

    /// Creates the file of an export. One that is there is never replaced.
    fn create(&self, library: &Library, typed: Option<&str>) -> Result<(PathBuf, File), Error> {
        let folder = match typed {
            None => self.home.clone(),
            Some(typed) => {
                let path = self.path(typed)?;
                if !path.is_dir() {
                    return match create_new(&path) {
                        Ok(file) => Ok((path, file)),
                        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                            Err(Error::AlreadyThere(path.display().to_string()))
                        }
                        Err(error) => Err(cannot_write(&path, &error)),
                    };
                }
                Some(path)
            }
        };
        let folder = folder.ok_or_else(|| Error::RelativePath("~".to_owned()))?;
        let date = library.local_time("%Y-%m-%d")?;
        for number in 1..=MOST_NAMES {
            let name = match number {
                1 => format!("ishell-{date}.zip"),
                _ => format!("ishell-{date}-{number}.zip"),
            };
            let path = folder.join(name);
            match create_new(&path) {
                Ok(file) => return Ok((path, file)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(cannot_write(&path, &error)),
            }
        }
        Err(Error::AlreadyThere(folder.display().to_string()))
    }

    /// Reads and checks a file, and says what [`import`](Self::import) would do with it.
    pub fn preview(
        &self,
        library: &Library,
        config: &Config,
        typed: &str,
    ) -> Result<Preview, Error> {
        let _one = self.one_at_a_time()?;
        let path = self.path(typed)?;
        let opened = self.open(&path, &mut |_, _| {})?;
        Ok(Preview {
            path: path.display().to_string(),
            app: opened.unpacked.app,
            current: library.contents()?,
            file: opened.staged.contents()?,
            config: config.changes_of(&opened.unpacked.config)?,
            folders: library.machine()?.folders(),
        })
    }

    /// Puts what the file has in the place of the database and of the config, after a copy of the
    /// database. Until the last step nothing changes, and a file with anything wrong is refused.
    pub fn import(&self, parts: &Parts, typed: &str) -> Result<Imported, Error> {
        let Parts {
            config,
            library,
            queue,
            history,
            lyrics,
        } = parts;
        let _one = self.one_at_a_time()?;
        let mut work = Work::start(library.jobs(), "import");
        let path = self.path(typed)?;
        // Half for each: reading the file, and what comes after.
        let opened = self.open(&path, &mut |done, size| work.at(done, size * 2))?;
        let Opened {
            folder,
            staged,
            unpacked,
        } = opened;
        // Refused before anything changes.
        config.changes_of(&unpacked.config)?;
        work.at(60, 100);
        let renamed = staged.adopt(library.machine()?)?;
        // Closing it leaves everything in one file.
        drop(staged);
        work.at(80, 100);
        let time = library.local_time("%Y-%m-%d-%H%M%S")?;
        let name = format!("antes-do-import-{time}.sqlite3");
        let backup = self.directory.join(name);
        queue.replace(|| {
            // What was playing is of the history that leaves.
            history.settle();
            library.still(|| {
                library.copy_to(&backup)?;
                library.take_from(&folder.0.join(library::DATABASE))
            })
        })?;
        lyrics.rename(renamed);
        history.relinked();
        let config = config.import(&unpacked.config, self.shown(&backup));
        work.done();
        Ok(Imported { backup, config })
    }

    /// Nothing in use changes.
    fn open(&self, path: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<Opened, Error> {
        let missing = || Error::NotAFile(path.display().to_string());
        // Anything else could never end.
        if !path.is_file() {
            return Err(missing());
        }
        let file = File::open(path).map_err(files)?;
        let size = file.metadata().map_err(files)?.len();
        let folder = Folder::new(self.directory.join("import.part"))?;
        // The name is ours, and not one of the file.
        let database = folder.0.join(library::DATABASE);
        let mut out = create_new(&database).map_err(files)?;
        // Compressed, it is a few times smaller. It is only for the monitor.
        let about = size.saturating_mul(4).max(1);
        let progress = |done: u64| progress(done.min(about), about);
        let unpacked = archive::read(file, archive::LIMITS, &mut out, progress)?;
        config::file::read(&unpacked.config).map_err(|_| Error::BadConfig)?;
        drop(out);
        if schema_of(&database)? > schema_version() {
            return Err(Error::TooNew);
        }
        let staged = Staged::open(&database).map_err(|error| {
            tracing::warn!(%error, "the database of an export doesn't open");
            Error::BadDatabase
        })?;
        Ok(Opened {
            folder,
            staged,
            unpacked,
        })
    }

    fn path(&self, typed: &str) -> Result<PathBuf, Error> {
        rules::expand_home(typed, self.home.as_deref())
            .ok_or_else(|| Error::RelativePath(typed.to_owned()))
    }

    fn one_at_a_time(&self) -> Result<MutexGuard<'_, ()>, Error> {
        match self.running.try_lock() {
            Ok(guard) => Ok(guard),
            Err(TryLockError::Poisoned(poisoned)) => Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => Err(Error::Busy),
        }
    }
}

/// `user_version`, where the core counts its migrations. Read here, to say that the file is of a
/// newer version before anything opens it.
fn schema_of(database: &Path) -> Result<u32, Error> {
    let mut start = [0; 16];
    let mut version = [0; 4];
    File::open(database)
        .and_then(|mut file| {
            file.read_exact(&mut start)?;
            file.seek(SeekFrom::Start(60))?;
            file.read_exact(&mut version)
        })
        .map_err(|_| Error::BadDatabase)?;
    if &start != b"SQLite format 3\0" {
        return Err(Error::BadDatabase);
    }
    Ok(u32::from_be_bytes(version))
}

fn files(error: io::Error) -> Error {
    Error::Files(error.to_string())
}

fn cannot_write(path: &Path, error: &io::Error) -> Error {
    Error::Files(format!("não deu para gravar {}: {error}", path.display()))
}

/// The history and the names of the playlists are only for the owner.
fn create_new(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// A folder for a while. What a daemon that died left in it goes away first.
struct Folder(PathBuf);

impl Folder {
    fn new(path: PathBuf) -> Result<Self, Error> {
        match fs::remove_dir_all(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(files(error)),
            _ => {}
        }
        DirBuilder::new().mode(0o700).create(&path).map_err(files)?;
        Ok(Self(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The job in the monitor, for as long as this exists.
struct Work {
    list: Arc<JobList>,
    job: Job,
}

impl Work {
    fn start(list: Arc<JobList>, kind: &str) -> Self {
        let job = Job {
            number: list.next_number(),
            kind: kind.to_owned(),
            state: JobState::Run,
            percent: None,
            killable: false,
        };
        list.show(Owner::Backup, vec![job.clone()]);
        Self { list, job }
    }

    fn at(&mut self, done: u64, of: u64) {
        let percent = (done * 100).checked_div(of).map(|percent| percent as u8);
        if self.job.percent != percent {
            self.job.percent = percent;
            self.list.show(Owner::Backup, vec![self.job.clone()]);
        }
    }

    fn done(mut self) {
        (self.job.state, self.job.percent) = (JobState::Done, Some(100));
        self.list.show(Owner::Backup, vec![self.job.clone()]);
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        self.list.show(Owner::Backup, Vec::new());
    }
}
