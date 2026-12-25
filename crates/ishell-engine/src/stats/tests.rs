// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The numbers over a made-up history, and who is told of them.

use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use ishell_core::history::{EndReason, PlayRecord};
use ishell_core::library::{Library as Index, ScannedTrack, SourceDescriptor, SourceKind};
use ishell_proto::event::{HistoryState, LibraryState};

use super::*;
use crate::library::{tags, watch};

/// UTC-3, all year.
const SAO_PAULO: i32 = -180;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

struct World {
    index: Index,
    store: ListeningHistory,
}

impl World {
    /// Tracks of four minutes: artist, album and title. Without an album, it is empty.
    fn new(tracks: &[[&str; 3]]) -> Self {
        let index = Index::open(":memory:").unwrap();
        let store = ListeningHistory::new(index.shared_connection());
        let world = Self { index, store };
        world.scan(tracks);
        world
    }

    /// The library has only these from now on.
    fn scan(&self, tracks: &[[&str; 3]]) {
        let tracks = tracks.iter().map(|[artist, album, title]| ScannedTrack {
            uri: format!("/{artist}/{album}/{title}"),
            title: (*title).to_owned(),
            artist: Some((*artist).to_owned()),
            album: Some((*album).to_owned()).filter(|album| !album.is_empty()),
            duration_ms: Some(4 * MINUTE),
            ..ScannedTrack::default()
        });
        let source = SourceDescriptor {
            kind: SourceKind::File,
            root: "/".to_owned(),
        };
        let scan = self.index.begin_scan(source).unwrap();
        self.index.upsert_batch(&scan, tracks.collect()).unwrap();
        self.index.finish_scan(scan).unwrap();
    }

    fn id(&self, title: &str) -> String {
        let found = self.index.search(title, 9, 0).unwrap().tracks;
        let track = found.into_iter().find(|track| track.title == title);
        track.unwrap_or_else(|| panic!("no {title}")).id
    }

    /// Heard for so many minutes. With less than two it is a skip.
    fn play(&self, title: &str, at_ms: i64, minutes: i64) {
        self.record(&self.id(title), at_ms, minutes);
    }

    fn record(&self, recording_id: &str, at_ms: i64, minutes: i64) {
        let play = PlayRecord {
            recording_id: recording_id.to_owned(),
            started_at: at_ms,
            ended_at: at_ms + minutes * MINUTE,
            played_ms: minutes * MINUTE,
            track_ms: 4 * MINUTE,
            end_reason: EndReason::Skipped,
            context_playlist_id: None,
        };
        self.store.record_play(play).unwrap();
    }

    fn stats(&self, today: &str) -> StatsState {
        calculate(&self.store, day(today), SAO_PAULO).unwrap()
    }
}

fn day(text: &str) -> Day {
    Day::parse(text).unwrap()
}

/// An hour of the day, in São Paulo.
fn at(text: &str, hour: i64) -> i64 {
    day(text).start_ms(SAO_PAULO) + hour * HOUR
}

fn bars(stats: &PeriodStats) -> (TimeUnit, String, Vec<u64>) {
    let timeline = stats.timeline.clone().unwrap();
    let minutes = timeline.listening_ms.iter().map(|ms| ms / 60_000);
    (timeline.by, timeline.from.to_string(), minutes.collect())
}

#[test]
fn each_period_has_its_days() {
    let world = World::new(&[["Vela Norte", "Costa Clara", "Farol"]]);
    for date in [
        "2025-12-31",
        "2026-01-01",
        "2026-11-24",
        "2026-11-25",
        "2026-12-17",
        "2026-12-18",
        "2026-12-24",
    ] {
        world.play("Farol", at(date, 12), 4);
    }
    let stats = world.stats("2026-12-24");
    let plays = [&stats.week, &stats.month, &stats.year, &stats.all].map(|period| period.plays);
    assert_eq!(plays, [2, 4, 6, 7]);
    for period in [&stats.week, &stats.month, &stats.year, &stats.all] {
        assert_eq!(period.listening_ms, u64::from(period.plays) * 240_000);
        assert_eq!(period.tracks, 1);
        // The bars add up to the total.
        let bars = &period.timeline.as_ref().unwrap().listening_ms;
        assert_eq!(bars.iter().sum::<u64>(), period.listening_ms);
    }
    let week = (
        TimeUnit::Day,
        "2026-12-18".to_owned(),
        vec![4, 0, 0, 0, 0, 0, 4],
    );
    assert_eq!(bars(&stats.week), week);
    let (by, from, month) = bars(&stats.month);
    assert_eq!((by, &*from, month.len()), (TimeUnit::Day, "2026-11-25", 30));
    let year = vec![4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 12];
    assert_eq!(
        bars(&stats.year),
        (TimeUnit::Month, "2026-01-01".to_owned(), year)
    );
    let (by, from, all) = bars(&stats.all);
    assert_eq!((by, &*from, all.len()), (TimeUnit::Month, "2025-12-01", 13));
}

#[test]
fn a_short_time_is_by_day() {
    let world = World::new(&[["Vela Norte", "Costa Clara", "Farol"]]);
    world.play("Farol", at("2026-01-02", 12), 4);
    let of = |today: &str| {
        let stats = world.stats(today);
        [&stats.year, &stats.all].map(|period| {
            let (by, from, bars) = bars(period);
            (by, from, bars.len())
        })
    };
    let (days, months) = (TimeUnit::Day, TimeUnit::Month);
    let (year, first) = ("2026-01-01".to_owned(), "2026-01-02".to_owned());
    let january = [(days, year.clone(), 31), (days, first.clone(), 30)];
    assert_eq!(of("2026-01-31"), january);
    let february = [(months, year.clone(), 2), (days, first, 31)];
    assert_eq!(of("2026-02-01"), february);
    assert_eq!(
        of("2026-02-02"),
        [(months, year.clone(), 2), (months, year, 2)]
    );
    // The clock went back.
    let ahead = bars(&world.stats("2025-12-30").all);
    assert_eq!(ahead, (days, "2026-01-02".to_owned(), vec![4]));
}

#[test]
fn a_play_is_of_the_day_it_started_in_sao_paulo() {
    let world = World::new(&[["Vela Norte", "Costa Clara", "Farol"]]);
    // 23:59 of the 17th, when it is already the 18th in Greenwich.
    world.play("Farol", at("2026-12-18", 0) - MINUTE, 4);
    let stats = world.stats("2026-12-24");
    assert!(stats.week.is_empty());
    assert_eq!(stats.month.plays, 1);
    world.play("Farol", at("2026-12-18", 0), 3);
    // 23:59 of the 24th, already the 25th in Greenwich.
    world.play("Farol", at("2026-12-25", 0) - MINUTE, 2);
    let stats = world.stats("2026-12-24");
    assert_eq!(bars(&stats.week).2, [3, 0, 0, 0, 0, 0, 2]);
    // And the new year comes three hours later.
    world.play("Farol", at("2027-01-01", 0) - MINUTE, 4);
    assert_eq!(world.stats("2026-12-31").year.plays, 4);
    assert!(world.stats("2027-01-01").year.is_empty());
}

#[test]
fn the_most_played_come_first() {
    let world = World::new(&[
        ["Vela Norte", "Costa Clara", "Farol"],
        ["Vela Norte", "", "Sal"],
        ["Lia Prado", "Ilha", "Cais"],
        ["Lia Prado", "Ilha", "Barco"],
        ["Bruma Lenta", "Neblina", "Vazante"],
    ]);
    let now = at("2026-12-24", 12);
    for (at, (title, minutes)) in (0..).zip([
        ("Sal", 4),
        ("Sal", 4),
        // As many plays as Sal, and less time.
        ("Farol", 3),
        ("Farol", 4),
        // The same in everything: by name.
        ("Cais", 4),
        ("Barco", 4),
        // Only a skip: its time is there, and it is in no list.
        ("Vazante", 1),
    ]) {
        world.play(title, now + at * HOUR, minutes);
    }
    let week = world.stats("2026-12-24").week;
    let titles: Vec<_> = week.top_tracks.iter().map(|track| &*track.title).collect();
    assert_eq!(titles, ["Sal", "Farol", "Barco", "Cais"]);
    assert_eq!((week.plays, week.tracks), (6, 4));
    assert_eq!(week.listening_ms, 24 * 60_000);
    let artists: Vec<_> = week
        .top_artists
        .iter()
        .map(|a| (&*a.name, a.plays))
        .collect();
    assert_eq!(artists, [("Vela Norte", 4), ("Lia Prado", 2)]);
    // A track without an album is in none.
    let albums: Vec<_> = week
        .top_albums
        .iter()
        .map(|a| (&*a.title, a.plays))
        .collect();
    assert_eq!(albums, [("Ilha", 2), ("Costa Clara", 2)]);
}

#[test]
fn there_are_only_so_many_in_a_list() {
    let titles: Vec<_> = (0..30).map(|number| format!("Faixa {number:02}")).collect();
    let tracks: Vec<_> = titles
        .iter()
        .map(|title| ["Vela Norte", "", title])
        .collect();
    let world = World::new(&tracks);
    for (hour, title) in (0..).zip(&titles) {
        world.play(title, at("2026-12-23", 0) + hour * HOUR, 4);
    }
    let week = world.stats("2026-12-24").week;
    assert_eq!((week.tracks, week.top_tracks.len()), (30, 20));
}

#[test]
fn a_track_that_left_the_library_is_still_there() {
    let world = World::new(&[
        ["Vela Norte", "Costa Clara", "Farol"],
        ["Lia Prado", "Ilha", "Cais"],
    ]);
    for hour in 0..2 {
        world.play("Farol", at("2026-12-24", hour), 4);
    }
    world.play("Cais", at("2026-12-24", 3), 4);
    let before = world.stats("2026-12-24").week;
    world.scan(&[["Lia Prado", "Ilha", "Cais"]]);
    let after = world.stats("2026-12-24").week;
    let gone = &after.top_tracks[0];
    assert_eq!(
        (&*gone.title, gone.plays, &gone.recording_id),
        ("Farol", 2, &None)
    );
    assert!(after.top_tracks[1].recording_id.is_some());
    assert_eq!(after.top_artists, before.top_artists);
    assert_eq!(after.top_albums, before.top_albums);
    assert_eq!(after.listening_ms, before.listening_ms);
}

#[test]
fn an_empty_history_has_nothing() {
    let world = World::new(&[["Vela Norte", "Costa Clara", "Farol"]]);
    let expected = StatsState {
        today: day("2026-12-24"),
        ..StatsState::default()
    };
    assert_eq!(world.stats("2026-12-24"), expected);
    // Old enough to be out of the week, and nothing else is empty.
    world.play("Farol", at("2026-12-01", 9), 4);
    let stats = world.stats("2026-12-24");
    assert_eq!(stats.week, PeriodStats::default());
    assert!(!stats.month.is_empty());
}

const PATIENCE: Duration = Duration::from_secs(10);

/// The thread, over an empty library.
fn started() -> (Stats, Receiver<StatsState>, Arc<Library>, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let library = Library::open_with(
        &directory.path().join("library.sqlite3"),
        None,
        watch::QUIET,
        Box::new(tags::read),
        None,
        Arc::new(|_| {}),
    );
    let library = Arc::new(library.unwrap());
    let (tell, told) = mpsc::channel();
    let stats = Stats::start(signals(), Arc::clone(&library), move |news| {
        if let News::Stats(state) = news {
            drop(tell.send(state));
        }
    });
    (stats.unwrap(), told, library, directory)
}

#[test]
fn nothing_is_read_while_nobody_is_subscribed() {
    let (stats, told, _library, _directory) = started();
    let quiet = Duration::from_millis(50);
    assert!(told.recv_timeout(quiet).is_err());
    stats.signals.want(true);
    let first = told.recv_timeout(PATIENCE).unwrap();
    assert!(first.all.is_empty());
    // The same is not told again.
    stats.signals.hear(&News::History(HistoryState::default()));
    stats.signals.hear(&News::Library(LibraryState::default()));
    assert!(told.recv_timeout(quiet).is_err());
}

#[test]
fn who_asks_gets_it_without_a_subscription() {
    let (stats, told, _library, _directory) = started();
    stats.refresh();
    assert!(told.try_recv().is_ok());
    stats.refresh();
    assert!(told.try_recv().is_err());
}

#[test]
fn another_day_is_told_with_nothing_heard() {
    let (stats, told, library, _directory) = started();
    stats.refresh();
    let today = told.try_recv().unwrap().today;
    let now = today.start_ms(library.utc_offset_minutes(0).unwrap()) + 12 * HOUR;
    let mut reader = stats.reader.lock().unwrap();
    assert!(reader.read(now, false).is_ok());
    assert!(told.try_recv().is_err());
    assert!(reader.read(now + 24 * HOUR, false).is_ok());
    assert_eq!(told.try_recv().unwrap().today, today.plus(1));
}

/// Three years of someone who listens to 45 tracks a day, of a library with four thousand.
#[test]
#[ignore = "it takes long to prepare, and only says something with --release"]
fn fifty_thousand_plays_take_less_than_a_blink() {
    const PLAYS: i64 = 50_000;
    const TRACKS: i64 = 4_000;
    let names: Vec<_> = (0..TRACKS)
        .map(|number| {
            let (artist, album) = (number / 40, number / 10);
            [
                format!("Artista {artist}"),
                format!("Disco {album}"),
                format!("Faixa {number}"),
            ]
        })
        .collect();
    let tracks: Vec<_> = names
        .iter()
        .map(|name| name.each_ref().map(String::as_str))
        .collect();
    let world = World::new(&tracks);
    let ids = (0..TRACKS).map(|number| {
        let artist = format!("Artista {}", number / 40);
        let album = format!("Disco {}", number / 10);
        let tracks = world.index.tracks(&artist, Some(&album)).unwrap();
        let title = format!("Faixa {number}");
        tracks
            .into_iter()
            .find(|track| track.title == title)
            .unwrap()
            .id
    });
    let ids: Vec<_> = ids.collect();
    let end = at("2026-12-24", 12);
    for number in 0..PLAYS {
        // The first ones play more often, and one in five is a skip.
        let random = number * 7_919 % 10_007;
        let track = random * random / 10_007 * TRACKS / 10_007;
        let started = end - number * 32 * MINUTE;
        let minutes = if number % 5 == 0 { 1 } else { 4 };
        world.record(&ids[track as usize], started, minutes);
    }
    let today = day("2026-12-24");
    let time = |work: &dyn Fn()| {
        let mut times: Vec<_> = (0..11)
            .map(|_| {
                let start = Instant::now();
                work();
                start.elapsed()
            })
            .collect();
        times.sort();
        (times[5], times[10])
    };
    let all = time(&|| {
        let stats = of_period(&world.store, StatsPeriod::All, today, SAO_PAULO).unwrap();
        assert_eq!(stats.plays, 40_000);
    });
    let every = time(&|| drop(calculate(&world.store, today, SAO_PAULO).unwrap()));
    println!("all: median {:?}, worst {:?}", all.0, all.1);
    println!(
        "the four periods: median {:?}, worst {:?}",
        every.0, every.1
    );
    assert!(all.1 < Duration::from_millis(100), "{all:?}");
}
