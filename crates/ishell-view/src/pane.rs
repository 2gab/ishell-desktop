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
            let mut row = vec![border(format!("{} ", glyphs.vertical()))];
            row.extend(look.fill(line, inside - 2, Token::Panel));
            row.push(border(format!(" {}", glyphs.vertical())));
            lines.push(row);
        }
        lines.push(vec![border(format!(
            "{bottom_left}{}{bottom_right}",
            horizontal(inside)
        ))]);
        lines
            .into_iter()
            .map(|line| look.fill(line, width, Token::Panel))
            .collect()
    }
}

/// `artist   Vela Norte`: the keys of a pane are aligned.
pub fn field(key: &str, value: impl IntoIterator<Item = Span>) -> Line {
    let mut line = vec![span(format!("{key:<9}"), Token::Dim)];
    line.extend(value);
    line
}
