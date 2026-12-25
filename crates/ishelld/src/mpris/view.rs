// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The state of the engine as MPRIS says it. Nothing here waits, or knows of a bus.

use std::collections::HashMap;
use std::fmt::Write;

use ishell_proto::event::{PlayerState, QueueItem, QueueState, Repeat};
use zbus::{ObjectPath, Variant};

/// How far the position may be from where it was going without that being a jump. The player
/// doesn't tell less than this while it plays.
const DRIFT_MS: u64 = 250;

/// Every property that changes, but for the position, which nobody is told of as it moves.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub status: &'static str,
    pub loop_status: &'static str,
    pub shuffle: bool,
    pub volume: f64,
    /// `None` with nothing loaded.
    pub track: Option<Track>,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub can_play: bool,
    /// The same as to seek: there is a track.
    pub can_pause: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub id: ObjectPath<'static>,
    pub recording_id: Option<String>,
    pub length_us: Option<i64>,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// The URL of the cover. The engine doesn't tell it: who has the disk fills it.
    pub art: Option<String>,
}

impl View {
    pub fn of(player: &PlayerState, queue: &QueueState) -> Self {
        let has_track = player.item.is_some();
        Self {
            status: match (player.playing, player.stopped || !has_track) {
                (true, _) => "Playing",
                (false, true) => "Stopped",
                (false, false) => "Paused",
            },
            loop_status: loop_status(player.repeat),
            shuffle: player.shuffle,
            volume: f64::from(player.volume) / 100.0,
            track: player.item.as_ref().map(Track::of),
            can_go_next: can_go(player, queue, Step::Next),
            can_go_previous: can_go(player, queue, Step::Previous),
            // With nothing loaded, it starts the queue.
            can_play: has_track || queue.items.iter().any(is_there),
            can_pause: has_track,
        }
    }

    pub fn metadata(&self) -> HashMap<&'static str, Variant<'static>> {
        self.track.as_ref().map(Track::metadata).unwrap_or_default()
    }

    /// The properties that `now` has with another value, by their names.
    pub fn changes(&self, now: &Self) -> HashMap<&'static str, Variant<'static>> {
        let mut changes = HashMap::new();
        let mut tell = |name, is_new: bool, value: Variant<'static>| {
            if is_new {
                changes.insert(name, value);
            }
        };
        tell(
            "PlaybackStatus",
            self.status != now.status,
            now.status.into(),
        );
        tell(
            "LoopStatus",
            self.loop_status != now.loop_status,
            now.loop_status.into(),
        );
        tell("Shuffle", self.shuffle != now.shuffle, now.shuffle.into());
        let is_louder = (self.volume - now.volume).abs() > f64::EPSILON;
        tell("Volume", is_louder, now.volume.into());
        tell("Metadata", self.track != now.track, now.metadata().into());
        for (name, before, after) in [
            ("CanGoNext", self.can_go_next, now.can_go_next),
            ("CanGoPrevious", self.can_go_previous, now.can_go_previous),
            ("CanPlay", self.can_play, now.can_play),
            ("CanPause", self.can_pause, now.can_pause),
            ("CanSeek", self.can_pause, now.can_pause),
        ] {
            tell(name, before != after, after.into());
        }
        changes
    }
}

impl Track {
    fn of(item: &QueueItem) -> Self {
        Self {
            id: track_id(&item.item_id),
            recording_id: item.recording_id.clone(),
            length_us: item.duration_ms.map(microseconds),
            title: item.title.clone(),
            artist: item.artist.clone(),
            album: item.album.clone(),
            art: None,
        }
    }

    /// What isn't known is missing, and not empty.
    fn metadata(&self) -> HashMap<&'static str, Variant<'static>> {
        let mut metadata = HashMap::from([
            ("mpris:trackid", self.id.clone().into()),
            ("xesam:title", self.title.clone().into()),
        ]);
        if let Some(length) = self.length_us {
            metadata.insert("mpris:length", length.into());
        }
        if let Some(artist) = &self.artist {
            // The specification has a list of them.
            metadata.insert("xesam:artist", vec![artist.clone()].into());
        }
        if let Some(album) = &self.album {
            metadata.insert("xesam:album", album.clone().into());
        }
        if let Some(art) = &self.art {
            metadata.insert("mpris:artUrl", art.clone().into());
        }
        metadata
    }
}

/// Of the place in the queue, and not of the track: the same one twice has two. What an object
/// path can't have is written by its code.
pub fn track_id(item_id: &str) -> ObjectPath<'static> {
    let mut path = String::from("/org/ishell/track/");
    for byte in item_id.bytes() {
        if byte.is_ascii_alphanumeric() {
            path.push(char::from(byte));
        } else {
            write!(path, "_{byte:02x}").expect("writing to a String doesn't fail");
        }
    }
    if item_id.is_empty() {
        path.push('_');
    }
    ObjectPath::from_string_unchecked(path)
}

fn loop_status(repeat: Repeat) -> &'static str {
    match repeat {
        Repeat::Off => "None",
        Repeat::All => "Playlist",
        Repeat::One => "Track",
    }
}

/// What `LoopStatus` takes.
pub fn repeat(loop_status: &str) -> Option<Repeat> {
    let all = [Repeat::Off, Repeat::All, Repeat::One];
    all.into_iter()
        .find(|repeat| self::loop_status(*repeat) == loop_status)
}

pub fn microseconds(ms: u64) -> i64 {
    i64::try_from(ms.saturating_mul(1000)).unwrap_or(i64::MAX)
}

/// Where the track is at `now_ms`, in Unix milliseconds.
pub fn position_ms(player: &PlayerState, now_ms: u64) -> u64 {
    if player.item.is_none() {
        return 0;
    }
    // The clock may go back.
    let since = if player.playing {
        now_ms.saturating_sub(player.at_ms)
    } else {
        0
    };
    let position = player.position_ms.saturating_add(since);
    let length = player.item.as_ref().and_then(|item| item.duration_ms);
    length.map_or(position, |length| position.min(length))
}

/// Whether the position is not where who only knew of `before` thinks it is. A track that starts
/// at its start, or stops, is where it should be.
pub fn jumped(before: &PlayerState, now: &PlayerState) -> bool {
    let id = |player: &PlayerState| player.item.as_ref().map(|item| item.item_id.clone());
    if now.stopped || now.item.is_none() {
        return false;
    }
    let (expected, drift) = if id(before) != id(now) || before.stopped {
        (0, DRIFT_MS)
    } else if before.playing {
        (position_ms(before, now.at_ms), DRIFT_MS)
    } else {
        // It was still, so any other place is a jump. Playing, it may already have moved.
        let drift = if now.playing { DRIFT_MS } else { 0 };
        (before.position_ms, drift)
    };
    expected.abs_diff(now.position_ms) > drift
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Next,
    Previous,
}

/// The library has a file for it.
fn is_there(item: &QueueItem) -> bool {
    item.recording_id.is_some() && item.identity_id.is_none()
}

/// Whether `:next` or `:prev` would find a track. Repeating one holds nobody, as in the queue.
fn can_go(player: &PlayerState, queue: &QueueState, step: Step) -> bool {
    if player.repeat == Repeat::All {
        return queue.items.iter().any(is_there);
    }
    let current = player.item.as_ref().map(|item| item.item_id.as_str());
    let in_order: Vec<&QueueItem> = if queue.order.is_empty() {
        queue.items.iter().collect()
    } else {
        let items = queue.items.iter();
        let by_id: HashMap<_, _> = items.map(|item| (item.item_id.as_str(), item)).collect();
        let order = queue.order.iter();
        order
            .filter_map(|id| by_id.get(id.as_str()).copied())
            .collect()
    };
    let at = in_order
        .iter()
        .position(|item| Some(item.item_id.as_str()) == current);
    let mut candidates = match (at, step) {
        (Some(at), Step::Next) => in_order[at + 1..].iter(),
        (Some(at), Step::Previous) => in_order[..at].iter(),
        // With nothing loaded, the next is the first.
        (None, Step::Previous) if current.is_none() => [].iter(),
        // It was taken out while it plays, and only the queue knows where it was.
        (None, Step::Next) if current.is_some() && player.repeat == Repeat::Off => {
            return player.next.is_some();
        }
        (None, _) => in_order.iter(),
    };
    candidates.any(|item| is_there(item))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str) -> QueueItem {
        QueueItem {
            item_id: id.to_owned(),
            recording_id: Some(format!("r-{id}")),
            title: format!("Faixa {id}"),
            artist: Some("Ana Maré".to_owned()),
            album: Some("Cais".to_owned()),
            duration_ms: Some(61_500),
            ..QueueItem::default()
        }
    }

    fn queue(ids: &str) -> QueueState {
        QueueState {
            items: ids.split_whitespace().map(item).collect(),
            order: Vec::new(),
        }
    }

    /// Paused in this item.
    fn at(id: &str) -> PlayerState {
        PlayerState {
            item: Some(item(id)),
            volume: 100,
            ..PlayerState::default()
        }
    }

    fn metadata(item: QueueItem) -> HashMap<&'static str, Variant<'static>> {
        let player = PlayerState {
            item: Some(item),
            ..PlayerState::default()
        };
        View::of(&player, &QueueState::default()).metadata()
    }

    fn names(map: &HashMap<&'static str, Variant<'static>>) -> Vec<&'static str> {
        let mut names: Vec<_> = map.keys().copied().collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn the_metadata_has_the_types_of_the_specification() {
        let mut view = View::of(&at("a"), &queue("a"));
        view.track.as_mut().unwrap().art = Some("file:///m/cover.png".to_owned());
        let expected: HashMap<_, Variant<'_>> = HashMap::from([
            ("mpris:trackid", track_id("a").into()),
            ("mpris:length", 61_500_000_i64.into()),
            ("mpris:artUrl", "file:///m/cover.png".into()),
            ("xesam:title", "Faixa a".into()),
            ("xesam:artist", vec!["Ana Maré"].into()),
            ("xesam:album", "Cais".into()),
        ]);
        assert_eq!(view.metadata(), expected);
        let signature = |name: &str| view.metadata()[name].value_signature().to_string();
        assert_eq!(signature("mpris:trackid"), "o");
        assert_eq!(signature("mpris:length"), "x");
        assert_eq!(signature("xesam:artist"), "as");
    }

    #[test]
    fn what_a_track_does_not_have_is_missing() {
        let without_album = QueueItem {
            album: None,
            ..item("a")
        };
        // Nor a cover, which nobody found.
        assert_eq!(
            names(&metadata(without_album)),
            [
                "mpris:length",
                "mpris:trackid",
                "xesam:artist",
                "xesam:title"
            ]
        );
        let bare = QueueItem {
            item_id: "a".to_owned(),
            title: "farol".to_owned(),
            ..QueueItem::default()
        };
        assert_eq!(names(&metadata(bare)), ["mpris:trackid", "xesam:title"]);
        let nothing = View::of(&PlayerState::default(), &queue("a"));
        assert_eq!(nothing.metadata(), HashMap::new());
    }

    #[test]
    fn any_item_has_a_valid_path() {
        for id in ["a", "0197-ab_c", "maré/1", ""] {
            let path = track_id(id);
            assert!(ObjectPath::try_from(path.as_str()).is_ok(), "{path}");
        }
        assert_ne!(track_id("a-b"), track_id("a_b"));
        assert_ne!(track_id("a_2d"), track_id("a-"));
    }

    #[test]
    fn the_status_is_one_of_three() {
        let status = |player: &PlayerState| View::of(player, &queue("a")).status;
        let paused = at("a");
        let playing = PlayerState {
            playing: true,
            ..at("a")
        };
        let stopped = PlayerState {
            stopped: true,
            ..at("a")
        };
        assert_eq!(status(&paused), "Paused");
        assert_eq!(status(&playing), "Playing");
        assert_eq!(status(&stopped), "Stopped");
        // The state before the first event.
        assert_eq!(status(&PlayerState::default()), "Stopped");
    }

    /// Whether it can go to the next and to the previous.
    fn can(player: &PlayerState, queue: &QueueState) -> (bool, bool) {
        let view = View::of(player, queue);
        (view.can_go_next, view.can_go_previous)
    }

    #[test]
    fn it_goes_to_the_ends_of_the_queue_and_around_only_if_it_repeats() {
        let queue = queue("a b c");
        assert_eq!(can(&at("a"), &queue), (true, false));
        assert_eq!(can(&at("b"), &queue), (true, true));
        assert_eq!(can(&at("c"), &queue), (false, true));
        let repeating = |repeat| PlayerState { repeat, ..at("c") };
        assert_eq!(can(&repeating(Repeat::All), &queue), (true, true));
        // The player says that it comes again, and `:next` still finds nothing.
        let one = PlayerState {
            next: Some(item("c")),
            ..repeating(Repeat::One)
        };
        assert_eq!(can(&one, &queue), (false, true));
    }

    #[test]
    fn it_goes_in_the_order_that_is_shuffled() {
        let shuffled = QueueState {
            order: ["c", "a", "b"].map(str::to_owned).to_vec(),
            ..queue("a b c")
        };
        assert_eq!(can(&at("c"), &shuffled), (true, false));
        assert_eq!(can(&at("b"), &shuffled), (false, true));
    }

    #[test]
    fn a_track_that_is_gone_is_nowhere_to_go() {
        let mut queue = queue("a b c");
        queue.items[2].identity_id = Some("i".to_owned());
        assert_eq!(can(&at("b"), &queue), (false, true));
        queue.items[0].recording_id = None;
        assert_eq!(can(&at("b"), &queue), (false, false));
    }

    #[test]
    fn a_track_taken_out_of_the_queue_still_has_a_next() {
        let mut player = at("x");
        assert_eq!(can(&player, &queue("a b")), (false, true));
        player.next = Some(item("b"));
        assert_eq!(can(&player, &queue("a b")), (true, true));
        assert_eq!(can(&at("x"), &queue("")), (false, false));
    }

    #[test]
    fn with_nothing_loaded_it_can_only_start() {
        let nothing = PlayerState::default();
        let view = View::of(&nothing, &queue("a b"));
        assert!(view.can_play && view.can_go_next);
        assert!(!view.can_pause && !view.can_go_previous);
        let view = View::of(&nothing, &queue(""));
        assert!(!view.can_play && !view.can_go_next);
        let view = View::of(&at("a"), &queue("a"));
        assert!(view.can_play && view.can_pause);
    }

    #[test]
    fn only_what_changed_is_told() {
        let queue = queue("a b");
        let before = View::of(&at("a"), &queue);
        assert_eq!(before.changes(&before.clone()), HashMap::new());
        let quieter = PlayerState {
            playing: true,
            volume: 40,
            repeat: Repeat::One,
            shuffle: true,
            // Nobody is told of this.
            position_ms: 9_000,
            ..at("a")
        };
        let changes = before.changes(&View::of(&quieter, &queue));
        assert_eq!(
            names(&changes),
            ["LoopStatus", "PlaybackStatus", "Shuffle", "Volume"]
        );
        assert_eq!(changes["PlaybackStatus"], "Playing".into());
        assert_eq!(changes["LoopStatus"], "Track".into());
        assert_eq!(changes["Volume"], 0.4.into());
        let changes = before.changes(&View::of(&at("b"), &queue));
        assert_eq!(names(&changes), ["CanGoNext", "CanGoPrevious", "Metadata"]);
        let changes = before.changes(&View::of(&PlayerState::default(), &queue));
        assert!(names(&changes).contains(&"CanSeek"));
    }

    #[test]
    fn every_loop_status_is_a_repeat() {
        for one in [Repeat::Off, Repeat::All, Repeat::One] {
            assert_eq!(repeat(loop_status(one)), Some(one));
        }
        assert_eq!(repeat("none"), None);
    }

    #[test]
    fn the_position_moves_only_while_it_plays_and_ends_with_the_track() {
        let mut player = PlayerState {
            position_ms: 10_000,
            at_ms: 1_000_000,
            ..at("a")
        };
        assert_eq!(position_ms(&player, 1_005_000), 10_000);
        player.playing = true;
        assert_eq!(position_ms(&player, 1_005_000), 15_000);
        assert_eq!(position_ms(&player, 2_000_000), 61_500);
        assert_eq!(position_ms(&player, 900_000), 10_000);
        assert_eq!(microseconds(61_500), 61_500_000);
        assert_eq!(microseconds(u64::MAX), i64::MAX);
    }

    #[test]
    fn a_jump_is_a_position_that_nobody_expected() {
        let state = |id: &str, playing, position_ms, at_ms| PlayerState {
            playing,
            position_ms,
            at_ms,
            ..at(id)
        };
        let stopped = |id: &str| PlayerState {
            stopped: true,
            ..at(id)
        };
        // Before, now, and whether it jumped.
        let cases = [
            // It went on, was paused, and went on again.
            (
                state("a", true, 0, 0),
                state("a", true, 5_100, 5_000),
                false,
            ),
            (
                state("a", true, 0, 0),
                state("a", false, 5_000, 5_000),
                false,
            ),
            (
                state("a", false, 5_000, 0),
                state("a", true, 5_010, 9_000),
                false,
            ),
            // A seek, also a short one with the track paused.
            (
                state("a", true, 0, 0),
                state("a", true, 30_000, 5_000),
                true,
            ),
            (
                state("a", true, 30_000, 0),
                state("a", true, 0, 5_000),
                true,
            ),
            (
                state("a", false, 5_000, 0),
                state("a", false, 5_100, 9_000),
                true,
            ),
            // Another track starts at its start, unless it doesn't.
            (
                state("a", true, 50_000, 0),
                state("b", true, 20, 5_000),
                false,
            ),
            (
                state("a", true, 50_000, 0),
                state("b", false, 9_000, 5_000),
                true,
            ),
            // To stop is to go back, and everyone knows it.
            (state("a", true, 50_000, 0), stopped("a"), false),
            (stopped("a"), state("a", true, 0, 5_000), false),
            (stopped("a"), state("a", false, 9_000, 5_000), true),
        ];
        for (before, now, expected) in cases {
            assert_eq!(jumped(&before, &now), expected, "{before:?} {now:?}");
        }
    }
}
