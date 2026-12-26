// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The cover as the picture that it is, in a terminal that has the graphics protocol of kitty:
//! <https://sw.kovidgoyal.net/kitty/graphics-protocol/>.
//!
//! The picture is sent once. What is on the screen are placeholders: characters that say which
//! picture it is, by their color, and which part of it, by the marks over them. They are cells
//! like any other, so the picture goes away with what is drawn over it.

use std::fmt::Write as _;
use std::io::{self, Write};

use ishell_proto::library::Cover;
use ishell_view::home::Area;
use ishell_view::text::CELL;
use ratatui::backend::WindowSize;
use ratatui::buffer::Buffer;
use ratatui::layout::Position;
use ratatui::style::{Color, Modifier};

/// A cover has one of the two, in turns: the new one needs other cells than the one before.
const IDS: [u32; 2] = [0x69_73_68, 0x69_73_69];

/// The most that goes in each piece of the picture.
const PIECE: usize = 4096;

const PLACEHOLDER: char = '\u{10EEEE}';

/// The marks for each number, in the order of the protocol. The first is a row, and the second a
/// column.
const MARKS: [char; 64] = [
    '\u{0305}', '\u{030D}', '\u{030E}', '\u{0310}', '\u{0312}', '\u{033D}', '\u{033E}', '\u{033F}',
    '\u{0346}', '\u{034A}', '\u{034B}', '\u{034C}', '\u{0350}', '\u{0351}', '\u{0352}', '\u{0357}',
    '\u{035B}', '\u{0363}', '\u{0364}', '\u{0365}', '\u{0366}', '\u{0367}', '\u{0368}', '\u{0369}',
    '\u{036A}', '\u{036B}', '\u{036C}', '\u{036D}', '\u{036E}', '\u{036F}', '\u{0483}', '\u{0484}',
    '\u{0485}', '\u{0486}', '\u{0487}', '\u{0592}', '\u{0593}', '\u{0594}', '\u{0595}', '\u{0597}',
    '\u{0598}', '\u{0599}', '\u{059C}', '\u{059D}', '\u{059E}', '\u{059F}', '\u{05A0}', '\u{05A1}',
    '\u{05A8}', '\u{05A9}', '\u{05AB}', '\u{05AC}', '\u{05AF}', '\u{05C4}', '\u{0610}', '\u{0611}',
    '\u{0612}', '\u{0613}', '\u{0614}', '\u{0615}', '\u{0616}', '\u{0617}', '\u{0657}', '\u{0658}',
];

/// Only by its name: inside tmux, as in any other, the cover is made of characters.
pub fn is_here(term: Option<&str>) -> bool {
    term == Some("xterm-kitty")
}

/// How many times a cell is as tall as it is wide. The size of the window doesn't have to be known.
pub fn cell(window: Option<WindowSize>) -> f64 {
    let sizes = window.map(|window| (window.columns_rows, window.pixels));
    let cell = sizes.map(|(cells, pixels)| {
        let width = f64::from(pixels.width) / f64::from(cells.width);
        f64::from(pixels.height) / f64::from(cells.height) / width
    });
    // Neither a window of no pixels nor a font that nobody has.
    cell.filter(|cell| (1.0..=4.0).contains(cell))
        .unwrap_or(CELL)
}

/// What the terminal has of the cover.
#[derive(Debug, Default)]
pub struct Kitty {
    /// The number of the cover that was sent, and the columns and rows it has.
    sent: Option<(u64, [usize; 2])>,
    turn: usize,
}

impl Kitty {
    /// Sends the cover, if it is another, and says how large it is. Each cover has its number.
    /// Goes before the cells.
    pub fn send(
        &mut self,
        out: &mut impl Write,
        number: u64,
        cover: &Cover,
        area: Area,
    ) -> io::Result<()> {
        let size = [area.width, area.height];
        let [columns, rows] = size;
        if self.sent == Some((number, size)) {
            return Ok(());
        }
        if self.sent.is_some_and(|(sent, _)| sent == number) {
            let id = self.id();
            write!(
                out,
                "\x1b_Ga=p,U=1,q=2,i={id},p=1,c={columns},r={rows}\x1b\\"
            )?;
        } else if let Some(pixels) = cover.colors() {
            let old = self.sent.map(|_| self.id());
            self.turn += 1;
            let (id, side) = (self.id(), cover.side);
            let bytes: Vec<u8> = pixels.into_iter().flatten().collect();
            let text = base64(&bytes);
            let pieces = text.as_bytes().chunks(PIECE);
            let last = pieces.len().saturating_sub(1);
            for (at, piece) in pieces.enumerate() {
                let more = u8::from(at < last);
                out.write_all(b"\x1b_G")?;
                if at == 0 {
                    write!(
                        out,
                        "a=T,U=1,q=2,f=24,s={side},v={side},i={id},p=1,c={columns},r={rows},"
                    )?;
                }
                write!(out, "m={more};")?;
                out.write_all(piece)?;
                out.write_all(b"\x1b\\")?;
            }
            if let Some(old) = old {
                forget(out, old)?;
            }
        } else {
            return Ok(());
        }
        self.sent = Some((number, size));
        Ok(())
    }

    /// Puts the placeholders where the cover is, in the place of the one made of characters. The
    /// picture is square, and `bg` is what is beside it where two cells are not.
    pub fn place(&self, buffer: &mut Buffer, area: Area, bg: Color) {
        let fits = area.width <= MARKS.len() && area.height <= MARKS.len();
        if self.sent.map(|(_, size)| size) != Some([area.width, area.height]) || !fits {
            return;
        }
        let [_, red, green, blue] = self.id().to_be_bytes();
        for (row, up) in MARKS.iter().enumerate().take(area.height) {
            for (column, left) in MARKS.iter().enumerate().take(area.width) {
                let (x, y) = ((area.x + column) as u16, (area.y + row) as u16);
                if let Some(cell) = buffer.cell_mut(Position { x, y }) {
                    cell.set_symbol(&String::from_iter([PLACEHOLDER, *up, *left]));
                    cell.fg = Color::Rgb(red, green, blue);
                    cell.bg = bg;
                    cell.modifier = Modifier::empty();
                }
            }
        }
    }

    fn id(&self) -> u32 {
        IDS[self.turn % IDS.len()]
    }
}

/// The terminal doesn't need the pictures anymore.
pub fn leave(out: &mut impl Write) -> io::Result<()> {
    IDS.into_iter().try_for_each(|id| forget(out, id))?;
    out.flush()
}

fn forget(out: &mut impl Write, id: u32) -> io::Result<()> {
    write!(out, "\x1b_Ga=d,d=I,q=2,i={id}\x1b\\")
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let byte = |at: usize| u32::from(group.get(at).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for at in 0..4 {
            let digit = DIGITS[(bits >> (18 - 6 * at)) as usize & 63];
            let _ = text.write_char(if at <= group.len() { digit.into() } else { '=' });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;

    use super::*;

    const AREA: Area = Area {
        x: 2,
        y: 1,
        width: 4,
        height: 2,
    };

    fn sent(kitty: &mut Kitty, number: u64, side: u32, area: Area) -> String {
        let cover = Cover::new(side, (0..side * side).map(|at| [at as u8, 0, 255]));
        let mut out = Vec::new();
        kitty.send(&mut out, number, &cover, area).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn base64_is_the_one_of_the_rfc() {
        let texts = ["", "f", "fo", "foo", "foob", "fooba", "foobar"];
        let expected = [
            "", "Zg==", "Zm8=", "Zm9v", "Zm9vYg==", "Zm9vYmE=", "Zm9vYmFy",
        ];
        assert_eq!(texts.map(|text| base64(text.as_bytes())), expected);
        assert_eq!(base64(&[251, 255]), "+/8=");
    }

    #[test]
    fn a_cover_is_sent_once() {
        let mut kitty = Kitty::default();
        let first = sent(&mut kitty, 1, 1, AREA);
        let expected = "\x1b_Ga=T,U=1,q=2,f=24,s=1,v=1,i=6910825,p=1,c=4,r=2,m=0;AAD/\x1b\\";
        assert_eq!(first, expected);
        assert_eq!(sent(&mut kitty, 1, 1, AREA), "");
        // Another size is of the same picture.
        let larger = Area { width: 6, ..AREA };
        let expected = "\x1b_Ga=p,U=1,q=2,i=6910825,p=1,c=6,r=2\x1b\\";
        assert_eq!(sent(&mut kitty, 1, 1, larger), expected);
        // Another one takes its place, after it is there.
        let other = sent(&mut kitty, 2, 1, larger);
        assert!(other.contains("i=6910824,p=1"), "{other:?}");
        assert!(other.ends_with("\x1b_Ga=d,d=I,q=2,i=6910825\x1b\\"));
    }

    #[test]
    fn a_large_one_goes_in_pieces() {
        let text = sent(&mut Kitty::default(), 1, 64, AREA);
        let pieces: Vec<_> = text.split_terminator("\x1b\\").collect();
        assert_eq!(pieces.len(), 4);
        let mut data = String::new();
        for (at, piece) in pieces.iter().enumerate() {
            let (control, piece) = piece.split_once(';').unwrap();
            assert!(control.ends_with(if at < 3 { "m=1" } else { "m=0" }));
            assert!(piece.len() <= PIECE);
            data.push_str(piece);
        }
        assert_eq!(data.len(), 64 * 64 * 4);
    }

    #[test]
    fn the_placeholders_say_which_part_they_are() {
        let mut kitty = Kitty::default();
        let mut buffer = Buffer::empty(Rect::new(0, 0, 5, 3));
        let before = buffer.clone();
        // Nothing was sent.
        kitty.place(&mut buffer, AREA, Color::Black);
        assert_eq!(buffer, before);
        sent(&mut kitty, 1, 1, AREA);
        // What is out of the screen is not drawn.
        kitty.place(&mut buffer, AREA, Color::Black);
        let cell = buffer.cell((3, 2)).unwrap();
        assert_eq!(cell.symbol(), "\u{10EEEE}\u{030D}\u{030D}");
        assert_eq!(
            (cell.fg, cell.bg),
            (Color::Rgb(0x69, 0x73, 0x69), Color::Black)
        );
        assert_eq!(buffer.cell((1, 1)).unwrap().symbol(), " ");
        // Each takes one column.
        assert_eq!(ratatui::text::Span::raw(cell.symbol()).width(), 1);
    }

    #[test]
    fn the_cell_is_the_one_of_the_font() {
        let window = |columns_rows: (u16, u16), pixels: (u16, u16)| {
            Some(WindowSize {
                columns_rows: columns_rows.into(),
                pixels: pixels.into(),
            })
        };
        assert_eq!(cell(window((120, 36), (1080, 540))), 15.0 / 9.0);
        assert_eq!(cell(window((190, 50), (1520, 700))), 14.0 / 8.0);
        for unknown in [None, window((120, 36), (0, 0)), window((0, 0), (1080, 540))] {
            assert_eq!(cell(unknown), CELL);
        }
    }

    #[test]
    fn only_kitty_has_them() {
        assert!(is_here(Some("xterm-kitty")));
        for other in [None, Some("tmux-256color"), Some("xterm-256color")] {
            assert!(!is_here(other));
        }
    }
}
