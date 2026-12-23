// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The logo as text. The drawing itself is not under the GPL: see the `.license` beside it.

use crate::text::{Line, span};
use crate::theme::Token;

const SMALL: &str = include_str!("../assets/ascii/ishell-small.txt");

/// How many columns the small one has.
pub const SMALL_WIDTH: usize = 32;

/// The rows of the small logo. Each is how many blanks it starts with, and what comes next.
pub fn small() -> Vec<(usize, Line)> {
    SMALL.lines().map(row).collect()
}

/// `{1}` to `{4}` say the color of what follows: the spiral, and then the three waves.
fn row(text: &str) -> (usize, Line) {
    let mut line = Line::new();
    let mut blanks = 0;
    for (index, part) in text.split('{').enumerate() {
        let marked = part.split_once('}').filter(|_| index > 0);
        let (color, art) = match marked {
            Some(("1", art)) => (Token::Accent, art),
            Some(("2", art)) => (Token::Accent2, art),
            Some(("3", art)) => (Token::Wave2, art),
            Some(("4", art)) => (Token::Wave3, art),
            _ => (Token::Fg, part),
        };
        let mut art = art;
        if line.is_empty() {
            let drawn = art.trim_start_matches(' ');
            blanks += art.len() - drawn.len();
            art = drawn;
        }
        if !art.is_empty() {
            line.push(span(art, color));
        }
    }
    (blanks, line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::{LOOK, plain};

    #[test]
    fn the_small_logo_is_read_from_its_drawing() {
        let rows = small();
        assert_eq!(rows.len(), 15);
        let width = |(blanks, line): &(usize, Line)| blanks + LOOK.width(line);
        assert_eq!(rows.iter().map(width).max(), Some(SMALL_WIDTH));
        let (blanks, line) = &rows[2];
        assert_eq!((*blanks, plain(line).as_str()), (13, "..   .  'll 'll."));
        let colors: Vec<_> = line.iter().map(|span| span.fg).collect();
        let waves = [Token::Accent2, Token::Wave2, Token::Wave3];
        assert_eq!(colors, [&[Token::Accent], &waves[..]].concat());
        assert!(
            rows.iter()
                .all(|(_, line)| !plain(line).contains(['{', '}']))
        );
    }
}
