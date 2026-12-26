// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where the panes of the home go. Each one is the door to a mode, with its key in the corner.
//!
//! Two columns that don't depend on each other. A pane is as tall as what it has, and is never
//! stretched to end where another does. On a tall screen only the queue and the lyrics grow, and
//! one without room isn't there.

use std::collections::HashMap;

use ishell_proto::event::{LyricsState, PlayerState, PlaylistState, QueueItem, Repeat};
use ishell_proto::history::RecentTrack;

use crate::home::{self, Area};
use crate::lyrics::{LyricsStyle, typed};
use crate::mode::Mode;
use crate::monitor::Monitor;
use crate::now::Now;
use crate::pane::{NARROWEST_CARD, Pane};
use crate::text::{Line, Look, Placed, Span, span};
use crate::theme::Token;
use crate::viz::{self, Place, Style};
use crate::words::{count, join, long_time, short_ago, time, without_artist};

/// What the border and the space inside it take from a pane, and its name.
const FRAME: usize = 4;
const FRAME_ROWS: usize = 3;

/// The fewest rows of the bars and of the queue, with everything, beside each other.
const LEAST_TOP: usize = 8;

/// The fewest rows of the bars and of the queue in a single column.
const LEAST_BARS: usize = 8;
const LEAST_QUEUE: usize = 5;

/// The rows of the lyrics and of the monitor that are always there, so that nothing moves when a
/// line of theirs comes or goes.
const ROWS: usize = 3;

/// What the pane of the playlist has.
const GIT_ROWS: usize = 2;

/// How many of the last tracks that played the queue starts with.
const PAST: usize = 3;

/// The current track and the two lines around it.
const CURRENT: usize = 3;

/// What the home shows.
pub struct Board<'a> {
    pub now: Option<Now<'a>>,
    /// In Unix milliseconds.
    pub now_ms: u64,
    pub bars: &'a [u16],
    pub viz: Style,
    pub queue: Queue<'a>,
    /// How many playlists there are.
    pub branches: usize,
    pub lyrics: &'a LyricsState,
    pub lyrics_style: LyricsStyle,
    pub monitor: &'a Monitor,
    /// The pane whose mode Enter opens.
    pub focus: Option<Block>,
}

/// Each pane of the home, by what it shows, in the order that the keys go through them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    Now,
    Cava,
    Queue,
    Lyrics,
    Monitor,
    Git,
}

impl Block {
    /// The mode it opens. The bars are of what plays, so they open the player too.
    pub fn mode(self) -> Mode {
        match self {
            Self::Now | Self::Cava => Mode::Player,
            Self::Queue | Self::Git => Mode::Playlist,
            Self::Lyrics => Mode::Lyrics,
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
    /// Where the cover is.
    pub cover: Option<Area>,
}

impl Board<'_> {
    /// Side by side or, on a narrow screen, one pane under the other.
    pub fn draw(&self, side_by_side: bool, gap: usize, area: Area, look: &Look) -> Drawn {
        let mut drawn = Drawn::default();
        // Without a daemon nothing is known, and none of it would be true.
        let Some(now) = self.now else {
            return drawn;
        };
        if side_by_side {
            self.columns(&now, gap, area, look, &mut drawn);
        } else {
            self.stack(&now, area, look, &mut drawn);
        }
        drawn.doors.sort_by_key(|door| door.block as usize);
        drawn
    }

    fn columns(&self, now: &Now, gap: usize, area: Area, look: &Look, drawn: &mut Drawn) {
        let room = area.width.saturating_sub(gap);
        let left = (room * 46 + 50) / 100;
        let right = Area {
            x: area.x + left + gap,
            width: room - left,
            ..area
        };
        let queue_width = right.width.saturating_sub(gap) / 2;
        let cava_width = right.width.saturating_sub(gap) - queue_width;
        let half = right.width.saturating_sub(gap);
        let lyrics_width = (half * 40 / 100).max(NARROWEST_CARD);
        let monitor_width = half.saturating_sub(lyrics_width);
        let monitor = self.monitor(monitor_width, look);

        // The logo only comes when it makes nothing else go away.
        let below = monitor.height() + 1;
        let logo = home::logo(left, area.height.saturating_sub(below + 2));
        let (track, cover) = home::now_playing(now, left, area.height, logo, look);
        let height = track.height();

        // As tall as they are wide, which in a terminal is half as many rows, and taller than what
        // is beside them.
        let ideal = cava_width.div_ceil(2).max(height + 1);
        let space = usize::from(area.height > height.max(LEAST_TOP) + below);
        let above = area.height.checked_sub(monitor.height() + space);
        let above = above.filter(|above| *above >= LEAST_TOP);
        let has_below = above.is_some();
        let most = above.unwrap_or(area.height);
        let top = ideal.min(most);

        drawn.cover = (cover > 0 && now.has_cover()).then_some(Area {
            x: area.x + 2,
            y: area.y + 2,
            width: cover,
            height: cover / 2,
        });
        let next = drawn.put(
            self,
            Block::Now,
            track,
            Area {
                width: left,
                ..area
            },
            look,
        );
        let git = Area {
            y: area.y + next + space,
            width: left,
            height: area.height.saturating_sub(next + space),
            ..area
        };
        drawn.put(self, Block::Git, self.git(left, look), git, look);

        if top >= LEAST_TOP {
            let cava = Area {
                width: cava_width,
                height: top,
                ..right
            };
            drawn.cava(self, cava, look);
            let queue = self.queue.lines(self.now_ms, queue_width, None, look).len() + FRAME_ROWS;
            let queue = Area {
                x: right.x + cava_width + gap,
                width: queue_width,
                height: queue.clamp(top, most),
                ..right
            };
            drawn.put(self, Block::Queue, self.queue(queue, look), queue, look);
            if has_below {
                // Each under what is over it: the lyrics are narrower than the bars.
                let under = |area: Area, x: usize, width: usize| {
                    let y = area.y + area.height + space;
                    let height = (right.y + right.height).saturating_sub(y);
                    Area {
                        x,
                        y,
                        width,
                        height,
                    }
                };
                let lyrics = under(cava, right.x, lyrics_width);
                let pane = self.lyrics(now, lyrics.width, lyrics.height, look);
                drawn.put(self, Block::Lyrics, pane, lyrics, look);
                let x = right.x + lyrics_width + gap;
                let area = under(queue, x, monitor_width);
                drawn.put(self, Block::Monitor, monitor, area, look);
            }
        }
    }

    /// One under the other. Without room for all, the bars are the first to go.
    fn stack(&self, now: &Now, area: Area, look: &Look, drawn: &mut Drawn) {
        let width = area.width;
        let monitor = self.monitor(width, look);
        // As in the columns, the logo makes nothing else go away.
        let others = LEAST_BARS + LEAST_QUEUE + ROWS + FRAME_ROWS + GIT_ROWS + FRAME_ROWS;
        let others = others + monitor.height();
        let logo = home::logo(width, area.height.saturating_sub(others));
        let (track, cover) = home::now_playing(now, width, area.height, logo, look);
        let least = |block: Block| match block {
            Block::Now => track.height(),
            Block::Cava => LEAST_BARS,
            Block::Queue => LEAST_QUEUE,
            Block::Lyrics => ROWS + FRAME_ROWS,
            Block::Monitor => monitor.height(),
            Block::Git => GIT_ROWS + FRAME_ROWS,
        };
        let mut left = area.height;
        let mut kept = Vec::new();
        for block in [
            Block::Now,
            Block::Queue,
            Block::Lyrics,
            Block::Monitor,
            Block::Git,
            Block::Cava,
        ] {
            if let Some(room) = left.checked_sub(least(block)) {
                left = room;
                kept.push(block);
            }
        }
        kept.sort_by_key(|block| *block as usize);
        let mut y = area.y;
        for block in kept {
            let mut area = Area {
                y,
                height: least(block),
                ..area
            };
            let pane = match block {
                Block::Now => {
                    drawn.cover = (cover > 0 && now.has_cover()).then_some(Area {
                        x: area.x + 2,
                        y: area.y + 2,
                        width: cover,
                        height: cover / 2,
                    });
                    track.clone()
                }
                Block::Cava => {
                    drawn.cava(self, area, look);
                    y += area.height;
                    continue;
                }
                Block::Queue => {
                    let whole = self.queue.lines(self.now_ms, width, None, look).len();
                    let whole = whole + FRAME_ROWS;
                    area.height = whole.clamp(LEAST_QUEUE, LEAST_QUEUE + left);
                    self.queue(area, look)
                }
                Block::Lyrics => self.lyrics(now, width, area.height, look),
                Block::Monitor => monitor.clone(),
                Block::Git => self.git(width, look),
            };
            y += drawn.put(self, block, pane, area, look);
        }
    }

    /// The bars, or that they are off.
    fn cava(&self, area: Area, look: &Look) -> Pane {
        let rows = area.height.saturating_sub(FRAME_ROWS);
        let width = area.width.saturating_sub(FRAME);
        let lines = if self.viz == Style::Off {
            vec![vec![span("viz off", Token::Dim)]]
        } else {
            viz::draw(self.bars, self.viz, Place::Home, width, rows, look)
        };
        card("cava", lines, rows)
    }

    fn queue(&self, area: Area, look: &Look) -> Pane {
        let rows = area.height.saturating_sub(FRAME_ROWS);
        let lines = self.queue.lines(self.now_ms, area.width, Some(rows), look);
        card("queue", lines, rows)
    }

    /// The lines around the current one, as many as there is room for. The ones that are not synced
    /// start at the first.
    fn lyrics(&self, now: &Now, width: usize, height: usize, look: &Look) -> Pane {
        let lyrics = self.lyrics;
        let inside = width.saturating_sub(FRAME);
        let most = height.saturating_sub(FRAME_ROWS).max(ROWS);
        let recording = now.item().and_then(|item| item.recording_id.as_ref());
        let lines = if now.item().is_some() && recording != lyrics.recording_id.as_ref() {
            // Of the track before: what this one has is not known yet.
            Vec::new()
        } else if lyrics.lines.iter().all(|line| line.text.trim().is_empty()) {
            vec![vec![span("sem letra", Token::Dim)]]
        } else if lyrics.is_synced() {
            // With an odd number, there is one in the middle.
            let rows = most.min(lyrics.lines.len()).max(ROWS);
            let rows = rows - usize::from(rows.is_multiple_of(2));
            around(
                lyrics,
                self.lyrics_style,
                now.position_ms,
                rows,
                inside,
                look,
            )
        } else {
            let said = lyrics.lines.iter().map(|line| line.text.replace('\t', " "));
            let said = said.filter(|text| !text.trim().is_empty()).take(most);
            let line = |text: String| vec![span(look.fit(text.trim(), inside), Token::Dim)];
            said.map(line).collect()
        };
        card("lyrics", lines, ROWS)
    }

    fn monitor(&self, width: usize, look: &Look) -> Pane {
        let lines = self.monitor.short(width.saturating_sub(FRAME), look);
        card("monitor", lines, ROWS)
    }

    /// What the queue is of, and how much there is.
    fn git(&self, width: usize, look: &Look) -> Pane {
        let inside = width.saturating_sub(FRAME);
        let (queue, state) = (&self.queue, self.queue.playlist);
        let is_loose = state.checked_out.is_none() && state.commit.is_none();
        let first = if is_loose {
            let (text, color) = if state.dirty {
                ("não salvo", Token::Warn)
            } else {
                ("sem playlist", Token::Dim)
            };
            vec![
                span(text, color),
                span(" · ", Token::Faint),
                span(":branch <nome>", Token::Dim),
            ]
        } else {
            queue.state(inside, look)
        };
        let some = |number: usize, word: &str| {
            let number = u32::try_from(number).unwrap_or(u32::MAX);
            (number > 0).then(|| count(number, word))
        };
        let tracks = some(queue.items.len(), "faixa");
        let tracks = if is_loose {
            Some(tracks.map_or("fila vazia".to_owned(), |tracks| {
                format!("{tracks} na fila solta")
            }))
        } else {
            tracks
        };
        let head = state.checked_out.as_ref().map(|head| head.head.clone());
        let branches = (self.branches > 0).then(|| {
            let plural = if self.branches == 1 { "" } else { "es" };
            format!("{} branch{plural}", self.branches)
        });
        let second = look.fit(&join([head, tracks, branches]), inside);
        let lines = vec![first, vec![span(second, Token::Dim)]];
        card("playlist · git", lines, GIT_ROWS)
    }
}

/// A pane with its name inside, and at least so many rows.
fn card(label: &str, mut lines: Vec<Line>, rows: usize) -> Pane {
    lines.resize(lines.len().max(rows), Line::new());
    Pane {
        card: true,
        label: label.to_owned(),
        lines,
        ..Pane::default()
    }
}

impl Drawn {
    /// Answers how many rows it took: none without room for all of it.
    fn put(&mut self, board: &Board, block: Block, pane: Pane, area: Area, look: &Look) -> usize {
        let pane = Pane {
            corner: block.mode().key().to_owned(),
            focused: board.focus == Some(block),
            ..pane
        };
        let lines = pane.draw(area.width, area.height, look);
        let height = lines.len();
        if height > 0 {
            let area = Area { height, ..area };
            self.doors.push(Door { block, area });
        }
        let lines = lines.into_iter().zip(area.y..);
        self.placed
            .extend(lines.map(|(line, y)| Placed { x: area.x, y, line }));
        height
    }

    fn cava(&mut self, board: &Board, area: Area, look: &Look) {
        let height = self.put(board, Block::Cava, board.cava(area, look), area, look);
        if height > 0 && board.viz != Style::Off {
            self.bars = Some(viz::count(area.width - FRAME));
        }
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

    /// The last ones that played, the current one between two dashed lines, and what comes, in at
    /// most `rows`, or in as many as it takes. What doesn't fit is counted in the last one, and
    /// what played gives way first.
    fn lines(&self, now_ms: u64, width: usize, rows: Option<usize>, look: &Look) -> Vec<Line> {
        let inside = width.saturating_sub(FRAME);
        let rows = rows.unwrap_or(usize::MAX);
        let (current, next) = (self.current(), self.upcoming());
        let current_id = current.and_then(|item| item.recording_id.as_ref());
        let past = self.recent.iter();
        let past = past.filter(|track| Some(&track.recording_id) != current_id);
        let past: Vec<_> = past
            .take(PAST.min(rows.saturating_sub(CURRENT * 2)))
            .collect();

        let indent = (look.measure)(look.glyphs.current()) + 1;
        let row = |mark: &str, title: &str, detail: &str, color: Token| {
            let mark = format!("{mark:<indent$}");
            let taken = indent + (look.measure)(detail) + usize::from(!detail.is_empty());
            let title = look.fit(title, inside.saturating_sub(taken));
            let left = [span(mark, color), span(title, color)];
            let line = look.ends(&left, &[span(detail, Token::Dim)], inside, 0);
            line.unwrap_or_else(|| left.to_vec())
        };
        let mut lines: Vec<Line> = past
            .into_iter()
            .rev()
            .map(|track| {
                let title = without_artist(&track.title, &track.artist);
                row(
                    "",
                    title,
                    &short_ago(now_ms, track.played_at_ms),
                    Token::Dim,
                )
            })
            .collect();
        if let Some(item) = current {
            let dashes = look.glyphs.dash().repeat(inside.div_ceil(2));
            let dashes: String = dashes.chars().take(inside).collect();
            let dashes = (rows > CURRENT + 1).then(|| vec![span(dashes, Token::Border)]);
            let line = row(look.glyphs.current(), title(item), "", Token::Accent);
            lines.extend(dashes.clone());
            lines.push(line.into_iter().map(Span::bold).collect());
            lines.extend(dashes);
        }
        let room = rows.saturating_sub(lines.len());
        let shown = if next.len() <= room {
            next.len()
        } else {
            room.saturating_sub(1)
        };
        lines.extend(
            next[..shown]
                .iter()
                .map(|item| row("", title(item), "", Token::Fg)),
        );
        let rest = &next[shown..];
        let room = room - shown;
        let said = |text: String| vec![span(look.fit(&text, inside), Token::Dim)];
        if !rest.is_empty() {
            // Only if it is known of all of them.
            let whole: Option<u64> = rest.iter().map(|item| item.duration_ms).sum();
            let whole = whole.map_or(String::new(), |ms| {
                let is_long = ms >= 60 * 60 * 1000;
                format!(" · {}", if is_long { long_time(ms) } else { time(ms) })
            });
            if room > 0 {
                lines.push(said(format!("+{}{whole}", rest.len())));
            }
        } else if room > 0 {
            // Repeating, it has no end.
            let repeats = self.player.is_some_and(|p| p.repeat == Repeat::All);
            let text = if self.items.is_empty() && current.is_none() {
                "fila vazia"
            } else if current.is_none() && next.is_empty() {
                "nenhuma faixa disponível"
            } else if repeats {
                return lines;
            } else {
                "fim da fila"
            };
            if room > 1 && !lines.is_empty() {
                lines.push(Line::new());
            }
            lines.push(said(text.to_owned()));
        }
        lines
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

/// The current line and the ones around it, always in the middle row. Each has one row: what is
/// there must not move with the song.
fn around(
    lyrics: &LyricsState,
    style: LyricsStyle,
    position_ms: u64,
    rows: usize,
    inside: usize,
    look: &Look,
) -> Vec<Line> {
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
    let middle = (rows / 2) as isize;
    let first = current.map_or(1 - middle.max(1) - 1, |at| at as isize - middle);
    let rows = (first..).take(rows).map(|at| {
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
    rows.collect()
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
