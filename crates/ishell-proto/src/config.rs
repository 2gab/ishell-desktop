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
/// ones of ishell-android, and `system` and `image` come later: until then they are the same
/// as `none`, and stay in the file.
pub const WALLPAPERS: [&str; 5] = ["cava", "mountains", "system", "image", "none"];

/// The wallpapers that this version draws.
pub const DRAWN_WALLPAPERS: [&str; 3] = ["cava", "mountains", "none"];

/// The default of `wallpaper`. On Android it is `mountains`.
pub const WALLPAPER: &str = "none";

/// The default of `player_wallpaper`, as on Android: the bars behind the player.
pub const PLAYER_WALLPAPER: &str = "cava";

/// How many frames of the visualizer a second has at most, in `viz_fps`: the default is the
/// pace of ishell-android.
pub const VIZ_FPS: u8 = 30;
pub const MIN_VIZ_FPS: u8 = 5;
pub const MAX_VIZ_FPS: u8 = 60;
