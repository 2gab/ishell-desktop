// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What was heard in each period, for the interfaces to show.
//!
//! A thread reads the history again when it changes, when the library does, since the names are
//! the ones it has now, and when the day does. It only works while someone is subscribed: without
//! that, what changed waits for who asks.

#[cfg(test)]
mod tests;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ishell_core::history::{HistoryError, ListeningHistory, TimeRange};
use ishell_proto::command::parser::StatsPeriod;
use ishell_proto::stats::{
    Day, PeriodStats, StatsState, TimeUnit, Timeline, TopAlbum, TopArtist, TopTrack,
};

use crate::library::Library;
use crate::{Listener, News};

/// How often the thread looks at the calendar. A computer that sleeps stops the clock that it
/// waits with, so it can't just wait for midnight.
const LOOK: Duration = Duration::from_secs(60);

/// A timeline with more days than this is by month.
const MOST_DAYS: i64 = 31;

/// Tells the thread what changed. Made before the history and the library.
#[derive(Clone)]
pub struct Signals(Arc<Shared>);

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    /// Someone is subscribed.
    wanted: bool,
    /// What was told may no longer be so.
    stale: bool,
    /// Nobody was looking at the calendar.
    unwatched: bool,
    quit: bool,
}

pub fn signals() -> Signals {
    Signals(Arc::new(Shared {
        state: Mutex::new(State {
            wanted: false,
            stale: true,
            unwatched: true,
            quit: false,
        }),
        changed: Condvar::new(),
    }))
}

impl Signals {
    /// To be called with the news of everyone.
    pub fn hear(&self, news: &News) {
        if matches!(news, News::History(_) | News::Library(_)) {
            self.change(|state| state.stale = true);
        }
    }

    /// Whether anyone is subscribed.
    pub fn want(&self, wanted: bool) {
        self.change(|state| {
            state.unwatched |= wanted && !state.wanted;
            state.wanted = wanted;
        });
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state());
        self.0.changed.notify_one();
    }

    /// Nothing is left halfway by a panic.
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until there may be something new. `false` when it is over.
    fn wait(&self) -> bool {
        let mut state = self.state();
        loop {
            if state.quit {
                return false;
            }
            if !state.wanted {
                let waited = self.0.changed.wait(state);
                state = waited.unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            if state.stale || std::mem::take(&mut state.unwatched) {
                return true;
            }
            let waited = self.0.changed.wait_timeout(state, LOOK);
            let (after, timeout) = waited.unwrap_or_else(PoisonError::into_inner);
            state = after;
            if timeout.timed_out() && !state.quit {
                return true;
            }
        }
    }
}

/// The thread. It ends when this is dropped.
pub struct Stats {
    signals: Signals,
    reader: Arc<Mutex<Reader>>,
    thread: Option<JoinHandle<()>>,
}

impl Stats {
    pub fn start(
        signals: Signals,
        library: Arc<Library>,
        news: impl Fn(News) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let reader = Arc::new(Mutex::new(Reader {
            store: library.history(),
            library,
            news: Box::new(news),
            told: None,
        }));
        let (followed, read) = (signals.clone(), Arc::clone(&reader));
        let thread = thread::Builder::new()
            .name("stats".to_owned())
            .spawn(move || {
                while followed.wait() {
                    // A bug must not be the end of the thread.
                    let refresh = AssertUnwindSafe(|| refresh(&followed, &read));
                    if catch_unwind(refresh).is_err() {
                        tracing::error!("the stats failed");
                    }
                }
            })?;
        Ok(Self {
            signals,
            reader,
            thread: Some(thread),
        })
    }

    /// Everything until now was told when this returns, whoever is subscribed.
    pub fn refresh(&self) {
        refresh(&self.signals, &self.reader);
    }
}

impl Drop for Stats {
    fn drop(&mut self) {
        self.signals.change(|state| state.quit = true);
        if let Some(thread) = self.thread.take() {
            // It fails if the thread panicked, which was already said.
            let _ = thread.join();
        }
    }
}

/// Reads the history again, if there is a reason to. One at a time: who comes later finds it done.
fn refresh(signals: &Signals, reader: &Mutex<Reader>) {
    let mut reader = reader.lock().unwrap_or_else(PoisonError::into_inner);
    // Before reading: what changes meanwhile is for the next time.
    let stale = std::mem::take(&mut signals.state().stale);
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let now_ms = since.unwrap_or_default().as_millis() as i64;
    if let Err(error) = reader.read(now_ms, stale) {
        // What was told before stays, until something changes.
        tracing::error!(%error, "could not read the stats");
    }
}

struct Reader {
    library: Arc<Library>,
    store: ListeningHistory,
    news: Box<Listener>,
    told: Option<StatsState>,
}

impl Reader {
    fn read(&mut self, now_ms: i64, stale: bool) -> Result<(), String> {
        let offset = self.library.utc_offset_minutes(now_ms);
        let offset = offset.map_err(|error| error.to_string())?;
        let today = Day::at(now_ms, offset);
        if !stale && self.told.as_ref().is_some_and(|told| told.today == today) {
            return Ok(());
        }
        let state = calculate(&self.store, today, offset);
        let state = state.map_err(|error| error.to_string())?;
        if self.told.as_ref() != Some(&state) {
            self.told = Some(state.clone());
            (self.news)(News::Stats(state));
        }
        Ok(())
    }
}

/// Every period, with the same day and the same distance from UTC.
fn calculate(
    store: &ListeningHistory,
    today: Day,
    offset: i32,
) -> Result<StatsState, HistoryError> {
    let of = |period| of_period(store, period, today, offset);
    Ok(StatsState {
        today,
        week: of(StatsPeriod::Week)?,
        month: of(StatsPeriod::Month)?,
        year: of(StatsPeriod::Year)?,
        all: of(StatsPeriod::All)?,
    })
}

/// The first day of a period, with the rules of ishell-android. The whole history has none.
fn first_day(period: StatsPeriod, today: Day) -> Option<Day> {
    match period {
        StatsPeriod::Week => Some(today.plus(-6)),
        StatsPeriod::Month => Some(today.plus(-29)),
        StatsPeriod::Year => Some(Day::new(today.date().0, 1, 1)),
        StatsPeriod::All => None,
    }
}

fn of_period(
    store: &ListeningHistory,
    period: StatsPeriod,
    today: Day,
    offset: i32,
) -> Result<PeriodStats, HistoryError> {
    let first = first_day(period, today);
    let range = first.map_or(TimeRange::ALL, |first| TimeRange {
        from_ms: first.start_ms(offset),
        to_ms: today.plus(1).start_ms(offset),
    });
    let summary = store.summary(range)?;
    if summary.play_count == 0 && summary.listening_ms == 0 {
        return Ok(PeriodStats::default());
    }
    let days = store.plays_by_day(range, offset)?;
    let days = days.iter().filter_map(|day| {
        let heard = unsigned(day.listening_ms);
        Some((Day::parse(&day.day)?, heard))
    });
    let days: Vec<_> = days.collect();
    // All of them, to know how many there are.
    let mut tracks = store.top_recordings(range, u32::MAX)?;
    let count = tracks.len() as u32;
    tracks.truncate(PeriodStats::MOST as usize);
    let artists = store.top_artists(range, PeriodStats::MOST)?.into_iter();
    let albums = store.top_albums(range, PeriodStats::MOST)?.into_iter();
    Ok(PeriodStats {
        listening_ms: unsigned(summary.listening_ms),
        plays: summary.play_count,
        tracks: count,
        timeline: timeline(&days, first, today),
        top_tracks: tracks
            .into_iter()
            .map(|track| TopTrack {
                recording_id: track.recording_id,
                title: track.title,
                artist: track.artist,
                album: track.album,
                plays: track.play_count,
                listening_ms: unsigned(track.listening_ms),
            })
            .collect(),
        top_artists: artists
            .map(|artist| TopArtist {
                name: artist.artist,
                plays: artist.play_count,
                listening_ms: unsigned(artist.listening_ms),
            })
            .collect(),
        top_albums: albums
            .map(|album| TopAlbum {
                title: album.album,
                artist: album.artist,
                plays: album.play_count,
                listening_ms: unsigned(album.listening_ms),
            })
            .collect(),
    })
}

/// The days with something heard, in order, along the whole period: from its first day or, without
/// one, from the first of them.
fn timeline(days: &[(Day, u64)], first: Option<Day>, today: Day) -> Option<Timeline> {
    let (oldest, newest) = (days.first()?.0, days.last()?.0);
    let from = first.unwrap_or(oldest);
    // A clock that went back leaves plays after today.
    let last = today.max(newest);
    let (by, from) = if last.since(from) < MOST_DAYS {
        (TimeUnit::Day, from)
    } else {
        (TimeUnit::Month, from.first_of_month(0))
    };
    let place = |day: Day| {
        let place = match by {
            TimeUnit::Day => day.since(from),
            TimeUnit::Month => day.month_number() - from.month_number(),
        };
        usize::try_from(place).ok()
    };
    let mut listening_ms = vec![0; place(last)? + 1];
    for (day, heard) in days {
        if let Some(bar) = place(*day).and_then(|place| listening_ms.get_mut(place)) {
            *bar += heard;
        }
    }
    Some(Timeline {
        by,
        from,
        listening_ms,
    })
}

fn unsigned(number: i64) -> u64 {
    u64::try_from(number).unwrap_or(0)
}
