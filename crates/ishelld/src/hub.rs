// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What every session shares: who is connected, the state of the topics and who hears
//! about them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use ishell_proto::event::{Echo, Event, JobsState, Rev, Topic};
use ishell_proto::jsonrpc::Message;
use ishell_proto::method::{DaemonState, StateGetResult};
use tokio::sync::{mpsc, watch};

/// The topics this version has.
pub const TOPICS: [Topic; 2] = [Topic::Jobs, Topic::Echo];

pub type ClientId = u64;

pub struct Hub {
    started: Instant,
    stopping: watch::Sender<bool>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    last_id: ClientId,
    clients: HashMap<ClientId, Client>,
    echo_rev: u64,
    echo: Option<Echo>,
    /// Nothing starts a job yet, so it stays empty.
    jobs: Rev<JobsState>,
}

struct Client {
    outbox: mpsc::Sender<String>,
    topics: BTreeSet<Topic>,
}

impl Hub {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            stopping: watch::Sender::new(false),
            state: Mutex::default(),
        }
    }

    /// No change to the state can be left halfway by a panic.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks the daemon to stop.
    pub fn stop(&self) {
        self.stopping.send_replace(true);
    }

    /// Waits until someone calls [`Hub::stop`].
    pub async fn stopped(&self) {
        // It only fails without a sender, and `self` has it.
        let _ = self.stopping.subscribe().wait_for(|stop| *stop).await;
    }

    pub fn connect(self: &Arc<Self>, outbox: mpsc::Sender<String>) -> Connection {
        let mut state = self.state();
        state.last_id += 1;
        let id = state.last_id;
        let topics = BTreeSet::new();
        state.clients.insert(id, Client { outbox, topics });
        Connection {
            id,
            hub: Arc::clone(self),
        }
    }

    /// Sends the echo to every subscriber. One that doesn't keep up loses the event,
    /// and finds out by the gap in the revisions.
    pub fn echo(&self, echo: &Echo) {
        let mut state = self.state();
        state.echo_rev += 1;
        state.echo = Some(echo.clone());
        let event = Event::Echo(Rev {
            rev: state.echo_rev,
            state: echo.clone(),
        });
        let line = Message::Notification(event.to_notification()).to_line();
        for (id, client) in &state.clients {
            if client.topics.contains(&Topic::Echo) && client.outbox.try_send(line.clone()).is_err()
            {
                tracing::debug!(client = id, "event lost");
            }
        }
    }

    pub fn get(&self, topics: &[Topic]) -> StateGetResult {
        let state = self.state();
        let mut result = StateGetResult {
            daemon: Some(DaemonState {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                pid: std::process::id(),
                uptime_ms: self.started.elapsed().as_millis() as u64,
                clients: state.clients.len() as u32,
            }),
            ..StateGetResult::default()
        };
        if topics.contains(&Topic::Jobs) {
            result.jobs = Some(state.jobs.clone());
        }
        if topics.contains(&Topic::Echo) {
            result.echo = state.echo.clone().map(|echo| Rev {
                rev: state.echo_rev,
                state: echo,
            });
        }
        result
    }
}

impl State {
    fn rev(&self, topic: Topic) -> u64 {
        match topic {
            Topic::Echo => self.echo_rev,
            Topic::Jobs => self.jobs.rev,
            _ => 0,
        }
    }
}

/// A client in the hub. It leaves when this is dropped.
pub struct Connection {
    pub id: ClientId,
    hub: Arc<Hub>,
}

impl Connection {
    /// The revision each topic is at: the next event has the one after it.
    pub fn subscribe(&self, topics: &[Topic]) -> BTreeMap<Topic, u64> {
        let mut state = self.hub.state();
        if let Some(client) = state.clients.get_mut(&self.id) {
            client.topics.extend(topics);
        }
        topics
            .iter()
            .map(|topic| (*topic, state.rev(*topic)))
            .collect()
    }

    pub fn unsubscribe(&self, topics: &[Topic]) {
        if let Some(client) = self.hub.state().clients.get_mut(&self.id) {
            client.topics.retain(|topic| !topics.contains(topic));
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.hub.state().clients.remove(&self.id);
    }
}
