// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! How times, counts and reasons are written, with the texts of ishell-android.

use ishell_proto::backup::Preview;
use ishell_proto::history::TrackPlays;
use ishell_proto::library::{MissingTrack, Reason, fold};

/// `1:01`
pub fn time(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// `44.1k`, from the number in Hz.
pub fn sample_rate(hertz: u32) -> String {
    format!("{:.1}k", f64::from(hertz) / 1000.0)
}

/// `3h 2min`
pub fn long_time(ms: u64) -> String {
    let seconds = ms / 1000;
    match (seconds / 3600, seconds / 60 % 60) {
        (0, 0) => format!("{seconds}s"),
        (0, minutes) => format!("{minutes}min"),
        (hours, minutes) => format!("{hours}h {minutes}min"),
    }
}

/// How long ago, both in Unix milliseconds: `2d`.
pub fn ago(now_ms: u64, then_ms: u64) -> String {
    let minutes = now_ms.saturating_sub(then_ms) / 60_000;
    let (hours, days) = (minutes / 60, minutes / (24 * 60));
    match (minutes, hours, days) {
        (0, ..) => "agora".to_owned(),
        (..60, ..) => format!("{minutes}min"),
        (_, ..24, _) => format!("{hours}h"),
        (_, _, ..30) => format!("{days}d"),
        _ => format!("{}mo", days / 30),
    }
}

/// The same with a single letter: `12m`.
pub fn short_ago(now_ms: u64, then_ms: u64) -> String {
    ago(now_ms, then_ms).replace("min", "m")
}

/// `plays 9 · last 2d`, or `nunca tocada`
pub fn plays(plays: &TrackPlays, now_ms: u64) -> String {
    match plays.last_played_at_ms {
        Some(last) if plays.plays > 0 => {
            format!("plays {} · last {}", plays.plays, ago(now_ms, last))
        }
        _ => "nunca tocada".to_owned(),
    }
}

/// `1 faixa`, `2 faixas`: a word whose plural only takes an `s`.
pub fn count(number: u32, word: &str) -> String {
    let plural = if number == 1 { "" } else { "s" };
    format!("{number} {word}{plural}")
}

/// What there is, with a dot between them.
pub fn join(parts: impl IntoIterator<Item = Option<String>>) -> String {
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    parts.join(" · ")
}

pub fn reason(reason: Reason) -> &'static str {
    match reason {
        Reason::Mbid => "mesmo mbid",
        Reason::AudioHash => "mesmo áudio",
        Reason::Tags => "mesmas tags",
        Reason::Place => "mesmo lugar",
        Reason::Title => "mesmo título",
        Reason::FileName => "mesmo arquivo",
    }
}

/// Where a missing track is: `na fila · 2 playlists · 14 plays`.
pub fn whereabouts(track: &MissingTrack) -> String {
    let some = |number, word| (number > 0).then(|| count(number, word));
    join([
        track.in_queue.then(|| "na fila".to_owned()),
        some(track.playlists, "playlist"),
        some(track.plays, "play"),
    ])
}

pub fn candidates(track: &MissingTrack) -> String {
    match track.candidates {
        0 => "sem candidatos".to_owned(),
        number => count(number, "candidato"),
    }
}

/// `Farol`, from `Vela Norte - Farol`. Only with a dash or the like between them: in
/// `Vela Norte (ao vivo)` the name is part of the title.
pub fn without_artist<'a>(title: &'a str, artist: &str) -> &'a str {
    let whole = title.trim();
    let artist = fold(artist.trim());
    let mut ends = whole.char_indices().rev().map(|(at, _)| at);
    let end = ends.find(|at| !artist.is_empty() && fold(&whole[..*at]) == artist);
    let rest = end.map(|at| whole[at..].trim_start());
    let rest = rest.and_then(|rest| rest.strip_prefix(['-', '–', '—', ':', '|', '·']));
    let rest = rest.filter(|rest| rest.starts_with(char::is_whitespace));
    rest.map_or(title, str::trim_start)
}

/// How many keys of the config are named.
const FEW_KEYS: usize = 4;

/// What an import would do, for whoever has to confirm it. First, what is lost.
pub fn about_import(preview: &Preview) -> Vec<String> {
    let mut lines = vec![
        "substitui a library, o histórico e as playlists atuais".to_owned(),
        String::new(),
        format!("{:<10}{:>10}{:>14}", "", "agora", "do arquivo"),
    ];
    let (now, file) = (&preview.current, &preview.file);
    for (name, now, file) in [
        ("playlists", now.playlists, file.playlists),
        ("commits", now.commits, file.commits),
        ("fila", now.queue, file.queue),
        ("plays", now.plays, file.plays),
    ] {
        lines.push(format!("{name:<10}{now:>10}{file:>14}"));
    }
    lines.push(String::new());
    let keys: Vec<_> = preview.config.iter().map(|key| key.key.as_str()).collect();
    lines.push(match keys.len().checked_sub(FEW_KEYS) {
        None | Some(0) if keys.is_empty() => "config: nada muda".to_owned(),
        None | Some(0) => format!("config: muda {}", keys.join(", ")),
        Some(more) => format!("config: muda {} e mais {more}", keys[..FEW_KEYS].join(", ")),
    });
    let folders = u32::try_from(preview.folders.len()).unwrap_or(u32::MAX);
    if folders > 0 {
        let folders = count(folders, "pasta");
        lines.push(format!("ficam: {folders} deste computador, [desktop]"));
    }
    lines.push("ficam: os offsets de letra, que não vão no arquivo".to_owned());
    lines.push("antes, uma cópia do banco atual fica ao lado dele".to_owned());
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plays_say_how_many_and_when() {
        const MINUTE: u64 = 60_000;
        let line = |count, minutes: u64| {
            let last_played_at_ms = Some(1_000_000 * MINUTE - minutes * MINUTE);
            let track = TrackPlays {
                plays: count,
                last_played_at_ms,
            };
            plays(&track, 1_000_000 * MINUTE)
        };
        assert_eq!(line(0, 0), "nunca tocada");
        for (minutes, ago) in [
            (0, "agora"),
            (59, "59min"),
            (60, "1h"),
            (23 * 60, "23h"),
            (48 * 60, "2d"),
            (29 * 24 * 60, "29d"),
            (65 * 24 * 60, "2mo"),
        ] {
            assert_eq!(line(9, minutes), format!("plays 9 · last {ago}"));
        }
    }

    #[test]
    fn a_sample_rate_has_one_decimal() {
        assert_eq!(sample_rate(44_100), "44.1k");
        assert_eq!(sample_rate(48_000), "48.0k");
        assert_eq!(sample_rate(11_025), "11.0k");
    }

    #[test]
    fn one_is_not_many() {
        assert_eq!(count(1, "faixa"), "1 faixa");
        assert_eq!(count(0, "faixa"), "0 faixas");
        assert_eq!(join([Some("a".into()), None, Some("b".into())]), "a · b");
    }

    #[test]
    fn the_title_loses_only_the_artist_it_is_under() {
        for (title, artist, left) in [
            ("Vela Norte - Farol", "Vela Norte", "Farol"),
            ("ÍCARO — Sal", "Icaro", "Sal"),
            ("I\u{301}caro: Sal", "Ícaro", "Sal"),
            ("Vela Norte (ao vivo)", "Vela Norte", "Vela Norte (ao vivo)"),
            ("Vela Norte", "Vela Norte", "Vela Norte"),
            ("Vela Norte - ", "Vela Norte", "Vela Norte - "),
            ("Maré-cheia", "Maré", "Maré-cheia"),
            ("Marejada - Sal", "Maré", "Marejada - Sal"),
            ("- Sal", "", "- Sal"),
        ] {
            assert_eq!(without_artist(title, artist), left);
        }
    }
}
