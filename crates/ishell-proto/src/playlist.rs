// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What `playlist/list` and the commands of the playlists answer. A playlist is a name on
//! a commit, as a branch of git.

use serde::{Deserialize, Serialize};

/// The result of `playlist/list`, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlists {
    pub playlists: Vec<Playlist>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub tracks: u32,
    /// The short hash of the last commit, 5 characters.
    pub head: String,
    /// In Unix milliseconds.
    pub updated_at_ms: u64,
    pub checked_out: bool,
}

/// The `output` of `:log` and the result of `playlist/log`, the last commit first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commits {
    pub commits: Vec<Commit>,
}

/// Also the `output` of `:w`, and of an `:add-to` that made a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commit {
    pub id: String,
    /// What `:co` takes, 5 characters.
    pub short: String,
    pub message: String,
    /// In Unix milliseconds.
    pub created_at_ms: u64,
    pub added: u32,
    pub removed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffParams {
    /// As in `:co`: the name of a playlist, or the short hash of a commit of the current
    /// one.
    pub target: String,
}

/// The `output` of `:diff` and the result of `playlist/diff`: what the other playlist has and the current one doesn't is
/// `added`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diff {
    pub lines: Vec<DiffLine>,
    /// How many tracks are the same in both.
    pub unchanged: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiffLine {
    pub kind: Change,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Added,
    Removed,
    Moved,
}

impl Diff {
    pub fn count(&self, kind: Change) -> usize {
        self.lines.iter().filter(|line| line.kind == kind).count()
    }
}
