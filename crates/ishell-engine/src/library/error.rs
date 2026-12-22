// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fmt;

use ishell_core::library::LibraryError;
use ishell_proto::error::IshellError;
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject};

/// `Display` is the text for the echo line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    RelativePath(String),
    FolderNotFound(String),
    NotAFolder(String),
    /// With what the system says about it.
    FolderUnreadable(String, String),
    /// The index keeps the folder as text.
    FolderNotUtf8(String),
    AlreadyInLibrary(String),
    /// The folder of the library that has it.
    InsideOther(String),
    /// The folder of the library that it has.
    ContainsOther(String),
    UnknownFolder(u32),
    NoFolders,
    /// The job that is in the way.
    ScanRunning(u32),
    UnknownJob(u32),
    /// It ends by itself.
    NotKillable(u32),
    UnknownTrack,
    /// None of its files is there now.
    TrackUnavailable,
    CannotRelink,
    Database(String),
    Thread(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RelativePath(path) => {
                write!(f, "use um caminho absoluto ou com ~/, e não: {path}")
            }
            Self::FolderNotFound(path) => write!(f, "a pasta não existe: {path}"),
            Self::NotAFolder(path) => write!(f, "não é uma pasta: {path}"),
            Self::FolderUnreadable(path, reason) => {
                write!(f, "não deu para ler a pasta {path}: {reason}")
            }
            Self::FolderNotUtf8(path) => {
                write!(f, "o caminho da pasta precisa ser UTF-8: {path}")
            }
            Self::AlreadyInLibrary(path) => write!(f, "a pasta já está na biblioteca: {path}"),
            Self::InsideOther(path) => write!(f, "já faz parte de uma pasta da biblioteca: {path}"),
            Self::ContainsOther(path) => {
                write!(f, "contém uma pasta da biblioteca, tire-a antes: {path}")
            }
            Self::UnknownFolder(number) => {
                write!(f, "não há pasta {number} na biblioteca · :library ls")
            }
            Self::NoFolders => f.write_str("biblioteca sem pastas · :library add <caminho>"),
            Self::ScanRunning(job) => write!(f, "scan em andamento · espere ou use :kill {job}"),
            Self::UnknownJob(number) => write!(f, "não há job {number}"),
            Self::NotKillable(number) => write!(f, "job {number} não pode ser parado"),
            Self::UnknownTrack => IshellError::UnknownTrack.fmt(f),
            Self::TrackUnavailable => f.write_str("faixa indisponível"),
            Self::CannotRelink => f.write_str("relink · não foi possível religar"),
            Self::Database(detail) => IshellError::Database(detail.clone()).fmt(f),
            Self::Thread(reason) => write!(f, "não deu para criar uma thread: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<LibraryError> for Error {
    fn from(error: LibraryError) -> Self {
        Self::Database(match error {
            LibraryError::Database(detail) => detail,
            LibraryError::UnknownScan => error.to_string(),
        })
    }
}

impl From<Error> for ErrorObject {
    fn from(error: Error) -> Self {
        Self::new(ErrorCode::FAILED, error.to_string())
    }
}
