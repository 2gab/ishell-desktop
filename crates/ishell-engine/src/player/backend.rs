// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What plays one track. The player only knows the trait.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use super::convert::Converter;
use super::decode::Decoder;
use super::error::Error;
use super::gauge::Gauge;
use super::mixer::{Feed, Mixer, Tap};
use super::output::{Format, Lost, Output, Stream};

/// How much sound is decoded ahead.
const AHEAD: Duration = Duration::from_secs(2);

/// How often the decoder looks at the ring, which has much more than this.
const TICK: Duration = Duration::from_millis(100);

/// How long the device stays open with nothing playing.
const IDLE: Duration = Duration::from_secs(5);

/// A device that takes nothing for this long is not coming back.
const STALL: Duration = Duration::from_secs(3);

/// Between attempts to open a device that was lost. It doubles each time.
const RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The track played to the end, and stopped.
    Ended,
    /// The track can't go on, and stopped.
    Failed(Error),
    /// The device is gone, and the track is paused.
    OutputLost(String),
    /// There is a device again. The track is still paused.
    OutputBack,
}

/// Belongs to one thread, which has to call [`AudioBackend::work`] as often as it asks.
pub trait AudioBackend: Send {
    /// Changes the track, and stops at its start. If it can't be played, the one before
    /// goes on. Answers the duration, if the file says it.
    fn load(&mut self, path: &Path) -> Result<Option<u64>, Error>;
    /// Plays from where it is, or from the start if it was stopped.
    fn play(&mut self) -> Result<(), Error>;
    fn pause(&mut self);
    /// Past the end is the end.
    fn seek(&mut self, position_ms: u64) -> Result<(), Error>;
    /// 0 to 100.
    fn set_volume(&mut self, percent: u8);
    /// Goes back to the start and lets go of the file.
    fn stop(&mut self);
    fn is_playing(&self) -> bool;
    /// What is being heard now.
    fn position_ms(&self) -> u64;
    /// Does what has to be done now, and answers what happened and how long it may take
    /// to be called again. `None`: until something is asked of it.
    fn work(&mut self) -> (Option<Event>, Option<Duration>);
}

/// Decodes with symphonia, resamples with rubato and plays on an [`Output`].
pub struct Engine {
    output: Box<dyn Output>,
    tap: Arc<Tap>,
    gauge: Arc<Gauge>,
    volume: u8,
    playing: bool,
    track: Option<Track>,
    device: Option<Device>,
    retry: Option<Retry>,
    pub(super) stall: Duration,
}

struct Track {
    path: PathBuf,
    /// `None` when stopped.
    decoder: Option<Decoder>,
    duration_ms: Option<u64>,
    /// The position of the first sample after [`Feed::start`].
    from_ms: u64,
    /// The decoder is at `from_ms`, or ahead of it by what the ring has.
    in_place: bool,
    converter: Option<Converter>,
    /// Converted and waiting for room in the ring, from `sent` on.
    pending: Vec<f32>,
    sent: usize,
    decoded: bool,
    /// Since when there is nothing left to hand to the device.
    drained: Option<Instant>,
}

struct Device {
    format: Format,
    feed: Arc<Feed>,
    lost: Lost,
    stream: Stream,
    /// The last time the callback was seen running, and how many times it had.
    alive: Instant,
    calls: u64,
    /// Since when nothing plays.
    idle: Option<Instant>,
    /// Whether the delay was logged.
    measured: bool,
}

struct Retry {
    at: Instant,
    wait: Duration,
}

impl Engine {
    pub fn new(output: Box<dyn Output>) -> Self {
        Self {
            output,
            tap: Arc::new(Tap::new()),
            gauge: Arc::default(),
            volume: 100,
            playing: false,
            track: None,
            device: None,
            retry: None,
            stall: STALL,
        }
    }

    pub fn tap(&self) -> Arc<Tap> {
        Arc::clone(&self.tap)
    }

    pub fn gauge(&self) -> Arc<Gauge> {
        Arc::clone(&self.gauge)
    }

    fn open(&mut self) -> Result<(), Error> {
        let lost: Lost = Arc::new(OnceLock::new());
        let mut opened = None;
        let (tap, volume) = (&self.tap, self.volume);
        let mut mixer = |format: Format| {
            let frames = (u64::from(format.rate) * AHEAD.as_millis() as u64 / 1000) as usize;
            let feed = Arc::new(Feed::new(frames * format.channels, volume));
            opened = Some((format, Arc::clone(&feed)));
            Mixer::new(feed, Arc::clone(tap), format.channels, format.rate)
        };
        let stream = self
            .output
            .open(&mut mixer, Arc::clone(&lost))
            .map_err(Error::Output)?;
        let (format, feed) = opened.ok_or_else(|| Error::Output("sem formato".to_owned()))?;
        self.gauge
            .set(self.output.route(), format, Arc::clone(&feed));
        self.device = Some(Device {
            format,
            feed,
            lost,
            stream,
            alive: Instant::now(),
            calls: 0,
            idle: Some(Instant::now()),
            measured: false,
        });
        self.retry = None;
        Ok(())
    }

    /// Lets go of the device, and remembers where the track was.
    fn close(&mut self) {
        let position = self.position_ms();
        if let Some(track) = &mut self.track {
            track.from_ms = position;
            track.in_place = false;
        }
        self.gauge.clear();
        if let Some(Device { stream, .. }) = self.device.take() {
            // It waits for the thread of the callback, which may be stuck in a device that
            // is gone. If there is no thread for this, the closure is dropped right here.
            let _ = thread::Builder::new()
                .name("audio-close".to_owned())
                .spawn(move || drop(stream));
        }
    }

    fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
        if let Some(device) = &mut self.device {
            device.feed.playing.store(playing, Ordering::Release);
            device.idle = (!playing).then(Instant::now);
        }
    }

    /// Decodes until the ring is full or for long enough. Answers whether there is more to
    /// do right now.
    fn fill(&mut self) -> Result<bool, Error> {
        const CHUNKS: usize = 32;
        let (Some(track), Some(device)) = (&mut self.track, &self.device) else {
            return Ok(false);
        };
        let Some(decoder) = &mut track.decoder else {
            return Ok(false);
        };
        let Format { rate, channels } = device.format;
        for _ in 0..CHUNKS {
            track.sent += device
                .feed
                .ring
                .push(&track.pending[track.sent..], channels);
            if track.sent < track.pending.len() {
                return Ok(false);
            }
            track.pending.clear();
            track.sent = 0;
            if track.decoded {
                return Ok(false);
            }
            let Some(chunk) = decoder.next()? else {
                if let Some(converter) = &mut track.converter {
                    converter.finish(&mut track.pending)?;
                }
                track.decoded = true;
                continue;
            };
            let converter = match &mut track.converter {
                Some(converter) if converter.fits(&chunk) => converter,
                other => {
                    if let Some(old) = other {
                        old.finish(&mut track.pending)?;
                    }
                    other.insert(Converter::new(chunk.channels, chunk.rate, channels, rate)?)
                }
            };
            converter.push(&chunk, &mut track.pending)?;
        }
        Ok(true)
    }

    /// Why the device doesn't work any more.
    fn lost(&mut self) -> Option<String> {
        let stall = self.stall;
        let device = self.device.as_mut()?;
        if let Some(reason) = device.lost.get() {
            return Some(reason.clone());
        }
        let calls = device.feed.calls.load(Ordering::Relaxed);
        if calls != device.calls {
            device.calls = calls;
            // This clock stops while the computer sleeps, so waking up is not a stall.
            device.alive = Instant::now();
        }
        (device.alive.elapsed() > stall).then(|| "o dispositivo parou de responder".to_owned())
    }

    /// Whether everything was heard.
    fn ended(&mut self) -> bool {
        let (Some(track), Some(device)) = (&mut self.track, &self.device) else {
            return false;
        };
        let ring = &device.feed.ring;
        if !track.decoded || track.sent < track.pending.len() || ring.read() < ring.written() {
            return false;
        }
        track.drained.get_or_insert_with(Instant::now).elapsed() >= device.feed.delay()
    }

    fn log_delay(&mut self) {
        if let Some(device) = &mut self.device
            && !device.measured
            && device.feed.ring.read() > u64::from(device.format.rate)
        {
            device.measured = true;
            tracing::info!(
                delay_ms = device.feed.delay().as_millis() as u64,
                starved = device.feed.starved.load(Ordering::Relaxed),
                "audio playing"
            );
        }
    }
}

impl Track {
    fn new(path: &Path, decoder: Decoder) -> Self {
        Self {
            path: path.to_owned(),
            duration_ms: decoder.duration_ms(),
            decoder: Some(decoder),
            from_ms: 0,
            in_place: true,
            converter: None,
            pending: Vec::new(),
            sent: 0,
            decoded: false,
            drained: None,
        }
    }

    fn seek(&mut self, position_ms: u64) -> Result<(), Error> {
        let position_ms = position_ms.min(self.duration_ms.unwrap_or(u64::MAX));
        match &mut self.decoder {
            Some(decoder) => decoder.seek(position_ms)?,
            None => {
                let mut decoder = Decoder::open(&self.path)?;
                if position_ms > 0 {
                    decoder.seek(position_ms)?;
                }
                self.decoder = Some(decoder);
            }
        }
        self.from_ms = position_ms;
        self.in_place = true;
        self.converter = None;
        self.pending.clear();
        self.sent = 0;
        self.decoded = false;
        self.drained = None;
        Ok(())
    }
}

impl Device {
    /// What is in the ring is old.
    fn cut(&self) {
        self.feed
            .start
            .store(self.feed.ring.written(), Ordering::Release);
    }
}

impl AudioBackend for Engine {
    fn load(&mut self, path: &Path) -> Result<Option<u64>, Error> {
        let track = Track::new(path, Decoder::open(path)?);
        let duration = track.duration_ms;
        self.set_playing(false);
        self.track = Some(track);
        if let Some(device) = &self.device {
            device.cut();
        }
        Ok(duration)
    }

    fn play(&mut self) -> Result<(), Error> {
        let track = self.track.as_mut().ok_or(Error::NothingLoaded)?;
        if self.playing {
            return Ok(());
        }
        if track.decoder.is_none() || !track.in_place {
            track.seek(track.from_ms)?;
            if let Some(device) = &self.device {
                device.cut();
            }
        }
        if self.device.is_none() {
            self.open()?;
        }
        self.fill()?;
        self.set_playing(true);
        Ok(())
    }

    fn pause(&mut self) {
        if self.playing {
            self.set_playing(false);
        }
    }

    fn seek(&mut self, position_ms: u64) -> Result<(), Error> {
        let track = self.track.as_mut().ok_or(Error::NothingLoaded)?;
        track.seek(position_ms)?;
        if let Some(device) = &self.device {
            device.cut();
        }
        Ok(())
    }

    fn set_volume(&mut self, percent: u8) {
        self.volume = percent;
        if let Some(device) = &self.device {
            device.feed.set_volume(percent);
        }
    }

    fn stop(&mut self) {
        // What is in the ring stays, for the fade. The next play throws it away.
        self.set_playing(false);
        if let Some(track) = &mut self.track {
            track.decoder = None;
            track.from_ms = 0;
        }
    }

    fn is_playing(&self) -> bool {
        self.playing
    }

    fn position_ms(&self) -> u64 {
        let Some(track) = &self.track else {
            return 0;
        };
        let (Some(_), Some(device)) = (&track.decoder, &self.device) else {
            return track.from_ms;
        };
        let feed = &device.feed;
        let samples = feed
            .ring
            .read()
            .saturating_sub(feed.start.load(Ordering::Acquire));
        let frames = samples / device.format.channels as u64;
        let mut played = Duration::from_micros(frames * 1_000_000 / u64::from(device.format.rate));
        if self.playing {
            // The device still has these. In a pause, it plays them to the end.
            played = played.saturating_sub(feed.delay());
        }
        let position = track.from_ms + played.as_millis() as u64;
        position.min(track.duration_ms.unwrap_or(u64::MAX))
    }

    fn work(&mut self) -> (Option<Event>, Option<Duration>) {
        if let Some(reason) = self.lost() {
            tracing::warn!(reason, "audio lost");
            self.close();
            let was_playing = self.playing;
            self.set_playing(false);
            if was_playing {
                self.retry = Some(Retry {
                    at: Instant::now() + RETRY,
                    wait: RETRY,
                });
            }
            let event = was_playing.then_some(Event::OutputLost(reason));
            return (event, Some(Duration::ZERO));
        }
        if self.playing {
            let more = match self.fill() {
                Ok(more) => more,
                Err(error) => {
                    self.stop();
                    return (Some(Event::Failed(error)), Some(Duration::ZERO));
                }
            };
            self.log_delay();
            if self.ended() {
                self.stop();
                return (Some(Event::Ended), Some(Duration::ZERO));
            }
            let decoded = self.track.as_ref().is_some_and(|track| track.decoded);
            let wait = match (more, decoded) {
                (true, _) => Duration::ZERO,
                // The end is told soon after it is heard.
                (false, true) => TICK / 5,
                (false, false) => TICK,
            };
            return (None, Some(wait));
        }
        if let Some(device) = &self.device {
            let idle = device.idle.map_or(Duration::ZERO, |idle| idle.elapsed());
            if idle >= IDLE {
                tracing::debug!("audio closed, nothing is playing");
                self.close();
                return (None, None);
            }
            return (None, Some((IDLE - idle).min(self.stall)));
        }
        if let Some(retry) = &self.retry {
            let now = Instant::now();
            if now < retry.at {
                return (None, Some(retry.at - now));
            }
            let wait = (retry.wait * 2).min(MAX_RETRY);
            return match self.open() {
                Ok(()) => (Some(Event::OutputBack), Some(Duration::ZERO)),
                Err(error) => {
                    tracing::debug!(%error, "still no audio");
                    self.retry = Some(Retry {
                        at: Instant::now() + wait,
                        wait,
                    });
                    (None, Some(wait))
                }
            };
        }
        (None, None)
    }
}
