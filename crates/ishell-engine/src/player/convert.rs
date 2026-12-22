// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! From the channels and the rate of a file to those of the device.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};

use super::decode::Chunk;
use super::error::Error;

/// How many frames go through the resampler at a time, about.
const BLOCK: usize = 1024;

/// How loud the center and the surrounds go into a stereo pair.
const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Converts one stretch of a track, from a start or a seek until the end.
pub struct Converter {
    /// Of the file. If they change halfway, another converter is needed.
    channels: usize,
    rate: u32,
    out_channels: usize,
    /// `None` when the rates are the same.
    resample: Option<Resample>,
    mixed: Vec<f32>,
}

impl Converter {
    pub fn new(
        channels: usize,
        rate: u32,
        out_channels: usize,
        out_rate: u32,
    ) -> Result<Self, Error> {
        let resample = (rate != out_rate)
            .then(|| Resample::new(rate, out_rate, out_channels))
            .transpose()?;
        Ok(Self {
            channels,
            rate,
            out_channels,
            resample,
            mixed: Vec::new(),
        })
    }

    pub fn fits(&self, chunk: &Chunk<'_>) -> bool {
        (self.channels, self.rate) == (chunk.channels, chunk.rate)
    }

    /// Converts a chunk, adding the result to `out`.
    pub fn push(&mut self, chunk: &Chunk<'_>, out: &mut Vec<f32>) -> Result<(), Error> {
        self.mixed.clear();
        for frame in chunk.samples.chunks_exact(self.channels) {
            mix(frame, self.out_channels, &mut self.mixed);
        }
        match &mut self.resample {
            None => out.extend_from_slice(&self.mixed),
            Some(resample) => resample.push(&self.mixed, out)?,
        }
        Ok(())
    }

    /// Adds to `out` what the resampler still holds.
    pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<(), Error> {
        match &mut self.resample {
            None => Ok(()),
            Some(resample) => resample.finish(out),
        }
    }
}

/// Adds to `out` one frame with `channels` of them.
fn mix(frame: &[f32], channels: usize, out: &mut Vec<f32>) {
    if frame.len() == channels {
        out.extend_from_slice(frame);
        return;
    }
    let (left, right) = match *frame {
        [one] => (one, one),
        [left, right] => (left, right),
        // Two pairs, with no center or bass.
        [left, right, back_left, back_right] => {
            let total = 1.0 + HALF_POWER;
            (
                (left + back_left * HALF_POWER) / total,
                (right + back_right * HALF_POWER) / total,
            )
        }
        [left, right, ref others @ ..] => {
            // After the front pair: the center, the bass and then the pairs behind, in the
            // order that every format here uses.
            let (mut left, mut right) = (left, right);
            for (index, sample) in others.iter().enumerate() {
                let sample = sample * HALF_POWER;
                match index {
                    0 => {
                        left += sample;
                        right += sample;
                    }
                    1 => {}
                    _ if index % 2 == 0 => left += sample,
                    _ => right += sample,
                }
            }
            // So that it never goes over the maximum.
            let pairs = (frame.len() - 2) / 2;
            let total = 1.0 + HALF_POWER * pairs.max(1) as f32;
            (left / total, right / total)
        }
        [] => (0.0, 0.0),
    };
    match channels {
        1 => out.push(f32::midpoint(left, right)),
        _ => {
            out.extend([left, right]);
            out.extend(std::iter::repeat_n(0.0, channels - 2));
        }
    }
}

struct Resample {
    fft: Fft<f32>,
    channels: usize,
    from: u64,
    to: u64,
    /// What waits until there is a whole block.
    input: Vec<f32>,
    output: Vec<f32>,
    /// Frames of delay still to be thrown away.
    skip: usize,
    taken: u64,
    given: u64,
}

fn failed(error: impl std::fmt::Display) -> Error {
    tracing::error!(%error, "could not resample");
    Error::Unsupported
}

impl Resample {
    fn new(from: u32, to: u32, channels: usize) -> Result<Self, Error> {
        let fft = Fft::new(
            from as usize,
            to as usize,
            BLOCK,
            channels,
            FixedSync::Input,
        )
        .map_err(failed)?;
        Ok(Self {
            channels,
            from: from.into(),
            to: to.into(),
            input: Vec::new(),
            output: vec![0.0; fft.output_frames_max() * channels],
            skip: fft.output_delay(),
            taken: 0,
            given: 0,
            fft,
        })
    }

    fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) -> Result<(), Error> {
        self.taken += (samples.len() / self.channels) as u64;
        self.input.extend_from_slice(samples);
        let mut used = 0;
        loop {
            let next = self.fft.input_frames_next();
            if self.input.len() - used < next * self.channels {
                break;
            }
            self.block(used, next, u64::MAX, out)?;
            used += next * self.channels;
        }
        self.input.drain(..used);
        Ok(())
    }

    fn finish(&mut self, out: &mut Vec<f32>) -> Result<(), Error> {
        let total = (self.taken * self.to).div_ceil(self.from);
        let mut left = self.input.len() / self.channels;
        while self.given < total {
            self.block(0, left, total, out)?;
            left = 0;
        }
        self.input.clear();
        Ok(())
    }

    /// Resamples `frames` from the sample `start` of the input, with silence for the ones
    /// a block lacks. Nothing past `total` goes out.
    fn block(
        &mut self,
        start: usize,
        frames: usize,
        total: u64,
        out: &mut Vec<f32>,
    ) -> Result<(), Error> {
        let input = &self.input[start..start + frames * self.channels];
        let input = InterleavedSlice::new(input, self.channels, frames).map_err(failed)?;
        let capacity = self.output.len() / self.channels;
        let mut output =
            InterleavedSlice::new_mut(&mut self.output, self.channels, capacity).map_err(failed)?;
        let partial = Indexing::new().partial_len(frames);
        let (_, written) = self
            .fft
            .process_into_buffer(&input, &mut output, Some(&partial))
            .map_err(failed)?;
        let skipped = self.skip.min(written);
        self.skip -= skipped;
        let kept = ((written - skipped) as u64).min(total - self.given) as usize;
        self.given += kept as u64;
        out.extend_from_slice(
            &self.output[skipped * self.channels..(skipped + kept) * self.channels],
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|n| (n as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5)
            .collect()
    }

    fn convert(samples: &[f32], rate: u32, out_rate: u32, size: usize) -> Vec<f32> {
        let mut converter = Converter::new(1, rate, 1, out_rate).unwrap();
        let mut out = Vec::new();
        for samples in samples.chunks(size) {
            let chunk = Chunk {
                samples,
                channels: 1,
                rate,
            };
            assert!(converter.fits(&chunk));
            converter.push(&chunk, &mut out).unwrap();
        }
        converter.finish(&mut out).unwrap();
        out
    }

    #[test]
    fn another_rate_is_the_same_tone_with_the_same_length() {
        for rate in [
            8_000, 11_025, 22_050, 32_000, 44_100, 48_000, 96_000, 192_000,
        ] {
            let samples = tone(rate, rate as usize);
            let out = convert(&samples, rate, 48_000, 1_152);
            assert_eq!(out.len(), 48_000, "{rate}");
            // Not shifted in time either. The edges ring, as there is silence around.
            let expected = tone(48_000, 48_000);
            let error =
                (1_000..47_000).fold(0.0_f32, |worst, n| worst.max((out[n] - expected[n]).abs()));
            assert!(error < 0.01, "{rate}: {error}");
        }
    }

    #[test]
    fn a_stretch_shorter_than_a_block_comes_out_whole() {
        for frames in [1, 10, 700] {
            let out = convert(&tone(44_100, frames), 44_100, 48_000, 64);
            assert_eq!(out.len(), (frames * 48_000).div_ceil(44_100), "{frames}");
        }
        assert!(convert(&[], 44_100, 48_000, 64).is_empty());
    }

    #[test]
    fn channels_are_spread_or_mixed() {
        let mixed = |frame: &[f32], channels| {
            let mut out = Vec::new();
            mix(frame, channels, &mut out);
            out
        };
        assert_eq!(mixed(&[0.5], 2), [0.5, 0.5]);
        assert_eq!(mixed(&[0.5, -0.5], 2), [0.5, -0.5]);
        assert_eq!(mixed(&[0.5, 0.1], 1), [0.3]);
        assert_eq!(mixed(&[0.5, 0.1], 4), [0.5, 0.1, 0.0, 0.0]);
        for frame in [&[1.0; 3][..], &[1.0; 4], &[1.0; 6], &[1.0; 8]] {
            let out = mixed(frame, 2);
            assert!(out.iter().all(|s| (0.5..=1.0001).contains(s)), "{out:?}");
        }
        // The bass has its own speaker, or none.
        assert_eq!(mixed(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0], 2), [0.0, 0.0]);
    }
}
