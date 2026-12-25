// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The recorder over a real library, with the cases of `PlayHistoryRecorderTest`, in
//! ishell-android. What the player says is in the tests of the player and of the queue.

use ishell_proto::event::ConfigState;
use tempfile::TempDir;

use super::*;
use crate::library::testing::{put, recording};
use crate::library::{tags, watch};

const PATIENCE: Duration = Duration::from_secs(10);
const START: i64 = 1_798_000_000_000;

struct Fixture {
    history: Option<History>,
    library: Library,
    news: Receiver<News>,
    tell: Sender<News>,
    directory: TempDir,
}

impl Fixture {
    fn new(titles: &[&str]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let music = directory.path().join("music");
        for title in titles {
            put(&music.join(title).with_extension("flac"), title);
        }
        let library = Library::open_with(
            &directory.path().join("library.sqlite3"),
            None,
            watch::QUIET,
            Box::new(tags::read),
            None,
            Arc::new(|_| {}),
        );
        let library = library.unwrap();
        library.add_folder(music.to_str().unwrap()).unwrap();
        for title in titles {
            recording(&library, title);
        }
        let (tell, news) = mpsc::channel();
        let mut fixture = Self {
            history: None,
            library,
            news,
            tell,
            directory,
        };
        fixture.open("on");
        assert_eq!(fixture.state(), HistoryState::default());
        fixture
    }

    /// `on` is `history` in the config.
    fn open(&mut self, on: &str) {
        let (signals, inbox) = signals();
        signals.hear(&set(on));
        let tell = self.tell.clone();
        let history = History::open(inbox, &self.library, self.file(), move |news| {
            drop(tell.send(news))
        });
        self.history = Some(history.unwrap());
    }

    /// Everything that was told is done when it returns.
    fn close(&mut self) {
        self.history.take().unwrap().stop(PATIENCE);
    }

    fn file(&self) -> PathBuf {
        self.directory.path().join("play-checkpoint.txt")
    }

    fn history(&self) -> &History {
        self.history.as_ref().unwrap()
    }

    fn hear(&self, news: &News) {
        self.history().signals.hear(news);
    }

    /// A track of 200 seconds, started at this minute.
    fn play(&self, title: &str, minute: i64, seconds: i64) -> PlayRecord {
        let started_at = START + minute * 60_000;
        PlayRecord {
            recording_id: recording(&self.library, title),
            started_at,
            ended_at: started_at + seconds * 1000,
            played_ms: seconds * 1000,
            track_ms: 200_000,
            end_reason: EndReason::Completed,
            context_playlist_id: None,
        }
    }

    fn state(&self) -> HistoryState {
        match self.news.recv_timeout(PATIENCE).unwrap() {
            News::History(state) => state,
            News::Echo(echo) => panic!("{echo:?}"),
            _ => unreachable!(),
        }
    }

    fn recent(&self, limit: u32) -> String {
        let recent = self.history().recent(Some(limit)).unwrap().tracks;
        let titles: Vec<_> = recent.into_iter().map(|track| track.title).collect();
        titles.join(" ")
    }
}

fn set(on: &str) -> News {
    let values = [("history".to_owned(), on.to_owned())].into();
    News::Config(ConfigState {
        values,
        ..ConfigState::default()
    })
}

#[test]
fn everything_is_recorded_and_only_a_play_counts() {
    let fixture = Fixture::new(&["a", "b"]);
    fixture.hear(&News::Heard(fixture.play("a", 0, 150)));
    let state = fixture.state();
    let last = state.last.unwrap();
    assert_eq!((state.plays, &*last.title, last.counted), (1, "a", true));
    assert_eq!((last.played_ms, last.end), (150_000, PlayEnd::Completed));

    fixture.hear(&News::Heard(fixture.play("b", 5, 20)));
    let state = fixture.state();
    let last = state.last.unwrap();
    assert_eq!((state.plays, &*last.title, last.counted), (1, "b", false));
    assert_eq!(fixture.recent(9), "a");

    let plays = |title| {
        let id = recording(&fixture.library, title);
        fixture.history().track(&id).unwrap()
    };
    let expected = TrackPlays {
        plays: 1,
        last_played_at_ms: Some(START as u64),
    };
    assert_eq!(plays("a"), expected);
    assert_eq!(plays("b"), TrackPlays::default());
    let unknown = fixture.history().track("nope").unwrap();
    assert_eq!(unknown, TrackPlays::default());

    // A track that the library doesn't have is left out, and nobody hears of it.
    let mut gone = fixture.play("a", 9, 150);
    gone.recording_id = "nope".to_owned();
    fixture.hear(&News::Heard(gone));
    // What can't be is told, and the next is recorded.
    let mut wrong = fixture.play("a", 9, 150);
    wrong.played_ms += 1;
    fixture.hear(&News::Heard(wrong));
    match fixture.news.recv_timeout(PATIENCE).unwrap() {
        News::Echo(echo) => {
            assert_eq!(echo.text, ": history · falha ao gravar o play");
            assert_eq!(echo.level, Level::Warn);
        }
        _ => panic!("no echo"),
    }
    fixture.hear(&News::Heard(fixture.play("a", 10, 150)));
    assert_eq!(fixture.state().plays, 2);
}

#[test]
fn the_last_tracks_come_once_each() {
    let fixture = Fixture::new(&["a", "b", "c"]);
    for (minute, title) in [(0, "c"), (10, "a"), (20, "b"), (30, "a")] {
        fixture.hear(&News::Heard(fixture.play(title, minute, 150)));
        fixture.state();
    }
    assert_eq!(fixture.recent(9), "a b c");
    assert_eq!(fixture.recent(2), "a b");
    assert_eq!(fixture.recent(0), "");
    let last = fixture.history().recent(Some(1)).unwrap().tracks.remove(0);
    assert_eq!(last.duration_ms, Some(200_000));
}

#[test]
fn clearing_deletes_what_does_not_count_too() {
    let fixture = Fixture::new(&["a"]);
    fixture.hear(&News::Heard(fixture.play("a", 0, 150)));
    fixture.hear(&News::Heard(fixture.play("a", 5, 3)));
    assert_eq!(fixture.history().clear(), Ok(2));
    let states = [fixture.state(), fixture.state(), fixture.state()];
    assert_eq!(states[2], HistoryState::default());
    assert_eq!(fixture.recent(9), "");
    assert_eq!(fixture.history().clear(), Ok(0));
}

#[test]
fn off_it_records_nothing_and_deletes_nothing() {
    let mut fixture = Fixture::new(&["a"]);
    fixture.hear(&News::Heard(fixture.play("a", 0, 150)));
    fixture.hear(&News::Hearing(fixture.play("a", 5, 150)));
    fixture.close();
    assert!(fixture.file().is_file());
    assert_eq!(fixture.state().plays, 1);

    // What another daemon left is dropped.
    fixture.open("off");
    assert!(!fixture.file().exists());
    fixture.hear(&News::Hearing(fixture.play("a", 10, 150)));
    fixture.hear(&News::Heard(fixture.play("a", 10, 160)));
    // What matters is how it is when the play ends.
    fixture.hear(&set("on"));
    fixture.close();
    assert!(!fixture.file().exists());
    assert_eq!(fixture.state().plays, 1);
    assert!(fixture.news.try_recv().is_err());
}

#[test]
fn what_a_dead_daemon_left_is_recorded_once() {
    let mut fixture = Fixture::new(&["a"]);
    fixture.hear(&News::Hearing(fixture.play("a", 0, 100)));
    // Dead, for the history: nothing says that the track is over.
    fixture.close();
    let left = fs::read_to_string(fixture.file()).unwrap();
    fixture.open("on");
    let state = fixture.state();
    assert_eq!(state, fixture.state());
    let last = state.last.unwrap();
    assert_eq!((state.plays, last.end), (1, PlayEnd::Stopped));
    assert_eq!(last.played_ms, 100_000);
    assert!(!fixture.file().exists());

    // It died after recording, and before deleting the file.
    fixture.close();
    fs::write(fixture.file(), left).unwrap();
    fixture.open("on");
    assert_eq!(fixture.state().plays, 1);
    assert!(!fixture.file().exists());

    // Half of a file.
    fixture.close();
    fs::write(fixture.file(), "version=1\nrecording_id=a\n").unwrap();
    fixture.open("on");
    assert_eq!(fixture.state().plays, 1);
    assert!(!fixture.file().exists());
}

#[test]
fn a_play_that_is_over_leaves_no_checkpoint() {
    let mut fixture = Fixture::new(&["a"]);
    fixture.hear(&News::Hearing(fixture.play("a", 0, 30)));
    fixture.hear(&News::Heard(fixture.play("a", 0, 150)));
    fixture.close();
    assert_eq!(fixture.state().plays, 1);
    assert!(!fixture.file().exists());
}
