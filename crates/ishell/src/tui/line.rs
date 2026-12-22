// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The line where a command is typed, with its history and Tab.

use ishell_proto::command::spec::CommandSpec;
use ishell_proto::config::THEMES;
use ishell_view::bars::Typing;

/// How many commands the history has.
const REMEMBERED: usize = 200;

#[derive(Debug, Clone, Default)]
pub struct CommandLine {
    text: String,
    /// In bytes, always between two characters.
    cursor: usize,
    /// Which one of the history is shown, and what was typed before going there.
    past: Option<(usize, String)>,
    completion: Option<Completion>,
}

#[derive(Debug, Clone)]
struct Completion {
    options: Vec<String>,
    /// The one in the line.
    at: usize,
}

impl CommandLine {
    pub fn new(text: impl Into<String>) -> Self {
        let mut line = Self::default();
        line.replace(text.into());
        line
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn typing(&self) -> Typing {
        let (before, after) = self.text.split_at(self.cursor);
        Typing {
            before: before.to_owned(),
            after: after.to_owned(),
            filter: false,
        }
    }

    fn replace(&mut self, text: String) {
        self.cursor = text.len();
        self.text = text;
    }

    fn edited(&mut self) {
        self.past = None;
        self.completion = None;
    }

    pub fn insert(&mut self, text: &str) {
        self.edited();
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
    }

    /// Deletes from the cursor to where `to` says.
    pub fn delete(&mut self, to: Motion) {
        self.edited();
        let end = self.target(to);
        let (start, end) = (self.cursor.min(end), self.cursor.max(end));
        self.text.replace_range(start..end, "");
        self.cursor = start;
    }

    pub fn go(&mut self, to: Motion) {
        self.completion = None;
        self.cursor = self.target(to);
    }

    fn target(&self, to: Motion) -> usize {
        let (before, after) = self.text.split_at(self.cursor);
        let last = |text: &str| text.chars().next_back().map_or(0, char::len_utf8);
        match to {
            Motion::Left => self.cursor - last(before),
            Motion::Right => self.cursor + after.chars().next().map_or(0, char::len_utf8),
            Motion::Start => 0,
            Motion::End => self.text.len(),
            Motion::Word => {
                let word = before.trim_end();
                word.rfind(' ').map_or(0, |space| space + 1)
            }
        }
    }

    /// Goes to the previous command of the history.
    pub fn older(&mut self, history: &History) {
        let (at, draft) = match self.past.take() {
            Some((at, draft)) => (at.saturating_sub(1), draft),
            None if history.0.is_empty() => return,
            None => (history.0.len() - 1, self.text.clone()),
        };
        self.replace(history.0[at].clone());
        self.completion = None;
        self.past = Some((at, draft));
    }

    /// Goes back towards what was being typed.
    pub fn newer(&mut self, history: &History) {
        let Some((at, draft)) = self.past.take() else {
            return;
        };
        self.completion = None;
        if let Some(line) = history.0.get(at + 1) {
            self.replace(line.clone());
            self.past = Some((at + 1, draft));
        } else {
            self.replace(draft);
        }
    }

    /// Completes what is before the cursor. Again, goes to the next option or, with
    /// `back`, to the previous one.
    pub fn complete(&mut self, commands: &[CommandSpec], back: bool) {
        let completion = match self.completion.take() {
            Some(Completion { options, at }) => {
                let step = if back { options.len() - 1 } else { 1 };
                let at = (at + step) % options.len();
                Completion { options, at }
            }
            None => {
                let options = options(&self.text[..self.cursor], commands);
                if options.is_empty() {
                    return;
                }
                let at = if back { options.len() - 1 } else { 0 };
                Completion { options, at }
            }
        };
        let after = self.text.split_off(self.cursor);
        self.replace(completion.options[completion.at].clone());
        self.text.push_str(&after);
        self.past = None;
        self.completion = Some(completion);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Start,
    End,
    /// The start of the word before the cursor.
    Word,
}

/// The names in the table that start with what was typed, and then the aliases. The one
/// that is already whole comes first. After `theme` and `set theme=`, the themes.
fn options(typed: &str, commands: &[CommandSpec]) -> Vec<String> {
    let typed = typed.trim_start();
    for start in ["theme ", "set theme="] {
        if let Some(name) = typed.strip_prefix(start) {
            let themes = THEMES.iter().filter(|theme| theme.starts_with(name));
            return themes.map(|theme| format!("{start}{theme}")).collect();
        }
    }
    let commands = || commands.iter().filter(|spec| spec.available);
    let names = commands().map(|spec| &spec.name);
    let aliases = commands().flat_map(|spec| &spec.aliases);
    // `:2` is shorter than any completion.
    let aliases = aliases.filter(|alias| alias.len() > 1);
    let found = names.chain(aliases).filter(|name| name.starts_with(typed));
    let mut found: Vec<_> = found.cloned().collect();
    found.sort_by_key(|name| name != typed);
    found
}

#[derive(Debug, Clone, Default)]
pub struct History(Vec<String>);

impl History {
    /// The same command twice is kept once, as the last.
    pub fn add(&mut self, line: &str) {
        self.0.retain(|old| old != line);
        self.0.push(line.to_owned());
        let extra = self.0.len().saturating_sub(REMEMBERED);
        self.0.drain(..extra);
    }
}

#[cfg(test)]
mod tests {
    use ishell_proto::command::spec::commands;

    use super::*;

    #[test]
    fn it_edits_between_characters() {
        let mut line = CommandLine::new("branch ação");
        line.go(Motion::Left);
        line.delete(Motion::Left);
        assert_eq!(line.text(), "branch aço");
        line.insert("ú");
        assert_eq!(line.text(), "branch açúo");
        line.delete(Motion::Right);
        assert_eq!(line.typing().before, "branch açú");
        line.delete(Motion::Word);
        assert_eq!(line.text(), "branch ");
        line.delete(Motion::Word);
        line.delete(Motion::Left);
        assert_eq!(line.text(), "");
    }

    #[test]
    fn the_history_keeps_what_was_being_typed() {
        let mut history = History::default();
        for text in ["play", "vol 70", "play"] {
            history.add(text);
        }
        let mut line = CommandLine::new("se");
        line.newer(&history);
        let mut texts = Vec::new();
        for _ in 0..3 {
            line.older(&history);
            texts.push(line.text().to_owned());
        }
        for _ in 0..2 {
            line.newer(&history);
            texts.push(line.text().to_owned());
        }
        assert_eq!(texts, ["play", "vol 70", "vol 70", "play", "se"]);
    }

    #[test]
    fn tab_goes_through_the_table() {
        let complete = |text: &str, times: usize| {
            let mut line = CommandLine::new(text);
            (0..times).for_each(|_| line.complete(commands(), false));
            line.text().to_owned()
        };
        assert_eq!(complete("sh", 1), "shuffle");
        assert_eq!(complete("sh", 2), "shutdown");
        assert_eq!(complete("sh", 3), "shuffle");
        assert_eq!(complete("library a", 1), "library add");
        assert_eq!(complete("lib a", 1), "lib add");
        assert_eq!(complete("set theme=g", 1), "set theme=gruvbox");
        assert_eq!(complete("theme ", 2), "theme tokyonight");
        assert_eq!(complete("zzz", 1), "zzz");
        // It exists only on Android.
        assert_eq!(complete("unl", 1), "unl");

        let mut line = CommandLine::new("s");
        line.complete(commands(), false);
        let first = line.text().to_owned();
        line.complete(commands(), true);
        assert_ne!(line.text(), first);
        line.complete(commands(), false);
        assert_eq!(line.text(), first);
        // Every command that can be run is reached by its own name.
        for spec in commands().iter().filter(|spec| spec.available) {
            assert_eq!(complete(&spec.name, 1), spec.name);
        }
    }
}
