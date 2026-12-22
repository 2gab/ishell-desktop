// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The home, with the panes that already have something true to show. The whole board
//! comes in D13.

use ishell_proto::event::PlayerState;
use ishell_proto::library::Counts;

use crate::pane::{Pane, field};
use crate::text::{Look, Placed, span};
use crate::theme::Token;

/// Where the panes may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// `position_ms` is where the track is now. The state only says where it was.
pub fn now_playing(player: &PlayerState, position_ms: u64, look: &Look) -> Pane {
    let mut lines = Vec::new();
    if let Some(item) = &player.item {
        lines.push(vec![span(&item.title, Token::Accent).bold()]);
        for (key, value) in [("artist", &item.artist), ("album", &item.album)] {
            if let Some(value) = value {
                lines.push(field(key, [span(value, Token::Fg)]));
            }
        }
        let (icon, color) = match (player.playing, player.stopped) {
            (true, _) => (look.glyphs.play(), Token::Accent),
            (false, false) => (look.glyphs.pause(), Token::Dim),
            (false, true) => (look.glyphs.stop(), Token::Dim),
        };
        let total = item.duration_ms.map_or("-:--".to_owned(), time);
        let times = format!(" {} / {total}", time(position_ms));
        lines.push(field("time", [span(icon, color), span(times, Token::Fg)]));
    } else {
        lines.push(vec![span("nada tocando", Token::Dim)]);
    }
    Pane {
        label: "now playing",
        lines,
    }
}

pub fn library(counts: &Counts) -> Pane {
    let number = |key, count: u32| field(key, [span(count.to_string(), Token::Fg)]);
    let lines = if counts.folders == 0 {
        let text = "nenhuma pasta · :library add <caminho>";
        vec![vec![span(text, Token::Dim)]]
    } else {
        vec![
            number("folders", counts.folders),
            number("artists", counts.artists),
            number("albums", counts.albums),
            number("tracks", counts.tracks),
            field("time", [span(long_time(counts.duration_ms), Token::Fg)]),
        ]
    };
    Pane {
        label: "library",
        lines,
    }
}

/// The panes side by side or, with one column, one under the other. One without room goes
/// away whole.
pub fn arrange(
    panes: Vec<Pane>,
    columns: usize,
    gap: usize,
    area: Area,
    look: &Look,
) -> Vec<Placed> {
    let width = area.width.saturating_sub(gap * (columns - 1)) / columns;
    let mut placed = Vec::new();
    let mut heights = vec![0; columns];
    for (index, pane) in panes.into_iter().enumerate() {
        let column = index % columns;
        let room = area.height.saturating_sub(heights[column]);
        let top = area.y + heights[column];
        let lines = pane.draw(width, room, look);
        heights[column] += lines.len();
        let x = area.x + column * (width + gap);
        let lines = lines.into_iter().enumerate();
        placed.extend(lines.map(|(row, line)| Placed {
            x,
            y: top + row,
            line,
        }));
    }
    placed
}

/// `1:01`
fn time(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// `3h 2min`
fn long_time(ms: u64) -> String {
    let seconds = ms / 1000;
    match (seconds / 3600, seconds / 60 % 60) {
        (0, 0) => format!("{seconds}s"),
        (0, minutes) => format!("{minutes}min"),
        (hours, minutes) => format!("{hours}h {minutes}min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::{LOOK, plain};

    fn panes() -> Vec<Pane> {
        let counts = Counts {
            folders: 1,
            ..Counts::default()
        };
        vec![
            now_playing(&PlayerState::default(), 0, &LOOK),
            library(&counts),
        ]
    }

    #[test]
    fn a_pane_without_room_goes_away_whole() {
        let rows = |columns, width, height| {
            let area = Area {
                x: 0,
                y: 0,
                width,
                height,
            };
            arrange(panes(), columns, 1, area, &LOOK).len()
        };
        assert_eq!(rows(2, 80, 20), 3 + 7);
        assert_eq!(rows(2, 80, 6), 3);
        assert_eq!(rows(1, 40, 10), 3 + 7);
        assert_eq!(rows(1, 40, 9), 3);
        assert_eq!(rows(1, 40, 2), 0);
        assert_eq!(rows(1, 20, 20), 0);
    }

    #[test]
    fn a_pane_has_its_label_on_the_border() {
        let lines = panes().remove(0).draw(24, 3, &LOOK);
        let lines: Vec<_> = lines.iter().map(|line| plain(line)).collect();
        assert_eq!(
            lines,
            [
                "┌─ now playing ────────┐",
                "│ nada tocando         │",
                "└──────────────────────┘",
            ]
        );
    }
}
