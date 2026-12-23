// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the daemon tells its subscribers, by topic.
//!
//! These are the minimum each topic needs. A new field is optional, so that an
//! older client keeps working.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::history::Play;
use crate::jsonrpc::{ErrorCode, ErrorObject, Notification};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Topic {
    Player,
    Queue,
    Playlist,
    Library,
    Jobs,
    History,
    Lyrics,
    Config,
    Echo,
    Viz,
    Levels,
    Monitor,
}

impl Topic {
    pub const ALL: [Self; 12] = [
        Self::Player,
        Self::Queue,
        Self::Playlist,
        Self::Library,
        Self::Jobs,
        Self::History,
        Self::Lyrics,
        Self::Config,
        Self::Echo,
        Self::Viz,
        Self::Levels,
        Self::Monitor,
    ];

    /// As it is written in the messages.
    pub fn name(self) -> &'static str {
        match self {
            Self::Player => "player",
            Self::Queue => "queue",
            Self::Playlist => "playlist",
            Self::Library => "library",
            Self::Jobs => "jobs",
            Self::History => "history",
            Self::Lyrics => "lyrics",
            Self::Config => "config",
            Self::Echo => "echo",
            Self::Viz => "viz",
            Self::Levels => "levels",
            Self::Monitor => "monitor",
        }
    }

    /// `viz`, `levels` and `monitor` are streams of frames: a lost one is not asked for again,
    /// and `state/get` doesn't have them.
    pub fn is_stream(self) -> bool {
        matches!(self, Self::Viz | Self::Levels | Self::Monitor)
    }
}

/// A payload with the revision of its topic, which grows by one with every event. A
/// gap means a lost event: ask for the state again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Rev<T> {
    pub rev: u64,
    #[serde(flatten)]
    pub state: T,
}

impl<T: Clone> Rev<T> {
    /// Replaces the state, and answers it with its new revision.
    pub fn next(&mut self, state: T) -> Self {
        self.rev += 1;
        self.state = state;
        self.clone()
    }
}

/// One event. As JSON it is the `method` and the `params` of a notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params")]
pub enum Event {
    #[serde(rename = "event/player")]
    Player(Rev<PlayerState>),
    #[serde(rename = "event/queue")]
    Queue(Rev<QueueState>),
    #[serde(rename = "event/playlist")]
    Playlist(Rev<PlaylistState>),
    #[serde(rename = "event/library")]
    Library(Rev<LibraryState>),
    #[serde(rename = "event/jobs")]
    Jobs(Rev<JobsState>),
    #[serde(rename = "event/history")]
    History(Rev<HistoryState>),
    #[serde(rename = "event/lyrics")]
    Lyrics(Rev<LyricsState>),
    #[serde(rename = "event/config")]
    Config(Rev<ConfigState>),
    #[serde(rename = "event/echo")]
    Echo(Rev<Echo>),
    #[serde(rename = "event/viz")]
    Viz(Rev<VizFrame>),
    #[serde(rename = "event/levels")]
    Levels(Rev<LevelsFrame>),
    #[serde(rename = "event/monitor")]
    Monitor(Rev<MonitorFrame>),
}

impl Event {
    pub fn topic(&self) -> Topic {
        match self {
            Self::Player(_) => Topic::Player,
            Self::Queue(_) => Topic::Queue,
            Self::Playlist(_) => Topic::Playlist,
            Self::Library(_) => Topic::Library,
            Self::Jobs(_) => Topic::Jobs,
            Self::History(_) => Topic::History,
            Self::Lyrics(_) => Topic::Lyrics,
            Self::Config(_) => Topic::Config,
            Self::Echo(_) => Topic::Echo,
            Self::Viz(_) => Topic::Viz,
            Self::Levels(_) => Topic::Levels,
            Self::Monitor(_) => Topic::Monitor,
        }
    }

    pub fn to_notification(&self) -> Notification {
        match serde_json::to_value(self) {
            Ok(Value::Object(mut fields)) => match fields.remove("method") {
                Some(Value::String(method)) => Notification {
                    method,
                    params: fields.remove("params"),
                },
                _ => unreachable!("Event is tagged by method"),
            },
            _ => unreachable!("Event is an object with string keys"),
        }
    }

    /// Fails for a topic or a payload this version doesn't know. A client ignores
    /// those.
    pub fn from_notification(notification: Notification) -> Result<Self, ErrorObject> {
        let Notification { method, params } = notification;
        serde_json::from_value(serde_json::json!({"method": method, "params": params}))
            .map_err(|error| ErrorObject::new(ErrorCode::INVALID_PARAMS, error.to_string()))
    }
}

/// The position is not sent as it moves: while playing, it is `position_ms` plus the
/// time since `at_ms`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerState {
    pub playing: bool,
    /// Neither playing nor paused: at the start, with the file closed. Never along with
    /// `playing`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    pub position_ms: u64,
    /// When the position was read, in Unix milliseconds.
    pub at_ms: u64,
    /// The current track. Without one, nothing is loaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<QueueItem>,
    /// What plays when the current track ends, with what repeats and what is shuffled.
    /// Missing at the end of the queue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<QueueItem>,
    /// 0 to 100. The volume of ishell, not of the system.
    pub volume: u8,
    pub repeat: Repeat,
    pub shuffle: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueState {
    pub items: Vec<QueueItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueItem {
    /// This place in the queue. The same track twice has two.
    pub item_id: String,
    /// Local to this machine. Missing when the track has left the library: the item
    /// stays, but can't play.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_id: Option<String>,
    /// Only when the track has left the library: what `library/candidates` and `relink`
    /// take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_id: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistState {
    /// The playlist checked out. Without one, the queue is loose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_out: Option<PlaylistHead>,
    /// The queue has changes that were not saved. A loose queue is dirty when it was
    /// edited by hand.
    pub dirty: bool,
    /// The short hash of the commit that `:co` put in the loose queue, while it is as it
    /// came.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// What `:w` would save. A loose queue has none, and neither has a new order.
    #[serde(default, skip_serializing_if = "Changes::is_empty")]
    pub changes: Changes,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changes {
    /// The `item_id` of what is in the queue and not in the last commit.
    pub added: Vec<String>,
    /// What is in the last commit and not in the queue, in its order.
    pub removed: Vec<RemovedItem>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedItem {
    pub item_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    /// The item of the queue that it came after. Missing if it was before all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistHead {
    pub id: String,
    pub name: String,
    /// The short hash of the last commit, 5 characters.
    pub head: String,
}

/// Only says that the library changed; what is in it is asked for with `library/*`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryState {
    pub tracks: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobsState {
    pub jobs: Vec<Job>,
    /// The last one of each kind that got to its end and is no longer in `jobs`, the newest
    /// first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub done: Vec<Job>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    /// What `:kill` takes.
    pub number: u32,
    /// `scan`, `autosave`…
    pub kind: String,
    pub state: JobState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    pub killable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Run,
    Wait,
    Done,
}

/// There is a new one when something that played is recorded, when the history is cleared
/// and when its plays go to another track. What is in it is asked for with `history/*`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryState {
    /// How many plays count, in all.
    pub plays: u32,
    /// The last thing that played, even if it doesn't count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Play>,
}

/// The lyrics of the current track.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_id: Option<String>,
    pub lines: Vec<LyricsLine>,
    /// What `:lyrics offset` set for this track.
    pub offset_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsLine {
    /// Missing in lyrics that are not synced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    pub text: String,
}

/// Every key, with its value as `:set` writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigState {
    pub values: BTreeMap<String, String>,
    /// What is wrong with the file, or ignored in it, while it is there. It is ready to show:
    /// the echo of when it was read may be long gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// What goes on the echo line: the result of a command, or news of something that
/// was running. The text is ready to show, with the `: ` of a command or the `E37: `
/// of an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Echo {
    pub text: String,
    pub level: Level,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Ok,
    Warn,
    Error,
}

/// The bars of the visualizer, as many as the subscription asked for, low
/// frequencies first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VizFrame {
    /// 0 to 1000.
    pub bars: Vec<u16>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelsFrame {
    /// Left and right, or only one.
    pub channels: Vec<ChannelLevel>,
}

/// Linear amplitude, 0 to 1000. Decibels would need a value for silence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelLevel {
    pub rms: u16,
    pub peak: u16,
}

/// How the daemon itself is doing. What it doesn't know is missing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorFrame {
    /// How much of one core the daemon took since the last frame, in tenths of a percent. With
    /// more than one core, it may be more than 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<u32>,
    /// Missing with the device closed, as it is some time after the music stops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<OutputState>,
}

/// The device that the sound goes to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputState {
    /// What the samples go through, from the daemon to the last thing it knows of.
    pub route: Vec<String>,
    /// How long a sample takes to be heard after it is handed to the device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u32>,
    /// How much is decoded and waiting, and how much there is when it is full.
    pub buffer_ms: u32,
    pub target_ms: u32,
}
