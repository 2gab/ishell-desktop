// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the listening history answers. It keeps everything that played, and a play *counts*
//! when enough of the track was heard: every number here has only the ones that count.

use serde::{Deserialize, Serialize};

/// Something that played, whether it counts or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Play {
    /// Missing when the track has left the library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_id: Option<String>,
    pub title: String,
    /// The album artist or, without one, the artist.
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    /// In Unix milliseconds, as the end.
    pub started_at_ms: u64,
    pub ended_at_ms: u64,
    /// The time it was heard, without the pauses and what a seek skipped.
    pub played_ms: u64,
    /// The duration of the track.
    pub track_ms: u64,
    pub end: PlayEnd,
    pub counted: bool,
}

/// Why it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayEnd {
    /// The track got to its end.
    Completed,
    /// Someone went to another track.
    Skipped,
    /// It was interrupted, and nobody skipped it.
    Stopped,
    /// The track could not go on.
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackPlaysParams {
    pub recording_id: String,
}

/// The result of `history/track`. A track that is not known has no plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackPlays {
    pub plays: u32,
    /// When the last one started, in Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentParams {
    /// How many to answer: 100 without it, and never more than 500.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// The result of `history/recent`: each track once, the last played first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentTracks {
    pub tracks: Vec<RecentTrack>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentTrack {
    pub recording_id: String,
    pub title: String,
    /// The album artist or, without one, the artist.
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    /// How long the track is, if it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// When its last play that counts started, in Unix milliseconds.
    pub played_at_ms: u64,
}

/// The `output` of `:history clear`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cleared {
    /// How many plays were deleted, with the ones that didn't count.
    pub deleted: u32,
}
