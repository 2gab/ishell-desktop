// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! From samples to the bars of the visualizer, with the scale and the movement of
//! ishell-android: the same music has the same bars on both.
//!
//! Pure on purpose: after 1.0 it moves to `ishell-core`.

use std::f32::consts::PI;
use std::sync::Arc;
use std::time::Duration;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

/// How many samples each frame looks at.
pub const SIZE: usize = 2048;

/// The bars go from the first to the second, in Hz, each as wide as the others to the ear.
const LOWEST: f32 = 30.0;
const HIGHEST: f32 = 16_000.0;

/// How long the gain takes to follow music that gets louder, and softer, in seconds.
const ATTACK: f32 = 0.05;
const RELEASE: f32 = 1.5;

/// Below this the gain grows no more: silence is not to be amplified.
const NOISE_FLOOR: f32 = 0.01;

/// How fast a bar that falls gains speed, in heights per second squared.
const GRAVITY: f32 = 3.5;

/// The Fourier transform, with a Hann window.
pub struct Transform {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    buffer: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    magnitudes: Vec<f32>,
}

impl Transform {
    pub fn new() -> Self {
        let fft = FftPlanner::new().plan_fft_forward(SIZE);
        let angle = |at: usize| 2.0 * PI * at as f32 / SIZE as f32;
        Self {
            window: (0..SIZE).map(|at| 0.5 - 0.5 * angle(at).cos()).collect(),
            buffer: vec![Complex::default(); SIZE],
            scratch: vec![Complex::default(); fft.get_inplace_scratch_len()],
            magnitudes: vec![0.0; SIZE / 2 + 1],
            fft,
        }
    }

    /// How strong each frequency is in [`SIZE`] samples: the first is 0 Hz, and the last half
    /// of the sample rate.
    pub fn magnitudes(&mut self, samples: impl Iterator<Item = f32>) -> &[f32] {
        for ((slot, sample), window) in self.buffer.iter_mut().zip(samples).zip(&self.window) {
            *slot = Complex::new(sample * window, 0.0);
        }
        self.fft
            .process_with_scratch(&mut self.buffer, &mut self.scratch);
        for (magnitude, value) in self.magnitudes.iter_mut().zip(&self.buffer) {
            *magnitude = value.norm();
        }
        &self.magnitudes
    }
}

/// Where each of `count` bars starts, in Hz, and where the last ends.
fn edges(count: usize) -> Vec<f32> {
    let (low, high) = (LOWEST.ln(), HIGHEST.ln());
    let edge = |at: usize| (low + (high - low) * at as f32 / count as f32).exp();
    (0..=count).map(edge).collect()
}

/// The strongest frequency of each bar. A bar narrower than the distance between two
/// frequencies has what would be in its middle, so that no low bar is left empty.
fn bands(magnitudes: &[f32], edges: &[f32], rate: u32) -> Vec<f32> {
    let last = magnitudes.len() - 1;
    let step = rate as f32 / SIZE as f32;
    let band = |edges: &[f32]| {
        let (low, high) = (edges[0] / step, edges[1] / step);
        let (from, to) = (low.ceil() as usize, high.ceil() as usize);
        if from >= to {
            let middle = f32::midpoint(low, high).min(last as f32);
            let at = middle as usize;
            let next = magnitudes[(at + 1).min(last)];
            return magnitudes[at] + (next - magnitudes[at]) * (middle - at as f32);
        }
        let inside = &magnitudes[from.min(last)..=(to - 1).min(last)];
        inside.iter().copied().fold(0.0, f32::max)
    };
    edges.windows(2).map(band).collect()
}

/// The bars of one subscription, which move from one frame to the next.
pub struct Bars {
    edges: Vec<f32>,
    /// What counts as the full height now: it follows the strongest bar.
    envelope: f32,
    shown: Vec<f32>,
    /// How fast each one is falling.
    speed: Vec<f32>,
}

impl Bars {
    pub fn new(count: usize) -> Self {
        Self {
            edges: edges(count),
            envelope: NOISE_FLOOR,
            shown: vec![0.0; count],
            speed: vec![0.0; count],
        }
    }

    /// The bars after `passed` since the last ones, from 0 to 1000.
    pub fn next(&mut self, magnitudes: &[f32], rate: u32, passed: Duration) -> Vec<u16> {
        let seconds = passed.as_secs_f32().clamp(0.001, 0.2);
        let bands = bands(magnitudes, &self.edges, rate);
        let peak = bands.iter().copied().fold(0.0, f32::max);
        let constant = if peak > self.envelope {
            ATTACK
        } else {
            RELEASE
        };
        let share = 1.0 - (-seconds / constant).exp();
        self.envelope = (self.envelope + (peak - self.envelope) * share).max(NOISE_FLOOR);
        let moving = self.shown.iter_mut().zip(&mut self.speed);
        for ((shown, speed), band) in moving.zip(bands) {
            let target = (band / self.envelope).clamp(0.0, 1.0);
            if target >= *shown {
                (*shown, *speed) = (target, 0.0);
            } else {
                *speed += GRAVITY * seconds;
                *shown = (*shown - *speed * seconds).max(target);
            }
        }
        let thousandths = |bar: &f32| (bar * 1000.0).round() as u16;
        self.shown.iter().map(thousandths).collect()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(33);

    pub(crate) fn sine(hertz: f32, rate: u32) -> impl Iterator<Item = f32> {
        (0..).map(move |at| (2.0 * PI * hertz * at as f32 / rate as f32).sin())
    }

    /// The bar whose frequencies include this one.
    pub(crate) fn bar_of(hertz: f32, count: usize) -> usize {
        edges(count)
            .windows(2)
            .position(|edge| (edge[0]..edge[1]).contains(&hertz))
            .unwrap()
    }

    fn highest<T: PartialOrd>(bars: &[T]) -> usize {
        let higher = |most: usize, at: usize| if bars[at] > bars[most] { at } else { most };
        (0..bars.len()).fold(0, higher)
    }

    #[test]
    fn the_bars_are_evenly_spaced_to_the_ear() {
        let edges = edges(4);
        assert_eq!(edges.len(), 5);
        assert!((edges[0] - 30.0).abs() < 0.01 && (edges[4] - 16_000.0).abs() < 1.0);
        let ratio = edges[1] / edges[0];
        assert!(edges.windows(2).all(|e| (e[1] / e[0] - ratio).abs() < 0.01));
    }

    #[test]
    fn a_tone_is_highest_in_its_own_bar() {
        let mut transform = Transform::new();
        for rate in [44_100, 48_000, 96_000] {
            for count in [32, 44, 96] {
                // From 200 Hz on: below it, with many bars, more than one is between the same
                // two frequencies.
                for hertz in [200.0, 440.0, 1_000.0, 3_000.0, 10_000.0] {
                    let magnitudes = transform.magnitudes(sine(hertz, rate));
                    // Before the gain, that in the first frames has more than one at the top.
                    let bars = bands(magnitudes, &edges(count), rate);
                    let (found, expected) = (highest(&bars), bar_of(hertz, count));
                    // The frequencies that are measured are 23 Hz apart, and 47 at 96 kHz.
                    let near = if hertz < 1_000.0 { 1 } else { 0 };
                    let what = format!("{hertz} Hz, {count} bars, {rate}: {bars:?}");
                    assert!(found.abs_diff(expected) <= near, "{what}");
                }
            }
        }
    }

    /// The cases of `LogBandsTest` in ishell-android.
    #[test]
    fn the_tones_of_android_are_in_the_same_bars() {
        // What the code of Android gives for the same samples. At 48 kHz, two bins are farther
        // apart than the low bars, and a tone may be highest in the one beside its own.
        let tones = [40.0, 60.0, 100.0, 1_000.0, 5_000.0, 10_000.0];
        let android = [
            (44_100, 32, [1, 3, 6, 17, 26, 29]),
            (48_000, 32, [2, 4, 5, 17, 26, 29]),
            (44_100, 44, [2, 5, 8, 24, 35, 40]),
        ];
        let mut transform = Transform::new();
        for (rate, count, expected) in android {
            let bars = tones.map(|hertz| {
                let magnitudes = transform.magnitudes(sine(hertz, rate));
                let bar = highest(&bands(magnitudes, &edges(count), rate));
                assert!(
                    bar.abs_diff(bar_of(hertz, count)) <= 1,
                    "{hertz} {rate}: {bar}"
                );
                bar
            });
            assert_eq!(bars, expected, "{rate} {count}");
        }
    }

    /// A kick under a melody: the left moves, and not only the middle.
    #[test]
    fn a_strong_bass_is_highest_at_the_left() {
        let rate = 48_000;
        let mut transform = Transform::new();
        let mut bars = Bars::new(32);
        let mut heights = Vec::new();
        for frame in 0..60 {
            // One kick every half a second, of 15 frames.
            let kick = 0.8 * (-((frame % 15) as f32) / 4.0).exp();
            let low = sine(55.0, rate).map(move |sample| sample * kick);
            let high = sine(1_200.0, rate).map(|sample| sample * 0.1);
            let samples = low.zip(high).map(|(low, high)| low + high);
            let magnitudes = transform.magnitudes(samples);
            heights.push(bars.next(magnitudes, rate, Duration::from_millis(33)));
        }
        let of = |bar: usize| heights[30..].iter().map(move |bars| bars[bar]);
        let low = bar_of(55.0, 32);
        assert!(of(low).max() > of(bar_of(1_200.0, 32)).max());
        assert!(of(low).max().unwrap() - of(low).min().unwrap() > 300);
    }

    #[test]
    fn soft_music_fills_the_height_and_silence_does_not() {
        let mut transform = Transform::new();
        let mut bars = Bars::new(32);
        let mut last = Vec::new();
        for _ in 0..30 {
            let soft = sine(1_000.0, 48_000).map(|sample| sample * 0.01);
            last = bars.next(transform.magnitudes(soft), 48_000, FRAME);
        }
        assert!(last[highest(&last)] > 950, "{last:?}");
        let silence = transform.magnitudes(std::iter::repeat(0.0)).to_vec();
        assert_eq!(Bars::new(32).next(&silence, 48_000, FRAME), [0; 32]);
        // The gain doesn't bring up what nobody hears.
        let noise = sine(1_000.0, 48_000).map(|sample| sample * 1e-6);
        let noise = transform.magnitudes(noise).to_vec();
        let bars = Bars::new(32).next(&noise, 48_000, FRAME);
        assert!(bars.iter().all(|bar| *bar < 200), "{bars:?}");
    }

    #[test]
    fn a_bar_rises_at_once_and_falls_faster_and_faster() {
        let mut transform = Transform::new();
        let mut bars = Bars::new(32);
        let tone = transform.magnitudes(sine(1_000.0, 48_000)).to_vec();
        let at = bar_of(1_000.0, 32);
        assert_eq!(bars.next(&tone, 48_000, FRAME)[at], 1000);
        let silence = vec![0.0; tone.len()];
        let mut heights = vec![1000];
        while heights.last() != Some(&0) {
            heights.push(bars.next(&silence, 48_000, FRAME)[at]);
        }
        let falls: Vec<_> = heights.windows(2).map(|pair| pair[0] - pair[1]).collect();
        let speeding = &falls[..falls.len() - 1];
        assert!(
            speeding.windows(2).all(|pair| pair[1] > pair[0]),
            "{falls:?}"
        );
        // sqrt(2 / 3.5) of a second, as something that is dropped.
        assert!((20..=25).contains(&falls.len()), "{}", falls.len());
    }
}
