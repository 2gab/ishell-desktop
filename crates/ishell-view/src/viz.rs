// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The visualizer, as `viz` says: what the daemon measured, drawn in characters.

use crate::dots::Dots;
use crate::glyphs::Glyphs;
use crate::text::{Line, Look, span};
use crate::theme::Token;

/// The height of a bar that is full.
pub const FULL: u16 = 1000;

/// Fewer than these are not a spectrum, and more than these are not told apart.
const FEWEST: usize = 8;
const MOST: usize = 96;

/// With `blocks`, a bar lower than this isn't there.
const LEAST_BLOCK: u16 = 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Style {
    #[default]
    Bars,
    /// Eight heights, and no space between the bars.
    Blocks,
    /// From the middle, up and down.
    Mirror,
    /// Only a line over the tops.
    Wave,
    Off,
}

impl Style {
    /// From the value in the config. An unknown one is the default.
    pub fn named(name: &str) -> Self {
        match name {
            "blocks" => Self::Blocks,
            "mirror" => Self::Mirror,
            "wave" => Self::Wave,
            "off" => Self::Off,
            _ => Self::Bars,
        }
    }
}

/// How many bars fit in these columns: one for the bar, and one between it and the next.
pub fn count(width: usize) -> usize {
    width.div_ceil(2).clamp(FEWEST, MOST)
}

/// Where the bars are drawn, which decides their colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Pane,
    /// In the home, as on Android: each bar has one color, by how tall it is, and with no music
    /// they are at rest and not gone.
    Home,
    /// Behind the panes, fainter.
    Wallpaper,
    /// Behind the player, almost not there.
    Player,
}

impl Place {
    fn under(self) -> Token {
        match self {
            Self::Pane | Self::Home => Token::Panel,
            Self::Wallpaper | Self::Player => Token::Bg,
        }
    }

    /// The color of a cell of a bar, in a row that is so far up: from 0 to 1.
    fn of(self, height: f64, bar: Option<u16>) -> Token {
        match (self, bar) {
            (Self::Home, Some(bar)) => self.color(f64::from(bar.min(FULL)) / f64::from(FULL)),
            _ => self.color(height),
        }
    }

    /// The color of a row, by how far up it is: from 0 to 1.
    fn color(self, height: f64) -> Token {
        let step = (height * 100.0).round() as u8;
        match self {
            Self::Pane => Token::Level(step),
            Self::Home => match step {
                67.. => Token::Accent2,
                34.. => Token::Accent,
                _ => Token::Deep,
            },
            Self::Wallpaper => Token::FaintLevel(step),
            Self::Player => Token::Ghost,
        }
    }
}

/// The bars in `width` columns and `height` rows. Where there is none, the line is blank and
/// has no background. With no music there are no bars, only the line that they stand on.
pub fn draw(
    bars: &[u16],
    style: Style,
    place: Place,
    width: usize,
    height: usize,
    look: &Look,
) -> Vec<Line> {
    let blank = || vec![vec![span(" ".repeat(width), Token::Fg)]; height];
    if style == Style::Off || width == 0 || height == 0 {
        return blank();
    }
    let is_silent = bars.iter().all(|bar| *bar == 0);
    if is_silent && place != Place::Home {
        return base(style, width, height, look);
    }
    let at_rest = vec![0; count(width)];
    let bars = if bars.is_empty() { &at_rest } else { bars };
    // Without a space between them, or as a line, twice as many fit.
    let is_apart = matches!(style, Style::Bars | Style::Mirror);
    let bars = fit(bars, if is_apart { width.div_ceil(2) } else { width });
    if style == Style::Wave {
        return wave(&bars, place, width, height, look);
    }
    // The bar of each column, if there is one there.
    let gap = usize::from(style != Style::Blocks);
    // The space after the last bar may be out of the screen, unless they are all of the same
    // width with it inside.
    let is_even = width >= bars.len() * 2 && width.is_multiple_of(bars.len());
    let grid = width + if is_even { 0 } else { gap };
    let of = |column: usize| column * bars.len() / grid;
    let columns: Vec<_> = (0..width)
        .map(|column| (gap == 0 || of(column + 1) == of(column)).then(|| bars[of(column)]))
        .collect();
    let cells = if style == Style::Mirror {
        // With an odd number of rows there is none in the middle, and the last is blank.
        mirrored(&columns, height / 2, place, look.glyphs)
    } else {
        let heights = columns.iter().map(|bar| match (style, bar) {
            (_, None) => 0,
            (Style::Blocks, Some(..LEAST_BLOCK)) => usize::from(is_silent),
            // One of eight steps: the characters from `▁` to `█`, as tall as the pane.
            (Style::Blocks, Some(bar)) => {
                let step = (usize::from(*bar) * 7 + 500) / 1000 + 1;
                step * height
            }
            (_, Some(bar)) => eighths(*bar, height).max(1),
        });
        let heights: Vec<_> = heights.collect();
        let row = |row: usize| {
            let from = (height - 1 - row) * 8;
            let up = (from as f64 / 8.0 + 0.5) / height as f64;
            let cell = |top: &usize| look.glyphs.eighths(top.saturating_sub(from));
            let cells = heights.iter().zip(&columns);
            merge(cells.map(|(top, bar)| (cell(top), place.of(up, *bar), None)))
        };
        (0..height).map(row).collect()
    };
    let mut lines: Vec<Line> = cells;
    lines.resize(height, blank().pop().unwrap_or_default());
    lines
}

/// Dots where the bars start: at the bottom or, with `mirror`, in the middle. The same line as
/// the one of `audio` in the monitor.
fn base(style: Style, width: usize, height: usize, look: &Look) -> Vec<Line> {
    let mut dots = Dots::new(width, height, look.glyphs);
    let (columns, rows) = dots.size();
    let above = if style == Style::Mirror && height > 1 {
        height / 2 * Dots::ROWS
    } else {
        rows
    };
    for column in (0..columns).step_by(Dots::COLUMNS) {
        dots.set(column, above - 1);
    }
    let line = |row| dots.line(row, |_| Token::Faint);
    (0..height).map(line).collect()
}

/// How many eighths of a row a bar has.
fn eighths(bar: u16, rows: usize) -> usize {
    (usize::from(bar.min(FULL)) * rows * 8 + 500) / 1000
}

/// No more bars than fit: each has the highest of the ones in its place.
fn fit(bars: &[u16], most: usize) -> Vec<u16> {
    if bars.len() <= most {
        return bars.to_vec();
    }
    let group = |at: usize| {
        let (from, to) = (at * bars.len() / most, (at + 1) * bars.len() / most);
        bars[from..to].iter().copied().max().unwrap_or_default()
    };
    (0..most).map(group).collect()
}

/// `half` rows up and as many down.
fn mirrored(columns: &[Option<u16>], half: usize, place: Place, glyphs: Glyphs) -> Vec<Line> {
    let heights: Vec<_> = columns
        .iter()
        .map(|bar| bar.map_or(0, |bar| eighths(bar, half).max(1)))
        .collect();
    let rows = (0..half).rev().map(|row| (row, true));
    let rows = rows.chain((0..half).map(|row| (row, false)));
    let line = |(row, is_up): (usize, bool)| {
        let up = (row as f64 + 0.5) / half as f64;
        merge(heights.iter().zip(columns).map(|(top, bar)| {
            let color = place.of(up, *bar);
            let filled = top.saturating_sub(row * 8).min(8);
            if is_up || filled == 0 || filled == 8 || glyphs == Glyphs::Ascii {
                return (glyphs.eighths(filled), color, None);
            }
            // There are characters that fill a cell from below, and none from above: this is
            // what is left of the cell, in the color of what is under it.
            (glyphs.eighths(8 - filled), place.under(), Some(color))
        }))
    };
    rows.map(line).collect()
}

/// A line through the top of every bar.
fn wave(bars: &[u16], place: Place, width: usize, height: usize, look: &Look) -> Vec<Line> {
    let mut dots = Dots::new(width, height, look.glyphs);
    let (columns, rows) = dots.size();
    let last = bars.len() - 1;
    let at = |column: usize| {
        // The middle of the bar is where its point is.
        let place = (column as f64 + 0.5) / columns as f64 * bars.len() as f64 - 0.5;
        let place = place.clamp(0.0, last as f64);
        let (from, share) = (place as usize, place.fract());
        let (one, other) = (f64::from(bars[from]), f64::from(bars[(from + 1).min(last)]));
        let bar = (one + (other - one) * share) / f64::from(FULL);
        rows - 1 - (bar.min(1.0) * (rows - 1) as f64).round() as usize
    };
    let mut before = at(0);
    for column in 0..columns {
        let row = at(column);
        // With no hole where it is steep.
        let (from, to) = if before < row {
            (before + 1, row)
        } else {
            (row, before.max(row + 1) - 1)
        };
        for row in from..=to.max(from) {
            dots.set(column, row);
        }
        before = row;
    }
    // Half of the way up is the accent color, faint or not.
    let color = place.color(0.5);
    (0..height).map(|row| dots.line(row, |_| color)).collect()
}

/// Cells with the same colors are one span. A blank one with no background has no color, and
/// goes with the ones beside it: a row of bars is one span, and not one for each.
pub(crate) fn merge<'a>(cells: impl IntoIterator<Item = (&'a str, Token, Option<Token>)>) -> Line {
    let mut line = Line::new();
    // The last span only has blanks: it takes the color of what comes.
    let mut is_blank = false;
    for (text, fg, bg) in cells {
        let blank = text == " " && bg.is_none();
        if let Some(last) = line.last_mut()
            && last.bg == bg
            && (blank || is_blank || last.fg == fg)
        {
            if is_blank && !blank {
                last.fg = fg;
            }
            is_blank &= blank;
            last.text.push_str(text);
        } else {
            let mut cell = span(text, fg);
            cell.bg = bg;
            line.push(cell);
            is_blank = blank;
        }
    }
    line
}

/// The spectrum that the tests and the screenshots have: `staticSpectrum` of ishell-android.
pub fn still(count: usize) -> Vec<u16> {
    let bar = |at: usize| {
        let x = at as f64 / count.saturating_sub(1).max(1) as f64;
        let hill = 0.75 * (std::f64::consts::PI * x.powf(0.8)).sin();
        let bar = 0.15 + hill + 0.08 * (at as f64 * 1.7).sin();
        (bar.clamp(0.06, 1.0) * f64::from(FULL)).round() as u16
    };
    (0..count).map(bar).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::{LOOK, plain};

    fn rows(bars: &[u16], style: Style, width: usize, height: usize, look: &Look) -> Vec<String> {
        let lines = draw(bars, style, Place::Pane, width, height, look);
        lines.iter().map(|line| plain(line)).collect()
    }

    const ASCII: Look = Look {
        glyphs: Glyphs::Ascii,
        ..LOOK
    };

    #[test]
    fn a_bar_has_the_height_of_its_level() {
        let bars = [0, 250, 500, 1000];
        assert_eq!(
            rows(&bars, Style::Bars, 7, 2, &LOOK),
            ["      █", "▁ ▄ █ █"]
        );
        assert_eq!(
            rows(&bars, Style::Bars, 7, 2, &ASCII),
            ["      #", ". : # #"]
        );
        // Wider bars, when there is room.
        assert_eq!(rows(&bars, Style::Bars, 11, 1, &LOOK), ["▁▁ ▂▂ ▄▄ ██"]);
    }

    #[test]
    fn the_blocks_touch_and_have_eight_heights() {
        let bars = [0, 20, 40, 500, 1000];
        assert_eq!(rows(&bars, Style::Blocks, 5, 1, &LOOK), ["  ▁▅█"]);
        let tall = rows(&bars, Style::Blocks, 5, 8, &LOOK).concat();
        assert!(tall.chars().all(|c| c == ' ' || c == '█'), "{tall}");
    }

    #[test]
    fn the_mirror_is_the_same_up_and_down() {
        let lines = draw(&[500, 1000], Style::Mirror, Place::Pane, 3, 4, &LOOK);
        let rows: Vec<_> = lines.iter().map(|line| plain(line)).collect();
        assert_eq!(rows, ["  █", "█ █", "█ █", "  █"]);
        // A quarter of two rows is half of the first one, on both sides.
        let lines = draw(&[250], Style::Mirror, Place::Pane, 1, 4, &LOOK);
        let (up, down) = (&lines[1][0], &lines[2][0]);
        assert_eq!((up.text.as_str(), down.text.as_str()), ("▄", "▄"));
        assert_eq!((down.fg, down.bg), (Token::Panel, Some(up.fg)));
        assert_eq!(
            draw(&[250], Style::Mirror, Place::Pane, 1, 5, &LOOK).len(),
            5
        );
    }

    #[test]
    fn the_wave_has_no_holes() {
        let bars = still(20);
        for look in [LOOK, ASCII] {
            let rows = rows(&bars, Style::Wave, 40, 8, &look);
            for column in 0..40 {
                let mut cells = rows.iter().filter_map(|row| row.chars().nth(column));
                assert!(cells.any(|c| c != ' '), "{column}: {rows:#?}");
            }
        }
    }

    #[test]
    fn with_no_music_there_is_the_line_that_the_bars_stand_on() {
        let (none, dots) = ("     ", "⡀⡀⡀⡀⡀");
        for style in [Style::Bars, Style::Blocks, Style::Wave] {
            assert_eq!(rows(&[], style, 5, 2, &LOOK), [none, dots]);
            assert_eq!(rows(&[0, 0], style, 5, 2, &LOOK), [none, dots]);
        }
        assert_eq!(rows(&[0], Style::Mirror, 5, 2, &LOOK), [dots, none]);
        assert_eq!(rows(&[0], Style::Mirror, 5, 1, &LOOK), [dots]);
        assert_eq!(rows(&[0], Style::Bars, 5, 1, &ASCII), ["....."]);
        assert_eq!(rows(&[900, 900], Style::Off, 5, 2, &LOOK), [none; 2]);
    }

    #[test]
    fn in_the_home_each_bar_has_one_color_and_is_never_gone() {
        let lines = draw(&[200, 500, 1000], Style::Bars, Place::Home, 5, 2, &LOOK);
        let colors: Vec<_> = lines[1].iter().map(|span| span.fg).collect();
        assert_eq!(colors, [Token::Deep, Token::Accent, Token::Accent2]);
        assert_eq!(lines[0].last().unwrap().fg, Token::Accent2);
        for bars in [&[][..], &[0; 8]] {
            for style in [Style::Bars, Style::Blocks, Style::Mirror] {
                let lines = draw(bars, style, Place::Home, 15, 4, &LOOK);
                let text: String = lines.iter().map(|line| plain(line)).collect();
                assert!(text.contains('▁'), "{style:?} {text}");
                assert!(
                    lines
                        .iter()
                        .flatten()
                        .all(|span| span.text.trim().is_empty()
                            || [span.fg, span.bg.unwrap_or(span.fg)].contains(&Token::Deep))
                );
            }
        }
    }

    #[test]
    fn any_size_is_filled_exactly() {
        for style in [Style::Bars, Style::Blocks, Style::Mirror, Style::Wave] {
            for (width, height) in [(1, 1), (2, 3), (43, 7), (188, 4), (300, 2), (9, 0), (0, 4)] {
                for bars in [0, 1, 8, 44, 256] {
                    let rows = rows(&still(bars), style, width, height, &LOOK);
                    assert_eq!(rows.len(), height);
                    let widths = rows.iter().map(|row| row.chars().count());
                    assert!(widths.into_iter().all(|w| w == width), "{style:?} {rows:?}");
                }
            }
        }
    }

    #[test]
    fn there_are_as_many_bars_as_fit() {
        assert_eq!(
            [0, 40, 87, 88, 186, 400].map(count),
            [8, 20, 44, 44, 93, 96]
        );
        // Each one is there, and as wide as the others.
        for width in [40, 87, 186] {
            let row = &rows(&vec![1000; count(width)], Style::Bars, width, 1, &LOOK)[0];
            assert!(row.split_whitespace().all(|bar| bar == "█"), "{row}");
            assert_eq!(row.split_whitespace().count(), count(width), "{row}");
        }
        assert_eq!(fit(&[1, 9, 2, 3, 0, 4], 3), [9, 3, 4]);
    }
}
