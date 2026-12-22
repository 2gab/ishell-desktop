// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What each key does: `assets/keymap.toml`, and the changes in the user's own.

use std::collections::BTreeMap;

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Action(Action),
    /// The keys so far start a longer sequence.
    More,
    Nothing,
}

#[derive(Debug, Clone)]
pub struct Keymap {
    keys: BTreeMap<String, Action>,
}

impl Default for Keymap {
    fn default() -> Self {
        let mut keymap = Self {
            keys: BTreeMap::new(),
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
            let (true, Value::Table(keys)) = (section == "normal", keys) else {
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
                        self.keys.remove(&keys);
                        continue;
                    }
                    Some("command") => Action::Command,
                    Some("next-mode") => Action::NextMode,
                    Some("previous-mode") => Action::PreviousMode,
                    Some("quit") => Action::Quit,
                    Some(line) if line.starts_with(':') => Action::Run(line[1..].to_owned()),
                    _ => {
                        problems.push(format!("{keys}: ação desconhecida"));
                        continue;
                    }
                };
                self.keys.insert(keys, action);
            }
        }
        problems
    }

    pub fn find(&self, keys: &str) -> Found {
        if let Some(action) = self.keys.get(keys) {
            return Found::Action(action.clone());
        }
        let start = format!("{keys} ");
        if self.keys.keys().any(|keys| keys.starts_with(&start)) {
            Found::More
        } else {
            Found::Nothing
        }
    }

    #[cfg(test)]
    pub fn all(&self) -> impl Iterator<Item = (&str, &Action)> {
        self.keys
            .iter()
            .map(|(keys, action)| (keys.as_str(), action))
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
    fn a_sequence_waits_for_the_next_key() {
        let keymap = Keymap::default();
        assert_eq!(keymap.find("g"), Found::More);
        assert_eq!(keymap.find("g t"), Found::Action(Action::NextMode));
        assert_eq!(keymap.find("g x"), Found::Nothing);
        assert_eq!(keymap.find("2"), Found::Action(Action::Run("2".into())));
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
        assert_eq!(keymap.find("q"), Found::Nothing);
        let scan = Action::Run("scan".to_owned());
        assert_eq!(keymap.find("f5"), Found::Action(scan));
        assert_eq!(keymap.find(":"), Found::Action(Action::Command));
        assert_eq!(keymap.change("[normal]\n\"a\n"), ["linha 2"]);
    }
}
