// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The picker, in the style of rofi: a list over the screen that is filtered by typing.

use crate::bars::Typing;
use crate::config::Preview;
use crate::home::Area;
use crate::list::scroll_bar;
use crate::text::{Line, Look, Placed, Span, span};
use crate::theme::{SAMPLE, Theme, Token};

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
    /// Lines under the first, each with something on the right. With them, `detail` goes to
    /// the right too.
    pub more: Vec<[String; 2]>,
    /// The label is a path: without room, it loses the start.
    pub path: bool,
    /// What it looks like, drawn under the list while it is selected.
    pub preview: Option<Preview>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    title: String,
    entries: Vec<Entry>,
    /// Lines above the list, about what is being chosen: a text and, after it, a path.
    pub notes: Vec<[String; 2]>,
    /// What Enter and Esc do.
    pub keys: [&'static str; 2],
    /// What it says without any entry.
    pub nothing: &'static str,
    /// Typing filters. A list with few entries doesn't need it.
    filters: bool,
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

/// How many entries need no filter, as on Android.
const FEW: usize = 6;

impl Picker {
    /// Opens with the current entry selected.
    pub fn new(title: impl Into<String>, entries: Vec<Entry>) -> Self {
        let selected = entries.iter().position(|entry| entry.current);
        Self {
            title: title.into(),
            entries,
            notes: Vec::new(),
            keys: ["escolher", "fechar"],
            nothing: "nada encontrado",
            filters: true,
            filter: String::new(),
            selected: selected.unwrap_or_default(),
        }
    }

    /// Without the filter, unless there are too many entries to see at once.
    #[must_use]
    pub fn short(mut self) -> Self {
        self.filters = self.entries.len() > FEW;
        self
    }

    /// Whether it is one of the notes.
    pub fn says(&self, text: &str) -> bool {
        self.notes.iter().any(|[note, _]| note == text)
    }

    /// Where the selected entry is, among all of them.
    pub fn at(&self) -> Option<usize> {
        let selected = self.selected()?;
        let mut entries = self.entries.iter();
        entries.position(|entry| std::ptr::eq(entry, selected))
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
        if !self.filters {
            return;
        }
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
            has(&entry.label) || has(&entry.detail) || entry.more.iter().any(|line| has(&line[0]))
        })
    }

    /// The box, in the middle of a screen of this size.
    pub fn draw(&self, width: usize, height: usize, look: &Look) -> Vec<Placed> {
        let footer = if height >= FOOTER_NEEDS { 3 } else { 0 };
        // The title, the filter and the bottom border. A blank line after the notes.
        // On a short screen the last ones go, and the entries stay.
        let needs = (self.entries.len().max(1) * self.tall()).min(FEW * self.tall());
        let others = 2 + usize::from(self.filters) + footer;
        let for_notes = height.saturating_sub(others + needs + 1);
        let shown = &self.notes[..self.notes.len().min(for_notes)];
        let notes = shown.len() + usize::from(!shown.is_empty());
        let around = others + notes;
        let wide = (width * 92 / 100).min(self.width(look));
        let room = height.saturating_sub(around);
        if wide < 16 || room < self.tall() {
            return Vec::new();
        }
        // The size doesn't change with the filter.
        let rows = (self.entries.len().max(1) * self.tall())
            .min(MOST_ROWS)
            .min(room);
        let rows = rows - rows % self.tall();
        // With a blank line before it. It is the first to go.
        let previews = self.entries.iter().filter_map(|entry| entry.preview);
        let preview = previews.map(|preview| preview.rows() + 1).max();
        let preview = preview.filter(|preview| rows + preview <= room);
        let preview = preview.unwrap_or_default();
        let lines = self.lines(shown, wide, rows, preview, footer > 0, look);
        let (x, y) = ((width - wide) / 2, (height - around - rows - preview) / 2);
        let after = lines.len() - 1 - footer;
        let lines = lines.into_iter().enumerate();
        let mut placed: Vec<_> = lines
            .map(|(row, line)| Placed {
                x,
                y: y + row,
                line,
            })
            .collect();
        let selected = self.selected().and_then(|entry| entry.preview);
        if let Some(shown) = selected.filter(|_| preview > 0) {
            let area = Area {
                x: x + 2,
                y: y + after + 1 - preview,
                width: wide - 4,
                height: preview - 1,
            };
            placed.extend(shown.draw(area, look));
        }
        placed
    }

    /// How many rows an entry takes.
    fn tall(&self) -> usize {
        self.entries.first().map_or(1, |entry| 1 + entry.more.len())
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
        let more = self.entries.iter().flat_map(|entry| &entry.more);
        let more = more.map(|[left, right]| (look.measure)(left) + (look.measure)(right));
        let notes = self.notes.iter();
        let notes = notes.map(|[text, path]| (look.measure)(text) + (look.measure)(path));
        let widest = more.chain(notes).fold(text + sample, usize::max);
        (widest + 10).clamp(NARROWEST, WIDEST)
    }

    /// `preview` is how many lines to leave blank under the list.
    fn lines(
        &self,
        notes: &[[String; 2]],
        width: usize,
        rows: usize,
        preview: usize,
        footer: bool,
        look: &Look,
    ) -> Vec<Line> {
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

        for [text, path] in notes {
            let room = inside.saturating_sub((look.measure)(text));
            let note = format!("{text}{}", look.tail(path, room));
            lines.push(framed(vec![span(note, Token::Dim)]));
        }
        if !notes.is_empty() {
            lines.push(framed(Line::new()));
        }
        if self.filters {
            let typing = Typing {
                before: self.filter.clone(),
                ..Typing::default()
            };
            let mut filter = vec![span(format!("{} ", glyphs.prompt()), Token::Accent)];
            filter.extend(typing.line(inside.saturating_sub(2), Token::Fg, look));
            lines.push(framed(filter));
        }

        let shown: Vec<_> = self.shown().collect();
        let tall = self.tall();
        let fitting = rows / tall;
        // The selected one is always in view, near the middle when there is what to scroll.
        let last_start = shown.len().saturating_sub(fitting);
        let start = self.selected.saturating_sub(fitting / 2).min(last_start);
        let scrolls = shown.len() > fitting;
        let columns = inside - if scrolls { 2 } else { 0 };
        let label = self
            .entries
            .iter()
            .map(|entry| (look.measure)(&entry.label));
        // Half of the box is for what comes after it.
        let alone = |entry: &Entry| entry.detail.is_empty() && entry.sample.is_none();
        let half = if self.entries.iter().all(alone) { 1 } else { 2 };
        let label = label.max().unwrap_or_default().min(columns / half);
        let mut row = 0;
        for (at, entry) in shown.iter().enumerate().skip(start).take(fitting) {
            for mut line in entry_lines(entry, at == self.selected, label, columns, look) {
                if scrolls {
                    let bar = (rows, shown.len() * tall, start * tall);
                    line.extend(scroll_bar(row, bar.0, bar.1, bar.2, look));
                }
                lines.push(framed(line));
                row += 1;
            }
        }
        for row in row..rows {
            let empty = row == 0 && shown.is_empty();
            let text = if empty { self.nothing } else { "" };
            lines.push(framed(vec![span(text, Token::Dim)]));
        }

        lines.extend((0..preview).map(|_| framed(Line::new())));

        if footer {
            lines.push(framed(Line::new()));
            let [choose, close] = self.keys;
            let mut keys = vec![span(format!("[esc {close}]"), Token::Dim)];
            if !shown.is_empty() {
                let choose = format!("[{} {choose}]  ", glyphs.enter());
                keys.insert(0, span(choose, Token::Accent));
            }
            lines.push(framed(keys));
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

fn entry_lines(
    entry: &Entry,
    selected: bool,
    label: usize,
    width: usize,
    look: &Look,
) -> Vec<Line> {
    let (text, detail, under) = if selected {
        (Token::SelectionText, Token::SelectionText, Token::Selection)
    } else {
        (Token::Fg, Token::Dim, Token::PanelOpaque)
    };
    if !entry.more.is_empty() {
        let first = (&entry.label, &entry.detail, text);
        let mut is_path = entry.path;
        let more = entry.more.iter().map(|[left, right]| (left, right, detail));
        let line = |(left, right, color): (&String, &String, Token)| {
            let cut = if std::mem::take(&mut is_path) {
                Look::tail
            } else {
                Look::fit
            };
            let right = [span(format!("  {right} "), detail)];
            let room = width.saturating_sub(look.width(&right) + 1);
            let left = [span(format!(" {}", cut(look, left, room)), color)];
            let line = look.ends(&left, &right, width, 0);
            look.fill(line.unwrap_or_else(|| left.to_vec()), width, under)
        };
        return std::iter::once(first).chain(more).map(line).collect();
    }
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
    vec![look.fill(line, width, under)]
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
    fn an_entry_may_have_more_lines() {
        let entry = |number| Entry {
            label: format!("item {number}"),
            more: vec![["sob".to_owned(), "direita".to_owned()]],
            ..Entry::default()
        };
        let mut picker = Picker::new("itens", (0..9).map(entry).collect()).short();
        picker.notes = vec![["estava em ".to_owned(), "/m".to_owned()]];
        for height in 0..30 {
            for _ in 0..9 {
                let rows = rows(&picker, height);
                assert!(rows.len() <= height);
                if let Some(at) = rows.iter().position(|row| row.contains("estava")) {
                    let label = picker.selected().unwrap().label.clone();
                    let row = rows.iter().position(|row| row.contains(&label)).unwrap();
                    assert!(row > at && rows[row + 1].contains("sob"));
                    assert!(rows[row + 1].contains("direita"));
                }
                picker.step(1);
            }
            picker.step(-9);
        }
        picker.insert("item 7");
        assert_eq!(picker.at(), Some(7));
        // With few of them, there is nothing to filter.
        let mut picker = Picker::new("itens", (0..6).map(entry).collect()).short();
        picker.insert("7");
        assert_eq!(picker.at(), Some(0));
    }

    #[test]
    fn many_notes_leave_room_for_the_entries() {
        let entry = |label: &str| Entry {
            label: label.to_owned(),
            ..Entry::default()
        };
        let entries = vec![entry("cancelar"), entry("substituir")];
        let mut picker = Picker::new("import", entries).short();
        picker.notes = (0..12)
            .map(|n| [format!("nota {n}."), String::new()])
            .collect();
        for height in 4..30 {
            let shown = rows(&picker, height);
            assert!(shown.len() <= height);
            let shown = shown.concat();
            assert!(
                shown.contains("cancelar") && shown.contains("substituir"),
                "{height}"
            );
            // The first is what matters most.
            assert!(height < 10 || shown.contains("nota 0."), "{height}");
        }
        assert!(rows(&picker, 24).concat().contains("nota 11."));
    }
}
