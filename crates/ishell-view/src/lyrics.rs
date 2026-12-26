// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The mode of the lyrics: a small `now playing`, the lyrics and the buttons of the offset. As
//! on Android, with the first and the last at the left when there is room.

use ishell_proto::event::{LyricsLine, LyricsSource, LyricsState, signed_ms};

use crate::home::Area;
use crate::list::scroll_bar;
use crate::now::Now;
use crate::pane::{NARROWEST, Pane, boxed};
use crate::text::{Line, Look, Placed, span};
use crate::theme::Token;
use crate::words::time;

/// How long a line stays selected after the last key. Then the current one is followed again.
const SELECTED_MS: u64 = 5_000;

/// How long the cursor of the current line is lit, and then not.
const BLINK_MS: u64 = 530;

/// How many lines after the current one are as clear as any text.
const NEXT_LINES: usize = 2;

/// The columns of the time of a line, with the space after it.
const TIME: usize = 6;

/// What the borders take from a pane.
const FRAME: usize = 4;

/// The fewest lines that are worth more than the parts around them.
const FEWEST_ROWS: usize = 5;

/// How the current line is drawn: `[look] lyrics_style`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LyricsStyle {
    /// With a cursor that blinks at its end.
    #[default]
    Cursor,
    /// It is filled as it is sung. A line without the times of its words is as the other.
    Typewriter,
}

impl LyricsStyle {
    /// From the value in the config. An unknown one is the default.
    pub fn named(name: &str) -> Self {
        if name == "typewriter" {
            Self::Typewriter
        } else {
            Self::Cursor
        }
    }

    /// How many characters of the line to fill, if it is to be filled.
    pub fn sung(self, state: &LyricsState, line: usize, position_ms: u64) -> Option<usize> {
        let sung = state.sung(line, position_ms);
        sung.filter(|_| self == Self::Typewriter)
    }

    /// How long until one more is, in the current line.
    pub fn until_next_ms(self, state: &LyricsState, position_ms: u64) -> Option<u64> {
        let line = state.current(position_ms)?;
        let next = state.until_sung_ms(line, position_ms);
        next.filter(|_| self == Self::Typewriter)
    }
}

/// The rows of a line that is being sung: what was, a cursor over the next character, and what
/// comes. `rows` are `text` with other spaces, and `sung` counts the characters of `text`.
pub fn typed(rows: Vec<String>, text: &str, sung: usize) -> Vec<Line> {
    let before = || text.chars().take(sung);
    // The spaces are not the same in both.
    let mut left = before().filter(|c| !c.is_whitespace()).count();
    let after_space = before().last().is_some_and(char::is_whitespace);
    let mut has_cursor = false;
    let last = rows.len().saturating_sub(1);
    let rows = rows.into_iter().enumerate().map(|(at, row)| {
        let mut parts = [const { String::new() }; 3];
        for c in row.chars() {
            let is_space = c.is_whitespace();
            let part = if has_cursor {
                2
            } else if left > 0 || (after_space && is_space) {
                left -= usize::from(!is_space);
                0
            } else {
                has_cursor = true;
                1
            };
            parts[part].push(c);
        }
        let [done, under, rest] = parts;
        let mut line = vec![span(done, Token::Accent).bold()];
        if !under.is_empty() {
            line.push(span(under, Token::PanelOpaque).on(Token::Accent).bold());
            line.push(span(rest, Token::Faint).bold());
        } else if has_cursor {
            line = vec![span(row, Token::Faint).bold()];
        } else if at == last {
            line.push(span(" ", Token::Bg).on(Token::Accent));
        }
        line
    });
    rows.collect()
}

#[derive(Debug, Clone, Default)]
pub struct Lyrics {
    pub style: LyricsStyle,
    state: LyricsState,
    /// A line chosen with the keys, in synced lyrics.
    selected: Option<usize>,
    /// Until when. `None` before the screen that shows it, which has the clock.
    until_ms: Option<u64>,
    /// The first row in view, in lyrics that are not synced.
    top: usize,
    /// The last that `top` may be. The screen says it, since it depends on its size.
    bottom: usize,
}

/// What is drawn.
pub struct Drawn {
    pub placed: Vec<Placed>,
    /// The last row that may be the first in view, in lyrics that are not synced.
    pub bottom: usize,
}

impl Lyrics {
    pub fn state(&self) -> &LyricsState {
        &self.state
    }

    pub fn set(&mut self, state: LyricsState) {
        if state.recording_id != self.state.recording_id {
            self.top = 0;
        }
        if state.recording_id != self.state.recording_id || state.lines != self.state.lines {
            self.selected = None;
        }
        self.state = state;
    }

    pub fn set_bottom(&mut self, bottom: usize) {
        self.bottom = bottom;
    }

    /// Selects a line. The first key selects the current one, or the first before any is sung,
    /// and the next ones go from there. Lyrics that are not synced only scroll.
    pub fn step(&mut self, rows: isize, position_ms: u64) {
        if !self.state.is_synced() {
            let top = self.top.min(self.bottom).saturating_add_signed(rows);
            self.top = top.min(self.bottom);
            return;
        }
        let last = self.state.lines.len().saturating_sub(1);
        self.selected = Some(match (rows, self.selected) {
            (isize::MIN, _) => 0,
            (isize::MAX, _) => last,
            (_, Some(line)) => line.saturating_add_signed(rows).min(last),
            (_, None) => self.state.current(position_ms).unwrap_or(0),
        });
        self.until_ms = None;
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Follows the current line again.
    pub fn follow(&mut self) {
        self.selected = None;
    }

    /// To be called before each screen: the selection doesn't last.
    pub fn at(&mut self, now_ms: u64) {
        let until = *self.until_ms.get_or_insert(now_ms + SELECTED_MS);
        if until <= now_ms {
            self.follow();
        }
    }

    /// How long until the screen changes by itself, besides the clock of the track.
    pub fn next_change_ms(&self, playing: bool, position_ms: u64, now_ms: u64) -> Option<u64> {
        let selection = self.selected.and(self.until_ms);
        let selection = selection.map(|until| until.saturating_sub(now_ms).max(1));
        let is_synced = playing && self.state.is_synced();
        let line = self.state.until_next_ms(position_ms).filter(|_| playing);
        let current = self.state.current(position_ms);
        let sung = current.and_then(|line| self.style.sung(&self.state, line, position_ms));
        // A line that is filled has a cursor that doesn't blink.
        let blinks = is_synced && sung.is_none();
        let blink = blinks.then(|| BLINK_MS - now_ms % BLINK_MS);
        let next = self.style.until_next_ms(&self.state, position_ms);
        let next = next.filter(|_| playing);
        [selection, line, blink, next].into_iter().flatten().min()
    }

    /// `lrc`: where they are from, and `palavra` if each word has its time. With a line
    /// selected, only which one it is: a narrow pane has no room for both.
    fn origin(&self) -> String {
        let source = match self.state.source {
            None => return String::new(),
            Some(_) if !self.state.is_synced() => return "plain".to_owned(),
            Some(LyricsSource::Lrc) => "lrc",
            Some(LyricsSource::Tag) => "tag",
        };
        match self.selected {
            Some(line) => {
                let count = self.state.lines.len();
                format!("linha selecionada: {} de {count}", line + 1)
            }
            None if self.state.has_words() => format!("{source} · palavra"),
            None => source.to_owned(),
        }
    }

    /// `side_by_side`: without it, one part is under the other.
    pub fn draw(
        &self,
        now: &Now,
        now_ms: u64,
        side_by_side: bool,
        gap: usize,
        area: Area,
        look: &Look,
    ) -> Drawn {
        let mut placed = Vec::new();
        let mut place = |x: usize, y: usize, lines: Vec<Line>| {
            let rows = lines.len();
            let lines = lines.into_iter().zip(y..);
            placed.extend(lines.map(|(line, y)| Placed { x, y, line }));
            rows
        };
        if side_by_side {
            let left = area.width.saturating_sub(gap) * 38 / 100;
            let playing = playing(now, left, area.height, look);
            let taken = place(area.x, area.y, playing);
            let buttons = self.buttons(left, area.height - taken, look);
            place(area.x, area.y + taken, buttons);
            let x = left + gap;
            let width = area.width.saturating_sub(x);
            let (pane, bottom) = self.pane(now, now_ms, width, area.height, look);
            place(area.x + x, area.y, pane.draw(width, area.height, look));
            return Drawn { placed, bottom };
        }
        // The lyrics are what the mode is for: the others only have what they can spare.
        let least = self.state.lines.len().clamp(1, FEWEST_ROWS) + 2;
        let spare = area.height.saturating_sub(least);
        let buttons = self.buttons(area.width, spare, look);
        let playing = playing(now, area.width, spare - buttons.len(), look);
        let room = area.height - playing.len() - buttons.len();
        let (pane, bottom) = self.pane(now, now_ms, area.width, room, look);
        let mut y = area.y;
        y += place(area.x, y, playing);
        y += place(area.x, y, pane.draw(area.width, room, look));
        place(area.x, y, buttons);
        Drawn { placed, bottom }
    }

    /// The lyrics, as tall as they need, up to `height`.
    fn pane(
        &self,
        now: &Now,
        now_ms: u64,
        width: usize,
        height: usize,
        look: &Look,
    ) -> (Pane, usize) {
        let (inside, rows) = (width.saturating_sub(FRAME), height.saturating_sub(2));
        let item = now.item();
        let recording = item.and_then(|item| item.recording_id.as_ref());
        // Still of the track before.
        let is_late = recording != self.state.recording_id.as_ref();
        let mut pane = Pane {
            label: "lyrics".to_owned(),
            focused: true,
            ..Pane::default()
        };
        if rows == 0 || inside == 0 {
            return (pane, 0);
        }
        if is_late || self.state.lines.is_empty() {
            let text = match (item, &self.state.file) {
                (None, _) => "sem letra · nada tocando".to_owned(),
                _ if is_late => String::new(),
                (_, file) => {
                    let file = file.as_deref().unwrap_or("<nome-do-arquivo>.lrc");
                    format!("sem letra · coloque {file} ao lado do áudio")
                }
            };
            let lines = look.wrap(&text, inside).into_iter().take(rows);
            let centered = lines.map(|line| {
                let before = (inside - (look.measure)(&line)) / 2;
                vec![
                    span(" ".repeat(before), Token::Fg),
                    span(line, Token::Faint),
                ]
            });
            pane.lines = centered.collect();
            return (pane, 0);
        }
        pane.corner = self.origin();
        let is_synced = self.state.is_synced();
        pane.label += if is_synced {
            " · synced"
        } else {
            " · sem sincronia"
        };
        let current = self.state.current(now.position_ms);
        let is_lit = !now.player.playing || (now_ms / BLINK_MS).is_multiple_of(2);
        let written = |at: usize, width: usize| -> Vec<Line> {
            let line = &self.state.lines[at];
            if is_synced {
                let sung = self.style.sung(&self.state, at, now.position_ms);
                return self.synced(line, at, current, is_lit, sung, width, look);
            }
            let rows = look.wrap(&line.text, width).into_iter();
            rows.map(|row| vec![span(row, Token::Fg)]).collect()
        };
        // How many rows each line takes. The ones out of view are not worth writing.
        let heights = |width: usize| -> Vec<usize> {
            let height = |at: usize| match is_synced && current != Some(at) {
                true => 1,
                false => written(at, width).len(),
            };
            (0..self.state.lines.len()).map(height).collect()
        };
        let mut width = inside;
        let mut tall = heights(width);
        let scrolls = tall.iter().sum::<usize>() > rows;
        if scrolls {
            // The scroll bar takes two columns.
            width = inside.saturating_sub(2);
            tall = heights(width);
        }
        let total: usize = tall.iter().sum();
        let bottom = total.saturating_sub(rows);
        let start = if is_synced {
            let focus = self.selected.or(current).unwrap_or(0).min(tall.len() - 1);
            let middle = tall[..focus].iter().sum::<usize>() + tall[focus] / 2;
            middle.saturating_sub(rows / 2)
        } else {
            self.top
        };
        let start = start.min(bottom);
        let mut top = 0;
        for (at, height) in tall.into_iter().enumerate() {
            let next = top + height;
            if next > start && top < start + rows {
                let hidden = start.saturating_sub(top);
                pane.lines
                    .extend(written(at, width).into_iter().skip(hidden));
            }
            top = next;
        }
        pane.lines.truncate(rows);
        if scrolls && bottom > 0 {
            for (row, line) in pane.lines.iter_mut().enumerate() {
                line.extend(scroll_bar(row, rows, total, start, look));
            }
        }
        (pane, if is_synced { 0 } else { bottom })
    }

    /// `1:12  > maré cheia`. Only the current line takes more than one row, if it needs them.
    #[allow(clippy::too_many_arguments)]
    fn synced(
        &self,
        line: &LyricsLine,
        at: usize,
        current: Option<usize>,
        is_lit: bool,
        sung: Option<usize>,
        width: usize,
        look: &Look,
    ) -> Vec<Line> {
        let is_current = current == Some(at);
        let is_selected = self.selected == Some(at);
        let started = current.map_or(0, |current| current + 1);
        let color = match at {
            _ if is_selected => Token::SelectionText,
            _ if is_current => Token::Accent,
            at if at < started => Token::Faint,
            at if at < started + NEXT_LINES => Token::Fg,
            _ => Token::Dim,
        };
        let time_color = if is_current || is_selected {
            color
        } else {
            Token::Faint
        };
        // The longest one is the last.
        let last = self.state.lines.last().and_then(|line| line.at_ms);
        let longest = time(last.unwrap_or_default()).len() + 1;
        let columns = longest.max(TIME);
        let clock = format!("{:<columns$}", time(line.at_ms.unwrap_or_default()));
        let room = width.saturating_sub(columns + 2);
        let rows = if is_current {
            // The last column is for the cursor.
            look.wrap(&line.text, room.saturating_sub(1))
        } else if line.text.trim().is_empty() {
            vec![look.glyphs.star().to_owned()]
        } else {
            // A tab is not a character of the terminal.
            vec![look.fit(&line.text.replace('\t', " "), room)]
        };
        let count = rows.len();
        let sung = sung.filter(|_| is_current && !is_selected);
        let mut filled = sung.map(|sung| typed(rows.clone(), &line.text, sung).into_iter());
        let rows = rows.into_iter().enumerate().map(|(row, text)| {
            let mark = if is_current && row == 0 { "> " } else { "  " };
            let clock = if row == 0 {
                clock.clone()
            } else {
                " ".repeat(columns)
            };
            let mut spans = vec![span(clock, time_color)];
            if let Some(line) = filled.as_mut().and_then(Iterator::next) {
                spans.push(span(mark, color).bold());
                spans.extend(line);
                return look.fill(spans, width, Token::Panel);
            }
            let text = span(format!("{mark}{text}"), color);
            spans.push(if is_current { text.bold() } else { text });
            if is_current && row + 1 == count && is_lit && !is_selected {
                spans.push(span(" ", Token::Bg).on(Token::Accent));
            }
            let under = if is_selected {
                Token::Selection
            } else {
                Token::Panel
            };
            look.fill(spans, width, under)
        });
        rows.collect()
    }

    /// `−100 ms`, `offset +120` and `+100 ms`, or only the numbers. Faint without synced
    /// lyrics, when they do nothing.
    fn buttons(&self, width: usize, height: usize, look: &Look) -> Vec<Line> {
        if width < NARROWEST || height < 3 {
            return Vec::new();
        }
        let is_synced = self.state.is_synced();
        let side = (width - 2) * 10 / 33;
        let middle = width - 2 - side * 2;
        let button = |texts: [String; 2], width: usize, is_main: bool| {
            let room = width - FRAME;
            let fits = |text: &&String| (look.measure)(text) <= room;
            let text = texts.iter().find(fits).cloned().unwrap_or_default();
            let (color, border, bg) = match (is_synced, is_main) {
                (false, _) => (Token::Faint, Token::Border, Token::Panel),
                (true, false) => (Token::Fg, Token::Border, Token::Panel),
                (true, true) => (Token::Accent, Token::Accent, Token::AccentPanel),
            };
            let before = (room - (look.measure)(&text)) / 2;
            let line = vec![span(" ".repeat(before), Token::Fg), span(text, color)];
            boxed(line, width, border, bg, look)
        };
        let signed = |ms: i64| signed_ms(ms).replace('-', look.glyphs.minus());
        let step = |ms: i64| [format!("{} ms", signed(ms)), signed(ms)];
        let offset = signed(self.state.offset_ms);
        let less = button(step(-100), side, false);
        let now = button([format!("offset {offset}"), offset], middle, true);
        let more = button(step(100), side, false);
        let space = || vec![span(" ", Token::Fg)];
        let rows = less.into_iter().zip(now).zip(more);
        rows.map(|((less, now), more)| [less, space(), now, space(), more].concat())
            .collect()
    }
}

/// The cover, the title and `Vela Norte · 1:12 / 5:20`, on two rows if it doesn't fit in one.
/// Without room, first the cover goes away, and then everything.
fn playing(now: &Now, width: usize, height: usize, look: &Look) -> Vec<Line> {
    const COVER: usize = 8;
    const GAP: usize = 2;
    let inside = width.saturating_sub(FRAME);
    let Some(item) = now.item() else {
        let pane = Pane {
            label: "now playing".to_owned(),
            lines: vec![vec![span("nada tocando", Token::Dim)]],
            ..Pane::default()
        };
        return pane.draw(width, height, look);
    };
    let has_cover = height >= COVER / 2 + 2 && inside >= COVER + GAP + 12;
    let room = if has_cover {
        inside - COVER - GAP
    } else {
        inside
    };
    let dim = |text: &str| vec![span(look.fit(text, room), Token::Dim)];
    let clock = format!("{} / {}", now.elapsed(), now.total());
    let mut text = vec![vec![
        span(look.fit(now.title(), room), Token::Accent).bold(),
    ]];
    match &item.artist {
        Some(artist) => {
            let whole = format!("{artist} · {clock}");
            if (look.measure)(&whole) <= room {
                text.push(dim(&whole));
            } else {
                text.extend([dim(artist), dim(&clock)]);
            }
        }
        None => text.push(dim(&clock)),
    }
    let lines = if has_cover {
        let before = (COVER / 2).saturating_sub(text.len()) / 2;
        let mut text = text.into_iter();
        let cover = now
            .picture()
            .picked(COVER)
            .draw(COVER, look)
            .into_iter()
            .enumerate();
        let rows = cover.map(|(row, mut line)| {
            line.push(span(" ".repeat(GAP), Token::Fg));
            if row >= before {
                line.extend(text.next().unwrap_or_default());
            }
            line
        });
        rows.collect()
    } else {
        text
    };
    let pane = Pane {
        lines,
        ..now.pane()
    };
    pane.draw(width, height, look)
}

// All of the lyrics are invented.
#[cfg(test)]
mod tests {
    use ishell_proto::event::{PlayerState, QueueItem};

    use super::*;
    use crate::now::Details;
    use crate::text::tests::{LOOK, plain};

    fn lyrics(lines: &[(Option<u64>, &str)]) -> Lyrics {
        let lines = lines.iter().map(|(at_ms, text)| LyricsLine {
            at_ms: *at_ms,
            text: (*text).to_owned(),
            ..LyricsLine::default()
        });
        let mut lyrics = Lyrics::default();
        lyrics.set(LyricsState {
            recording_id: Some("r1".to_owned()),
            source: Some(LyricsSource::Lrc),
            lines: lines.collect(),
            ..LyricsState::default()
        });
        lyrics
    }

    /// One line a second, from the first second.
    fn seconds(count: u64) -> Lyrics {
        let texts: Vec<_> = (1..=count).map(|n| format!("linha {n:02}")).collect();
        let lines = (1..).zip(&texts).map(|(n, t)| (Some(n * 1_000), &**t));
        lyrics(&lines.collect::<Vec<_>>())
    }

    /// The rows inside the pane, with their styles.
    fn lines(lyrics: &Lyrics, position_ms: u64, width: usize, height: usize) -> Vec<Line> {
        let player = PlayerState {
            item: Some(QueueItem {
                recording_id: Some("r1".to_owned()),
                ..QueueItem::default()
            }),
            ..PlayerState::default()
        };
        let now = Now {
            player: &player,
            position_ms,
            details: &Details::default(),
            place: None,
            queue_is_empty: false,
        };
        let (pane, _) = lyrics.pane(&now, 0, width, height, &LOOK);
        pane.lines
    }

    fn rows(lyrics: &Lyrics, position_ms: u64, width: usize, height: usize) -> Vec<String> {
        let lines = lines(lyrics, position_ms, width, height);
        let text = |line: &Line| plain(line).trim_end_matches([' ', '█']).to_owned();
        lines.iter().map(text).collect()
    }

    #[test]
    fn the_current_line_stays_in_the_middle() {
        let lyrics = seconds(30);
        let place = |position| {
            let rows = rows(&lyrics, position, 40, 11);
            assert_eq!(rows.len(), 9);
            rows.iter().position(|row| row.contains("> "))
        };
        assert_eq!(place(0), None);
        assert_eq!(place(1_000), Some(0));
        assert_eq!(place(4_999), Some(3));
        for position in (5_000..=26_000).step_by(700) {
            assert_eq!(place(position), Some(4), "{position}");
        }
        assert_eq!(place(1_000_000), Some(8));
    }

    #[test]
    fn the_pane_is_as_tall_as_the_lyrics_up_to_the_whole_area() {
        let area = Area {
            x: 0,
            y: 0,
            width: 120,
            height: 20,
        };
        let player = PlayerState {
            item: Some(QueueItem {
                recording_id: Some("r1".to_owned()),
                ..QueueItem::default()
            }),
            ..PlayerState::default()
        };
        // The border takes two rows. The last one with more lines than rows, at any time.
        for (count, position_ms, height) in [
            (3, 0, 5),
            (18, 0, 20),
            (19, 0, 20),
            (300, 0, 20),
            (300, 150_000, 20),
            (300, 300_000, 20),
        ] {
            let now = Now {
                player: &player,
                position_ms,
                details: &Details::default(),
                place: None,
                queue_is_empty: false,
            };
            let drawn = seconds(count).draw(&now, 0, true, 2, area, &LOOK);
            let right = drawn.placed.iter().filter(|placed| placed.x > 0);
            let bottom = right.map(|placed| placed.y + 1).max();
            assert_eq!(bottom, Some(height), "{count} at {position_ms}");
        }
    }

    #[test]
    fn a_long_line_is_only_whole_when_it_is_sung() {
        let long = "a maré sobe devagar pela rua do porto";
        let lyrics = lyrics(&[(Some(1_000), long), (Some(2_000), ""), (Some(3_000), "fim")]);
        let expected = [
            "0:01  > a maré sobe devagar",
            "        pela rua do porto",
            "0:02    ·",
            "0:03    fim",
        ];
        assert_eq!(rows(&lyrics, 1_000, 34, 20), expected);
        let expected = ["0:01    a maré sobe devagar p…", "0:02  >", "0:03    fim"];
        assert_eq!(rows(&lyrics, 2_000, 34, 20), expected);
    }

    #[test]
    fn a_tab_is_a_space() {
        let texts = [(Some(1_000), "maré\tcheia"), (Some(2_000), "vento\tsul")];
        let expected = ["0:01  > maré cheia", "0:02    vento sul"];
        assert_eq!(rows(&lyrics(&texts), 1_000, 40, 9), expected);
        let plain = lyrics(&[(None, "vento\tsul")]);
        assert_eq!(rows(&plain, 0, 40, 9), ["vento sul"]);
    }

    #[test]
    fn the_colors_say_what_was_sung() {
        let shown = lines(&seconds(6), 2_000, 40, 20);
        let colors: Vec<_> = shown.iter().map(|line| line[1].fg).collect();
        let (faint, accent) = (Token::Faint, Token::Accent);
        let expected = [faint, accent, Token::Fg, Token::Fg, Token::Dim, Token::Dim];
        assert_eq!(colors, expected);
        assert!(
            shown
                .iter()
                .flatten()
                .all(|s| s.bg != Some(Token::Selection))
        );
    }

    #[test]
    fn a_line_is_selected_for_a_while() {
        let mut lyrics = seconds(30);
        lyrics.step(1, 0);
        assert_eq!(lyrics.selected(), Some(0));
        lyrics.follow();
        // The current one first, whatever the key.
        for rows in [1, -1, 10] {
            lyrics.follow();
            lyrics.step(rows, 5_000);
            assert_eq!(lyrics.selected(), Some(4));
        }
        lyrics.step(1, 5_000);
        assert_eq!(lyrics.selected(), Some(5));
        lyrics.at(100);
        lyrics.at(5_099);
        assert_eq!(lyrics.next_change_ms(false, 0, 5_099), Some(1));
        // Another key starts it over.
        lyrics.step(isize::MAX, 5_000);
        lyrics.at(5_100);
        assert_eq!(lyrics.selected(), Some(29));
        let shown = lines(&lyrics, 5_000, 40, 11);
        let selected = |line: &Line| line.iter().all(|s| s.bg == Some(Token::Selection));
        let last = shown.last().unwrap();
        assert!(plain(last).contains("linha 30") && selected(&last[..2].to_vec()));
        lyrics.at(10_100);
        assert_eq!(lyrics.selected(), None);
        assert_eq!(lyrics.next_change_ms(false, 0, 10_100), None);
        lyrics.step(isize::MIN, 5_000);
        assert_eq!(lyrics.selected(), Some(0));
        // The offset is not another text.
        let mut state = lyrics.state().clone();
        state.offset_ms = 100;
        lyrics.set(state.clone());
        assert_eq!(lyrics.selected(), Some(0));
        state.lines.pop();
        lyrics.set(state);
        assert_eq!(lyrics.selected(), None);
    }

    #[test]
    fn a_line_is_filled_as_it_is_sung() {
        // The filled part, what is under the cursor and the rest, row by row.
        let shown = |rows: &[&str], text: &str, sung: usize| -> Vec<String> {
            let rows = rows.iter().map(|row| (*row).to_owned()).collect();
            let lines = typed(rows, text, sung);
            let bar = |line: &Line| {
                let texts = line.iter().map(|span| span.text.as_str());
                texts.collect::<Vec<_>>().join("|")
            };
            lines.iter().map(bar).collect()
        };
        let text = "a maré sobe";
        assert_eq!(shown(&[text], text, 0), ["|a| maré sobe"]);
        assert_eq!(shown(&[text], text, 1), ["a| |maré sobe"]);
        assert_eq!(shown(&[text], text, 2), ["a |m|aré sobe"]);
        assert_eq!(shown(&[text], text, 4), ["a ma|r|é sobe"]);
        assert_eq!(shown(&[text], text, 11), ["a maré sobe| "]);
        // In more than one row, the spaces between them are gone.
        let rows = ["a maré", "sobe"];
        assert_eq!(shown(&rows, text, 4), ["a ma|r|é", "sobe"]);
        for sung in [6, 7] {
            assert_eq!(shown(&rows, text, sung), ["a maré", "|s|obe"]);
        }
        assert_eq!(shown(&rows, text, 11), ["a maré", "sobe| "]);
        // Where only what fits is shown, the cursor stays at the end.
        assert_eq!(shown(&["a ma…"], text, 11), ["a ma…| "]);
    }

    #[test]
    fn only_a_line_with_its_words_is_filled() {
        let mut lyrics = seconds(2);
        let word = |at_ms, text: &str| ishell_proto::event::LyricsWord {
            at_ms,
            text: text.to_owned(),
            end_ms: None,
        };
        lyrics.state.lines[0].words = vec![word(1_000, "linha "), word(1_600, "01")];
        let cursor = lines(&lyrics, 1_300, 60, 20);
        lyrics.style = LyricsStyle::Typewriter;
        let filled = lines(&lyrics, 1_300, 60, 20);
        assert_ne!(filled, cursor);
        let of = |token| {
            let row = filled.iter().find(|row| plain(row).contains("> linha"));
            let spans = row.unwrap().iter();
            let spans = spans.filter(move |span| span.fg == token && span.bold);
            spans.map(|span| span.text.clone()).collect::<String>()
        };
        assert_eq!(of(Token::Accent), "> lin");
        assert_eq!(of(Token::PanelOpaque), "h");
        assert_eq!(of(Token::Faint), "a 01");
        // It wakes up for the next character, and without the blink.
        assert_eq!(lyrics.next_change_ms(true, 1_300, 0), Some(100));
        assert_eq!(lyrics.next_change_ms(false, 1_300, 0), None);
        // The next line has none, and is as with the other style.
        let typewriter = lines(&lyrics, 2_100, 60, 20);
        lyrics.style = LyricsStyle::Cursor;
        assert_eq!(typewriter, lines(&lyrics, 2_100, 60, 20));
    }

    #[test]
    fn the_corner_only_has_a_line_when_one_is_selected() {
        let mut lyrics = seconds(30);
        assert_eq!(lyrics.origin(), "lrc");
        lyrics.step(1, 5_000);
        assert_eq!(lyrics.origin(), "linha selecionada: 5 de 30");
        lyrics.follow();
        assert_eq!(lyrics.origin(), "lrc");
        lyrics.state.lines[0].words.push(Default::default());
        assert_eq!(lyrics.origin(), "lrc · palavra");
    }

    #[test]
    fn the_screen_changes_with_the_line() {
        let lyrics = seconds(3);
        assert_eq!(lyrics.next_change_ms(true, 990, 0), Some(10));
        assert_eq!(lyrics.next_change_ms(true, 1_000, 0), Some(530));
        assert_eq!(lyrics.next_change_ms(false, 990, 0), None);
    }

    #[test]
    fn what_is_not_synced_scrolls_up_to_its_end() {
        let texts: Vec<_> = (1..=20).map(|n| format!("verso {n}")).collect();
        let texts: Vec<_> = texts.iter().map(|text| (None, &**text)).collect();
        let mut lyrics = lyrics(&texts);
        assert_eq!(
            rows(&lyrics, 9_000, 40, 7)[0].split("  ").next(),
            Some("verso 1")
        );
        lyrics.set_bottom(15);
        lyrics.step(100, 0);
        lyrics.step(-1, 0);
        let shown = rows(&lyrics, 0, 40, 7);
        assert_eq!(shown[0], "verso 15");
        assert_eq!(lyrics.selected(), None);
    }
}
