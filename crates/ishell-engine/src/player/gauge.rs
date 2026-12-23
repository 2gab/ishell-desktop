// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! How the output is doing, for who asks from another thread.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ishell_proto::event::OutputState;

use super::mixer::Feed;
use super::output::Format;

/// The device that is open. Only the player changes it, when it opens and closes one, and the
/// callback of the sound card never sees it.
#[derive(Default)]
pub struct Gauge(Mutex<Option<Open>>);

struct Open {
    route: Vec<String>,
    format: Format,
    feed: Arc<Feed>,
}

impl Gauge {
    fn open(&self) -> MutexGuard<'_, Option<Open>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn set(&self, route: Vec<String>, format: Format, feed: Arc<Feed>) {
        *self.open() = Some(Open {
            route,
            format,
            feed,
        });
    }

    pub(super) fn clear(&self) {
        *self.open() = None;
    }

    /// `None` with no device open.
    pub fn read(&self) -> Option<OutputState> {
        let open = self.open();
        let Open {
            route,
            format,
            feed,
        } = open.as_ref()?;
        let samples = u64::from(format.rate) * format.channels as u64;
        let ms = |count: u64| (count * 1000 / samples.max(1)) as u32;
        // What is from before a seek is not heard anymore.
        let from = feed.ring.read().max(feed.start.load(Ordering::Acquire));
        let latency = feed.delay().as_millis() as u32;
        Some(OutputState {
            route: route.clone(),
            // A device that doesn't know it says 0.
            latency_ms: (latency > 0).then_some(latency),
            buffer_ms: ms(feed.ring.written().saturating_sub(from)),
            target_ms: ms(feed.ring.capacity() as u64),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::mixer::{Mixer, Tap};
    use super::*;

    #[test]
    fn it_says_how_much_is_waiting() {
        let gauge = Gauge::default();
        assert_eq!(gauge.read(), None);
        // Two seconds, and one in it.
        let feed = Arc::new(Feed::new(8_000 * 2 * 2, 100));
        feed.ring.push(&vec![0.0; 16_000], 2);
        let format = Format {
            rate: 8_000,
            channels: 2,
        };
        gauge.set(vec!["null".to_owned()], format, Arc::clone(&feed));
        let state = gauge.read().unwrap();
        assert_eq!((state.buffer_ms, state.target_ms), (1_000, 2_000));
        assert_eq!(state.latency_ms, None);

        feed.playing.store(true, Ordering::Release);
        let mut mixer = Mixer::new(Arc::clone(&feed), Arc::new(Tap::new()), 2, 8_000);
        mixer.fill(&mut [0.0; 8_000], Duration::from_millis(40));
        let state = gauge.read().unwrap();
        assert_eq!((state.buffer_ms, state.latency_ms), (500, Some(40)));
        feed.start.store(feed.ring.written(), Ordering::Release);
        assert_eq!(gauge.read().unwrap().buffer_ms, 0);
        gauge.clear();
        assert_eq!(gauge.read(), None);
    }
}
