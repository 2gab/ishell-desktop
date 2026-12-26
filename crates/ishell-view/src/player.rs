// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The mode of the player, as on Android: one column in the middle of the screen, with the cover
//! and the track at the top and, right above the modeline, where it is, the buttons and what comes
//! next. What is left of the screen is between them.

use ishell_proto::event::Repeat;

use crate::home::Area;
use crate::now::Now;
use crate::pane::{NARROWEST, Pane, boxed};
use crate::text::{Line, Look, Placed, span};
use crate::theme::Token;
use crate::words::join;

/// What the border and the space inside it take from a pane, on both sides together.
const FRAME: usize = 4;

/// How wide the column is, and what is left beside it on a narrow screen.
const COLUMN: usize = 64;
const BESIDE: usize = 4;

/// The blank rows under the tabs.
const ABOVE: usize = 2;

/// The fewest rows of a cover that is still a picture.
const SHORTEST_COVER: usize = 4;

/// The border of the pane of the cover, with its name on it, and the row under it.
const COVER_FRAME: usize = 2;
const COVER_GAP: usize = 1;

/// The narrowest pane of the cover, which has `● now playing` whole on its border.
const NARROWEST_COVER: usize = 20;

/// The narrowest block of the track, so that a small cover doesn't cut the title.
const NARROWEST_TRACK: usize = 40;

/// Where the column goes, from the top of `area` to its bottom, if there is room for it.
pub fn column(area: Area) -> Option<Area> {
    let width = area.width.saturating_sub(BESIDE).min(COLUMN);
    (width >= NARROWEST).then(|| Area {
        x: area.x + (area.width - width) / 2,
        width,
        ..area
    })
}

/// `area` is everything between the tabs and the modeline. Answers where the cover of the track is
/// too, if it has one.
pub fn draw(now: &Now, area: Area, look: &Look) -> (Vec<Placed>, Option<Area>) {
    let Some(Area { width, .. }) = column(area) else {
        return (Vec::new(), None);
    };
    let (top, bottom) = parts(now, width, area.height, look);
    let taken = top.iter().chain(&bottom).map(Vec::len).sum::<usize>();
    let left = area.height - taken;

    let mut placed = Vec::new();
    let mut place = |y: usize, lines: Vec<Line>| {
        let lines = lines.into_iter().zip(area.y + y..);
        placed.extend(lines.filter(|(line, _)| !line.is_empty()).map(|(line, y)| {
            let x = area.x + (area.width - look.width(&line)) / 2;
            Placed { x, y, line }
        }));
    };

    // The cover is what gives way: a row stays blank between the two parts.
    let room = left.saturating_sub(ABOVE + COVER_FRAME + COVER_GAP + 1);
    let rows = room.min(((width - FRAME) as f64 / look.cell) as usize);
    let mut y = left.saturating_sub(1).min(ABOVE);
    let mut cover_width = 0;
    let mut picture = None;
    if rows >= SHORTEST_COVER {
        let columns = columns(rows, width, look);
        cover_width = (columns + FRAME).max(NARROWEST_COVER + width % 2);
        picture = now.has_cover().then_some(Area {
            x: area.x + (area.width - columns) / 2,
            y: area.y + y + 1,
            width: columns,
            height: rows,
        });
        let cover = cover(now, columns, rows, cover_width, look);
        let height = cover.len();
        place(y, cover);
        y += height + COVER_GAP;
    }
    let mut end = area.height;
    for lines in bottom.into_iter().rev() {
        end -= lines.len();
        place(end, lines);
    }
    let texts: Vec<_> = top.concat();
    let widest = texts.iter().map(|line| look.width(line)).max();
    let patch = (widest.unwrap_or(0) + FRAME)
        .max(cover_width)
        .max(NARROWEST_TRACK)
        .min(width);
    place(
        y,
        texts
            .into_iter()
            .map(|line| centered(line, patch, look))
            .collect(),
    );
    (placed, picture)
}

/// How many columns make a square of so many rows. The pane is as wide as them, unless its name
/// needs more. They are odd or even as the column of `width` is, to be right in its middle.
fn columns(rows: usize, width: usize, look: &Look) -> usize {
    let odd = width % 2;
    let pairs = (rows as f64 * look.cell - odd as f64) / 2.0;
    (pairs.round() as usize * 2 + odd).min(width - FRAME)
}

/// The picture inside the border, with the name on the one above and the place in the queue on the
/// one below. In a pane that is wider than it, it is in the middle.
fn cover(now: &Now, columns: usize, rows: usize, width: usize, look: &Look) -> Vec<Line> {
    let picture = now.picture().draw_in(columns, rows, look).into_iter();
    let before = " ".repeat((width - FRAME - columns) / 2);
    let pane = Pane {
        focused: true,
        label_color: Some(Token::Dim),
        foot: now.place().unwrap_or_default(),
        lines: picture
            .map(|row| [vec![span(&before, Token::Fg)], row].concat())
            .collect(),
        ..now.pane()
    };
    pane.draw_whole(width, look)
}

/// What goes at the top, without the cover, and at the bottom. Without room, the parts that say the
/// least go away whole.
fn parts(now: &Now, width: usize, height: usize, look: &Look) -> ([Vec<Line>; 2], [Vec<Line>; 3]) {
    let [track, technical] = track(now, width, look);
    // With the order in which they go away.
    let mut parts = [
        (5, track),
        (1, technical),
        (4, progress(now, width, look)),
        (2, buttons(now, width, look)),
        (3, next(now, width, look)),
    ];
    for turn in 1..=5 {
        if parts.iter().map(|(_, lines)| lines.len()).sum::<usize>() <= height {
            break;
        }
        for (when, lines) in &mut parts {
            if *when == turn {
                lines.clear();
            }
        }
    }
    let [track, technical, progress, buttons, next] = parts.map(|(_, lines)| lines);
    ([track, technical], [progress, buttons, next])
}

/// The title and `artist · album`, and then `mp3 320k 44.1k · plays 9`, or only the first part for
/// a track with no plays.
fn track(now: &Now, width: usize, look: &Look) -> [Vec<Line>; 2] {
    let room = width - FRAME;
    let title = |text: &str| vec![span(look.fit(text, room), Token::Accent).bold()];
    let said = |text: String| {
        let text = Some(look.fit(&text, room)).filter(|text| !text.is_empty());
        text.map(|text| vec![span(text, Token::Dim)])
    };
    let Some(item) = now.item() else {
        let hint = said("nada tocando · :4 abre a library".to_owned());
        let lines = std::iter::once(title("no track loaded")).chain(hint);
        return [lines.collect(), Vec::new()];
    };
    let credits = said(join([item.artist.clone(), item.album.clone()]));
    let codec = Some(now.codec().join(" ")).filter(|codec| !codec.is_empty());
    let plays = now.plays().filter(|plays| *plays > 0);
    let plays = plays.map(|plays| format!("plays {plays}"));
    let technical = said(join([codec, plays]));
    let lines = std::iter::once(title(now.title())).chain(credits);
    [lines.collect(), technical.into_iter().collect()]
}

/// In the middle of a patch of the color of the panes.
fn centered(line: Line, patch: usize, look: &Look) -> Line {
    let before = patch.saturating_sub(look.width(&line)) / 2;
    let row = [vec![span(" ".repeat(before), Token::Fg)], line].concat();
    look.fill(row, patch, Token::Panel)
}

/// `1:01 ■■■■■■      2:42`: what is left has nothing.
fn progress(now: &Now, width: usize, look: &Look) -> Vec<Line> {
    let (elapsed, total) = (now.elapsed(), now.total());
    let taken = (look.measure)(&elapsed) + (look.measure)(&total) + 2;
    let cells = (width - FRAME).saturating_sub(taken);
    let duration = now.item().and_then(|item| item.duration_ms);
    let lit = blocks(now.position_ms, duration.unwrap_or_default(), cells);
    let [on, _] = look.glyphs.blocks();
    let line = vec![
        span(format!("{elapsed} "), Token::Fg).bold(),
        span(on.repeat(lit), Token::Accent),
        span(" ".repeat(cells - lit), Token::Fg),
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
    let action = glyphs.toggle(now.player.playing);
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
    let play = button(action, middle, accent, accent, Token::Button);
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
    modes.push(span(" · ", Token::Faint));
    modes.extend(mode(look.glyphs.repeat(), repeat, repeats));
    let inside = width - FRAME;
    let left = if let Some(item) = &now.player.next {
        let key = span("next ", Token::Dim);
        let room = inside.saturating_sub(look.width(&modes) + (look.measure)(&key.text) + 1);
        vec![key, span(look.fit(&item.title, room), Token::Fg)]
    } else if now.queue_is_empty {
        vec![span("fila vazia", Token::Dim)]
    } else {
        vec![span("fim da fila", Token::Dim)]
    };
    let line = look.ends(&left, &modes, inside, 1);
    let line = line.unwrap_or_else(|| left.clone());
    boxed(line, width, Token::Border, Token::Panel, look)
}
#[cfg(test)]
mod tests {
    use ishell_proto::event::{PlayerState, QueueItem};
    use ishell_proto::history::TrackPlays;
    use ishell_proto::library::{Cover, Track};

    use super::*;
    use crate::cover::Picture;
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

    fn now<'a>(player: &'a PlayerState, details: &'a Details) -> Now<'a> {
        Now {
            player,
            position_ms: 80_000,
            details,
            place: Some((3, 14)),
            queue_is_empty: false,
        }
    }

    fn area(width: usize, height: usize) -> Area {
        Area {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    /// The screen as text, without what is blank at the end of each row.
    fn rows(player: &PlayerState, details: &Details, width: usize, height: usize) -> Vec<String> {
        let mut rows = vec![String::new(); height];
        for Placed { x, y, line } in draw(&now(player, details), area(width, height), &LOOK).0 {
            assert!(rows[y].is_empty(), "{y}");
            rows[y] = format!("{}{}", " ".repeat(x), plain(&line).trim_end());
        }
        rows
    }

    fn plays(plays: u32) -> TrackPlays {
        TrackPlays {
            plays,
            ..TrackPlays::default()
        }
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
            plays: Some(("Farol".to_owned(), plays(9))),
            cover: None,
        };
        (player, details)
    }

    #[test]
    fn the_track_and_what_can_be_done_with_it() {
        let (player, details) = playing();
        let expected = [
            "",
            "",
            "                  Farol",
            "         Vela Norte · Costa Clara",
            "         mp3 320k 44.1k · plays 9",
            "",
            "  ┌────────────────────────────────────┐",
            "  │ 1:20 ■■■■■■■■■■■■             2:40 │",
            "  └────────────────────────────────────┘",
            "  ┌────────┐ ┌──────────────┐ ┌────────┐",
            "  │   ⏮    │ │      ⏸       │ │   ⏭    │",
            "  └────────┘ └──────────────┘ └────────┘",
            "  ┌────────────────────────────────────┐",
            "  │ next Rua Sete        ⇄ off · ↻ off │",
            "  └────────────────────────────────────┘",
        ];
        assert_eq!(rows(&player, &details, 42, 15), expected);
    }

    #[test]
    fn a_track_with_no_plays_does_not_say_so() {
        let (player, mut details) = playing();
        details.plays = Some(("Farol".to_owned(), plays(0)));
        assert_eq!(rows(&player, &details, 42, 15)[4].trim(), "mp3 320k 44.1k");
    }

    #[test]
    fn what_is_of_another_track_is_not_shown() {
        let (mut player, details) = playing();
        player.item = Some(item("Sal"));
        let rows = rows(&player, &details, 42, 15).concat();
        assert!(!rows.contains("mp3") && !rows.contains("plays"), "{rows}");
    }

    /// The first row and how many there are, of the pane of the cover.
    fn cover_at(width: usize, height: usize) -> Option<(usize, usize)> {
        let (player, details) = playing();
        let rows = rows(&player, &details, width, height);
        let label = rows
            .iter()
            .position(|row| row.contains("┌─ ● now playing ─"))?;
        let end = rows.iter().position(|row| row.contains(" 3 / 14 ─┘"))?;
        Some((label, end - label + 1))
    }

    #[test]
    fn the_cover_is_what_shrinks_and_then_it_goes_away() {
        assert_eq!(cover_at(190, 45), Some((2, 29)));
        assert_eq!(cover_at(120, 31), Some((2, 15)));
        assert_eq!(cover_at(120, 24), Some((2, 8)));
        assert_eq!(cover_at(120, 22), Some((2, 6)));
        assert_eq!(cover_at(120, 21), None);
        // It is as wide as the column, and no taller.
        assert_eq!(cover_at(190, 90), Some((2, 32)));
        assert_eq!(cover_at(40, 60), Some((2, 18)));
    }

    #[test]
    fn the_pane_is_as_wide_as_the_cover_or_its_name() {
        let (player, mut details) = playing();
        let cover = Cover::new(1, std::iter::once([0; 3]));
        details.cover = Picture::read(&cover).map(|picture| ("Farol".to_owned(), picture));
        // The most usual fonts, and one as wide as it is tall.
        for cell in [2.0, 15.0 / 9.0, 14.0 / 8.0, 2.2, 1.0] {
            let look = Look { cell, ..LOOK };
            for (width, height) in [
                (90, 22),
                (91, 23),
                (41, 22),
                (90, 24),
                (120, 31),
                (121, 31),
                (190, 45),
                (190, 90),
                (40, 60),
            ] {
                let (placed, cover) = draw(&now(&player, &details), area(width, height), &look);
                let cover = cover.unwrap();
                let square = cover.height as f64 * cell;
                assert!(
                    (cover.width as f64 - square).abs() <= 1.0,
                    "{cover:?} {cell}"
                );
                let pane = placed
                    .iter()
                    .filter(|line| (cover.y - 1..=cover.y + cover.height).contains(&line.y));
                let pane: Vec<_> = pane.collect();
                assert_eq!(pane.len(), cover.height + 2);
                assert!(plain(&pane[0].line).contains("─ ● now playing ─"));
                let column = column(area(width, height)).unwrap();
                let pane_width = (cover.width + 4).max(20 + column.width % 2);
                for line in pane {
                    let beside = (pane_width - cover.width) / 2;
                    assert_eq!(
                        (line.x, LOOK.width(&line.line)),
                        (cover.x - beside, pane_width)
                    );
                }
                // In the middle of the column.
                let (left, right) = (cover.x - column.x, column.x + column.width - cover.x);
                assert_eq!(left, right - cover.width);
            }
        }
    }

    #[test]
    fn what_is_left_is_between_the_two_parts() {
        let (player, details) = playing();
        for (width, height) in [(90, 21), (120, 31), (190, 45), (190, 90), (60, 17)] {
            let rows = rows(&player, &details, width, height);
            assert!(rows[0].is_empty() && rows[1].is_empty() && !rows[2].is_empty());
            assert!(rows[height - 1].trim().starts_with('└'), "{rows:#?}");
            assert!(rows[height - 10].is_empty(), "{rows:#?}");
        }
    }

    #[test]
    fn the_end_of_the_queue_is_said() {
        let (mut player, details) = playing();
        player.next = None;
        let rows = rows(&player, &details, 42, 15);
        assert_eq!(rows[13], "  │ fim da fila          ⇄ off · ↻ off │");
    }

    #[test]
    fn the_title_does_not_repeat_the_artist() {
        let (mut player, details) = playing();
        player.item.as_mut().unwrap().title = "Vela Norte - Farol".to_owned();
        assert_eq!(rows(&player, &details, 42, 15)[2].trim(), "Farol");
    }

    #[test]
    fn the_parts_go_away_whole() {
        let (player, details) = playing();
        let count = |height| {
            let rows = rows(&player, &details, 42, height);
            rows.iter().filter(|row| !row.is_empty()).count()
        };
        let counts = [15, 12, 11, 10, 8, 7, 5, 4, 2, 1, 0].map(count);
        assert_eq!(counts, [12, 12, 11, 8, 8, 5, 5, 2, 2, 0, 0]);
        let narrow = area(NARROWEST + BESIDE - 1, 15);
        assert!(draw(&now(&player, &details), narrow, &LOOK).0.is_empty());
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
