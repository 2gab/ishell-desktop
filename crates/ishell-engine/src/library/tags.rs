// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a file says about itself. The only place in the scan that opens files.

use std::fs::File;
use std::io::{self, BufReader, Seek};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType, TaggedFile, TaggedFileExt};
use lofty::mp4::{Mp4Codec, Mp4File};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag};

/// Everything is missing in a file with no tags that can be read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub year: Option<i64>,
    pub duration_ms: Option<i64>,
    /// With the names that ishell-android uses.
    pub codec: Option<&'static str>,
    /// In bits per second.
    pub bitrate: Option<i64>,
    pub sample_rate: Option<i64>,
    /// In the order of the tag.
    pub genres: Vec<String>,
}

#[derive(Debug)]
pub enum Unreadable {
    /// The file can't be opened. It may be possible later, with the file as it is.
    Open(io::Error),
    /// It is not the audio its name says, or it is damaged. Only a change fixes it.
    Format(String),
}

pub fn read(path: &Path) -> Result<Tags, Unreadable> {
    let file = File::open(path).map_err(Unreadable::Open)?;
    // A damaged file must not end the scan, whatever the parser makes of it.
    catch_unwind(AssertUnwindSafe(|| parse(file, path)))
        .unwrap_or_else(|_| Err(Unreadable::Format("the parser failed".to_owned())))
}

fn parse(file: File, path: &Path) -> Result<Tags, Unreadable> {
    let format = |error: &dyn std::fmt::Display| Unreadable::Format(error.to_string());
    let options = || ParseOptions::new().read_cover_art(false);

    let mut probe = Probe::new(BufReader::new(file)).options(options());
    if let Some(by_name) = FileType::from_path(path) {
        probe = probe.set_file_type(by_name);
    }
    // By the content, if it is clear. An .ogg may have Vorbis or Opus.
    let probe = probe.guess_file_type().map_err(|error| format(&error))?;
    let file_type = probe.file_type();
    let (file, codec) = if file_type == Some(FileType::Mp4) {
        let mut reader = probe.into_inner();
        reader.rewind().map_err(|error| format(&error))?;
        let file = Mp4File::read_from(&mut reader, options()).map_err(|error| format(&error))?;
        let codec = match file.properties().codec() {
            Some(Mp4Codec::AAC) => Some("aac"),
            Some(Mp4Codec::ALAC) => Some("alac"),
            Some(Mp4Codec::MP3) => Some("mp3"),
            Some(Mp4Codec::FLAC) => Some("flac"),
            _ => None,
        };
        (TaggedFile::from(file), codec)
    } else {
        let codec = match file_type {
            Some(FileType::Mpeg) => Some("mp3"),
            Some(FileType::Flac) => Some("flac"),
            Some(FileType::Vorbis) => Some("vorbis"),
            Some(FileType::Opus) => Some("opus"),
            Some(FileType::Aac) => Some("aac"),
            Some(FileType::Wav) => Some("wav"),
            _ => None,
        };
        (probe.read().map_err(|error| format(&error))?, codec)
    };

    let properties = file.properties();
    let known = |number: u32| (number > 0).then_some(i64::from(number));
    let duration_ms = i64::try_from(properties.duration().as_millis()).unwrap_or(i64::MAX);
    Ok(Tags {
        title: text(&file, ItemKey::TrackTitle),
        artist: text(&file, ItemKey::TrackArtist),
        album: text(&file, ItemKey::AlbumTitle),
        album_artist: text(&file, ItemKey::AlbumArtist),
        track_no: number(&file, ItemKey::TrackNumber),
        disc_no: number(&file, ItemKey::DiscNumber),
        year: first(&file, Tag::date).and_then(|date| known(date.year.into())),
        duration_ms: (duration_ms > 0).then_some(duration_ms),
        codec,
        bitrate: properties
            .audio_bitrate()
            .and_then(|kilobits| known(kilobits.saturating_mul(1000))),
        sample_rate: properties.sample_rate().and_then(known),
        genres: genres(&file),
    })
}

/// A file may have two kinds of tag, one of them incomplete: each field comes from the
/// first that has it, beginning with the usual one for the format.
fn first<T>(file: &TaggedFile, field: impl Fn(&Tag) -> Option<T>) -> Option<T> {
    file.primary_tag()
        .into_iter()
        .chain(file.tags())
        .find_map(field)
}

pub(super) fn text(file: &TaggedFile, key: ItemKey) -> Option<String> {
    first(file, |tag| {
        let text = tag.get_string(key)?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    })
}

/// The 3 of `3/9`, which some formats keep as it was written.
fn number(file: &TaggedFile, key: ItemKey) -> Option<i64> {
    first(file, |tag| {
        let text = tag.get_string(key)?;
        let number = text.split('/').next()?.trim().parse::<u32>().ok()?;
        (number > 0).then_some(i64::from(number))
    })
}

/// One by one, also when the tag has them in one text: `Samba; Choro`. Not split at `/`,
/// which is part of names. The numbers of ID3, such as `(17)`, come as names already.
fn genres(file: &TaggedFile) -> Vec<String> {
    first(file, |tag| {
        let mut genres: Vec<String> = Vec::new();
        for text in tag.get_strings(ItemKey::Genre) {
            for genre in text.split([';', '\0']).map(str::trim) {
                if !genre.is_empty() && !genres.iter().any(|known| known == genre) {
                    genres.push(genre.to_owned());
                }
            }
        }
        (!genres.is_empty()).then_some(genres)
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use lofty::config::WriteOptions;
    use lofty::tag::{ItemValue, TagExt, TagItem};

    use super::*;
    use crate::library::testing::{AUDIO, audio};

    #[test]
    fn every_format_has_its_tags_read() {
        for (extension, codec) in AUDIO {
            let tags = read(&audio(extension)).unwrap_or_else(|e| panic!("{extension}: {e:?}"));
            let wav = extension == "wav";
            let duration = tags.duration_ms.unwrap();
            assert!((950..=1_100).contains(&duration), "{extension}: {duration}");
            assert!(tags.bitrate.unwrap() > 1_000, "{extension}: {tags:?}");
            assert!(tags.sample_rate.unwrap() >= 8_000, "{extension}: {tags:?}");
            let expected = Tags {
                title: Some("Farol".into()),
                artist: Some("Lia Prado".into()),
                album: Some("Costa Clara".into()),
                // The tags of a .wav (RIFF INFO) have no place for these two.
                album_artist: (!wav).then(|| "Maré Cheia".into()),
                disc_no: (!wav).then_some(1),
                track_no: Some(3),
                year: Some(2019),
                duration_ms: tags.duration_ms,
                codec: Some(codec),
                bitrate: tags.bitrate,
                sample_rate: tags.sample_rate,
                genres: tags.genres.clone(),
            };
            assert_eq!(tags, expected, "{extension}");
        }
    }

    #[test]
    fn every_genre_is_read_one_by_one() {
        let directory = tempfile::tempdir().unwrap();
        for extension in ["mp3", "flac", "ogg", "opus", "m4a"] {
            let path = directory.path().join("a").with_extension(extension);
            fs::copy(audio(extension), &path).unwrap();
            let mut file = lofty::read_from_path(&path).unwrap();
            let tag = file.primary_tag_mut().unwrap();
            tag.remove_key(ItemKey::Genre);
            for genre in ["Samba; Choro", "Rock/Pop", "Samba", " "] {
                let value = ItemValue::Text(genre.to_owned());
                tag.push(TagItem::new(ItemKey::Genre, value));
            }
            tag.save_to_path(&path, WriteOptions::default()).unwrap();
            let genres = read(&path).unwrap().genres;
            assert_eq!(genres, ["Samba", "Choro", "Rock/Pop"], "{extension}");
        }
    }

    #[test]
    fn a_wrong_extension_does_not_matter() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.mp3");
        fs::copy(audio("flac"), &path).unwrap();
        assert_eq!(read(&path).unwrap().codec, Some("flac"));
    }

    #[test]
    fn a_damaged_file_is_not_the_same_as_one_that_does_not_open() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.flac");
        assert!(matches!(read(&path), Err(Unreadable::Open(_))));
        for contents in [&b""[..], b"not audio", b"fLaC\0\0"] {
            fs::write(&path, contents).unwrap();
            let read = read(&path);
            assert!(matches!(read, Err(Unreadable::Format(_))), "{read:?}");
        }
    }
}
