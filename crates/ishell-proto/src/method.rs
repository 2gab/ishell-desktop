// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The methods a client calls, with the types of their parameters and results.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::backup::{Preview, PreviewParams};
use crate::command::call::Call;
use crate::command::route::call_from_line;
use crate::command::spec::{CommandSpec, Effect};
use crate::config::VIZ_FPS;
use crate::event::{
    ConfigState, Echo, HistoryState, JobsState, LibraryState, LyricsState, PlayerState,
    PlaylistState, QueueState, Rev, Topic,
};
use crate::history::{RecentParams, RecentTracks, TrackPlays, TrackPlaysParams};
use crate::jsonrpc::{ErrorCode, ErrorObject, Id, Request, Response};
use crate::library::{
    Album, AlbumsParams, Artist, ArtistsParams, Candidates, CandidatesParams, Counts, CoverParams,
    Folders, Ids, IdsParams, Listing, MissingTrack, Page, SearchParams, Track, TrackCover,
    TrackFile, TrackParams, TracksParams,
};
use crate::playlist::{Commits, Diff, DiffParams, Playlists};
use crate::stats::StatsState;

/// The version of the protocol. It grows only when an older client would break; the
/// rest is negotiated by capabilities.
pub const PROTOCOL_VERSION: u32 = 1;

/// Method names kept for later. The daemon answers "method not found" until then.
pub const RESERVED_PREFIXES: [&str; 1] = ["stats/"];

/// Ties a name to its types, so that neither side pairs them wrong.
pub trait Method {
    const NAME: &'static str;
    type Params: Serialize + DeserializeOwned;
    type Result: Serialize + DeserializeOwned;
}

macro_rules! methods {
    ($($(#[$doc:meta])* $method:ident = $name:literal ($params:ty) -> $result:ty;)*) => {
        $(
            $(#[$doc])*
            #[derive(Debug, Clone, Copy)]
            pub struct $method;

            impl Method for $method {
                const NAME: &'static str = $name;
                type Params = $params;
                type Result = $result;
            }
        )*

        /// The name of every method.
        pub const METHODS: &[&str] = &[$($name),*];
    };
}

methods! {
    /// Always the first.
    Initialize = "initialize" (InitializeParams) -> InitializeResult;
    CommandList = "command/list" (Empty) -> CommandListResult;
    CommandRun = "command/run" (CommandRunParams) -> CommandRunResult;
    StateGet = "state/get" (TopicsParams) -> StateGetResult;
    /// Subscribing again to a topic replaces its options.
    Subscribe = "subscribe" (SubscribeParams) -> SubscribeResult;
    Unsubscribe = "unsubscribe" (TopicsParams) -> Empty;
    LibraryCounts = "library/counts" (Empty) -> Counts;
    /// The same as `:library ls`, with no echo.
    LibraryFolders = "library/folders" (Empty) -> Folders;
    LibraryArtists = "library/artists" (ArtistsParams) -> Listing<Artist>;
    LibraryAlbums = "library/albums" (AlbumsParams) -> Listing<Album>;
    LibraryTracks = "library/tracks" (TracksParams) -> Listing<Track>;
    /// One track. Fails if it is not in the library.
    LibraryTrack = "library/track" (TrackParams) -> Track;
    /// The cover of one track, square and as small as `side`. Fails if none of its files is there.
    LibraryCover = "library/cover" (CoverParams) -> TrackCover;
    /// What the file of one track is, read when it is asked for. Fails as `library/cover`.
    LibraryFile = "library/file" (TrackParams) -> TrackFile;
    LibraryIds = "library/ids" (IdsParams) -> Ids;
    LibrarySearch = "library/search" (SearchParams) -> Listing<Track>;
    /// The last tracks to enter the library, newest first.
    LibraryRecent = "library/recent" (Page) -> Listing<Track>;
    /// The tracks that are gone, those of the queue and of the playlists first.
    LibraryMissing = "library/missing" (Page) -> Listing<MissingTrack>;
    LibraryCandidates = "library/candidates" (CandidatesParams) -> Candidates;
    /// What `:import` would do with a file, with nothing changed.
    ImportPreview = "import/preview" (PreviewParams) -> Preview;
    PlaylistList = "playlist/list" (Empty) -> Playlists;
    /// The commits of the current playlist. A loose queue has none.
    PlaylistLog = "playlist/log" (Empty) -> Commits;
    /// The current playlist, as it was last saved, against another or an old commit.
    PlaylistDiff = "playlist/diff" (DiffParams) -> Diff;
    /// The plays of one track that count.
    HistoryTrack = "history/track" (TrackPlaysParams) -> TrackPlays;
    /// The last tracks of the library with a play that counts.
    HistoryRecent = "history/recent" (RecentParams) -> RecentTracks;
}

impl Request {
    pub fn new<M: Method>(id: Id, params: &M::Params) -> Self {
        let params = serde_json::to_value(params).expect("params have string keys");
        Self {
            id,
            method: M::NAME.to_owned(),
            params: Some(params),
        }
    }

    /// The params as `M` expects them. Missing is the same as `{}`.
    pub fn params<M: Method>(&self) -> Result<M::Params, ErrorObject> {
        let params = self.params.clone().unwrap_or_else(|| json!({}));
        // Serde would also take a struct written as an array.
        if !params.is_object() {
            return Err(invalid_params(M::NAME, "params must be an object"));
        }
        serde_json::from_value(params).map_err(|error| invalid_params(M::NAME, error))
    }
}

impl Response {
    pub fn new<M: Method>(id: Id, outcome: Result<&M::Result, ErrorObject>) -> Self {
        let outcome =
            outcome.map(|result| serde_json::to_value(result).expect("results have string keys"));
        Self {
            id: Some(id),
            outcome,
        }
    }

    pub fn result<M: Method>(self) -> Result<M::Result, ErrorObject> {
        serde_json::from_value(self.outcome?).map_err(|error| {
            ErrorObject::new(ErrorCode::INTERNAL_ERROR, format!("{}: {error}", M::NAME))
        })
    }
}

fn invalid_params(method: &str, reason: impl std::fmt::Display) -> ErrorObject {
    ErrorObject::new(ErrorCode::INVALID_PARAMS, format!("{method}: {reason}"))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Empty {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitializeParams {
    pub protocol: u32,
    pub client: Peer,
    pub actor: Actor,
    /// What the client would like to do.
    #[serde(default)]
    pub capabilities: Capabilities,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitializeResult {
    pub protocol: u32,
    pub server: Peer,
    /// What it may do: never more than it asked for.
    pub capabilities: Capabilities,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub name: String,
    pub version: String,
}

/// Who is behind the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Actor {
    User,
    Ai,
}

/// The effects of the commands it runs and the topics it reads. What this version
/// doesn't know is dropped when read, so a newer peer is not refused: it just isn't
/// granted that.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    #[serde(default, deserialize_with = "only_known")]
    pub effects: Vec<Effect>,
    #[serde(default, deserialize_with = "only_known")]
    pub topics: Vec<Topic>,
}

impl Capabilities {
    /// What is in both, in the order of `self`.
    pub fn intersection(&self, allowed: &Self) -> Self {
        Self {
            effects: common(&self.effects, &allowed.effects),
            topics: common(&self.topics, &allowed.topics),
        }
    }
}

fn common<T: Copy + PartialEq>(asked: &[T], allowed: &[T]) -> Vec<T> {
    asked
        .iter()
        .copied()
        .filter(|item| allowed.contains(item))
        .collect()
}

fn only_known<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    deserializer: D,
) -> Result<Vec<T>, D::Error> {
    let names = Vec::<String>::deserialize(deserializer)?;
    Ok(names
        .into_iter()
        .filter_map(|name| serde_json::from_value(Value::String(name)).ok())
        .collect())
}

impl InitializeParams {
    pub fn check_protocol(&self) -> Result<(), ErrorObject> {
        if self.protocol == PROTOCOL_VERSION {
            return Ok(());
        }
        let message = format!(
            "unsupported protocol {}, this side speaks {PROTOCOL_VERSION}",
            self.protocol
        );
        Err(ErrorObject::new(ErrorCode::UNSUPPORTED_PROTOCOL, message)
            .with_data(json!({"supported": PROTOCOL_VERSION})))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandListResult {
    pub commands: Vec<CommandSpec>,
}

/// Either `line`, as typed after the `:`, or `name` with `args`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandRunParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
    /// The user confirmed this destructive command. A `!` in `line` doesn't count.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirm: bool,
}

impl CommandRunParams {
    pub fn new(call: &Call, confirm: bool) -> Self {
        let (name, args) = call.to_parts();
        let args = (!args.is_empty()).then_some(Value::Object(args));
        Self {
            line: None,
            name: Some(name),
            args,
            confirm,
        }
    }

    /// The call, only if the daemon may run it: known, complete and, when it is
    /// destructive, confirmed. Whether its effect was granted is the daemon's to check.
    pub fn call(&self) -> Result<Call, ErrorObject> {
        let call = match (&self.line, &self.name) {
            (Some(line), None) if self.args.is_none() => call_from_line(line)?,
            (None, Some(name)) => Call::from_parts(name, self.args.as_ref())?,
            _ => {
                return Err(invalid_params(
                    CommandRun::NAME,
                    "either line, or name and args",
                ));
            }
        };
        call.require_confirmation(self.confirm)?;
        Ok(call)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandRunResult {
    pub echo: Echo,
    /// What the command answers besides the echo (the commits of `:log`, the lines of
    /// `:diff`). Its shape is defined with each command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicsParams {
    pub topics: Vec<Topic>,
}

/// The daemon itself. It is not a topic: it has no revision and sends no events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonState {
    pub version: String,
    pub pid: u32,
    pub uptime_ms: u64,
    /// Open connections, the one that asks included.
    pub clients: u32,
}

/// The state of each topic asked for, with its revision.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StateGetResult {
    /// Always sent by the daemon, whatever the topics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daemon: Option<DaemonState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<Rev<PlayerState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<Rev<QueueState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist: Option<Rev<PlaylistState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<Rev<LibraryState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jobs: Option<Rev<JobsState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<Rev<HistoryState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<Rev<StatsState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lyrics: Option<Rev<LyricsState>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Rev<ConfigState>>,
    /// Missing also when nothing was echoed yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo: Option<Rev<Echo>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscribeParams {
    pub topics: Vec<Topic>,
    /// Only for `viz`. Without it, the daemon chooses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viz: Option<VizOptions>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct VizOptions {
    /// From 1 to [`VizOptions::MOST_BARS`]. Another number becomes the nearest.
    pub bars: u16,
    /// Frames per second. The daemon may send fewer, and drops the late ones.
    pub fps: u8,
}

impl VizOptions {
    pub const MOST_BARS: u16 = 256;
}

impl Default for VizOptions {
    /// Those of ishell-android.
    fn default() -> Self {
        Self {
            bars: 32,
            fps: VIZ_FPS,
        }
    }
}

/// The revision each topic is at. The next event has the one after it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscribeResult {
    pub revs: BTreeMap<Topic, u64>,
}
