// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The values of the config that the daemon checks and the interfaces use.

/// The values of `theme`, in the order of ishell-android. The first is the default.
pub const THEMES: [&str; 8] = [
    "ishell",
    "tokyonight",
    "gruvbox",
    "catppuccin",
    "nord",
    "dracula",
    "matrix",
    "discovery",
];

/// The values of `glyphs`. The first is the default, and works with any font; `nerd` needs
/// a Nerd Font.
pub const GLYPHS: [&str; 3] = ["unicode", "nerd", "ascii"];

/// The styles of the visualizer, in `viz`. With `off`, nothing is measured.
pub const VIZ_STYLES: [&str; 5] = ["bars", "blocks", "mirror", "wave", "off"];

/// What may be behind the panes, in `wallpaper` and `player_wallpaper`. The names are the
/// ones of ishell-android, and `system` and `image` come later. Until then they stay in the file:
/// `system` is the same as `none`, and `image` has [`in_place_of_image`].
pub const WALLPAPERS: [&str; 5] = ["cava", "mountains", "system", "image", "none"];

/// The wallpapers that this version draws.
pub const DRAWN_WALLPAPERS: [&str; 3] = ["cava", "mountains", "none"];

/// The default of `wallpaper`. On Android it is `mountains`.
pub const WALLPAPER: &str = "none";

/// The default of `player_wallpaper`, as on Android: the bars behind the player.
pub const PLAYER_WALLPAPER: &str = "cava";

/// What is drawn for `image`, which doesn't exist here yet: where Android has a picture, the
/// screen isn't left empty.
pub fn in_place_of_image(key: &str) -> &'static str {
    match key {
        "player_wallpaper" => PLAYER_WALLPAPER,
        _ => "mountains",
    }
}

/// How the current line of the lyrics is drawn, in `lyrics_style`. The first is the default.
/// `typewriter` needs the time of each word, and without them is the same as `cursor`.
pub const LYRICS_STYLES: [&str; 2] = ["cursor", "typewriter"];

/// The longest `nick`: the modeline has one line for everything.
pub const MAX_NICK_CHARS: usize = 16;

/// How many frames of the visualizer a second has at most, in `viz_fps`: the default is the
/// pace of ishell-android.
pub const VIZ_FPS: u8 = 30;
pub const MIN_VIZ_FPS: u8 = 5;
pub const MAX_VIZ_FPS: u8 = 60;

/// What to choose from for a key: every value that this version takes or, for `viz_fps`, the
/// round ones. Empty for a text, and for a key that changes nothing here.
pub fn options(key: &str) -> &'static [&'static str] {
    match key {
        "theme" => &THEMES,
        "viz" => &VIZ_STYLES,
        "wallpaper" | "player_wallpaper" => &DRAWN_WALLPAPERS,
        "lyrics_style" => &LYRICS_STYLES,
        "player_cava" | "autosave" | "history" | "mpris" => &["on", "off"],
        "autosave_interval" => &[
            "10", "20", "30", "40", "50", "60", "70", "80", "90", "100", "110", "120",
        ],
        "glyphs" => &GLYPHS,
        "viz_fps" => &["5", "10", "15", "20", "24", "30", "45", "60"],
        _ => &[],
    }
}
