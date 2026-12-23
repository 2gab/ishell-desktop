// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The home, with the panes that already have something true to show. The whole board
//! comes in D13.

use ishell_proto::library::Counts;

use crate::cover::SIDE;
use crate::logo;
use crate::now::Now;
use crate::pane::{Pane, field};
use crate::text::{Line, Look, Placed, span};
use crate::theme::{SAMPLE, Token};
use crate::words::long_time;

/// Where the panes may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// How many columns each size of the cover has, and the least that a pane has inside with it.
const COVERS: [(usize, usize); 2] = [(SIDE * 2, 80), (SIDE, 38)];

/// The current track with its cover and the palette of the theme and, where nothing touches
/// it, the logo. `width` is the one of the pane, and `height` how tall it may be: without
/// room for the cover, there is only the text.
pub fn now_playing(now: &Now, width: usize, height: usize, look: &Look) -> Pane {
    let pane = |lines| Pane {
        label: "now playing".to_owned(),
        live: now.item().map(|_| now.player.playing),
        lines,
        ..Pane::default()
    };
    if now.item().is_none() {
        return pane(vec![vec![span("nada tocando", Token::Dim)]]);
    }
    let (inside, rows) = (width.saturating_sub(4), height.saturating_sub(2));
    let fits = |&&(columns, least): &&(usize, usize)| inside >= least && rows >= columns / 2;
    let Some((columns, _)) = COVERS.iter().find(fits) else {
        let mut lines = track(now, inside, look);
        lines.push(palette(inside));
        // The palette is the first to go, and then what the player also says.
        lines.truncate(rows);
        return pane(lines);
    };
    let gap = 2;
    let beside = inside - columns - gap;
    let mut text = track(now, beside, look);
    text.resize(columns / 2 - 1, Line::new());
    text.push(palette(beside));
    with_logo(&mut text, beside, look);
    let cover = now.picture().draw(*columns, look).into_iter();
    let rows = cover.zip(text).map(|(mut line, text)| {
        line.push(span(" ".repeat(gap), Token::Fg));
        line.extend(text);
        line
    });
    pane(rows.collect())
}

/// The most important first.
fn track(now: &Now, width: usize, look: &Look) -> Vec<Line> {
    let Some(item) = now.item() else {
        return Vec::new();
    };
    let mut lines = vec![vec![
        span(look.fit(&item.title, width), Token::Accent).bold(),
    ]];
    let mut add = |key: &str, value: Option<String>| {
        if let Some(value) = value {
            lines.push(field(key, [span(value, Token::Fg)]));
        }
    };
    add("artist", item.artist.clone());
    add("album", item.album.clone());
    add("time", Some(format!("{} / {}", now.elapsed(), now.total())));
    let mut codec = now.codec();
    let room = width.saturating_sub(look.width(&field("codec", [])));
    while codec.len() > 1 && (look.measure)(&codec.join(" ")) > room {
        codec.pop();
    }
    add(
        "codec",
        Some(codec.join(" ")).filter(|codec| !codec.is_empty()),
    );
    add("queue", now.place());
    lines
}

/// As wide as the text, with every color of the same size.
fn palette(width: usize) -> Line {
    let cell = " ".repeat(width / SAMPLE.len());
    SAMPLE.map(|token| span(&cell, token).on(token)).to_vec()
}

/// Puts the logo on the right of the text, whole or not at all.
fn with_logo(text: &mut [Line], width: usize, look: &Look) {
    let logo = logo::small();
    let Some(left) = width.checked_sub(logo::SMALL_WIDTH) else {
        return;
    };
    let starts = |blanks: usize| left + blanks;
    let mut rows = text.iter().zip(&logo);
    let free = rows.all(|(line, (blanks, _))| look.width(line) + 2 <= starts(*blanks));
    if text.len() <= logo.len() || !free {
        return;
    }
    for (line, (blanks, art)) in text.iter_mut().zip(logo) {
        let before = starts(blanks) - look.width(line);
        line.push(span(" ".repeat(before), Token::Fg));
        line.extend(art);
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
        label: "library".to_owned(),
        lines,
        ..Pane::default()
    }
}

/// The width of each column.
pub fn column(columns: usize, gap: usize, area: Area) -> usize {
    area.width.saturating_sub(gap * (columns - 1)) / columns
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
    let width = column(columns, gap, area);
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

#[cfg(test)]
mod tests {
    use ishell_proto::event::{PlayerState, QueueItem};

    use super::*;
    use crate::now::Details;
    use crate::text::tests::{LOOK, plain};

    fn now_with(item: Option<QueueItem>, width: usize, height: usize) -> Pane {
        let player = PlayerState {
            item,
            ..PlayerState::default()
        };
        let now = Now {
            player: &player,
            position_ms: 0,
            details: &Details::default(),
            place: Some((3, 14)),
            queue_is_empty: false,
        };
        now_playing(&now, width, height, &LOOK)
    }

    fn panes() -> Vec<Pane> {
        let counts = Counts {
            folders: 1,
            ..Counts::default()
        };
        vec![now_with(None, 40, 20), library(&counts)]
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

    #[test]
    fn the_logo_is_whole_or_is_not_there() {
        let rows = |title: &str, width, height| {
            let item = QueueItem {
                title: title.to_owned(),
                artist: Some("Vela Norte".to_owned()),
                ..QueueItem::default()
            };
            let pane = now_with(Some(item), width, height);
            pane.lines
                .iter()
                .map(|line| plain(line))
                .collect::<Vec<_>>()
        };
        let has_logo = |rows: &[String]| rows.iter().any(|row| row.contains("lllll"));
        let long = "Quando o Vento Vira no Fim da Tarde de Ontem";
        for (title, width, count, logo) in [
            ("Sal", 92, 16, true),
            (long, 92, 16, false),
            ("Sal", 83, 8, false),
        ] {
            let rows = rows(title, width, 30);
            assert_eq!(
                (rows.len(), has_logo(&rows)),
                (count, logo),
                "{title} {width}"
            );
        }
        // The cover gives way to the text, and the palette goes before it.
        assert_eq!(rows("Sal", 92, 17).len(), 8);
        assert_eq!(rows("Sal", 41, 30).len(), 5);
        assert_eq!(rows("Sal", 92, 6)[3], "queue    3 / 14");
    }
}
