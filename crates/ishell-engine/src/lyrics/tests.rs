// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The lyrics with a real library, and a player that is only its news. All of the lyrics are
//! invented.

use std::fs;
use std::path::Path;
use std::sync::mpsc::RecvTimeoutError;

use ishell_proto::event::{LyricsSource, PlayerState, QueueItem};
use tempfile::TempDir;

use super::*;
use crate::library::testing::{put, recording};

const PATIENCE: Duration = Duration::from_secs(10);
/// Long enough for what must not come.
const SILENCE: Duration = Duration::from_millis(300);

struct Bench {
    directory: TempDir,
    signals: Signals,
    library: Arc<Library>,
    lyrics: Lyrics,
    told: Receiver<LyricsState>,
}

impl Bench {
    /// With `farol.flac` and `vela.flac` in the library.
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let music = directory.path().join("music");
        put(&music.join("farol.flac"), "Farol");
        put(&music.join("vela.flac"), "Vela");
        let (signals, inbox) = signals();
        let heard = signals.clone();
        let news = move |news: News| heard.hear(&news);
        let library = Library::open(&directory.path().join("db"), None, news).unwrap();
        library.add_folder(music.to_str().unwrap()).unwrap();
        let library = Arc::new(library);
        let (sender, told) = mpsc::channel();
        let sender = std::sync::Mutex::new(sender);
        let news = move |news| {
            if let News::Lyrics(state) = news {
                let _ = sender.lock().unwrap().send(state);
            }
        };
        let file = directory.path().join("lyrics_offsets.tsv");
        let lyrics = Lyrics::open(inbox, Arc::clone(&library), file, news).unwrap();
        Self {
            directory,
            signals,
            library,
            lyrics,
            told,
        }
    }

    fn lrc(&self, name: &str) -> PathBuf {
        self.directory.path().join("music").join(name)
    }

    fn play(&self, title: Option<&str>) {
        let item = title.map(|title| QueueItem {
            recording_id: Some(recording(&self.library, title)),
            ..QueueItem::default()
        });
        let player = PlayerState {
            item,
            ..PlayerState::default()
        };
        self.signals.hear(&News::Player(player));
    }

    fn next(&self) -> LyricsState {
        self.told.recv_timeout(PATIENCE).expect("no news")
    }

    /// The first news that is as wanted: a file is often seen while it is written.
    fn until(&self, wanted: impl Fn(&LyricsState) -> bool) -> LyricsState {
        loop {
            let state = self.next();
            if wanted(&state) {
                return state;
            }
        }
    }

    fn quiet(&self) {
        let told = self.told.recv_timeout(SILENCE);
        assert_eq!(told, Err(RecvTimeoutError::Timeout));
    }
}

fn first(state: &LyricsState) -> &str {
    state.lines.first().map_or("", |line| &line.text)
}

#[test]
fn each_track_has_its_own() {
    let bench = Bench::new();
    fs::write(bench.lrc("farol.lrc"), "[offset:-50]\n[00:01.00]luz").unwrap();
    bench.play(Some("Farol"));
    let state = bench.until(|state| !state.lines.is_empty());
    assert_eq!(state.source, Some(LyricsSource::Lrc));
    assert_eq!((first(&state), state.source_offset_ms), ("luz", -50));
    assert_eq!(state.recording_id, Some(recording(&bench.library, "Farol")));
    // Without lyrics, it says which file would have them.
    bench.play(Some("Vela"));
    let state = bench.next();
    assert_eq!((state.source, state.lines.len()), (None, 0));
    assert_eq!(state.file.as_deref(), Some("vela.lrc"));
    // The volume, a pause and a seek change nothing.
    bench.play(Some("Vela"));
    bench.quiet();
    bench.play(None);
    assert_eq!(bench.next(), LyricsState::default());
}

#[test]
fn a_file_that_changes_is_seen_at_once() {
    let bench = Bench::new();
    bench.play(Some("Farol"));
    bench.next();
    // The first scan is what watches the folder.
    while bench.library.is_busy() {
        thread::sleep(Duration::from_millis(5));
    }
    let lrc = bench.lrc("farol.lrc");
    fs::write(&lrc, "[00:01]um").unwrap();
    bench.until(|state| first(state) == "um");
    fs::write(&lrc, "[00:01]dois").unwrap();
    bench.until(|state| first(state) == "dois");
    // As many editors save.
    let other = bench.lrc("outro");
    fs::write(&other, "três").unwrap();
    fs::rename(&other, &lrc).unwrap();
    let state = bench.until(|state| first(state) == "três");
    assert!(!state.is_synced());
    fs::remove_file(&lrc).unwrap();
    bench.until(|state| state.lines.is_empty());
}

#[test]
fn what_is_asked_for_is_read_now() {
    let bench = Bench::new();
    bench.play(Some("Farol"));
    bench.next();
    fs::write(bench.lrc("farol.lrc"), "[00:01]um").unwrap();
    bench.lyrics.reload(PATIENCE);
    let told: Vec<_> = bench.told.try_iter().collect();
    assert_eq!(told.last().map(first), Some("um"));
}

#[test]
fn the_offset_is_of_the_track_and_stays() {
    let bench = Bench::new();
    let offset = |ms, relative| {
        let echo = bench.lyrics.offset(ms, relative);
        (echo.text, echo.level)
    };
    let warned = |text: &str| (text.to_owned(), Level::Warn);
    let said = |text: &str| (text.to_owned(), Level::Info);
    let nothing = warned(": lyrics offset +100 · sem letra sincronizada");
    assert_eq!(offset(100, true), nothing);
    for name in ["farol.lrc", "vela.lrc"] {
        fs::write(bench.lrc(name), "[00:01]luz").unwrap();
    }
    bench.play(Some("Farol"));
    bench.until(|state| !state.lines.is_empty());
    assert_eq!(offset(20, false), said(": lyrics offset 20"));
    assert_eq!(bench.next().offset_ms, 20);
    let added = said(": lyrics offset +100 → +120 ms");
    assert_eq!(offset(100, true), added);
    assert_eq!(bench.next().offset_ms, 120);
    // The other has none, and this one still has its own.
    bench.play(Some("Vela"));
    assert_eq!(bench.next().offset_ms, 0);
    bench.play(Some("Farol"));
    assert_eq!(bench.next().offset_ms, 120);
    let id = recording(&bench.library, "Farol");
    let file = bench.directory.path().join("lyrics_offsets.tsv");
    let written = || fs::read_to_string(&file).unwrap();
    assert_eq!(written(), format!("{id}\t120\n"));
    assert_eq!(offset(-120, true), said(": lyrics offset -120 → 0 ms"));
    assert_eq!(written(), "");
    let most = said(": lyrics offset 99000 → +30000 ms");
    assert_eq!(offset(99_000, false), most);
    assert_eq!(offset(i64::MIN, true).1, Level::Info);
    // The `.lrc` is never touched.
    let lrc = fs::read_to_string(bench.lrc("farol.lrc")).unwrap();
    assert_eq!(lrc, "[00:01]luz");
}

#[test]
fn an_offset_that_is_not_written_says_so() {
    let bench = Bench::new();
    fs::write(bench.lrc("farol.lrc"), "[00:01]luz").unwrap();
    bench.play(Some("Farol"));
    bench.until(|state| !state.lines.is_empty());
    fs::create_dir(Path::new(bench.directory.path()).join("lyrics_offsets.tsv")).unwrap();
    let echo = bench.lyrics.offset(100, false);
    assert_eq!(echo.level, Level::Warn);
    assert!(echo.text.contains("não deu para gravar"), "{}", echo.text);
    assert_eq!(bench.next().offset_ms, 100);
}
