// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What runs inside the callback of the sound card.
//!
//! It never waits, allocates or locks: it only reads and writes atomics.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use super::ring::Ring;

/// How long the volume takes to go from nothing to everything. A sudden change clicks.
const FADE_MS: u32 = 10;

/// What a stream plays, shared by the callback and the thread that decodes.
pub struct Feed {
    /// Interleaved, in the rate and the channels of the device.
    pub ring: Ring,
    pub playing: AtomicBool,
    /// Everything in the ring before this is old: it is from before a seek.
    pub start: AtomicU64,
    /// The bits of an `f32`.
    volume: AtomicU32,
    /// How long what is written now takes to be heard, in microseconds.
    delay: AtomicU64,
    /// How many times the callback has run.
    pub calls: AtomicU64,
    /// How many of them found the ring empty.
    pub starved: AtomicU64,
}

impl Feed {
    pub fn new(capacity: usize, percent: u8) -> Self {
        let feed = Self {
            ring: Ring::new(capacity),
            playing: AtomicBool::new(false),
            start: AtomicU64::new(0),
            volume: AtomicU32::new(0),
            delay: AtomicU64::new(0),
            calls: AtomicU64::new(0),
            starved: AtomicU64::new(0),
        };
        feed.set_volume(percent);
        feed
    }

    /// The ear hears ratios, so half of the scale has to be much less than half of the
    /// amplitude. The cube is the curve that the older ishell uses too.
    pub fn set_volume(&self, percent: u8) {
        let gain = (f32::from(percent) / 100.0).powi(3);
        self.volume.store(gain.to_bits(), Ordering::Relaxed);
    }

    pub fn delay(&self) -> Duration {
        Duration::from_micros(self.delay.load(Ordering::Relaxed))
    }
}

/// A copy of what is heard, before the volume: turning it down doesn't flatten the
/// visualizer.
///
/// Off, it costs the callback one read of an atomic. On, one more ring, and what doesn't
/// fit is dropped.
pub struct Tap {
    on: AtomicBool,
    pub ring: Ring,
    /// Of the samples in the ring. Zero until something plays.
    pub channels: AtomicU32,
    pub rate: AtomicU32,
    /// How long the last of them takes to be heard, in microseconds.
    delay: AtomicU64,
}

impl Tap {
    /// A third of a second in stereo at 48 kHz: many times what an FFT takes.
    const CAPACITY: usize = 32 * 1024;

    pub fn new() -> Self {
        Self {
            on: AtomicBool::new(false),
            ring: Ring::new(Self::CAPACITY),
            channels: AtomicU32::new(0),
            rate: AtomicU32::new(0),
            delay: AtomicU64::new(0),
        }
    }

    pub fn turn(&self, on: bool) {
        self.on.store(on, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    pub fn delay(&self) -> Duration {
        Duration::from_micros(self.delay.load(Ordering::Relaxed))
    }
}

impl Default for Tap {
    fn default() -> Self {
        Self::new()
    }
}

/// The callback itself.
pub struct Mixer {
    feed: Arc<Feed>,
    tap: Arc<Tap>,
    channels: usize,
    /// The gain now, on its way to the one that was asked for.
    gain: f32,
    step: f32,
}

impl Mixer {
    pub fn new(feed: Arc<Feed>, tap: Arc<Tap>, channels: usize, rate: u32) -> Self {
        tap.channels.store(channels as u32, Ordering::Relaxed);
        tap.rate.store(rate, Ordering::Relaxed);
        Self {
            feed,
            tap,
            channels,
            gain: 0.0,
            step: 1.0 / (rate * FADE_MS / 1000).max(1) as f32,
        }
    }

    /// Fills `out` with whole frames. `delay` is how long the first of them takes to be
    /// heard.
    pub fn fill(&mut self, out: &mut [f32], delay: Duration) {
        let feed = &*self.feed;
        feed.calls.fetch_add(1, Ordering::Relaxed);
        feed.delay
            .store(delay.as_micros() as u64, Ordering::Relaxed);
        let start = feed.start.load(Ordering::Acquire);
        if feed.ring.read() < start {
            feed.ring.skip_to(start);
            // What comes has nothing to do with what was playing.
            self.gain = 0.0;
        }

        let playing = feed.playing.load(Ordering::Acquire);
        let target = if playing {
            f32::from_bits(feed.volume.load(Ordering::Relaxed))
        } else {
            0.0
        };
        // A pause takes from the ring only what it needs to fade out.
        let wanted = if playing {
            out.len()
        } else {
            let frames = (self.gain / self.step).ceil() as usize;
            out.len().min(frames * self.channels)
        };
        let count = feed.ring.pop(&mut out[..wanted]);
        if playing && count < wanted {
            feed.starved.fetch_add(1, Ordering::Relaxed);
        }
        let (audio, silence) = out.split_at_mut(count);
        silence.fill(0.0);
        if self.tap.on.load(Ordering::Relaxed) {
            self.tap.ring.push(audio, self.channels);
            let delay = delay.as_micros() as u64;
            self.tap.delay.store(delay, Ordering::Relaxed);
        }
        for frame in audio.chunks_exact_mut(self.channels) {
            self.gain += (target - self.gain).clamp(-self.step, self.step);
            for sample in frame {
                *sample *= self.gain;
            }
        }
        if !playing && count == wanted {
            self.gain = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    /// The frames of a whole fade.
    const FADE: usize = 480;

    fn mixer(percent: u8) -> (Arc<Feed>, Arc<Tap>, Mixer) {
        let feed = Arc::new(Feed::new(20_000, percent));
        let tap = Arc::new(Tap::new());
        let mixer = Mixer::new(Arc::clone(&feed), Arc::clone(&tap), 2, RATE);
        (feed, tap, mixer)
    }

    fn fill(mixer: &mut Mixer, frames: usize) -> Vec<f32> {
        let mut out = vec![9.0; frames * 2];
        mixer.fill(&mut out, Duration::ZERO);
        out
    }

    #[test]
    fn a_pause_is_silence_and_keeps_what_is_next() {
        let (feed, _, mut mixer) = mixer(100);
        feed.ring.push(&[1.0; 8_000], 2);
        assert_eq!(fill(&mut mixer, 100), [0.0; 200]);
        assert_eq!(feed.ring.read(), 0);

        feed.playing.store(true, Ordering::Release);
        let out = fill(&mut mixer, 1_000);
        // It comes in with no click.
        assert!(out[0] < 0.01);
        assert!(out.windows(3).all(|w| w[2] >= w[0]));
        assert!((out[1_999] - 1.0).abs() < 1e-4);

        feed.playing.store(false, Ordering::Release);
        let out = fill(&mut mixer, 1_000);
        assert!(out[0] > 0.99);
        assert!(out.windows(3).all(|w| w[2] <= w[0]));
        assert_eq!(out[1_999], 0.0);
        let read = feed.ring.read() as usize / 2;
        assert!(
            (1_000 + FADE - 1..=1_000 + FADE + 1).contains(&read),
            "{read}"
        );
        assert_eq!(fill(&mut mixer, 1_000), [0.0; 2_000]);
        assert_eq!(feed.ring.read() as usize / 2, read);
    }

    #[test]
    fn the_volume_is_a_cube_and_zero_is_silence() {
        for (percent, gain) in [(100, 1.0), (50, 0.125), (0, 0.0)] {
            let (feed, _, mut mixer) = mixer(percent);
            feed.ring.push(&[1.0; 4_000], 2);
            feed.playing.store(true, Ordering::Release);
            let out = fill(&mut mixer, 1_000);
            assert!(
                (out[1_999] - gain).abs() < 1e-4,
                "{percent}: {}",
                out[1_999]
            );
        }
    }

    #[test]
    fn a_seek_throws_away_what_is_old() {
        let (feed, _, mut mixer) = mixer(100);
        feed.playing.store(true, Ordering::Release);
        feed.ring.push(&[1.0; 4_000], 2);
        fill(&mut mixer, 500);
        feed.start.store(feed.ring.written(), Ordering::Release);
        feed.ring.push(&[-1.0; 2_000], 2);
        let out = fill(&mut mixer, 1_000);
        assert!(out.iter().all(|sample| *sample <= 0.0));
        assert!((out[1_999] + 1.0).abs() < 1e-4);
    }

    #[test]
    fn an_empty_ring_is_silence_and_is_counted() {
        let (feed, _, mut mixer) = mixer(100);
        feed.playing.store(true, Ordering::Release);
        feed.ring.push(&[1.0; 200], 2);
        assert_eq!(fill(&mut mixer, 1_000)[200..], [0.0; 1_800]);
        assert_eq!(feed.starved.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn the_tap_is_before_the_volume_and_never_in_the_way() {
        let (feed, tap, mut mixer) = mixer(0);
        feed.playing.store(true, Ordering::Release);
        feed.ring.push(&[0.5; 200], 2);
        fill(&mut mixer, 100);
        assert_eq!(tap.ring.written(), 0, "it is off");

        tap.turn(true);
        feed.ring.push(&[0.5; 200], 2);
        assert_eq!(fill(&mut mixer, 100), [0.0; 200]);
        let mut copy = [0.0; 300];
        assert_eq!(tap.ring.pop(&mut copy), 200);
        assert_eq!(copy[..200], [0.5; 200]);
        assert_eq!(tap.channels.load(Ordering::Relaxed), 2);
        assert_eq!(tap.rate.load(Ordering::Relaxed), RATE);

        // Nobody reads: what doesn't fit is lost, and the music goes on.
        for _ in 0..40 {
            assert_eq!(feed.ring.push(&[0.5; 2_000], 2), 2_000);
            fill(&mut mixer, 1_000);
        }
        assert_eq!(tap.ring.written() - tap.ring.read(), Tap::CAPACITY as u64);
        assert_eq!(feed.ring.written(), feed.ring.read());
    }
}
