// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Lines of text with theme tokens, and how they fit in a width.

use crate::glyphs::Glyphs;
use crate::theme::{Theme, Token};

/// A stretch of text with one style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub fg: Token,
    /// Without it, whatever is under the text.
    pub bg: Option<Token>,
    pub bold: bool,
    pub italic: bool,
    /// Whose colors these are, when not of the current theme: the samples of the picker.
    pub theme: Option<&'static Theme>,
}

pub type Line = Vec<Span>;

/// Text may come from tags and from other clients: an escape sequence must not reach the
/// terminal, nor a line break split the line.
pub fn span(text: impl AsRef<str>, fg: Token) -> Span {
    let text = text.as_ref().chars();
    Span {
        text: text
            .map(|c| if c.is_control() { '\u{fffd}' } else { c })
            .collect(),
        fg,
        bg: None,
        bold: false,
        italic: false,
        theme: None,
    }
}

impl Span {
    #[must_use]
    pub fn on(mut self, bg: Token) -> Self {
        self.bg = Some(bg);
        self
    }

    #[must_use]
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    #[must_use]
    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }
}

/// A line and where it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub x: usize,
    pub y: usize,
    pub line: Line,
}

/// A cell in most terminals: two pixels of a cover, one over the other, are a square each.
pub const CELL: f64 = 2.0;

/// What depends on the terminal and not on the content.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub glyphs: Glyphs,
    /// How many times a cell is as tall as it is wide: `CELL`, but for a terminal with pictures,
    /// where a cover has to be as wide as its cells.
    pub cell: f64,
    /// How many columns a text takes. Each interface measures as it draws, and they don't
    /// all use the same version of the Unicode tables.
    pub measure: fn(&str) -> usize,
}

impl Look {
    pub fn width(&self, line: &[Span]) -> usize {
        line.iter().map(|span| (self.measure)(&span.text)).sum()
    }

    /// The text, or the start of it and an ellipsis.
    pub fn fit(&self, text: &str, width: usize) -> String {
        if (self.measure)(text) <= width {
            return text.to_owned();
        }
        let ellipsis = self.glyphs.ellipsis();
        let Some(room) = width.checked_sub((self.measure)(ellipsis)) else {
            return String::new();
        };
        format!("{}{ellipsis}", self.start(text, room).trim_end())
    }

    /// As much of the start of the text as fits.
    fn start<'a>(&self, text: &'a str, width: usize) -> &'a str {
        let ends = text.char_indices().map(|(at, c)| at + c.len_utf8());
        ends.take_while(|end| (self.measure)(&text[..*end]) <= width)
            .last()
            .map_or("", |end| &text[..end])
    }

    /// The text in as many rows as it needs, broken at the spaces, and a word that is too long
    /// anywhere. One without text has one row.
    pub fn wrap(&self, text: &str, width: usize) -> Vec<String> {
        let mut rows = vec![String::new()];
        for mut word in text.split_whitespace() {
            let row = rows.last_mut().expect("there is always one");
            let space = usize::from(!row.is_empty());
            if (self.measure)(row) + space + (self.measure)(word) <= width {
                row.push_str(&" "[..space]);
                row.push_str(word);
                continue;
            }
            while (self.measure)(word) > width {
                let start = self.start(word, width);
                if start.is_empty() {
                    // Not even one character fits.
                    return rows;
                }
                rows.push(start.to_owned());
                word = &word[start.len()..];
            }
            rows.push(word.to_owned());
        }
        rows.retain(|row| !row.is_empty());
        if rows.is_empty() {
            rows.push(String::new());
        }
        rows
    }

    /// The text, or an ellipsis and the end of it: for a path.
    pub fn tail(&self, text: &str, width: usize) -> String {
        if (self.measure)(text) <= width {
            return text.to_owned();
        }
        let ellipsis = self.glyphs.ellipsis();
        let Some(room) = width.checked_sub((self.measure)(ellipsis)) else {
            return String::new();
        };
        format!("{ellipsis}{}", self.end(text, room))
    }

    /// As much of the end of the text as fits.
    pub fn end<'a>(&self, text: &'a str, width: usize) -> &'a str {
        text.char_indices()
            .map(|(at, _)| &text[at..])
            .find(|rest| (self.measure)(rest) <= width)
            .unwrap_or("")
    }

    /// The line in exactly `width` columns, with `bg` under what has none. What doesn't
    /// fit is cut with an ellipsis.
    pub fn fill(&self, line: Line, width: usize, bg: Token) -> Line {
        let mut room = width;
        let mut filled = Line::new();
        for mut span in line {
            let wanted = (self.measure)(&span.text);
            if wanted > room {
                span.text = self.fit(&span.text, room);
            }
            room -= (self.measure)(&span.text);
            span.bg.get_or_insert(bg);
            filled.push(span);
            if wanted > room && room == 0 {
                break;
            }
        }
        if room > 0 {
            filled.push(span(" ".repeat(room), Token::Fg).on(bg));
        }
        filled
    }

    /// `left` and `right` at the two ends of `width` columns, or nothing if they don't fit
    /// with at least `gap` columns between them.
    pub fn ends(&self, left: &[Span], right: &[Span], width: usize, gap: usize) -> Option<Line> {
        let taken = self.width(left) + self.width(right);
        let room = width.checked_sub(taken).filter(|room| *room >= gap)?;
        let blank = span(" ".repeat(room), Token::Fg);
        Some([left, &[blank], right].concat())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Every character takes one column, except the emoji and the ideograms used here.
    pub(crate) fn measure(text: &str) -> usize {
        text.chars()
            .map(|c| {
                if c >= '\u{1f000}' || ('一'..='鿿').contains(&c) {
                    2
                } else {
                    1
                }
            })
            .sum()
    }

    pub(crate) const LOOK: Look = Look {
        cell: CELL,
        glyphs: Glyphs::Unicode,
        measure,
    };

    pub(crate) fn plain(line: &[Span]) -> String {
        line.iter().map(|span| span.text.as_str()).collect()
    }

    /// The first and the last cell are the border, with no background, and everything
    /// between them has one.
    pub(crate) fn assert_inside(row: &[Span]) {
        let [left, inside @ .., right] = row else {
            panic!("{row:?}");
        };
        for border in [left, right] {
            assert_eq!((border.bg, measure(&border.text)), (None, 1), "{row:?}");
        }
        assert!(inside.iter().all(|span| span.bg.is_some()), "{row:?}");
    }

    #[test]
    fn a_text_that_does_not_fit_ends_in_an_ellipsis() {
        assert_eq!(LOOK.fit("Farol Aceso", 11), "Farol Aceso");
        assert_eq!(LOOK.fit("Farol Aceso", 10), "Farol Ace…");
        assert_eq!(LOOK.fit("Farol Aceso", 7), "Farol…");
        assert_eq!(LOOK.fit("灯台の光", 4), "灯…");
        assert_eq!(LOOK.fit("Farol", 0), "");
        assert_eq!(LOOK.end("Farol Aceso", 5), "Aceso");
    }

    #[test]
    fn a_text_breaks_at_the_spaces() {
        assert_eq!(
            LOOK.wrap("a maré  sobe devagar", 7),
            ["a maré", "sobe", "devagar"]
        );
        assert_eq!(
            LOOK.wrap("sim, inacreditável", 6),
            ["sim,", "inacre", "ditáve", "l"]
        );
        assert_eq!(LOOK.wrap("灯台 a", 4), ["灯台", "a"]);
        assert_eq!(LOOK.wrap(" ", 4), [""]);
        assert_eq!(LOOK.wrap("灯", 1), [""]);
        assert_eq!(LOOK.wrap("a", 0), [""]);
    }

    #[test]
    fn a_filled_line_has_the_whole_width() {
        let line = || vec![span("灯台", Token::Fg), span("abc", Token::Dim)];
        for width in 0..12 {
            let filled = LOOK.fill(line(), width, Token::Panel);
            assert_eq!(LOOK.width(&filled), width, "{filled:?}");
            assert!(filled.iter().all(|span| span.bg == Some(Token::Panel)));
        }
        assert_eq!(plain(&LOOK.fill(line(), 6, Token::Panel)), "灯台a…");
    }

    #[test]
    fn no_control_character_gets_through() {
        assert_eq!(span("a\u{1b}[2J\n", Token::Fg).text, "a\u{fffd}[2J\u{fffd}");
    }
}
