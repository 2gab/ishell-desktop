// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What `ishelld` and its interfaces say to each other: messages, command
//! contracts and the `:` parser. The format is described in `docs/protocol.md`.
//!
//! No audio, no database, no terminal code and no I/O in here.

pub mod backup;
pub mod command;
pub mod config;
pub mod daemon;
pub mod error;
pub mod event;
pub mod history;
pub mod jsonrpc;
pub mod library;
pub mod method;
pub mod playlist;
pub mod stats;
