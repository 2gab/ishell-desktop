// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The panes: a border with a label, and lines inside.

use crate::text::{Line, Look, Span, span};
use crate::theme::Token;

/// The narrowest pane that still says something.
pub const NARROWEST: usize = 24;

/// The narrowest one with its name inside.
pub const NARROWEST_CARD: usize = 20;

#[derive(Debug, Clone, Default)]
pub struct Pane {
    pub label: String,
    /// With a dot before the label: lit, or not.
    pub live: Option<bool>,
    /// On the other end of the border: `+2 -1`.
    pub corner: String,
    /// On a patch over the border below.
    pub foot: String,
    /// The color of a label on the border, which is faint without one.
    pub label_color: Option<Token>,
    /// The keys act on this one.
    pub focused: bool,
    /// As on Android: the label, the dot and the corner are on the first row inside the border, and
    /// not on it.
    pub card: bool,
    pub lines: Vec<Line>,
}

impl Pane {
    /// Borders included. A pane is as tall as its content, and never stretched.
    pub fn height(&self) -> usize {
        self.lines.len() + 2 + usize::from(self.card)
    }

    /// Every line of the pane, or nothing if it doesn't fit: a pane is never cut.
    ///
    /// The border has no background: its line is in the middle of the cell, and the color
    /// of the pane would show on the other side of it.
    pub fn draw(self, width: usize, height: usize, look: &Look) -> Vec<Line> {
        let narrowest = if self.card { NARROWEST_CARD } else { NARROWEST };
        if width < narrowest || height < self.height() {
            return Vec::new();
        }
        if self.card {
            self.draw_card(width, look)
        } else {
            self.draw_whole(width, look)
        }
    }

    /// With all of its lines and its name on the border, however narrow it is: for a picture, which
    /// says something by itself. It takes at least the columns of the border.
    pub fn draw_whole(self, width: usize, look: &Look) -> Vec<Line> {
        let glyphs = look.glyphs;
        let color = if self.focused {
            Token::Accent
        } else {
            Token::Border
        };
        let border = |text: String| span(text, color);
        let [top_left, top_right, bottom_left, bottom_right] = glyphs.corners();
        let horizontal = |count: usize| glyphs.horizontal().repeat(count);
        let inside = width - 2;

        let spaced = |text: &str| {
            if text.is_empty() {
                String::new()
            } else {
                format!(" {text} ")
            }
        };
        let corner = spaced(&self.corner);
        let label_color = self.label_color.unwrap_or(Token::Faint);
        let dot = self.live.filter(|_| !self.label.is_empty()).map(|live| {
            let color = if live { Token::Ok } else { label_color };
            span(format!(" {}", glyphs.dot()), color)
        });
        let dot = dot.unwrap_or_else(|| span("", Token::Faint));
        let marked = (look.measure)(&dot.text);
        // A line on each side of both.
        let room = inside.saturating_sub((look.measure)(&corner) + marked + 5);
        let label = spaced(&look.fit(&self.label, room));
        let taken = marked + (look.measure)(&label) + (look.measure)(&corner) + 2;
        let mut lines = vec![vec![
            border(format!("{top_left}{}", horizontal(1))),
            dot,
            span(label, label_color),
            border(horizontal(inside.saturating_sub(taken))),
            span(corner, Token::Dim),
            border(format!("{}{top_right}", horizontal(1))),
        ]];
        for line in self.lines {
            let space = || span(" ", Token::Fg).on(Token::Panel);
            let mut row = vec![border(glyphs.vertical().to_owned()), space()];
            row.extend(look.fill(line, inside - 2, Token::Panel));
            row.extend([space(), border(glyphs.vertical().to_owned())]);
            lines.push(row);
        }
        let foot = spaced(&look.fit(&self.foot, inside.saturating_sub(4)));
        let before = inside.saturating_sub((look.measure)(&foot) + 1);
        let mut bottom = vec![border(format!("{bottom_left}{}", horizontal(before)))];
        if !foot.is_empty() {
            bottom.push(span(foot, Token::Dim).on(Token::Surface));
        }
        bottom.push(border(format!("{}{bottom_right}", horizontal(1))));
        lines.push(bottom);
        lines
    }

    /// `● now playing         2` inside the border.
    fn draw_card(self, width: usize, look: &Look) -> Vec<Line> {
        let glyphs = look.glyphs;
        let color = if self.focused {
            Token::Accent
        } else {
            Token::Border
        };
        let inside = width - 4;
        let key = [span(&self.corner, Token::Accent).bold()];
        let mut label = Line::new();
        if let Some(live) = self.live {
            let color = if live { Token::Ok } else { Token::Dim };
            label.push(span(format!("{} ", glyphs.dot()), color));
        }
        let room = inside.saturating_sub(look.width(&label) + look.width(&key) + 1);
        label.push(span(look.fit(&self.label, room), Token::Dim));
        let header = look.ends(&label, &key, inside, 0).unwrap_or(label);

        let border = |text: String| span(text, color);
        let [top_left, top_right, bottom_left, bottom_right] = glyphs.corners();
        let horizontal = |count: usize| glyphs.horizontal().repeat(count);
        let mut lines = vec![vec![border(format!(
            "{top_left}{}{top_right}",
            horizontal(width - 2)
        ))]];
        let rows = std::iter::once(header).chain(self.lines);
        lines.extend(rows.map(|line| framed(line, width, color, Token::Panel, look)));
        lines.push(vec![border(format!(
            "{bottom_left}{}{bottom_right}",
            horizontal(width - 2)
        ))]);
        lines
    }
}

/// A line between the two sides of a border.
fn framed(line: Line, width: usize, color: Token, bg: Token, look: &Look) -> Line {
    let border = || span(look.glyphs.vertical(), color);
    let space = || span(" ", Token::Fg).on(bg);
    let mut row = vec![border(), space()];
    row.extend(look.fill(line, width.saturating_sub(4), bg));
    row.extend([space(), border()]);
    row
}

/// One line with a border around it, `width` columns wide with everything.
pub fn boxed(line: Line, width: usize, color: Token, bg: Token, look: &Look) -> Vec<Line> {
    let glyphs = look.glyphs;
    let border = |text: &str| span(text, color);
    let [top_left, top_right, bottom_left, bottom_right] = glyphs.corners();
    let horizontal = glyphs.horizontal().repeat(width.saturating_sub(2));
    vec![
        vec![border(&format!("{top_left}{horizontal}{top_right}"))],
        framed(line, width, color, bg, look),
        vec![border(&format!("{bottom_left}{horizontal}{bottom_right}"))],
    ]
}

/// `artist   Vela Norte`: the keys of a pane are aligned.
pub fn field(key: &str, value: impl IntoIterator<Item = Span>) -> Line {
    let mut line = vec![span(format!("{key:<9}"), Token::Dim)];
    line.extend(value);
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::{LOOK, assert_inside, plain};

    #[test]
    fn the_background_stays_inside_the_border() {
        let pane = Pane {
            label: "library".to_owned(),
            lines: vec![field("tracks", [span("1204", Token::Fg)])],
            ..Pane::default()
        };
        let lines = pane.draw(30, 3, &LOOK);
        assert!(lines.iter().all(|line| LOOK.width(line) == 30));
        let [top, row, bottom] = &lines[..] else {
            panic!("{lines:?}");
        };
        assert!(top.iter().chain(bottom).all(|span| span.bg.is_none()));
        assert_inside(row);
        assert_inside(&boxed(field("a", []), 30, Token::Border, Token::Panel, &LOOK)[1]);
    }

    #[test]
    fn a_card_has_its_name_inside() {
        let pane = Pane {
            label: "now playing".to_owned(),
            live: Some(false),
            corner: "2".to_owned(),
            card: true,
            lines: vec![field("artist", [span("Vela Norte", Token::Fg)])],
            ..Pane::default()
        };
        assert_eq!(pane.height(), 4);
        assert!(pane.clone().draw(19, 9, &LOOK).is_empty());
        assert!(pane.clone().draw(30, 3, &LOOK).is_empty());
        let lines = pane.draw(26, 4, &LOOK);
        let rows: Vec<_> = lines.iter().map(|line| plain(line)).collect();
        assert_eq!(
            rows,
            [
                "┌────────────────────────┐",
                "│ ● now playing        2 │",
                "│ artist   Vela Norte    │",
                "└────────────────────────┘",
            ]
        );
        assert_inside(&lines[1]);
        assert!(lines[1].contains(&span("2", Token::Accent).bold().on(Token::Panel)));
    }

    #[test]
    fn the_borders_have_what_is_said_of_the_pane() {
        let pane = Pane {
            label: "now playing".to_owned(),
            live: Some(true),
            foot: "3 / 14".to_owned(),
            ..Pane::default()
        };
        let lines = pane.clone().draw(24, 2, &LOOK);
        assert_eq!(plain(&lines[0]), "┌─ ● now playing ──────┐");
        assert_eq!(plain(&lines[1]), "└───────────── 3 / 14 ─┘");
        assert_eq!(lines[0][1], span(" ●", Token::Ok));
        assert_eq!(lines[0][2], span(" now playing ", Token::Faint));
        assert_eq!(lines[1][1], span(" 3 / 14 ", Token::Dim).on(Token::Surface));
        let paused = Pane {
            live: Some(false),
            label_color: Some(Token::Dim),
            ..pane.clone()
        };
        let lines = paused.draw(24, 2, &LOOK);
        assert_eq!(lines[0][1], span(" ●", Token::Dim));
        assert_eq!(lines[0][2], span(" now playing ", Token::Dim));
        // Without a label there is nothing to be live.
        let nothing = Pane {
            label: String::new(),
            foot: String::new(),
            ..pane
        };
        let lines = nothing.draw(24, 2, &LOOK);
        assert_eq!(plain(&lines[0]), format!("┌{}┐", "─".repeat(22)));
        assert_eq!(plain(&lines[1]), format!("└{}┘", "─".repeat(22)));
    }
}
