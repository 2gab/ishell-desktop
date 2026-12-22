// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What was heard of each track, with the rules of `PlayTracker`, in ishell-android.
//!
//! - One session for each track. It opens when the track plays: one that is loaded and
//!   never plays has none. `started_at` is that moment.
//! - What is measured is the time playing, and not the position. A pause adds nothing, a
//!   seek forward adds nothing for what it skips, and what is heard again counts again.
//! - Every session is recorded, however short. Whether it counts as a play is up to the
//!   core, when it reads it.
//!
//! Pure on purpose: after 1.0 it moves to `ishell-core`.

use std::time::Duration;

use ishell_core::history::{EndReason, PlayRecord, counts_as_play};
use ishell_proto::event::QueueItem;

/// How much can be lost by a crash, unless the track already counted.
const CHECKPOINT: Duration = Duration::from_secs(30);

/// Two clocks.
#[derive(Debug, Clone, Copy)]
pub struct Now {
    /// Unix time, for when it started and ended.
    pub wall_ms: i64,
    /// For how long it played. It never goes back, and stops while the computer sleeps.
    pub elapsed: Duration,
}

#[derive(Default)]
pub struct Tracker(Option<Session>);

struct Session {
    recording_id: String,
    started_at: i64,
    track_ms: i64,
    playlist_id: Option<String>,
    /// Up to the last pause.
    played: Duration,
    /// Since when it plays. `None` in a pause.
    since: Option<Duration>,
    /// When the last checkpoint was.
    kept: Duration,
    /// Whether the last checkpoint counts as a play.
    counted: bool,
    /// Paused, with no checkpoint since.
    just_paused: bool,
}

impl Tracker {
    /// `item` plays, now or already. One that is not in the library is not followed.
    /// `playlist_id` is the playlist that is checked out, which matters only at the start.
    pub fn play(&mut self, now: Now, item: &QueueItem, playlist_id: Option<&str>) {
        if let Some(session) = &mut self.0 {
            session.since.get_or_insert(now.elapsed);
            session.just_paused = false;
            return;
        }
        let Some(recording_id) = item.recording_id.clone() else {
            return;
        };
        self.0 = Some(Session {
            recording_id,
            started_at: now.wall_ms.max(0),
            track_ms: item.duration_ms.map_or(0, milliseconds),
            playlist_id: playlist_id.map(str::to_owned),
            played: Duration::ZERO,
            since: Some(now.elapsed),
            kept: now.elapsed,
            counted: false,
            just_paused: false,
        });
    }

    pub fn pause(&mut self, now: Now) {
        if let Some(session) = &mut self.0
            && session.since.is_some()
        {
            session.played = session.played(now);
            session.since = None;
            session.just_paused = true;
        }
    }

    /// The session is over. Answers what to record, if there was one.
    pub fn end(&mut self, now: Now, reason: EndReason) -> Option<PlayRecord> {
        Some(self.0.take()?.record(now, reason))
    }

    /// What to keep in case there is no [`Tracker::end`], when it is time to: from time to
    /// time, at a pause and, unlike on Android, as soon as it counts as a play.
    pub fn checkpoint(&mut self, now: Now) -> Option<PlayRecord> {
        let session = self.0.as_mut()?;
        let record = session.record(now, EndReason::Stopped);
        let counted = counts_as_play(record.played_ms, record.track_ms);
        let late =
            session.since.is_some() && now.elapsed.saturating_sub(session.kept) >= CHECKPOINT;
        if !late && !session.just_paused && counted == session.counted {
            return None;
        }
        session.kept = now.elapsed;
        session.counted = counted;
        session.just_paused = false;
        Some(record)
    }
}

impl Session {
    fn played(&self, now: Now) -> Duration {
        let running = self.since.map(|since| now.elapsed.saturating_sub(since));
        self.played + running.unwrap_or_default()
    }

    fn record(&self, now: Now, end_reason: EndReason) -> PlayRecord {
        // The clock may be set back in the middle of a track, and the core refuses an end
        // before the start, or more time heard than what went by.
        let ended_at = now.wall_ms.max(self.started_at);
        let played = i64::try_from(self.played(now).as_millis()).unwrap_or(i64::MAX);
        PlayRecord {
            recording_id: self.recording_id.clone(),
            started_at: self.started_at,
            ended_at,
            played_ms: played.min(ended_at - self.started_at),
            track_ms: self.track_ms,
            end_reason,
            context_playlist_id: self.playlist_id.clone(),
        }
    }
}

fn milliseconds(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

/// The cases of `PlayTrackerTest`, in ishell-android, and what counts in each.
#[cfg(test)]
mod tests {
    use super::*;

    const START: i64 = 1_798_000_000_000;

    struct Bench {
        now: Now,
        tracker: Tracker,
    }

    fn item(recording_id: Option<&str>, seconds: u64) -> QueueItem {
        QueueItem {
            item_id: "i".to_owned(),
            recording_id: recording_id.map(str::to_owned),
            identity_id: None,
            title: "Farol".to_owned(),
            artist: None,
            album: None,
            duration_ms: Some(seconds * 1000),
        }
    }

    impl Bench {
        /// Playing `a`, with this duration.
        fn playing(seconds: u64) -> Self {
            let now = Now {
                wall_ms: START,
                elapsed: Duration::from_secs(50),
            };
            let tracker = Tracker::default();
            let mut bench = Self { now, tracker };
            bench.play("a", seconds);
            bench
        }

        fn play(&mut self, id: &str, seconds: u64) {
            let item = item(Some(id), seconds);
            self.tracker.play(self.now, &item, Some("p"));
        }

        fn wait(&mut self, seconds: u64) {
            self.now.elapsed += Duration::from_secs(seconds);
            self.now.wall_ms += seconds as i64 * 1000;
        }

        fn pause(&mut self) {
            self.tracker.pause(self.now);
        }

        fn end(&mut self, reason: EndReason) -> PlayRecord {
            self.tracker.end(self.now, reason).unwrap()
        }

        /// The seconds that the checkpoint has.
        fn checkpoint(&mut self) -> Option<i64> {
            let record = self.tracker.checkpoint(self.now)?;
            assert_eq!(record.end_reason, EndReason::Stopped);
            Some(record.played_ms / 1000)
        }
    }

    fn counts(record: &PlayRecord) -> bool {
        counts_as_play(record.played_ms, record.track_ms)
    }

    #[test]
    fn half_of_the_track_counts_and_less_does_not() {
        for (track, heard, expected) in [
            (200, 99, false),
            (200, 100, true),
            (200, 200, true),
            // However long it is, four minutes are enough.
            (3_600, 239, false),
            (3_600, 240, true),
            // Too short to ever count.
            (29, 29, false),
            (30, 15, true),
        ] {
            let mut bench = Bench::playing(track);
            bench.wait(heard);
            let record = bench.end(EndReason::Skipped);
            assert_eq!(record.played_ms, heard as i64 * 1000);
            assert_eq!(counts(&record), expected, "{heard} of {track}");
        }
    }

    #[test]
    fn a_pause_is_not_time_heard() {
        let mut bench = Bench::playing(200);
        bench.wait(40);
        bench.pause();
        bench.wait(600);
        bench.pause();
        bench.play("a", 200);
        bench.wait(20);
        let expected = PlayRecord {
            recording_id: "a".to_owned(),
            started_at: START,
            ended_at: START + 660_000,
            played_ms: 60_000,
            track_ms: 200_000,
            end_reason: EndReason::Skipped,
            context_playlist_id: Some("p".to_owned()),
        };
        assert_eq!(bench.end(EndReason::Skipped), expected);
    }

    /// The tracker is told nothing of a seek: it measures time, and not the position.
    #[test]
    fn a_seek_to_the_end_does_not_make_a_play() {
        let mut bench = Bench::playing(200);
        bench.wait(5);
        let record = bench.end(EndReason::Completed);
        assert_eq!(record.played_ms, 5_000);
        assert!(!counts(&record));
    }

    #[test]
    fn each_time_it_repeats_is_a_play() {
        let mut bench = Bench::playing(200);
        for lap in 0..3 {
            bench.wait(200);
            let record = bench.end(EndReason::Completed);
            assert_eq!(record.started_at, START + lap * 200_000);
            assert!(counts(&record));
            bench.play("a", 200);
        }
        bench.wait(50);
        assert!(!counts(&bench.end(EndReason::Skipped)));
        assert_eq!(bench.tracker.end(bench.now, EndReason::Stopped), None);
    }

    #[test]
    fn what_is_not_in_the_library_is_not_followed() {
        let mut bench = Bench::playing(200);
        bench.end(EndReason::Stopped);
        bench.tracker.play(bench.now, &item(None, 200), None);
        bench.wait(100);
        assert_eq!(bench.tracker.end(bench.now, EndReason::Completed), None);
    }

    #[test]
    fn a_clock_that_goes_back_does_not_break_the_rules_of_the_core() {
        let mut bench = Bench::playing(200);
        bench.wait(30);
        bench.now.wall_ms = START - 10_000;
        let record = bench.end(EndReason::Stopped);
        assert_eq!((record.ended_at, record.played_ms), (START, 0));
    }

    #[test]
    fn a_checkpoint_comes_in_time() {
        let mut bench = Bench::playing(100);
        assert_eq!(bench.checkpoint(), None);
        bench.wait(29);
        assert_eq!(bench.checkpoint(), None);
        bench.wait(1);
        assert_eq!(bench.checkpoint(), Some(30));
        assert_eq!(bench.checkpoint(), None);
        // It counts from here on: a crash must not lose that.
        bench.wait(20);
        assert_eq!(bench.checkpoint(), Some(50));
        bench.wait(5);
        assert_eq!(bench.checkpoint(), None);
        bench.pause();
        assert_eq!(bench.checkpoint(), Some(55));
        bench.wait(600);
        assert_eq!(bench.checkpoint(), None);
        bench.end(EndReason::Stopped);
        assert_eq!(bench.checkpoint(), None);
    }
}
