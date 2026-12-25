// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What `:import` would change, and what it and `:export` answer.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewParams {
    /// Absolute, or starting with `~/`.
    pub path: String,
}

/// What an import of this file would do. Nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    /// The file that was read.
    pub path: String,
    /// The version of ishell that made it.
    pub app: String,
    /// What is here now, and would leave.
    pub current: Contents,
    /// What would come in.
    pub file: Contents,
    /// The keys of the config that would change.
    pub config: Vec<ConfigChange>,
    /// The folders of this machine, which stay.
    pub folders: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contents {
    pub playlists: u32,
    /// Of every playlist.
    pub commits: u32,
    /// The tracks in the queue.
    pub queue: u32,
    /// The ones that count.
    pub plays: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigChange {
    pub key: String,
    pub from: String,
    pub to: String,
}

/// The output of `:export`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exported {
    pub path: String,
}

/// The output of `:import`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Imported {
    /// The copy of the database as it was before.
    pub backup: String,
}
