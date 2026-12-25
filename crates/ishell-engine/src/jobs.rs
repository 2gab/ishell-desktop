// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The jobs of every part of the engine, in one list and with one numbering. Each part
//! owns its jobs and shows here what everyone sees of them.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ishell_proto::event::{Job, JobState, JobsState};

use crate::{Listener, News};

/// Who owns a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    Scan,
    Details,
    Autosave,
    /// An export or an import.
    Backup,
}

pub struct JobList {
    news: Arc<Listener>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    last_number: u32,
    jobs: BTreeMap<Owner, Vec<Job>>,
    /// The last of each kind that got to its end, the newest last.
    done: Vec<Job>,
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
        // It is shown as done where it was, and then goes to the ones of before.
        for job in before.into_iter().flatten() {
            if job.state == JobState::Done && !state.jobs[&owner].contains(&job) {
                state.done.retain(|done| done.kind != job.kind);
                state.done.push(job);
            }
        }
        let mut jobs: Vec<_> = state.jobs.values().flatten().cloned().collect();
        jobs.sort_by_key(|job| job.number);
        let done = state.done.iter().rev().cloned().collect();
        (self.news)(News::Jobs(JobsState { jobs, done }));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_of_each_kind_that_ended_is_kept() {
        let told = Arc::new(Mutex::new(JobsState::default()));
        let list = JobList::new(Arc::new({
            let told = Arc::clone(&told);
            move |news| {
                if let News::Jobs(state) = news {
                    *told.lock().unwrap() = state;
                }
            }
        }));
        let show = |owner, kind: &str, number, state| {
            let job = Job {
                number,
                kind: kind.to_owned(),
                state,
                percent: None,
                killable: false,
            };
            list.show(owner, vec![job]);
        };
        let done = || {
            let told = told.lock().unwrap();
            let done = told.done.iter().map(|job| job.number);
            (told.jobs.len(), done.collect::<Vec<_>>())
        };
        show(Owner::Scan, "scan", 1, JobState::Run);
        show(Owner::Scan, "scan", 1, JobState::Done);
        assert_eq!(done(), (1, vec![]));
        list.show(Owner::Scan, Vec::new());
        assert_eq!(done(), (0, vec![1]));
        assert!(!list.has(1));
        show(Owner::Autosave, "autosave", 2, JobState::Done);
        show(Owner::Autosave, "autosave", 3, JobState::Wait);
        assert_eq!(done(), (1, vec![2, 1]));
        // One that was stopped never ended.
        show(Owner::Scan, "scan", 4, JobState::Run);
        list.show(Owner::Scan, Vec::new());
        assert_eq!(done(), (1, vec![2, 1]));
        show(Owner::Scan, "scan", 5, JobState::Done);
        list.show(Owner::Scan, Vec::new());
        assert_eq!(done(), (1, vec![5, 2]));
    }
}
