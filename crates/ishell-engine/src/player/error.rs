// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fmt;
use std::io;

use ishell_proto::jsonrpc::{ErrorCode, ErrorObject};

/// `Display` is the text for the echo line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NothingLoaded,
    FileNotFound,
    /// With what the system says about it.
    Unreadable(String),
    Unsupported,
    Corrupted,
    NotSeekable,
    /// With what the audio system says about it.
    Output(String),
    /// A bug, or a device that never answers.
    NoAnswer,
    /// What could not be played, and why.
    Track(String, Box<Error>),
}

impl Error {
    pub fn from_io(error: &io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::FileNotFound,
            // The decoder read past what there is.
            io::ErrorKind::UnexpectedEof => Self::Corrupted,
            _ => Self::Unreadable(error.to_string()),
        }
    }

    pub fn of(self, title: &str) -> Self {
        Self::Track(title.to_owned(), Box::new(self))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NothingLoaded => f.write_str("nada tocando"),
            Self::FileNotFound => f.write_str("o arquivo não existe"),
            Self::Unreadable(reason) => write!(f, "não deu para ler o arquivo: {reason}"),
            Self::Unsupported => f.write_str("formato sem suporte"),
            Self::Corrupted => f.write_str("arquivo corrompido"),
            Self::NotSeekable => f.write_str("não dá para mudar de ponto neste arquivo"),
            Self::Output(reason) => write!(f, "sem saída de áudio: {reason}"),
            Self::NoAnswer => f.write_str("o áudio não respondeu; veja o log do ishelld"),
            Self::Track(title, reason) => write!(f, "não deu para tocar {title}: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<Error> for ErrorObject {
    fn from(error: Error) -> Self {
        Self::new(ErrorCode::FAILED, error.to_string())
    }
}
