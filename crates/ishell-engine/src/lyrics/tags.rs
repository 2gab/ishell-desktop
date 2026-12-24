// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The lyrics that a file has in its tags, and which of them all is shown.
//!
//! Pure on purpose: after 1.0 it moves to `ishell-core`.

use ishell_proto::event::{LyricsLine, LyricsSource, LyricsWord};

use super::lrc::{self, Lyrics, MAX_BYTES};

/// What the tags of a file have, as it is there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tags {
    /// The `SYLT` frames of ID3, without their headers.
    pub synced: Vec<Vec<u8>>,
    /// `USLT`, `LYRICS`, `UNSYNCEDLYRICS` and `©lyr`. Many programs put a `.lrc` in them.
    pub texts: Vec<String>,
}

/// The first that has lyrics: the `.lrc`, even if it isn't synced, since someone put it there;
/// then what is synced in the tags, and then what isn't. The tags are only read without the
/// first.
pub fn choose(lrc: Option<&[u8]>, tags: impl FnOnce() -> Tags) -> Option<(LyricsSource, Lyrics)> {
    if let Some(lyrics) = lrc.and_then(lrc::read) {
        return Some((LyricsSource::Lrc, lyrics));
    }
    let Tags { synced, texts } = tags();
    let small = |size: usize| size <= MAX_BYTES;
    let mut synced = synced.iter().filter(|frame| small(frame.len()));
    let texts = texts.iter().filter(|text| small(text.len()));
    let mut texts: Vec<_> = texts.filter_map(|text| lrc::parse(text)).collect();
    // The synced ones first, and each kind in its order.
    texts.sort_by_key(|lyrics| !lyrics.is_synced());
    let found = synced.find_map(|frame| sylt(frame));
    let found = found.or_else(|| texts.into_iter().next())?;
    Some((LyricsSource::Tag, found))
}

/// A `SYLT` frame: encoding, language, unit of time, kind, a description, and then texts,
/// each with its time after it.
///
/// Each text is a line, unless one of them starts with a line break: then they are words.
fn sylt(frame: &[u8]) -> Option<Lyrics> {
    /// The other is frames of MPEG, whose length isn't in here.
    const MILLISECONDS: u8 = 2;
    let (head, body) = frame.split_at_checked(6)?;
    let (encoding, unit) = (head[0], head[4]);
    if encoding > 3 || unit != MILLISECONDS {
        return None;
    }
    let (_, mut rest) = text(body, encoding)?;
    let mut entries = Vec::new();
    while let Some((text, after)) = text(rest, encoding)
        && let Some((at, after)) = after.split_first_chunk()
    {
        entries.push((text, u64::from(u32::from_be_bytes(*at))));
        rest = after;
    }
    let starts_line = |text: &str| text.starts_with(['\n', '\r']);
    let are_words = entries.iter().skip(1).any(|(text, _)| starts_line(text));
    let mut lines: Vec<LyricsLine> = Vec::new();
    for (text, at_ms) in entries {
        if !are_words || lines.is_empty() || starts_line(&text) {
            lines.push(LyricsLine {
                at_ms: Some(at_ms),
                ..LyricsLine::default()
            });
        }
        let word = LyricsWord {
            at_ms,
            text: text.trim_start_matches(['\n', '\r']).to_owned(),
            end_ms: None,
        };
        if let Some(line) = lines.last_mut() {
            line.words.push(word);
        }
    }
    for line in &mut lines {
        line.text = lrc::joined(&mut line.words);
        // One alone is the line.
        if line.words.len() < 2 {
            line.words.clear();
        }
    }
    lines.sort_by_key(|line| line.at_ms);
    let lyrics = Lyrics {
        lines,
        offset_ms: 0,
    };
    lyrics.is_synced().then_some(lyrics)
}

/// The text up to its end mark, and what comes after it.
fn text(bytes: &[u8], encoding: u8) -> Option<(String, &[u8])> {
    let is_wide = matches!(encoding, 1 | 2);
    if !is_wide {
        let end = bytes.iter().position(|byte| *byte == 0)?;
        let (text, rest) = (&bytes[..end], &bytes[end + 1..]);
        let text = if encoding == 0 {
            text.iter().copied().map(char::from).collect()
        } else {
            String::from_utf8_lossy(text).into_owned()
        };
        return Some((text, rest));
    }
    let end = bytes
        .as_chunks()
        .0
        .iter()
        .position(|pair| *pair == [0, 0])?
        * 2;
    let (text, rest) = (&bytes[..end], &bytes[end + 2..]);
    // Without a mark, the first byte is the high one.
    let (text, unit): (_, fn([u8; 2]) -> u16) = match text {
        [0xff, 0xfe, text @ ..] => (text, u16::from_le_bytes),
        [0xfe, 0xff, text @ ..] => (text, u16::from_be_bytes),
        text => (text, u16::from_be_bytes),
    };
    let units = text.as_chunks().0.iter().map(|pair| unit(*pair));
    let units: Vec<_> = units.collect();
    Some((String::from_utf16_lossy(&units), rest))
}

// The cases of `EmbeddedLyricsTest`, on Android. All of the lyrics are invented.
#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// The bytes of a text with its end mark.
    fn encoded(text: &str, encoding: u8) -> Vec<u8> {
        let mut bytes: Vec<u8> = match encoding {
            0 => text.chars().map(|c| c as u8).collect(),
            1 => {
                let units = text.encode_utf16().flat_map(u16::to_le_bytes);
                [0xff, 0xfe].into_iter().chain(units).collect()
            }
            2 => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            _ => text.as_bytes().to_vec(),
        };
        bytes.extend(if matches!(encoding, 1 | 2) {
            &[0, 0][..]
        } else {
            &[0]
        });
        bytes
    }

    /// A `SYLT` frame, as the ones that programs write.
    pub fn frame(entries: &[(&str, u32)], encoding: u8, unit: u8) -> Vec<u8> {
        let mut frame = vec![encoding, b'p', b'o', b'r', unit, 1];
        frame.extend(encoded("nota", encoding));
        for (text, at) in entries {
            frame.extend(encoded(text, encoding));
            frame.extend(at.to_be_bytes());
        }
        frame
    }

    fn shown(lyrics: &Lyrics) -> Vec<(Option<u64>, &str)> {
        let lines = lyrics.lines.iter();
        lines.map(|line| (line.at_ms, line.text.as_str())).collect()
    }

    #[test]
    fn each_text_is_a_line_in_every_encoding() {
        for encoding in 0..=3 {
            let entries = [("maré cheia", 1_000), ("não há vento", 2_500)];
            let lyrics = sylt(&frame(&entries, encoding, 2)).unwrap();
            let expected = [(Some(1_000), "maré cheia"), (Some(2_500), "não há vento")];
            assert_eq!(shown(&lyrics), expected, "{encoding}");
            assert!(lyrics.lines.iter().all(|line| line.words.is_empty()));
        }
    }

    #[test]
    fn a_line_break_makes_them_words() {
        let entries = [
            ("a ", 1_000),
            ("maré", 1_400),
            ("\nsobe ", 2_000),
            ("devagar", 2_300),
            ("\nfim", 3_000),
        ];
        let lyrics = sylt(&frame(&entries, 3, 2)).unwrap();
        let expected = [
            (Some(1_000), "a maré"),
            (Some(2_000), "sobe devagar"),
            (Some(3_000), "fim"),
        ];
        assert_eq!(shown(&lyrics), expected);
        let words = |line: usize| {
            let words = lyrics.lines[line].words.iter();
            words.map(|word| word.at_ms).collect::<Vec<_>>()
        };
        assert_eq!([words(1), words(2)], [vec![2_000, 2_300], vec![]]);
    }

    #[test]
    fn a_damaged_frame_has_what_can_be_read() {
        let whole = frame(&[("um", 1_000), ("dois", 2_000)], 3, 2);
        assert_eq!(sylt(&whole[..whole.len() - 2]).unwrap().lines.len(), 1);
        for size in 0..whole.len() {
            let _ = sylt(&whole[..size]);
        }
        assert_eq!(sylt(&frame(&[("um", 1_000)], 3, 1)), None);
        assert_eq!(sylt(&frame(&[("um", 1_000)], 3, 2)[..12]), None);
        assert_eq!(sylt(&frame(&[], 3, 2)), None);
    }

    #[test]
    fn the_lrc_comes_first_and_then_what_is_synced() {
        let tags = || Tags {
            synced: vec![vec![9], frame(&[("do quadro", 1_000)], 3, 2)],
            texts: vec!["da tag".to_owned(), "[00:01.00]lrc na tag".to_owned()],
        };
        let first = |lrc: Option<&str>, tags: Tags| {
            let (source, lyrics) = choose(lrc.map(str::as_bytes), || tags)?;
            Some((source, lyrics.lines[0].text.clone()))
        };
        let (lrc, tag) = (LyricsSource::Lrc, LyricsSource::Tag);
        let found = |source, text: &str| Some((source, text.to_owned()));
        assert_eq!(first(Some("[00:01]x"), tags()), found(lrc, "x"));
        // Even if it isn't synced.
        assert_eq!(first(Some("solta"), tags()), found(lrc, "solta"));
        // One with nothing but headers has no lyrics.
        assert_eq!(first(Some("[ar:Ana]"), tags()), found(tag, "do quadro"));
        assert_eq!(first(None, tags()), found(tag, "do quadro"));
        let texts = Tags {
            synced: Vec::new(),
            ..tags()
        };
        assert_eq!(first(None, texts), found(tag, "lrc na tag"));
        let plain = Tags {
            texts: vec!["  \n".to_owned(), "da tag".to_owned(), "outra".to_owned()],
            ..Tags::default()
        };
        assert_eq!(first(None, plain), found(tag, "da tag"));
        assert_eq!(first(None, Tags::default()), None);
    }
}
