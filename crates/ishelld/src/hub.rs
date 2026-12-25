// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! What every session shares: who is connected, the state of the topics and who hears
//! about them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use ishell_engine::viz::{self, Wants};
use ishell_engine::{News, stats};
use ishell_proto::event::{
    ConfigState, Echo, Event, HistoryState, JobsState, LibraryState, LyricsState, PlayerState,
    PlaylistState, QueueState, Rev, Topic, VizFrame,
};
use ishell_proto::jsonrpc::Message;
use ishell_proto::method::{DaemonState, StateGetResult, VizOptions};
use ishell_proto::stats::StatsState;
use tokio::sync::{mpsc, watch};

/// The topics this version has.
pub const TOPICS: [Topic; 13] = [
    Topic::Player,
    Topic::Queue,
    Topic::Playlist,
    Topic::Library,
    Topic::Jobs,
    Topic::History,
    Topic::Stats,
    Topic::Lyrics,
    Topic::Config,
    Topic::Echo,
    Topic::Viz,
    Topic::Levels,
    Topic::Monitor,
];

pub type ClientId = u64;

pub struct Hub {
    started: Instant,
    stopping: watch::Sender<bool>,
    /// Something that the D-Bus shows may have changed.
    changed: watch::Sender<()>,
    state: Mutex<State>,
    /// Who measures the sound, and has to know if anyone is watching.
    viz: viz::Signals,
    /// The same, of who reads the history.
    stats: stats::Signals,
}

#[derive(Default)]
struct State {
    last_id: ClientId,
    clients: HashMap<ClientId, Client>,
    echo_rev: u64,
    echo: Option<Echo>,
    player: Rev<PlayerState>,
    queue: Rev<QueueState>,
    playlist: Rev<PlaylistState>,
    library: Rev<LibraryState>,
    jobs: Rev<JobsState>,
    history: Rev<HistoryState>,
    stats: Rev<StatsState>,
    lyrics: Rev<LyricsState>,
    config: Rev<ConfigState>,
    /// Only the revisions: a frame is not kept.
    levels_rev: u64,
    monitor_rev: u64,
}

struct Client {
    outbox: mpsc::Sender<String>,
    topics: BTreeSet<Topic>,
    /// What it asked of `viz`, if it is subscribed to it, and how many frames it had.
    viz: Option<VizOptions>,
    viz_rev: u64,
}

impl Hub {
    pub fn new(viz: viz::Signals, stats: stats::Signals) -> Self {
        Self {
            started: Instant::now(),
            stopping: watch::Sender::new(false),
            changed: watch::Sender::new(()),
            state: Mutex::default(),
            viz,
            stats,
        }
    }

    /// Tells who works for the subscribers what they are subscribed to.
    fn want(&self, state: &State) {
        self.viz.want(state.wants());
        let mut clients = state.clients.values();
        let has_stats = clients.any(|client| client.topics.contains(&Topic::Stats));
        self.stats.want(has_stats);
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

    /// For who follows the state from inside, and reads the last one: many changes may be one.
    pub fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    /// Reads what plays and the queue as they are now. `read` must not call the hub.
    pub fn playback<T>(&self, read: impl FnOnce(&PlayerState, &QueueState) -> T) -> T {
        let state = self.state();
        read(&state.player.state, &state.queue.state)
    }

    pub fn connect(self: &Arc<Self>, outbox: mpsc::Sender<String>) -> Connection {
        let mut state = self.state();
        state.last_id += 1;
        let id = state.last_id;
        let client = Client {
            outbox,
            topics: BTreeSet::new(),
            viz: None,
            viz_rev: 0,
        };
        state.clients.insert(id, client);
        Connection {
            id,
            hub: Arc::clone(self),
        }
    }

    pub fn echo(&self, echo: &Echo) {
        self.tell(News::Echo(echo.clone()));
    }

    /// Keeps what is new and sends it to every subscriber of its topic. One that
    /// doesn't keep up loses the event, and finds out by the gap in the revisions.
    pub fn tell(&self, news: News) {
        let mut state = self.state();
        let event = match news {
            News::Player(new) => Event::Player(state.player.next(new)),
            News::Viz(options, frame) => return state.show(options, &frame),
            News::Levels(frame) => {
                state.levels_rev += 1;
                Event::Levels(Rev {
                    rev: state.levels_rev,
                    state: frame,
                })
            }
            News::Monitor(frame) => {
                state.monitor_rev += 1;
                Event::Monitor(Rev {
                    rev: state.monitor_rev,
                    state: frame,
                })
            }
            News::Ended | News::Heard(_) | News::Hearing(_) | News::LyricsFiles => return,
            News::Queue(new) => Event::Queue(state.queue.next(new)),
            News::Playlist(new) => Event::Playlist(state.playlist.next(new)),
            News::Library(new) => Event::Library(state.library.next(new)),
            News::Jobs(new) => Event::Jobs(state.jobs.next(new)),
            News::History(new) => Event::History(state.history.next(new)),
            News::Stats(new) => Event::Stats(state.stats.next(new)),
            News::Lyrics(new) => Event::Lyrics(state.lyrics.next(new)),
            News::Config(new) => Event::Config(state.config.next(new)),
            News::Echo(echo) => {
                state.echo_rev += 1;
                state.echo = Some(echo.clone());
                Event::Echo(Rev {
                    rev: state.echo_rev,
                    state: echo,
                })
            }
        };
        if matches!(
            event,
            Event::Player(_) | Event::Queue(_) | Event::Library(_) | Event::Config(_)
        ) {
            self.changed.send_replace(());
        }
        let line = Message::Notification(event.to_notification()).to_line();
        for (id, client) in &state.clients {
            if client.topics.contains(&event.topic()) {
                client.send(*id, event.topic(), line.clone());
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
        if topics.contains(&Topic::Player) {
            result.player = Some(state.player.clone());
        }
        if topics.contains(&Topic::Queue) {
            result.queue = Some(state.queue.clone());
        }
        if topics.contains(&Topic::Playlist) {
            result.playlist = Some(state.playlist.clone());
        }
        if topics.contains(&Topic::Library) {
            result.library = Some(state.library.clone());
        }
        if topics.contains(&Topic::Jobs) {
            result.jobs = Some(state.jobs.clone());
        }
        if topics.contains(&Topic::History) {
            result.history = Some(state.history.clone());
        }
        if topics.contains(&Topic::Stats) {
            result.stats = Some(state.stats.clone());
        }
        if topics.contains(&Topic::Lyrics) {
            result.lyrics = Some(state.lyrics.clone());
        }
        if topics.contains(&Topic::Config) {
            result.config = Some(state.config.clone());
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

impl Client {
    fn send(&self, id: ClientId, topic: Topic, line: String) {
        // A frame that would wait is old when it is read, and takes the place of an event that
        // matters.
        if topic.is_stream() && self.outbox.capacity() < self.outbox.max_capacity() / 2 {
            return;
        }
        if self.outbox.try_send(line).is_err() {
            tracing::debug!(client = id, "event lost");
        }
    }
}

impl State {
    /// Sends a frame to who asked for these bars.
    fn show(&mut self, options: VizOptions, frame: &VizFrame) {
        for (id, client) in &mut self.clients {
            if client.viz == Some(options) {
                client.viz_rev += 1;
                let event = Event::Viz(Rev {
                    rev: client.viz_rev,
                    state: frame.clone(),
                });
                let line = Message::Notification(event.to_notification()).to_line();
                client.send(*id, Topic::Viz, line);
            }
        }
    }

    fn wants(&self) -> Wants {
        let clients = || self.clients.values();
        let any = |topic| clients().any(|client| client.topics.contains(&topic));
        Wants {
            viz: clients().filter_map(|client| client.viz).collect(),
            levels: any(Topic::Levels),
            monitor: any(Topic::Monitor),
        }
    }

    fn rev(&self, topic: Topic) -> u64 {
        match topic {
            Topic::Echo => self.echo_rev,
            Topic::Player => self.player.rev,
            Topic::Queue => self.queue.rev,
            Topic::Playlist => self.playlist.rev,
            Topic::Library => self.library.rev,
            Topic::Jobs => self.jobs.rev,
            Topic::History => self.history.rev,
            Topic::Stats => self.stats.rev,
            Topic::Lyrics => self.lyrics.rev,
            Topic::Config => self.config.rev,
            Topic::Levels => self.levels_rev,
            Topic::Monitor => self.monitor_rev,
            // Each client has its own.
            Topic::Viz => 0,
        }
    }
}

/// A client in the hub. It leaves when this is dropped.
pub struct Connection {
    pub id: ClientId,
    hub: Arc<Hub>,
}

impl Connection {
    /// `answer` gets the revision each topic is at: the next event has the one after it. No
    /// event is sent before it returns, so what it queues comes first. It must not call the
    /// hub. `viz` is only for that topic.
    pub fn subscribe(
        &self,
        topics: &[Topic],
        viz: Option<VizOptions>,
        answer: impl FnOnce(BTreeMap<Topic, u64>),
    ) {
        let mut state = self.hub.state();
        let mut frames = 0;
        if let Some(client) = state.clients.get_mut(&self.id) {
            client.topics.extend(topics);
            if topics.contains(&Topic::Viz) {
                let VizOptions { bars, fps } = viz.unwrap_or_default();
                client.viz = Some(VizOptions {
                    bars: bars.clamp(1, VizOptions::MOST_BARS),
                    fps: fps.max(1),
                });
            }
            frames = client.viz_rev;
        }
        self.hub.want(&state);
        let rev = |topic: &Topic| match topic {
            Topic::Viz => frames,
            topic => state.rev(*topic),
        };
        answer(topics.iter().map(|topic| (*topic, rev(topic))).collect());
    }

    pub fn unsubscribe(&self, topics: &[Topic]) {
        let mut state = self.hub.state();
        if let Some(client) = state.clients.get_mut(&self.id) {
            client.topics.retain(|topic| !topics.contains(topic));
            if topics.contains(&Topic::Viz) {
                client.viz = None;
            }
        }
        self.hub.want(&state);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let mut state = self.hub.state();
        state.clients.remove(&self.id);
        self.hub.want(&state);
    }
}
