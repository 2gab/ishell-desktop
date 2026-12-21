// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the tests of the library share.

use std::path::{Path, PathBuf};

/// The files of `tests/audio`, by extension, with the codec of each.
pub const AUDIO: [(&str, &str); 7] = [
    ("mp3", "mp3"),
    ("flac", "flac"),
    ("ogg", "vorbis"),
    ("opus", "opus"),
    ("m4a", "aac"),
    ("aac", "aac"),
    ("wav", "wav"),
];

pub fn audio(extension: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/audio/tone")
        .with_extension(extension)
}
