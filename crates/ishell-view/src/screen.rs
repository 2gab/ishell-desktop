// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The whole screen: the tabs, the mode, the modeline and the echo, and what is over them.

use ishell_proto::event::{Echo, PlayerState, QueueItem};
use ishell_proto::history::RecentTrack;
use ishell_proto::library::{Counts, Track};

use crate::bars::{Modeline, Typing, echo, tabs};
use crate::board::{Block, Board, Door, Grid, Queue};
use crate::config::{Config, Item};
use crate::home::Area;
use crate::library::Library;
use crate::lyrics::Lyrics;
use crate::mode::Mode;
use crate::monitor::Monitor;
use crate::now::{Details, Now};
use crate::picker::Picker;
use crate::player;
use crate::playlist::{Focus, Playlists};
use crate::stats::Stats;
use crate::text::{Look, Placed, span};
use crate::theme::{Theme, Token};
use crate::viz::{self, Place, Style};
use crate::wallpaper::{self, Wallpaper};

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
    /// The last tracks that played, the newest first.
    pub recent: Vec<RecentTrack>,
    /// The pane of the home whose mode Enter opens.
    pub focus: Option<Block>,
    pub picker: Option<Picker>,
    pub looks: Looks,
    /// The last bars that came, from 0 to 1000. None when nothing plays.
    pub bars: Vec<u16>,
    pub monitor: Monitor,
    pub lyrics: Lyrics,
    pub stats: Stats,
    pub config: Config,
}

/// What the config says of the visualizer and of what is behind the panes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Looks {
    /// For its sample. The interface paints with it.
    pub theme: &'static Theme,
    pub viz: Style,
    /// Of every mode but the player.
    pub wallpaper: Wallpaper,
    pub player_wallpaper: Wallpaper,
    /// The bars over the wallpaper of the player.
    pub player_cava: bool,
}

impl Default for Looks {
    fn default() -> Self {
        Self {
            theme: &Theme::all()[0],
            viz: Style::default(),
            wallpaper: Wallpaper::default(),
            player_wallpaper: Wallpaper::default(),
            player_cava: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Screen {
    /// Behind the lines: it shows where they are blank and have no background.
    pub under: Vec<Placed>,
    pub lines: Vec<Placed>,
    /// Over the lines, which get darker.
    pub over: Vec<Placed>,
    /// How many bars of the visualizer it has room for, if it has them.
    pub bars: Option<usize>,
    /// How far the lyrics that are not synced may scroll.
    pub lyrics_bottom: usize,
    /// The panes of the home.
    pub doors: Vec<Door>,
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
        // Up to the bars, or to the lines that are next to them.
        let edge = if size == Size::Wide { 2 } else { 1 };
        let behind = Area {
            x: 0,
            y: edge,
            width,
            height: height.saturating_sub(edge * 2 + 1),
        };
        let (mut under, mut bars) = self.under(behind, look);
        let mut lyrics_bottom = 0;
        let mut doors = Vec::new();
        match mode {
            Mode::Home => {
                let grid = match size {
                    Size::Wide => Grid::Three,
                    Size::Medium => Grid::Two,
                    Size::Narrow => Grid::One,
                };
                let drawn = self.board(now).draw(grid, margin, area, look);
                // The wallpaper has as many as the pane, as on Android.
                bars = drawn.bars.or(bars);
                lines.extend(drawn.placed);
                doors = drawn.doors;
            }
            Mode::Player => {
                if let Some(now) = &now {
                    lines.extend(player::draw(now, behind, look));
                    let (placed, count) = self.player_bars(behind, look);
                    under.extend(placed);
                    bars = count;
                }
            }
            Mode::Library => lines.extend(self.library.draw(area, &stage)),
            Mode::Playlist => lines.extend(self.playlists.draw(area, &stage)),
            Mode::Lyrics => {
                if let Some(now) = &now {
                    let lyrics = &self.lyrics;
                    let drawn = lyrics.draw(now, self.now_ms, columns > 1, margin, area, look);
                    lines.extend(drawn.placed);
                    lyrics_bottom = drawn.bottom;
                }
            }
            Mode::Monitor => {
                let title = now.as_ref().filter(|now| now.item().is_some());
                lines.extend(self.monitor.draw(
                    title.map(Now::title),
                    stage.current,
                    columns > 1,
                    margin,
                    area,
                    look,
                ));
            }
            Mode::Stats => lines.extend(self.stats.draw(area, &stage)),
            Mode::Config => {
                let path = self.library.short(&self.config.state().path);
                lines.extend(self.config.draw(&path, self.looks.theme, area, look));
            }
        }
        if height >= 2 {
            let line = self.modeline(&doors).line(width, look);
            let y = height - 2;
            lines.push(Placed { x: 0, y, line });
        }

        if height >= 1 {
            let hints = self.hints(&doors, look);
            let hints: Vec<_> = hints.iter().map(String::as_str).collect();
            let (typing, last) = (
                self.typing.as_ref(),
                self.echo.as_ref().filter(|echo| !said(echo)),
            );
            let line = echo(typing, last, &hints, width, look);
            let y = height - 1;
            lines.push(Placed { x: 0, y, line });
        }

        Screen {
            under,
            lines,
            over,
            bars,
            lyrics_bottom,
            doors,
        }
    }

    /// Without what the panes of the home already say.
    fn modeline(&self, doors: &[Door]) -> Modeline {
        let shows = |mode| doors.iter().any(|door| door.block.mode() == mode);
        let mut modeline = self.modeline.clone();
        if shows(Mode::Playlist) {
            modeline.playlist = None;
        }
        if shows(Mode::Monitor) {
            modeline.job = None;
        }
        modeline
    }

    /// The wallpaper of the mode, and how many bars it has. The ones of the player are apart, in
    /// `player_bars`.
    fn under(&self, area: Area, look: &Look) -> (Vec<Placed>, Option<usize>) {
        let Looks {
            viz: style,
            wallpaper,
            player_wallpaper,
            ..
        } = self.looks;
        let is_player = self.modeline.mode == Mode::Player;
        let chosen = if is_player {
            player_wallpaper
        } else {
            wallpaper
        };
        let chosen = chosen.with(style);
        let mut placed = Vec::new();
        if chosen == Wallpaper::Mountains {
            placed.extend(wallpaper::mountains(area, look));
        }
        let has_bars = chosen == Wallpaper::Cava && !is_player;
        let has_bars = has_bars && area.width > 0 && area.height > 0;
        if has_bars {
            placed.extend(wallpaper::cava(
                &self.bars,
                style,
                Place::Wallpaper,
                area,
                look,
            ));
        }
        (placed, has_bars.then(|| viz::count(area.width)))
    }

    /// The bars at the bottom of the player, behind its parts, and how many there are.
    fn player_bars(&self, behind: Area, look: &Look) -> (Vec<Placed>, Option<usize>) {
        let height = behind.height * 2 / 5;
        let free = Area {
            y: behind.y + behind.height - height,
            height,
            ..behind
        };
        let looks = &self.looks;
        let is_chosen = looks.player_wallpaper == Wallpaper::Cava || looks.player_cava;
        let fits = free.width > 0 && free.height > 0;
        if !is_chosen || looks.viz == Style::Off || !fits {
            return (Vec::new(), None);
        }
        let placed = wallpaper::cava(&self.bars, looks.viz, Place::Player, free, look);
        (placed, Some(viz::count(free.width)))
    }

    fn board<'a>(&'a self, now: Option<Now<'a>>) -> Board<'a> {
        Board {
            now,
            bars: &self.bars,
            viz: self.looks.viz,
            counts: self.counts.as_ref(),
            queue: Queue {
                items: self.playlists.queue.items(),
                order: &self.playlists.order,
                playlist: self.playlists.state(),
                player: self.player.as_ref(),
                recent: &self.recent,
            },
            lyrics: self.lyrics.state(),
            lyrics_style: self.lyrics.style,
            jobs: &self.monitor.jobs,
            stats: self.stats.state(),
            focus: self.focus,
        }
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
    fn hints(&self, doors: &[Door], look: &Look) -> Vec<String> {
        let enter = |does: &str| format!("{} {does}", look.glyphs.enter());
        let text = |hint: &str| hint.to_owned();
        let mut hints = match self.modeline.mode {
            Mode::Home if doors.iter().any(|door| Some(door.block) == self.focus) => {
                vec![text("tab painel"), enter("abre")]
            }
            Mode::Home if !doors.is_empty() => vec![text("tab painel")],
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
            Mode::Lyrics if self.lyrics.selected().is_some() => {
                vec![text("esc volta"), enter("vai para a linha")]
            }
            Mode::Lyrics if self.lyrics.state().is_synced() => {
                vec![text("0 zera"), text("< > offset"), text("j k linha")]
            }
            Mode::Lyrics if !self.lyrics.state().lines.is_empty() => vec![text("j k rola")],
            Mode::Stats => {
                let mut hints = Vec::new();
                if self
                    .stats
                    .state()
                    .is_some_and(|state| !state.all.is_empty())
                {
                    hints.push(text("w m y a período"));
                }
                if self.stats.focused().is_some() {
                    hints.extend([text("tab painel"), enter("library")]);
                }
                hints
            }
            Mode::Config => {
                let does = match self.config.selected() {
                    Some(Item::Key(entry)) if entry.used => Some("muda"),
                    Some(Item::Key(_)) | None => None,
                    Some(Item::ClearHistory) => Some("apaga"),
                    Some(Item::Reset) => Some("restaura"),
                };
                let mut hints = vec![text("u desfaz")];
                hints.extend(does.map(enter));
                hints
            }
            _ => Vec::new(),
        };
        let filters = matches!(self.modeline.mode, Mode::Library | Mode::Playlist);
        if !hints.is_empty() && filters {
            hints.push(text("/ filtra"));
        }
        hints.extend([text(": comando"), text("? ajuda")]);
        hints
    }
}

#[cfg(test)]
mod tests {
    use ishell_proto::event::{
        ChannelLevel, Job, JobState, LevelsFrame, LyricsLine, LyricsState, PlaylistState,
        QueueState,
    };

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
        let check = |mode| {
            let mut shell = Shell {
                player: Some(PlayerState::default()),
                counts: Some(Counts::default()),
                picker: Some(Picker::new("vazio", Vec::new())),
                bars: viz::still(20),
                ..Shell::default()
            };
            let job = Job {
                number: 12,
                kind: "audio hash".to_owned(),
                state: JobState::Run,
                percent: Some(64),
                killable: true,
            };
            shell.monitor.jobs.jobs = vec![job; 5];
            let channel = ChannelLevel {
                rms: 300,
                peak: 900,
            };
            for _ in 0..300 {
                let channels = vec![channel; 2];
                shell.monitor.levels(LevelsFrame { channels });
            }
            let line = |at: u64| LyricsLine {
                at_ms: Some(at * 1_000),
                text: "a maré sobe devagar".to_owned(),
                ..LyricsLine::default()
            };
            shell.lyrics.set(LyricsState {
                lines: (0..30).map(line).collect(),
                ..LyricsState::default()
            });
            if let Some(player) = &mut shell.player {
                player.item = Some(QueueItem::default());
            }
            let item = |at: usize| QueueItem {
                item_id: at.to_string(),
                recording_id: Some(at.to_string()),
                title: "Quando o Vento Vira no Fim da Tarde, 灯台の光".to_owned(),
                duration_ms: Some(200_000),
                ..QueueItem::default()
            };
            shell.playlists.set_queue(QueueState {
                items: (0..120).map(item).collect(),
                ..QueueState::default()
            });
            shell.playlists.set_state(PlaylistState {
                commit: Some("a41c9".to_owned()),
                dirty: true,
                ..PlaylistState::default()
            });
            shell.stats.set(crate::stats::tests::state());
            shell.config.set(crate::config::tests::state());
            shell.position_ms = 20_000;
            shell.modeline.mode = mode;
            shell.looks.wallpaper = Wallpaper::Mountains;
            shell.looks.player_wallpaper = Wallpaper::Cava;
            for width in 0..140 {
                for height in 0..45 {
                    let screen = shell.draw(width, height, &LOOK);
                    let behind = screen.under.iter().chain(&screen.over);
                    for placed in screen.lines.iter().chain(behind) {
                        let end = placed.x + LOOK.width(&placed.line);
                        assert!(end <= width && placed.y < height, "{width}×{height}");
                    }
                    // And no pane of the home is over another.
                    for (at, door) in screen.doors.iter().enumerate() {
                        let area = door.area;
                        let corners = [
                            (area.x, area.y),
                            (area.x + area.width - 1, area.y + area.height - 1),
                        ];
                        let others = screen.doors.iter().enumerate().filter(|(i, _)| *i != at);
                        for (_, other) in others {
                            let is_over = corners.iter().any(|(x, y)| other.area.has(*x, *y));
                            assert!(!is_over, "{width}×{height}: {door:?} {other:?}");
                        }
                    }
                }
            }
        };
        std::thread::scope(|scope| {
            for mode in Mode::ALL {
                scope.spawn(move || check(mode));
            }
        });
    }
}
