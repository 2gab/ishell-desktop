// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is typed after `:`, ported from `CommandParser` in ishell-android
//! (`fa9b5d4`): same grammar, same errors. It only knows what was typed, not what
//! is selected or which modes exist.
//!
//! What the desktop adds: the paths of `:library add`, `:export` and `:import`,
//! which Android asks for with its own picker, the `+5s` of `:seek` and the `+5` of
//! `:vol`, `:stop`, `:queue clear`, `:library play`, `:undo` and `:shutdown`.
//!
//! Pure on purpose: after 1.0 it moves to `ishell-core`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::IshellError;

/// The id of mode `c`. It is not a number anyone can type: `:100` is unknown.
pub const CONFIG_MODE: i32 = 100;

const HOME: i32 = 1;
const PLAYER: i32 = 2;
const PLAYLIST: i32 = 3;
const LIBRARY: i32 = 4;
const LYRICS: i32 = 6;

/// One `:` command as it was typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Any number parses. Whether the mode exists is not known here.
    SwitchMode(i32),
    Play,
    Pause,
    Toggle,
    Stop,
    Next,
    Previous,
    Seek {
        ms: u64,
    },
    /// Forwards or, when negative, back.
    SeekBy {
        ms: i64,
    },
    SetVolume(u8),
    /// Louder or, when negative, lower.
    ChangeVolume(i8),
    CycleRepeat,
    ToggleShuffle,
    Quit,
    Scan,
    /// `None`: the interface asks for the path.
    AddRoot {
        path: Option<String>,
    },
    ListRoots,
    RemoveRoot(u32),
    /// Puts what is selected in the library in the place of the queue, and plays it.
    PlaySelection {
        force: bool,
    },
    QueueAddSelection,
    ClearQueue,
    /// The missing tracks, and what they may be now.
    Relink,
    Write {
        message: Option<String>,
    },
    CreateBranch(String),
    /// The target is a playlist name or a commit hash.
    Checkout {
        target: String,
        force: bool,
    },
    RemoveSelected,
    Log,
    Diff(String),
    RenamePlaylist(String),
    DeletePlaylist {
        name: String,
        force: bool,
    },
    MoveSelected(Direction),
    /// `queue` or a playlist name.
    AddTo(String),
    /// The key and the value are checked by whoever owns the config.
    SetOption {
        key: String,
        value: String,
    },
    QueryOption(String),
    /// `:theme` and `:viz` alone.
    OpenOptionPicker(String),
    ResetConfig,
    /// The last change of the config.
    Undo,
    LyricsOffset {
        ms: i64,
        relative: bool,
    },
    ClearHistory,
    DuplicatePlaylist(String),
    Stats {
        period: Option<StatsPeriod>,
        top: Option<StatsTop>,
    },
    Monitor,
    About,
    Messages,
    /// `None`: the interface asks for the path.
    Export {
        path: Option<String>,
    },
    /// `None`: the interface asks for the path.
    Import {
        path: Option<String>,
        force: bool,
    },
    PickWallpaper,
    VizFullScreen,
    Lock,
    Unlock,
    Help,
    Kill(u32),
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StatsPeriod {
    #[default]
    Week,
    Month,
    Year,
    All,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StatsTop {
    Artists,
    Albums,
    #[default]
    Tracks,
}

/// Parses `input`, with or without the leading `:`.
pub fn parse(input: &str) -> Result<Command, IshellError> {
    let typed = input.strip_prefix(':').unwrap_or(input).trim();
    let unknown = || IshellError::UnknownCommand(typed.to_owned());

    if let Ok(mode) = typed.parse::<i32>()
        && mode != CONFIG_MODE
    {
        return Ok(Command::SwitchMode(mode));
    }

    let (word, rest) = typed.split_once(' ').unwrap_or((typed, ""));
    let rest = rest.trim();
    // As in vim, `!` after any command is a flag. Those that don't use it ignore it.
    let (word, force) = match word.strip_suffix('!') {
        Some(word) => (word, true),
        None => (word, false),
    };
    let name = || (!rest.is_empty()).then(|| rest.to_owned());
    let alone = |command| {
        if rest.is_empty() {
            Ok(command)
        } else {
            Err(invalid(word, rest))
        }
    };

    let command = match word {
        "play" => Some(Command::Play),
        "pause" => Some(Command::Pause),
        "toggle" => Some(Command::Toggle),
        "stop" => Some(Command::Stop),
        "next" => Some(Command::Next),
        "prev" => Some(Command::Previous),
        "q" => Some(Command::Quit),
        "c" => Some(Command::SwitchMode(CONFIG_MODE)),
        "home" => return alone(Command::SwitchMode(HOME)),
        "player" => return alone(Command::SwitchMode(PLAYER)),
        "playlist" | "list" => return alone(Command::SwitchMode(PLAYLIST)),
        "config" | "cfg" => return alone(Command::SwitchMode(CONFIG_MODE)),
        "lyrics" | "lyr" => parse_lyrics(rest),
        "repeat" => Some(Command::CycleRepeat),
        "shuffle" => Some(Command::ToggleShuffle),
        "seek" => parse_seek(rest),
        "vol" => parse_volume(rest),
        "set" => parse_set(rest),
        "undo" | "u" => return alone(Command::Undo),
        "scan" | "rescan" => Some(Command::Scan),
        "library" | "lib" => return parse_library(rest, force),
        "add-folder" => Some(Command::AddRoot { path: name() }),
        "sources" => Some(Command::ListRoots),
        "queue" => match rest {
            "add" => Some(Command::QueueAddSelection),
            "clear" => Some(Command::ClearQueue),
            _ => None,
        },
        "relink" => return alone(Command::Relink),
        "w" | "commit" => Some(Command::Write { message: name() }),
        "branch" => name().map(Command::CreateBranch),
        "co" | "checkout" => name().map(|target| Command::Checkout { target, force }),
        "rm" => Some(Command::RemoveSelected),
        "log" => Some(Command::Log),
        "diff" => name().map(Command::Diff),
        "rename" => name().map(Command::RenamePlaylist),
        "delete" => name().map(|name| Command::DeletePlaylist { name, force }),
        "mv" => match rest {
            "up" => Some(Command::MoveSelected(Direction::Up)),
            "down" => Some(Command::MoveSelected(Direction::Down)),
            _ => None,
        },
        "add-to" => name().map(Command::AddTo),
        "dup" => name().map(Command::DuplicatePlaylist),
        "history" => (rest == "clear").then_some(Command::ClearHistory),
        "stats" | "stat" => return parse_stats(rest),
        // The error has the full name even when the short one was typed.
        "monitor" | "mon" if !rest.is_empty() => return Err(invalid("monitor", rest)),
        "monitor" | "mon" => Some(Command::Monitor),
        "about" => return alone(Command::About),
        "messages" => return alone(Command::Messages),
        "export" => Some(Command::Export { path: name() }),
        "import" => Some(Command::Import {
            path: name(),
            force,
        }),
        "wallpaper" => match rest {
            "pick" => Some(Command::PickWallpaper),
            "" => return Err(IshellError::ArgumentRequired(word.to_owned())),
            _ => return Err(invalid(word, rest)),
        },
        "help" => return alone(Command::Help),
        "lock" => return alone(Command::Lock),
        "unlock" => return alone(Command::Unlock),
        "kill" => return parse_kill(rest),
        "shutdown" => return alone(Command::Shutdown),
        "theme" | "viz" => Some(match (word, rest) {
            (_, "") => Command::OpenOptionPicker(word.to_owned()),
            ("viz", "full") => Command::VizFullScreen,
            _ => Command::SetOption {
                key: word.to_owned(),
                value: rest.to_owned(),
            },
        }),
        _ => None,
    };
    command.ok_or_else(unknown)
}

fn invalid(word: &str, rest: &str) -> IshellError {
    IshellError::InvalidArgument(format!("{word} {rest}"))
}

/// `m:ss`. One digit of seconds is accepted, 60 seconds or more are not. `+5s` and `-5s`
/// are relative, and the `s` is optional.
fn parse_seek(rest: &str) -> Option<Command> {
    if let Some((sign, seconds)) = signed(rest) {
        let seconds = digits(seconds.strip_suffix('s').unwrap_or(seconds))
            .filter(|text| text.len() <= 6)?
            .parse::<i64>()
            .ok()?;
        return Some(Command::SeekBy {
            ms: i64::from(sign) * seconds * 1000,
        });
    }
    let (minutes, seconds) = rest.split_once(':')?;
    let minutes = digits(minutes)?.parse::<u64>().ok()?;
    let seconds = digits(seconds)
        .filter(|text| text.len() <= 2)?
        .parse::<u64>()
        .ok()?;
    if seconds > 59 {
        return None;
    }
    let ms = minutes
        .checked_mul(60)?
        .checked_add(seconds)?
        .checked_mul(1000)?;
    Some(Command::Seek { ms })
}

/// `+5` and `-5` are relative. On Android, `+5` is 5.
fn parse_volume(rest: &str) -> Option<Command> {
    let percent = |text| {
        digits(text)?
            .parse::<u8>()
            .ok()
            .filter(|percent| *percent <= 100)
    };
    match signed(rest) {
        Some((sign, rest)) => {
            let percent = i8::try_from(percent(rest)?).ok()?;
            Some(Command::ChangeVolume(sign * percent))
        }
        None => percent(rest).map(Command::SetVolume),
    }
}

/// The sign that `text` starts with, as 1 or -1, and what comes after it.
fn signed(text: &str) -> Option<(i8, &str)> {
    match text.as_bytes().first()? {
        b'+' => Some((1, &text[1..])),
        b'-' => Some((-1, &text[1..])),
        _ => None,
    }
}

/// Alone it opens mode 4; `add`, `ls` and `rm <n>` handle the folders. The `!` of `play`
/// goes after it or, as in the other commands, after the first word.
fn parse_library(rest: &str, force: bool) -> Result<Command, IshellError> {
    let words = split_words(rest);
    match words.as_slice() {
        [] => Ok(Command::SwitchMode(LIBRARY)),
        ["add", ..] => {
            // Not from `words`: a path may have two spaces in a row.
            let path = rest["add".len()..].trim();
            Ok(Command::AddRoot {
                path: (!path.is_empty()).then(|| path.to_owned()),
            })
        }
        ["ls"] => Ok(Command::ListRoots),
        ["play"] => Ok(Command::PlaySelection { force }),
        ["play!"] => Ok(Command::PlaySelection { force: true }),
        ["rm"] => Err(IshellError::ArgumentRequired("library rm".to_owned())),
        ["rm", number] if let Some(number) = parse_number(number) => {
            Ok(Command::RemoveRoot(number))
        }
        _ => Err(invalid("library", &words.join(" "))),
    }
}

/// Alone it opens mode 6. `offset +N` and `offset -N` are relative, `offset N` is
/// absolute, in ms.
fn parse_lyrics(rest: &str) -> Option<Command> {
    if rest.is_empty() {
        return Some(Command::SwitchMode(LYRICS));
    }
    let value = rest.strip_prefix("offset")?;
    let unsigned = value.trim_start();
    if unsigned.len() == value.len() {
        return None;
    }
    let (sign, relative, unsigned) = match unsigned.as_bytes().first()? {
        b'+' => (1, true, &unsigned[1..]),
        b'-' => (-1, true, &unsigned[1..]),
        _ => (1, false, unsigned),
    };
    let number = unsigned.strip_suffix("ms").unwrap_or(unsigned).trim_end();
    let ms = digits(number)
        .filter(|text| text.len() <= 6)?
        .parse::<i64>()
        .ok()?;
    Some(Command::LyricsOffset {
        ms: sign * ms,
        relative,
    })
}

fn parse_stats(rest: &str) -> Result<Command, IshellError> {
    let words = split_words(rest);
    let period = |period| {
        Ok(Command::Stats {
            period: Some(period),
            top: None,
        })
    };
    let top = |top| {
        Ok(Command::Stats {
            period: None,
            top: Some(top),
        })
    };
    match words.as_slice() {
        [] => Ok(Command::Stats {
            period: None,
            top: None,
        }),
        ["week"] => period(StatsPeriod::Week),
        ["month"] => period(StatsPeriod::Month),
        ["year"] => period(StatsPeriod::Year),
        ["all"] => period(StatsPeriod::All),
        ["top"] => Err(IshellError::ArgumentRequired("stats top".to_owned())),
        ["top", "artists"] => top(StatsTop::Artists),
        ["top", "albums"] => top(StatsTop::Albums),
        ["top", "tracks"] => top(StatsTop::Tracks),
        _ => Err(invalid("stats", &words.join(" "))),
    }
}

/// Whether the job exists is for the job list to say.
fn parse_kill(rest: &str) -> Result<Command, IshellError> {
    if rest.is_empty() {
        return Err(IshellError::ArgumentRequired("kill".to_owned()));
    }
    parse_number(rest)
        .map(Command::Kill)
        .ok_or_else(|| invalid("kill", rest))
}

/// The vim forms: `key=value`, `key?` or `key` to show it, and `all&` to restore
/// every default.
fn parse_set(rest: &str) -> Option<Command> {
    if rest == "all&" {
        return Some(Command::ResetConfig);
    }
    let (key, value) = match rest.split_once('=') {
        Some((key, value)) => (key.trim(), Some(value.trim())),
        None => (rest.strip_suffix('?').unwrap_or(rest).trim(), None),
    };
    if key.is_empty() || key.contains(char::is_whitespace) {
        return None;
    }
    let key = key.to_owned();
    Some(match value {
        Some(value) => Command::SetOption {
            key,
            value: value.to_owned(),
        },
        None => Command::QueryOption(key),
    })
}

fn split_words(text: &str) -> Vec<&str> {
    text.split([' ', '\t'])
        .filter(|word| !word.is_empty())
        .collect()
}

/// `text` if it is only digits: `parse` alone would also take a sign.
fn digits(text: &str) -> Option<&str> {
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())).then_some(text)
}

/// Up to `i32::MAX`, the limit on Android.
fn parse_number(text: &str) -> Option<u32> {
    digits(text)?.parse::<i32>().ok()?.try_into().ok()
}
