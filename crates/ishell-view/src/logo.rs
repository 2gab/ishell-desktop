// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The logo as text. The drawing itself is not under the GPL: see the `.license` beside it.

use crate::text::{Line, span};
use crate::theme::{Rgb, Token};

/// A drawing of the logo, with how many columns and rows it has.
#[derive(Debug)]
pub struct Logo {
    art: &'static str,
    pub width: usize,
    pub height: usize,
}

/// The same drawings as on Android, byte by byte, the largest first.
pub const LOGOS: [Logo; 2] = [
    Logo {
        art: include_str!("../assets/ascii/ishell-large.txt"),
        width: 40,
        height: 19,
    },
    Logo {
        art: include_str!("../assets/ascii/ishell-small.txt"),
        width: 32,
        height: 15,
    },
];

/// The gradient of the logo, which is the same in every theme: the spiral, and the three waves.
const TONES: [Token; 4] = [
    Token::Exact(Rgb(0x2d, 0xd4, 0xbf)),
    Token::Exact(Rgb(0x29, 0xc3, 0xb5)),
    Token::Exact(Rgb(0x22, 0xa1, 0xa3)),
    Token::Exact(Rgb(0x1e, 0x8a, 0x9a)),
];

impl Logo {
    /// Its rows. Each is how many blanks it starts with, and what comes next.
    pub fn rows(&self) -> Vec<(usize, Line)> {
        self.art.lines().map(row).collect()
    }
}

/// `{1}` to `{4}` say the color of what follows: the spiral, and then the three waves.
fn row(text: &str) -> (usize, Line) {
    let mut line = Line::new();
    let mut blanks = 0;
    for (index, part) in text.split('{').enumerate() {
        let marked = part.split_once('}').filter(|_| index > 0);
        let (color, art) = match marked {
            Some(("1", art)) => (TONES[0], art),
            Some(("2", art)) => (TONES[1], art),
            Some(("3", art)) => (TONES[2], art),
            Some(("4", art)) => (TONES[3], art),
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
    fn each_logo_is_read_from_its_drawing() {
        for logo in &LOGOS {
            let rows = logo.rows();
            assert_eq!(rows.len(), logo.height);
            let width = |(blanks, line): &(usize, Line)| blanks + LOOK.width(line);
            assert_eq!(rows.iter().map(width).max(), Some(logo.width));
            // Nothing is lost but the marks.
            for ((blanks, line), drawn) in rows.iter().zip(logo.art.lines()) {
                let marks = ["{1}", "{2}", "{3}", "{4}"];
                let drawn = marks
                    .iter()
                    .fold(drawn.to_owned(), |d, mark| d.replace(mark, ""));
                assert_eq!(format!("{}{}", " ".repeat(*blanks), plain(line)), drawn);
            }
            let colors: Vec<_> = rows[7].1.iter().map(|span| span.fg).collect();
            assert_eq!(colors, TONES);
        }
    }
}
