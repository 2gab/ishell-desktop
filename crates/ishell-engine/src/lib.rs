// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Queue, player, library scan, lyrics, history and config, on top of
//! `ishell-core`.
//!
//! Only `ishelld` uses this crate: it is the only process that opens the database.

pub mod backup;
pub mod config;
pub mod history;
pub mod jobs;
pub mod library;
pub mod lyrics;
pub mod player;
pub mod queue;
pub mod stats;
pub mod viz;

use ishell_core::history::PlayRecord;
use ishell_proto::event::{
    ConfigState, Echo, HistoryState, JobsState, LevelsFrame, LibraryState, LyricsState,
    MonitorFrame, PlayerState, PlaylistState, QueueState, VizFrame,
};
use ishell_proto::method::VizOptions;
use ishell_proto::stats::StatsState;

/// What changed, for whoever is following. It is told from other threads, in the order
/// things happen, and must not call back whoever tells it.
pub enum News {
    Player(PlayerState),
    /// The track played to the end. It is for the queue, and not for the clients.
    Ended,
    /// What was heard of a track, once it is over. This and the next are for the history,
    /// and not for the clients.
    Heard(PlayRecord),
    /// The same, so far.
    Hearing(PlayRecord),
    Queue(QueueState),
    Playlist(PlaylistState),
    Jobs(JobsState),
    Library(LibraryState),
    History(HistoryState),
    Stats(StatsState),
    Lyrics(LyricsState),
    /// A `.lrc` of the library may have changed. It is for the lyrics, and not for the clients.
    LyricsFiles,
    Config(ConfigState),
    Echo(Echo),
    /// For who asked for these bars.
    Viz(VizOptions, VizFrame),
    Levels(LevelsFrame),
    Monitor(MonitorFrame),
}

/// Who hears the news.
pub type Listener = dyn Fn(News) + Send + Sync;

#[cfg(test)]
mod tests {
    #[test]
    fn links_the_pinned_ishell_core() {
        assert!(ishell_core::core_version().starts_with("0.1.0"));
    }
}
