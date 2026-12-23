// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawings finer than a cell: with braille, each has 2×4 dots.

use crate::glyphs::Glyphs;
use crate::text::Line;
use crate::theme::Token;
use crate::viz::merge;

/// A grid of dots, all off at first.
pub struct Dots {
    glyphs: Glyphs,
    /// In cells.
    width: usize,
    /// One bit for each dot, as in the braille characters.
    cells: Vec<u8>,
}

/// The bit of each dot, by row and column.
const BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

impl Dots {
    pub const COLUMNS: usize = 2;
    pub const ROWS: usize = 4;

    pub fn new(width: usize, height: usize, glyphs: Glyphs) -> Self {
        Self {
            glyphs,
            width,
            cells: vec![0; width * height],
        }
    }

    /// How many columns and rows of dots there are.
    pub fn size(&self) -> (usize, usize) {
        let height = self.cells.len().checked_div(self.width).unwrap_or(0);
        (self.width * Self::COLUMNS, height * Self::ROWS)
    }

    /// Turns on a dot, from the top left. Out of the grid there is none.
    pub fn set(&mut self, column: usize, row: usize) {
        let (columns, rows) = self.size();
        if column < columns && row < rows {
            let cell = row / Self::ROWS * self.width + column / Self::COLUMNS;
            self.cells[cell] |= BITS[row % Self::ROWS][column % Self::COLUMNS];
        }
    }

    /// A row of cells, each with the color that `color` says for its column.
    pub fn line(&self, row: usize, color: impl Fn(usize) -> Token) -> Line {
        let cells = &self.cells[row * self.width..(row + 1) * self.width];
        let texts: Vec<_> = cells.iter().map(|dots| self.glyphs.dots(*dots)).collect();
        let cells = texts.iter().enumerate();
        merge(cells.map(|(column, text)| (text.as_str(), color(column), None)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::plain;

    #[test]
    fn each_dot_has_its_place() {
        let mut dots = Dots::new(2, 1, Glyphs::Unicode);
        assert_eq!(dots.size(), (4, 4));
        for (column, row) in [(0, 0), (1, 3), (2, 1), (9, 9)] {
            dots.set(column, row);
        }
        assert_eq!(plain(&dots.line(0, |_| Token::Fg)), "⢁⠂");
        let nothing = Dots::new(2, 1, Glyphs::Unicode);
        assert_eq!(plain(&nothing.line(0, |_| Token::Fg)), "  ");
        assert_eq!(Dots::new(0, 3, Glyphs::Ascii).size(), (0, 0));
    }

    #[test]
    fn in_ascii_a_cell_says_how_full_it_is() {
        let mut dots = Dots::new(3, 1, Glyphs::Ascii);
        dots.set(0, 3);
        for row in 0..4 {
            dots.set(2, row);
            dots.set(3, row);
            dots.set(4, row);
        }
        assert_eq!(plain(&dots.line(0, |_| Token::Fg)), ".#:");
    }
}
