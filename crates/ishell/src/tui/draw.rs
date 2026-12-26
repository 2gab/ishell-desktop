// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! From the lines of `ishell-view` to the cells of ratatui.

use std::collections::HashMap;

use ishell_view::glyphs::Glyphs;
use ishell_view::screen::Screen;
use ishell_view::text::{Look, Placed};
use ishell_view::theme::{Rgb, Theme, Token};
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

/// How much of the screen is hidden behind a picker, as on Android.
const SCRIM: f64 = 0.7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    TrueColor,
    Colors256,
}

impl Depth {
    /// From the variables `COLORTERM` and `TERM`. A terminal that doesn't say it has true
    /// color gets 256.
    pub fn of(colorterm: Option<&str>, term: Option<&str>) -> Self {
        let says_so = matches!(colorterm, Some("truecolor" | "24bit"));
        // Over ssh, only TERM arrives.
        let known = term.is_some_and(|term| term.ends_with("-direct") || term == "xterm-kitty");
        if says_so || known {
            Self::TrueColor
        } else {
            Self::Colors256
        }
    }
}

pub fn look(glyphs: Glyphs, cell: f64) -> Look {
    Look {
        glyphs,
        cell,
        measure: |text| {
            if is_plain(text) {
                text.chars().count()
            } else {
                Span::raw(text).width()
            }
        },
    }
}

pub fn paint(buffer: &mut Buffer, screen: &Screen, theme: &Theme, depth: Depth) {
    let base = Style::new()
        .fg(rgb(theme.color(Token::Fg)))
        .bg(rgb(theme.color(Token::Bg)));
    buffer.set_style(buffer.area, base);
    place(buffer, &screen.under, theme, Layer::Behind);
    let lines = if screen.under.is_empty() {
        Layer::Solid
    } else {
        Layer::Text
    };
    place(buffer, &screen.lines, theme, lines);
    if !screen.over.is_empty() {
        let bg = theme.color(Token::Bg);
        let darker = |color: &mut Color| {
            if let Color::Rgb(r, g, b) = *color {
                *color = rgb(bg.over(Rgb(r, g, b), SCRIM));
            }
        };
        for cell in &mut buffer.content {
            darker(&mut cell.fg);
            darker(&mut cell.bg);
        }
        place(buffer, &screen.over, theme, Layer::Solid);
    }
    if depth == Depth::Colors256 {
        // A screen has few colors in many cells, and each takes a look at all of the 256.
        let mut known = HashMap::new();
        let mut fewer = |color: &mut Color| {
            if let Color::Rgb(r, g, b) = *color {
                let nearest = known
                    .entry((r, g, b))
                    .or_insert_with(|| Rgb(r, g, b).to_256());
                *color = Color::Indexed(*nearest);
            }
        };
        for cell in &mut buffer.content {
            fewer(&mut cell.fg);
            fewer(&mut cell.bg);
        }
    }
}

/// What a span with no background does to what is already there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layer {
    /// Covers the text, and keeps the background.
    Solid,
    /// The same, but a blank span changes nothing.
    Behind,
    /// The same, and any other text gets the background of the theme, to be read over
    /// anything.
    Text,
}

/// One column for each character, and none joins with the next. It is what bars, covers and
/// borders are made of, and a frame has thousands of them: this spares the Unicode tables.
fn is_plain(text: &str) -> bool {
    let is_plain = |c| matches!(c, ' '..='~' | '─'..='▟' | '⠀'..='⣿');
    text.chars().all(is_plain)
}

fn place(buffer: &mut Buffer, lines: &[Placed], theme: &Theme, layer: Layer) {
    let area = buffer.area;
    for placed in lines {
        let (Ok(x), Ok(y)) = (u16::try_from(placed.x), u16::try_from(placed.y)) else {
            continue;
        };
        if x >= area.width || y >= area.height {
            continue;
        }
        // Half of a wide character would push the rest of the row.
        if let Some(before) = x.checked_sub(1)
            && Span::raw(buffer[(before, y)].symbol()).width() > 1
        {
            buffer[(before, y)].set_symbol(" ");
        }
        let mut at = x;
        for span in &placed.line {
            if layer != Layer::Solid
                && span.bg.is_none()
                && span.text.bytes().all(|byte| byte == b' ')
            {
                at += u16::try_from(span.text.len())
                    .unwrap_or(u16::MAX)
                    .min(area.width - at);
                if at >= area.width {
                    break;
                }
                continue;
            }
            let theme = span.theme.unwrap_or(theme);
            let mut style = Style::new().fg(rgb(theme.color(span.fg)));
            let bg = span.bg.or((layer == Layer::Text).then_some(Token::Bg));
            if let Some(bg) = bg {
                style = style.bg(rgb(theme.color(bg)));
            }
            style = style.remove_modifier(Modifier::BOLD | Modifier::ITALIC);
            if span.bold {
                style = style.add_modifier(Modifier::BOLD);
            }
            if span.italic {
                style = style.add_modifier(Modifier::ITALIC);
            }
            if is_plain(&span.text) {
                for symbol in span.text.chars() {
                    if at >= area.width {
                        break;
                    }
                    // Between the bars of a wallpaper there is what is under it.
                    if layer != Layer::Behind || symbol != ' ' || bg.is_some() {
                        buffer[(at, y)].set_char(symbol).set_style(style);
                    }
                    at += 1;
                }
                if at >= area.width {
                    break;
                }
                continue;
            }
            let room = usize::from(area.width - at);
            (at, _) = buffer.set_stringn(at, y, &span.text, room, style);
            if at >= area.width {
                break;
            }
        }
    }
}

pub fn rgb(Rgb(r, g, b): Rgb) -> Color {
    Color::Rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_plain_has_one_column_for_each_character() {
        let plain = (' '..='~').chain('─'..='▟').chain('⠀'..='⣿');
        for symbol in plain {
            let text = symbol.to_string();
            assert!(is_plain(&text) && Span::raw(&text).width() == 1, "{text}");
        }
        for text in ["é", "a\u{301}", "漢", "🔊", "\u{a0}"] {
            assert!(!is_plain(text), "{text}");
        }
    }

    #[test]
    fn true_color_only_where_it_is_known() {
        let depth = |colorterm, term| Depth::of(colorterm, term);
        assert_eq!(depth(Some("truecolor"), None), Depth::TrueColor);
        assert_eq!(depth(None, Some("xterm-kitty")), Depth::TrueColor);
        assert_eq!(depth(None, Some("xterm-256color")), Depth::Colors256);
        assert_eq!(depth(Some(""), None), Depth::Colors256);
    }
}
