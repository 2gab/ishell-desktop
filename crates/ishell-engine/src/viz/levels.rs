// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! How loud each channel is, in blocks of a tenth of a second.
//!
//! Pure on purpose: after 1.0 it moves to `ishell-core`.

use ishell_proto::event::{ChannelLevel, LevelsFrame};

/// Left and right. What a device has besides them is not shown.
const SHOWN: usize = 2;

/// How many blocks a second has.
pub const BLOCKS: u32 = 10;

/// Measures one block after another.
pub struct Meter {
    channels: usize,
    /// How many frames a block has.
    frames: usize,
    counted: usize,
    /// Of the samples of each channel in this block: the sum of the squares, and the highest.
    sums: [(f64, f32); SHOWN],
}

impl Meter {
    pub fn new(channels: usize, rate: u32) -> Self {
        Self {
            channels: channels.max(1),
            frames: (rate / BLOCKS).max(1) as usize,
            counted: 0,
            sums: Default::default(),
        }
    }

    /// Takes whole frames, and answers the blocks that end with them.
    pub fn push(&mut self, samples: &[f32]) -> Vec<LevelsFrame> {
        let mut done = Vec::new();
        for frame in samples.chunks_exact(self.channels) {
            for ((sum, peak), sample) in self.sums.iter_mut().zip(frame) {
                *sum += f64::from(*sample).powi(2);
                *peak = peak.max(sample.abs());
            }
            self.counted += 1;
            if self.counted == self.frames {
                done.push(self.end());
            }
        }
        done
    }

    fn end(&mut self) -> LevelsFrame {
        let count = std::mem::take(&mut self.counted) as f64;
        let sums = std::mem::take(&mut self.sums);
        let thousandths = |level: f64| (level.min(1.0) * 1000.0).round() as u16;
        let level = |(sum, peak): (f64, f32)| ChannelLevel {
            rms: thousandths((sum / count).sqrt()),
            peak: thousandths(peak.into()),
        };
        let shown = sums.into_iter().take(self.channels);
        LevelsFrame {
            channels: shown.map(level).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::spectrum::tests::sine;
    use super::*;

    #[test]
    fn each_channel_has_its_own_level() {
        // Left, half of the scale: its RMS is the peak over the square root of two.
        let tone = sine(1_000.0, 48_000).flat_map(|sample| [sample * 0.5, 0.25]);
        let samples: Vec<_> = tone.take(48_000 / 10 * 2 * 3).collect();
        let mut meter = Meter::new(2, 48_000);
        // However they come.
        let blocks: Vec<_> = samples
            .chunks(2 * 1_024)
            .flat_map(|part| meter.push(part))
            .collect();
        assert_eq!(blocks.len(), 3);
        let level = |rms, peak| ChannelLevel { rms, peak };
        for block in blocks {
            assert_eq!(block.channels, [level(354, 500), level(250, 250)]);
        }
    }

    #[test]
    fn one_channel_is_only_one_and_what_is_too_loud_is_the_top() {
        let block = |channels: usize, sample: f32| {
            let samples = vec![sample; 800 * channels];
            Meter::new(channels, 8_000).push(&samples).remove(0)
        };
        assert_eq!(block(1, -1.5).channels.len(), 1);
        let top = ChannelLevel {
            rms: 1000,
            peak: 1000,
        };
        assert_eq!(block(1, -1.5).channels[0], top);
        assert_eq!(block(6, 0.0).channels, [ChannelLevel::default(); 2]);
    }
}
