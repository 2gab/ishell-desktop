// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the home and the player say about the current track.

use ishell_proto::event::{PlayerState, QueueItem};
use ishell_proto::history::TrackPlays;
use ishell_proto::library::Track;

use crate::cover::Picture;
use crate::pane::Pane;
use crate::words::{sample_rate, time, without_artist};

/// What is known of the current track besides what the player says. It comes after the track
/// changes, so each part says of which one it is.
#[derive(Debug, Clone, Default)]
pub struct Details {
    pub track: Option<Track>,
    /// By the `recording_id`, as the cover.
    pub plays: Option<(String, TrackPlays)>,
    pub cover: Option<(String, Picture)>,
}

/// The current track, now.
#[derive(Clone, Copy)]
pub struct Now<'a> {
    pub player: &'a PlayerState,
    /// Where it is. The state only says where it was.
    pub position_ms: u64,
    pub details: &'a Details,
    /// Its place in the queue, from 1, and how many there are.
    pub place: Option<(usize, usize)>,
    pub queue_is_empty: bool,
}

impl Now<'_> {
    pub fn item(&self) -> Option<&QueueItem> {
        self.player.item.as_ref()
    }

    /// The title, without the artist that is said right below it.
    pub fn title(&self) -> &str {
        self.item().map_or("", |item| {
            without_artist(&item.title, item.artist.as_deref().unwrap_or_default())
        })
    }

    fn is_current(&self, id: &str) -> bool {
        let current = self.item().and_then(|item| item.recording_id.as_deref());
        current == Some(id)
    }

    pub fn track(&self) -> Option<&Track> {
        let track = self.details.track.as_ref();
        track.filter(|track| self.is_current(&track.recording_id))
    }

    pub fn plays(&self) -> Option<u32> {
        let (id, plays) = self.details.plays.as_ref()?;
        self.is_current(id).then_some(plays.plays)
    }

    /// Whether the cover is its own, and not what stands in for it.
    pub fn has_cover(&self) -> bool {
        let cover = self.details.cover.as_ref();
        cover.is_some_and(|(id, _)| self.is_current(id))
    }

    /// The cover or, until there is one, what stands in for it.
    pub fn picture(&self) -> Picture {
        let cover = self.details.cover.as_ref();
        let cover = cover.filter(|(id, _)| self.is_current(id));
        cover.map_or_else(
            || Picture::stand_in(self.item().map_or("", |item| &item.title)),
            |(_, picture)| picture.clone(),
        )
    }

    /// `mp3`, `320k`, `44.1k`: what is known, the most important first.
    pub fn codec(&self) -> Vec<String> {
        let Some(track) = self.track() else {
            return Vec::new();
        };
        let known = |number: Option<u32>| number.filter(|number| *number > 0);
        [
            track.codec.clone(),
            known(track.bitrate).map(|rate| format!("{rate}k")),
            known(track.sample_rate).map(sample_rate),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    pub fn place(&self) -> Option<String> {
        self.place.map(|(at, of)| format!("{at} / {of}"))
    }

    pub fn elapsed(&self) -> String {
        time(self.position_ms)
    }

    pub fn total(&self) -> String {
        let total = self.item().and_then(|item| item.duration_ms);
        total.map_or("-:--".to_owned(), time)
    }

    /// `● now playing`, with the dot lit while it plays. With no track, nothing is.
    pub fn pane(&self) -> Pane {
        Pane {
            label: self.item().map_or("", |_| "now playing").to_owned(),
            live: Some(self.player.playing),
            ..Pane::default()
        }
    }
}
