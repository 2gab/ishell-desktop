// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The whole screen: the tabs, the mode, the modeline and the echo, and what is over them.

use ishell_proto::event::{Echo, PlayerState, QueueItem};
use ishell_proto::library::{Counts, Track};

use crate::bars::{Modeline, Typing, echo, tabs};
use crate::home::{self, Area, arrange};
use crate::library::Library;
use crate::mode::Mode;
use crate::now::{Details, Now};
use crate::picker::Picker;
use crate::player;
use crate::playlist::{Focus, Playlists};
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
    pub details: Details,
    /// In Unix milliseconds.
    pub now_ms: u64,
    pub counts: Option<Counts>,
    pub library: Library,
    pub playlists: Playlists,
    pub picker: Option<Picker>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub lines: Vec<Placed>,
    /// Over the lines, which get darker.
    pub over: Vec<Placed>,
}

/// What the modes draw with.
pub struct Stage<'a> {
    pub look: &'a Look,
    pub player: Option<&'a PlayerState>,
    /// The current track, with the artist and the album it is under.
    pub current: Option<&'a Track>,
    pub now_ms: u64,
    /// The library may still get what it doesn't have.
    pub scanning: bool,
    /// How many fit side by side, from 1 to 3, and the space between them.
    pub columns: usize,
    pub gap: usize,
}

impl Stage<'_> {
    /// What goes before the current item, if it is the one.
    pub fn playing(&self, is: impl Fn(&QueueItem) -> bool) -> Option<&'static str> {
        let player = self.player?;
        player.item.as_ref().filter(|item| is(item))?;
        Some(if player.playing {
            self.look.glyphs.play()
        } else {
            self.look.glyphs.pause()
        })
    }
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

        let picker = self.picker.as_ref();
        let over = picker.map_or(Vec::new(), |picker| picker.draw(width, height, look));
        // What the picker says is not said twice, and is still the last echo when it closes.
        // Without room for the picker, this is the only place that says it.
        let said =
            |echo: &&Echo| !over.is_empty() && picker.is_some_and(|picker| picker.says(&echo.text));

        // On a screen this short, the echo is the last to go.
        if height >= 3 {
            put(0, tabs(mode, volume, width, look));
        }
        if height >= 2 {
            put(height - 2, self.modeline.line(width, look));
        }
        if height >= 1 {
            let hints = self.hints(look);
            let hints: Vec<_> = hints.iter().map(String::as_str).collect();
            let (typing, last) = (
                self.typing.as_ref(),
                self.echo.as_ref().filter(|echo| !said(echo)),
            );
            let line = echo(typing, last, &hints, width, look);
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
        let now = self.now();
        let stage = Stage {
            look,
            player: self.player.as_ref(),
            current: now.as_ref().and_then(Now::track),
            now_ms: self.now_ms,
            scanning: self.modeline.job.is_some(),
            columns: if size == Size::Wide { 3 } else { columns },
            gap: margin,
        };
        match mode {
            Mode::Home => {
                let library = self.counts.as_ref().map(home::library);
                // One under the other, the cover leaves room for the library.
                let below = library.as_ref().filter(|_| columns == 1);
                let below = below.map_or(0, |pane| pane.lines.len() + 2);
                let room = area.height.saturating_sub(below).max(area.height.min(6));
                let widths = match (&now, &library) {
                    (Some(_), Some(library)) if columns > 1 => {
                        home::columns(library, margin, area, look).to_vec()
                    }
                    (None, Some(library)) if columns > 1 => {
                        vec![home::columns(library, margin, area, look)[1]]
                    }
                    _ => vec![area.width],
                };
                let now = now.map(|now| home::now_playing(&now, widths[0], room, look));
                let panes = now.into_iter().chain(library);
                lines.extend(arrange(panes.collect(), &widths, margin, area, look));
            }
            Mode::Player => {
                if let Some(now) = &now {
                    lines.extend(player::draw(now, area, margin, columns > 1, look));
                }
            }
            Mode::Library => lines.extend(self.library.draw(area, &stage)),
            Mode::Playlist => lines.extend(self.playlists.draw(area, &stage)),
            _ if area.width > 0 && area.height > 0 => {
                let stage = mode.stage().unwrap_or_default();
                let text = format!("{} · chega no {stage}", mode.name());
                lines.push(Placed {
                    x: area.x,
                    y: area.y,
                    line: vec![span(look.fit(&text, area.width), Token::Faint)],
                });
            }
            _ => {}
        }

        Screen { lines, over }
    }

    fn now(&self) -> Option<Now<'_>> {
        let player = self.player.as_ref()?;
        let queue = self.playlists.queue.items();
        // The ones that can't play don't count.
        let mut playable = queue.iter().filter(|item| item.recording_id.is_some());
        let count = playable.clone().count();
        let current = player.item.as_ref();
        let at = playable.position(|item| Some(&item.item_id) == current.map(|c| &c.item_id));
        Some(Now {
            player,
            position_ms: self.position_ms,
            details: &self.details,
            place: at.map(|at| (at + 1, count)),
            queue_is_empty: queue.is_empty(),
        })
    }

    /// What the keys do now, the most useful last.
    fn hints(&self, look: &Look) -> Vec<String> {
        let enter = |does: &str| format!("{} {does}", look.glyphs.enter());
        let text = |hint: &str| hint.to_owned();
        let mut hints = match self.modeline.mode {
            Mode::Library if self.library.track().is_some() => {
                vec![text("t playlist"), text("a fila"), enter("toca")]
            }
            Mode::Library if !self.library.folders.items().is_empty() => {
                vec![text("a fila"), text("P toca"), enter("abre")]
            }
            Mode::Playlist => {
                let gone = |item: &QueueItem| item.recording_id.is_none();
                let mut hints = match (self.playlists.focus, self.playlists.queue.selected()) {
                    (Focus::Queue, None) => Vec::new(),
                    (Focus::Queue, Some(item)) => {
                        let does = if gone(item) { "religa" } else { "toca" };
                        let keys = ["J K move", "d tira", "w salva"].map(text);
                        [keys.to_vec(), vec![enter(does)]].concat()
                    }
                    _ if self.playlists.target().is_some() => vec![enter("checkout")],
                    _ => Vec::new(),
                };
                hints.push(text("tab painel"));
                hints
            }
            Mode::Player => {
                let playing = self.player.as_ref().is_some_and(|player| player.playing);
                let does = if playing { "pausa" } else { "toca" };
                let keys = ["s shuffle", "r repeat", "p anterior", "n próxima"];
                let mut hints = keys.map(text).to_vec();
                hints.push(format!("espaço {does}"));
                hints
            }
            _ => Vec::new(),
        };
        if !hints.is_empty() && self.modeline.mode != Mode::Player {
            hints.push(text("/ filtra"));
        }
        hints.extend([text(": comando"), text("? ajuda")]);
        hints
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::LOOK;

    #[test]
    fn the_echo_does_not_repeat_the_picker() {
        let reason = "E37: fila não salva";
        let mut picker = Picker::new("co", Vec::new());
        picker.notes = vec![[reason.to_owned(), String::new()]];
        let mut shell = Shell {
            echo: Some(Echo {
                text: reason.to_owned(),
                level: ishell_proto::event::Level::Error,
            }),
            picker: Some(picker),
            ..Shell::default()
        };
        let last = |shell: &Shell, height: usize| {
            let screen = shell.draw(90, height, &LOOK);
            let mut lines = screen.lines.iter();
            let line = lines.find(|placed| placed.y == height - 1).unwrap();
            crate::text::tests::plain(&line.line)
        };
        assert!(!last(&shell, 24).contains(reason));
        // There is no room for the picker.
        assert!(last(&shell, 3).contains(reason));
        // Another message is not in the picker.
        shell.echo.as_mut().unwrap().text = ": next".to_owned();
        assert!(last(&shell, 24).contains(": next"));
        shell.echo.as_mut().unwrap().text = reason.to_owned();
        shell.picker = None;
        assert!(last(&shell, 24).contains(reason));
    }

    /// Whatever the size, nothing is drawn outside the screen.
    #[test]
    fn it_fits_in_any_size() {
        for mode in [
            Mode::Home,
            Mode::Player,
            Mode::Stats,
            Mode::Library,
            Mode::Playlist,
        ] {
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
