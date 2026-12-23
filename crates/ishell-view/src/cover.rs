// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The cover, in big pixels: each cell of the terminal has two, one over the other.
//!
//! Pure on purpose: the picture that stands in for a missing cover is the one of
//! ishell-android, pixel by pixel, and after 1.0 it moves to `ishell-core`.

use ishell_proto::library::Cover;

use crate::text::{Line, Look, Span, span};
use crate::theme::{Rgb, Token};

/// The side of the covers that the daemon sends. One is drawn with a multiple of it, so that
/// its pixels are all of the same size.
pub const SIDE: usize = 16;

/// The side of the one that stands in for a missing cover.
const STAND_IN_SIDE: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    side: usize,
    /// Row by row.
    colors: Vec<Token>,
}

impl Picture {
    /// `None` if it isn't whole.
    pub fn read(cover: &Cover) -> Option<Self> {
        let colors = cover.colors()?.into_iter();
        Some(Self {
            side: cover.side as usize,
            colors: colors.map(|[r, g, b]| Token::Exact(Rgb(r, g, b))).collect(),
        })
    }

    /// For a track without a cover: a mosaic in the colors of the theme, always the same for
    /// the same title.
    pub fn stand_in(title: &str) -> Self {
        let palette = [Token::DeepDark, Token::Deep, Token::Accent, Token::Accent2];
        let mut random = Random::new(java_hash(title));
        let side = STAND_IN_SIDE;
        let mut place = || {
            let row = random.below(side);
            row * side + random.below(side)
        };
        // A few in another color, as in the first mockups.
        let highlights = [place(), place()];
        let color = |at| {
            if highlights.contains(&at) {
                Token::Warn
            } else {
                palette[random.below(palette.len())]
            }
        };
        let colors = (0..side * side).map(color).collect();
        Self { side, colors }
    }

    /// `columns` wide and half as many rows tall, which in a terminal is a square.
    pub fn draw(&self, columns: usize, look: &Look) -> Vec<Line> {
        let color = |x: usize, y: usize| {
            let at = |place: usize| place * self.side / columns;
            self.colors[at(y) * self.side + at(x)]
        };
        let row = |row: usize| {
            let mut line: Line = Vec::new();
            for x in 0..columns {
                let (upper, lower) = (color(x, row * 2), color(x, row * 2 + 1));
                let cell = match look.glyphs.upper_half() {
                    Some(half) => span(half, upper).on(lower),
                    // Only the background: a pixel for each cell.
                    None => span(" ", upper).on(upper),
                };
                match line.last_mut() {
                    Some(last) if same_colors(last, &cell) => last.text += &cell.text,
                    _ => line.push(cell),
                }
            }
            line
        };
        (0..columns / 2).map(row).collect()
    }
}

fn same_colors(one: &Span, other: &Span) -> bool {
    (one.fg, one.bg) == (other.fg, other.bg)
}

/// `String.hashCode()` of Java, which is the seed on Android.
fn java_hash(text: &str) -> i32 {
    let units = text.encode_utf16();
    units.fold(0, |hash: i32, unit| {
        hash.wrapping_mul(31).wrapping_add(unit.into())
    })
}

/// `kotlin.random.Random(seed)`, so that the mosaic is the same as on Android: a xorwow.
struct Random {
    state: [i32; 5],
    addend: i32,
}

impl Random {
    fn new(seed: i32) -> Self {
        let sign = seed >> 31;
        let mut random = Self {
            state: [seed, sign, 0, 0, !seed],
            addend: (seed << 10) ^ (sign as u32 >> 4) as i32,
        };
        for _ in 0..64 {
            random.next();
        }
        random
    }

    fn next(&mut self) -> i32 {
        let shifted = |number: i32, bits: u32| (number as u32 >> bits) as i32;
        let [x, y, z, w, v] = self.state;
        let t = x ^ shifted(x, 2);
        let t = (t ^ (t << 1)) ^ v ^ (v << 4);
        self.state = [y, z, w, v, t];
        self.addend = self.addend.wrapping_add(362_437);
        t.wrapping_add(self.addend)
    }

    /// From 0 to `count - 1`, as `nextInt(count)`. A power of two takes the first bits, and
    /// any other number the remainder, without the last numbers, which would favor some.
    fn below(&mut self, count: usize) -> usize {
        let count = count as i32;
        if (count as u32).is_power_of_two() {
            let bits = count.trailing_zeros();
            // By 32, it would not be shifted at all.
            let first = u64::from(self.next() as u32) >> (32 - bits);
            return first as usize;
        }
        loop {
            let bits = (self.next() as u32 >> 1) as i32;
            let value = bits % count;
            if (bits - value).checked_add(count - 1).is_some() {
                return value as usize;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glyphs::Glyphs;
    use crate::text::tests::{LOOK, plain};

    /// What Kotlin 2.4 answers for the same titles: `w` is the highlight, and the numbers are
    /// the places in the palette.
    #[test]
    fn the_stand_in_is_the_one_of_android() {
        for (title, first, last) in [
            ("Farol Aceso", "032013223311", "232322333113"),
            ("", "200013002021", "300001301103"),
            ("Maré Baixa", "321123011033", "220311223232"),
        ] {
            let picture = Picture::stand_in(title);
            let letters: String = picture
                .colors
                .iter()
                .map(|color| match color {
                    Token::DeepDark => '0',
                    Token::Deep => '1',
                    Token::Accent => '2',
                    Token::Accent2 => '3',
                    Token::Warn => 'w',
                    other => panic!("{other:?}"),
                })
                .collect();
            assert_eq!(letters.len(), 144);
            assert_eq!((&letters[..12], &letters[132..]), (first, last), "{title}");
        }
        let highlights = |title: &str| {
            let colors = Picture::stand_in(title).colors;
            let places = colors.iter().zip(0..).filter(|(c, _)| **c == Token::Warn);
            places.map(|(_, at)| (at / 12, at % 12)).collect::<Vec<_>>()
        };
        assert_eq!(highlights("Farol Aceso"), [(6, 7), (10, 0)]);
        assert_eq!(highlights("Maré Baixa"), [(7, 0), (9, 2)]);
    }

    #[test]
    fn a_cell_has_two_pixels() {
        let [a, b, c, d] = [[1; 3], [2; 3], [3; 3], [4; 3]];
        let cover = Cover::new(2, [a, b, c, d].into_iter());
        let picture = Picture::read(&cover).unwrap();
        let exact = |[r, g, b]: [u8; 3]| Token::Exact(Rgb(r, g, b));
        let lines = picture.draw(2, &LOOK);
        assert_eq!(lines.len(), 1);
        let colors: Vec<_> = lines[0].iter().map(|cell| (cell.fg, cell.bg)).collect();
        let expected = [(exact(a), Some(exact(c))), (exact(b), Some(exact(d)))];
        assert_eq!(colors, expected);
        assert_eq!(plain(&lines[0]), "▀▀");

        // Twice the size, every pixel is a square of the same color.
        let lines = picture.draw(4, &LOOK);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].len(), 2);
        assert_eq!(lines[0][0], span("▀▀", exact(a)).on(exact(a)));

        let ascii = Look {
            glyphs: Glyphs::Ascii,
            ..LOOK
        };
        let lines = picture.draw(4, &ascii);
        assert_eq!(plain(&lines[1]), "    ");
        assert_eq!(lines[1][1].bg, Some(exact(d)));
    }

    #[test]
    fn a_cover_that_is_not_whole_is_not_drawn() {
        let cover = Cover {
            side: 16,
            pixels: "0a0f14".to_owned(),
        };
        assert_eq!(Picture::read(&cover), None);
    }
}
