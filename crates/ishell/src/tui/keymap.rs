// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What each key does: `assets/keymap.toml`, and the changes in the user's own.

use std::collections::BTreeMap;

use ishell_view::mode::Mode;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use toml::{Table, Value};

const DEFAULT: &str = include_str!("../../assets/keymap.toml");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// A command, without the `:`.
    Run(String),
    Command,
    NextMode,
    PreviousMode,
    Quit,
    /// In a list.
    Move(Move),
    /// The main thing to do with what is selected.
    Open,
    Filter,
    AddTo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Down,
    Up,
    PageDown,
    PageUp,
    First,
    Last,
    Back,
    NextPane,
    PreviousPane,
}

/// The actions that are not a command, by the name they have in the file.
const ACTIONS: [(&str, Action); 16] = [
    ("command", Action::Command),
    ("next-mode", Action::NextMode),
    ("previous-mode", Action::PreviousMode),
    ("quit", Action::Quit),
    ("down", Action::Move(Move::Down)),
    ("up", Action::Move(Move::Up)),
    ("page-down", Action::Move(Move::PageDown)),
    ("page-up", Action::Move(Move::PageUp)),
    ("first", Action::Move(Move::First)),
    ("last", Action::Move(Move::Last)),
    ("back", Action::Move(Move::Back)),
    ("next-pane", Action::Move(Move::NextPane)),
    ("previous-pane", Action::Move(Move::PreviousPane)),
    ("open", Action::Open),
    ("filter", Action::Filter),
    ("add-to", Action::AddTo),
];

/// The keys of one mode, and the ones of all of them.
const SECTIONS: [(&str, Option<Mode>); 7] = [
    ("normal", None),
    ("player", Some(Mode::Player)),
    ("library", Some(Mode::Library)),
    ("playlist", Some(Mode::Playlist)),
    ("lyrics", Some(Mode::Lyrics)),
    ("stats", Some(Mode::Stats)),
    ("config", Some(Mode::Config)),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Action(Action),
    /// The keys so far start a longer sequence.
    More,
    Nothing,
}

#[derive(Debug, Clone)]
pub struct Keymap {
    /// In the order of [`SECTIONS`].
    sections: [BTreeMap<String, Action>; SECTIONS.len()],
}

impl Default for Keymap {
    fn default() -> Self {
        let mut keymap = Self {
            sections: Default::default(),
        };
        let problems = keymap.change(DEFAULT);
        assert!(problems.is_empty(), "{problems:?}");
        keymap
    }
}

impl Keymap {
    /// Changes the keys that `text` has, and says what is wrong with the others.
    pub fn change(&mut self, text: &str) -> Vec<String> {
        let document = match text.parse::<Table>() {
            Ok(document) => document,
            Err(error) => {
                let start = error.span().map_or(0, |span| span.start);
                let line = text.get(..start).unwrap_or("").matches('\n').count() + 1;
                return vec![format!("linha {line}")];
            }
        };
        let mut problems = Vec::new();
        for (section, keys) in document {
            let known = SECTIONS.iter().position(|(name, _)| *name == section);
            let (Some(at), Value::Table(keys)) = (known, keys) else {
                problems.push(format!("{section} desconhecido"));
                continue;
            };
            for (keys, action) in keys {
                if !keys.split(' ').all(is_key) {
                    problems.push(format!("tecla inválida: {keys}"));
                    continue;
                }
                let action = match action.as_str() {
                    Some("none") => {
                        self.sections[at].remove(&keys);
                        continue;
                    }
                    Some(line) if line.starts_with(':') => Some(Action::Run(line[1..].to_owned())),
                    name => {
                        let mut actions = ACTIONS.into_iter();
                        let action = actions.find(|(known, _)| Some(*known) == name);
                        action.map(|(_, action)| action)
                    }
                };
                let Some(action) = action else {
                    problems.push(format!("{keys}: ação desconhecida"));
                    continue;
                };
                self.sections[at].insert(keys, action);
            }
        }
        problems
    }

    /// What the keys do in this mode, whose own come before the ones of all.
    pub fn find(&self, mode: Mode, keys: &str) -> Found {
        let sections = || {
            let sections = SECTIONS.iter().zip(&self.sections).rev();
            let here = sections.filter(|((_, of), _)| of.is_none_or(|of| of == mode));
            here.map(|(_, section)| section)
        };
        if let Some(action) = sections().find_map(|section| section.get(keys)) {
            return Found::Action(action.clone());
        }
        let start = format!("{keys} ");
        if sections()
            .flat_map(BTreeMap::keys)
            .any(|keys| keys.starts_with(&start))
        {
            Found::More
        } else {
            Found::Nothing
        }
    }

    #[cfg(test)]
    pub fn all(&self) -> impl Iterator<Item = (Option<Mode>, &str, &Action)> {
        let sections = SECTIONS.iter().zip(&self.sections);
        sections.flat_map(|((_, mode), section)| {
            let keys = section.iter();
            keys.map(|(keys, action)| (*mode, keys.as_str(), action))
        })
    }
}

const NAMED: [(KeyCode, &str); 17] = [
    (KeyCode::Char(' '), "space"),
    (KeyCode::Enter, "enter"),
    (KeyCode::Tab, "tab"),
    (KeyCode::BackTab, "backtab"),
    (KeyCode::Backspace, "backspace"),
    (KeyCode::Delete, "delete"),
    (KeyCode::Insert, "insert"),
    (KeyCode::Esc, "esc"),
    (KeyCode::Up, "up"),
    (KeyCode::Down, "down"),
    (KeyCode::Left, "left"),
    (KeyCode::Right, "right"),
    (KeyCode::Home, "home"),
    (KeyCode::End, "end"),
    (KeyCode::PageUp, "pageup"),
    (KeyCode::PageDown, "pagedown"),
    (KeyCode::F(1), "f1"),
];

/// How the key is written in the keymap.
pub fn name(key: KeyEvent) -> Option<String> {
    let name = match key.code {
        KeyCode::F(number) => format!("f{number}"),
        code => match NAMED.iter().find(|(named, _)| *named == code) {
            Some((_, name)) => (*name).to_owned(),
            None => code.as_char()?.to_string(),
        },
    };
    // Shift is already in the character.
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let modifiers = [(ctrl, "ctrl+"), (alt, "alt+")];
    let modifiers = modifiers.map(|(on, name)| if on { name } else { "" });
    Some(modifiers.concat() + &name)
}

fn is_key(name: &str) -> bool {
    let name = name.strip_prefix("ctrl+").unwrap_or(name);
    let name = name.strip_prefix("alt+").unwrap_or(name);
    let function = name.strip_prefix('f').and_then(|n| n.parse::<u8>().ok());
    name.chars().count() == 1
        || function.is_some_and(|number| (1..=12).contains(&number))
        || NAMED.iter().any(|(_, named)| *named == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_has_the_name_of_the_file() {
        let key = |code, modifiers| name(KeyEvent::new(code, modifiers)).unwrap();
        let none = KeyModifiers::NONE;
        assert_eq!(key(KeyCode::Char('T'), KeyModifiers::SHIFT), "T");
        assert_eq!(key(KeyCode::Char('c'), KeyModifiers::CONTROL), "ctrl+c");
        assert_eq!(key(KeyCode::Char(' '), none), "space");
        assert_eq!(key(KeyCode::F(5), none), "f5");
        for name in ["g", "?", "+", "ctrl++", "ctrl+alt+x", "f12", "space"] {
            assert!(is_key(name), "{name}");
        }
        for name in ["", "gt", "f13", "ctrl+", "Space"] {
            assert!(!is_key(name), "{name}");
        }
    }

    #[test]
    fn every_key_is_in_the_docs() {
        let docs = include_str!("../../../../docs/keys.md");
        for (_, keys, action) in Keymap::default().all() {
            assert!(docs.contains(&format!("`{keys}`")), "{keys}");
            // The modes are there by their keys alone.
            if let Action::Run(line) = action
                && line != keys
            {
                assert!(docs.contains(&format!("`:{line}`")), "{line}");
            }
        }
    }

    #[test]
    fn a_sequence_waits_for_the_next_key() {
        let keymap = Keymap::default();
        let find = |keys| keymap.find(Mode::Home, keys);
        assert_eq!(find("g"), Found::More);
        assert_eq!(find("g t"), Found::Action(Action::NextMode));
        assert_eq!(find("g x"), Found::Nothing);
        assert_eq!(find("2"), Found::Action(Action::Run("2".into())));
    }

    #[test]
    fn a_mode_has_keys_of_its_own() {
        let mut keymap = Keymap::default();
        let run = |line: &str| Found::Action(Action::Run(line.to_owned()));
        assert_eq!(keymap.find(Mode::Playlist, "d"), run("rm"));
        assert_eq!(keymap.find(Mode::Library, "d"), Found::Nothing);
        assert_eq!(keymap.find(Mode::Library, "space"), run("toggle"));
        let text = "[playlist]\n\"space\" = \":stop\"\n\"d\" = \"none\"";
        assert!(keymap.change(text).is_empty());
        assert_eq!(keymap.find(Mode::Playlist, "space"), run("stop"));
        assert_eq!(keymap.find(Mode::Library, "space"), run("toggle"));
        assert_eq!(keymap.find(Mode::Playlist, "d"), Found::Nothing);
    }

    #[test]
    fn the_user_changes_only_what_they_write() {
        let mut keymap = Keymap::default();
        let text = r#"
            [normal]
            "q" = "none"
            "f5" = ":scan"
            "gt" = "quit"
            "x" = "explode"
            [visual]
        "#;
        let problems = keymap.change(text);
        let expected = [
            "tecla inválida: gt",
            "x: ação desconhecida",
            "visual desconhecido",
        ];
        assert_eq!(problems, expected);
        let find = |keys| keymap.find(Mode::Home, keys);
        assert_eq!(find("q"), Found::Nothing);
        let scan = Action::Run("scan".to_owned());
        assert_eq!(find("f5"), Found::Action(scan));
        assert_eq!(find(":"), Found::Action(Action::Command));
        assert_eq!(keymap.change("[normal]\n\"a\n"), ["linha 2"]);
    }
}
