// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The current track in the home, and panes side by side. Where the panes of the home go is in
//! `board`.

use crate::logo::{LOGOS, Logo};
use crate::now::Now;
use crate::pane::Pane;
use crate::text::{Line, Look, Placed, span};
use crate::theme::Token;

/// Where the panes may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl Area {
    pub fn has(&self, x: usize, y: usize) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

/// What the border and the space inside it take from a pane, and its name.
const FRAME: usize = 4;
const FRAME_ROWS: usize = 3;

/// The columns of the cover, and the least that a pane has inside with it.
const COVERS: [(usize, usize); 2] = [(16, 34), (8, 24)];

/// Between the cover and the text.
const GAP: usize = 2;

/// How many colors of the cover there are, and how many columns each has at most.
const COLORS: usize = 8;
const COLOR_WIDTH: usize = 3;

/// The columns that the text has beside the logo: the art starts with blanks, so some of them are
/// over it.
const BESIDE_LOGO: usize = 16;

/// The columns of the longest text that is always there: `codec    flac 912k 44.1k`.
const FACTS: usize = 24;

/// The largest logo that fits whole in a pane of this size, if any.
pub fn logo(width: usize, height: usize) -> Option<&'static Logo> {
    let beside = FRAME + COVERS[0].0 + GAP + BESIDE_LOGO;
    LOGOS
        .iter()
        .find(|logo| width >= beside + logo.width && height >= logo.height + FRAME_ROWS)
}

/// The current track, with its cover on the left and the `logo`, if any, on the right. It
/// is at most `height` rows tall: without room, first the cover goes away, and then the last rows
/// of the text. Answers how many columns the cover has too.
pub fn now_playing(
    now: &Now,
    width: usize,
    height: usize,
    logo: Option<&Logo>,
    look: &Look,
) -> (Pane, usize) {
    let pane = |lines| Pane {
        card: true,
        label: "now playing".to_owned(),
        live: now.item().map(|_| now.player.playing),
        lines,
        ..Pane::default()
    };
    if now.item().is_none() {
        return (pane(vec![vec![span("nada tocando", Token::Dim)]]), 0);
    }
    let inside = width.saturating_sub(FRAME);
    let rows = height.saturating_sub(FRAME_ROWS);
    let mut covers = COVERS.iter();
    let cover = covers.find(|(columns, least)| inside >= *least && rows >= columns / 2);
    let columns = cover.map_or(0, |(columns, _)| *columns);
    let before = if columns > 0 { columns + GAP } else { 0 };
    let beside = inside - before;

    // Where each row of the logo starts.
    let art = logo.map(Logo::rows).unwrap_or_default();
    let free = beside.saturating_sub(logo.map_or(0, |logo| logo.width));
    let start = free
        .max(BESIDE_LOGO)
        .min(FACTS + 1 + free.saturating_sub(FACTS + 1) / 2);
    let room = |row: usize| match art.get(row) {
        Some((blanks, _)) => (start + blanks).saturating_sub(1).min(beside),
        None => beside,
    };
    let mut text = facts(now, beside, room, look);
    text.truncate(rows);
    let count = text.len().max(columns / 2).max(art.len());
    text.resize(count, Line::new());
    let mut art = art.into_iter();
    for line in &mut text {
        // Only the title may be over the logo, and what is under it is not drawn.
        let taken = look.width(line);
        if let Some((blanks, art)) = art.next()
            && let Some(space) = (start + blanks).checked_sub(taken)
        {
            line.push(span(" ".repeat(space), Token::Fg));
            line.extend(art);
        }
    }
    if columns == 0 {
        return (pane(text), 0);
    }
    let mut cover = now.picture().draw(columns, look).into_iter();
    let row = |text: Line| {
        let blank = || vec![span(" ".repeat(columns), Token::Fg)];
        let mut line = cover.next().unwrap_or_else(blank);
        line.push(span(" ".repeat(GAP), Token::Fg));
        line.extend(text);
        line
    };
    (pane(text.into_iter().map(row).collect()), columns)
}

/// The title, what is known of the track and the colors of its cover. `room` is how many columns
/// each row has, but for the title, which has all of them.
fn facts(now: &Now, width: usize, room: impl Fn(usize) -> usize, look: &Look) -> Vec<Line> {
    let title = look.fit(now.title(), width);
    let mut lines = vec![vec![span(title, Token::Accent).bold()]];
    let item = now.item();
    let time = [now.elapsed(), now.total()].to_vec();
    // The parts of each, and what is between them. Without room, the last ones go away.
    let known = [
        (
            "artist",
            item.and_then(|item| item.artist.clone())
                .into_iter()
                .collect(),
            "",
        ),
        (
            "album",
            item.and_then(|item| item.album.clone())
                .into_iter()
                .collect(),
            "",
        ),
        ("time", time, " / "),
        ("codec", now.codec(), " "),
        ("queue", now.place().into_iter().collect::<Vec<_>>(), ""),
    ];
    let key_width = if width < FACTS { 7 } else { 9 };
    for (key, mut parts, between) in known {
        if parts.is_empty() {
            continue;
        }
        let room = room(lines.len()).saturating_sub(key_width);
        while parts.len() > 1 && (look.measure)(&parts.join(between)) > room {
            parts.pop();
        }
        lines.push(vec![
            span(format!("{key:<key_width$}"), Token::Dim),
            span(look.fit(&parts.join(between), room), Token::Fg),
        ]);
    }
    lines.resize(lines.len().max(COVERS[0].0 / 2 - 1), Line::new());
    let palette = now.picture().palette(COLORS);
    let whole = room(lines.len()).min(COLORS * COLOR_WIDTH) / COLORS * COLORS;
    let edge = |at: usize| at * whole / palette.len();
    let cell = |at: usize| " ".repeat(edge(at + 1) - edge(at));
    let colors = palette.iter().enumerate();
    lines.push(
        colors
            .map(|(at, color)| span(cell(at), *color).on(*color))
            .collect(),
    );
    lines
}

/// The panes side by side, in columns of these widths, or one under the other if there is only
/// one. One without room goes away whole.
pub fn arrange(
    panes: Vec<Pane>,
    widths: &[usize],
    gap: usize,
    area: Area,
    look: &Look,
) -> Vec<Placed> {
    let mut placed = Vec::new();
    let mut heights = vec![0; widths.len()];
    for (index, pane) in panes.into_iter().enumerate() {
        let column = index % widths.len();
        let room = area.height.saturating_sub(heights[column]);
        let top = area.y + heights[column];
        let lines = pane.draw(widths[column], room, look);
        heights[column] += lines.len();
        let x = area.x
            + widths[..column]
                .iter()
                .map(|width| width + gap)
                .sum::<usize>();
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

    fn rows(title: &str, width: usize, height: usize, logo: Option<&Logo>) -> (Vec<String>, usize) {
        let item = QueueItem {
            title: title.to_owned(),
            artist: Some("Vela Norte".to_owned()),
            album: Some("Costa Clara".to_owned()),
            duration_ms: Some(162_000),
            ..QueueItem::default()
        };
        let player = PlayerState {
            item: (!title.is_empty()).then_some(item),
            ..PlayerState::default()
        };
        let now = Now {
            player: &player,
            position_ms: 61_000,
            details: &Details::default(),
            place: Some((3, 14)),
            queue_is_empty: false,
        };
        let (pane, columns) = now_playing(&now, width, height, logo, &LOOK);
        let inside = width - FRAME;
        assert!(pane.lines.iter().all(|line| LOOK.width(line) <= inside));
        assert!(pane.height() <= height);
        let rows = pane
            .lines
            .iter()
            .map(|line| plain(line).trim_end().to_owned());
        (rows.collect(), columns)
    }

    #[test]
    fn the_track_beside_its_cover() {
        let (rows, columns) = rows("Farol", 53, 40, None);
        assert_eq!((rows.len(), columns), (8, 16));
        let text = |row: &String| row.chars().skip(18).collect::<String>();
        assert_eq!(
            rows[..6].iter().map(text).collect::<Vec<_>>(),
            [
                "Farol",
                "artist   Vela Norte",
                "album    Costa Clara",
                "time     1:01 / 2:42",
                "queue    3 / 14",
                "",
            ]
        );
    }

    #[test]
    fn it_gives_way_in_order() {
        let size = |width, height| {
            let (rows, columns) = rows("Farol", width, height, None);
            (rows.len(), columns)
        };
        assert_eq!(size(40, 11), (8, 16));
        assert_eq!(size(35, 11), (8, 8));
        assert_eq!(size(26, 11), (8, 0));
        assert_eq!(size(53, 8), (5, 8));
        assert_eq!(size(53, 5), (2, 0));
        assert_eq!(rows("", 53, 40, None).0, ["nada tocando"]);
        // The columns are few: what is less important is not there, and nothing is cut in half.
        let (narrow, _) = rows("Farol", 40, 11, None);
        assert!(narrow[3].ends_with("time   1:01 / 2:42"), "{narrow:?}");
    }

    #[test]
    fn the_largest_logo_that_fits() {
        let width = |width, height| logo(width, height).map(|logo| logo.width);
        assert_eq!(width(78, 22), Some(40));
        assert_eq!(width(77, 40), Some(32));
        assert_eq!(width(190, 21), Some(32));
        assert_eq!(width(70, 18), Some(32));
        assert_eq!(width(69, 40), None);
        assert_eq!(width(190, 17), None);
    }

    #[test]
    fn only_the_title_goes_over_the_logo() {
        let long = "Quando o Vento Vira no Fim da Tarde de Ontem, Outra Vez";
        for (width, title) in [
            (70, &long[..45]),
            (77, &long[..45]),
            (78, long),
            (85, long),
            (100, long),
            (120, long),
        ] {
            let logo = logo(width, 40).unwrap();
            let (short, _) = rows("Farol", width, 40, Some(logo));
            assert_eq!(short.len(), logo.height);
            let art: usize = short.iter().map(|row| row.matches('l').count()).sum();
            let drawn = logo.rows();
            let whole = drawn
                .iter()
                .map(|(_, line)| plain(line).matches('l').count());
            // And the four of the text.
            assert_eq!(art, whole.sum::<usize>() + 4, "{short:#?}");
            let (over, _) = rows(title, width, 40, Some(logo));
            assert!(over[0].contains(title), "{over:#?}");
            assert_eq!(over[1..], short[1..]);
        }
    }

    #[test]
    fn a_pane_without_room_goes_away_whole() {
        let rows = |columns: usize, width: usize, height| {
            let area = Area {
                x: 0,
                y: 0,
                width,
                height,
            };
            let pane = |count| Pane {
                lines: vec![Line::new(); count],
                ..Pane::default()
            };
            let widths = vec![(width + 1) / columns - 1; columns];
            arrange(vec![pane(1), pane(5)], &widths, 1, area, &LOOK).len()
        };
        assert_eq!(rows(2, 80, 20), 3 + 7);
        assert_eq!(rows(2, 80, 6), 3);
        assert_eq!(rows(1, 40, 10), 3 + 7);
        assert_eq!(rows(1, 40, 9), 3);
        assert_eq!(rows(1, 40, 2), 0);
        assert_eq!(rows(1, 20, 20), 0);
    }
}
