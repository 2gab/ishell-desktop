// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Lists in panes, and panes that share the height there is.

use crate::home::Area;
use crate::pane::Pane;
use crate::text::{Line, Look, Placed, span};
use crate::theme::Token;

/// The fewest columns that the text of a row gives way to its detail for.
const SHORTEST_TEXT: usize = 10;

/// The shortest pane: one line and the borders.
const SHORTEST: usize = 3;

/// One item of a list.
#[derive(Debug, Clone)]
pub struct Row {
    /// What comes before the text, one column wide.
    pub mark: &'static str,
    pub mark_color: Token,
    /// A short code before the text, as the hash of a commit.
    pub code: String,
    pub text: String,
    pub color: Token,
    /// On the right. Without room, it goes away.
    pub detail: String,
    pub detail_color: Token,
}

impl Row {
    pub fn new(text: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            mark: " ",
            mark_color: Token::Dim,
            code: String::new(),
            text: text.into(),
            color: Token::Fg,
            detail: detail.into(),
            detail_color: Token::Dim,
        }
    }

    #[must_use]
    pub fn mark(mut self, mark: &'static str, color: Token) -> Self {
        (self.mark, self.mark_color) = (mark, color);
        self
    }

    #[must_use]
    pub fn color(mut self, color: Token) -> Self {
        self.color = color;
        self
    }

    /// The columns that the pane of a list needs to show the row whole.
    pub fn pane_width(&self, look: &Look) -> usize {
        let code = (look.measure)(&self.code);
        let detail = (look.measure)(&self.detail);
        let apart = |width: usize, space: usize| if width > 0 { width + space } else { 0 };
        // The borders with their spaces, and the mark with its own.
        4 + 2 + apart(code, 1) + (look.measure)(&self.text) + apart(detail, 2)
    }

    fn line(&self, highlight: Highlight, width: usize, look: &Look) -> Line {
        let (under, over) = match highlight {
            Highlight::Selected => (Token::Selection, Some(Token::SelectionText)),
            Highlight::Open => (Token::Surface, None),
            Highlight::None => (Token::Panel, None),
        };
        let color = |color| over.unwrap_or(color);
        let mut left = vec![span(format!("{} ", self.mark), color(self.mark_color))];
        if !self.code.is_empty() {
            left.push(span(format!("{} ", self.code), color(Token::Accent2)));
        }
        let taken = look.width(&left);
        let text = |room: usize| span(look.fit(&self.text, room), color(self.color));
        let detail = if self.detail.is_empty() {
            Vec::new()
        } else {
            let detail = format!("  {}", self.detail);
            vec![span(detail, color(self.detail_color))]
        };
        let room = width.checked_sub(taken + look.width(&detail));
        let long = (look.measure)(&self.text);
        let line = match room {
            Some(room) if room >= long.min(SHORTEST_TEXT) => {
                left.push(text(room));
                look.ends(&left, &detail, width, 0).unwrap_or(left)
            }
            _ => {
                left.push(text(width.saturating_sub(taken)));
                left
            }
        };
        look.fill(line, width, under)
    }
}

/// How the selected row of a list is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Highlight {
    /// The keys act on it. There is only one on the screen.
    Selected,
    /// What is open in the next list.
    Open,
    None,
}

/// A pane that may be shorter than what it has.
pub struct Block<'a> {
    pub label: String,
    pub corner: String,
    pub focused: bool,
    /// How many lines it has.
    count: usize,
    /// The lines, in at most so many rows and in exactly so many columns.
    lines: Box<dyn Fn(usize, usize) -> Vec<Line> + 'a>,
}

impl<'a> Block<'a> {
    /// `row` is only asked for the ones in view.
    pub fn list(
        label: impl Into<String>,
        count: usize,
        selected: Option<usize>,
        highlight: Highlight,
        look: &'a Look,
        row: impl Fn(usize) -> Row + 'a,
    ) -> Self {
        let lines = move |rows: usize, width: usize| {
            let scrolls = count > rows;
            // The selected one is always in view, near the middle.
            let start = selected.unwrap_or_default().saturating_sub(rows / 2);
            let start = start.min(count.saturating_sub(rows));
            let shown = start..count.min(start + rows);
            let line = |at: usize| {
                let highlight = if selected == Some(at) {
                    highlight
                } else {
                    Highlight::None
                };
                let columns = width.saturating_sub(if scrolls { 2 } else { 0 });
                let mut line = row(at).line(highlight, columns, look);
                if scrolls {
                    line.extend(scroll_bar(at - start, rows, count, start, look));
                }
                line
            };
            shown.map(line).collect()
        };
        Self {
            label: label.into(),
            corner: String::new(),
            focused: highlight == Highlight::Selected,
            count,
            lines: Box::new(lines),
        }
    }

    /// Lines that don't scroll. If they don't fit, the last one in view says so.
    pub fn text(label: impl Into<String>, lines: Vec<Line>) -> Self {
        let count = lines.len();
        let cut = move |rows: usize, _: usize| {
            let mut shown: Vec<_> = lines.iter().take(rows).cloned().collect();
            if let Some(last) = shown.last_mut().filter(|_| count > rows) {
                *last = vec![span(format!("mais {}", count + 1 - rows), Token::Faint)];
            }
            shown
        };
        Self {
            label: label.into(),
            corner: String::new(),
            focused: false,
            count,
            lines: Box::new(cut),
        }
    }

    #[must_use]
    pub fn corner(mut self, corner: String) -> Self {
        self.corner = corner;
        self
    }

    fn draw(self, width: usize, height: usize, look: &Look) -> Vec<Line> {
        let rows = height.saturating_sub(2).min(self.count);
        let pane = Pane {
            lines: (self.lines)(rows, width.saturating_sub(4)),
            label: self.label,
            corner: self.corner,
            focused: self.focused,
            ..Pane::default()
        };
        pane.draw(width, height, look)
    }
}

/// The blocks one under the other. Each is as tall as what it has; without room for all,
/// the tallest ones give way. When not even that is enough, the last ones go away.
pub fn stack(mut blocks: Vec<Block>, area: Area, look: &Look) -> Vec<Placed> {
    while blocks.len() * SHORTEST > area.height {
        let last = blocks.iter().rposition(|block| !block.focused);
        blocks.remove(last.unwrap_or(0));
        if blocks.is_empty() {
            return Vec::new();
        }
    }
    let wanted: Vec<_> = blocks.iter().map(|block| block.count + 2).collect();
    let mut y = area.y;
    let mut placed = Vec::new();
    for (block, height) in blocks.into_iter().zip(share(&wanted, area.height)) {
        for line in block.draw(area.width, height, look) {
            placed.push(Placed { x: area.x, y, line });
            y += 1;
        }
    }
    placed
}

/// What each one gets of `room`, taking from the ones that want the most.
fn share(wanted: &[usize], room: usize) -> Vec<usize> {
    let fits = |most: usize| {
        wanted
            .iter()
            .map(|height| (*height).min(most))
            .sum::<usize>()
            <= room
    };
    let most = (0..=room).rev().find(|most| fits(*most)).unwrap_or(0);
    let mut heights: Vec<_> = wanted.iter().map(|height| (*height).min(most)).collect();
    let mut left = room - heights.iter().sum::<usize>();
    for (height, wanted) in heights.iter_mut().zip(wanted) {
        if left > 0 && *height < *wanted {
            *height += 1;
            left -= 1;
        }
    }
    heights
}

/// The cell of the scroll bar in this row, with a space before it.
pub fn scroll_bar(row: usize, rows: usize, total: usize, start: usize, look: &Look) -> Line {
    let color = if thumb(rows, total, start).contains(&row) {
        Token::Accent
    } else {
        Token::Surface
    };
    vec![span(" ", Token::Fg), span(look.glyphs.scroll(), color)]
}

/// The rows of the scroll bar that say which part of the list is in view.
fn thumb(rows: usize, total: usize, start: usize) -> std::ops::Range<usize> {
    let size = (rows * rows / total).max(1);
    let top = start * (rows - size) / (total - rows).max(1);
    top..top + size
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::{LOOK, assert_inside, plain};

    fn numbers(count: usize, selected: usize, highlight: Highlight) -> Block<'static> {
        let row = |at| Row::new(format!("item {at:02}"), "2:29");
        Block::list("itens", count, Some(selected), highlight, &LOOK, row)
    }

    fn rows(block: Block, width: usize, height: usize) -> Vec<String> {
        let lines = block.draw(width, height, &LOOK);
        assert!(lines.iter().all(|line| LOOK.width(line) == width));
        lines.iter().map(|line| plain(line)).collect()
    }

    #[test]
    fn the_selected_row_is_always_in_view() {
        for height in 3..12 {
            for selected in 0..20 {
                let lines = numbers(20, selected, Highlight::Selected).draw(30, height, &LOOK);
                assert_eq!(lines.len(), height);
                let marked = |line: &&Line| line.iter().any(|s| s.bg == Some(Token::Selection));
                let marked: Vec<_> = lines.iter().filter(marked).collect();
                assert_eq!(marked.len(), 1);
                assert!(plain(marked[0]).contains(&format!("item {selected:02}")));
                lines[1..height - 1]
                    .iter()
                    .for_each(|row| assert_inside(row));
            }
        }
    }

    #[test]
    fn a_list_is_as_tall_as_it_needs() {
        assert_eq!(
            rows(numbers(2, 0, Highlight::Selected), 24, 10),
            [
                "┌─ itens ──────────────┐",
                "│   item 00       2:29 │",
                "│   item 01       2:29 │",
                "└──────────────────────┘",
            ]
        );
        let narrow = Row::new("Costa Clara ao vivo", "12 · 2019");
        let line = |width| plain(&narrow.line(Highlight::None, width, &LOOK));
        assert_eq!(line(32), "  Costa Clara ao vivo  12 · 2019");
        assert_eq!(line(24), "  Costa Clar…  12 · 2019");
        assert_eq!(line(20), "  Costa Clara ao vi…");
    }

    #[test]
    fn the_tallest_gives_way_first() {
        assert_eq!(share(&[10, 5], 20), [10, 5]);
        assert_eq!(share(&[100, 6], 30), [24, 6]);
        assert_eq!(share(&[100, 90], 31), [16, 15]);
        assert_eq!(share(&[9, 9, 9], 9), [3, 3, 3]);
        let area = |height| Area {
            x: 0,
            y: 0,
            width: 30,
            height,
        };
        let stacked = |height| {
            let first = numbers(30, 0, Highlight::Open);
            let last = numbers(3, 0, Highlight::Selected);
            let placed = stack(vec![first, last], area(height), &LOOK);
            assert!(placed.iter().all(|placed| placed.y < height));
            placed.len()
        };
        assert_eq!([2, 3, 5, 6, 20, 50].map(stacked), [0, 3, 5, 6, 20, 37]);
    }

    #[test]
    fn what_does_not_fit_is_counted() {
        let lines = (0..9).map(|n| vec![span(n.to_string(), Token::Fg)]);
        let block = Block::text("diff", lines.collect());
        let rows = rows(block, 24, 5);
        assert!(rows[2].contains(" 1 ") && rows[3].contains("mais 7"));
    }

    #[test]
    fn the_thumb_reaches_both_ends() {
        assert_eq!(thumb(10, 50, 0).start, 0);
        assert_eq!(thumb(10, 50, 40).end, 10);
        assert_eq!(thumb(1, 50, 49), 0..1);
    }
}
