// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The modes, numbered as on Android: `5` and `9` are for later.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Home,
    Player,
    Playlist,
    Library,
    Lyrics,
    Monitor,
    Stats,
    Config,
}

impl Mode {
    /// In the order of the tabs.
    pub const ALL: [Self; 8] = [
        Self::Home,
        Self::Player,
        Self::Playlist,
        Self::Library,
        Self::Lyrics,
        Self::Monitor,
        Self::Stats,
        Self::Config,
    ];

    /// What opens it after the `:`, and its key.
    pub fn key(self) -> &'static str {
        match self {
            Self::Home => "1",
            Self::Player => "2",
            Self::Playlist => "3",
            Self::Library => "4",
            Self::Lyrics => "6",
            Self::Monitor => "7",
            Self::Stats => "8",
            Self::Config => "c",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Player => "player",
            Self::Playlist => "playlist",
            Self::Library => "library",
            Self::Lyrics => "lyrics",
            Self::Monitor => "monitor",
            Self::Stats => "stats",
            Self::Config => "config",
        }
    }

    /// The stage of `docs/roadmap.md` that brings what the mode shows, if it isn't here yet.
    pub fn stage(self) -> Option<&'static str> {
        match self {
            Self::Home | Self::Playlist | Self::Library => None,
            Self::Player => Some("D10"),
            Self::Lyrics => Some("D12"),
            Self::Monitor => Some("D11"),
            Self::Stats => Some("D14"),
            Self::Config => Some("D15"),
        }
    }

    /// `steps` tabs to the right or, when negative, to the left, going around.
    #[must_use]
    pub fn step(self, steps: isize) -> Self {
        let count = Self::ALL.len() as isize;
        let at = Self::ALL.iter().position(|mode| *mode == self);
        let at = at.unwrap_or_default() as isize + steps;
        Self::ALL[at.rem_euclid(count) as usize]
    }
}
