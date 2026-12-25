// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The playlist: the queue, which is what it has now, the other playlists and the commits.

use std::collections::HashSet;

use ishell_proto::event::{PlaylistState, QueueItem, QueueState};
use ishell_proto::playlist::{Change, Commit, Diff, Playlist};

use crate::home::Area;
use crate::list::{Block, Highlight, Row, stack};
use crate::screen::Stage;
use crate::shelf::{Item, Shelf};
use crate::text::{Line, Placed, Span, span};
use crate::theme::Token;
use crate::words::{ago, join, time};

const UNAVAILABLE: &str = "indisponível";

impl Item for QueueItem {
    fn is(&self, other: &Self) -> bool {
        self.item_id == other.item_id
    }

    fn text(&self) -> String {
        format!("{} {}", self.title, self.artist.as_deref().unwrap_or(""))
    }
}

impl Item for Playlist {
    fn is(&self, other: &Self) -> bool {
        self.id == other.id
    }

    fn text(&self) -> String {
        self.name.clone()
    }
}

impl Item for Commit {
    fn is(&self, other: &Self) -> bool {
        self.id == other.id
    }

    fn text(&self) -> String {
        format!("{} {}", self.short, self.message)
    }
}

/// Which list the keys act on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Queue,
    Playlists,
    Commits,
}

#[derive(Debug, Clone, Default)]
pub struct Playlists {
    state: PlaylistState,
    pub queue: Shelf<QueueItem>,
    /// The order the queue plays in, when it is shuffled.
    pub order: Vec<String>,
    pub playlists: Shelf<Playlist>,
    pub commits: Shelf<Commit>,
    pub focus: Focus,
    filter: String,
    /// What the selected playlist or commit has that the current one doesn't, and which one
    /// it is of.
    pub diff: Option<(String, Diff)>,
}

impl Playlists {
    pub fn set_queue(&mut self, queue: QueueState) {
        self.queue.set(queue.items);
        self.order = queue.order;
    }

    pub fn state(&self) -> &PlaylistState {
        &self.state
    }

    pub fn set_state(&mut self, state: PlaylistState) {
        self.state = state;
        if self.focus == Focus::Commits && !self.has_commits() {
            self.set_filter("");
            self.focus = Focus::Queue;
        }
    }

    /// Only a playlist has them: a loose queue has nothing to show there.
    pub fn has_commits(&self) -> bool {
        self.state.checked_out.is_some()
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Filters the list with the keys.
    pub fn set_filter(&mut self, filter: &str) {
        filter.clone_into(&mut self.filter);
        match self.focus {
            Focus::Queue => self.queue.filter(filter),
            Focus::Playlists => self.playlists.filter(filter),
            Focus::Commits => self.commits.filter(filter),
        }
    }

    pub fn step(&mut self, rows: isize) {
        match self.focus {
            Focus::Queue => self.queue.step(rows),
            Focus::Playlists => self.playlists.step(rows),
            Focus::Commits => self.commits.step(rows),
        }
    }

    /// Goes to another list. The filter was of this one.
    pub fn next_pane(&mut self, back: bool) {
        self.set_filter("");
        self.focus = match (self.focus, back) {
            (Focus::Queue, _) if !self.has_commits() => Focus::Playlists,
            (Focus::Playlists, _) if !self.has_commits() => Focus::Queue,
            (Focus::Queue, false) | (Focus::Commits, true) => Focus::Playlists,
            (Focus::Playlists, false) | (Focus::Queue, true) => Focus::Commits,
            (Focus::Commits, false) | (Focus::Playlists, true) => Focus::Queue,
        };
    }

    /// What `:co` and `playlist/diff` take, when a playlist or a commit is selected.
    pub fn target(&self) -> Option<&str> {
        match self.focus {
            Focus::Queue => None,
            Focus::Playlists => self.playlists.selected().map(|playlist| &*playlist.name),
            Focus::Commits => self.commits.selected().map(|commit| &*commit.short),
        }
    }

    pub fn draw(&self, area: Area, stage: &Stage) -> Vec<Placed> {
        let Some(room) = area.height.checked_sub(1).filter(|_| area.width > 0) else {
            return Vec::new();
        };
        let mut placed = vec![Placed {
            x: area.x,
            y: area.y,
            line: stage.look.fill(self.header(), area.width, Token::Bg),
        }];
        let context = self.context();
        let columns: Vec<Vec<Block>> = if stage.columns == 1 {
            // There is no room for the others.
            let list = match self.focus {
                Focus::Queue => self.queue(stage),
                Focus::Playlists => self.playlists(stage),
                Focus::Commits => self.commits(stage),
            };
            vec![[list].into_iter().chain(context).collect()]
        } else {
            let commits = self.has_commits().then(|| self.commits(stage));
            vec![
                [self.queue(stage)].into_iter().chain(context).collect(),
                [self.playlists(stage)].into_iter().chain(commits).collect(),
            ]
        };
        let count = columns.len();
        let width = area.width.saturating_sub(stage.gap * (count - 1)) / count;
        for (at, blocks) in columns.into_iter().enumerate() {
            let column = Area {
                x: area.x + at * (width + stage.gap),
                y: area.y + 1,
                width,
                height: room,
            };
            placed.extend(stack(blocks, column, stage.look));
        }
        placed
    }

    /// `nome *`
    fn header(&self) -> Line {
        let state = &self.state;
        let (name, color) = match (&state.commit, &state.checked_out) {
            (Some(commit), _) => (format!("{commit} · somente leitura"), Token::Dim),
            (None, None) => ("(solta)".to_owned(), Token::Dim),
            (None, Some(head)) if state.dirty => (format!("{} *", head.name), Token::Warn),
            (None, Some(head)) => (head.name.clone(), Token::Accent),
        };
        vec![span(name, color)]
    }

    /// The filter, on the list it is of.
    fn corner(&self, focus: Focus) -> String {
        if self.focus == focus && !self.filter.is_empty() {
            format!("/{}", self.filter)
        } else {
            String::new()
        }
    }

    fn highlight(&self, focus: Focus) -> Highlight {
        if self.focus == focus {
            Highlight::Selected
        } else {
            Highlight::None
        }
    }

    fn queue<'a>(&'a self, stage: &'a Stage) -> Block<'a> {
        let changes = &self.state.changes;
        let label = "queue · working tree";
        let rows = self.queue_rows();
        let selected = QueueRow::Item(self.queue.at());
        let selected = rows.iter().position(|row| *row == selected);
        if rows.is_empty() {
            let empty = vec![span("fila vazia", Token::Dim)];
            return self.empty(label, empty, Focus::Queue);
        }
        let added: HashSet<&str> = changes.added.iter().map(String::as_str).collect();
        let highlight = self.highlight(Focus::Queue);
        let count = rows.len();
        let row = move |at: usize| match rows[at] {
            QueueRow::Item(at) => match self.queue.get(at) {
                Some(item) => queue_row(item, added.contains(&*item.item_id), stage),
                None => Row::new("", ""),
            },
            QueueRow::Removed(at) => Row::new(&changes.removed[at].title, "")
                .mark(stage.look.glyphs.minus(), Token::Err)
                .color(Token::Err),
        };
        let block = Block::list(label, count, selected, highlight, stage.look, row);
        if changes.is_empty() || !self.filter.is_empty() {
            return block.corner(self.corner(Focus::Queue));
        }
        let (added, removed) = (changes.added.len(), changes.removed.len());
        block.corner(format!("+{added} -{removed}"))
    }

    /// The queue with what was taken out of it where it was. The filter hides that.
    fn queue_rows(&self) -> Vec<QueueRow> {
        let removed = &self.state.changes.removed;
        let items = 0..self.queue.len();
        if removed.is_empty() || !self.filter.is_empty() {
            return items.map(QueueRow::Item).collect();
        }
        let after = |id: Option<&str>| -> Vec<QueueRow> {
            let removed = removed.iter().enumerate();
            let removed = removed.filter(|(_, item)| item.after.as_deref() == id);
            removed.map(|(at, _)| QueueRow::Removed(at)).collect()
        };
        let mut rows = after(None);
        let anchors: HashSet<&str> = removed.iter().filter_map(|i| i.after.as_deref()).collect();
        for at in items {
            rows.push(QueueRow::Item(at));
            let id = self.queue.get(at).map(|item| item.item_id.as_str());
            if let Some(id) = id.filter(|id| anchors.contains(id)) {
                rows.extend(after(Some(id)));
            }
        }
        rows
    }

    fn playlists<'a>(&'a self, stage: &'a Stage) -> Block<'a> {
        let label = "playlists";
        if self.playlists.is_empty() {
            let empty = vec![span("nenhuma playlist · :branch <nome>", Token::Dim)];
            return self.empty(label, empty, Focus::Playlists);
        }
        let row = |at| {
            let Some(playlist) = self.playlists.get(at) else {
                return Row::new("", "");
            };
            let row = Row::new(&playlist.name, playlist.tracks.to_string());
            if playlist.checked_out {
                row.mark("*", Token::Accent).color(Token::Accent)
            } else {
                row
            }
        };
        let (count, at) = (self.playlists.len(), Some(self.playlists.at()));
        let highlight = self.highlight(Focus::Playlists);
        Block::list(label, count, at, highlight, stage.look, row)
            .corner(self.corner(Focus::Playlists))
    }

    fn commits<'a>(&'a self, stage: &'a Stage) -> Block<'a> {
        let label = "commits";
        if self.commits.is_empty() {
            let empty = vec![span("sem commits", Token::Dim)];
            return self.empty(label, empty, Focus::Commits);
        }
        let row = |at| {
            let Some(commit) = self.commits.get(at) else {
                return Row::new("", "");
            };
            let when = ago(stage.now_ms, commit.created_at_ms);
            Row {
                code: commit.short.clone(),
                ..Row::new(&commit.message, when)
            }
        };
        let (count, at) = (self.commits.len(), Some(self.commits.at()));
        let highlight = self.highlight(Focus::Commits);
        Block::list(label, count, at, highlight, stage.look, row)
            .corner(self.corner(Focus::Commits))
    }

    fn empty(&self, label: &str, line: Line, focus: Focus) -> Block<'static> {
        let mut block = Block::text(label, vec![line]);
        block.focused = self.focus == focus;
        block.corner(self.corner(focus))
    }

    /// What is selected, in more detail.
    fn context(&self) -> Option<Block<'static>> {
        if self.focus == Focus::Queue {
            return self.queue.selected().map(|item| self.preview(item));
        }
        let target = self.target()?;
        let (of, diff) = self.diff.as_ref()?;
        if of != target {
            return None;
        }
        let title = if self.focus == Focus::Commits {
            format!("commit {target}")
        } else {
            let current = self.state.checked_out.as_ref();
            let current = current.map_or("worktree", |head| head.name.as_str());
            format!("diff · {current}..{target}")
        };
        let mut lines = vec![vec![span(title, Token::Accent)]];
        let current = self
            .state
            .checked_out
            .as_ref()
            .map(|head| head.name.as_str());
        if diff.lines.is_empty() && (current == Some(target) || diff.unchanged == 0) {
            lines.push(vec![span("no changes vs itself", Token::Faint)]);
            return Some(Block::text("diff", lines));
        }
        // Before the lines, which may not all fit.
        let unchanged = format!("{} unchanged", diff.unchanged);
        lines.push(vec![span(unchanged, Token::Faint)]);
        lines.extend(diff.lines.iter().map(|line| {
            let (mark, color) = match line.kind {
                Change::Added => ("+", Token::Ok),
                Change::Removed => ("-", Token::Err),
                Change::Moved => ("~", Token::Dim),
            };
            vec![span(format!("{mark} {}", line.title), color)]
        }));
        Some(Block::text("diff", lines))
    }

    fn preview(&self, item: &QueueItem) -> Block<'static> {
        let mut lines = vec![vec![span(&item.title, Token::Accent)]];
        let detail = join([
            item.artist.clone(),
            item.album.clone(),
            item.duration_ms.map(time),
        ]);
        let mut say = |span: Span| lines.push(vec![span]);
        if !detail.is_empty() {
            say(span(detail, Token::Dim));
        }
        if item.recording_id.is_none() {
            say(span(UNAVAILABLE, Token::Faint));
        }
        if self.state.changes.added.contains(&item.item_id) {
            say(span("não commitado", Token::Warn));
        }
        Block::text("preview", lines)
    }
}

/// Which item or, for what was taken out, which one of those.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueRow {
    Item(usize),
    Removed(usize),
}

fn queue_row(item: &QueueItem, added: bool, stage: &Stage) -> Row {
    let playing = stage.playing(|current| current.item_id == item.item_id);
    let gone = item.recording_id.is_none();
    let mut row = Row::new(&item.title, if gone { UNAVAILABLE } else { "" });
    row.detail_color = Token::Faint;
    row.color = match (gone, playing, added) {
        (true, ..) => Token::Faint,
        (_, Some(_), _) => Token::Accent,
        (_, _, true) => Token::Ok,
        _ => Token::Fg,
    };
    match playing {
        Some(mark) => row.mark(mark, Token::Accent),
        None if added => row.mark("+", Token::Ok),
        None => row,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::{LOOK, plain};
    use ishell_proto::event::{Changes, PlayerState, PlaylistHead, RemovedItem};

    fn item(id: &str) -> QueueItem {
        QueueItem {
            item_id: id.to_owned(),
            recording_id: Some(id.to_owned()),
            title: format!("Faixa {id}"),
            ..QueueItem::default()
        }
    }

    fn removed(id: &str, after: Option<&str>) -> RemovedItem {
        RemovedItem {
            item_id: id.to_owned(),
            title: format!("Faixa {id}"),
            artist: None,
            after: after.map(str::to_owned),
        }
    }

    fn playlists() -> Playlists {
        let mut playlists = Playlists::default();
        playlists.queue.set(["a", "b", "c"].map(item).to_vec());
        playlists.set_state(PlaylistState {
            checked_out: Some(PlaylistHead {
                id: "1".to_owned(),
                name: "maré".to_owned(),
                head: "a41c9".to_owned(),
            }),
            dirty: true,
            changes: Changes {
                added: vec!["b".to_owned()],
                removed: vec![removed("x", None), removed("y", Some("a"))],
            },
            ..PlaylistState::default()
        });
        playlists
    }

    fn draw(playlists: &Playlists, columns: usize, width: usize, height: usize) -> Vec<Placed> {
        let player = PlayerState {
            item: Some(item("c")),
            playing: true,
            ..PlayerState::default()
        };
        let stage = Stage {
            look: &LOOK,
            current: None,
            player: Some(&player),
            now_ms: 0,
            scanning: false,
            columns,
            gap: 1,
        };
        let area = Area {
            x: 0,
            y: 0,
            width,
            height,
        };
        let placed = playlists.draw(area, &stage);
        for line in &placed {
            assert!(line.y < height && line.x + LOOK.width(&line.line) <= width);
        }
        placed
    }

    #[test]
    fn the_queue_shows_what_is_not_saved() {
        let playlists = playlists();
        let rows = draw(&playlists, 1, 40, 20);
        let rows: Vec<_> = rows.iter().map(|placed| plain(&placed.line)).collect();
        assert_eq!(rows[0].trim_end(), "maré *");
        assert!(rows[1].contains("queue · working tree") && rows[1].contains(" +1 -2 "));
        let titles = rows[2..7]
            .iter()
            .map(|row| row[4..].trim_end_matches([' ', '│']));
        let titles: Vec<_> = titles.map(|row| row.trim().to_owned()).collect();
        let play = LOOK.glyphs.play();
        let expected = [
            "− Faixa x".to_owned(),
            "Faixa a".to_owned(),
            "− Faixa y".to_owned(),
            "+ Faixa b".to_owned(),
            format!("{play} Faixa c"),
        ];
        assert_eq!(titles, expected);
    }

    #[test]
    fn a_loose_queue_has_no_commits() {
        let mut playlists = playlists();
        let shown = |playlists: &Playlists| {
            let rows = draw(playlists, 2, 90, 20);
            rows.iter().any(|row| plain(&row.line).contains("commits"))
        };
        assert!(shown(&playlists));
        playlists.next_pane(true);
        assert_eq!(playlists.focus, Focus::Commits);
        // The keys don't stay on what is gone, nor go there.
        playlists.set_state(PlaylistState::default());
        assert_eq!(playlists.focus, Focus::Queue);
        assert!(!shown(&playlists));
        for expected in [Focus::Playlists, Focus::Queue] {
            playlists.next_pane(true);
            assert_eq!(playlists.focus, expected);
        }
    }

    #[test]
    fn it_fits_in_any_area() {
        let mut playlists = playlists();
        for _ in 0..3 {
            for (columns, width) in [(1, 0), (1, 24), (2, 78), (2, 160)] {
                for height in 0..14 {
                    draw(&playlists, columns, width, height);
                }
            }
            playlists.next_pane(false);
        }
        assert_eq!(playlists.focus, Focus::Queue);
    }
}
