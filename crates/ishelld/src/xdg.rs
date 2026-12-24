// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where the files of the daemon go, and the ones it creates in the first run.

use std::fs::{DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;

use crate::place::{StartError, private_directory};

/// The names of the files are the same as on Android.
const DATABASE: &str = "library.sqlite3";
const CONFIG: &str = "config.toml";
const LYRICS_OFFSETS: &str = "lyrics_offsets.tsv";

/// What ishell-android writes first in a new config. Without a key, it has its default.
const EMPTY_CONFIG: &str = "schema_version = 1\n";

/// The `ishell` directory in the one that `variable` has or, without it, in `fallback`,
/// which is relative to the home.
pub fn directory(variable: &str, fallback: &str) -> Result<PathBuf, StartError> {
    absolute(variable)
        .or_else(|| Some(home()?.join(fallback)))
        .map(|directory| directory.join("ishell"))
        .ok_or_else(|| {
            StartError::Failed(format!(
                "sem {variable} nem HOME, não há onde gravar os arquivos do ishell"
            ))
        })
}

pub fn home() -> Option<PathBuf> {
    absolute("HOME")
}

/// The specification says to ignore a relative path.
fn absolute(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The path of the database, in a directory that exists. The core creates the file.
pub fn database() -> Result<PathBuf, StartError> {
    data_file(DATABASE)
}

/// The offset of the lyrics of each track. Next to the database, since the ids are of it.
pub fn lyrics_offsets() -> Result<PathBuf, StartError> {
    data_file(LYRICS_OFFSETS)
}

fn data_file(name: &str) -> Result<PathBuf, StartError> {
    let directory = directory("XDG_DATA_HOME", ".local/share")?;
    private_directory(&directory, true)?;
    Ok(directory.join(name))
}

/// What the daemon remembers from one run to the next. The log is in the same directory,
/// and creates it.
pub fn state() -> Result<PathBuf, StartError> {
    state_file("state.toml")
}

/// What is playing, for the history. The name is the same as on Android.
pub fn checkpoint() -> Result<PathBuf, StartError> {
    state_file("play-checkpoint.txt")
}

fn state_file(name: &str) -> Result<PathBuf, StartError> {
    Ok(directory("XDG_STATE_HOME", ".local/state")?.join(name))
}

/// The path of the config, created if there is none. One that exists is not touched, nor
/// the permissions of its directory: it may be a link to somewhere else.
pub fn config() -> Result<PathBuf, StartError> {
    let directory = directory("XDG_CONFIG_HOME", ".config")?;
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&directory)
        .map_err(|error| StartError::failed(directory.display(), error))?;
    let path = directory.join(CONFIG);
    let created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut file| file.write_all(EMPTY_CONFIG.as_bytes()));
    match created {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => {
            Err(StartError::failed(path.display(), error))
        }
        _ => Ok(path),
    }
}
