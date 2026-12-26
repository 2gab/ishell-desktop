// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The themes: every color on the screen is a [`Token`] of one of them. The values are
//! the ones of ishell-android, in `assets/themes`.

use std::sync::LazyLock;

use ishell_proto::config::THEMES;
use serde::Deserialize;

/// What a color is for (`docs/design.md` §2 of ishell-android).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Token {
    Bg,
    /// The background of the panes: 80% of the `panel` of the theme over `Bg`, because a
    /// terminal has no transparency.
    Panel,
    /// The `panel` of the theme as it is, for what covers the screen.
    PanelOpaque,
    Border,
    Surface,
    Fg,
    Dim,
    /// Only for decoration: it has less contrast than text needs.
    Faint,
    Accent,
    Accent2,
    Deep,
    DeepDark,
    /// Only for the selected item.
    Selection,
    SelectionText,
    Warn,
    Ok,
    Err,
    /// The background of the tab bar, the modeline and the echo.
    Bar,
    /// The segment of the nick, in the modeline.
    UserSegment,
    /// The segments of the playlist and of the daemon, in the modeline.
    SurfaceSegment,
    /// The background of the main button: a little of `Accent` over `Panel`.
    AccentPanel,
    /// The same for the button of the player, a little stronger.
    Button,
    /// The last two waves of the logo, each fainter than the one before. The first is `Accent2`.
    Wave2,
    Wave3,
    /// The visualizer, by how far up it is, from 0 to 100: `Deep`, `Accent` and `Accent2`.
    Level(u8),
    /// The same behind the panes, with 45% of it over `Bg`.
    FaintLevel(u8),
    /// The bars behind the player, of one color and barely there.
    Ghost,
    /// The mountains, from the farthest.
    Far,
    Middle,
    Near,
    Star,
    /// Of no theme: a pixel of a cover.
    Exact(Rgb),
}

/// The palette of a theme, as in the strip of the home on Android.
pub const SAMPLE: [Token; 8] = [
    Token::PanelOpaque,
    Token::Border,
    Token::Dim,
    Token::Fg,
    Token::Accent,
    Token::Accent2,
    Token::Deep,
    Token::Selection,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct Rgb(pub u8, pub u8, pub u8);

impl TryFrom<String> for Rgb {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.strip_prefix('#')
            .filter(|digits| digits.len() == 6)
            .and_then(|digits| u32::from_str_radix(digits, 16).ok())
            .map(|color| Self((color >> 16) as u8, (color >> 8) as u8, color as u8))
            .ok_or_else(|| format!("{text} is not a color"))
    }
}

impl Rgb {
    /// This color with `opacity` (0 to 1) over another.
    #[must_use]
    pub fn over(self, under: Self, opacity: f64) -> Self {
        let mix = |over: u8, under: u8| {
            (f64::from(over) * opacity + f64::from(under) * (1.0 - opacity)).round() as u8
        };
        Self(
            mix(self.0, under.0),
            mix(self.1, under.1),
            mix(self.2, under.2),
        )
    }

    /// The contrast of WCAG 2, from 1 to 21.
    pub fn contrast(self, other: Self) -> f64 {
        let (one, other) = (self.luminance(), other.luminance());
        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }

    pub(crate) fn luminance(self) -> f64 {
        let linear = |channel: u8| {
            let channel = f64::from(channel) / 255.0;
            if channel <= 0.03928 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.0) + 0.7152 * linear(self.1) + 0.0722 * linear(self.2)
    }

    /// The nearest of the 256 colors that is the same in every terminal: the first 16 are
    /// left out, because each terminal has its own.
    pub fn to_256(self) -> u8 {
        const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
        let cube = (0..216u8).map(|index| {
            let step = |of: u8| STEPS[usize::from(of % 6)];
            let color = Self(step(index / 36), step(index / 6), step(index));
            (16 + index, color)
        });
        let grays = (0..24u8).map(|index| {
            let gray = 8 + 10 * index;
            (232 + index, Self(gray, gray, gray))
        });
        let distance = |color: Self| {
            let of = |a: u8, b: u8| i32::from(a.abs_diff(b)).pow(2);
            of(self.0, color.0) + of(self.1, color.1) + of(self.2, color.2)
        };
        cube.chain(grays)
            .min_by_key(|(_, color)| distance(*color))
            .map_or(16, |(index, _)| index)
    }
}

/// The file of a theme.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Colors {
    bg: Rgb,
    panel: Rgb,
    border: Rgb,
    surface: Rgb,
    fg: Rgb,
    dim: Rgb,
    faint: Rgb,
    accent: Rgb,
    accent2: Rgb,
    deep: Rgb,
    deep_dark: Rgb,
    selection: Rgb,
    selection_text: Rgb,
    warn: Rgb,
    ok: Rgb,
    err: Rgb,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Theme {
    pub name: &'static str,
    colors: Colors,
}

static ALL: LazyLock<Vec<Theme>> = LazyLock::new(|| {
    let files = [
        include_str!("../assets/themes/ishell.toml"),
        include_str!("../assets/themes/tokyonight.toml"),
        include_str!("../assets/themes/gruvbox.toml"),
        include_str!("../assets/themes/catppuccin.toml"),
        include_str!("../assets/themes/nord.toml"),
        include_str!("../assets/themes/dracula.toml"),
        include_str!("../assets/themes/matrix.toml"),
        include_str!("../assets/themes/discovery.toml"),
    ];
    let theme = |(name, text)| Theme {
        name,
        colors: toml::from_str(text).unwrap_or_else(|error| panic!("{name}: {error}")),
    };
    THEMES.into_iter().zip(files).map(theme).collect()
});

impl Theme {
    /// Every theme, in the order of the picker. The first is the default.
    pub fn all() -> &'static [Self] {
        &ALL
    }

    pub fn named(name: &str) -> Option<&'static Self> {
        ALL.iter().find(|theme| theme.name == name)
    }

    pub fn color(&self, token: Token) -> Rgb {
        let colors = &self.colors;
        match token {
            Token::Bg => colors.bg,
            Token::Panel => colors.panel.over(colors.bg, 0.8),
            Token::PanelOpaque => colors.panel,
            Token::Border => colors.border,
            Token::Surface => colors.surface,
            Token::Fg => colors.fg,
            Token::Dim => colors.dim,
            Token::Faint => colors.faint,
            Token::Accent => colors.accent,
            Token::Accent2 => colors.accent2,
            Token::Deep => colors.deep,
            Token::DeepDark => colors.deep_dark,
            Token::Selection => colors.selection,
            Token::SelectionText => colors.selection_text,
            Token::Warn => colors.warn,
            Token::Ok => colors.ok,
            Token::Err => colors.err,
            Token::Bar => colors.panel.over(colors.bg, 0.92),
            Token::UserSegment => self.darkened(colors.deep_dark, colors.fg),
            Token::SurfaceSegment => self.darkened(colors.surface, colors.ok),
            Token::AccentPanel => colors.accent.over(self.color(Token::Panel), 0.2),
            // As on the board.
            Token::Button if self.name == "ishell" => Rgb(0x13, 0x4e, 0x4a),
            Token::Button => colors.accent.over(self.color(Token::Panel), 0.28),
            Token::Ghost => colors.accent.over(colors.bg, 0.18),
            Token::Wave2 => colors.accent2.over(self.color(Token::Panel), 0.8),
            Token::Wave3 => colors.accent2.over(self.color(Token::Panel), 0.6),
            Token::Level(at) => {
                let (from, to, share) = if at < 50 {
                    (colors.deep, colors.accent, f64::from(at) / 50.0)
                } else {
                    let share = (f64::from(at) - 50.0) / 50.0;
                    (colors.accent, colors.accent2, share.min(1.0))
                };
                to.over(from, share)
            }
            Token::FaintLevel(at) => self.color(Token::Level(at)).over(colors.bg, 0.45),
            // In gruvbox, `deep_dark` is an olive that is no color for a mountain.
            Token::Far if self.name == "gruvbox" => colors.surface.over(colors.bg, 0.5),
            Token::Middle if self.name == "gruvbox" => colors.surface,
            Token::Near if self.name == "gruvbox" => colors.border,
            Token::Far => colors.deep_dark.over(colors.bg, 0.18),
            Token::Middle => colors.deep_dark.over(colors.bg, 0.35),
            Token::Near => colors.deep_dark.over(colors.bg, 0.55),
            Token::Star => colors.deep.over(colors.bg, 0.5),
            Token::Exact(color) => color,
        }
    }

    /// `fill` with just enough of `bg` for `text` to read on it. Most themes need none.
    fn darkened(&self, fill: Rgb, text: Rgb) -> Rgb {
        let bg = self.colors.bg;
        (0..10)
            .map(|step| fill.over(bg, 1.0 - f64::from(step) / 10.0))
            .find(|fill| text.contrast(*fill) >= 4.5)
            .unwrap_or(bg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The floors of `ThemeContrastTest` in ishell-android, and what only exists here.
    #[test]
    fn every_theme_can_be_read() {
        use Token::*;
        let floors = [
            (Fg, Bg, 7.0),
            (Dim, Bg, 4.5),
            (Faint, Bg, 3.0),
            (SelectionText, Selection, 4.5),
            (Accent, Bg, 4.5),
            (Err, Bg, 4.5),
            (Warn, Bg, 4.5),
            (Dim, Bar, 4.5),
            (Err, Bar, 4.5),
            (Warn, Bar, 4.5),
            (Fg, UserSegment, 4.5),
            (Ok, SurfaceSegment, 4.5),
            (Bg, Accent, 4.5),
            (Bg, Warn, 4.5),
            // Of the desktop: the numbers of the tabs, an echo of level `ok`, the text of
            // the panes and of the picker, and the segment and the dot of the daemon.
            (Accent, Bar, 4.5),
            (Ok, Bar, 4.5),
            (Fg, Panel, 4.5),
            (Dim, Panel, 4.5),
            (Accent, Panel, 4.5),
            (Fg, PanelOpaque, 4.5),
            (Dim, PanelOpaque, 4.5),
            (PanelOpaque, Accent, 4.5),
            (Fg, SurfaceSegment, 4.5),
            (Warn, SurfaceSegment, 3.0),
            (Err, SurfaceSegment, 3.0),
            // An icon.
            (Accent, AccentPanel, 3.0),
            (Accent, Button, 3.0),
        ];
        let mut failures = Vec::new();
        for theme in Theme::all() {
            for (text, under, floor) in floors {
                let ratio = theme.color(text).contrast(theme.color(under));
                if ratio < floor {
                    let name = theme.name;
                    failures.push(format!("{name}: {text:?}/{under:?} {ratio:.2} < {floor}"));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn the_contrast_is_the_one_of_wcag() {
        let gray = |level| Rgb(level, level, level);
        assert!((gray(0).contrast(gray(255)) - 21.0).abs() < 0.01);
        assert!((gray(119).contrast(gray(119)) - 1.0).abs() < 0.001);
        // The gray that barely passes on white.
        assert!((gray(0x76).contrast(gray(255)) - 4.54).abs() < 0.01);
    }

    #[test]
    fn the_panel_is_mixed_with_the_background() {
        let ishell = &Theme::all()[0];
        assert_eq!(ishell.color(Token::PanelOpaque), Rgb(0x0f, 0x14, 0x19));
        assert_eq!(ishell.color(Token::Panel), Rgb(0x0e, 0x13, 0x18));
    }

    #[test]
    fn the_visualizer_goes_through_three_colors() {
        let ishell = &Theme::all()[0];
        let color = |token| ishell.color(token);
        for (at, token) in [(0, Token::Deep), (50, Token::Accent), (100, Token::Accent2)] {
            assert_eq!(color(Token::Level(at)), color(token));
            let faint = color(token).over(color(Token::Bg), 0.45);
            assert_eq!(color(Token::FaintLevel(at)), faint);
        }
    }

    #[test]
    fn a_color_falls_to_the_nearest_of_256() {
        for (color, index) in [
            (Rgb(0, 0, 0), 16),
            (Rgb(255, 255, 255), 231),
            (Rgb(0x0a, 0x0f, 0x14), 233),
            (Rgb(95, 135, 175), 67),
            (Rgb(0x2d, 0xd4, 0xbf), 43),
        ] {
            assert_eq!(color.to_256(), index, "{color:?}");
        }
    }
}
