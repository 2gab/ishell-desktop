// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `state.toml`: what a restart keeps and the database has no place for. It is of this
//! machine, and doesn't go in an export.

use ishell_proto::event::Repeat;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub volume: u8,
    pub repeat: Repeat,
    pub shuffle: bool,
    /// The queue item that was playing. It starts again from the beginning, and only when
    /// someone asks.
    pub item: Option<String>,
    /// The loose queue was changed by hand: it is lost if it is not saved.
    pub edited: bool,
    /// The short hash of the commit in the loose queue.
    pub commit: Option<String>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            volume: 100,
            repeat: Repeat::Off,
            shuffle: false,
            item: None,
            edited: false,
            commit: None,
        }
    }
}

impl Saved {
    /// `None` if there is nothing that can be read in `text`.
    pub fn read(text: &str) -> Option<Self> {
        let mut saved: Self = toml::from_str(text).ok()?;
        saved.volume = saved.volume.min(100);
        Some(saved)
    }

    /// The ids and the hashes are letters and digits, with nothing to escape.
    pub fn write(&self) -> String {
        let repeat = match self.repeat {
            Repeat::Off => "off",
            Repeat::All => "all",
            Repeat::One => "one",
        };
        let mut text = format!(
            "# Gravado pelo ishelld.\nvolume = {}\nrepeat = \"{repeat}\"\nshuffle = {}\nedited = {}\n",
            self.volume, self.shuffle, self.edited
        );
        for (key, value) in [("item", &self.item), ("commit", &self.commit)] {
            if let Some(value) = value {
                text += &format!("{key} = \"{value}\"\n");
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read() {
        let saved = Saved {
            volume: 70,
            repeat: Repeat::One,
            shuffle: true,
            item: Some("01JF".to_owned()),
            edited: true,
            commit: Some("a1f3c".to_owned()),
        };
        for saved in [saved, Saved::default()] {
            assert_eq!(Saved::read(&saved.write()), Some(saved));
        }
    }

    #[test]
    fn what_is_missing_has_its_default_and_what_is_wrong_is_nothing() {
        assert_eq!(Saved::read(""), Some(Saved::default()));
        assert_eq!(Saved::read("volume = 200\nnew = 1\n").unwrap().volume, 100);
        assert_eq!(Saved::read("volume = \"x\"\n"), None);
        assert_eq!(Saved::read("volume"), None);
    }
}
