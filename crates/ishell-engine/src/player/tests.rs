// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The player on a sound card that is a test: it only runs when the test asks for
//! sound, and it breaks when told to.

use std::fs;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use super::mixer::Mixer;
use super::output::{Format, Lost, Stream};
use super::*;
use crate::library::testing::audio;

const PATIENCE: Duration = Duration::from_secs(10);
const RATE: usize = 48_000;

#[derive(Default)]
struct Card {
    /// Of the last stream that was opened, while it is.
    stream: Option<(Mixer, Lost)>,
    broken: bool,
    opened: usize,
}

type Shared = Arc<Mutex<Card>>;

struct Fake(Shared);

/// With the number it has in [`Card::opened`].
struct FakeStream(Shared, usize);

impl Drop for FakeStream {
    fn drop(&mut self) {
        let mut card = self.0.lock().unwrap();
        // The player closes a lost stream in another thread, maybe after opening the next.
        if card.opened == self.1 {
            card.stream = None;
        }
    }
}

impl Output for Fake {
    fn open(
        &mut self,
        mixer: &mut dyn FnMut(Format) -> Mixer,
        lost: Lost,
    ) -> Result<Stream, String> {
        let mut card = self.0.lock().unwrap();
        if card.broken {
            return Err("quebrada".to_owned());
        }
        let format = Format {
            rate: RATE as u32,
            channels: 2,
        };
        card.stream = Some((mixer(format), lost));
        card.opened += 1;
        Ok(Box::new(FakeStream(Arc::clone(&self.0), card.opened)))
    }

    fn route(&self) -> Vec<String> {
        vec!["fake".to_owned()]
    }
}

struct Fixture {
    player: Player,
    card: Shared,
    news: Receiver<News>,
}

fn item(name: &str) -> QueueItem {
    QueueItem {
        item_id: "i".to_owned(),
        recording_id: Some("r".to_owned()),
        identity_id: None,
        title: name.to_owned(),
        artist: None,
        album: None,
        duration_ms: None,
    }
}

impl Fixture {
    fn new() -> Self {
        Self::stalling_after(PATIENCE)
    }

    fn stalling_after(stall: Duration) -> Self {
        let card = Shared::default();
        let (sender, news) = mpsc::channel();
        let mut engine = Engine::new(Box::new(Fake(Arc::clone(&card))));
        engine.stall = stall;
        let tap = engine.tap();
        let tell = Box::new(move |news| drop(sender.send(news)));
        let player = Player::with_backend(Box::new(engine), tap, tell).unwrap();
        let fixture = Self { player, card, news };
        let first = fixture.state();
        assert!(first.stopped && !first.playing && first.item.is_none());
        assert_eq!(first.volume, 100);
        fixture
    }

    /// With a track loaded, and that already told.
    fn with(extension: &str) -> Self {
        let fixture = Self::new();
        fixture.load(extension);
        fixture
    }

    fn load(&self, extension: &str) {
        self.player
            .load(item(extension), audio(extension), Why::Pick, None)
            .unwrap();
        let state = self.state();
        assert!(state.stopped && !state.playing);
        assert_eq!(state.item.unwrap().title, extension);
    }

    /// The next one that is not for the history.
    fn next(&self) -> News {
        loop {
            let news = self.news.recv_timeout(self::PATIENCE).expect("no news");
            if !matches!(news, News::Heard(_) | News::Hearing(_)) {
                return news;
            }
        }
    }

    fn state(&self) -> PlayerState {
        match self.next() {
            News::Player(state) => state,
            // What follows it is what matters here.
            News::Ended => self.state(),
            News::Echo(echo) => panic!("{echo:?}"),
            _ => unreachable!(),
        }
    }

    /// The state that a pause leaves. The test hears faster than the clock, or the clock goes
    /// on without it, so there may be corrections of the position before it.
    fn paused(&self) -> PlayerState {
        loop {
            let state = self.state();
            if !state.playing {
                return state;
            }
        }
    }

    /// The next echo, and the last state before it.
    fn echo(&self) -> (Echo, Option<PlayerState>) {
        let mut last = None;
        loop {
            match self.next() {
                News::Player(state) => last = Some(state),
                News::Echo(echo) => return (echo, last),
                News::Ended => {}
                _ => unreachable!(),
            }
        }
    }

    /// Plays this many frames and answers the left side of them.
    fn hear(&self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        // As a real card, a little at a time, so that the decoder can keep up.
        for out in out.chunks_mut(480 * 2) {
            let mut card = self.card.lock().unwrap();
            let (mixer, _) = card.stream.as_mut().expect("no stream");
            mixer.fill(out, Duration::ZERO);
        }
        out.iter().step_by(2).copied().collect()
    }

    /// Lets the card run until the track stops. Answers how much sound there was.
    fn hear_the_rest(&self) -> usize {
        let deadline = Instant::now() + PATIENCE;
        let mut frames = 0;
        while self.player.is_playing() {
            assert!(Instant::now() < deadline, "it never ends");
            let heard = self.hear(480);
            frames += heard.iter().filter(|sample| **sample != 0.0).count();
            thread::sleep(Duration::from_millis(1));
        }
        frames
    }

    fn lose(&self, broken: bool) {
        let mut card = self.card.lock().unwrap();
        card.broken = broken;
        let (_, lost) = card.stream.as_ref().expect("no stream");
        lost.set("sumiu".to_owned()).unwrap();
    }
}

fn loudest(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |loudest, s| s.abs().max(loudest))
}

#[test]
fn with_nothing_loaded_there_is_nothing_to_play() {
    let fixture = Fixture::new();
    let player = &fixture.player;
    let nothing = Error::NothingLoaded;
    assert_eq!(player.play(), Err(nothing.clone()));
    assert_eq!(player.pause(), Err(nothing.clone()));
    assert_eq!(player.seek(0, false), Err(nothing.clone()));
    assert_eq!(nothing.to_string(), "nada tocando");
    // These make sense anyway.
    assert_eq!(player.set_volume(30, false), Ok(30));
    assert_eq!(fixture.state().volume, 30);
    assert_eq!(player.stop(), Ok(()));
    assert_eq!(fixture.card.lock().unwrap().opened, 0);
}

#[test]
fn it_plays_pauses_and_goes_on() {
    let fixture = Fixture::with("wav");
    let player = &fixture.player;
    player.play().unwrap();
    let state = fixture.state();
    assert!(state.playing && !state.stopped);
    assert_eq!(state.position_ms, 0);
    assert_eq!(state.item.unwrap().duration_ms, Some(1_000));
    assert!(player.is_playing());
    assert!(loudest(&fixture.hear(RATE / 2)) > 0.1);

    player.pause().unwrap();
    let state = fixture.paused();
    assert!(!state.stopped);
    assert_eq!(state.position_ms, 500);
    fixture.hear(1_000);
    assert_eq!(loudest(&fixture.hear(RATE)), 0.0);

    // Asking twice is the same as once.
    player.pause().unwrap();
    player.play().unwrap();
    let state = fixture.state();
    assert!(state.playing);
    assert!((500..=511).contains(&state.position_ms), "{state:?}");
    player.play().unwrap();
    assert!(loudest(&fixture.hear(1_000)) > 0.1);
    player.pause().unwrap();
    assert!(!fixture.paused().stopped);
    // It was always the same stream.
    assert_eq!(fixture.card.lock().unwrap().opened, 1);
}

#[test]
fn every_format_plays_to_the_end_and_stops() {
    for extension in ["mp3", "flac", "ogg", "opus", "m4a", "aac", "wav"] {
        let fixture = Fixture::with(extension);
        fixture.player.play().unwrap();
        assert!(fixture.state().playing);
        let frames = fixture.hear_the_rest();
        // Without the zeros of the tone itself. The aac ones have a little more.
        assert!((47_000..=49_200).contains(&frames), "{extension}: {frames}");
        let mut state = fixture.state();
        while state.playing {
            // The test hears faster than the clock, so there may be corrections.
            state = fixture.state();
        }
        assert!(state.stopped, "{extension}");
        assert_eq!(state.position_ms, 0, "{extension}");
        assert_eq!(state.item.unwrap().title, extension);

        // And again, from the start.
        fixture.player.play().unwrap();
        assert!(fixture.state().playing);
        assert!(loudest(&fixture.hear(4_800)) > 0.1, "{extension}");
    }
}

#[test]
fn a_seek_goes_there_playing_or_not() {
    let fixture = Fixture::with("flac");
    let player = &fixture.player;
    // Stopped, it is ready to play from there.
    assert_eq!(player.seek(400, false), Ok(400));
    let state = fixture.state();
    assert!(!state.playing && !state.stopped);
    assert_eq!(state.position_ms, 400);

    player.play().unwrap();
    assert_eq!(fixture.state().position_ms, 400);
    fixture.hear(RATE / 10);
    assert_eq!(player.seek(200, true), Ok(700));
    assert_eq!(fixture.state().position_ms, 700);
    assert_eq!(player.seek(-5_000, true), Ok(0));
    assert_eq!(fixture.state().position_ms, 0);
    assert!(player.is_playing());
    assert_eq!(player.seek(600, false), Ok(600));
    let frames = fixture.hear_the_rest();
    assert!((18_800..=19_200).contains(&frames), "{frames}");
}

#[test]
fn a_seek_past_the_end_is_the_end() {
    for extension in ["mp3", "opus", "m4a"] {
        let fixture = Fixture::with(extension);
        let player = &fixture.player;
        player.play().unwrap();
        fixture.state();
        let end = player.seek(i64::MAX, false).unwrap();
        assert!((1_000..=1_024).contains(&end), "{extension}: {end}");
        assert_eq!(fixture.state().position_ms, end);
        assert!(fixture.hear_the_rest() < 1_100, "{extension}");
        assert!(fixture.state().stopped, "{extension}");

        // Paused, it waits there.
        player.seek(5_000, true).unwrap();
        let state = fixture.state();
        assert!(!state.playing && !state.stopped);
        assert_eq!(state.position_ms, end);
    }
}

#[test]
fn the_volume_has_limits_and_is_heard() {
    let fixture = Fixture::with("wav");
    let player = &fixture.player;
    player.play().unwrap();
    fixture.state();
    let full = loudest(&fixture.hear(4_800));
    assert_eq!(player.set_volume(50, false), Ok(50));
    assert_eq!(fixture.state().volume, 50);
    fixture.hear(480);
    let half = loudest(&fixture.hear(4_800));
    assert!((half / full - 0.125).abs() < 0.01, "{half} of {full}");

    assert_eq!(player.set_volume(5, true), Ok(55));
    assert_eq!(player.set_volume(100, true), Ok(100));
    assert_eq!(player.set_volume(-5, true), Ok(95));
    assert_eq!(player.set_volume(-100, true), Ok(0));
    fixture.hear(480);
    assert_eq!(loudest(&fixture.hear(4_800)), 0.0);
}

#[test]
fn stop_goes_back_to_the_start() {
    let fixture = Fixture::with("ogg");
    let player = &fixture.player;
    player.play().unwrap();
    fixture.state();
    fixture.hear(RATE / 4);
    player.stop().unwrap();
    let state = fixture.state();
    assert!(state.stopped && !state.playing);
    assert_eq!(state.position_ms, 0);
    assert!(state.item.is_some());
    // Already stopped: a pause changes nothing.
    player.pause().unwrap();
    player.play().unwrap();
    assert_eq!(fixture.state().position_ms, 0);
    let frames = fixture.hear_the_rest();
    assert!((47_000..=48_000).contains(&frames), "{frames}");
}

#[test]
fn a_bad_file_leaves_what_was_playing() {
    let fixture = Fixture::with("wav");
    let player = &fixture.player;
    player.play().unwrap();
    fixture.state();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("x.flac");
    let load = || {
        player
            .load(item("Farol"), path.clone(), Why::Pick, None)
            .unwrap_err()
    };
    assert_eq!(
        load().to_string(),
        "não deu para tocar Farol: o arquivo não existe"
    );
    fs::write(&path, "nada").unwrap();
    assert_eq!(
        load().to_string(),
        "não deu para tocar Farol: formato sem suporte"
    );
    assert!(player.is_playing());
    assert!(loudest(&fixture.hear(4_800)) > 0.1);
}

#[test]
fn a_file_damaged_in_the_middle_is_not_the_end_of_the_player() {
    let directory = tempfile::tempdir().unwrap();
    for extension in ["mp3", "flac", "ogg", "opus", "m4a", "aac", "wav"] {
        let mut bytes = fs::read(audio(extension)).unwrap();
        let middle = bytes.len() / 2;
        for (index, byte) in bytes[middle..].iter_mut().enumerate() {
            *byte = (index * 31 % 251) as u8;
        }
        let path = directory.path().join(format!("x.{extension}"));
        fs::write(&path, bytes).unwrap();
        let fixture = Fixture::new();
        // The index of an m4a is at its end, so that one may not even load.
        if fixture
            .player
            .load(item("Farol"), path, Why::Pick, None)
            .is_ok()
        {
            fixture.player.play().unwrap();
            fixture.hear_the_rest();
        }
        fixture
            .player
            .load(item("wav"), audio("wav"), Why::Pick, None)
            .unwrap();
        fixture.player.play().unwrap();
        assert!(loudest(&fixture.hear(4_800)) > 0.1, "{extension}");
    }
}

#[test]
fn a_file_that_goes_away_while_stopped_is_an_error() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("x.mp3");
    fs::copy(audio("mp3"), &path).unwrap();
    let fixture = Fixture::new();
    let player = &fixture.player;
    player
        .load(item("Farol"), path.clone(), Why::Pick, None)
        .unwrap();
    player.stop().unwrap();
    fs::remove_file(&path).unwrap();
    let error = player.play().unwrap_err().to_string();
    assert_eq!(error, "não deu para tocar Farol: o arquivo não existe");
    fs::copy(audio("mp3"), &path).unwrap();
    assert_eq!(player.play(), Ok(()));
}

#[test]
fn a_lost_device_pauses_and_comes_back() {
    let fixture = Fixture::with("wav");
    let player = &fixture.player;
    player.play().unwrap();
    fixture.state();
    fixture.hear(RATE / 4);
    fixture.lose(true);
    let (echo, state) = fixture.echo();
    assert_eq!(echo.level, Level::Warn);
    let state = state.unwrap();
    assert!(!state.playing && !state.stopped);
    assert_eq!(state.position_ms, 250);

    // Nobody hears it, so it doesn't play.
    let error = player.play().unwrap_err();
    assert_eq!(error.to_string(), "sem saída de áudio: quebrada");
    assert!(!player.is_playing());

    fixture.card.lock().unwrap().broken = false;
    let (echo, _) = fixture.echo();
    assert_eq!(echo.level, Level::Ok);
    assert!(!player.is_playing(), "it doesn't start by itself");
    player.play().unwrap();
    assert_eq!(fixture.state().position_ms, 250);
    let frames = fixture.hear_the_rest();
    assert!((35_000..=36_000).contains(&frames), "{frames}");
}

#[test]
fn play_does_not_wait_for_the_next_attempt() {
    let fixture = Fixture::with("wav");
    fixture.player.play().unwrap();
    fixture.lose(false);
    fixture.echo();
    fixture.player.play().unwrap();
    assert!(loudest(&fixture.hear(4_800)) > 0.1);
}

#[test]
fn a_device_that_stops_taking_sound_is_lost() {
    let fixture = Fixture::stalling_after(Duration::from_millis(300));
    fixture.load("wav");
    fixture.player.play().unwrap();
    let (echo, state) = fixture.echo();
    assert_eq!(echo.level, Level::Warn);
    assert!(!state.unwrap().playing);
}

#[test]
fn a_position_that_drifts_is_told_again() {
    // A card that doesn't move while the clock does, as in an underrun or after the
    // computer slept.
    let fixture = Fixture::with("wav");
    fixture.player.play().unwrap();
    let first = fixture.state();
    let second = fixture.state();
    assert!(second.playing);
    assert_eq!(second.position_ms, first.position_ms);
    assert!(second.at_ms - first.at_ms > DRIFT_MS);
}

#[test]
fn a_position_that_goes_as_expected_is_not() {
    let (sender, news) = mpsc::channel();
    let player = Player::start(Null, move |news| drop(sender.send(news))).unwrap();
    player
        .load(item("wav"), audio("wav"), Why::Pick, None)
        .unwrap();
    player.play().unwrap();
    let deadline = Instant::now() + PATIENCE;
    while player.is_playing() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    player.shut_down(PATIENCE);
    let states: Vec<_> = news
        .try_iter()
        .filter_map(|news| match news {
            News::Player(state) => Some((state.playing, state.stopped)),
            News::Ended | News::Heard(_) | News::Hearing(_) => None,
            _ => panic!("only states"),
        })
        .collect();
    // Nothing, loaded, playing and ended.
    let expected = [(false, true), (false, true), (true, false), (false, true)];
    assert_eq!(states, expected);
}

/// A backend with a bug.
struct Buggy;

impl AudioBackend for Buggy {
    fn load(&mut self, _: &Path) -> Result<Option<u64>, Error> {
        Ok(None)
    }
    fn play(&mut self) -> Result<(), Error> {
        panic!("a bug");
    }
    fn pause(&mut self) {}
    fn seek(&mut self, _: u64) -> Result<(), Error> {
        Ok(())
    }
    fn set_volume(&mut self, _: u8) {}
    fn stop(&mut self) {}
    fn is_playing(&self) -> bool {
        false
    }
    fn position_ms(&self) -> u64 {
        0
    }
    fn work(&mut self) -> (Option<Event>, Option<Duration>) {
        (None, None)
    }
}

/// A backend that plays, and can't go on.
struct Failing(bool);

impl AudioBackend for Failing {
    fn load(&mut self, _: &Path) -> Result<Option<u64>, Error> {
        Ok(None)
    }
    fn play(&mut self) -> Result<(), Error> {
        self.0 = true;
        Ok(())
    }
    fn pause(&mut self) {}
    fn seek(&mut self, _: u64) -> Result<(), Error> {
        Ok(())
    }
    fn set_volume(&mut self, _: u8) {}
    fn stop(&mut self) {
        self.0 = false;
    }
    fn is_playing(&self) -> bool {
        self.0
    }
    fn position_ms(&self) -> u64 {
        0
    }
    fn work(&mut self) -> (Option<Event>, Option<Duration>) {
        let failed = std::mem::take(&mut self.0);
        (failed.then_some(Event::Failed(Error::NoAnswer)), None)
    }
}

#[test]
fn a_bug_is_an_error_and_not_the_end() {
    let tap = Arc::new(Tap::new());
    let player = Player::with_backend(Box::new(Buggy), tap, Box::new(|_| {})).unwrap();
    player
        .load(item("x"), PathBuf::new(), Why::Pick, None)
        .unwrap();
    assert_eq!(player.play(), Err(Error::NoAnswer));
    assert_eq!(player.seek(7, false), Ok(0));
}

#[test]
fn it_says_once_that_the_track_ended_and_only_if_nothing_came_after() {
    let fixture = Fixture::with("wav");
    let end = || {
        fixture.player.play().unwrap();
        fixture.hear_the_rest();
        while !matches!(fixture.next(), News::Ended) {}
    };
    end();
    assert_eq!(fixture.player.take_ended(), Ok(true));
    assert_eq!(fixture.player.take_ended(), Ok(false));
    for after in [Player::stop, Player::play] {
        end();
        after(&fixture.player).unwrap();
        assert_eq!(fixture.player.take_ended(), Ok(false));
    }
}

#[test]
fn unloaded_it_has_nothing_to_play() {
    let fixture = Fixture::with("wav");
    fixture.player.unload().unwrap();
    assert_eq!(fixture.state().item, None);
    assert_eq!(fixture.player.play(), Err(Error::NothingLoaded));
    fixture.player.set_modes(Repeat::All, true, None).unwrap();
    let state = fixture.state();
    assert_eq!((state.repeat, state.shuffle), (Repeat::All, true));
}

#[test]
fn what_is_heard_ends_with_the_track_the_error_or_the_player() {
    let heard = |fixture: &Fixture| loop {
        if let News::Heard(record) = fixture.news.recv_timeout(PATIENCE).unwrap() {
            return (record.end_reason, record.track_ms);
        }
    };
    let fixture = Fixture::with("wav");
    let player = &fixture.player;
    player.play().unwrap();
    fixture.hear_the_rest();
    assert_eq!(heard(&fixture), (EndReason::Completed, 1_000));

    // Losing the device is a pause, and what is heard after it is the same play.
    player.play().unwrap();
    fixture.lose(false);
    fixture.echo();
    player.play().unwrap();
    player.stop().unwrap();
    assert_eq!(heard(&fixture).0, EndReason::Stopped);
    // Loaded and never played.
    player
        .load(item("mp3"), audio("mp3"), Why::Skip, None)
        .unwrap();
    player.play().unwrap();
    player.shut_down(PATIENCE);
    assert_eq!(heard(&fixture).0, EndReason::Stopped);
    let more = fixture.news.try_iter();
    assert!(!more.into_iter().any(|news| matches!(news, News::Heard(_))));

    let (sender, news) = mpsc::channel();
    let tell = Box::new(move |news| drop(sender.send(news)));
    let failing = Box::new(Failing(false));
    let player = Player::with_backend(failing, Arc::new(Tap::new()), tell).unwrap();
    player
        .load(item("x"), PathBuf::new(), Why::Pick, None)
        .unwrap();
    player.play().unwrap();
    let reason = loop {
        if let News::Heard(record) = news.recv_timeout(PATIENCE).unwrap() {
            break record.end_reason;
        }
    };
    assert_eq!(reason, EndReason::Error);
}
