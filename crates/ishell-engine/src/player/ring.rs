// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Samples from one thread to another, with no lock and no allocation on either side.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// One thread writes and another reads. With more of them the samples would be wrong,
/// but nothing else.
pub struct Ring {
    /// Each one is an `f32`, as its bits.
    samples: Box<[AtomicU32]>,
    /// How many samples were ever written and read. They only grow.
    written: AtomicU64,
    read: AtomicU64,
}

impl Ring {
    pub fn new(capacity: usize) -> Self {
        Self {
            samples: (0..capacity).map(|_| AtomicU32::new(0)).collect(),
            written: AtomicU64::new(0),
            read: AtomicU64::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.samples.len()
    }

    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Acquire)
    }

    pub fn read(&self) -> u64 {
        self.read.load(Ordering::Acquire)
    }

    fn slot(&self, position: u64) -> &AtomicU32 {
        &self.samples[(position % self.samples.len() as u64) as usize]
    }

    /// Writes what fits, in whole groups of `group` samples, and answers how many.
    pub fn push(&self, samples: &[f32], group: usize) -> usize {
        let written = self.written.load(Ordering::Relaxed);
        let free = self.samples.len() - (written - self.read()) as usize;
        let count = free.min(samples.len()) / group * group;
        for (position, sample) in (written..).zip(&samples[..count]) {
            self.slot(position)
                .store(sample.to_bits(), Ordering::Relaxed);
        }
        self.written
            .store(written + count as u64, Ordering::Release);
        count
    }

    /// Reads into the start of `out` as many as there are, and answers how many.
    pub fn pop(&self, out: &mut [f32]) -> usize {
        let read = self.read.load(Ordering::Relaxed);
        let count = ((self.written() - read) as usize).min(out.len());
        for (position, sample) in (read..).zip(&mut out[..count]) {
            *sample = f32::from_bits(self.slot(position).load(Ordering::Relaxed));
        }
        self.read.store(read + count as u64, Ordering::Release);
        count
    }

    /// For the side that reads: throws away what comes before `position`.
    pub fn skip_to(&self, position: u64) {
        if position > self.read.load(Ordering::Relaxed) {
            self.read
                .store(position.min(self.written()), Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn it_takes_only_whole_groups_and_only_what_fits() {
        let ring = Ring::new(5);
        assert_eq!(ring.push(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 2), 4);
        assert_eq!(ring.push(&[9.0, 9.0], 2), 0);
        let mut out = [0.0; 3];
        assert_eq!(ring.pop(&mut out), 3);
        assert_eq!(out, [1.0, 2.0, 3.0]);
        assert_eq!(ring.push(&[5.0, 6.0], 2), 2);
        ring.skip_to(5);
        ring.skip_to(2);
        assert_eq!(ring.pop(&mut out), 1);
        assert_eq!(out[0], 6.0);
        ring.skip_to(100);
        assert_eq!((ring.read(), ring.written()), (6, 6));
    }

    #[test]
    fn two_threads_see_the_same_samples() {
        const COUNT: u32 = 200_000;
        let ring = Ring::new(97);
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut next = 0;
                while next < COUNT {
                    let samples: Vec<_> = (next..COUNT.min(next + 13)).map(|n| n as f32).collect();
                    next += ring.push(&samples, 1) as u32;
                    thread::yield_now();
                }
            });
            let (mut expected, mut out) = (0, [0.0; 31]);
            while expected < COUNT {
                let count = ring.pop(&mut out);
                for sample in &out[..count] {
                    assert_eq!(*sample, expected as f32);
                    expected += 1;
                }
                thread::yield_now();
            }
        });
    }
}
