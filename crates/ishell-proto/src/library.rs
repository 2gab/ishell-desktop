// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the `library/*` methods and `:library ls` answer.

use serde::{Deserialize, Serialize};

/// Which part of a list to answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// How many to skip.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: u32,
    /// How many to answer: 100 without it, and never more than 500.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

// Serde passes a reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(number: &u32) -> bool {
    *number == 0
}

impl Page {
    pub const DEFAULT_LIMIT: u32 = 100;
    pub const MAX_LIMIT: u32 = 500;

    pub fn first(limit: u32) -> Self {
        Self {
            offset: 0,
            limit: Some(limit),
        }
    }

    /// Takes this part of the whole list.
    pub fn of<T>(&self, all: impl ExactSizeIterator<Item = T>) -> Listing<T> {
        let limit = self.limit.unwrap_or(Self::DEFAULT_LIMIT);
        Listing {
            total: all.len() as u32,
            items: all
                .skip(self.offset as usize)
                .take(limit.min(Self::MAX_LIMIT) as usize)
                .collect(),
        }
    }
}

/// A part of a list, and the size of the whole.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing<T> {
    pub total: u32,
    pub items: Vec<T>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistsParams {
    /// The `path` of a [`Folder`]: only what is in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(flatten)]
    pub page: Page,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumsParams {
    /// The `name` of an [`Artist`].
    pub artist: String,
    /// The `path` of a [`Folder`]: only what is in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(flatten)]
    pub page: Page,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TracksParams {
    /// The `name` of an [`Artist`].
    pub artist: String,
    /// The `title` of an [`Album`]. Without it, the tracks that have no album.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    /// The `path` of a [`Folder`]: only what is in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(flatten)]
    pub page: Page,
}

/// Everything in a folder, of an artist or in an album, for the commands that take
/// `recording_ids`. With nothing, it is the whole library.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdsParams {
    /// The `path` of a [`Folder`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The `name` of an [`Artist`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<AlbumTitle>,
}

/// Which [`Album`]: the one without `title` has the tracks that have no album.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumTitle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// By artist, album and number.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ids {
    pub recording_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackParams {
    pub recording_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverParams {
    pub recording_id: String,
    /// How many pixels each side should have: 16 without it, and never more than
    /// [`Cover::MOST`]. A picture that is smaller comes as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<u32>,
}

/// The result of `library/cover`. A track without a picture has none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackCover {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<Cover>,
}

/// The result of `library/file`: what is not in [`Track`], because only one screen shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackFile {
    /// In bytes.
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u8>,
    /// Of each sample. A lossy file has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bits: Option<u8>,
    /// Only for an mp3 that says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate_mode: Option<BitrateMode>,
    /// The recording in MusicBrainz, from the tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mbid: Option<String>,
    /// The track in AcoustID, from the tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acoustid: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BitrateMode {
    /// The same from the start to the end.
    Cbr,
    Vbr,
}

/// A square picture, no larger than it was asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cover {
    /// How many pixels each side has.
    pub side: u32,
    /// The pixels, row by row, each in six hexadecimal digits: red, green and blue.
    pub pixels: String,
}

impl Cover {
    /// The side of the "pixel" filter of ishell-android, for who doesn't say another.
    pub const SIDE: u32 = 16;
    /// The largest side: about 1.5 MB in one message.
    pub const MOST: u32 = 512;

    /// `colors` has `side` times `side` of them, row by row.
    pub fn new(side: u32, colors: impl Iterator<Item = [u8; 3]>) -> Self {
        let hex = |[red, green, blue]: [u8; 3]| format!("{red:02x}{green:02x}{blue:02x}");
        Self {
            side,
            pixels: colors.map(hex).collect(),
        }
    }

    /// The colors, if there are as many as `side` says.
    pub fn colors(&self) -> Option<Vec<[u8; 3]>> {
        let pixels = self.pixels.as_bytes().chunks(6).map(|digits| {
            let digits = std::str::from_utf8(digits).ok()?;
            // It would also take a sign.
            let is_hex = digits.len() == 6 && digits.bytes().all(|c| c.is_ascii_hexdigit());
            let color = u32::from_str_radix(digits, 16).ok().filter(|_| is_hex)?;
            let [_, red, green, blue] = color.to_be_bytes();
            Some([red, green, blue])
        });
        let colors: Vec<_> = pixels.collect::<Option<_>>()?;
        let count = self.side.checked_mul(self.side)?;
        (count > 0 && colors.len() == count as usize).then_some(colors)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchParams {
    /// Every word has to be in the title, the artist or the album. Case and accents
    /// don't matter.
    pub query: String,
    #[serde(flatten)]
    pub page: Page,
}

/// An album artist or, for the tracks without one, the artist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artist {
    pub name: String,
    pub albums: u32,
    pub tracks: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Album {
    /// Missing for the tracks that have no album.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    pub tracks: u32,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    /// Local to this machine.
    pub recording_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_no: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_no: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// `mp3`, `flac`…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    /// In kbit/s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<u32>,
    /// In Hz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    /// When it entered the library, in Unix milliseconds.
    pub added_at_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    /// The folders of `:library ls`.
    pub folders: u32,
    pub artists: u32,
    pub albums: u32,
    pub tracks: u32,
    pub duration_ms: u64,
}

/// The `output` of `:library ls`, and the result of `library/folders`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folders {
    pub folders: Vec<Folder>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    /// What `:library rm` takes.
    pub number: u32,
    pub path: String,
    pub tracks: u32,
    /// Whether the folder is there now. The disk may be out.
    pub available: bool,
}

/// A track whose files are gone, and that the queue, a playlist or the history has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingTrack {
    /// What `library/candidates` and `relink` take. Local to this machine.
    pub identity_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Where it was, if that is known: a path or, from a phone, a URI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    pub in_queue: bool,
    /// How many playlists have it now. Older commits don't count.
    pub playlists: u32,
    /// How many times it was in the history, even if they don't count as plays.
    pub plays: u32,
    /// How many `library/candidates` answers.
    pub candidates: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidatesParams {
    /// Of a [`MissingTrack`].
    pub identity_id: String,
}

/// What a missing track may be now, the most likely first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidates {
    pub candidates: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub track: Track,
    /// The path of its file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub reason: Reason,
}

/// Why it may be the same track, the strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    Mbid,
    AudioHash,
    Tags,
    Place,
    Title,
    FileName,
}

/// A text as `library/search` compares it: lower case, and without the accents of the
/// languages that `ishell-core` also folds.
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        // Accents written as a character of their own.
        .filter(|c| !matches!(c, '\u{300}'..='\u{36f}'))
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'ē' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'ī' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ō' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'ū' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            'ß' => 's',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_a_part_and_says_the_total() {
        let page = |offset, limit| Page { offset, limit }.of(0..1_000);
        assert_eq!(page(998, Some(5)).items, [998, 999]);
        assert_eq!(page(998, Some(5)).total, 1_000);
        assert_eq!(page(0, None).items.len(), 100);
        assert_eq!(page(0, Some(u32::MAX)).items.len(), 500);
        assert!(page(u32::MAX, None).items.is_empty());
    }

    #[test]
    fn a_cover_has_as_many_colors_as_it_says() {
        let colors = [[255, 0, 16], [0, 0, 0], [1, 2, 3], [171, 205, 239]];
        let cover = Cover::new(2, colors.into_iter());
        assert_eq!(cover.pixels, "ff0010000000010203abcdef");
        assert_eq!(cover.colors().unwrap(), colors);
        for (side, pixels) in [
            (0, ""),
            (1, ""),
            (2, "ff0010"),
            (1, "ff001"),
            (1, "+f0010"),
            (1, "ação"),
            (u32::MAX, "ff0010"),
        ] {
            let pixels = pixels.to_owned();
            assert_eq!(Cover { side, pixels }.colors(), None);
        }
    }

    #[test]
    fn the_search_ignores_case_and_accents() {
        assert_eq!(fold("CORAÇÃO de Maré"), "coracao de mare");
        assert_eq!(fold("mare\u{301}"), "mare");
        assert_eq!(fold("日本"), "日本");
    }
}
