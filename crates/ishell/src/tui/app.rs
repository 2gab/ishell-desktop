// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The state of the interface. It takes keys and news of the daemon, and answers with the
//! requests to send: no terminal, no socket and no clock in here.

mod browse;
mod select;

use std::collections::{BTreeMap, HashMap};

use ishell_proto::backup::PreviewParams;
use ishell_proto::command::call::{
    Call, CheckoutArgs, NameArgs, PathArgs, PlayTracksArgs, SetArgs,
};
use ishell_proto::command::parser::{CONFIG_MODE, Command};
use ishell_proto::command::route::{Route, route};
use ishell_proto::command::spec::{CommandSpec, commands};
use ishell_proto::config::{MAX_VIZ_FPS, options};
use ishell_proto::event::{
    ConfigState, Echo, Event, JobState, JobsState, Level, PlayerState, PlaylistState, Topic,
};
use ishell_proto::jsonrpc::{Id, Message, Request, Response};
use ishell_proto::library::{Candidate, Cover, Folders, MissingTrack};
use ishell_proto::method::{
    Capabilities, CommandList, CommandRun, CommandRunParams, Empty, HistoryRecent, HistoryTrack,
    ImportPreview, LibraryCover, LibraryFile, LibraryTrack, Method, PlaylistList, PlaylistLog,
    StateGet, StateGetResult, Subscribe, SubscribeParams, TopicsParams, Unsubscribe, VizOptions,
};
use ishell_proto::playlist::Diff;
use ishell_view::bars::{Connection, Playlist, Typing};
use ishell_view::board::{Block, Door};
use ishell_view::config::Preview;
use ishell_view::cover::{self, Picture};
use ishell_view::glyphs::Glyphs;
use ishell_view::library::{Chosen, Level as Shelves, Place};
use ishell_view::lyrics::{Lyrics, LyricsStyle};
use ishell_view::mode::Mode;
use ishell_view::monitor::Monitor;
use ishell_view::picker::{Entry, Picker};
use ishell_view::screen::{Looks, Screen, Shell};
use ishell_view::text::CELL;
use ishell_view::theme::Theme;
use ishell_view::viz::Style;
use ishell_view::wallpaper::Wallpaper;
use ishell_view::words;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::draw::look;
use super::keymap::{self, Action, Found, Keymap, Move};
use super::line::{CommandLine, History, Motion};
use browse::Browse;
use select::{Then, Unsaved};

/// What this interface always follows, when the daemon has it. The frames are only followed
/// while a screen shows them.
const TOPICS: [Topic; 10] = [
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
];

/// Rows that page up and page down go through, in a list.
const PAGE: isize = 10;

const NO_DAEMON: &str = "o ishelld não está rodando";

/// What a request was for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    Commands,
    Subscribe,
    Unsubscribe,
    /// The file of a track.
    File(String),
    State,
    Run,
    /// An option that is being shown before it is saved.
    Option,
    /// `:co` or `:library play`, which may be refused for what was not saved.
    Risky(Call),
    /// The save that comes before a risky call.
    SaveBefore(Call),
    /// `:diff`, and of what.
    Diff(String),
    Log,
    Relink,
    // What the library shows.
    Folders,
    List(Shelves),
    Found(String),
    /// The last tracks that played, for the home.
    Recent,
    // What the home and the player say of the current track.
    Current(String),
    CurrentPlays(String),
    CurrentCover(String),
    Plays(String),
    Ids(Then),
    /// The folders of the library, one of which may have the place.
    FoldersOf(Place),
    /// Whether the first of the folders has the place. The others are the next to try.
    IsIn(Place, Vec<Option<String>>),
    // What the playlist shows.
    Playlists,
    Commits,
    /// The diff that goes with what is selected.
    Shown(String),
    // What the pickers show.
    AddTo(Chosen),
    Missing {
        at: Option<String>,
        open: bool,
        after: bool,
    },
    Candidates(MissingTrack),
    /// What the import of this file would do.
    Import(String),
}

/// What choosing an entry of the open picker does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Purpose {
    /// Writes the command, to be completed and sent.
    Write,
    /// Sets a key of the config, and shows how it is while it is selected.
    Option,
    /// Sends the call, which was not confirmed yet, if the entry has a command.
    Confirm(Call),
    /// Only a list to read.
    Read,
    /// The call was refused for what was not saved: saves that first, or discards it.
    Unsaved(Call, Vec<Unsaved>),
    /// What each entry does with what was chosen. The one that does nothing makes a new
    /// playlist.
    AddTo(Chosen, Vec<Option<Then>>),
    Missing(Vec<MissingTrack>),
    Candidates(MissingTrack, Vec<Candidate>),
}

pub struct App {
    shell: Shell,
    /// The key and the value selected in the picker, which are not saved.
    preview: Option<(String, String)>,
    glyphs: Glyphs,
    /// The config, as the daemon told it.
    values: BTreeMap<String, String>,
    keymap: Keymap,
    /// The keys of a sequence that is not over.
    pending: String,
    commands: Vec<CommandSpec>,
    line: Option<CommandLine>,
    /// The filter of the list, while it is typed.
    filtering: Option<CommandLine>,
    /// What goes in the playlist that is being named in the line.
    for_branch: Option<Chosen>,
    /// What comes after the queue is saved in the playlist that is being named.
    after_branch: Option<Call>,
    browse: Browse,
    history: History,
    purpose: Purpose,
    player: PlayerState,
    granted: Vec<Topic>,
    /// The panes of the last screen that open a mode.
    doors: Vec<Door>,
    /// How many bars the daemon was asked for, while the screen has them.
    bars: Option<u16>,
    /// The frames of the monitor that were asked for.
    monitoring: Vec<Topic>,
    /// The terminal draws pictures, so the cover is asked for as large as it comes.
    pub has_pictures: bool,
    /// How many times a cell is as tall as it is wide.
    pub cell: f64,
    /// The last large cover, with a number that no other has.
    large_cover: Option<(u64, Cover)>,
    revs: BTreeMap<Topic, u64>,
    last_id: i64,
    asked: HashMap<i64, Asked>,
    requests: Vec<String>,
    /// Why there is no daemon, as the echo said it.
    outage: Option<String>,
    pub quit: bool,
}

impl App {
    /// `home` is what `~` is in a path.
    pub fn new(keymap: Keymap, home: Option<String>) -> Self {
        let mut shell = Shell::default();
        shell.library.home = home;
        Self {
            shell,
            preview: None,
            glyphs: Glyphs::default(),
            values: BTreeMap::new(),
            keymap,
            pending: String::new(),
            commands: commands().to_vec(),
            line: None,
            filtering: None,
            for_branch: None,
            after_branch: None,
            browse: Browse::default(),
            history: History::default(),
            purpose: Purpose::Read,
            player: PlayerState::default(),
            granted: Vec::new(),
            doors: Vec::new(),
            bars: None,
            monitoring: Vec::new(),
            has_pictures: false,
            cell: CELL,
            large_cover: None,
            revs: BTreeMap::new(),
            last_id: 0,
            asked: HashMap::new(),
            requests: Vec::new(),
            outage: None,
            quit: false,
        }
    }

    /// Whether there is what to show: the daemon has said how it is, or that it isn't.
    pub fn is_ready(&self) -> bool {
        self.shell.player.is_some() || self.shell.modeline.connection == Connection::Down
    }

    pub fn theme(&self) -> &'static Theme {
        self.shell.looks.theme
    }

    /// The screen at this instant, in Unix milliseconds.
    pub fn screen(&mut self, width: u16, height: u16, now_ms: u64) -> Screen {
        self.shell.position_ms = self.position(now_ms);
        self.shell.now_ms = now_ms;
        let filter = self.filtering.as_ref().map(|line| Typing {
            filter: true,
            ..line.typing()
        });
        self.shell.typing = self.line.as_ref().map(CommandLine::typing).or(filter);
        self.shell.modeline.typing = self.line.is_some();
        let look = look(self.glyphs, self.cell);
        self.follow_monitor(now_ms);
        self.shell.lyrics.at(now_ms);
        let screen = self.shell.draw(width.into(), height.into(), &look);
        self.follow_bars(screen.bars);
        self.shell.lyrics.set_bottom(screen.lyrics_bottom);
        self.doors.clone_from(&screen.doors);
        screen
    }

    /// The frames of the monitor are only asked for while they are seen: some of them are in the
    /// home, and all of them in its own mode.
    fn follow_monitor(&mut self, now_ms: u64) {
        if self.shell.modeline.connection != Connection::Connected {
            return;
        }
        let seen: &[Topic] = match self.shell.modeline.mode {
            Mode::Monitor => &[Topic::Levels, Topic::Monitor],
            Mode::Home => &[Topic::Monitor],
            _ => &[],
        };
        let seen = seen.iter().filter(|topic| self.granted.contains(topic));
        let seen: Vec<_> = seen.copied().collect();
        let only = |these: &[Topic], others: &[Topic]| -> Vec<Topic> {
            let only = these.iter().filter(|topic| !others.contains(topic));
            only.copied().collect()
        };
        let come = only(&seen, &self.monitoring);
        let gone = only(&self.monitoring, &seen);
        self.monitoring = seen;
        for topic in &come {
            self.shell.monitor.enter(*topic == Topic::Levels, now_ms);
        }
        for topic in &gone {
            self.shell.monitor.leave(*topic == Topic::Levels, now_ms);
        }
        if !come.is_empty() {
            let params = SubscribeParams {
                topics: come,
                viz: None,
            };
            self.ask::<Subscribe>(Asked::Subscribe, &params);
        }
        if !gone.is_empty() {
            let params = TopicsParams { topics: gone };
            self.ask::<Unsubscribe>(Asked::Unsubscribe, &params);
        }
    }

    /// Asks for as many bars as the screen has, and for none when it has none.
    fn follow_bars(&mut self, bars: Option<usize>) {
        let bars = bars.and_then(|bars| u16::try_from(bars).ok());
        let is_connected = self.shell.modeline.connection == Connection::Connected;
        if bars == self.bars || !is_connected || !self.granted.contains(&Topic::Viz) {
            return;
        }
        self.bars = bars;
        let topics = vec![Topic::Viz];
        if let Some(bars) = bars {
            // The config has the last word on how many come.
            let viz = Some(VizOptions {
                bars,
                fps: MAX_VIZ_FPS,
            });
            self.ask::<Subscribe>(Asked::Subscribe, &SubscribeParams { topics, viz });
        } else {
            self.shell.bars.clear();
            self.ask::<Unsubscribe>(Asked::Unsubscribe, &TopicsParams { topics });
        }
    }

    fn position(&self, now_ms: u64) -> u64 {
        let player = &self.player;
        let since = if player.playing {
            now_ms.saturating_sub(player.at_ms)
        } else {
            0
        };
        let end = player.item.as_ref().and_then(|item| item.duration_ms);
        (player.position_ms + since).min(end.unwrap_or(u64::MAX))
    }

    /// How long until the screen changes by itself: when the clock of the track does, or the
    /// lyrics.
    pub fn next_change_ms(&self, now_ms: u64) -> Option<u64> {
        let mode = self.shell.modeline.mode;
        let shown = matches!(mode, Mode::Home | Mode::Player | Mode::Lyrics);
        if !shown || self.shell.player.is_none() {
            return None;
        }
        let (playing, position) = (self.player.playing, self.position(now_ms));
        let clock = playing.then(|| 1000 - position % 1000);
        let lyrics = &self.shell.lyrics;
        let lyrics = match mode {
            Mode::Lyrics => lyrics.next_change_ms(playing, position, now_ms),
            Mode::Home if playing => {
                let state = lyrics.state();
                let next = lyrics.style.until_next_ms(state, position);
                state.until_next_ms(position).into_iter().chain(next).min()
            }
            _ => None,
        };
        clock.into_iter().chain(lyrics).min()
    }

    /// The lines to send to the daemon, in order.
    pub fn take_requests(&mut self) -> Vec<String> {
        std::mem::take(&mut self.requests)
    }

    #[cfg(test)]
    pub fn has_picker(&self) -> bool {
        self.shell.picker.is_some()
    }

    pub fn warn(&mut self, text: impl Into<String>) {
        self.echo(text, Level::Warn);
    }

    fn echo(&mut self, text: impl Into<String>, level: Level) {
        let text = text.into();
        self.shell.echo = Some(Echo { text, level });
    }

    // The daemon.

    pub fn connected(&mut self, granted: &Capabilities) {
        self.forget();
        self.shell.modeline.connection = Connection::Connected;
        // It is no longer true.
        let outage = self.outage.take();
        let stale = |echo: &Echo| echo.text == NO_DAEMON || Some(&echo.text) == outage.as_ref();
        if self.shell.echo.as_ref().is_some_and(stale) {
            self.shell.echo = None;
        }
        let topics = TOPICS.into_iter();
        let topics: Vec<_> = topics.filter(|t| granted.topics.contains(t)).collect();
        self.granted.clone_from(&granted.topics);
        self.ask::<CommandList>(Asked::Commands, &Empty {});
        let params = SubscribeParams {
            topics: topics.clone(),
            viz: None,
        };
        self.ask::<Subscribe>(Asked::Subscribe, &params);
        // Apart, and the last: the daemon may have to read the whole history.
        let (slow, topics) = topics.into_iter().partition(|topic| *topic == Topic::Stats);
        self.ask_state(topics);
        self.refresh();
        if !Vec::is_empty(&slow) {
            self.ask_state(slow);
        }
    }

    pub fn lost(&mut self) {
        self.forget();
        self.shell.modeline.connection = Connection::Reconnecting;
    }

    /// Could not connect. The reason is said once, and not at every try.
    pub fn down(&mut self, reason: String) {
        if self.shell.modeline.connection != Connection::Down {
            self.shell.modeline.connection = Connection::Down;
            self.outage = Some(reason.clone());
            self.echo(reason, Level::Error);
        }
    }

    /// What was known of a daemon that is gone. The last echo stays.
    fn forget(&mut self) {
        self.asked.clear();
        self.requests.clear();
        self.revs.clear();
        self.bars = None;
        self.monitoring.clear();
        self.shell.bars.clear();
        self.shell.monitor = Monitor::default();
        let style = self.shell.lyrics.style;
        self.shell.lyrics = Lyrics::default();
        self.shell.lyrics.style = style;
        self.shell.stats.forget();
        self.forget_browse();
        self.player = PlayerState::default();
        let shell = &mut self.shell;
        shell.player = None;
        shell.recent.clear();
        shell.modeline.job = None;
        shell.modeline.playing = None;
        shell.modeline.playlist = None;
        if self.shell.picker.is_none() {
            self.show(None);
        }
    }

    fn ask<M: Method>(&mut self, asked: Asked, params: &M::Params) -> i64 {
        self.last_id += 1;
        self.asked.insert(self.last_id, asked);
        let request = Request::new::<M>(Id::Number(self.last_id), params);
        self.requests.push(Message::Request(request).to_line());
        self.last_id
    }

    /// For what the user asked. Without a daemon, says so.
    fn ask_or_say<M: Method>(&mut self, asked: Asked, params: &M::Params) {
        if self.shell.modeline.connection == Connection::Connected {
            self.ask::<M>(asked, params);
        } else {
            self.echo(NO_DAEMON, Level::Error);
        }
    }

    fn is_waiting(&self, asked: &Asked) -> bool {
        self.asked.values().any(|other| other == asked)
    }

    fn ask_state(&mut self, topics: Vec<Topic>) {
        self.ask::<StateGet>(Asked::State, &TopicsParams { topics });
    }

    pub fn message(&mut self, message: Message) {
        match message {
            Message::Notification(notification) => {
                // A topic of a newer daemon is not for this version.
                if let Ok(event) = Event::from_notification(notification) {
                    self.event(event);
                }
            }
            Message::Response(response) => {
                if let Some(Id::Number(id)) = response.id
                    && let Some(asked) = self.asked.remove(&id)
                {
                    self.answer(id, asked, response);
                }
            }
            Message::Request(_) => {}
        }
        self.follow();
    }

    fn event(&mut self, event: Event) {
        // A lost frame is not asked for again, and one may still come after the last.
        match event {
            Event::Viz(frame) if self.bars.is_some() => self.shell.bars = frame.state.bars,
            Event::Levels(frame) if self.monitoring.contains(&Topic::Levels) => {
                self.shell.monitor.levels(frame.state)
            }
            Event::Monitor(frame) if self.monitoring.contains(&Topic::Monitor) => {
                self.shell.monitor.frame(frame.state)
            }
            event => self.state_event(event),
        }
    }

    /// The new state of a topic, which has a revision.
    fn state_event(&mut self, event: Event) {
        let topic = event.topic();
        let rev = match &event {
            Event::Player(new) => new.rev,
            Event::Queue(new) => new.rev,
            Event::Playlist(new) => new.rev,
            Event::Library(new) => new.rev,
            Event::Jobs(new) => new.rev,
            Event::History(new) => new.rev,
            Event::Stats(new) => new.rev,
            Event::Lyrics(new) => new.rev,
            Event::Config(new) => new.rev,
            Event::Echo(new) => new.rev,
            _ => return,
        };
        let known = self.revs.get(&topic).copied();
        if known.is_some_and(|known| rev <= known) {
            return;
        }
        self.revs.insert(topic, rev);
        // Some were lost: this one has the state of its topic, but the next may not come.
        if known.is_some_and(|known| rev > known + 1) {
            self.ask_state(vec![topic]);
        }
        match event {
            Event::Player(new) => self.set_player(new.state),
            Event::Queue(new) => self.shell.playlists.set_queue(new.state),
            Event::Playlist(new) => {
                self.set_playlist(new.state);
                match self.shell.modeline.mode {
                    Mode::Playlist => self.refresh(),
                    Mode::Home => self.ask_playlists(),
                    _ => {}
                }
            }
            Event::Library(_) => self.library_changed(),
            Event::History(_) => self.history_changed(),
            Event::Stats(new) => self.shell.stats.set(new.state),
            Event::Lyrics(new) => self.shell.lyrics.set(new.state),
            Event::Jobs(new) => self.set_jobs(new.state),
            Event::Config(new) => self.set_config(new.state),
            Event::Echo(new) => self.shell.echo = Some(new.state),
            _ => {}
        }
    }

    fn is_current(&self, id: &str) -> bool {
        let item = self.player.item.as_ref();
        item.and_then(|item| item.recording_id.as_deref()) == Some(id)
    }

    /// What is made of characters has a small one, also where the picture itself is drawn.
    fn set_cover(&mut self, id: String, cover: Option<Cover>) {
        let picture = cover.as_ref().and_then(Picture::read);
        let side = cover::SIDE as usize;
        let picture = picture.map(|picture| match picture.side() {
            large if large > side => picture.scaled(side),
            _ => picture,
        });
        self.shell.details.cover = picture.map(|picture| (id, picture));
        let known = self.large_cover.as_ref().map(|(_, cover)| cover);
        if self.has_pictures && cover.is_some() && known != cover.as_ref() {
            let number = self.large_cover.take().map_or(0, |(number, _)| number + 1);
            self.large_cover = cover.map(|cover| (number, cover));
        }
    }

    /// The cover that the screen has, with its number.
    pub fn large_cover(&self) -> Option<(u64, &Cover)> {
        let cover = self.large_cover.as_ref();
        cover.map(|(number, cover)| (*number, cover))
    }

    fn library_changed(&mut self) {
        self.forget_current();
        if self.shell.modeline.mode == Mode::Library {
            self.refresh();
        }
    }

    fn answer(&mut self, id: i64, asked: Asked, response: Response) {
        match asked {
            Asked::Commands => {
                if let Ok(list) = response.result::<CommandList>() {
                    self.commands = list.commands;
                }
            }
            Asked::Subscribe => {
                if let Err(error) = response.result::<Subscribe>() {
                    self.echo(error.message, Level::Error);
                }
            }
            Asked::Unsubscribe => {}
            Asked::State => {
                if let Ok(state) = response.result::<StateGet>() {
                    self.set_state(state);
                }
            }
            Asked::Recent => {
                if let Ok(recent) = response.result::<HistoryRecent>() {
                    self.shell.recent = recent.tracks;
                }
                if std::mem::take(&mut self.browse.recent_again) {
                    self.ask_recent();
                }
            }
            Asked::Folders => self.answer_folders(response),
            Asked::List(level) => self.answer_list(level, id, response),
            Asked::Found(query) => self.answer_found(&query, response),
            // The answer about a track that is over says nothing of the one that plays now.
            Asked::Current(id) | Asked::CurrentPlays(id) | Asked::CurrentCover(id)
                if !self.is_current(&id) => {}
            Asked::Current(_) => {
                self.shell.details.track = response.result::<LibraryTrack>().ok();
            }
            Asked::CurrentPlays(id) => {
                let plays = response.result::<HistoryTrack>().ok();
                self.shell.details.plays = plays.map(|plays| (id, plays));
            }
            Asked::CurrentCover(id) => {
                let answer = response.result::<LibraryCover>().ok();
                let cover = answer.and_then(|answer| answer.cover);
                self.set_cover(id, cover);
            }
            Asked::File(id) => {
                let file = response.result::<LibraryFile>().ok();
                self.shell.monitor.file = file.map(|file| (id, file));
            }
            Asked::Plays(id) => {
                let plays = response.result::<HistoryTrack>().ok();
                self.shell.library.plays = plays.map(|plays| (id, plays));
            }
            Asked::Ids(then) => self.answer_ids(then, response),
            Asked::FoldersOf(place) => self.answer_folders_of(place, response),
            Asked::IsIn(place, folders) => self.answer_is_in(place, folders, response),
            Asked::Playlists => {
                if let Ok(list) = response.result::<PlaylistList>() {
                    self.shell.playlists.playlists.set(list.playlists);
                    self.reach();
                }
            }
            Asked::Commits => {
                if let Ok(log) = response.result::<PlaylistLog>() {
                    self.shell.playlists.commits.set(log.commits);
                    self.reach();
                }
            }
            Asked::Shown(target) => self.answer_shown(target, response),
            Asked::AddTo(chosen) => self.show_playlists_for(chosen, response),
            Asked::Missing { at, open, after } => {
                self.show_missing(at.as_deref(), open, after, response);
            }
            Asked::Candidates(missing) => self.show_candidates(missing, response),
            Asked::Import(path) => self.show_import(path, response),
            Asked::Run
            | Asked::Option
            | Asked::Risky(_)
            | Asked::SaveBefore(_)
            | Asked::Diff(_)
            | Asked::Log
            | Asked::Relink => self.answer_run(asked, response),
        }
    }

    fn answer_run(&mut self, asked: Asked, response: Response) {
        if asked == Asked::Option && self.shell.picker.is_none() {
            // Saved, it is the current one. Refused, it is over.
            self.show(None);
        }
        match response.result::<CommandRun>() {
            Ok(done) => {
                self.shell.echo = Some(done.echo);
                let output = done.output.unwrap_or_default();
                match asked {
                    Asked::Log => self.show_playlists(None),
                    Asked::Diff(target) => {
                        if let Ok(diff) = serde_json::from_value::<Diff>(output) {
                            self.show_playlists(Some((target, diff)));
                        }
                    }
                    Asked::Relink => self.ask_missing(None, false, true),
                    // Not forced: if the queue changed since, it asks again.
                    Asked::SaveBefore(call) => self.call(call, false),
                    _ => {
                        if let Ok(list) = serde_json::from_value::<Folders>(output) {
                            self.show_folders(&list);
                        }
                    }
                }
            }
            Err(error) => {
                if asked == Asked::Relink {
                    self.close_picker();
                }
                let confirm = ishell_proto::jsonrpc::ErrorCode::CONFIRMATION_REQUIRED;
                let level = if error.code == confirm {
                    Level::Warn
                } else {
                    Level::Error
                };
                self.echo(error.message.clone(), level);
                if let Asked::Risky(call) = asked
                    && error.message.starts_with("E37")
                    && self.shell.picker.is_none()
                    && self.line.is_none()
                {
                    self.ask_to_save(call, error.message);
                }
            }
        }
    }

    fn set_state(&mut self, state: StateGetResult) {
        let is_first = !self.revs.contains_key(&Topic::Library);
        let mut newer = |topic, rev: u64| {
            let known = self.revs.entry(topic).or_insert(0);
            let newer = rev >= *known;
            *known = rev.max(*known);
            newer
        };
        let player = state.player.filter(|new| newer(Topic::Player, new.rev));
        let queue = state.queue.filter(|new| newer(Topic::Queue, new.rev));
        let history = state.history.filter(|new| newer(Topic::History, new.rev));
        let stats = state.stats.filter(|new| newer(Topic::Stats, new.rev));
        let lyrics = state.lyrics.filter(|new| newer(Topic::Lyrics, new.rev));
        let playlist = state.playlist.filter(|new| newer(Topic::Playlist, new.rev));
        let jobs = state.jobs.filter(|new| newer(Topic::Jobs, new.rev));
        let config = state.config.filter(|new| newer(Topic::Config, new.rev));
        let echo = state.echo.filter(|new| newer(Topic::Echo, new.rev));
        let library = state.library.filter(|new| newer(Topic::Library, new.rev));
        if let Some(new) = player {
            self.set_player(new.state);
        }
        if let Some(new) = queue {
            self.shell.playlists.set_queue(new.state);
        }
        if history.is_some() {
            self.history_changed();
        }
        if let Some(new) = stats {
            self.shell.stats.set(new.state);
        }
        if let Some(new) = lyrics {
            self.shell.lyrics.set(new.state);
        }
        if let Some(new) = playlist {
            self.set_playlist(new.state);
        }
        if let Some(new) = jobs {
            self.set_jobs(new.state);
        }
        if let Some(new) = config {
            let warning = new.state.warning.clone();
            self.set_config(new.state);
            if let Some(warning) = warning {
                self.warn_of_config(&warning);
            }
        }
        // Whatever is there is newer: it was said by this interface.
        if let Some(new) = echo
            && self.shell.echo.is_none()
        {
            self.shell.echo = Some(new.state);
        }
        // What was already asked for is of the first one.
        if library.is_some() && !is_first {
            self.library_changed();
        }
    }

    /// On opening, before the last thing that the daemon said. The keymap may have something
    /// wrong too, and one doesn't hide the other.
    fn warn_of_config(&mut self, warning: &str) {
        let said = self.shell.echo.as_ref().map(|echo| echo.text.clone());
        match said {
            None => self.warn(warning),
            Some(said) if said.starts_with("keymap.toml") && !said.contains(warning) => {
                self.warn(format!("{said} · {warning}"));
            }
            Some(_) => {}
        }
    }

    fn set_player(&mut self, player: PlayerState) {
        self.shell.modeline.playing = player.item.is_some().then_some(player.playing);
        self.shell.player = Some(player.clone());
        self.player = player;
    }

    fn set_playlist(&mut self, playlist: PlaylistState) {
        self.shell.playlists.set_state(playlist.clone());
        // A queue that is of no playlist. If nobody changed it, it has nothing to say.
        let name = match playlist.checked_out {
            Some(head) => Some(head.name),
            None => playlist.dirty.then(|| "fila solta".to_owned()),
        };
        let dirty = playlist.dirty;
        self.shell.modeline.playlist = name.map(|name| Playlist { name, dirty });
    }

    fn set_jobs(&mut self, jobs: JobsState) {
        let running = |kind: &str| {
            let mut jobs = jobs.jobs.iter();
            jobs.find(|job| job.kind == kind && job.state == JobState::Run)
        };
        let job = running("scan").or_else(|| running("audio hash"));
        self.shell.modeline.job = job.map(|job| (job.kind.clone(), job.percent));
        self.shell.monitor.jobs = jobs;
    }

    fn set_config(&mut self, config: ConfigState) {
        self.values.clone_from(&config.values);
        self.shell.config.set(config);
        self.apply_config();
    }

    /// Shows a value before it is saved, or stops doing it.
    fn show(&mut self, preview: Option<(String, String)>) {
        if self.preview != preview {
            self.preview = preview;
            self.apply_config();
        }
    }

    /// What the values change on the screen.
    fn apply_config(&mut self) {
        let mut values = self.values.clone();
        values.extend(self.preview.clone());
        let value = |key: &str| values.get(key).map(String::as_str);
        // A theme of a newer daemon is the default here.
        let theme = value("theme").and_then(Theme::named);
        self.glyphs = value("glyphs").map_or(Glyphs::default(), Glyphs::named);
        let wallpaper = |key| value(key).map_or(Wallpaper::None, |name| Wallpaper::of(key, name));
        self.shell.looks = Looks {
            theme: theme.unwrap_or(&Theme::all()[0]),
            viz: value("viz").map_or(Style::default(), Style::named),
            wallpaper: wallpaper("wallpaper"),
            player_wallpaper: wallpaper("player_wallpaper"),
            player_cava: value("player_cava") == Some("on"),
        };
        self.shell.lyrics.style =
            value("lyrics_style").map_or(LyricsStyle::default(), LyricsStyle::named);
        self.shell.stats.is_off = value("history") == Some("off");
        let nick = value("nick").filter(|nick| !nick.is_empty());
        self.shell.modeline.nick = nick.map(str::to_owned);
    }

    // The keyboard.

    pub fn paste(&mut self, text: &str) {
        // A line break must not run anything.
        let text: String = text
            .trim_end_matches(['\r', '\n'])
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        if self.shell.picker.is_some() {
            self.filter(|picker| picker.insert(&text));
        } else if let Some(line) = &mut self.line {
            line.insert(&text);
        } else if let Some(line) = &mut self.filtering {
            line.insert(&text);
            let filter = line.text().to_owned();
            self.set_filter(&filter);
        }
        self.follow();
    }

    pub fn key(&mut self, key: KeyEvent) {
        if self.shell.picker.is_some() {
            self.key_in_picker(key);
        } else if self.line.is_some() {
            self.key_in_line(key);
        } else if self.filtering.is_some() {
            self.key_in_filter(key);
        } else {
            self.key_in_mode(key);
        }
        self.follow();
    }

    /// Whether a click does something, now. Where it doesn't, the mouse is of the terminal, which
    /// selects text with it.
    pub fn takes_clicks(&self) -> bool {
        self.shell.modeline.mode == Mode::Home && self.shell.picker.is_none() && self.line.is_none()
    }

    /// A click on a pane of the home opens its mode.
    pub fn click(&mut self, x: u16, y: u16) {
        if !self.takes_clicks() {
            return;
        }
        let mut doors = self.doors.iter();
        if let Some(door) = doors.find(|door| door.area.has(x.into(), y.into())) {
            self.go_through(door.block);
            self.follow();
        }
    }

    /// The pane stays the one of Enter, for who comes back.
    fn go_through(&mut self, block: Block) {
        self.pending.clear();
        self.shell.focus = Some(block);
        self.run(block.mode().key());
    }

    fn key_in_mode(&mut self, key: KeyEvent) {
        let Some(name) = keymap::name(key) else {
            return;
        };
        let before = std::mem::take(&mut self.pending);
        if key.code == KeyCode::Esc && !before.is_empty() {
            return;
        }
        let keys = if before.is_empty() {
            name.clone()
        } else {
            format!("{before} {name}")
        };
        let mode = self.shell.modeline.mode;
        let mut found = self.keymap.find(mode, &keys);
        if found == Found::Nothing && !before.is_empty() {
            // It was not a sequence: the key alone.
            found = self.keymap.find(mode, &name);
            if found == Found::More {
                self.pending = name;
                return;
            }
        }
        match found {
            Found::Action(action) => self.act(action),
            Found::More => self.pending = keys,
            Found::Nothing => {}
        }
    }

    fn act(&mut self, action: Action) {
        let mode = self.shell.modeline.mode;
        match action {
            Action::Run(line) => self.run(&line),
            Action::Command => self.line = Some(CommandLine::default()),
            Action::NextMode => self.run(mode.step(1).key()),
            Action::PreviousMode => self.run(mode.step(-1).key()),
            Action::Quit => self.quit = true,
            Action::Move(to) => self.go(to),
            Action::Open => self.open(),
            Action::Filter => self.start_filter(),
            Action::AddTo => self.choose_playlist(),
        }
    }

    fn key_in_filter(&mut self, key: KeyEvent) {
        let Some(line) = &mut self.filtering else {
            return;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Enter => {
                self.filtering = None;
                return;
            }
            KeyCode::Down => return self.go(Move::Down),
            KeyCode::Up => return self.go(Move::Up),
            KeyCode::PageDown => return self.go(Move::PageDown),
            KeyCode::PageUp => return self.go(Move::PageUp),
            KeyCode::Tab => return self.go(Move::NextPane),
            KeyCode::BackTab => return self.go(Move::PreviousPane),
            KeyCode::Esc => {
                self.filtering = None;
                return self.set_filter("");
            }
            KeyCode::Char('c') if ctrl => {
                self.filtering = None;
                return self.set_filter("");
            }
            KeyCode::Backspace if line.text().is_empty() => {
                self.filtering = None;
                return;
            }
            _ => edit(line, key),
        }
        let filter = line.text().to_owned();
        self.set_filter(&filter);
    }

    fn key_in_line(&mut self, key: KeyEvent) {
        let Some(line) = &mut self.line else {
            return;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.close_line(),
            KeyCode::Char('c') if ctrl => self.close_line(),
            KeyCode::Enter => {
                let text = line.text().trim().to_owned();
                self.line = None;
                let chosen = self.for_branch.take();
                let after = self.after_branch.take();
                if !text.is_empty() {
                    self.history.add(&text);
                    // Another command may have been typed over it.
                    let is_branch = text.starts_with("branch ");
                    match (chosen, after) {
                        (Some(chosen), _) if is_branch => self.branch_with(chosen, text),
                        (_, Some(call)) if is_branch => self.save_before(&text, call),
                        _ => self.run(&text),
                    }
                }
            }
            KeyCode::Tab => line.complete(&self.commands, false),
            KeyCode::BackTab => line.complete(&self.commands, true),
            KeyCode::Up => line.older(&self.history),
            KeyCode::Down => line.newer(&self.history),
            // As in vim, deleting what is not there closes it.
            KeyCode::Backspace if line.text().is_empty() => self.close_line(),
            _ => edit(line, key),
        }
    }

    fn close_line(&mut self) {
        self.line = None;
        self.for_branch = None;
        self.after_branch = None;
    }

    fn key_in_picker(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let step = match key.code {
            KeyCode::Esc => {
                // One step back, to the list of what is missing.
                if let Purpose::Candidates(missing, _) = &self.purpose
                    && self.shell.modeline.connection == Connection::Connected
                {
                    let at = Some(missing.identity_id.clone());
                    return self.ask_missing(at, false, true);
                }
                return self.close_picker();
            }
            KeyCode::Char('c') if ctrl => return self.close_picker(),
            KeyCode::Enter => return self.choose(),
            KeyCode::Down | KeyCode::Tab => 1,
            KeyCode::Up | KeyCode::BackTab => -1,
            KeyCode::Char('n') if ctrl => 1,
            KeyCode::Char('p') if ctrl => -1,
            KeyCode::PageDown => PAGE,
            KeyCode::PageUp => -PAGE,
            KeyCode::End => isize::MAX,
            KeyCode::Home => isize::MIN,
            KeyCode::Backspace => return self.filter(Picker::backspace),
            KeyCode::Char('u') if ctrl => return self.filter(Picker::clear),
            KeyCode::Char(c) if is_text(key) => {
                return self.filter(|picker| picker.insert(c.encode_utf8(&mut [0; 4])));
            }
            _ => return,
        };
        self.filter(|picker| picker.step(step));
    }

    /// Changes the picker. An option is shown as soon as it is selected.
    fn filter(&mut self, change: impl FnOnce(&mut Picker)) {
        let Some(picker) = &mut self.shell.picker else {
            return;
        };
        change(picker);
        if self.purpose == Purpose::Option
            && let Some(entry) = picker.selected()
        {
            let preview = previewed(entry);
            self.show(preview);
        }
    }

    fn close_picker(&mut self) {
        self.shell.picker = None;
        self.show(None);
    }

    fn choose(&mut self) {
        let picker = self.shell.picker.as_ref();
        let Some((entry, at)) = picker.and_then(|p| Some((p.selected()?.clone(), p.at()?))) else {
            return;
        };
        let command = entry.command.trim_start_matches(':');
        // These stay open until the next step comes.
        match &self.purpose {
            Purpose::Missing(missing) => return self.ask_candidates(missing[at].clone()),
            Purpose::Candidates(missing, candidates) => {
                let (missing, candidate) = (missing.clone(), candidates[at].clone());
                return self.relink_to(missing, &candidate);
            }
            _ => {}
        }
        self.shell.picker = None;
        match std::mem::replace(&mut self.purpose, Purpose::Read) {
            Purpose::Write => self.line = Some(CommandLine::new(command)),
            Purpose::Option => {
                self.show(previewed(&entry));
                self.run(command);
                if !self.is_waiting(&Asked::Option) {
                    self.show(None);
                }
            }
            Purpose::Confirm(call) => {
                if !command.is_empty() {
                    self.say(command);
                    self.call(call, true);
                }
            }
            Purpose::Unsaved(call, ways) => self.settle_unsaved(call, ways[at], command),
            Purpose::AddTo(chosen, mut thens) => {
                self.add_to(chosen, thens.swap_remove(at), command);
            }
            Purpose::Read | Purpose::Missing(_) | Purpose::Candidates(..) => {}
        }
    }

    // The commands.

    /// Shows a command as it is sent.
    fn say(&mut self, line: &str) {
        self.echo(format!(": {line}"), Level::Info);
    }

    /// Sends a call with everything it needs: what was typed was not enough.
    fn call(&mut self, call: Call, confirm: bool) {
        let params = CommandRunParams::new(&call, confirm);
        self.ask_or_say::<CommandRun>(purpose_of(&call), &params);
    }

    /// Runs a line, typed or of a key, without the `:`. The echo shows it at once, and then
    /// what the daemon answers. Going to a mode has no echo: the tabs show it.
    fn run(&mut self, line: &str) {
        let route = route(line);
        let is_mode = matches!(
            route,
            Ok(Route::Interface(
                Command::SwitchMode(_)
                    | Command::Stats {
                        period: None,
                        top: None,
                    }
                    | Command::Monitor
                    | Command::Quit
            ))
        );
        if is_mode {
            self.shell.echo = None;
        } else {
            self.say(line);
        }
        match route {
            Err(error) => self.echo(error.to_string(), Level::Error),
            Ok(Route::NotOnDesktop) => self.warn("não se aplica no desktop"),
            Ok(Route::Selection(command)) => self.run_on_selection(line, command),
            Ok(Route::Daemon { call, forced }) => match call {
                // `:set theme` chooses, and `:set theme?` shows.
                Call::Set(SetArgs { key, value: None })
                    if !options(&key).is_empty() && !line.ends_with('?') =>
                {
                    self.show_options(&key);
                }
                Call::Import(PathArgs { path }) if !forced => {
                    self.say(line);
                    let params = PreviewParams { path: path.clone() };
                    self.ask_or_say::<ImportPreview>(Asked::Import(path), &params);
                }
                Call::ClearHistory(_) | Call::ResetConfig(_) if !has_bang(line) => {
                    self.confirm(line, call);
                }
                call => self.send(line, &call, forced),
            },
            Ok(Route::Interface(command)) => match command {
                Command::SwitchMode(number) => self.switch(number),
                Command::Stats { period, top } => {
                    self.shell.stats.show(period, top);
                    self.enter(Mode::Stats);
                }
                Command::Monitor => {
                    self.enter(Mode::Monitor);
                    // By its name it is a question, and this is the answer.
                    if let Some(summary) = self.shell.monitor.summary() {
                        self.say(&summary);
                    }
                }
                Command::Quit if self.shell.modeline.mode == Mode::Home => self.quit = true,
                Command::Quit => self.enter(Mode::Home),
                Command::Help => self.show_help(),
                Command::OpenOptionPicker(key) => self.show_options(&key),
                Command::VizFullScreen => {
                    self.warn(format!("{line}: ainda não disponível nesta versão"));
                }
                // They lack the path.
                Command::AddRoot { .. } | Command::Import { .. } => {
                    self.line = Some(CommandLine::new(format!("{line} ")));
                }
                Command::About => {
                    self.enter(Mode::Config);
                    self.shell.config.step(isize::MAX);
                }
                // Every other command of the interface is above, and this is only for the compiler.
                _ => {}
            },
        }
    }

    fn send(&mut self, line: &str, call: &Call, forced: bool) {
        // As in vim, any command may have a `!`. This is where it becomes a confirmation.
        let params = CommandRunParams {
            line: Some(line.to_owned()),
            confirm: forced || has_bang(line),
            ..CommandRunParams::default()
        };
        self.ask_or_say::<CommandRun>(purpose_of(call), &params);
    }

    fn switch(&mut self, number: i32) {
        let key = if number == CONFIG_MODE {
            "c".to_owned()
        } else {
            number.to_string()
        };
        // The numbers without a mode were already refused.
        if let Some(mode) = Mode::ALL.into_iter().find(|mode| mode.key() == key) {
            self.enter(mode);
        }
    }

    fn open_picker(&mut self, picker: Picker, purpose: Purpose) {
        self.shell.picker = Some(picker);
        self.purpose = purpose;
    }

    fn show_help(&mut self) {
        let commands = self.commands.iter().filter(|spec| spec.available);
        let entries = commands.map(|spec| Entry {
            label: format!(":{}", spec.name),
            detail: spec.description.clone(),
            command: format!(":{}", spec.example),
            ..Entry::default()
        });
        self.open_picker(Picker::new("help", entries.collect()), Purpose::Write);
    }

    /// The values of a key of the config, to choose one.
    fn show_options(&mut self, key: &str) {
        let current = self.values.get(key).map(String::as_str);
        let mut options = options(key).to_vec();
        // A number that isn't round.
        let other = current.filter(|current| !options.contains(current) && key == "viz_fps");
        options.extend(other);
        let viz = self.shell.looks.viz;
        let entries = options.into_iter().map(|option| Entry {
            label: option.to_owned(),
            command: format!(":set {key}={option}"),
            current: Some(option) == current,
            sample: Theme::named(option).filter(|_| key == "theme"),
            preview: Preview::of(key, option, viz),
            ..Entry::default()
        });
        let mut picker = Picker::new(key, entries.collect());
        if key != "theme" {
            picker = picker.short();
        }
        self.open_picker(picker, Purpose::Option);
    }

    /// Asks before what can't be taken back.
    fn confirm(&mut self, line: &str, call: Call) {
        let (does, note) = match call {
            Call::ClearHistory(_) => ("apagar", "playlists, biblioteca e config não são apagados"),
            _ => (
                "restaurar",
                "playlists, histórico e biblioteca não são apagados",
            ),
        };
        let command = format!(":{line}");
        self.ask_to_confirm(line, vec![note.to_owned()], does, command, call);
    }

    /// The first entry does nothing.
    fn ask_to_confirm(
        &mut self,
        title: &str,
        notes: Vec<String>,
        does: &str,
        command: String,
        call: Call,
    ) {
        let entries = vec![
            Entry {
                label: "cancelar".to_owned(),
                ..Entry::default()
            },
            Entry {
                label: does.to_owned(),
                command,
                ..Entry::default()
            },
        ];
        let mut picker = Picker::new(title, entries).short();
        let notes = notes.into_iter().map(|note| [note, String::new()]);
        picker.notes = notes.collect();
        picker.keys = ["escolher", "cancelar"];
        self.open_picker(picker, Purpose::Confirm(call));
    }

    /// What the import would do, before it does. `typed` is the path.
    fn show_import(&mut self, typed: String, response: Response) {
        let preview = match response.result::<ImportPreview>() {
            Ok(preview) => preview,
            Err(error) => {
                return self.echo(error.message, ishell_proto::event::Level::Error);
            }
        };
        let command = format!(":import! {typed}");
        let call = Call::Import(PathArgs { path: typed });
        let notes = words::about_import(&preview);
        self.ask_to_confirm("import", notes, "substituir", command, call);
    }

    fn show_folders(&mut self, list: &Folders) {
        if list.folders.is_empty() {
            return self.echo("nenhuma pasta · :library add <caminho>", Level::Info);
        }
        let entries = list.folders.iter().map(|folder| {
            let word = if folder.tracks == 1 {
                "faixa"
            } else {
                "faixas"
            };
            let away = if folder.available {
                ""
            } else {
                " · fora do ar"
            };
            Entry {
                label: format!("{}  {}", folder.number, folder.path),
                detail: format!("{} {word}{away}", folder.tracks),
                ..Entry::default()
            }
        });
        let picker = Picker::new("library ls", entries.collect());
        self.open_picker(picker, Purpose::Read);
    }
}

/// Whether the first word has a `!`.
fn has_bang(line: &str) -> bool {
    let word = line.split(' ').next();
    word.is_some_and(|word| word.ends_with('!'))
}

/// The key and the value that an entry of a picker sets.
fn previewed(entry: &Entry) -> Option<(String, String)> {
    let set = entry.command.strip_prefix(":set ")?;
    let (key, value) = set.split_once('=')?;
    Some((key.to_owned(), value.to_owned()))
}

/// What to do with the answer of a command.
fn purpose_of(call: &Call) -> Asked {
    match call {
        Call::Set(SetArgs { value: Some(_), .. }) => Asked::Option,
        Call::Checkout(CheckoutArgs { force: false, .. })
        | Call::PlayTracks(PlayTracksArgs { force: false, .. }) => Asked::Risky(call.clone()),
        Call::Diff(NameArgs { name }) => Asked::Diff(name.clone()),
        Call::Log(_) => Asked::Log,
        Call::Relink(_) => Asked::Relink,
        _ => Asked::Run,
    }
}

/// The keys of any line of text.
fn edit(line: &mut CommandLine, key: KeyEvent) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Left => line.go(Motion::Left),
        KeyCode::Right => line.go(Motion::Right),
        KeyCode::Home => line.go(Motion::Start),
        KeyCode::End => line.go(Motion::End),
        KeyCode::Backspace => line.delete(Motion::Left),
        KeyCode::Delete => line.delete(Motion::Right),
        KeyCode::Char('a') if ctrl => line.go(Motion::Start),
        KeyCode::Char('e') if ctrl => line.go(Motion::End),
        KeyCode::Char('u') if ctrl => line.delete(Motion::Start),
        KeyCode::Char('w') if ctrl => line.delete(Motion::Word),
        KeyCode::Char(c) if is_text(key) => line.insert(c.encode_utf8(&mut [0; 4])),
        _ => {}
    }
}

/// Whether the key writes something. With Ctrl or Alt it is a shortcut, but AltGr is both.
fn is_text(key: KeyEvent) -> bool {
    let shortcut = KeyModifiers::CONTROL | KeyModifiers::ALT;
    !key.modifiers.intersects(shortcut) || key.modifiers.contains(shortcut)
}
