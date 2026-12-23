// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! How much of the processor this process takes, as the kernel counts it.

use std::collections::HashMap;
use std::fs;
use std::time::Instant;

/// The time that each thread had by the last look, in nanoseconds.
#[derive(Default)]
pub struct Cpu {
    last: Option<(Instant, HashMap<String, u64>)>,
}

impl Cpu {
    /// In tenths of a percent of one core, since the last look. `None` in the first, and if
    /// the system doesn't say.
    pub fn look(&mut self, now: Instant) -> Option<u32> {
        let threads = threads()?;
        let (before, old) = self.last.replace((now, threads))?;
        let (_, threads) = self.last.as_ref()?;
        // Those that ended since are not counted, and the new ones are.
        let had = |thread: &str| old.get(thread).copied().unwrap_or_default();
        let taken = threads
            .iter()
            .map(|(thread, time)| time.saturating_sub(had(thread)));
        let taken: u64 = taken.sum();
        let passed = now.saturating_duration_since(before).as_nanos();
        (passed > 0).then(|| (u128::from(taken) * 1000 / passed) as u32)
    }

    pub fn forget(&mut self) {
        self.last = None;
    }
}

fn threads() -> Option<HashMap<String, u64>> {
    let mut threads = HashMap::new();
    for thread in fs::read_dir("/proc/self/task").ok()?.flatten() {
        // It may have just ended.
        let Ok(text) = fs::read_to_string(thread.path().join("schedstat")) else {
            continue;
        };
        let time = text.split(' ').next()?.parse().ok()?;
        threads.insert(thread.file_name().to_string_lossy().into_owned(), time);
    }
    (!threads.is_empty()).then_some(threads)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_busy_thread_is_seen() {
        if threads().is_none() {
            // A kernel that doesn't count it.
            return;
        }
        let mut cpu = Cpu::default();
        assert_eq!(cpu.look(Instant::now()), None);
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(100) {
            std::hint::spin_loop();
        }
        // Other tests may be running, and this one may have waited for its turn.
        assert!(cpu.look(Instant::now()).unwrap() > 100);
        cpu.forget();
        assert_eq!(cpu.look(Instant::now()), None);
    }
}
