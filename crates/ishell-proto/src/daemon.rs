// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a client has to know to find `ishelld`, or to start it.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

/// The exit status of an `ishelld` that found another one running. Whoever started it
/// should connect to the other.
pub const EXIT_ALREADY_RUNNING: u8 = 3;

/// The longest line the daemon reads, without the line break.
pub const MAX_LINE_BYTES: usize = 1024 * 1024;

/// The directory of the socket, from the value of `XDG_RUNTIME_DIR`. There is no
/// fallback: any other place could be open to other users.
pub fn directory(xdg_runtime_dir: Option<OsString>) -> Result<PathBuf, RuntimeDirError> {
    match xdg_runtime_dir.map(PathBuf::from) {
        None => Err(RuntimeDirError::Missing),
        Some(path) if path.as_os_str().is_empty() => Err(RuntimeDirError::Missing),
        Some(path) if !path.is_absolute() => Err(RuntimeDirError::Relative(path)),
        Some(path) => Ok(path.join("ishell")),
    }
}

pub fn socket(directory: &Path) -> PathBuf {
    directory.join("ishelld.sock")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeDirError {
    Missing,
    Relative(PathBuf),
}

impl fmt::Display for RuntimeDirError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => f.write_str(
                "XDG_RUNTIME_DIR não está definido: o ishell precisa dele para o socket do ishelld",
            ),
            Self::Relative(path) => write!(
                f,
                "XDG_RUNTIME_DIR precisa ser um caminho absoluto: {}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for RuntimeDirError {}
