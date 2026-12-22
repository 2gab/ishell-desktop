// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The text of `play-checkpoint.txt`: what was heard so far of the track that plays, in
//! case the daemon dies. The format is the one of ishell-android.
//!
//! Pure on purpose: after 1.0 it moves to `ishell-core`.

use std::collections::HashMap;
use std::fmt::Write;

use ishell_core::history::{EndReason, PlayRecord};

const VERSION: &str = "1";

pub fn write(play: &PlayRecord) -> String {
    let mut text = format!(
        "version={VERSION}\nrecording_id={}\nstarted_at={}\nended_at={}\nplayed_ms={}\ntrack_ms={}\n",
        play.recording_id, play.started_at, play.ended_at, play.played_ms, play.track_ms
    );
    if let Some(id) = &play.context_playlist_id {
        let _ = writeln!(text, "context_playlist_id={id}");
    }
    text
}

/// The play it stands for, stopped where the checkpoint was. `None` if something is missing
/// or can't be true.
pub fn read(text: &str) -> Option<PlayRecord> {
    let fields: HashMap<_, _> = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    let id = |key| fields.get(key).filter(|id| !id.trim().is_empty());
    let number = |key| fields.get(key)?.parse::<i64>().ok().filter(|n| *n >= 0);
    if fields.get("version") != Some(&VERSION) {
        return None;
    }
    let play = PlayRecord {
        recording_id: (*id("recording_id")?).to_owned(),
        started_at: number("started_at")?,
        ended_at: number("ended_at")?,
        played_ms: number("played_ms")?,
        track_ms: number("track_ms")?,
        end_reason: EndReason::Stopped,
        context_playlist_id: id("context_playlist_id").map(|id| (*id).to_owned()),
    };
    // It also refuses an end before the start.
    (play.played_ms <= play.ended_at - play.started_at).then_some(play)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_back_as_it_was_or_not_at_all() {
        let mut play = PlayRecord {
            recording_id: "a".to_owned(),
            started_at: 1_000,
            ended_at: 61_000,
            played_ms: 60_000,
            track_ms: 200_000,
            end_reason: EndReason::Stopped,
            context_playlist_id: None,
        };
        assert_eq!(read(&write(&play)), Some(play.clone()));
        play.context_playlist_id = Some("p".to_owned());
        let good = write(&play);
        assert_eq!(read(&good), Some(play));

        let half: String = good.split_inclusive('\n').take(3).collect();
        for bad in [
            String::new(),
            half,
            good.replace("version=1", "version=2"),
            good.replace("recording_id=a", "recording_id="),
            good.replace("played_ms=60000", "played_ms=60001"),
            good.replace("played_ms=60000", "played_ms=-1"),
            good.replace("ended_at=61000", "ended_at=10"),
        ] {
            assert_eq!(read(&bad), None, "{bad}");
        }
    }
}
