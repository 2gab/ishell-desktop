// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The files that lyrics come from: the `.lrc` next to a track, and the track.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType};
use lofty::id3::v2::{Frame, Id3v2Tag};
use lofty::mp4::{AtomData, AtomIdent, Mp4File};
use lofty::ogg::tag::VorbisComments;
use lofty::probe::Probe;

use super::lrc::MAX_BYTES;
use super::tags::Tags;

pub fn is_lrc(path: &Path) -> bool {
    let extension = path.extension().and_then(OsStr::to_str);
    extension.is_some_and(|extension| extension.eq_ignore_ascii_case("lrc"))
}

/// `farol.lrc`, for `farol.flac`.
pub fn lrc_name(track: &Path) -> Option<OsString> {
    let mut name = track.file_stem()?.to_owned();
    name.push(".lrc");
    Some(name)
}

/// The `.lrc` of a track, whatever the case of its name. A larger one than any lyrics is as
/// if it weren't there.
pub fn read_lrc(track: &Path) -> Option<Vec<u8>> {
    let (folder, name) = (track.parent()?, lrc_name(track)?);
    read_small(&folder.join(&name)).or_else(|| {
        let wanted = name.to_str()?.to_lowercase();
        let is_it = |name: &OsStr| name.to_str().is_some_and(|n| n.to_lowercase() == wanted);
        let files = fs::read_dir(folder).ok()?.flatten();
        let mut found: Vec<PathBuf> = files
            .filter(|file| is_it(&file.file_name()))
            .map(|file| file.path())
            .collect();
        found.sort();
        found.iter().find_map(|path| read_small(path))
    })
}

fn read_small(path: &Path) -> Option<Vec<u8>> {
    // Opening anything else could wait forever.
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let file = File::open(path).ok()?;
    let most = MAX_BYTES as u64 + 1;
    file.take(most).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= MAX_BYTES).then_some(bytes)
}

/// The lyrics in the tags of a track. A file that can't be read has none.
pub fn read_tags(track: &Path) -> Tags {
    // A damaged file must not end the thread, whatever the parser makes of it.
    let read = catch_unwind(AssertUnwindSafe(|| parse(track)));
    read.ok().flatten().unwrap_or_default()
}

fn parse(track: &Path) -> Option<Tags> {
    let options = ParseOptions::new()
        .read_properties(false)
        .read_cover_art(false);
    let mut probe = Probe::new(BufReader::new(File::open(track).ok()?));
    if let Some(by_name) = FileType::from_path(track) {
        probe = probe.set_file_type(by_name);
    }
    let probe = probe.guess_file_type().ok()?;
    let kind = probe.file_type()?;
    let mut file = probe.into_inner();
    file.rewind().ok()?;
    let mut tags = Tags::default();
    match kind {
        FileType::Mpeg => {
            let file = lofty::mpeg::MpegFile::read_from(&mut file, options).ok()?;
            id3(file.id3v2(), &mut tags);
        }
        FileType::Aac => {
            let file = lofty::aac::AacFile::read_from(&mut file, options).ok()?;
            id3(file.id3v2(), &mut tags);
        }
        FileType::Wav => {
            let file = lofty::iff::wav::WavFile::read_from(&mut file, options).ok()?;
            id3(file.id3v2(), &mut tags);
        }
        FileType::Flac => {
            let file = lofty::flac::FlacFile::read_from(&mut file, options).ok()?;
            vorbis(file.vorbis_comments(), &mut tags);
            id3(file.id3v2(), &mut tags);
        }
        FileType::Vorbis => {
            let file = lofty::ogg::VorbisFile::read_from(&mut file, options).ok()?;
            vorbis(Some(file.vorbis_comments()), &mut tags);
        }
        FileType::Opus => {
            let file = lofty::ogg::OpusFile::read_from(&mut file, options).ok()?;
            vorbis(Some(file.vorbis_comments()), &mut tags);
        }
        FileType::Mp4 => {
            let file = Mp4File::read_from(&mut file, options).ok()?;
            let lyrics = AtomIdent::Fourcc(*b"\xa9lyr");
            let atom = file.ilst().and_then(|tag| tag.get(&lyrics));
            for data in atom.into_iter().flat_map(|atom| atom.data()) {
                if let AtomData::UTF8(text) | AtomData::UTF16(text) = data {
                    tags.texts.push(text.clone());
                }
            }
        }
        _ => {}
    }
    Some(tags)
}

fn id3(tag: Option<&Id3v2Tag>, tags: &mut Tags) {
    for frame in tag.into_iter().flatten() {
        match frame {
            Frame::UnsynchronizedText(frame) => tags.texts.push(frame.content.to_string()),
            Frame::Binary(binary) if frame.id_str() == "SYLT" => {
                tags.synced.push(binary.data.to_vec());
            }
            _ => {}
        }
    }
}

fn vorbis(comments: Option<&VorbisComments>, tags: &mut Tags) {
    let items = comments.into_iter().flat_map(VorbisComments::items);
    let lyrics = items.filter(|(key, _)| {
        ["LYRICS", "UNSYNCEDLYRICS"]
            .iter()
            .any(|known| key.eq_ignore_ascii_case(known))
    });
    tags.texts.extend(lyrics.map(|(_, text)| text.to_owned()));
}

#[cfg(test)]
mod tests {
    use lofty::TextEncoding;
    use lofty::config::WriteOptions;
    use lofty::id3::v2::{BinaryFrame, FrameId, UnsynchronizedTextFrame};
    use lofty::mp4::{Atom, Ilst};
    use lofty::tag::TagExt;

    use super::*;
    use crate::library::testing::audio;
    use crate::lyrics::tags::tests::frame;

    #[test]
    fn the_lrc_has_the_name_of_the_track() {
        for (track, name) in [
            ("/a/farol.flac", "farol.lrc"),
            ("/a/farol.ao.vivo.mp3", "farol.ao.vivo.lrc"),
            ("/a/.farol", ".farol.lrc"),
            ("/a/farol", "farol.lrc"),
        ] {
            assert_eq!(lrc_name(Path::new(track)).unwrap(), name);
        }
        assert!(is_lrc(Path::new("/a/b.LRC")) && !is_lrc(Path::new("/a/lrc")));
    }

    #[test]
    fn the_lrc_is_found_in_any_case_and_up_to_a_size() {
        let directory = tempfile::tempdir().unwrap();
        let track = directory.path().join("Maré.flac");
        assert_eq!(read_lrc(&track), None);
        let other = directory.path().join("MARÉ.LRC");
        fs::write(&other, "outra").unwrap();
        assert_eq!(read_lrc(&track).unwrap(), b"outra");
        // The one with the exact name comes first.
        let exact = directory.path().join("Maré.lrc");
        fs::write(&exact, "exata").unwrap();
        assert_eq!(read_lrc(&track).unwrap(), b"exata");
        fs::remove_file(other).unwrap();
        fs::write(&exact, vec![b'a'; MAX_BYTES]).unwrap();
        assert!(read_lrc(&track).is_some());
        fs::write(&exact, vec![b'a'; MAX_BYTES + 1]).unwrap();
        assert_eq!(read_lrc(&track), None);
        fs::remove_file(&exact).unwrap();
        fs::create_dir(&exact).unwrap();
        assert_eq!(read_lrc(&track), None);
    }

    #[test]
    fn every_format_has_its_lyrics_read() {
        let directory = tempfile::tempdir().unwrap();
        let copy = |extension: &str| {
            let path = directory.path().join("a").with_extension(extension);
            fs::copy(audio(extension), &path).unwrap();
            path
        };
        let text = "maré cheia\nvento sul";
        let sylt = frame(&[("maré cheia", 1_000)], 3, 2);
        for extension in ["mp3", "aac", "wav"] {
            let path = copy(extension);
            assert_eq!(read_tags(&path), Tags::default(), "{extension}");
            let mut tag = Id3v2Tag::new();
            let plain = UnsynchronizedTextFrame::new(TextEncoding::UTF16, *b"por", "", text);
            tag.insert(Frame::UnsynchronizedText(plain));
            let id = FrameId::new("SYLT").unwrap();
            tag.insert(Frame::Binary(BinaryFrame::new(id, sylt.clone())));
            tag.save_to_path(&path, WriteOptions::default()).unwrap();
            let expected = Tags {
                synced: vec![sylt.clone()],
                texts: vec![text.to_owned()],
            };
            assert_eq!(read_tags(&path), expected, "{extension}");
        }
        for extension in ["flac", "ogg", "opus"] {
            let path = copy(extension);
            let mut tag = VorbisComments::default();
            tag.push("unsyncedlyrics".to_owned(), text.to_owned());
            tag.push("LYRICS".to_owned(), "[00:01]a".to_owned());
            tag.push("COMMENT".to_owned(), "outra coisa".to_owned());
            tag.save_to_path(&path, WriteOptions::default()).unwrap();
            assert_eq!(read_tags(&path).texts, [text, "[00:01]a"], "{extension}");
        }
        let path = copy("m4a");
        let mut tag = Ilst::default();
        let ident = AtomIdent::Fourcc(*b"\xa9lyr");
        tag.insert(Atom::new(ident, AtomData::UTF8(text.to_owned())));
        tag.save_to_path(&path, WriteOptions::default()).unwrap();
        assert_eq!(read_tags(&path).texts, [text]);

        fs::write(&path, "nada disso").unwrap();
        assert_eq!(read_tags(&path), Tags::default());
        assert_eq!(read_tags(&directory.path().join("b.mp3")), Tags::default());
    }
}
