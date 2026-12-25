// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where the panes of the home go. Each one is the door to a mode, with its key in the corner.
//!
//! A pane is as tall as what it has, and one with nothing to say, or without room, isn't there.

use std::collections::HashMap;

use ishell_proto::event::{
    Job, JobState, JobsState, LyricsState, PlayerState, PlaylistState, QueueItem, Repeat,
};
use ishell_proto::history::RecentTrack;
use ishell_proto::library::Counts;
use ishell_proto::stats::StatsState;

use crate::home::{self, Area};
use crate::lyrics::{LyricsStyle, typed};
use crate::mode::Mode;
use crate::now::Now;
use crate::pane::{NARROWEST, Pane};
use crate::text::{Line, Look, Placed, Span, span};
use crate::theme::Token;
use crate::viz::{self, Style};
use crate::words::{long_time, time, without_artist};

/// The fewest and the most rows of the bars when they are over or under the others.
const FEWEST_BARS: usize = 3;
const MOST_BARS: usize = 8;

/// The rows that the current track has whatever else there is.
const SHORTEST_NOW: usize = 6;

/// How many of the last tracks that played the queue starts with, as on the board.
const PAST: usize = 2;

/// The current line of the lyrics, and the ones around it.
const LYRICS_ROWS: usize = 3;

/// The longest bar of a job.
const JOB_BAR: usize = 20;

/// What the borders take from a pane.
const FRAME: usize = 4;

/// What the home shows.
pub struct Board<'a> {
    pub now: Option<Now<'a>>,
    pub bars: &'a [u16],
    pub viz: Style,
    pub counts: Option<&'a Counts>,
    pub queue: Queue<'a>,
    pub lyrics: &'a LyricsState,
    pub lyrics_style: LyricsStyle,
    pub jobs: &'a JobsState,
    pub stats: Option<&'a StatsState>,
    /// The pane whose mode Enter opens.
    pub focus: Option<Block>,
}

/// Each pane of the home, by what it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    Now,
    Cava,
    Queue,
    Lyrics,
    Library,
    Stats,
    Monitor,
}

impl Block {
    /// The mode it opens. The bars are of what plays, so they open the player too.
    pub fn mode(self) -> Mode {
        match self {
            Self::Now | Self::Cava => Mode::Player,
            Self::Queue => Mode::Playlist,
            Self::Lyrics => Mode::Lyrics,
            Self::Library => Mode::Library,
            Self::Stats => Mode::Stats,
            Self::Monitor => Mode::Monitor,
        }
    }
}

/// What the queue has, with what is known of it.
#[derive(Clone, Copy)]
pub struct Queue<'a> {
    pub items: &'a [QueueItem],
    /// The order they play in, if it is another.
    pub order: &'a [String],
    pub playlist: &'a PlaylistState,
    pub player: Option<&'a PlayerState>,
    /// The last tracks that played, the newest first.
    pub recent: &'a [RecentTrack],
}

/// Where a pane is, which opens its mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Door {
    pub block: Block,
    pub area: Area,
}

#[derive(Default)]
pub struct Drawn {
    pub placed: Vec<Placed>,
    /// In the order that the keys go through them.
    pub doors: Vec<Door>,
    /// How many bars `cava` has.
    pub bars: Option<usize>,
}

/// How the panes share the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grid {
    /// The approved board: the current track and the bars, and three columns below them.
    Three,
    /// The same with two columns below.
    Two,
    /// One pane under the other.
    One,
}

/// A pane that is not drawn yet.
struct Part<'a> {
    block: Block,
    /// The fewest rows it needs, with the borders.
    least: usize,
    /// In so many columns, and in at most so many rows.
    pane: Box<dyn Fn(usize, usize) -> Pane + 'a>,
}

impl Part<'_> {
    /// Without room for all, the last ones go away.
    fn rank(&self) -> usize {
        match self.block {
            Block::Now => 0,
            Block::Queue => 1,
            Block::Lyrics => 2,
            Block::Monitor => 3,
            Block::Library => 4,
            Block::Stats => 5,
            Block::Cava => 6,
        }
    }

    /// Who gets first the rows that are left. The queue takes any there are.
    fn growth(&self) -> usize {
        match self.block {
            Block::Queue => 2,
            Block::Cava => 3,
            _ => 1,
        }
    }
}

impl<'a> Board<'a> {
    pub fn draw(&self, grid: Grid, gap: usize, area: Area, look: &'a Look) -> Drawn {
        let mut drawn = Drawn::default();
        if grid == Grid::One {
            let parts = [
                self.now(look),
                self.cava(MOST_BARS, look),
                self.queue(look),
                self.lyrics(look),
                self.library(look),
                self.stats(look),
                self.monitor(look),
            ];
            drawn.stack(parts.into_iter().flatten().collect(), area, self, look);
            return drawn;
        }
        let room = area.width.saturating_sub(gap);
        let halves = [room - room / 2, room / 2];
        // Without the bars, the library takes their place, only as wide as it needs.
        let is_beside = self.viz == Style::Off && self.now.is_some();
        let beside = self.library(look).filter(|_| is_beside);
        let library = || self.library(look).filter(|_| !is_beside);
        let columns = match grid {
            Grid::Three => vec![
                vec![self.queue(look)],
                vec![self.lyrics(look)],
                vec![library(), self.stats(look), self.monitor(look)],
            ],
            // Under the queue, which is what gives way, so that nothing else moves.
            _ => vec![
                vec![self.queue(look), self.monitor(look)],
                vec![self.lyrics(look), library(), self.stats(look)],
            ],
        };
        let columns = columns.into_iter();
        let columns = columns.map(|parts| parts.into_iter().flatten().collect::<Vec<_>>());
        let mut columns: Vec<_> = columns.filter(|parts| !parts.is_empty()).collect();
        if let [alone] = &mut columns[..]
            && alone.len() > 1
        {
            let last = alone.split_off(1);
            columns.push(last);
        }

        let mut top = area.y;
        if self.now.is_some() {
            let least = |parts: &Vec<Part>| parts.iter().map(|part| part.least).sum::<usize>();
            let below = columns.iter().map(least).max().unwrap_or(0);
            let most = area.height.saturating_sub(below);
            let most = most.max(area.height.min(SHORTEST_NOW));
            let widths = match &beside {
                Some(library) => {
                    let library = (library.pane)(room / 2, usize::MAX);
                    home::columns(&library, gap, area, look)
                }
                None if is_beside => [area.width, 0],
                None => halves,
            };
            let mut row = |x: usize, width: usize, height: usize, part: Option<Part>| {
                let area = Area {
                    x: area.x + x,
                    y: area.y,
                    width,
                    height,
                };
                drawn.stack(part.into_iter().collect(), area, self, look)
            };
            let height = row(0, widths[0], most, self.now(look));
            // The bars are as tall as what is beside them.
            let rows = height.saturating_sub(2);
            let cava = self.cava(rows, look);
            let cava = cava.map(|cava| Part {
                least: height,
                ..cava
            });
            let other = beside.or(cava.filter(|_| height > 0));
            let beside = row(widths[0] + gap, widths[1], most, other);
            top += height.max(beside);
        }

        let widths = match columns.len() {
            3 => {
                // As on the board, where the queue is a little wider.
                let room = area.width.saturating_sub(gap * 2);
                let first = room * 65 / 178;
                let rest = room - first;
                vec![first, rest - rest / 2, rest / 2]
            }
            _ => halves.to_vec(),
        };
        let mut x = area.x;
        for (parts, width) in columns.into_iter().zip(widths) {
            let area = Area {
                x,
                y: top,
                width,
                height: (area.y + area.height).saturating_sub(top),
            };
            drawn.stack(parts, area, self, look);
            x += width + gap;
        }
        drawn
    }

    fn now(&self, look: &'a Look) -> Option<Part<'a>> {
        let now = self.now?;
        Some(Part {
            block: Block::Now,
            least: match now.item() {
                Some(_) => SHORTEST_NOW,
                None => 3,
            },
            pane: Box::new(move |width, height| home::now_playing(&now, width, height, look)),
        })
    }

    /// In at most so many rows.
    fn cava(&self, most: usize, look: &'a Look) -> Option<Part<'a>> {
        let (bars, style) = (self.bars, self.viz);
        self.now.filter(|_| style != Style::Off)?;
        Some(Part {
            block: Block::Cava,
            least: FEWEST_BARS + 2,
            pane: Box::new(move |width, height| {
                let rows = height.saturating_sub(2).min(most);
                home::cava(bars, style, width, rows, look)
            }),
        })
    }

    fn library(&self, look: &'a Look) -> Option<Part<'a>> {
        let counts = self.counts?;
        Some(Part {
            block: Block::Library,
            // Only how many tracks there are or, without folders, how to add one.
            least: if counts.folders == 0 { 4 } else { 3 },
            pane: Box::new(move |width, height| home::library(counts, width, height, look)),
        })
    }

    /// Not there until something is heard.
    fn stats(&self, look: &'a Look) -> Option<Part<'a>> {
        let stats = self.stats.filter(|stats| !stats.all.is_empty())?;
        Some(Part {
            block: Block::Stats,
            // Everything in one row.
            least: 3,
            pane: Box::new(move |width, height| home::stats(&stats.week, width, height, look)),
        })
    }

    fn queue(&self, look: &'a Look) -> Option<Part<'a>> {
        let queue = self.queue;
        // Without a daemon, what was known of the queue may no longer be so.
        if queue.items.is_empty() || queue.player.is_none() {
            return None;
        }
        let (current, next) = (queue.current().is_some(), queue.upcoming());
        Some(Part {
            block: Block::Queue,
            least: 3 + (usize::from(current) + next.len()).clamp(1, 3),
            pane: Box::new(move |width, height| queue.pane(&next, width, height, look)),
        })
    }

    /// Only the synced ones have a current line, and what comes for the track before is not of
    /// this one.
    fn lyrics(&self, look: &'a Look) -> Option<Part<'a>> {
        let (now, lyrics, style) = (self.now?, self.lyrics, self.lyrics_style);
        let recording = now.item()?.recording_id.as_ref();
        if !lyrics.is_synced() || recording != lyrics.recording_id.as_ref() {
            return None;
        }
        Some(Part {
            block: Block::Lyrics,
            least: LYRICS_ROWS + 2,
            pane: Box::new(move |width, _| {
                lyrics_pane(lyrics, style, now.position_ms, width, look)
            }),
        })
    }

    fn monitor(&self, look: &'a Look) -> Option<Part<'a>> {
        let running: Vec<_> = self
            .jobs
            .jobs
            .iter()
            .filter(|job| is_running(job))
            .collect();
        if running.is_empty() {
            return None;
        }
        Some(Part {
            block: Block::Monitor,
            least: running.len() + 2,
            pane: Box::new(move |width, _| Pane {
                label: "monitor".to_owned(),
                lines: running
                    .iter()
                    .map(|job| job_line(job, width, look))
                    .collect(),
                ..Pane::default()
            }),
        })
    }
}

impl Drawn {
    /// The parts one under the other. Answers how many rows they took.
    fn stack(&mut self, parts: Vec<Part>, area: Area, board: &Board, look: &Look) -> usize {
        if area.width < NARROWEST {
            return 0;
        }
        let mut left = area.height;
        let mut by_rank: Vec<_> = (0..parts.len()).collect();
        by_rank.sort_by_key(|at| parts[*at].rank());
        let mut kept = Vec::new();
        for at in by_rank {
            if let Some(room) = left.checked_sub(parts[at].least) {
                left = room;
                kept.push(at);
            }
        }
        kept.sort_by_key(|at| parts[*at].growth());
        let mut panes: Vec<_> = parts.iter().map(|_| None).collect();
        for at in kept {
            let part = &parts[at];
            let most = part.least + left;
            let mut pane = (part.pane)(area.width, most);
            pane.corner = part.block.mode().key().to_owned();
            pane.focused = board.focus == Some(part.block);
            left = most.saturating_sub(pane.height());
            panes[at] = Some(pane);
        }
        let mut y = area.y;
        for (part, pane) in parts.iter().zip(panes) {
            let Some(pane) = pane else {
                continue;
            };
            let room = (area.y + area.height).saturating_sub(y);
            let lines = pane.draw(area.width, room, look);
            let height = lines.len();
            if height == 0 {
                continue;
            }
            self.doors.push(Door {
                block: part.block,
                area: Area { y, height, ..area },
            });
            if part.block == Block::Cava {
                self.bars = Some(viz::count(area.width - FRAME));
            }
            let lines = lines.into_iter().zip(y..);
            self.placed
                .extend(lines.map(|(line, y)| Placed { x: area.x, y, line }));
            y += height;
        }
        y - area.y
    }
}

impl<'a> Queue<'a> {
    fn current(&self) -> Option<&'a QueueItem> {
        self.player?.item.as_ref()
    }

    /// What plays after the current one, without what can't play. With the queue repeating, what
    /// is before it comes after the last.
    fn upcoming(&self) -> Vec<&'a QueueItem> {
        let items: Vec<&QueueItem> = if self.order.is_empty() {
            self.items.iter().collect()
        } else {
            let by_id = self.items.iter().map(|item| (&item.item_id, item));
            let by_id: HashMap<_, _> = by_id.collect();
            let items = self.order.iter().filter_map(|id| by_id.get(id));
            items.copied().collect()
        };
        let place = |item: &QueueItem| {
            let mut items = items.iter();
            items.position(|other| other.item_id == item.item_id)
        };
        let next = self.player.and_then(|player| player.next.as_ref());
        let (behind, ahead) = match self.current().map(place) {
            None => (0, 0),
            Some(Some(at)) => (at, at + 1),
            // It was taken out while it plays: only the daemon knows where it was. At the end
            // there is no next.
            Some(None) => {
                let at = next.and_then(place).unwrap_or(items.len());
                (at, at)
            }
        };
        let wraps = self.player.is_some_and(|p| p.repeat == Repeat::All);
        let behind = if wraps { &items[..behind] } else { &[] };
        let next = items[ahead..].iter().chain(behind).copied();
        next.filter(|item| item.recording_id.is_some()).collect()
    }

    fn pane(&self, next: &[&QueueItem], width: usize, height: usize, look: &Look) -> Pane {
        let inside = width.saturating_sub(FRAME);
        let mut lines = vec![self.state(inside, look)];
        let rows = height.saturating_sub(2 + lines.len());
        let current = self.current();
        let taken = usize::from(current.is_some()) + next.len();
        if taken == 0 {
            lines.push(vec![span("nenhuma faixa disponível", Token::Faint)]);
        }
        let shown = if taken <= rows {
            next.len()
        } else {
            // The last row says how many are left.
            rows.saturating_sub(usize::from(current.is_some()) + 1)
        };
        let playing = self.player.is_some_and(|player| player.playing);
        let mark = if playing {
            look.glyphs.play()
        } else {
            look.glyphs.pause()
        };
        let marks = shown.to_string().len().max(2).max((look.measure)(mark)) + 1;
        let row = |mark: &str, title: &str, detail: &str, colors: [Token; 3]| {
            queue_row(mark, marks, title, detail, colors, inside, look)
        };
        let current_id = current.and_then(|item| item.recording_id.as_ref());
        let past = self.recent.iter();
        let past = past.filter(|track| Some(&track.recording_id) != current_id);
        let past = past.take(PAST.min(rows.saturating_sub(taken)));
        let past: Vec<_> = past.enumerate().collect();
        lines.extend(past.into_iter().rev().map(|(at, track)| {
            let title = without_artist(&track.title, &track.artist);
            // As long as it is, as in every other row, and not when it played.
            let duration = track.duration_ms.map_or(String::new(), time);
            row(&format!("-{}", at + 1), title, &duration, [Token::Faint; 3])
        }));
        let duration = |item: &QueueItem| item.duration_ms.map_or(String::new(), time);
        if let Some(item) = current {
            let line = row(mark, title(item), &duration(item), [Token::Accent; 3]);
            let line = line.into_iter().map(|span| span.on(Token::AccentPanel));
            lines.push(line.map(Span::bold).collect());
        }
        let colors = [Token::Dim, Token::Fg, Token::Dim];
        lines.extend((1..).zip(&next[..shown.min(next.len())]).map(|(at, item)| {
            let at: usize = at;
            row(&at.to_string(), title(item), &duration(item), colors)
        }));
        let rest = &next[shown.min(next.len())..];
        if !rest.is_empty() {
            // Only if it is known of all of them.
            let whole: Option<u64> = rest.iter().map(|item| item.duration_ms).sum();
            let whole = whole.map_or(String::new(), |ms| {
                let is_long = ms >= 60 * 60 * 1000;
                format!(" · {}", if is_long { long_time(ms) } else { time(ms) })
            });
            lines.push(vec![span(format!("+{}{whole}", rest.len()), Token::Faint)]);
        }
        Pane {
            label: "queue".to_owned(),
            lines,
            ..Pane::default()
        }
    }

    /// `⎇ maré* … +2 −1`: what the queue is of, and what `:w` would save.
    fn state(&self, width: usize, look: &Look) -> Line {
        let state = self.playlist;
        let changes = [
            ("+", state.changes.added.len(), Token::Ok),
            (look.glyphs.minus(), state.changes.removed.len(), Token::Err),
        ];
        let changes = changes.into_iter().filter(|(_, count, _)| *count > 0);
        let changes = changes.map(|(sign, count, color)| span(format!(" {sign}{count}"), color));
        let changes: Line = changes.collect();
        let mark = if state.dirty { "*" } else { "" };
        let (before, name) = match (&state.checked_out, &state.commit) {
            (Some(head), _) => (
                format!("{} ", look.glyphs.branch()),
                span(&head.name, Token::Ok).italic(),
            ),
            (None, Some(commit)) => {
                let name = format!("fila solta · {commit}");
                (String::new(), span(name, Token::Dim))
            }
            (None, None) => (String::new(), span("fila solta", Token::Dim)),
        };
        let taken = (look.measure)(&before) + mark.len() + look.width(&changes);
        let name = Span {
            text: look.fit(&name.text, width.saturating_sub(taken)),
            ..name
        };
        let left = [span(before, Token::Faint), name, span(mark, Token::Warn)];
        look.ends(&left, &changes, width, 0)
            .unwrap_or_else(|| left.to_vec())
    }
}

/// The title without the artist, as in the current track.
fn title(item: &QueueItem) -> &str {
    without_artist(&item.title, item.artist.as_deref().unwrap_or_default())
}

/// `12 Farol Aceso    2:42`. A title that doesn't fit ends in an ellipsis before the detail.
fn queue_row(
    mark: &str,
    marks: usize,
    title: &str,
    detail: &str,
    [mark_color, color, detail_color]: [Token; 3],
    width: usize,
    look: &Look,
) -> Line {
    let detail = if detail.is_empty() {
        String::new()
    } else {
        format!(" {detail}")
    };
    let space = " ".repeat(marks.saturating_sub((look.measure)(mark)));
    let room = width.saturating_sub(marks + (look.measure)(&detail));
    let left = [
        span(format!("{mark}{space}"), mark_color),
        span(look.fit(title, room), color),
    ];
    look.ends(&left, &[span(detail, detail_color)], width, 0)
        .unwrap_or_else(|| left.to_vec())
}

/// The current line between the one before and the one after, always in the middle row. Each has
/// one row: what is below must not move with the song.
fn lyrics_pane(
    lyrics: &LyricsState,
    style: LyricsStyle,
    position_ms: u64,
    width: usize,
    look: &Look,
) -> Pane {
    let inside = width.saturating_sub(FRAME);
    let current = lyrics.current(position_ms);
    let text = |at: usize, room: usize| {
        let text = lyrics.lines[at].text.replace('\t', " ");
        if text.trim().is_empty() {
            look.glyphs.star().to_owned()
        } else {
            look.fit(text.trim(), room)
        }
    };
    // Before the first line is sung, it is what comes.
    let first = current.map_or(-1, |at| at as isize - 1);
    let rows = (first..).take(LYRICS_ROWS).map(|at| {
        let at = usize::try_from(at).ok();
        match at.filter(|at| *at < lyrics.lines.len()) {
            None => Line::new(),
            Some(at) if Some(at) == current => {
                let mark = format!("{} ", look.glyphs.pointer());
                let room = inside.saturating_sub((look.measure)(&mark));
                if let Some(sung) = style.sung(lyrics, at, position_ms) {
                    // The last column is for the cursor.
                    let shown = text(at, room.saturating_sub(1));
                    let mut line = vec![span(mark, Token::Accent).bold()];
                    line.extend(typed(vec![shown], &lyrics.lines[at].text, sung).concat());
                    return line;
                }
                vec![span(format!("{mark}{}", text(at, room)), Token::Accent).bold()]
            }
            Some(at) if Some(at) < current => vec![span(text(at, inside), Token::Faint)],
            Some(at) => vec![span(text(at, inside), Token::Dim)],
        }
    });
    Pane {
        label: "lyrics".to_owned(),
        lines: rows.collect(),
        ..Pane::default()
    }
}

/// The autosave is in the queue, whose name loses its `*`, and only takes an instant.
fn is_running(job: &Job) -> bool {
    job.state == JobState::Run && job.kind != "autosave"
}

/// `audio hash  ■■■■■■■■■■  64%`
fn job_line(job: &Job, width: usize, look: &Look) -> Line {
    let inside = width.saturating_sub(FRAME);
    let name = span(look.fit(&job.kind, inside), Token::Fg);
    let Some(percent) = job.percent.map(usize::from).filter(|percent| *percent > 0) else {
        return vec![name];
    };
    let number = span(format!("{percent:>4}%"), Token::Fg);
    let kind = (look.measure)(&name.text).max("audio hash".len());
    let room = inside.saturating_sub(kind + 2 + (look.measure)(&number.text));
    let bar = room.min(JOB_BAR);
    let lit = (percent * bar / 100).min(bar);
    let [on, off] = look.glyphs.blocks();
    let space = " ".repeat(kind + 2 - (look.measure)(&name.text));
    vec![
        name,
        span(space, Token::Fg),
        span(on.repeat(lit), Token::Ok),
        span(off.repeat(bar - lit), Token::Surface),
        number,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str) -> QueueItem {
        QueueItem {
            item_id: id.to_owned(),
            recording_id: (id != "gone").then(|| id.to_owned()),
            title: id.to_owned(),
            ..QueueItem::default()
        }
    }

    #[test]
    fn what_comes_is_what_the_daemon_plays() {
        let queue = ["a", "b", "gone", "c", "d"].map(item);
        let upcoming = |order: &str, current: &str, next: Option<&str>, repeat: Repeat| {
            let order: Vec<_> = order.split_whitespace().map(str::to_owned).collect();
            let player = PlayerState {
                item: (!current.is_empty()).then(|| item(current)),
                next: next.map(item),
                repeat,
                ..PlayerState::default()
            };
            let queue = Queue {
                items: &queue,
                order: &order,
                playlist: &PlaylistState::default(),
                player: Some(&player),
                recent: &[],
            };
            let titles: Vec<_> = queue.upcoming().iter().map(|i| i.title.clone()).collect();
            titles.join(" ")
        };
        let (off, all) = (Repeat::Off, Repeat::All);
        assert_eq!(upcoming("", "", None, off), "a b c d");
        assert_eq!(upcoming("", "b", Some("c"), off), "c d");
        assert_eq!(upcoming("", "b", Some("c"), all), "c d a");
        assert_eq!(upcoming("", "d", None, off), "");
        assert_eq!(upcoming("c gone a d b", "a", Some("d"), off), "d b");
        assert_eq!(upcoming("c gone a d b", "a", Some("d"), all), "d b c");
        // Taken out while it plays.
        assert_eq!(upcoming("", "x", Some("c"), off), "c d");
        assert_eq!(upcoming("", "x", Some("c"), all), "c d a b");
        assert_eq!(upcoming("", "x", None, off), "");
    }
}
