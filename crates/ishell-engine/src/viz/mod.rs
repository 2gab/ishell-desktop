// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the interfaces draw of the sound: the bars of the visualizer and the levels.
//!
//! A thread takes the copy that the player leaves in its [`Tap`] and does the math, far from
//! the callback of the sound card. It only wakes up while something plays and someone is
//! subscribed: without that, the player copies nothing and the thread waits, at no cost. It also
//! tells how the daemon is doing, once a second, to who has a screen for that.

mod cpu;
mod levels;
mod spectrum;

use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ishell_proto::config::VIZ_FPS;
use ishell_proto::event::{LevelsFrame, MonitorFrame, VizFrame};
use ishell_proto::method::VizOptions;

use crate::News;
use crate::player::{Gauge, Tap};
use cpu::Cpu;
use levels::Meter;
use spectrum::{Bars, SIZE, Transform};

/// How often the levels are looked at: once for each block of them.
const BLOCK: Duration = Duration::from_millis(1000 / levels::BLOCKS as u64);

/// How often it is told how the daemon is doing.
const LOOK: Duration = Duration::from_secs(1);

/// The longest that a device may take to play what it was given, for the bars to wait for it.
const LONGEST_DELAY: Duration = Duration::from_secs(1);

/// What is asked for by all the clients together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wants {
    /// Each one gets its own frames.
    pub viz: BTreeSet<VizOptions>,
    pub levels: bool,
    pub monitor: bool,
}

/// Tells the thread what changed. Made before the player, as the signals of the queue.
#[derive(Clone)]
pub struct Signals(Arc<Shared>);

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    wants: Wants,
    playing: bool,
    /// `viz = off`.
    off: bool,
    /// The most frames a second, whatever a client asks for.
    fps: u8,
    quit: bool,
}

impl State {
    /// What there is to do now.
    fn active(&self) -> Active {
        let viz = self.wants.viz.iter().filter(|_| self.playing && !self.off);
        Active {
            viz: viz
                .map(|options| (*options, options.fps.clamp(1, self.fps)))
                .collect(),
            levels: self.playing && self.wants.levels,
            // It has something to tell with nothing playing too.
            monitor: self.wants.monitor,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Active {
    /// With how many frames a second each one really has.
    viz: Vec<(VizOptions, u8)>,
    levels: bool,
    monitor: bool,
}

pub fn signals() -> Signals {
    Signals(Arc::new(Shared {
        state: Mutex::new(State {
            wants: Wants::default(),
            playing: false,
            off: false,
            fps: VIZ_FPS,
            quit: false,
        }),
        changed: Condvar::new(),
    }))
}

impl Signals {
    /// To be called with the news of everyone.
    pub fn hear(&self, news: &News) {
        match news {
            News::Player(player) => self.change(|state| state.playing = player.playing),
            News::Config(config) => {
                let value = |key: &str| config.values.get(key).map(String::as_str);
                let off = value("viz") == Some("off");
                let fps = value("viz_fps").and_then(|fps| fps.parse().ok());
                self.change(|state| {
                    state.off = off;
                    state.fps = fps.unwrap_or(VIZ_FPS).max(1);
                });
            }
            _ => {}
        }
    }

    pub fn want(&self, wants: Wants) {
        self.change(|state| state.wants = wants);
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state());
        self.0.changed.notify_one();
    }

    /// Nothing is left halfway by a panic.
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The thread. It ends when this is dropped.
pub struct Viz {
    signals: Signals,
    thread: Option<JoinHandle<()>>,
}

impl Viz {
    /// `news` is called from the thread.
    pub fn start(
        signals: Signals,
        tap: Arc<Tap>,
        gauge: Arc<Gauge>,
        news: impl Fn(News) + Send + 'static,
    ) -> std::io::Result<Self> {
        let work = Work::new(tap, gauge, Box::new(news));
        let followed = signals.clone();
        let thread = thread::Builder::new()
            .name("viz".to_owned())
            .spawn(move || run(&followed, work))?;
        Ok(Self {
            signals,
            thread: Some(thread),
        })
    }
}

impl Drop for Viz {
    fn drop(&mut self) {
        self.signals.change(|state| state.quit = true);
        if let Some(thread) = self.thread.take() {
            // It fails if the thread panicked, which was already said.
            let _ = thread.join();
        }
    }
}

fn run(signals: &Signals, mut work: Work) {
    loop {
        let active = {
            let mut state = signals.state();
            loop {
                if state.quit {
                    return;
                }
                let active = state.active();
                if active != work.active {
                    break active;
                }
                let changed = &signals.0.changed;
                state = match work.due() {
                    None => changed.wait(state).unwrap_or_else(PoisonError::into_inner),
                    Some(due) => {
                        let left = due.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break active;
                        }
                        let waited = changed.wait_timeout(state, left);
                        waited.unwrap_or_else(PoisonError::into_inner).0
                    }
                };
            }
        };
        let now = Instant::now();
        work.set(active, now);
        work.tick(now);
    }
}

/// What the thread owns.
struct Work {
    tap: Arc<Tap>,
    gauge: Arc<Gauge>,
    cpu: Cpu,
    news: Box<dyn Fn(News) + Send>,
    active: Active,
    /// One for each of `active.viz`.
    streams: Vec<Stream>,
    levels_due: Instant,
    monitor_due: Instant,
    transform: Transform,
    /// The channels and the rate of what is below.
    format: (usize, u32),
    /// The last samples, with the channels mixed into one.
    heard: VecDeque<f32>,
    meter: Meter,
    /// Where the samples of the tap come to.
    taken: Vec<f32>,
}

struct Stream {
    options: VizOptions,
    interval: Duration,
    bars: Bars,
    due: Instant,
    last: Instant,
}

impl Work {
    fn new(tap: Arc<Tap>, gauge: Arc<Gauge>, news: Box<dyn Fn(News) + Send>) -> Self {
        Self {
            tap,
            gauge,
            cpu: Cpu::default(),
            news,
            active: Active::default(),
            streams: Vec::new(),
            levels_due: Instant::now(),
            monitor_due: Instant::now(),
            transform: Transform::new(),
            format: (0, 0),
            heard: VecDeque::new(),
            meter: Meter::new(1, 1),
            taken: vec![0.0; 4_096],
        }
    }

    /// Whether it needs the samples.
    fn is_on(&self) -> bool {
        !self.streams.is_empty() || self.active.levels
    }

    /// When there is something to do. `None`: when something changes.
    fn due(&self) -> Option<Instant> {
        let levels = self.active.levels.then_some(self.levels_due);
        let monitor = self.active.monitor.then_some(self.monitor_due);
        let streams = self.streams.iter().map(|stream| stream.due);
        streams.chain(levels).chain(monitor).min()
    }

    /// What ends has a last frame with nothing in it, and then no other.
    fn set(&mut self, active: Active, now: Instant) {
        if active == self.active {
            return;
        }
        let was_on = self.is_on();
        let old = std::mem::take(&mut self.streams);
        let (mut kept, ended): (Vec<_>, Vec<_>) = old.into_iter().partition(|stream| {
            let mut wanted = active.viz.iter();
            wanted.any(|(options, _)| *options == stream.options)
        });
        for Stream { options, .. } in ended {
            let bars = vec![0; options.bars.into()];
            (self.news)(News::Viz(options, VizFrame { bars }));
        }
        if self.active.levels && !active.levels {
            (self.news)(News::Levels(LevelsFrame::default()));
        }
        if active.levels && !self.active.levels {
            self.levels_due = now + BLOCK;
            self.meter = Meter::new(self.format.0, self.format.1);
        }
        if active.monitor && !self.active.monitor {
            self.monitor_due = now;
            self.cpu.forget();
        }
        for (options, fps) in &active.viz {
            let interval = Duration::from_secs(1) / u32::from(*fps);
            match kept.iter_mut().find(|stream| stream.options == *options) {
                Some(stream) => stream.interval = interval,
                None => kept.push(Stream {
                    options: *options,
                    interval,
                    bars: Bars::new(options.bars.into()),
                    due: now,
                    last: now,
                }),
            }
        }
        self.streams = kept;
        self.active = active;
        let is_on = self.is_on();
        if is_on && !was_on {
            // What is there is from the last time.
            self.tap.ring.skip_to(self.tap.ring.written());
            self.heard.clear();
        }
        self.tap.turn(is_on);
    }

    fn tick(&mut self, now: Instant) {
        if self.active.monitor && self.monitor_due <= now {
            self.monitor_due = next(self.monitor_due, LOOK, now);
            (self.news)(News::Monitor(MonitorFrame {
                cpu: self.cpu.look(now),
                output: self.gauge.read(),
            }));
        }
        if !self.is_on() {
            return;
        }
        self.listen();
        if self.active.levels && self.levels_due <= now {
            self.levels_due = next(self.levels_due, BLOCK, now);
        }
        let mut streams = self.streams.iter_mut().filter(|s| s.due <= now).peekable();
        if streams.peek().is_none() || self.format.1 == 0 {
            return;
        }
        // The bars are of what is heard now, and the device still has the last samples.
        let rate = self.format.1;
        let delay = self.tap.delay().min(LONGEST_DELAY).as_secs_f64() * f64::from(rate);
        let end = self.heard.len().saturating_sub(delay as usize);
        let missing = SIZE.saturating_sub(end);
        let samples = self.heard.range(end.saturating_sub(SIZE)..end).copied();
        let samples = std::iter::repeat_n(0.0, missing).chain(samples);
        let magnitudes = self.transform.magnitudes(samples);
        for stream in streams {
            let bars = stream.bars.next(magnitudes, rate, now - stream.last);
            stream.last = now;
            stream.due = next(stream.due, stream.interval, now);
            (self.news)(News::Viz(stream.options, VizFrame { bars }));
        }
    }

    /// Takes what the player left since the last time.
    fn listen(&mut self) {
        let format = (
            self.tap.channels.load(Ordering::Relaxed) as usize,
            self.tap.rate.load(Ordering::Relaxed),
        );
        let (channels, rate) = format;
        if channels == 0 || rate == 0 {
            return;
        }
        if format != self.format {
            self.format = format;
            self.heard.clear();
            self.meter = Meter::new(channels, rate);
        }
        let whole = self.taken.len() / channels * channels;
        loop {
            let count = self.tap.ring.pop(&mut self.taken[..whole]);
            if count == 0 {
                break;
            }
            let taken = &self.taken[..count];
            if !self.streams.is_empty() {
                let mixed = taken.chunks_exact(channels);
                self.heard
                    .extend(mixed.map(|frame| frame.iter().sum::<f32>() / channels as f32));
            }
            if self.active.levels {
                for block in self.meter.push(taken) {
                    (self.news)(News::Levels(block));
                }
            }
        }
        let most = SIZE + (LONGEST_DELAY.as_secs_f64() * f64::from(rate)) as usize;
        self.heard.drain(..self.heard.len().saturating_sub(most));
    }
}

/// The turn after the one of `due`. One that is late doesn't make the others come together.
fn next(due: Instant, interval: Duration, now: Instant) -> Instant {
    let next = due + interval;
    if next > now { next } else { now + interval }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, Receiver};

    use ishell_proto::event::{ConfigState, PlayerState};

    use super::spectrum::tests::{bar_of, sine};
    use super::*;

    const RATE: u32 = 48_000;

    fn options(bars: u16, fps: u8) -> VizOptions {
        VizOptions { bars, fps }
    }

    fn wants(viz: &[VizOptions], levels: bool) -> Wants {
        Wants {
            viz: viz.iter().copied().collect(),
            levels,
            monitor: false,
        }
    }

    fn tap() -> Arc<Tap> {
        let tap = Tap::new();
        tap.channels.store(2, Ordering::Relaxed);
        tap.rate.store(RATE, Ordering::Relaxed);
        Arc::new(tap)
    }

    /// A clock that only moves when it is told to, with a tone playing.
    struct Bench {
        signals: Signals,
        work: Work,
        news: Receiver<News>,
        now: Instant,
        tone: Box<dyn Iterator<Item = f32>>,
    }

    impl Bench {
        fn new(hertz: f32) -> Self {
            let (sender, news) = mpsc::channel();
            let send = move |news| sender.send(news).unwrap();
            let bench = Self {
                signals: signals(),
                work: Work::new(tap(), Arc::default(), Box::new(send)),
                news,
                now: Instant::now(),
                tone: Box::new(sine(hertz, RATE).flat_map(|sample| [sample, sample])),
            };
            bench.play(true);
            bench
        }

        fn play(&self, playing: bool) {
            self.signals.hear(&News::Player(PlayerState {
                playing,
                ..PlayerState::default()
            }));
        }

        fn set(&self, viz: &str, fps: &str) {
            let values = [("viz", viz), ("viz_fps", fps)];
            let values = values.map(|(key, value)| (key.to_owned(), value.to_owned()));
            let values = values.into();
            self.signals.hear(&News::Config(ConfigState {
                values,
                ..ConfigState::default()
            }));
        }

        /// Lets this many tenths of a second go by, one millisecond at a time.
        fn run(&mut self, tenths: usize) -> Vec<News> {
            for _ in 0..tenths * 100 {
                self.now += Duration::from_millis(1);
                let samples: Vec<_> = (&mut self.tone).take(2 * 48).collect();
                if self.work.tap.is_on() {
                    self.work.tap.ring.push(&samples, 2);
                }
                let active = self.signals.state().active();
                let due = self.work.due().is_some_and(|due| due <= self.now);
                if due || active != self.work.active {
                    self.work.set(active, self.now);
                    self.work.tick(self.now);
                }
            }
            self.news.try_iter().collect()
        }
    }

    fn frames(news: &[News], of: VizOptions) -> Vec<&[u16]> {
        let frame = |news| match news {
            &News::Viz(options, ref frame) if options == of => Some(&frame.bars[..]),
            _ => None,
        };
        news.iter().filter_map(frame).collect()
    }

    #[test]
    fn a_tone_reaches_its_bar_for_each_subscriber() {
        for hertz in [440.0, 1_000.0, 8_000.0] {
            let mut bench = Bench::new(hertz);
            let (few, many) = (options(16, 30), options(44, 10));
            bench.signals.want(wants(&[few, many], false));
            let news = bench.run(10);
            for (options, count) in [(few, 30), (many, 10)] {
                let frames = frames(&news, options);
                assert!(frames.len().abs_diff(count) <= 1, "{}", frames.len());
                let last = frames.last().unwrap();
                assert_eq!(last.len(), usize::from(options.bars));
                let bar = bar_of(hertz, options.bars.into());
                assert_eq!(last[bar], *last.iter().max().unwrap(), "{hertz}: {last:?}");
                assert!(last[bar] > 950, "{hertz}: {last:?}");
            }
        }
    }

    #[test]
    fn with_nobody_watching_nothing_is_copied_or_woken() {
        let mut bench = Bench::new(1_000.0);
        assert!(bench.run(5).is_empty());
        assert!(!bench.work.tap.is_on());
        assert_eq!(bench.work.due(), None);

        let bars = options(8, 30);
        bench.signals.want(wants(&[bars], false));
        assert!(!bench.run(5).is_empty());
        assert!(bench.work.tap.is_on());
        // One last frame, and it is over: for a pause, `viz = off` and the last who leaves.
        type Change = fn(&Bench);
        let changes: [(Change, Change); 3] = [
            (|bench| bench.play(false), |bench| bench.play(true)),
            (
                |bench| bench.set("off", "30"),
                |bench| bench.set("wave", "30"),
            ),
            (
                |bench| bench.signals.want(Wants::default()),
                |bench| bench.signals.want(wants(&[options(8, 30)], false)),
            ),
        ];
        for (stop, go) in changes {
            stop(&bench);
            assert_eq!(frames(&bench.run(5), bars), [[0; 8]]);
            assert!(!bench.work.tap.is_on());
            assert_eq!(bench.work.due(), None);
            go(&bench);
            assert!(frames(&bench.run(5), bars).len() > 10);
        }
    }

    #[test]
    fn the_config_has_the_last_word_on_the_pace() {
        let mut bench = Bench::new(1_000.0);
        let fast = options(8, 200);
        bench.set("bars", "20");
        bench.signals.want(wants(&[fast], false));
        let count = |bench: &mut Bench| frames(&bench.run(20), fast).len();
        assert!(count(&mut bench).abs_diff(40) <= 1);
        bench.set("bars", "5");
        assert!(count(&mut bench).abs_diff(10) <= 1);
    }

    #[test]
    fn the_levels_don_t_need_the_bars() {
        let mut bench = Bench::new(1_000.0);
        bench.set("off", "30");
        bench.signals.want(wants(&[options(8, 30)], true));
        let news = bench.run(10);
        let blocks: Vec<_> = news
            .iter()
            .map(|news| match news {
                News::Levels(frame) => frame.channels.clone(),
                _ => panic!("the bars are off"),
            })
            .collect();
        assert!((9..=10).contains(&blocks.len()), "{}", blocks.len());
        for block in blocks {
            assert_eq!(block.len(), 2);
            assert_eq!((block[0].rms, block[0].peak), (707, 1000));
        }
        bench.play(false);
        let news = bench.run(10);
        assert!(matches!(&news[..], [News::Levels(last)] if last.channels.is_empty()));
    }

    #[test]
    fn the_daemon_is_looked_at_once_a_second_even_with_no_music() {
        let mut bench = Bench::new(1_000.0);
        bench.play(false);
        bench.signals.want(Wants {
            monitor: true,
            ..Wants::default()
        });
        let news = bench.run(35);
        assert_eq!(news.len(), 4);
        assert!(news.iter().all(|news| matches!(news, News::Monitor(_))));
        assert!(!bench.work.tap.is_on());
        bench.signals.want(Wants::default());
        assert!(bench.run(20).is_empty());
        assert_eq!(bench.work.due(), None);
    }

    #[test]
    fn the_thread_follows_the_signals_and_ends() {
        let (sender, news) = mpsc::channel();
        let (signals, tap) = (signals(), tap());
        let viz = Viz::start(signals.clone(), tap, Arc::default(), move |news| {
            let _ = sender.send(news);
        })
        .unwrap();
        signals.want(wants(&[options(8, 60)], false));
        signals.hear(&News::Player(PlayerState {
            playing: true,
            ..PlayerState::default()
        }));
        for _ in 0..3 {
            let frame = news.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(matches!(frame, News::Viz(..)));
        }
        drop(viz);
        // Nobody else has the other end.
        assert!(news.iter().all(|frame| matches!(frame, News::Viz(..))));
    }
}
