// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Layout and content of the panes, as lines of text with theme tokens.
//!
//! Must not depend on ratatui: the TUI and ae use different versions of it.

pub mod bars;
pub mod board;
pub mod config;
pub mod cover;
pub mod dots;
pub mod glyphs;
pub mod home;
pub mod library;
pub mod list;
pub mod logo;
pub mod lyrics;
pub mod mode;
pub mod monitor;
pub mod now;
pub mod pane;
pub mod picker;
pub mod player;
pub mod playlist;
pub mod screen;
pub mod shelf;
pub mod stats;
pub mod text;
pub mod theme;
pub mod viz;
pub mod wallpaper;
pub mod words;
