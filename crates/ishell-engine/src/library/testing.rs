// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the tests of the library share.

use std::path::{Path, PathBuf};
use std::{fs, thread};

use ishell_proto::library::Page;
use lofty::config::WriteOptions;
use lofty::file::TaggedFileExt;
use lofty::tag::{Accessor, TagExt};

use super::Library;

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

/// Puts a tone of one second at `path`, with the title `title`.
pub fn put(path: &Path, title: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::copy(audio("flac"), path).unwrap();
    let mut file = lofty::read_from_path(path).unwrap();
    let tag = file.primary_tag_mut().unwrap();
    tag.set_title(title.to_owned());
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

/// The id of the track with this title, once it is in the library.
pub fn recording(library: &Library, title: &str) -> String {
    for _ in 0..2_000 {
        let found = library.search(title, Page::default()).unwrap();
        if let Some(track) = found.items.iter().find(|track| track.title == title) {
            return track.recording_id.clone();
        }
        thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("{title} didn't enter the library");
}
