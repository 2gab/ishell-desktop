// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The symbols, by what the font of the terminal has: `[desktop] glyphs`.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Glyphs {
    /// Works with any font.
    #[default]
    Unicode,
    /// A Nerd Font, with the arrows of powerline.
    Nerd,
    Ascii,
}

impl Glyphs {
    /// From the value in the config. An unknown one is the default.
    pub fn named(name: &str) -> Self {
        match name {
            "nerd" => Self::Nerd,
            "ascii" => Self::Ascii,
            _ => Self::Unicode,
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

    /// Before an artist or an album with the current track.
    pub fn bullet(self) -> &'static str {
        self.pick("•", ".")
    }

    /// Before what was taken out of the queue.
    pub fn minus(self) -> &'static str {
        self.pick("−", "-")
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

    /// The ends of a bar that is the top of a box: they start and end in the middle of the
    /// cell, where the lines of the border are.
    pub fn bar_ends(self) -> [&'static str; 2] {
        if self == Self::Ascii {
            ["|"; 2]
        } else {
            ["▐", "▌"]
        }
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

#[cfg(test)]
mod tests {
    use ishell_proto::config::GLYPHS;

    use super::*;

    #[test]
    fn the_default_is_the_one_of_the_config() {
        assert_eq!(
            GLYPHS.map(Glyphs::named),
            [Glyphs::Unicode, Glyphs::Nerd, Glyphs::Ascii]
        );
        assert_eq!(Glyphs::named(GLYPHS[0]), Glyphs::default());
    }
}
