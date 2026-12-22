// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The symbols, by what the font of the terminal has: `[desktop] glyphs`.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Glyphs {
    /// A Nerd Font, with the arrows of powerline.
    #[default]
    Nerd,
    Unicode,
    Ascii,
}

impl Glyphs {
    /// From the value in the config. An unknown one is the default.
    pub fn named(name: &str) -> Self {
        match name {
            "unicode" => Self::Unicode,
            "ascii" => Self::Ascii,
            _ => Self::Nerd,
        }
    }

    fn pick(self, unicode: &'static str, ascii: &'static str) -> &'static str {
        if self == Self::Ascii { ascii } else { unicode }
    }

    /// Ends a segment of the modeline on the left side.
    pub fn arrow_right(self) -> &'static str {
        match self {
            Self::Nerd => "\u{e0b0}",
            Self::Unicode => "▶",
            Self::Ascii => ">",
        }
    }

    /// Starts a segment of the modeline on the right side.
    pub fn arrow_left(self) -> &'static str {
        match self {
            Self::Nerd => "\u{e0b2}",
            Self::Unicode => "◀",
            Self::Ascii => "<",
        }
    }

    pub fn branch(self) -> &'static str {
        self.pick("⎇", "git:")
    }

    pub fn scan(self) -> &'static str {
        self.pick("⟳", "~")
    }

    pub fn volume(self) -> &'static str {
        self.pick("🔈", "vol")
    }

    /// The state of the daemon, and the current option of a picker.
    pub fn dot(self) -> &'static str {
        self.pick("●", "*")
    }

    pub fn play(self) -> &'static str {
        self.pick("▶", ">")
    }

    pub fn pause(self) -> &'static str {
        self.pick("⏸", "=")
    }

    pub fn stop(self) -> &'static str {
        self.pick("■", "#")
    }

    pub fn ellipsis(self) -> &'static str {
        self.pick("…", "...")
    }

    pub fn close(self) -> &'static str {
        self.pick("✕", "x")
    }

    /// Before the filter of a picker.
    pub fn prompt(self) -> &'static str {
        self.pick("›", ">")
    }

    pub fn enter(self) -> &'static str {
        self.pick("⏎", "enter")
    }

    /// One row of a scroll bar.
    pub fn scroll(self) -> &'static str {
        self.pick("█", "#")
    }

    pub fn horizontal(self) -> &'static str {
        self.pick("─", "-")
    }

    pub fn vertical(self) -> &'static str {
        self.pick("│", "|")
    }

    /// Top left, top right, bottom left and bottom right.
    pub fn corners(self) -> [&'static str; 4] {
        if self == Self::Ascii {
            ["+"; 4]
        } else {
            ["┌", "┐", "└", "┘"]
        }
    }
}
