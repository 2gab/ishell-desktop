// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The mode of the player: the cover on the left and, on the right, the track, where it is,
//! the buttons and what comes next. As on Android with the phone lying down.

use ishell_proto::event::Repeat;

use crate::home::Area;
use crate::now::Now;
use crate::pane::{NARROWEST, Pane, boxed};
use crate::text::{Line, Look, Placed, Span, span};
use crate::theme::Token;
use crate::words::join;

/// The side that the pixels of a cover are a part of.
const SIDE: usize = 16;

/// What the border and the space inside it take from a pane, on both sides together.
const FRAME: usize = 4;

/// `side_by_side`: without it, the cover goes over the rest, if there is room.
///
/// The area is what is left below everything but the cover, for the bars: they are never
/// between the parts.
pub fn draw(
    now: &Now,
    area: Area,
    gap: usize,
    side_by_side: bool,
    look: &Look,
) -> (Vec<Placed>, Area) {
    let largest = |width: usize, height: usize| {
        let columns = width.saturating_sub(FRAME) / SIDE;
        let rows = height.saturating_sub(2) / (SIDE / 2);
        columns.min(rows) * SIDE
    };
    let frame = |columns: usize, room: usize| {
        if columns == 0 {
            return Vec::new();
        }
        let pane = Pane {
            focused: true,
            foot: now.place().unwrap_or_default(),
            lines: now.picture().draw(columns, look),
            ..now.pane()
        };
        pane.draw(columns + FRAME, room, look)
    };
    let mut placed = Vec::new();
    let mut place = |x: usize, y: usize, lines: Vec<Line>| {
        let lines = lines.into_iter().zip(y..);
        placed.extend(lines.map(|(line, y)| Placed { x, y, line }));
    };
    let middle = |of: usize, size: usize| of.saturating_sub(size) / 2;
    // One row apart from what is over it.
    let free = |x: usize, from: usize, to: usize| Area {
        x: area.x + x,
        y: area.y + from + 1,
        width: area.width - x,
        height: to.saturating_sub(from + 1),
    };

    if side_by_side {
        // The other half is for the text, whatever the height.
        let columns = largest(area.width / 2, area.height);
        let cover = frame(columns, area.height);
        let left = if cover.is_empty() {
            0
        } else {
            columns + FRAME + gap
        };
        let controls = controls(now, area.width - left, area.height, look);
        let (top, lowest) = (
            middle(area.height, cover.len()),
            area.height - controls.len(),
        );
        // From the first row of the picture, inside its frame, or higher if they don't fit below.
        let y = if cover.is_empty() {
            middle(area.height, controls.len())
        } else {
            lowest.min(top + 1)
        };
        // They stand on the same row as the cover, unless it is too short for that.
        let (end, bottom) = (y + controls.len(), top + cover.len());
        let bottom = if bottom > end + 1 {
            bottom
        } else {
            area.height
        };
        place(area.x, area.y + top, cover);
        place(area.x + left, area.y + y, controls);
        (placed, free(left, end, bottom))
    } else {
        let controls = controls(now, area.width, area.height, look);
        let room = area.height - controls.len();
        let columns = largest(area.width, room);
        let cover = frame(columns, room);
        let y = middle(room, cover.len());
        let below = y + cover.len();
        let end = below + controls.len();
        place(
            area.x + middle(area.width, columns + FRAME),
            area.y + y,
            cover,
        );
        place(area.x, area.y + below, controls);
        (placed, free(0, end, area.height))
    }
}

/// Everything but the cover, one part right below the other. Without room, the parts that say
/// the least go away whole.
fn controls(now: &Now, width: usize, height: usize, look: &Look) -> Vec<Line> {
    if width < NARROWEST {
        return Vec::new();
    }
    let (track, technical) = track(now, width, look);
    let blank = vec![Line::new()];
    // With the order in which they go away.
    let mut parts = [
        (5, track),
        (1, technical),
        (0, blank),
        (4, progress(now, width, look)),
        (2, buttons(now, width, look)),
        (3, next(now, width, look)),
    ];
    for turn in 0..=5 {
        if parts.iter().map(|(_, lines)| lines.len()).sum::<usize>() <= height {
            break;
        }
        for (when, lines) in &mut parts {
            if *when == turn {
                lines.clear();
            }
        }
    }
    parts.into_iter().flat_map(|(_, lines)| lines).collect()
}

/// The title and `artist · album · year`, and then `mp3 320k 44.1k · plays 9`, all centered
/// on a patch as wide as the widest.
fn track(now: &Now, width: usize, look: &Look) -> (Vec<Line>, Vec<Line>) {
    let title = |text: &str| vec![span(text, Token::Accent).bold()];
    let mut lines = Vec::new();
    let mut technical = Vec::new();
    if let Some(item) = now.item() {
        lines.push(title(now.title()));
        let year = now.track().and_then(|track| track.year);
        let year = year.map(|year| span(year.to_string(), Token::Dim));
        let credit = |text: &Option<String>| text.as_ref().map(|text| span(text, Token::Fg));
        let (artist, album) = (credit(&item.artist), credit(&item.album));
        let whole = dotted([artist.clone(), album.clone(), year.clone()]);
        if look.width(&whole) + FRAME <= width {
            lines.push(whole);
        } else {
            lines.extend([dotted([artist]), dotted([album, year])]);
        }
        lines.retain(|line| !line.is_empty());
        let codec = Some(now.codec().join(" ")).filter(|codec| !codec.is_empty());
        let plays = now.plays().map(|plays| format!("plays {plays}"));
        let known = join([codec, plays]);
        if !known.is_empty() {
            technical.push(vec![span(known, Token::Dim)]);
        }
    } else {
        lines.push(title("no track loaded"));
        lines.push(vec![span("nada tocando · :4 abre a library", Token::Dim)]);
    }
    let all = || lines.iter().chain(&technical);
    let widest = all().map(|line| look.width(line)).max().unwrap_or_default();
    let patch = (widest + FRAME).min(width);
    let centered = |line: Line| {
        let room = patch - FRAME;
        let before = room.saturating_sub(look.width(&line)) / 2;
        let mut row = vec![span(" ".repeat(FRAME / 2 + before), Token::Fg)];
        row.extend(look.fill(line, room - before, Token::Panel));
        let mut whole = vec![span(" ".repeat((width - patch) / 2), Token::Fg)];
        whole.extend(look.fill(row, patch, Token::Panel));
        whole
    };
    (
        lines.clone().into_iter().map(centered).collect(),
        technical.clone().into_iter().map(centered).collect(),
    )
}

fn dotted<const N: usize>(parts: [Option<Span>; N]) -> Line {
    let mut line = Line::new();
    for part in parts.into_iter().flatten() {
        if !line.is_empty() {
            line.push(span(" · ", Token::Faint));
        }
        line.push(part);
    }
    line
}

/// `1:01 ■■■■■■ 2:42`
fn progress(now: &Now, width: usize, look: &Look) -> Vec<Line> {
    let (elapsed, total) = (now.elapsed(), now.total());
    let taken = (look.measure)(&elapsed) + (look.measure)(&total) + 2;
    let cells = (width - FRAME).saturating_sub(taken);
    let duration = now.item().and_then(|item| item.duration_ms);
    let lit = blocks(now.position_ms, duration.unwrap_or_default(), cells);
    let [on, off] = look.glyphs.blocks();
    let line = vec![
        span(format!("{elapsed} "), Token::Fg),
        span(on.repeat(lit), Token::Accent),
        span(off.repeat(cells - lit), Token::Surface),
        span(format!(" {total}"), Token::Dim),
    ];
    boxed(line, width, Token::Border, Token::Panel, look)
}

/// How many of `cells` are lit for `value` out of `most`: anything at all lights one.
fn blocks(value: u64, most: u64, cells: usize) -> usize {
    if value == 0 || most == 0 || cells == 0 {
        return 0;
    }
    let share = value as f64 / most as f64 * cells as f64;
    (share.round() as usize).clamp(1, cells)
}

/// Previous, play or pause, and next. The one in the middle is wider.
fn buttons(now: &Now, width: usize, look: &Look) -> Vec<Line> {
    let side = (width - 2) * 5 / 17;
    let middle = width - 2 - side * 2;
    let glyphs = look.glyphs;
    let action = if now.player.playing {
        glyphs.pause()
    } else {
        glyphs.play()
    };
    let button = |icon: &str, width: usize, color, border, bg| {
        let before = (width - FRAME).saturating_sub((look.measure)(icon)) / 2;
        let icon = if now.queue_is_empty {
            span(icon, Token::Faint)
        } else {
            span(icon, color)
        };
        let line = vec![span(" ".repeat(before), Token::Fg), icon];
        boxed(line, width, border, bg, look)
    };
    let (fg, accent) = (Token::Fg, Token::Accent);
    let previous = button(glyphs.previous(), side, fg, Token::Border, Token::Panel);
    let play = button(action, middle, accent, accent, Token::AccentPanel);
    let next = button(glyphs.next(), side, fg, Token::Border, Token::Panel);
    let space = || vec![span(" ", Token::Fg)];
    let rows = previous.into_iter().zip(play).zip(next);
    rows.map(|((previous, play), next)| [previous, space(), play, space(), next].concat())
        .collect()
}

/// `next Rua Sete · ⇄ off · ↻ all`, or that nothing comes next, as the queue of the home
/// says it on Android.
fn next(now: &Now, width: usize, look: &Look) -> Vec<Line> {
    let mode = |icon: &str, value: &str, on: bool| {
        [
            span(" · ", Token::Faint),
            span(format!("{icon} "), Token::Dim),
            span(value, if on { Token::Ok } else { Token::Dim }),
        ]
    };
    let shuffle = now.player.shuffle;
    let repeat = match now.player.repeat {
        Repeat::Off => "off",
        Repeat::All => "all",
        Repeat::One => "one",
    };
    let on_off = if shuffle { "on" } else { "off" };
    let mut modes = mode(look.glyphs.shuffle(), on_off, shuffle).to_vec();
    let repeats = now.player.repeat != Repeat::Off;
    modes.extend(mode(look.glyphs.repeat(), repeat, repeats));
    let inside = width - FRAME;
    let left = if let Some(item) = &now.player.next {
        let key = span("next ", Token::Dim);
        let room = inside.saturating_sub(look.width(&modes) + (look.measure)(&key.text));
        vec![key, span(look.fit(&item.title, room), Token::Fg)]
    } else if now.queue_is_empty {
        vec![span("fila vazia", Token::Dim)]
    } else {
        vec![span("fim da fila", Token::Dim)]
    };
    let line = look.ends(&left, &modes, inside, 0);
    let line = line.unwrap_or_else(|| left.clone());
    boxed(line, width, Token::Border, Token::Panel, look)
}

#[cfg(test)]
mod tests {
    use ishell_proto::event::{PlayerState, QueueItem};
    use ishell_proto::library::Track;

    use super::*;
    use crate::now::Details;
    use crate::text::tests::{LOOK, plain};

    fn item(title: &str) -> QueueItem {
        QueueItem {
            title: title.to_owned(),
            recording_id: Some(title.to_owned()),
            artist: Some("Vela Norte".to_owned()),
            album: Some("Costa Clara".to_owned()),
            duration_ms: Some(160_000),
            ..QueueItem::default()
        }
    }

    fn rows(player: &PlayerState, details: &Details, width: usize, height: usize) -> Vec<String> {
        let now = Now {
            player,
            position_ms: 80_000,
            details,
            place: Some((3, 14)),
            queue_is_empty: false,
        };
        let lines = controls(&now, width, height, &LOOK);
        lines.iter().map(|line| plain(line)).collect()
    }

    fn playing() -> (PlayerState, Details) {
        let player = PlayerState {
            playing: true,
            item: Some(item("Farol")),
            next: Some(item("Rua Sete")),
            ..PlayerState::default()
        };
        let track = Track {
            recording_id: "Farol".to_owned(),
            year: Some(2024),
            codec: Some("mp3".to_owned()),
            bitrate: Some(320),
            sample_rate: Some(44_100),
            ..Track::default()
        };
        let details = Details {
            track: Some(track),
            plays: Some(("Farol".to_owned(), Default::default())),
            cover: None,
        };
        (player, details)
    }

    #[test]
    fn the_track_and_what_can_be_done_with_it() {
        let (player, details) = playing();
        let expected = [
            "                  Farol             ",
            "     Vela Norte · Costa Clara · 2024  ",
            "        mp3 320k 44.1k · plays 0     ",
            "",
            "┌────────────────────────────────────────┐",
            "│ 1:20 ■■■■■■■■■■■■■■■■■■■■■■■■■■■■ 2:40 │",
            "└────────────────────────────────────────┘",
            "┌─────────┐ ┌────────────────┐ ┌─────────┐",
            "│    ⏮    │ │       ⏸        │ │    ⏭    │",
            "└─────────┘ └────────────────┘ └─────────┘",
            "┌────────────────────────────────────────┐",
            "│ next Rua Sete          · ⇄ off · ↻ off │",
            "└────────────────────────────────────────┘",
        ];
        let rows = rows(&player, &details, 42, 13);
        let trimmed = |row: &str| row.trim_end().to_owned();
        assert_eq!(
            rows.iter().map(|row| trimmed(row)).collect::<Vec<_>>(),
            expected.map(trimmed)
        );
    }

    #[test]
    fn what_is_of_another_track_is_not_shown() {
        let (mut player, details) = playing();
        player.item = Some(item("Sal"));
        let rows = rows(&player, &details, 42, 13).concat();
        assert!(!rows.contains("2024") && !rows.contains("plays"), "{rows}");
    }

    #[test]
    fn it_starts_at_the_top_of_the_picture_with_no_gap() {
        let (player, details) = playing();
        let now = Now {
            player: &player,
            position_ms: 0,
            details: &details,
            place: None,
            queue_is_empty: false,
        };
        for (width, height) in [(78, 20), (116, 30), (186, 44)] {
            let area = Area {
                x: 0,
                y: 0,
                width,
                height,
            };
            let (placed, _) = draw(&now, area, 1, true, &LOOK);
            let (cover, rest): (Vec<_>, Vec<_>) = placed.iter().partition(|line| line.x == 0);
            let rows: Vec<_> = rest.iter().map(|line| line.y).collect();
            let top = cover[0].y + 1;
            assert_eq!(
                rows,
                (top..top + 13).collect::<Vec<_>>(),
                "{width}×{height}"
            );
        }
    }

    #[test]
    fn what_is_left_is_below_every_part_but_the_cover() {
        let (player, details) = playing();
        let now = Now {
            player: &player,
            position_ms: 0,
            details: &details,
            place: None,
            queue_is_empty: false,
        };
        for width in 0..200 {
            for (height, side_by_side) in [(3, true), (20, true), (44, true), (40, false)] {
                let area = Area {
                    x: 2,
                    y: 1,
                    width,
                    height,
                };
                let (placed, free) = draw(&now, area, 1, side_by_side, &LOOK);
                if free.width == 0 || free.height == 0 {
                    continue;
                }
                assert!(free.x + free.width <= 2 + width && free.y + free.height <= 1 + height);
                for Placed { x, y, line } in placed {
                    let is_beside = x + LOOK.width(&line) <= free.x;
                    assert!(
                        is_beside || y + 1 < free.y,
                        "{width}×{height}: {x} {y} {free:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_end_of_the_queue_is_said() {
        let (mut player, details) = playing();
        player.next = None;
        let rows = rows(&player, &details, 42, 13);
        assert_eq!(rows[11], "│ fim da fila            · ⇄ off · ↻ off │");
    }

    #[test]
    fn the_title_does_not_repeat_the_artist() {
        let (mut player, details) = playing();
        player.item.as_mut().unwrap().title = "Vela Norte - Farol".to_owned();
        assert_eq!(rows(&player, &details, 42, 13)[0].trim(), "Farol");
    }

    #[test]
    fn the_parts_go_away_whole() {
        let (player, details) = playing();
        let count = |height| rows(&player, &details, 42, height).len();
        let counts = [13, 12, 11, 10, 8, 7, 5, 4, 2, 1, 0].map(count);
        assert_eq!(counts, [13, 12, 11, 8, 8, 5, 5, 2, 2, 0, 0]);
        assert!(rows(&player, &details, NARROWEST - 1, 13).is_empty());
    }

    #[test]
    fn anything_at_all_lights_a_block() {
        assert_eq!(blocks(0, 100, 10), 0);
        assert_eq!(blocks(1, 100_000, 10), 1);
        assert_eq!(blocks(50, 100, 10), 5);
        assert_eq!(blocks(200, 100, 10), 10);
        assert_eq!(blocks(5, 0, 10), 0);
        assert_eq!(blocks(5, 10, 0), 0);
    }
}
