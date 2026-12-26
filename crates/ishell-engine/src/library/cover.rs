// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The cover of a track, as small as who asks shows it: the picture in its tags or, without
//! one, the one in its folder.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Cursor};
use std::os::unix::fs::MetadataExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use image::imageops::FilterType;
use image::{GenericImageView, ImageReader, Limits, Rgba};
use ishell_proto::library::Cover;
use lofty::config::ParseOptions;
use lofty::file::{FileType, TaggedFileExt};
use lofty::picture::PictureType;
use lofty::probe::Probe;

use super::rules::Stamp;

/// The pictures of a folder that are its cover, the first that is there being the one.
const NAMES: [&str; 6] = [
    "cover.jpg",
    "cover.jpeg",
    "cover.png",
    "folder.jpg",
    "folder.jpeg",
    "folder.png",
];

/// A larger one is not a cover, and would take too much memory.
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SIDE: u32 = 10_000;
const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;

/// How many covers are remembered, and the largest side of them: each has at most 25 KB, and what
/// is slow is to open them. Of the larger ones, only the last.
const REMEMBERED: usize = 256;
const LARGEST_REMEMBERED: u32 = 64;

/// The covers that were asked for, by the file of the track and the side.
#[derive(Default)]
pub struct Covers(Mutex<HashMap<(PathBuf, u32), Known>>);

struct Known {
    /// What the files were when they were read.
    from: Sources,
    cover: Option<Cover>,
}

#[derive(PartialEq, Eq)]
struct Sources {
    track: Option<Stamp>,
    folder: Option<(PathBuf, Option<Stamp>)>,
}

impl Covers {
    /// The cover of the track in this file, with at most `side` pixels on each side. It is read
    /// again only if a file changed, or if it is a large one and not the last.
    pub fn of(&self, track: &Path, side: u32) -> Option<Cover> {
        let side = side.clamp(1, Cover::MOST);
        let key = (track.to_owned(), side);
        let folder = in_folder(track);
        let from = Sources {
            track: stamp(track),
            folder: folder.map(|path| (path.clone(), stamp(&path))),
        };
        if let Some(known) = self.known().get(&key)
            && known.from == from
        {
            return known.cover.clone();
        }
        let folder = from.folder.as_ref().map(|(path, _)| path.as_path());
        // A damaged file must not take the request down, whatever its decoder makes of it.
        let read = catch_unwind(AssertUnwindSafe(|| read(track, folder, side)));
        let cover = read.unwrap_or_else(|_| {
            tracing::warn!("the cover of a file failed");
            None
        });
        let mut known = self.known();
        if side > LARGEST_REMEMBERED {
            known.retain(|(_, side), _| *side <= LARGEST_REMEMBERED);
        }
        if known.len() >= REMEMBERED {
            known.clear();
        }
        let new = Known {
            from,
            cover: cover.clone(),
        };
        known.insert(key, new);
        cover
    }

    fn known(&self) -> MutexGuard<'_, HashMap<(PathBuf, u32), Known>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn stamp(path: &Path) -> Option<Stamp> {
    let data = fs::metadata(path).ok()?;
    Some(Stamp::new(data.len(), data.mtime(), data.mtime_nsec()))
}

fn read(track: &Path, folder: Option<&Path>, side: u32) -> Option<Cover> {
    embedded(track)
        .and_then(|bytes| shrink(&bytes, side))
        .or_else(|| {
            let folder = folder?;
            let size = fs::metadata(folder).ok()?.len();
            let bytes = (size <= MAX_BYTES).then(|| fs::read(folder).ok())?;
            shrink(&bytes?, side)
        })
}

/// The front cover in the tags or, if none says it is, the first picture.
fn embedded(track: &Path) -> Option<Vec<u8>> {
    let options = ParseOptions::new().read_properties(false);
    let mut probe = Probe::new(BufReader::new(File::open(track).ok()?)).options(options);
    if let Some(by_name) = FileType::from_path(track) {
        probe = probe.set_file_type(by_name);
    }
    let file = probe.guess_file_type().ok()?.read().ok()?;
    let pictures = || file.tags().iter().flat_map(|tag| tag.pictures());
    let front = pictures().find(|picture| picture.pic_type() == PictureType::CoverFront);
    let picture = front.or_else(|| pictures().next())?;
    Some(picture.data().to_vec())
}

/// The file that is the cover of the folder of the track.
pub fn in_folder(track: &Path) -> Option<PathBuf> {
    let files = fs::read_dir(track.parent()?).ok()?.flatten();
    let covers = files.filter_map(|file| {
        let name = file.file_name().to_str()?.to_lowercase();
        let rank = NAMES.iter().position(|known| *known == name)?;
        Some((rank, file.path())).filter(|(_, path)| path.is_file())
    });
    covers.min().map(|(_, path)| path)
}

/// With the side of ishell-android, as it does it: one point of the picture for each pixel, and
/// not an average, so that the colors are its own. A larger one is to be seen as it is, and each
/// pixel is an average. No pixel is made up: a small picture is not enlarged, except to that side.
fn shrink(bytes: &[u8], side: u32) -> Option<Cover> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    reader.limits(limits);
    let picture = reader
        .decode()
        .inspect_err(|error| tracing::debug!(%error, "a cover can't be read"))
        .ok()?;
    let (width, height) = picture.dimensions();
    // What is transparent has any color.
    let over_black = |Rgba([red, green, blue, alpha]): Rgba<u8>| {
        [red, green, blue].map(|channel| (u16::from(channel) * u16::from(alpha) / 255) as u8)
    };
    if side <= Cover::SIDE {
        let middle = |at: u32, of: u32| (2 * at + 1) * of / (2 * side);
        let places = (0..side * side).map(|at| (at % side, at / side));
        let colors = places.map(|(x, y)| picture.get_pixel(middle(x, width), middle(y, height)));
        return Some(Cover::new(side, colors.map(over_black)));
    }
    let side = side.min(width.max(height)).max(Cover::SIDE);
    let small = picture.resize_exact(side, side, FilterType::Triangle);
    let colors = small.to_rgba8();
    Some(Cover::new(side, colors.pixels().copied().map(over_black)))
}

#[cfg(test)]
mod tests {
    use image::{ImageFormat, Rgb, RgbImage, RgbaImage};
    use lofty::config::WriteOptions;
    use lofty::picture::{MimeType, Picture};
    use lofty::tag::TagExt;

    use super::*;
    use crate::library::testing::audio;

    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];

    /// A picture whose left half has one color, and the right half the other.
    fn halves(left: [u8; 3], right: [u8; 3], width: u32, height: u32) -> Vec<u8> {
        let color = |x| if x < width / 2 { left } else { right };
        let picture = RgbImage::from_fn(width, height, |x, _| Rgb(color(x)));
        let mut bytes = Cursor::new(Vec::new());
        picture.write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    fn embed(track: &Path, pictures: &[(PictureType, Vec<u8>)]) {
        let mut file = lofty::read_from_path(track).unwrap();
        let tag = file.primary_tag_mut().unwrap();
        for (kind, bytes) in pictures {
            let picture = Picture::unchecked(bytes.clone())
                .pic_type(*kind)
                .mime_type(MimeType::Png)
                .build();
            tag.push_picture(picture);
        }
        tag.save_to_path(track, WriteOptions::default()).unwrap();
    }

    /// The colors of the first row of the cover, without what repeats.
    fn row(cover: Option<Cover>) -> Vec<[u8; 3]> {
        let colors = cover.map(|cover| cover.colors().unwrap());
        let mut row = colors.unwrap_or_default();
        row.truncate(Cover::SIDE as usize);
        row.dedup();
        row
    }

    #[test]
    fn the_cover_in_the_tags_comes_before_the_one_in_the_folder() {
        let directory = tempfile::tempdir().unwrap();
        for extension in ["mp3", "flac", "ogg", "opus", "m4a"] {
            let folder = directory.path().join(extension);
            fs::create_dir(&folder).unwrap();
            let track = folder.join("a").with_extension(extension);
            fs::copy(audio(extension), &track).unwrap();
            let covers = Covers::default();
            assert_eq!(covers.of(&track, Cover::SIDE), None, "{extension}");

            fs::write(folder.join("Folder.PNG"), halves(RED, RED, 40, 40)).unwrap();
            assert_eq!(row(covers.of(&track, Cover::SIDE)), [RED], "{extension}");
            fs::write(folder.join("cover.jpg"), halves(BLUE, BLUE, 40, 40)).unwrap();
            assert_eq!(row(covers.of(&track, Cover::SIDE)), [BLUE], "{extension}");

            // The atoms of an .m4a don't say what each picture is.
            let mut pictures = vec![(PictureType::CoverFront, halves(RED, BLUE, 40, 40))];
            if extension != "m4a" {
                pictures.insert(0, (PictureType::CoverBack, halves(BLUE, RED, 40, 40)));
            }
            embed(&track, &pictures);
            assert_eq!(
                row(covers.of(&track, Cover::SIDE)),
                [RED, BLUE],
                "{extension}"
            );
        }
    }

    #[test]
    fn the_file_of_the_cover_is_only_the_one_in_the_folder() {
        let directory = tempfile::tempdir().unwrap();
        let track = directory.path().join("a.flac");
        fs::copy(audio("flac"), &track).unwrap();
        embed(
            &track,
            &[(PictureType::CoverFront, halves(RED, RED, 40, 40))],
        );
        // A folder with this name is not a picture.
        fs::create_dir(directory.path().join("cover.jpg")).unwrap();
        assert_eq!(in_folder(&track), None);
        let cover = directory.path().join("Folder.png");
        fs::write(&cover, halves(BLUE, BLUE, 40, 40)).unwrap();
        assert_eq!(in_folder(&track), Some(cover));
    }

    #[test]
    fn a_picture_that_can_not_be_read_is_as_if_it_were_not_there() {
        let directory = tempfile::tempdir().unwrap();
        let track = directory.path().join("a.flac");
        fs::copy(audio("flac"), &track).unwrap();
        embed(
            &track,
            &[(PictureType::CoverFront, b"not a picture".to_vec())],
        );
        let covers = Covers::default();
        assert_eq!(covers.of(&track, Cover::SIDE), None);
        let cover = directory.path().join("cover.png");
        fs::write(&cover, &halves(RED, RED, 40, 40)[..60]).unwrap();
        assert_eq!(covers.of(&track, Cover::SIDE), None);
        // Only its header, which says it is huge.
        let mut huge = halves(RED, RED, 40, 40);
        huge[16..20].copy_from_slice(&50_000_u32.to_be_bytes());
        fs::write(&cover, huge).unwrap();
        assert_eq!(covers.of(&track, Cover::SIDE), None);
        assert_eq!(
            covers.of(&directory.path().join("gone.flac"), Cover::SIDE),
            None
        );
    }

    #[test]
    fn any_size_becomes_the_same_and_keeps_its_colors() {
        for (width, height) in [(1, 1), (16, 16), (17, 300), (1_500, 1_500)] {
            let cover = shrink(&halves(RED, BLUE, width, height), Cover::SIDE).unwrap();
            assert_eq!(cover.side, 16);
            let row = row(Some(cover));
            let whole = if width == 1 {
                vec![BLUE]
            } else {
                vec![RED, BLUE]
            };
            assert_eq!(row, whole, "{width}×{height}");
        }
        // Nothing is seen through it.
        let clear = RgbaImage::from_pixel(20, 20, Rgba([255, 255, 255, 0]));
        let mut bytes = Cursor::new(Vec::new());
        clear.write_to(&mut bytes, ImageFormat::Png).unwrap();
        assert_eq!(row(shrink(&bytes.into_inner(), Cover::SIDE)), [[0, 0, 0]]);
    }

    #[test]
    fn what_did_not_change_is_not_read_again() {
        let directory = tempfile::tempdir().unwrap();
        let track = directory.path().join("a.flac");
        fs::copy(audio("flac"), &track).unwrap();
        embed(
            &track,
            &[(PictureType::CoverFront, halves(RED, RED, 40, 40))],
        );
        let covers = Covers::default();
        covers.of(&track, Cover::SIDE);
        // To notice if it is read again.
        covers
            .known()
            .get_mut(&(track.clone(), Cover::SIDE))
            .unwrap()
            .cover = None;
        assert_eq!(covers.of(&track, Cover::SIDE), None);
        fs::write(directory.path().join("cover.jpg"), "new").unwrap();
        assert_eq!(row(covers.of(&track, Cover::SIDE)), [RED]);

        for number in 0..=REMEMBERED {
            covers.of(&directory.path().join(number.to_string()), Cover::SIDE);
        }
        assert!(covers.known().len() <= REMEMBERED);
    }

    #[test]
    fn a_large_one_is_as_large_as_asked_and_only_the_last_is_remembered() {
        let directory = tempfile::tempdir().unwrap();
        let track = directory.path().join("a.flac");
        fs::copy(audio("flac"), &track).unwrap();
        let cover = directory.path().join("cover.png");
        fs::write(&cover, halves(RED, BLUE, 600, 300)).unwrap();
        let covers = Covers::default();
        for (asked, side) in [(0, 1), (64, 64), (300, 300), (9_999, Cover::MOST)] {
            let cover = covers.of(&track, asked).unwrap();
            assert_eq!(cover.side, side);
            let colors = cover.colors().unwrap();
            // Whole, whatever its shape: the first column is of one half, and the last of the other.
            if side > 1 {
                assert_eq!((colors[0], colors[colors.len() - 1]), (RED, BLUE));
            }
        }
        let mut known: Vec<_> = covers.known().keys().map(|(_, side)| *side).collect();
        known.sort_unstable();
        assert_eq!(known, [1, 64, Cover::MOST]);
        // It is not enlarged.
        fs::write(&cover, halves(RED, BLUE, 40, 30)).unwrap();
        assert_eq!(covers.of(&track, 512).unwrap().side, 40);
    }
}
