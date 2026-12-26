// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The cover, in big pixels: each cell of the terminal has two, one over the other.
//!
//! Pure on purpose: the picture that stands in for a missing cover is the one of
//! ishell-android, pixel by pixel, and after 1.0 it moves to `ishell-core`.

use ishell_proto::library::Cover;

use crate::text::{Line, Look, span};
use crate::theme::{Rgb, Token};

/// The side of a cover for who draws it with characters: at most a pixel for each column.
pub const SIDE: u32 = 64;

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

    /// How many pixels each side has.
    pub fn side(&self) -> usize {
        self.side
    }

    /// The same picture with another side. A smaller one has the mean of what each pixel covers,
    /// but for the colors of a theme, which are not mixed.
    #[must_use]
    pub fn scaled(&self, side: usize) -> Self {
        Self {
            side,
            colors: self.sized(side, side),
        }
    }

    /// Its pixels, row by row, in another width and height.
    fn sized(&self, width: usize, height: usize) -> Vec<Token> {
        let across = |place: usize| place * self.side / width;
        let down = |place: usize| place * self.side / height;
        let color = |x: usize, y: usize| {
            let first = self.colors[down(y) * self.side + across(x)];
            let rows = down(y)..down(y + 1).max(down(y) + 1);
            let pixels = rows.flat_map(|row| {
                let from = row * self.side;
                &self.colors[from + across(x)..from + across(x + 1).max(across(x) + 1)]
            });
            let exact = |token: &Token| match token {
                Token::Exact(color) => Some(*color),
                _ => None,
            };
            let pixels: Option<Vec<_>> = pixels.map(exact).collect();
            pixels.map_or(first, |pixels| Token::Exact(mean(&pixels)))
        };
        let places = 0..width * height;
        places
            .map(|place| color(place % width, place / width))
            .collect()
    }

    /// With another side, and one of its own pixels in the place of each: for a cover so small that
    /// a mean would be a blur.
    #[must_use]
    pub fn picked(&self, side: usize) -> Self {
        let at = |place: usize| place * self.side / side;
        let color = |place: usize| self.colors[at(place / side) * self.side + at(place % side)];
        Self {
            side,
            colors: (0..side * side).map(color).collect(),
        }
    }

    /// At most `count` colors that stand for all of it, from the darkest. The ones of a theme are
    /// the ones it has, the most common first.
    pub fn palette(&self, count: usize) -> Vec<Token> {
        const ENOUGH: usize = 16;
        let small = if self.side > ENOUGH {
            &self.scaled(ENOUGH)
        } else {
            self
        };
        let mut distinct: Vec<(Token, usize)> = Vec::new();
        for color in &small.colors {
            match distinct.iter_mut().find(|(known, _)| known == color) {
                Some((_, times)) => *times += 1,
                None => distinct.push((*color, 1)),
            }
        }
        let exact = small.colors.iter().filter_map(|color| match color {
            Token::Exact(color) => Some(*color),
            _ => None,
        });
        let exact: Vec<_> = exact.collect();
        if exact.is_empty() {
            distinct.sort_by_key(|(_, times)| std::cmp::Reverse(*times));
            distinct.truncate(count);
            return distinct.into_iter().map(|(color, _)| color).collect();
        }
        // The group with the widest range of a channel is cut in two, until there are enough.
        let mut groups = vec![exact];
        while groups.len() < count {
            let ranges = groups.iter().map(|group| widest(group));
            let Some((at, (channel, range))) = ranges
                .enumerate()
                .max_by_key(|(at, (_, range))| (*range, std::cmp::Reverse(*at)))
            else {
                break;
            };
            if range == 0 {
                break;
            }
            let mut group = groups.swap_remove(at);
            group.sort_by_key(|color| channels(*color)[channel]);
            // Never between two that are the same.
            let value = |at: usize| channels(group[at])[channel];
            let middle = group.len() / 2;
            let is_cut = |at: &usize| value(*at - 1) != value(*at);
            let cuts = (1..group.len()).filter(is_cut);
            let cut = cuts.min_by_key(|at| at.abs_diff(middle)).unwrap_or(middle);
            let rest = group.split_off(cut);
            groups.extend([group, rest]);
        }
        let mut colors: Vec<_> = groups.iter().map(|group| mean(group)).collect();
        colors.sort_by(|one, other| one.luminance().total_cmp(&other.luminance()));
        colors.into_iter().map(Token::Exact).collect()
    }

    /// `columns` wide and half as many rows tall, which in a terminal is a square.
    pub fn draw(&self, columns: usize, look: &Look) -> Vec<Line> {
        self.draw_in(columns, columns / 2, look)
    }

    /// In these columns and rows, for a cell that is not twice as tall as it is wide.
    pub fn draw_in(&self, columns: usize, rows: usize, look: &Look) -> Vec<Line> {
        let colors = self.sized(columns, rows * 2);
        let color = |x: usize, y: usize| colors[y * columns + x];
        let row = |row: usize| {
            let mut line: Line = Vec::new();
            for x in 0..columns {
                let (upper, lower) = (color(x, row * 2), color(x, row * 2 + 1));
                // In ASCII there is only the background: a pixel for each cell.
                let (text, fg, bg) = match look.glyphs.upper_half() {
                    Some(half) => (half, upper, lower),
                    None => (" ", upper, upper),
                };
                match line.last_mut() {
                    Some(last) if (last.fg, last.bg) == (fg, Some(bg)) => last.text += text,
                    _ => line.push(span(text, fg).on(bg)),
                }
            }
            line
        };
        (0..rows).map(row).collect()
    }
}

fn channels(Rgb(red, green, blue): Rgb) -> [u8; 3] {
    [red, green, blue]
}

fn mean(colors: &[Rgb]) -> Rgb {
    let count = colors.len().max(1);
    let of = |channel: usize| {
        let sum: usize = colors
            .iter()
            .map(|c| usize::from(channels(*c)[channel]))
            .sum();
        ((sum + count / 2) / count) as u8
    };
    Rgb(of(0), of(1), of(2))
}

/// The channel that changes the most among these, and how much.
fn widest(colors: &[Rgb]) -> (usize, u8) {
    let range = |channel: usize| {
        let values = || colors.iter().map(|color| channels(*color)[channel]);
        let range = values().max().unwrap_or(0) - values().min().unwrap_or(0);
        (channel, range)
    };
    let ranges = (0..3).map(range);
    ranges.max_by_key(|(_, range)| *range).unwrap_or((0, 0))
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

        // A cell that is not as tall has more columns than that for the same rows, or fewer.
        let lines = picture.draw_in(3, 2, &LOOK);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|line| LOOK.width(line) == 3));

        let ascii = Look {
            glyphs: Glyphs::Ascii,
            ..LOOK
        };
        let lines = picture.draw(4, &ascii);
        assert_eq!(plain(&lines[1]), "    ");
        assert_eq!(lines[1][1].bg, Some(exact(d)));
    }

    #[test]
    fn a_smaller_one_has_the_mean_of_its_pixels() {
        let gray = |level: u8| [level; 3];
        let cover = Cover::new(4, (0..16).map(|at| gray(if at % 4 < 2 { 10 } else { 40 })));
        let picture = Picture::read(&cover).unwrap();
        let exact = |level| Token::Exact(Rgb(level, level, level));
        assert_eq!(picture.scaled(2).colors, [10, 40, 10, 40].map(exact));
        assert_eq!(picture.scaled(1).colors, [exact(25)]);
        assert_eq!(picture.scaled(4), picture);
        // No color of a theme is made up.
        let stand_in = Picture::stand_in("Farol Aceso");
        let small = stand_in.scaled(5);
        assert!(small.colors.iter().all(|c| stand_in.colors.contains(c)));
    }

    #[test]
    fn the_palette_has_the_colors_that_are_there() {
        let (black, red, white) = ([0; 3], [200, 0, 0], [255; 3]);
        let color = |at: usize| match at {
            0 => white,
            1..=40 => red,
            _ => black,
        };
        let cover = Cover::new(16, (0..256).map(color));
        let palette = Picture::read(&cover).unwrap().palette(8);
        let exact = |[r, g, b]: [u8; 3]| Token::Exact(Rgb(r, g, b));
        // However few pixels have it, and no more than there are.
        assert_eq!(palette, [black, red, white].map(exact));
        let ramp = Cover::new(64, (0..4096).map(|at| [(at / 16) as u8, 90, 30]));
        let palette = Picture::read(&ramp).unwrap().palette(8);
        assert_eq!(palette.len(), 8);
        assert_eq!(Picture::stand_in("Farol Aceso").palette(8).len(), 5);
        assert_eq!(Picture::stand_in("Farol Aceso").palette(2).len(), 2);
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
