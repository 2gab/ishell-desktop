// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The panes: a border with a label, and lines inside.

use crate::text::{Line, Look, Span, span};
use crate::theme::Token;

/// The narrowest pane that still says something.
const NARROWEST: usize = 24;

pub struct Pane {
    pub label: &'static str,
    pub lines: Vec<Line>,
}

impl Pane {
    /// Borders included. A pane is as tall as its content, and never stretched.
    pub fn height(&self) -> usize {
        self.lines.len() + 2
    }

    /// Every line of the pane, or nothing if it doesn't fit: a pane is never cut.
    ///
    /// The border has no background: its line is in the middle of the cell, and the color
    /// of the pane would show on the other side of it.
    pub fn draw(self, width: usize, height: usize, look: &Look) -> Vec<Line> {
        if width < NARROWEST || height < self.height() {
            return Vec::new();
        }
        let glyphs = look.glyphs;
        let border = |text: String| span(text, Token::Border);
        let [top_left, top_right, bottom_left, bottom_right] = glyphs.corners();
        let horizontal = |count: usize| glyphs.horizontal().repeat(count);
        let inside = width - 2;

        let label = format!(" {} ", self.label);
        let rest = inside - 1 - (look.measure)(&label);
        let mut lines = vec![vec![
            border(format!("{top_left}{}", horizontal(1))),
            span(label, Token::Faint),
            border(format!("{}{top_right}", horizontal(rest))),
        ]];
        for line in self.lines {
            let space = || span(" ", Token::Fg).on(Token::Panel);
            let mut row = vec![border(glyphs.vertical().to_owned()), space()];
            row.extend(look.fill(line, inside - 2, Token::Panel));
            row.extend([space(), border(glyphs.vertical().to_owned())]);
            lines.push(row);
        }
        lines.push(vec![border(format!(
            "{bottom_left}{}{bottom_right}",
            horizontal(inside)
        ))]);
        lines
    }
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
    use crate::text::tests::LOOK;

    #[test]
    fn the_background_stays_inside_the_border() {
        let pane = Pane {
            label: "library",
            lines: vec![field("tracks", [span("1204", Token::Fg)])],
        };
        let lines = pane.draw(30, 3, &LOOK);
        assert!(lines.iter().all(|line| LOOK.width(line) == 30));
        let [top, row, bottom] = &lines[..] else {
            panic!("{lines:?}");
        };
        assert!(top.iter().chain(bottom).all(|span| span.bg.is_none()));
        let [left, inside @ .., right] = &row[..] else {
            panic!("{row:?}");
        };
        assert_eq!((left.bg, right.bg), (None, None));
        assert_eq!((&*left.text, &*right.text), ("│", "│"));
        assert!(inside.iter().all(|span| span.bg == Some(Token::Panel)));
    }
}
