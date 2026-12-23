// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What `library/file` says of the file of a track.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use ishell_proto::library::{BitrateMode, TrackFile};
use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType};
use lofty::probe::Probe;
use lofty::tag::ItemKey;

use super::tags::text;

/// Only the size, of a file that can't be read.
pub fn read(path: &Path) -> io::Result<TrackFile> {
    let size = path.metadata()?.len();
    // A damaged file must not take the request with it, whatever the parser makes of it.
    let parsed = catch_unwind(AssertUnwindSafe(|| parse(path)));
    let file = parsed.ok().flatten().unwrap_or_default();
    Ok(TrackFile { size, ..file })
}

fn parse(path: &Path) -> Option<TrackFile> {
    let options = ParseOptions::new().read_cover_art(false);
    let probe = Probe::open(path).ok()?.options(options);
    let probe = probe.guess_file_type().ok()?;
    let is_mp3 = probe.file_type() == Some(FileType::Mpeg);
    let file = probe.read().ok()?;
    let properties = file.properties();
    Some(TrackFile {
        size: 0,
        channels: properties.channels(),
        bits: properties.bit_depth(),
        bitrate_mode: is_mp3.then(|| mode_of(path)).flatten(),
        mbid: text(&file, ItemKey::MusicBrainzRecordingId),
        acoustid: text(&file, ItemKey::AcoustId),
    })
}

fn mode_of(path: &Path) -> Option<BitrateMode> {
    bitrate_mode(&mut BufReader::new(File::open(path).ok()?))
}

/// What the encoder of an mp3 wrote in its first frame, in the place of the music: `Info` if
/// the bitrate is constant, and `Xing` or `VBRI` if it isn't. Not every encoder does it.
fn bitrate_mode(file: &mut (impl Read + Seek)) -> Option<BitrateMode> {
    let mut start = 0;
    loop {
        let mut header = [0; 10];
        file.seek(SeekFrom::Start(start)).ok()?;
        file.read_exact(&mut header).ok()?;
        if !header.starts_with(b"ID3") {
            break;
        }
        let size = header[6..].iter();
        let size = size.fold(0, |size, byte| size << 7 | u64::from(byte & 0x7f));
        let footer = if header[5] & 0x10 == 0 { 0 } else { 10 };
        start += 10 + size + footer;
    }
    let mut frame = Vec::new();
    file.seek(SeekFrom::Start(start)).ok()?;
    file.take(64).read_to_end(&mut frame).ok()?;
    let [first, second, _, fourth, ..] = frame[..] else {
        return None;
    };
    // The start of a frame, of layer 3.
    if first != 0xff || second & 0xe0 != 0xe0 || (second >> 1) & 3 != 1 {
        return None;
    }
    let is_first_version = (second >> 3) & 3 == 3;
    let is_mono = fourth >> 6 == 3;
    let side = match (is_first_version, is_mono) {
        (true, false) => 32,
        (true, true) | (false, false) => 17,
        (false, true) => 9,
    };
    match (frame.get(4 + side..8 + side), frame.get(36..40)) {
        (Some(b"Info"), _) => Some(BitrateMode::Cbr),
        (Some(b"Xing"), _) | (_, Some(b"VBRI")) => Some(BitrateMode::Vbr),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;

    use lofty::config::WriteOptions;
    use lofty::file::TaggedFileExt;
    use lofty::tag::TagExt;

    use super::*;
    use crate::library::testing::{AUDIO, audio};

    #[test]
    fn every_format_says_what_it_is() {
        for (extension, _) in AUDIO {
            let path = audio(extension);
            let file = read(&path).unwrap();
            assert_eq!(file.size, fs::metadata(&path).unwrap().len());
            assert!(file.channels.is_some(), "{extension}");
            let lossless = ["flac", "wav"].contains(&extension);
            assert_eq!(file.bits.is_some(), lossless, "{extension}: {file:?}");
            assert_eq!((file.mbid, file.acoustid), (None, None), "{extension}");
        }
    }

    #[test]
    fn the_ids_of_the_tags_are_there() {
        let directory = tempfile::tempdir().unwrap();
        for extension in ["mp3", "flac", "ogg", "m4a"] {
            let path = directory.path().join("a").with_extension(extension);
            fs::copy(audio(extension), &path).unwrap();
            let mut file = lofty::read_from_path(&path).unwrap();
            let tag = file.primary_tag_mut().unwrap();
            tag.insert_text(ItemKey::MusicBrainzRecordingId, "m-1".to_owned());
            tag.insert_text(ItemKey::AcoustId, "a-1".to_owned());
            tag.save_to_path(&path, WriteOptions::default()).unwrap();
            let file = read(&path).unwrap();
            assert_eq!(file.mbid.as_deref(), Some("m-1"), "{extension}");
            assert_eq!(file.acoustid.as_deref(), Some("a-1"), "{extension}");
        }
    }

    #[test]
    fn a_damaged_file_only_has_its_size() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.mp3");
        assert!(read(&path).is_err());
        fs::write(&path, b"not audio").unwrap();
        let size = 9;
        let expected = TrackFile {
            size,
            ..TrackFile::default()
        };
        assert_eq!(read(&path).unwrap(), expected);
    }

    /// A frame with `name` at `at`, after `before`.
    fn mp3(before: &[u8], header: [u8; 4], at: usize, name: &[u8]) -> Vec<u8> {
        let mut frame = vec![0; 128];
        frame[..4].copy_from_slice(&header);
        frame[at..at + name.len()].copy_from_slice(name);
        [before, &frame].concat()
    }

    /// The cases of `Mp3BitrateModeTest` in ishell-android.
    #[test]
    fn an_mp3_says_if_its_bitrate_changes() {
        const STEREO: [u8; 4] = [0xff, 0xfb, 0x90, 0x00];
        const MONO: [u8; 4] = [0xff, 0xfb, 0x90, 0xc0];
        let of = |bytes: Vec<u8>| bitrate_mode(&mut Cursor::new(bytes));
        let (cbr, vbr) = (Some(BitrateMode::Cbr), Some(BitrateMode::Vbr));
        assert_eq!(of(mp3(b"", STEREO, 36, b"Info")), cbr);
        assert_eq!(of(mp3(b"", STEREO, 36, b"Xing")), vbr);
        assert_eq!(of(mp3(b"", STEREO, 36, b"VBRI")), vbr);
        assert_eq!(of(mp3(b"", MONO, 21, b"Info")), cbr);
        // 1000 is 7 times 128 and 104.
        let mut tag = b"ID3\x04\0\0\0\0\x07\x68".to_vec();
        tag.resize(1_010, 0);
        assert_eq!(of(mp3(&tag, STEREO, 36, b"Xing")), vbr);
        assert_eq!(of(mp3(b"", STEREO, 36, b"")), None);
        for nothing in [Vec::new(), vec![0; 200], tag] {
            assert_eq!(of(nothing), None);
        }
    }
}
