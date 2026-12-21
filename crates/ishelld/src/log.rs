// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ishelld.log`, in the state directory. When it is full it becomes `ishelld.log.1`,
//! in place of the previous one.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::place::{StartError, private_directory};

const MAX_BYTES: u64 = 1024 * 1024;

pub fn start(level: tracing::Level) -> Result<(), StartError> {
    let directory = directory()?;
    private_directory(&directory, true)?;
    let path = directory.join("ishelld.log");
    let file = LogFile::open(path.clone(), MAX_BYTES)
        .map_err(|error| StartError::failed(path.display(), error))?;
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_ansi(false)
        // It would go to stderr with a panic if nobody is there to read it.
        .log_internal_errors(false)
        .with_writer(Mutex::new(file))
        .init();
    std::panic::set_hook(Box::new(|panic| tracing::error!("{panic}")));
    Ok(())
}

fn directory() -> Result<PathBuf, StartError> {
    // The specification says to ignore a relative path.
    let absolute = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    absolute("XDG_STATE_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".local/state")))
        .map(|state| state.join("ishell"))
        .ok_or_else(|| {
            StartError::Failed("sem XDG_STATE_HOME nem HOME, não há onde gravar o log".to_owned())
        })
}

struct LogFile {
    path: PathBuf,
    file: File,
    size: u64,
    max: u64,
}

impl LogFile {
    fn open(path: PathBuf, max: u64) -> io::Result<Self> {
        let file = append(&path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path,
            file,
            size,
            max,
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        let mut previous = self.path.clone().into_os_string();
        previous.push(".1");
        fs::rename(&self.path, previous)?;
        self.file = append(&self.path)?;
        self.size = 0;
        Ok(())
    }
}

fn append(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)
}

impl Write for LogFile {
    /// Each call is one whole entry, so an entry is never split between two files.
    fn write(&mut self, entry: &[u8]) -> io::Result<usize> {
        if self.size > 0 && self.size + entry.len() as u64 > self.max {
            self.rotate()?;
        }
        let written = self.file.write(entry)?;
        self.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_log_replaces_the_previous_one() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("ishelld.log");
        let mut log = LogFile::open(path.clone(), 10).unwrap();
        for entry in ["first\n", "second\n", "third\n"] {
            log.write_all(entry.as_bytes()).unwrap();
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "third\n");
        let previous = directory.path().join("ishelld.log.1");
        assert_eq!(fs::read_to_string(&previous).unwrap(), "second\n");

        // What was there counts after a restart.
        let mut log = LogFile::open(path.clone(), 10).unwrap();
        log.write_all(b"fourth\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "fourth\n");
        assert_eq!(fs::read_to_string(&previous).unwrap(), "third\n");
    }
}
