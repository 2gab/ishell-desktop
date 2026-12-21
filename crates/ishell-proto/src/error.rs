// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The errors ishell shows, with the same texts as ishell-android.

use std::fmt;

/// What went wrong with a command. `Display` is the text for the echo line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IshellError {
    /// `E32`: `:w` with no playlist checked out.
    NothingToWriteTo,
    /// `E37`: a checkout would discard changes to the playlist.
    UnsavedChanges,
    /// `E37`: the same for a loose queue, which `:w` can't save.
    UnsavedQueue,
    /// `E471`, with the command that lacks an argument (`stats top`).
    ArgumentRequired(String),
    /// `E474`, with the whole command (`stats fortnight`) or `key=value`.
    InvalidArgument(String),
    /// `E492`, with the text as it was typed, without the `:`.
    UnknownCommand(String),
    /// `E518`, with the key.
    UnknownOption(String),
    NoPlaylist,
    NothingToCommit,
    UnknownPlaylist,
    UnknownCommit,
    UnknownItem,
    UnknownTrack,
    DuplicatePlaylist,
    PlaylistCheckedOut,
    InvalidRange,
    Database(String),
}

impl IshellError {
    /// The number in `E37`, or `None` for the errors that don't have one.
    pub fn number(&self) -> Option<u16> {
        match self {
            Self::NothingToWriteTo => Some(32),
            Self::UnsavedChanges | Self::UnsavedQueue => Some(37),
            Self::ArgumentRequired(_) => Some(471),
            Self::InvalidArgument(_) => Some(474),
            Self::UnknownCommand(_) => Some(492),
            Self::UnknownOption(_) => Some(518),
            _ => None,
        }
    }
}

impl fmt::Display for IshellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(number) = self.number() {
            write!(f, "E{number}: ")?;
        }
        match self {
            Self::NothingToWriteTo => f.write_str("sem playlist ativa — use :branch <nome>"),
            Self::UnsavedChanges => f.write_str("No write since last change (add ! to override)"),
            Self::UnsavedQueue => f.write_str("fila não salva · :branch <nome> ou !"),
            Self::ArgumentRequired(command) => write!(f, "Argument required: {command}"),
            Self::InvalidArgument(argument) => write!(f, "Invalid argument: {argument}"),
            Self::UnknownCommand(raw) => write!(f, "Not an editor command: {raw}"),
            Self::UnknownOption(key) => write!(f, "Unknown option: {key}"),
            Self::NoPlaylist => f.write_str("sem playlist ativa"),
            Self::NothingToCommit => f.write_str("nada para commitar"),
            Self::UnknownPlaylist => f.write_str("playlist desconhecida"),
            Self::UnknownCommit => f.write_str("commit desconhecido"),
            Self::UnknownItem => f.write_str("item desconhecido"),
            Self::UnknownTrack => f.write_str("faixa desconhecida"),
            Self::DuplicatePlaylist => f.write_str("já existe uma playlist com esse nome"),
            Self::PlaylistCheckedOut => f.write_str("playlist com checkout feito — use a fila"),
            Self::InvalidRange => f.write_str("intervalo inválido"),
            Self::Database(detail) => write!(f, "erro de banco de dados: {detail}"),
        }
    }
}

impl std::error::Error for IshellError {}
