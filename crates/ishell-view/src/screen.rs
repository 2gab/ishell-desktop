// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The whole screen: the tabs, the mode, the modeline and the echo, and what is over them.

use ishell_proto::event::{Echo, PlayerState};
use ishell_proto::library::Counts;

use crate::bars::{Modeline, Typing, echo, tabs};
use crate::home::{self, Area, arrange};
use crate::mode::Mode;
use crate::picker::Picker;
use crate::text::{Look, Placed, span};
use crate::theme::Token;

/// Everything the screen shows.
#[derive(Debug, Clone, Default)]
pub struct Shell {
    pub modeline: Modeline,
    pub typing: Option<Typing>,
    pub echo: Option<Echo>,
    pub player: Option<PlayerState>,
    /// Where the track is now.
    pub position_ms: u64,
    pub counts: Option<Counts>,
    pub picker: Option<Picker>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub lines: Vec<Placed>,
    /// Over the lines, which get darker.
    pub over: Vec<Placed>,
}

/// How much room there is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Size {
    /// The approved board.
    Wide,
    /// Two columns.
    Medium,
    /// One column.
    Narrow,
}

impl Size {
    fn of(width: usize, height: usize) -> Self {
        match (width, height) {
            (120.., 36..) => Self::Wide,
            (80.., _) => Self::Medium,
            _ => Self::Narrow,
        }
    }
}

impl Shell {
    pub fn draw(&self, width: usize, height: usize, look: &Look) -> Screen {
        let mode = self.modeline.mode;
        let size = Size::of(width, height);
        let volume = self.player.as_ref().map(|player| player.volume);
        let mut lines = Vec::new();
        let mut put = |y, line| lines.push(Placed { x: 0, y, line });

        // On a screen this short, the echo is the last to go.
        if height >= 3 {
            put(0, tabs(mode, volume, width, look));
        }
        if height >= 2 {
            put(height - 2, self.modeline.line(width, look));
        }
        if height >= 1 {
            let line = echo(self.typing.as_ref(), self.echo.as_ref(), width, look);
            put(height - 1, line);
        }
        if size == Size::Wide {
            let rule = look.glyphs.horizontal().repeat(width);
            for y in [1, height - 3] {
                put(y, vec![span(&rule, Token::Border)]);
            }
        }

        let (columns, margin, bars) = match size {
            Size::Wide => (2, 2, 3),
            Size::Medium => (2, 1, 2),
            Size::Narrow => (1, 1, 2),
        };
        let area = Area {
            x: margin,
            y: bars,
            width: width.saturating_sub(margin * 2),
            height: height.saturating_sub(bars * 2),
        };
        if mode == Mode::Home {
            let player = self.player.as_ref();
            let player = player.map(|player| home::now_playing(player, self.position_ms, look));
            let panes = player
                .into_iter()
                .chain(self.counts.as_ref().map(home::library));
            lines.extend(arrange(panes.collect(), columns, margin, area, look));
        } else if area.width > 0 && area.height > 0 {
            let text = format!("{} · chega no {}", mode.name(), mode.stage());
            lines.push(Placed {
                x: area.x,
                y: area.y,
                line: vec![span(look.fit(&text, area.width), Token::Faint)],
            });
        }

        let picker = self.picker.as_ref();
        Screen {
            lines,
            over: picker.map_or(Vec::new(), |picker| picker.draw(width, height, look)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::LOOK;

    /// Whatever the size, nothing is drawn outside the screen.
    #[test]
    fn it_fits_in_any_size() {
        for mode in [Mode::Home, Mode::Stats] {
            let mut shell = Shell {
                player: Some(PlayerState::default()),
                counts: Some(Counts::default()),
                picker: Some(Picker::new("vazio", Vec::new())),
                ..Shell::default()
            };
            shell.modeline.mode = mode;
            for width in 0..140 {
                for height in 0..45 {
                    let screen = shell.draw(width, height, &LOOK);
                    for placed in screen.lines.iter().chain(&screen.over) {
                        let end = placed.x + LOOK.width(&placed.line);
                        assert!(end <= width && placed.y < height, "{width}×{height}");
                    }
                }
            }
        }
    }
}
