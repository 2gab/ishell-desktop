// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The directory of the daemon, its lock and its socket.

use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use ishell_proto::daemon;
use tokio::net::UnixListener;

#[derive(Debug)]
pub enum StartError {
    AlreadyRunning,
    Failed(String),
}

impl StartError {
    pub fn failed(what: impl fmt::Display, error: impl fmt::Display) -> Self {
        Self::Failed(format!("{what}: {error}"))
    }
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRunning => f.write_str("já existe um ishelld rodando"),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

/// The right to be the only daemon, for as long as this value lives.
pub struct Place {
    socket: PathBuf,
    /// The kernel releases the lock when the process ends, however it ends. The file
    /// stays: deleting it would let two daemons lock two different files.
    _lock: File,
}

impl Place {
    pub fn take() -> Result<Self, StartError> {
        let directory = daemon::directory(std::env::var_os("XDG_RUNTIME_DIR"))
            .map_err(|error| StartError::Failed(error.to_string()))?;
        private_directory(&directory, false)?;

        let path = directory.join("ishelld.lock");
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)
            .map_err(|error| StartError::failed(path.display(), error))?;
        match lock.try_lock() {
            Ok(()) => Ok(Self {
                socket: daemon::socket(&directory),
                _lock: lock,
            }),
            Err(TryLockError::WouldBlock) => Err(StartError::AlreadyRunning),
            Err(TryLockError::Error(error)) => Err(StartError::failed(path.display(), error)),
        }
    }

    /// Opens the socket. With the lock taken, one that is already there was left by a
    /// daemon that died.
    pub fn listen(&self) -> Result<UnixListener, StartError> {
        let failed = |error| StartError::failed(self.socket.display(), error);
        if fs::symlink_metadata(&self.socket).is_ok_and(|data| data.file_type().is_socket()) {
            fs::remove_file(&self.socket).map_err(failed)?;
            tracing::warn!("replaced the socket of a daemon that died");
        }
        let listener = UnixListener::bind(&self.socket).map_err(failed)?;
        // Until here, the directory is what keeps other users out.
        fs::set_permissions(&self.socket, Permissions::from_mode(0o600)).map_err(failed)?;
        Ok(listener)
    }

    pub fn remove_socket(&self) {
        if let Err(error) = fs::remove_file(&self.socket) {
            tracing::warn!(%error, "could not remove the socket");
        }
    }
}

/// Makes sure that `path` is a directory only this user can open. It fails if the
/// directory belongs to someone else.
pub fn private_directory(path: &Path, parents: bool) -> Result<(), StartError> {
    let failed = |error| StartError::failed(path.display(), error);
    match DirBuilder::new()
        .mode(0o700)
        .recursive(parents)
        .create(path)
    {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(failed(error)),
        _ => {}
    }
    fs::set_permissions(path, Permissions::from_mode(0o700)).map_err(failed)
}
