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
