// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The three lines that are on every screen: the tabs, the modeline and the echo.

use ishell_proto::event::{Echo, Level};

use crate::mode::Mode;
use crate::text::{Line, Look, Span, span};
use crate::theme::Token;

/// The modes on the left and the volume of ishell on the right. With less room, the names
/// go first, then the volume, and then the modes that are not open.
pub fn tabs(mode: Mode, volume: Option<u8>, width: usize, look: &Look) -> Line {
    let tabs = |names: bool, shown: &[Mode]| -> Line {
        let tab = |tab: &Mode| {
            let (key, name) = (tab.key(), if names { tab.name() } else { "" });
            let space = if names { " " } else { "" };
            if *tab == mode {
                let text = format!(" {key}{space}{name} ");
                return vec![span(text, Token::Bg).on(Token::Accent).bold()];
            }
            vec![
                span(format!(" {key}"), Token::Accent),
                span(format!("{space}{name} "), Token::Dim),
            ]
        };
        shown.iter().flat_map(tab).collect()
    };
    let volume = volume.map(|volume| {
        let text = format!("{} {volume}% ", look.glyphs.volume(volume));
        vec![span(text, Token::Dim)]
    });
    let volume = volume.unwrap_or_default();
    let fitting = [
        (tabs(true, &Mode::ALL), volume.clone()),
        (tabs(false, &Mode::ALL), volume),
        (tabs(false, &Mode::ALL), Line::new()),
        (tabs(false, &[mode]), Line::new()),
    ];
    let line = fitting
        .iter()
        .find_map(|(left, right)| look.ends(left, right, width, usize::from(!right.is_empty())));
    look.fill(line.unwrap_or_default(), width, Token::Bar)
}

/// How the daemon is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Connection {
    Connected,
    #[default]
    Connecting,
    /// It was there and is being looked for.
    Reconnecting,
    Down,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub name: String,
    /// It has changes that were not saved.
    pub dirty: bool,
}

/// What the modeline says. It never repeats what the screen of the mode shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Modeline {
    pub nick: Option<String>,
    pub mode: Mode,
    /// A command is being typed.
    pub typing: bool,
    pub playlist: Option<Playlist>,
    /// What the daemon is doing with the library, and its percentage once it is known.
    pub job: Option<(String, Option<u8>)>,
    /// Whether the current track is playing.
    pub playing: Option<bool>,
    pub connection: Connection,
}

/// The fewest columns that the name of the playlist shrinks to.
const SHORTEST_NAME: usize = 4;

impl Modeline {
    /// `nick ▶ MODE ▶ ⎇ playlist* ▶ temporary … ◀ ● ishelld · local`. With less room, the
    /// name of the playlist shrinks, and then whole segments go, in the order of Android:
    /// the nick, the daemon if there is nothing wrong with it, the play icon, the playlist
    /// and, last, a daemon that is out.
    pub fn line(&self, width: usize, look: &Look) -> Line {
        let mut state = self.clone();
        // These show it themselves.
        if matches!(self.mode, Mode::Home | Mode::Player | Mode::Lyrics) {
            state.playing = None;
        }
        if self.mode == Mode::Playlist {
            state.playlist = None;
        }
        if self.mode == Mode::Monitor {
            state.job = None;
        }
        let mut daemon = state.daemon(look);
        for step in 0..6 {
            match step {
                1 => state.nick = None,
                2 if self.connection == Connection::Connected => daemon.clear(),
                3 => state.playing = None,
                4 => state.playlist = None,
                5 => daemon.clear(),
                _ => {}
            }
            let name = state
                .playlist
                .as_ref()
                .map(|playlist| playlist.name.clone());
            let longest = name.as_deref().map_or(0, look.measure);
            for room in (SHORTEST_NAME.min(longest)..=longest).rev() {
                if let (Some(playlist), Some(name)) = (&mut state.playlist, &name) {
                    playlist.name = look.fit(name, room);
                }
                if let Some(line) = look.ends(&state.segments(look), &daemon, width, 0) {
                    return look.fill(line, width, Token::Bar);
                }
            }
            if let (Some(playlist), Some(name)) = (&mut state.playlist, name) {
                playlist.name = name;
            }
        }
        look.fill(state.segments(look), width, Token::Bar)
    }

    fn segments(&self, look: &Look) -> Line {
        let mut line = Line::new();
        let arrow = |from: Token, to: Token| span(look.glyphs.arrow_right(), from).on(to);
        if let Some(nick) = &self.nick {
            line.push(span(format!(" {nick} "), Token::Fg).on(Token::UserSegment));
            line.push(arrow(Token::UserSegment, Token::Accent));
        }
        let chip = if self.typing {
            "CMD".to_owned()
        } else {
            self.mode.name().to_uppercase()
        };
        line.push(
            span(format!(" {chip} "), Token::Bg)
                .on(Token::Accent)
                .bold(),
        );
        if let Some(playlist) = &self.playlist {
            let on = |span: Span| span.on(Token::SurfaceSegment);
            line.push(arrow(Token::Accent, Token::SurfaceSegment));
            line.push(on(span(
                format!(" {} ", look.glyphs.branch()),
                Token::Faint,
            )));
            line.push(on(span(&playlist.name, Token::Ok).italic()));
            line.push(on(span(
                if playlist.dirty { "* " } else { " " },
                Token::Warn,
            )));
            line.push(arrow(Token::SurfaceSegment, Token::Bar));
        } else {
            line.push(arrow(Token::Accent, Token::Bar));
        }
        if let Some((job, percent)) = &self.job {
            let percent = percent.map_or(String::new(), |percent| format!(" {percent}%"));
            let text = format!(" {} {job}{percent}", look.glyphs.scan());
            line.push(span(text, Token::Warn));
        }
        if let Some(playing) = self.playing {
            let glyphs = look.glyphs;
            let icon = if playing {
                glyphs.play()
            } else {
                glyphs.pause()
            };
            line.push(span(format!(" {icon}"), Token::Dim));
        }
        line
    }

    fn daemon(&self, look: &Look) -> Line {
        let (color, state) = match self.connection {
            Connection::Connected => (Token::Ok, "local"),
            Connection::Connecting => (Token::Warn, "conectando"),
            Connection::Reconnecting => (Token::Warn, "reconectando"),
            Connection::Down => (Token::Err, "caiu"),
        };
        let on = |span: Span| span.on(Token::SurfaceSegment);
        vec![
            span(look.glyphs.arrow_left(), Token::SurfaceSegment),
            on(span(format!(" {} ", look.glyphs.dot()), color)),
            on(span(format!("ishelld · {state} "), Token::Fg)),
        ]
    }
}

/// A line being typed, split where the cursor is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Typing {
    pub before: String,
    pub after: String,
    /// It is a filter, and not a command.
    pub filter: bool,
}

impl Typing {
    /// The text with a block cursor, moved so that the cursor is always there.
    pub fn line(&self, width: usize, text: Token, look: &Look) -> Line {
        let mut after = self.after.chars();
        let under = after.next().map_or(" ".to_owned(), String::from);
        let room = width.saturating_sub((look.measure)(&under));
        vec![
            span(look.end(&self.before, room), text),
            span(under, Token::Bg).on(Token::Accent),
            span(after.as_str(), text),
        ]
    }
}

/// The last line: the last echo and what some keys do or, while a command is typed, the
/// command. With less room, the first keys go away one by one: the last are the ones that
/// say where to find the others.
pub fn echo(
    typing: Option<&Typing>,
    last: Option<&Echo>,
    hints: &[&str],
    width: usize,
    look: &Look,
) -> Line {
    if let Some(typing) = typing {
        let prompt = if typing.filter { " /" } else { " :" };
        let mut line = vec![span(prompt, Token::Accent)];
        line.extend(typing.line(width.saturating_sub(3), Token::Fg, look));
        return look.fill(line, width, Token::Bar);
    }
    let left = match last {
        None => span(" :", Token::Faint),
        Some(echo) => {
            let color = match echo.level {
                Level::Info => Token::Dim,
                Level::Ok => Token::Ok,
                Level::Warn => Token::Warn,
                Level::Error => Token::Err,
            };
            span(echo_text(&format!(" {}", echo.text), width, look), color)
        }
    };
    let line = (0..hints.len()).find_map(|from| {
        let hints = format!("{} ", hints[from..].join(" · "));
        let hints = [span(hints, Token::Dim)];
        look.ends(std::slice::from_ref(&left), &hints, width, 2)
    });
    look.fill(line.unwrap_or_else(|| vec![left]), width, Token::Bar)
}

/// An echo that ends in a path keeps the name of the file: first its folders give way, and then
/// what comes before it.
fn echo_text(text: &str, width: usize, look: &Look) -> String {
    let (before, path) = text.split_at(text.rfind(' ').map_or(0, |at| at + 1));
    let Some(slash) = path.rfind('/') else {
        return text.to_owned();
    };
    let taken = (look.measure)(before);
    let room = width.saturating_sub(taken);
    let name = &path[slash..];
    let least = (look.measure)(name);
    if room >= least + (look.measure)(look.glyphs.ellipsis()) {
        format!("{before}{}", look.tail(path, room))
    } else if width > least {
        // Always cut, to have the ellipsis where the folders were.
        let room = (width - least).min(taken.saturating_sub(1));
        format!("{}{name}", look.fit(before, room))
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::{LOOK, plain};

    #[test]
    fn the_tabs_lose_the_names_and_then_the_volume() {
        let tabs = |width| {
            let line = tabs(Mode::Library, Some(72), width, &LOOK);
            assert_eq!(LOOK.width(&line), width);
            plain(&line).trim_end().to_owned()
        };
        let names =
            " 1 home  2 player  3 playlist  4 library  6 lyrics  7 monitor  8 stats  c config";
        assert!(tabs(120).starts_with(names));
        assert!(tabs(120).ends_with("  🔊 72%"));
        assert!(tabs(80).starts_with(" 1  2  3  4  6  7  8  c  "));
        assert!(tabs(80).ends_with(" 🔊 72%"));
        assert_eq!(tabs(28), " 1  2  3  4  6  7  8  c");
        assert_eq!(tabs(10), " 4");
    }

    fn full() -> Modeline {
        Modeline {
            nick: Some("2gab".to_owned()),
            mode: Mode::Library,
            typing: false,
            playlist: Some(Playlist {
                name: "daft-mix".to_owned(),
                dirty: true,
            }),
            job: Some(("scan".to_owned(), Some(42))),
            playing: Some(true),
            connection: Connection::Connected,
        }
    }

    #[test]
    fn the_modeline_loses_the_least_important_first() {
        let line = |width| {
            let line = full().line(width, &LOOK);
            assert_eq!(LOOK.width(&line), width);
            plain(&line).trim_end().to_owned()
        };
        let whole = " 2gab ▶ LIBRARY ▶ ⎇ daft-mix* ▶ ⟳ scan 42% ▶";
        assert!(line(100).starts_with(&format!("{whole}  ")));
        assert!(line(100).ends_with("◀ ● ishelld · local"));
        assert!(line(60).contains(" daf…*"));
        assert!(!line(59).contains("2gab"));
        assert_eq!(line(40), " LIBRARY ▶ ⎇ daft-mix* ▶ ⟳ scan 42% ▶");
        assert_eq!(line(24), " LIBRARY ▶ ⟳ scan 42%");
    }

    #[test]
    fn segments_with_nothing_to_say_are_not_there() {
        let line = |modeline: &Modeline| plain(&modeline.line(60, &LOOK));
        let mut modeline = Modeline {
            connection: Connection::Reconnecting,
            playing: Some(true),
            ..Modeline::default()
        };
        // The home shows the player itself.
        assert!(line(&modeline).starts_with(" HOME ▶   "));
        assert!(line(&modeline).ends_with("● ishelld · reconectando "));
        modeline.mode = Mode::Stats;
        modeline.playing = Some(false);
        assert!(line(&modeline).starts_with(" STATS ▶ ⏸ "));
        modeline.typing = true;
        assert!(line(&modeline).starts_with(" CMD ▶ "));
        // The playlist has its name on the screen.
        modeline.playlist = full().playlist;
        assert!(line(&modeline).contains("daft-mix"));
        modeline.mode = Mode::Playlist;
        assert!(!line(&modeline).contains("daft-mix"));
        // A daemon that is out stays more than one that is fine.
        assert!(plain(&modeline.line(34, &LOOK)).contains("reconectando"));
    }

    #[test]
    fn the_echo_gives_its_place_to_the_command() {
        let last = Echo {
            text: ": vol 70".to_owned(),
            level: Level::Info,
        };
        let line = |typing, last, width| {
            plain(&echo(typing, last, &[": comando", "? ajuda"], width, &LOOK))
        };
        let rest = " :          : comando · ? ajuda ";
        assert_eq!(line(None, None, 32), rest);
        assert_eq!(
            line(None, Some(&last), 32),
            " : vol 70   : comando · ? ajuda "
        );
        assert_eq!(line(None, Some(&last), 20), " : vol 70   ? ajuda ");
        assert_eq!(line(None, Some(&last), 18), " : vol 70         ");
        assert_eq!(line(None, Some(&last), 6), " : vo…");

        let copy = Echo {
            text: "✓ importado · banco de antes: ~/dados/ishell/antes.sqlite3".to_owned(),
            level: Level::Ok,
        };
        for (width, text) in [
            (
                59,
                " ✓ importado · banco de antes: ~/dados/ishell/antes.sqlite3",
            ),
            (50, " ✓ importado · banco de antes: …hell/antes.sqlite3"),
            (45, " ✓ importado · banco de antes…/antes.sqlite3"),
            (30, " ✓ importado ·…/antes.sqlite3"),
        ] {
            assert_eq!(line(None, Some(&copy), width).trim_end(), text);
        }

        let typing = Typing {
            before: "library add ~/mu".to_owned(),
            after: "sic".to_owned(),
            filter: false,
        };
        assert_eq!(
            line(Some(&typing), Some(&last), 24),
            " :library add ~/music   "
        );
        let filter = Typing {
            filter: true,
            ..typing.clone()
        };
        assert!(line(Some(&filter), None, 24).starts_with(" /library"));
        // The cursor is always in view.
        assert_eq!(line(Some(&typing), None, 10), " :d ~/mus…");
    }
}
