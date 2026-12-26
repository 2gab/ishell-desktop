// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is behind the panes: nothing, the bars of the visualizer or the mountains.

use ishell_proto::config::in_place_of_image;

use crate::glyphs::Glyphs;
use crate::home::Area;
use crate::text::{Line, Look, Placed, span};
use crate::theme::Token;
use crate::viz::{self, Place, Style, merge};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Wallpaper {
    #[default]
    None,
    Cava,
    Mountains,
}

impl Wallpaper {
    /// From the value of `wallpaper` or `player_wallpaper`. What this version doesn't draw is the
    /// same as nothing, except `image`.
    pub fn of(key: &str, value: &str) -> Self {
        let drawn = match value {
            "image" => in_place_of_image(key),
            value => value,
        };
        match drawn {
            "cava" => Self::Cava,
            "mountains" => Self::Mountains,
            _ => Self::None,
        }
    }

    /// Without the visualizer there are no bars, and the mountains take their place.
    #[must_use]
    pub fn with(self, style: Style) -> Self {
        if self == Self::Cava && style == Style::Off {
            Self::Mountains
        } else {
            self
        }
    }
}

/// The bars, as tall as the area.
pub fn cava(bars: &[u16], style: Style, place: Place, area: Area, look: &Look) -> Vec<Placed> {
    let lines = viz::draw(bars, style, place, area.width, area.height, look);
    placed(lines, area)
}

/// The background of the theme, over what is there.
pub fn nothing(area: Area) -> Vec<Placed> {
    let line = vec![span(" ".repeat(area.width), Token::Fg).on(Token::Bg)];
    placed(vec![line; area.height], area)
}

fn placed(lines: Vec<Line>, area: Area) -> Vec<Placed> {
    let lines = lines.into_iter().zip(area.y..);
    lines
        .map(|(line, y)| Placed { x: area.x, y, line })
        .collect()
}

/// The board of ishell-android that the mountains were drawn on.
const WIDTH: usize = 390;
const HEIGHT: usize = 844;

/// Where each step starts, and how far its top is from the top of the board. Every layer goes
/// down to the bottom.
const FAR: [(usize, usize); 13] = [
    (0, 560),
    (30, 540),
    (60, 520),
    (90, 500),
    (120, 520),
    (150, 480),
    (180, 460),
    (210, 490),
    (240, 470),
    (270, 440),
    (300, 470),
    (330, 500),
    (360, 520),
];
const MIDDLE: [(usize, usize); 10] = [
    (0, 640),
    (40, 610),
    (80, 590),
    (110, 620),
    (150, 600),
    (190, 570),
    (220, 600),
    (260, 580),
    (300, 610),
    (340, 590),
];
const NEAR: [(usize, usize); 7] = [
    (0, 720),
    (50, 700),
    (100, 690),
    (160, 710),
    (210, 680),
    (270, 700),
    (330, 690),
];
const STARS: [(usize, usize); 6] = [
    (38, 60),
    (120, 140),
    (300, 90),
    (350, 300),
    (70, 420),
    (250, 380),
];

/// Three layers of steps and a few stars, with the proportions of the board.
pub fn mountains(area: Area, look: &Look) -> Vec<Placed> {
    let Area { width, height, .. } = area;
    // ASCII only has whole cells.
    let parts = if look.glyphs == Glyphs::Ascii { 1 } else { 8 };
    let top = |layer: &[(usize, usize)], column: usize| {
        let x = (column * 2 + 1) * WIDTH / (width * 2);
        let step = layer.iter().take_while(|(from, _)| *from <= x).last();
        let up = HEIGHT - step.map_or(HEIGHT, |(_, top)| *top);
        (up * height * parts + HEIGHT / 2) / HEIGHT
    };
    let tops: Vec<_> = (0..width)
        .map(|column| [&NEAR[..], &MIDDLE, &FAR].map(|layer| top(layer, column)))
        .collect();
    let tone = |tops: &[usize; 3], up: usize| {
        let tones = [Token::Near, Token::Middle, Token::Far];
        let mut layers = tops.iter().zip(tones);
        layers.find(|(top, _)| up < **top).map(|(_, tone)| tone)
    };
    let line = |row: usize| {
        let from = (height - 1 - row) * parts;
        merge(tops.iter().map(|tops| {
            let (low, high) = (tone(tops, from), tone(tops, from + parts - 1));
            match low {
                Some(low) if Some(low) != high => {
                    // As much of the cell as the layer in front takes.
                    let filled = (0..parts).take_while(|up| tone(tops, from + up) == Some(low));
                    (look.glyphs.eighths(filled.count()), low, high)
                }
                _ => (" ", Token::Fg, low),
            }
        }))
    };
    let mut lines = placed((0..height).map(line).collect(), area);
    lines.extend(
        STARS
            .iter()
            .filter(|_| width > 0 && height > 0)
            .map(|(x, y)| Placed {
                x: area.x + x * width / WIDTH,
                y: area.y + y * height / HEIGHT,
                line: vec![span(look.glyphs.star(), Token::Star)],
            }),
    );
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::{LOOK, plain};

    fn area(width: usize, height: usize) -> Area {
        Area {
            x: 0,
            y: 2,
            width,
            height,
        }
    }

    #[test]
    fn the_mountains_have_the_shape_of_the_board() {
        // One column for every ten of the board, and a row for every 844/40.
        let lines = mountains(area(39, 40), &LOOK);
        let (rows, stars) = lines.split_at(40);
        let bg = |row: usize, column: usize| {
            let mut left = column;
            let mut spans = rows[row].line.iter();
            let found = spans.find(|span| {
                let width = span.text.chars().count();
                let here = left < width;
                left = left.saturating_sub(width);
                here
            });
            found.unwrap().bg
        };
        // Far, middle and near, down the column of the highest step, at 270.
        assert_eq!(bg(19, 28), None);
        assert_eq!(bg(23, 28), Some(Token::Far));
        assert_eq!(bg(30, 28), Some(Token::Middle));
        assert_eq!(bg(39, 28), Some(Token::Near));
        assert_eq!((stars.len(), stars[0].x, stars[0].y), (6, 3, 2 + 2));
        for row in rows {
            assert_eq!(LOOK.width(&row.line), 39);
        }
    }

    #[test]
    fn a_step_ends_in_the_middle_of_a_cell_but_not_in_ascii() {
        let text = |glyphs| {
            let look = Look { glyphs, ..LOOK };
            let lines = mountains(area(80, 20), &look);
            lines[..20]
                .iter()
                .map(|l| plain(&l.line))
                .collect::<String>()
        };
        assert!(
            text(Glyphs::Unicode)
                .chars()
                .any(|c| ('▁'..='▇').contains(&c))
        );
        assert!(text(Glyphs::Ascii).trim().is_empty());
    }

    #[test]
    fn an_image_is_not_an_empty_screen() {
        for (key, drawn) in [
            ("wallpaper", Wallpaper::Mountains),
            ("player_wallpaper", Wallpaper::Cava),
        ] {
            assert_eq!(Wallpaper::of(key, "image"), drawn);
        }
    }

    #[test]
    fn without_the_visualizer_the_bars_give_way() {
        let style = Style::Off;
        assert_eq!(Wallpaper::Cava.with(style), Wallpaper::Mountains);
        assert_eq!(Wallpaper::None.with(style), Wallpaper::None);
        assert_eq!(Wallpaper::Cava.with(Style::Wave), Wallpaper::Cava);
        assert_eq!(Wallpaper::of("wallpaper", "system"), Wallpaper::None);
        for size in [area(0, 0), area(0, 5), area(1, 1)] {
            let _ = mountains(size, &LOOK);
        }
    }
}
