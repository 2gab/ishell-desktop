// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the scan decides by, with no I/O.
//!
//! Pure on purpose: after 1.0 it may move to `ishell-core`.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// A path as the user wrote it, with the `~` of `~/music` replaced by `home`. `None`
/// if the result is not absolute: only whoever typed it knows relative to what.
pub fn expand_home(typed: &str, home: Option<&Path>) -> Option<PathBuf> {
    let path = match typed.strip_prefix('~') {
        Some("") => home?.to_owned(),
        Some(rest) if rest.starts_with('/') => home?.join(rest.trim_start_matches('/')),
        // `~someone` too: it is a relative path for whoever has no shell.
        _ => PathBuf::from(typed),
    };
    path.is_absolute().then_some(path)
}

/// The `file://` URI of an absolute path. Every byte that a URI can't have as it is
/// becomes `%XX`, so a name that is not UTF-8 is not lost.
pub fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(char::from(*byte));
            }
            _ => write!(uri, "%{byte:02X}").expect("writing to a String doesn't fail"),
        }
    }
    uri
}

/// The path that [`file_uri`] made the URI of. `None` for any other kind.
pub fn file_path(uri: &str) -> Option<PathBuf> {
    let mut rest = uri.strip_prefix("file://")?.bytes();
    let mut path = Vec::with_capacity(rest.len());
    while let Some(byte) = rest.next() {
        path.push(match byte {
            b'%' => {
                let mut digit = || char::from(rest.next()?).to_digit(16);
                (digit()? * 16 + digit()?) as u8
            }
            _ => byte,
        });
    }
    let path = PathBuf::from(OsString::from_vec(path));
    path.is_absolute().then_some(path)
}

/// Whether `uri` is of something inside the folder that has the URI `folder`.
pub fn is_inside(uri: &str, folder: &str) -> bool {
    let folder = folder.trim_end_matches('/');
    uri.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// By the extension, without opening the file.
pub fn is_audio(path: &Path) -> bool {
    const EXTENSIONS: [&str; 10] = [
        "mp3", "flac", "ogg", "oga", "opus", "m4a", "m4b", "mp4", "aac", "wav",
    ];
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

/// Trash, thumbnails and what other systems leave behind (`._farol.mp3`).
pub fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.as_bytes().starts_with(b"."))
}

/// What tells that a file has changed, without opening it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub size: i64,
    /// In nanoseconds since the epoch: a tag editor may keep the size and take less
    /// than a second.
    pub mtime: i64,
}

impl Stamp {
    pub fn new(size: u64, seconds: i64, nanoseconds: i64) -> Self {
        Self {
            size: i64::try_from(size).unwrap_or(i64::MAX),
            mtime: seconds
                .saturating_mul(1_000_000_000)
                .saturating_add(nanoseconds),
        }
    }

    /// Whether the file has to be read again, given what the index has of it. What the
    /// index doesn't know counts as a change.
    pub fn changed_since(self, size: Option<i64>, mtime: Option<i64>) -> bool {
        (Some(self.size), Some(self.mtime)) != (size, mtime)
    }
}

/// Why a folder can't be in the library along with another that already is. Both would
/// have the same files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlap {
    Same,
    /// The new one is inside the other.
    Inside,
    /// The other is inside the new one.
    Contains,
}

pub fn overlap(new: &Path, other: &Path) -> Option<Overlap> {
    if new == other {
        Some(Overlap::Same)
    } else if new.starts_with(other) {
        Some(Overlap::Inside)
    } else if other.starts_with(new) {
        Some(Overlap::Contains)
    } else {
        None
    }
}

/// A text as the search compares it: lower case, and without the accents of the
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
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn a_path_survives_being_a_uri() {
        for name in [
            &b"/m/farol.mp3"[..],
            b"/m/50% #1?.mp3",
            b"/m/mar\xe9 \xff.ogg",
        ] {
            let path = Path::new(OsStr::from_bytes(name));
            assert_eq!(file_path(&file_uri(path)).as_deref(), Some(path));
        }
        for uri in [
            "content://media/1",
            "/m/a.mp3",
            "file://m",
            "file:///a%2",
            "file:///%zz",
        ] {
            assert_eq!(file_path(uri), None, "{uri}");
        }
    }

    #[test]
    fn only_the_home_of_the_user_is_expanded() {
        let home = Some(Path::new("/home/lia"));
        let expand = |typed| expand_home(typed, home);
        assert_eq!(expand("~"), Some("/home/lia".into()));
        assert_eq!(expand("~/Music"), Some("/home/lia/Music".into()));
        assert_eq!(expand("~//Music"), Some("/home/lia/Music".into()));
        assert_eq!(expand("/mnt/a ~/b"), Some("/mnt/a ~/b".into()));
        for typed in ["", "Music", "./Music", "~davi/Music"] {
            assert_eq!(expand(typed), None, "{typed}");
        }
        assert_eq!(expand_home("~/Music", None), None);
        assert_eq!(expand_home("/mnt", None), Some("/mnt".into()));
    }

    #[test]
    fn a_uri_keeps_every_byte_of_the_name() {
        let uri = |bytes: &[u8]| file_uri(Path::new(OsStr::from_bytes(bytes)));
        assert_eq!(uri(b"/a/b-c_d.e~1.mp3"), "file:///a/b-c_d.e~1.mp3");
        assert_eq!(
            uri("/a b/maré.mp3".as_bytes()),
            "file:///a%20b/mar%C3%A9.mp3"
        );
        assert_eq!(uri(b"/mar\xe9.mp3"), "file:///mar%E9.mp3");
        assert_eq!(uri(b"/100%25?#.mp3"), "file:///100%2525%3F%23.mp3");
    }

    #[test]
    fn inside_means_below_and_not_the_same_prefix() {
        assert!(is_inside("file:///a/b/c.mp3", "file:///a"));
        assert!(is_inside("file:///a/b", "file:///"));
        assert!(!is_inside("file:///ab/c.mp3", "file:///a"));
        assert!(!is_inside("file:///a", "file:///a"));
    }

    #[test]
    fn audio_is_known_by_the_extension() {
        for name in [
            "a.mp3", "a.FLAC", "a.b.opus", "a.m4a", "a.wav", "a.Ogg", "a.aac",
        ] {
            assert!(is_audio(Path::new(name)), "{name}");
        }
        for name in ["mp3", "a.mp3.part", "a.jpg", "a.lrc", "a"] {
            assert!(!is_audio(Path::new(name)), "{name}");
        }
        assert!(is_audio(Path::new(OsStr::from_bytes(b"mar\xe9.mp3"))));
        assert!(is_hidden(Path::new("/a/._b.mp3")));
        assert!(!is_hidden(Path::new("/.a/b.mp3")));
    }

    #[test]
    fn a_file_changed_if_its_size_or_time_did() {
        let stamp = Stamp::new(10, 1_700_000_000, 5);
        assert_eq!(stamp.mtime, 1_700_000_000_000_000_005);
        assert!(!stamp.changed_since(Some(10), Some(stamp.mtime)));
        assert!(stamp.changed_since(Some(11), Some(stamp.mtime)));
        // Older is a change too: a backup was restored.
        assert!(stamp.changed_since(Some(10), Some(stamp.mtime + 1)));
        assert!(stamp.changed_since(Some(10), None));
        assert!(stamp.changed_since(None, None));
    }

    #[test]
    fn folders_overlap_by_whole_names() {
        let overlap = |new, other| overlap(Path::new(new), Path::new(other));
        assert_eq!(overlap("/a/b", "/a/b"), Some(Overlap::Same));
        assert_eq!(overlap("/a/b", "/a"), Some(Overlap::Inside));
        assert_eq!(overlap("/a", "/a/b"), Some(Overlap::Contains));
        assert_eq!(overlap("/a/bc", "/a/b"), None);
    }

    #[test]
    fn the_search_ignores_case_and_accents() {
        assert_eq!(fold("CORAÇÃO de Maré"), "coracao de mare");
        assert_eq!(fold("mare\u{301}"), "mare");
        assert_eq!(fold("日本"), "日本");
    }
}
