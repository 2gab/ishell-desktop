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

    /// By how loud it is. A speaker with no waves looks as if it were muted.
    pub fn volume(self, percent: u8) -> &'static str {
        match (self, percent) {
            (Self::Ascii, _) => "vol",
            (Self::Nerd, 0) => "\u{f075f}",
            (Self::Nerd, ..50) => "\u{f0580}",
            (Self::Nerd, _) => "\u{f057e}",
            (Self::Unicode, 0) => "🔇",
            (Self::Unicode, ..50) => "🔉",
            (Self::Unicode, _) => "🔊",
        }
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

    /// The button that plays or, while it plays, the one that pauses.
    pub fn toggle(self, playing: bool) -> &'static str {
        match (self, playing) {
            (Self::Nerd, true) => "\u{f03e4}",
            (Self::Nerd, false) => "\u{f040a}",
            (Self::Ascii, true) => "||",
            (_, true) => self.pause(),
            (_, false) => self.play(),
        }
    }

    /// Before the current track in the queue of the home.
    pub fn current(self) -> &'static str {
        self.pick("▮▮", "||")
    }

    /// Two columns of a dashed line.
    pub fn dash(self) -> &'static str {
        self.pick("╌╌", "- ")
    }

    pub fn stop(self) -> &'static str {
        self.pick("■", "#")
    }

    pub fn previous(self) -> &'static str {
        match self {
            Self::Nerd => "\u{f04ae}",
            Self::Unicode => "⏮",
            Self::Ascii => "|<",
        }
    }

    pub fn next(self) -> &'static str {
        match self {
            Self::Nerd => "\u{f04ad}",
            Self::Unicode => "⏭",
            Self::Ascii => ">|",
        }
    }

    pub fn shuffle(self) -> &'static str {
        self.pick("⇄", "shuffle")
    }

    pub fn repeat(self) -> &'static str {
        self.pick("↻", "repeat")
    }

    /// The upper half of a cell. ASCII has none.
    pub fn upper_half(self) -> Option<&'static str> {
        (self != Self::Ascii).then_some("▀")
    }

    /// A block of a meter, lit and not lit. Without the color, only ASCII tells them apart.
    pub fn blocks(self) -> [&'static str; 2] {
        if self == Self::Ascii {
            ["#", "-"]
        } else {
            ["■"; 2]
        }
    }

    /// Before an artist or an album with the current track.
    pub fn bullet(self) -> &'static str {
        self.pick("•", ".")
    }

    /// Before the current line of the lyrics, in the home.
    pub fn pointer(self) -> &'static str {
        self.pick("▸", ">")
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

    /// A cell filled from below, by eighths of it. ASCII has three heights.
    pub fn eighths(self, filled: usize) -> &'static str {
        const BLOCKS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
        match (self, filled) {
            (Self::Ascii, 0) => " ",
            (Self::Ascii, 1..=2) => ".",
            (Self::Ascii, 3..=5) => ":",
            (Self::Ascii, _) => "#",
            _ => BLOCKS[filled.min(8)],
        }
    }

    /// A cell with these dots, of the 2×4 of a braille character. ASCII says how many.
    pub fn dots(self, dots: u8) -> String {
        let count = dots.count_ones() as usize;
        match self {
            _ if dots == 0 => " ".to_owned(),
            Self::Ascii => self.eighths(count).to_owned(),
            _ => char::from_u32(0x2800 + u32::from(dots)).map_or(String::new(), String::from),
        }
    }

    /// What isn't known.
    pub fn nothing(self) -> &'static str {
        self.pick("—", "-")
    }

    /// The tag is there.
    pub fn tagged(self) -> &'static str {
        self.pick("✓ tag", "tag")
    }

    pub fn star(self) -> &'static str {
        self.pick("·", ".")
    }

    /// Between the things that the sound goes through.
    pub fn then(self) -> &'static str {
        self.pick("→", ">")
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

    #[test]
    fn only_a_volume_of_zero_looks_muted() {
        for glyphs in [Glyphs::Unicode, Glyphs::Nerd] {
            let [mute, low, high] = [0, 1, 50].map(|percent| glyphs.volume(percent));
            assert!(mute != low && low != high && mute != high);
            assert_eq!((glyphs.volume(49), glyphs.volume(100)), (low, high));
        }
        assert_eq!(Glyphs::Ascii.volume(0), "vol");
    }
}
