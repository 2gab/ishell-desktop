// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The text of a `.lrc`, with the rules of ishell-android:
//!
//! - `[mm:ss]`, `[mm:ss.x]`, `[mm:ss.xx]` and `[mm:ss.xxx]`, also with `:` before the
//!   fraction. A line with many times is there once for each.
//! - `<mm:ss.xx>` before a word says when it starts and, after the last, when it ends.
//! - `[offset:+120]`, in milliseconds. The other headers, such as `[ar:]`, are left out.
//! - A time with no text is a pause. A line that isn't valid is skipped, and only it.
//! - Without any time, it is a text that isn't synced.
//!
//! Pure on purpose: after 1.0 it moves to `ishell-core`.

use ishell_proto::event::{LyricsLine, LyricsWord};

/// A larger one is not lyrics.
pub const MAX_BYTES: usize = 512 * 1024;

/// What the lines may take, since a short file can repeat the same one many times.
const MAX_COST: usize = 2 * MAX_BYTES;

/// About what a line or a word takes besides its text.
const COST: usize = 48;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lyrics {
    /// By time. All of them have one, or none.
    pub lines: Vec<LyricsLine>,
    /// What `[offset:]` says.
    pub offset_ms: i64,
}

impl Lyrics {
    pub fn is_synced(&self) -> bool {
        self.lines.first().is_some_and(|line| line.at_ms.is_some())
    }
}

/// `None` if there is no lyrics in it.
pub fn read(bytes: &[u8]) -> Option<Lyrics> {
    parse(&decode(bytes))
}

/// By the mark at the start, or UTF-8 or, when it isn't valid, Latin-1.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = bytes.as_chunks().0.iter().map(|pair| unit(*pair));
        let units: Vec<_> = units.collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xef, 0xbb, 0xbf, text @ ..] => String::from_utf8_lossy(text).into_owned(),
        [0xff, 0xfe, text @ ..] => utf16(text, u16::from_le_bytes),
        [0xfe, 0xff, text @ ..] => utf16(text, u16::from_be_bytes),
        text => match std::str::from_utf8(text) {
            Ok(text) => text.to_owned(),
            Err(_) => text.iter().copied().map(char::from).collect(),
        },
    }
}

pub fn parse(text: &str) -> Option<Lyrics> {
    let mut offset_ms = 0;
    let mut timed = Vec::new();
    let mut untimed = Vec::new();
    let mut cost = 0;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let text = text.replace("\r\n", "\n");
    for line in text.split(['\n', '\r']) {
        let line = line.trim();
        let (times, rest) = times(line);
        if let Some(first) = times.first() {
            let (text, words) = words(rest.trim(), *first);
            cost += times.len() * (COST + text.len() + words.len() * COST + text.len());
            if cost > MAX_COST {
                return None;
            }
            timed.extend(times.iter().map(|at| at_time(*at, *first, &text, &words)));
        } else if let Some((name, value)) = header(line) {
            if name.eq_ignore_ascii_case("offset") {
                let value = value.strip_prefix('+').unwrap_or(value);
                offset_ms = value.parse().unwrap_or(offset_ms);
            }
        } else {
            // In a file with times, it is a line that isn't valid.
            untimed.push(line);
        }
    }
    if !timed.is_empty() {
        // The ones with the same time stay in the order of the file.
        timed.sort_by_key(|line| line.at_ms);
        return Some(Lyrics {
            lines: timed,
            offset_ms,
        });
    }
    let first = untimed.iter().position(|line| !line.is_empty())?;
    let last = untimed.iter().rposition(|line| !line.is_empty())?;
    let line = |text: &&str| LyricsLine {
        text: (*text).to_owned(),
        ..LyricsLine::default()
    };
    Some(Lyrics {
        lines: untimed[first..=last].iter().map(line).collect(),
        offset_ms: 0,
    })
}

/// The times at the start of a line, and what comes after them.
fn times(line: &str) -> (Vec<u64>, &str) {
    let (mut times, mut rest) = (Vec::new(), line);
    while let Some((inside, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']'))
        && let Some(at) = time(inside)
    {
        times.push(at);
        rest = after;
    }
    (times, rest)
}

/// `1:05.25`, in milliseconds.
fn time(text: &str) -> Option<u64> {
    let digits = |text: &str, most: usize| {
        let valid = (1..=most).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
        valid.then(|| text.parse::<u64>().ok()).flatten()
    };
    let (minutes, rest) = text.trim().split_once(':')?;
    let (seconds, fraction) = match rest.split_once(['.', ':']) {
        Some((seconds, fraction)) => (seconds, Some(fraction)),
        None => (rest, None),
    };
    let (minutes, seconds) = (digits(minutes, 3)?, digits(seconds, 2)?);
    let fraction = match fraction {
        None => 0,
        Some(text) => digits(text, 3)? * [100, 10, 1][text.len() - 1],
    };
    (seconds < 60).then_some((minutes * 60 + seconds) * 1000 + fraction)
}

/// `[ar: Vela Norte]`
fn header(line: &str) -> Option<(&str, &str)> {
    let inside = line.strip_prefix('[')?.strip_suffix(']')?;
    let (name, value) = inside.split_once(':')?;
    let name = name.trim_end();
    let valid = |b: u8| b.is_ascii_alphabetic() || b == b'#';
    (!name.is_empty() && name.bytes().all(valid)).then_some((name, value.trim()))
}

/// The text without the times of its words, and the words, if it has their times. The line
/// starts at `at_ms`, and so does what is before the first time.
fn words(line: &str, at_ms: u64) -> (String, Vec<LyricsWord>) {
    let mut tags = Vec::new();
    let mut from = 0;
    while let Some(start) = line[from..].find('<').map(|at| from + at) {
        let end = line[start..].find('>').map(|at| start + at);
        from = start + 1;
        if let Some(end) = end
            && let Some(at) = time(&line[start + 1..end])
        {
            tags.push((start, end + 1, at));
            from = end + 1;
        }
    }
    let Some((first, ..)) = tags.first() else {
        return (line.to_owned(), Vec::new());
    };
    let word = |at_ms, text: &str| LyricsWord {
        at_ms,
        text: text.to_owned(),
        end_ms: None,
    };
    let mut words = Vec::new();
    let lead = line[..*first].trim_start();
    if !lead.is_empty() {
        words.push(word(at_ms, lead));
    }
    for (index, (_, start, at)) in tags.iter().enumerate() {
        let end = tags.get(index + 1).map_or(line.len(), |next| next.0);
        if *start < end {
            words.push(word(*at, &line[*start..end]));
        } else if let Some(last) = words.last_mut() {
            last.end_ms.get_or_insert(*at);
        }
    }
    (joined(&mut words), words)
}

/// The text of the words, whose ends have no spaces.
pub fn joined(words: &mut Vec<LyricsWord>) -> String {
    if let Some(first) = words.first_mut() {
        first.text = first.text.trim_start().to_owned();
    }
    if let Some(last) = words.last_mut() {
        last.text.truncate(last.text.trim_end().len());
    }
    words.retain(|word| !word.text.is_empty());
    words.iter().map(|word| word.text.as_str()).collect()
}

/// The line at one of its times. The words were written for the first.
fn at_time(at_ms: u64, first_ms: u64, text: &str, words: &[LyricsWord]) -> LyricsLine {
    let shift = |ms: u64| (ms + at_ms).saturating_sub(first_ms);
    let words = words.iter().map(|word| LyricsWord {
        at_ms: shift(word.at_ms),
        text: word.text.clone(),
        end_ms: word.end_ms.map(shift),
    });
    LyricsLine {
        at_ms: Some(at_ms),
        text: text.to_owned(),
        words: words.collect(),
    }
}

// The cases of `LrcParserTest`, on Android. All of the lyrics are invented.
#[cfg(test)]
mod tests {
    use super::*;

    fn synced(text: &str) -> Lyrics {
        let lyrics = parse(text).unwrap();
        assert!(lyrics.is_synced(), "{lyrics:?}");
        lyrics
    }

    fn at(lyrics: &Lyrics) -> Vec<u64> {
        lyrics.lines.iter().filter_map(|line| line.at_ms).collect()
    }

    fn texts(lyrics: &Lyrics) -> Vec<&str> {
        lyrics.lines.iter().map(|line| line.text.as_str()).collect()
    }

    fn starts(line: &LyricsLine) -> Vec<(u64, &str)> {
        let words = line.words.iter();
        words.map(|word| (word.at_ms, word.text.as_str())).collect()
    }

    #[test]
    fn a_time_has_any_width_of_fraction() {
        let lyrics = synced(
            "[00:01]sem fração\n[00:02.5]décimos\n[00:03.25]centésimos\n[00:04.125]milésimos\n\
             [00:05:50]dois pontos\n[ 0:6 ]espaços\n[100:00.00]três dígitos",
        );
        let expected = [1_000, 2_500, 3_250, 4_125, 5_500, 6_000, 6_000_000];
        assert_eq!(at(&lyrics), expected);
        assert_eq!(lyrics.lines[1].text, "décimos");
    }

    #[test]
    fn a_line_is_there_once_for_each_time() {
        let lyrics = synced("[00:12.00][01:30.00]refrão inventado\n[00:20.00]verso do meio");
        assert_eq!(at(&lyrics), [12_000, 20_000, 90_000]);
        let expected = ["refrão inventado", "verso do meio", "refrão inventado"];
        assert_eq!(texts(&lyrics), expected);
    }

    #[test]
    fn the_lines_are_sorted_and_ties_stay_as_in_the_file() {
        let lyrics = synced("[00:10.00]b\n[00:05.00]a\n[00:10.00]c");
        assert_eq!(texts(&lyrics), ["a", "b", "c"]);
    }

    #[test]
    fn the_offset_has_either_sign() {
        for (tag, offset) in [
            ("+120", 120),
            ("-80", -80),
            (" 250", 250),
            ("abc", 0),
            ("", 0),
        ] {
            let lyrics = synced(&format!("[offset:{tag}]\n[00:01.00]x"));
            assert_eq!(lyrics.offset_ms, offset, "{tag}");
        }
        assert_eq!(synced("[Offset: +5]\n[00:01.00]x").offset_ms, 5);
    }

    #[test]
    fn a_header_is_never_a_line() {
        let lyrics = synced(
            "[ar:Banda Exemplo]\n[ti:Fita Antiga]\n[length: 3:40]\n[by:alguém]\n[#:nota]\n\
             [00:01.00]primeira linha",
        );
        assert_eq!(texts(&lyrics), ["primeira linha"]);
    }

    #[test]
    fn the_words_have_their_times() {
        let lyrics = synced("[00:12.00]<00:12.00>mas <00:12.40>eu <00:12.80>continuo<00:13.50>");
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "mas eu continuo");
        let expected = [(12_000, "mas "), (12_400, "eu "), (12_800, "continuo")];
        assert_eq!(starts(line), expected);
        let ends: Vec<_> = line.words.iter().map(|word| word.end_ms).collect();
        assert_eq!(ends, [None, None, Some(13_500)]);
        // What is before the first time starts with the line.
        let lyrics = synced("[00:10.00]um <00:10.50>dois");
        assert_eq!(
            starts(&lyrics.lines[0]),
            [(10_000, "um "), (10_500, "dois")]
        );
        // Not a time.
        let lyrics = synced("[00:10.00]um < dois <3 <00:75.00> <00:11.00>três");
        assert_eq!(lyrics.lines[0].text, "um < dois <3 <00:75.00> três");
        // Only times: a pause, and not their text.
        let lyrics = synced("[00:10.00]<00:10.00> <00:11.00>");
        assert_eq!(
            (&*lyrics.lines[0].text, lyrics.lines[0].words.len()),
            ("", 0)
        );
        assert!(synced("[00:01.00]só linha").lines[0].words.is_empty());
    }

    #[test]
    fn the_words_go_with_each_copy_of_the_line() {
        let lyrics = synced("[00:10.00][01:10.00]<00:10.00>de <00:10.50>novo<00:11.00>");
        assert_eq!(
            starts(&lyrics.lines[0]),
            [(10_000, "de "), (10_500, "novo")]
        );
        assert_eq!(
            starts(&lyrics.lines[1]),
            [(70_000, "de "), (70_500, "novo")]
        );
        assert_eq!(lyrics.lines[1].words[1].end_ms, Some(71_000));
        // The first time that is written may not be the first of the track.
        let lyrics = synced("[01:10.00][00:10.00]<01:10.50>novo");
        assert_eq!(starts(&lyrics.lines[0]), [(10_500, "novo")]);
    }

    #[test]
    fn a_time_without_text_is_a_pause_and_a_blank_line_is_nothing() {
        let lyrics = synced("[00:01.00]antes\n\n[00:05.00]\n[00:09.00]depois");
        assert_eq!(texts(&lyrics), ["antes", "", "depois"]);
    }

    #[test]
    fn a_line_ends_in_any_way() {
        let lyrics = synced("[00:01.00]a\r\n[00:02.00]b\r[00:03.00]c\n[00:04.00]d");
        assert_eq!(texts(&lyrics), ["a", "b", "c", "d"]);
        let plain = parse("um\r\ndois\r\n\r\ntrês").unwrap();
        assert_eq!(texts(&plain), ["um", "dois", "", "três"]);
    }

    #[test]
    fn every_encoding_is_read() {
        let text = "[ti:canção]\n[00:01.00]não há coração";
        let utf16 = |unit: fn(u16) -> [u8; 2]| text.encode_utf16().flat_map(unit).collect();
        let latin: Vec<u8> = text.chars().map(|c| c as u8).collect();
        for (mark, bytes) in [
            (&b""[..], text.as_bytes().to_vec()),
            (b"\xef\xbb\xbf", text.as_bytes().to_vec()),
            (b"\xff\xfe", utf16(u16::to_le_bytes)),
            (b"\xfe\xff", utf16(u16::to_be_bytes)),
            (b"", latin),
        ] {
            let lyrics = read(&[mark, &bytes].concat()).unwrap();
            assert_eq!(texts(&lyrics), ["não há coração"], "{mark:?}");
        }
    }

    #[test]
    fn a_line_that_is_not_valid_is_skipped_alone() {
        let lyrics = synced(
            "[00:01.00]válida um\n[00:75.00]segundos impossíveis\n[refrão]\n\
             texto solto sem tempo\n[xx:yy]lixo\n[1000:00]minutos\n[00:01.]fração\n\
             <00:02.00>sem tempo de linha\n[00:03.00]válida dois",
        );
        assert_eq!(texts(&lyrics), ["válida um", "válida dois"]);
    }

    #[test]
    fn without_any_time_it_is_not_synced() {
        let text = "\n\n[ar:Banda Exemplo]\nprimeira estrofe\n\nsegunda estrofe\n\n";
        let lyrics = parse(text).unwrap();
        assert!(!lyrics.is_synced());
        assert_eq!(texts(&lyrics), ["primeira estrofe", "", "segunda estrofe"]);
    }

    #[test]
    fn with_no_text_there_are_no_lyrics() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("[ar:Banda Exemplo]\n[ti:Fita Antiga]\n"), None);
    }

    #[test]
    fn a_line_repeated_too_many_times_is_not_lyrics() {
        let line = format!("{}{}", "[00:01.00]".repeat(10_000), "a".repeat(10_000));
        assert!(line.len() < MAX_BYTES);
        assert_eq!(parse(&line), None);
    }
}
