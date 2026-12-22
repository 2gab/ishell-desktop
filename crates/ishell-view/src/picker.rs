// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The picker, in the style of rofi: a list over the screen that is filtered by typing.

use crate::bars::Typing;
use crate::text::{Line, Look, Placed, Span, span};
use crate::theme::{Theme, Token};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    pub label: String,
    pub detail: String,
    /// The command it is the same as, with the `:`.
    pub command: String,
    /// A sample of the colors of a theme.
    pub sample: Option<&'static Theme>,
    /// The option in use.
    pub current: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picker {
    title: String,
    entries: Vec<Entry>,
    filter: String,
    /// Among the entries that pass the filter.
    selected: usize,
}

/// The tallest list, and the narrowest and the widest box.
const MOST_ROWS: usize = 20;
const NARROWEST: usize = 48;
const WIDEST: usize = 100;

/// Below this many rows on the screen, the footer gives its place to the list.
const FOOTER_NEEDS: usize = 14;

/// The colors of a sample, as in the strip of the home on Android.
const SAMPLE: [Token; 8] = [
    Token::PanelOpaque,
    Token::Border,
    Token::Dim,
    Token::Fg,
    Token::Accent,
    Token::Accent2,
    Token::Deep,
    Token::Selection,
];

impl Picker {
    /// Opens with the current entry selected.
    pub fn new(title: impl Into<String>, entries: Vec<Entry>) -> Self {
        let selected = entries.iter().position(|entry| entry.current);
        Self {
            title: title.into(),
            entries,
            filter: String::new(),
            selected: selected.unwrap_or_default(),
        }
    }

    pub fn selected(&self) -> Option<&Entry> {
        self.shown().nth(self.selected)
    }

    /// Down or, when negative, up. It stops at the ends.
    pub fn step(&mut self, rows: isize) {
        let last = self.shown().count().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(rows).min(last);
    }

    /// Adds to the filter. The first entry that passes is selected.
    pub fn insert(&mut self, text: &str) {
        self.filter.push_str(text);
        self.selected = 0;
    }

    pub fn backspace(&mut self) {
        self.filter.pop();
        self.selected = 0;
    }

    pub fn clear(&mut self) {
        self.filter.clear();
        self.selected = 0;
    }

    /// Those with the text of the filter in the label or in the detail.
    fn shown(&self) -> impl Iterator<Item = &Entry> {
        let filter = self.filter.trim().to_lowercase();
        self.entries.iter().filter(move |entry| {
            let has = |text: &str| text.to_lowercase().contains(&filter);
            has(&entry.label) || has(&entry.detail)
        })
    }

    /// The box, in the middle of a screen of this size.
    pub fn draw(&self, width: usize, height: usize, look: &Look) -> Vec<Placed> {
        let footer = if height >= FOOTER_NEEDS { 3 } else { 0 };
        // The title, the filter and the bottom border.
        let around = 3 + footer;
        let wide = (width * 92 / 100).min(self.width(look));
        let room = height.saturating_sub(around);
        if wide < 16 || room == 0 {
            return Vec::new();
        }
        // The size doesn't change with the filter.
        let rows = self.entries.len().clamp(1, MOST_ROWS).min(room);
        let lines = self.lines(wide, rows, footer > 0, look);
        let (x, y) = ((width - wide) / 2, (height - around - rows) / 2);
        let lines = lines.into_iter().enumerate();
        lines
            .map(|(row, line)| Placed {
                x,
                y: y + row,
                line,
            })
            .collect()
    }

    /// As wide as its longest entry needs, whatever the filter.
    fn width(&self, look: &Look) -> usize {
        let longest = |text: fn(&Entry) -> &str| {
            let widths = self.entries.iter().map(|entry| (look.measure)(text(entry)));
            widths.max().unwrap_or_default()
        };
        let sample = self.entries.iter().any(|entry| entry.sample.is_some());
        let sample = if sample { SAMPLE.len() * 2 + 2 } else { 0 };
        // The borders, the scroll bar and the spaces between the columns.
        let text = longest(|entry| &entry.label) + longest(|entry| &entry.detail);
        (text + sample + 10).clamp(NARROWEST, WIDEST)
    }

    fn lines(&self, width: usize, rows: usize, footer: bool, look: &Look) -> Vec<Line> {
        let glyphs = look.glyphs;
        let border = |text: &str| span(text, Token::Accent);
        // A border, a space, the content, and the same on the other side.
        let inside = width - 4;
        // As in the panes, the border has no background: it would show on the other side of
        // the line.
        let framed = |line: Line| {
            let space = || span(" ", Token::Fg).on(Token::PanelOpaque);
            let mut row = vec![border(glyphs.vertical()), space()];
            row.extend(look.fill(line, inside, Token::PanelOpaque));
            row.extend([space(), border(glyphs.vertical())]);
            row
        };

        let on_title = |text: String| span(text, Token::PanelOpaque).bold();
        let close = glyphs.close().to_owned();
        let title = look.fit(&self.title, inside.saturating_sub(2));
        let title = look.ends(
            &[on_title(format!(" {title}"))],
            &[on_title(close)],
            width - 2,
            0,
        );
        let [left, right] = glyphs.bar_ends().map(border);
        let mut bar = vec![left];
        bar.extend(look.fill(title.unwrap_or_default(), width - 2, Token::Accent));
        bar.push(right);
        let mut lines = vec![bar];

        let typing = Typing {
            before: self.filter.clone(),
            after: String::new(),
        };
        let mut filter = vec![span(format!("{} ", glyphs.prompt()), Token::Accent)];
        filter.extend(typing.line(inside.saturating_sub(2), Token::Fg, look));
        lines.push(framed(filter));

        let shown: Vec<_> = self.shown().collect();
        // The selected one is always in view, near the middle when there is what to scroll.
        let last_start = shown.len().saturating_sub(rows);
        let start = self.selected.saturating_sub(rows / 2).min(last_start);
        let scrolls = shown.len() > rows;
        let label = self
            .entries
            .iter()
            .map(|entry| (look.measure)(&entry.label));
        let label = label.max().unwrap_or_default().min(inside / 2);
        for row in 0..rows {
            let Some(entry) = shown.get(start + row) else {
                let empty = row == 0 && shown.is_empty();
                let text = if empty { "nada encontrado" } else { "" };
                lines.push(framed(vec![span(text, Token::Dim)]));
                continue;
            };
            let selected = start + row == self.selected;
            let columns = inside - if scrolls { 2 } else { 0 };
            let mut line = entry_line(entry, selected, label, columns, look);
            if scrolls {
                let thumb = thumb(rows, shown.len(), start);
                let color = if thumb.contains(&row) {
                    Token::Accent
                } else {
                    Token::Surface
                };
                line.push(span(" ", Token::Fg));
                line.push(span(glyphs.scroll(), color));
            }
            lines.push(framed(line));
        }

        if footer {
            lines.push(framed(Line::new()));
            lines.push(framed(vec![
                span(format!("[{} escolher]", glyphs.enter()), Token::Accent),
                span("  [esc fechar]", Token::Dim),
            ]));
            let command = self.selected().map(|entry| entry.command.as_str());
            let command = command.filter(|command| !command.is_empty());
            let text = command.map_or(String::new(), |command| format!("= {command}"));
            lines.push(framed(vec![span(text, Token::Faint)]));
        }
        let [_, _, left, right] = glyphs.corners();
        let bottom = format!("{left}{}{right}", glyphs.horizontal().repeat(width - 2));
        lines.push(vec![border(&bottom)]);
        lines
    }
}

fn entry_line(entry: &Entry, selected: bool, label: usize, width: usize, look: &Look) -> Line {
    let (text, detail, under) = if selected {
        (Token::SelectionText, Token::SelectionText, Token::Selection)
    } else {
        (Token::Fg, Token::Dim, Token::PanelOpaque)
    };
    let name = look.fit(&entry.label, label);
    let padding = " ".repeat(label - (look.measure)(&name) + 2);
    let mut line = vec![span(format!(" {name}{padding}"), text)];
    if let Some(theme) = entry.sample {
        line.extend(SAMPLE.map(|token| Span {
            theme: Some(theme),
            ..span("  ", token).on(token)
        }));
        line.push(span("  ", text));
    }
    line.push(span(&entry.detail, detail));
    if entry.current {
        line.push(span(look.glyphs.dot(), text));
    }
    look.fill(line, width, under)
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

    fn many(count: usize) -> Picker {
        let entry = |number| Entry {
            label: format!("item {number:02}"),
            command: format!(":item {number}"),
            ..Entry::default()
        };
        Picker::new("itens", (0..count).map(entry).collect())
    }

    fn rows(picker: &Picker, height: usize) -> Vec<String> {
        let drawn = picker.draw(40, height, &LOOK);
        drawn.iter().map(|placed| plain(&placed.line)).collect()
    }

    /// The selected entry has to be drawn as such, whatever the size of the screen.
    #[test]
    fn it_scrolls_to_the_last_entry() {
        for height in [4, 8, 14, 24, 60] {
            let mut picker = many(57);
            for number in 0..60 {
                let command = format!(":item {}", number.min(56));
                assert_eq!(picker.selected().unwrap().command, command);
                let drawn = picker.draw(40, height, &LOOK);
                let marked = drawn.iter().find(|placed| {
                    let mut spans = placed.line.iter();
                    spans.any(|span| span.bg == Some(Token::Selection))
                });
                let marked = plain(&marked.unwrap().line);
                let label = format!("item {:02}", number.min(56));
                assert!(marked.contains(&label), "{height}: {marked}");
                assert!(drawn.iter().all(|placed| placed.y < height));
                picker.step(1);
            }
            picker.step(-100);
            assert!(rows(&picker, height).join("\n").contains("item 00"));
        }
    }

    #[test]
    fn the_background_stays_inside_the_border() {
        let mut nothing = many(3);
        nothing.insert("x");
        let themes = Theme::all().iter().map(|theme| Entry {
            label: theme.name.to_owned(),
            sample: Some(theme),
            ..Entry::default()
        });
        let themes = Picker::new("theme", themes.collect());
        // With and without a scroll bar, a footer, entries and samples.
        for picker in [many(57), many(3), nothing, themes] {
            for height in [8, 30] {
                let drawn = picker.draw(60, height, &LOOK);
                let lines: Vec<_> = drawn.into_iter().map(|placed| placed.line).collect();
                let (bottom, rows) = lines.split_last().unwrap();
                assert!(rows.len() > 2);
                assert!(bottom.iter().all(|span| span.bg.is_none()));
                rows.iter().for_each(|row| assert_inside(row));
            }
        }
    }

    #[test]
    fn typing_filters() {
        let mut picker = many(57);
        picker.step(30);
        picker.insert("M 5");
        assert_eq!(picker.selected().unwrap().label, "item 50");
        let shown = rows(&picker, 30);
        assert!(shown.iter().any(|row| row.contains("= :item 50")));
        assert_eq!(shown.iter().filter(|row| row.contains("item 5")).count(), 8);
        picker.insert("x");
        assert_eq!(picker.selected(), None);
        assert!(rows(&picker, 30).join("\n").contains("nada encontrado"));
        picker.step(1);
        picker.clear();
        assert_eq!(picker.selected().unwrap().label, "item 00");
    }

    #[test]
    fn it_opens_on_the_current_entry() {
        let mut picker = many(3);
        picker.entries[2].current = true;
        let picker = Picker::new("itens", picker.entries);
        assert_eq!(picker.selected().unwrap().label, "item 02");
    }

    #[test]
    fn the_thumb_reaches_both_ends() {
        assert_eq!(thumb(10, 50, 0).start, 0);
        assert_eq!(thumb(10, 50, 40).end, 10);
        assert_eq!(thumb(1, 50, 49), 0..1);
    }
}
