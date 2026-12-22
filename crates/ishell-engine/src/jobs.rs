// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The jobs of every part of the engine, in one list and with one numbering. Each part
//! owns its jobs and shows here what everyone sees of them.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ishell_proto::event::{Job, JobsState};

use crate::{Listener, News};

/// Who owns a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    Scan,
    Details,
    Autosave,
}

pub struct JobList {
    news: Arc<Listener>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    last_number: u32,
    jobs: BTreeMap<Owner, Vec<Job>>,
}

impl JobList {
    pub fn new(news: Arc<Listener>) -> Self {
        Self {
            news,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn next_number(&self) -> u32 {
        let mut state = self.state();
        state.last_number += 1;
        state.last_number
    }

    /// Replaces the jobs of `owner`. The list is told with the lock held, so that nobody
    /// sees two of them out of order.
    pub fn show(&self, owner: Owner, jobs: Vec<Job>) {
        let mut state = self.state();
        let before = state.jobs.insert(owner, jobs);
        if before.as_ref() == state.jobs.get(&owner)
            || (before.is_none() && state.jobs[&owner].is_empty())
        {
            return;
        }
        let mut jobs: Vec<_> = state.jobs.values().flatten().cloned().collect();
        jobs.sort_by_key(|job| job.number);
        (self.news)(News::Jobs(JobsState { jobs }));
    }

    /// Whether there is a job with this number now.
    pub fn has(&self, number: u32) -> bool {
        let state = self.state();
        state
            .jobs
            .values()
            .flatten()
            .any(|job| job.number == number)
    }
}
