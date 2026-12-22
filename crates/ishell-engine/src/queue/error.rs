// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fmt;

use ishell_core::playlist::PlaylistError;
use ishell_proto::error::IshellError;
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject};
use serde_json::json;

use crate::{library, player};

/// `Display` is the text for the echo line, the same as on ishell-android.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Ishell(IshellError),
    /// The queue is at this revision, and not at the one that was sent.
    Stale(u64),
    /// No playlist or commit with this name.
    TargetNotFound(String),
    PlaylistNotFound(String),
    Library(library::Error),
    Player(player::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ishell(error) => error.fmt(f),
            Self::Stale(_) => f.write_str("a fila mudou"),
            Self::TargetNotFound(target) => write!(f, "{target} não encontrado"),
            Self::PlaylistNotFound(name) => write!(f, "{name} não encontrada"),
            Self::Library(error) => error.fmt(f),
            Self::Player(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<IshellError> for Error {
    fn from(error: IshellError) -> Self {
        Self::Ishell(error)
    }
}

impl From<library::Error> for Error {
    fn from(error: library::Error) -> Self {
        Self::Library(error)
    }
}

impl From<player::Error> for Error {
    fn from(error: player::Error) -> Self {
        Self::Player(error)
    }
}

impl From<PlaylistError> for Error {
    fn from(error: PlaylistError) -> Self {
        Self::Ishell(match error {
            PlaylistError::Database(detail) => IshellError::Database(detail),
            PlaylistError::DirtyWorktree => IshellError::UnsavedChanges,
            PlaylistError::DetachedWorktree => IshellError::NothingToWriteTo,
            PlaylistError::NoChanges => IshellError::NothingToCommit,
            PlaylistError::UnknownItem => IshellError::UnknownItem,
            PlaylistError::UnknownPlaylist => IshellError::UnknownPlaylist,
            PlaylistError::UnknownCommit => IshellError::UnknownCommit,
            PlaylistError::UnknownRecording => IshellError::UnknownTrack,
            PlaylistError::DuplicateName => IshellError::DuplicatePlaylist,
            PlaylistError::PlaylistCheckedOut => IshellError::PlaylistCheckedOut,
            PlaylistError::InvalidRange => IshellError::InvalidRange,
        })
    }
}

impl From<Error> for ErrorObject {
    fn from(error: Error) -> Self {
        match error {
            Error::Ishell(error) => error.into(),
            Error::Library(error) => error.into(),
            Error::Player(error) => error.into(),
            Error::Stale(rev) => Self::new(ErrorCode::STALE_REVISION, error.to_string())
                .with_data(json!({ "rev": rev })),
            Error::TargetNotFound(_) | Error::PlaylistNotFound(_) => {
                Self::new(ErrorCode::FAILED, error.to_string())
            }
        }
    }
}
