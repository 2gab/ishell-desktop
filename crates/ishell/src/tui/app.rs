// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The state of the interface. It takes keys and news of the daemon, and answers with the
//! requests to send: no terminal, no socket and no clock in here.

use std::collections::{BTreeMap, HashMap};

use ishell_proto::command::call::{Call, SetArgs};
use ishell_proto::command::parser::{CONFIG_MODE, Command};
use ishell_proto::command::route::{Route, route};
use ishell_proto::command::spec::{CommandSpec, commands};
use ishell_proto::event::{
    Echo, Event, JobState, JobsState, Level, PlayerState, PlaylistState, Topic,
};
use ishell_proto::jsonrpc::{Id, Message, Request, Response};
use ishell_proto::library::Folders;
use ishell_proto::method::{
    Capabilities, CommandList, CommandRun, CommandRunParams, Empty, LibraryCounts, Method,
    StateGet, StateGetResult, Subscribe, SubscribeParams, TopicsParams,
};
use ishell_view::bars::{Connection, Playlist};
use ishell_view::glyphs::Glyphs;
use ishell_view::mode::Mode;
use ishell_view::picker::{Entry, Picker};
use ishell_view::screen::{Screen, Shell};
use ishell_view::theme::Theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::draw::look;
use super::keymap::{self, Action, Found, Keymap};
use super::line::{CommandLine, History, Motion};

/// What this interface follows, when the daemon has it.
const TOPICS: [Topic; 6] = [
    Topic::Player,
    Topic::Playlist,
    Topic::Library,
    Topic::Jobs,
    Topic::Config,
    Topic::Echo,
];

/// Rows that page up and page down go through, in a list.
const PAGE: isize = 10;

const NO_DAEMON: &str = "o ishelld não está rodando";

/// What a request was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Commands,
    Subscribe,
    State,
    Counts,
    Run,
    /// The theme that is being shown before it is saved.
    Theme,
}

/// What choosing an entry of the open picker does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// Writes the command, to be completed and sent.
    Write,
    Theme,
    /// Only a list to read.
    Read,
}

pub struct App {
    shell: Shell,
    theme: &'static Theme,
    /// The theme selected in the picker.
    preview: Option<&'static Theme>,
    glyphs: Glyphs,
    keymap: Keymap,
    /// The keys of a sequence that is not over.
    pending: String,
    commands: Vec<CommandSpec>,
    line: Option<CommandLine>,
    history: History,
    purpose: Purpose,
    player: PlayerState,
    granted: Vec<Topic>,
    revs: BTreeMap<Topic, u64>,
    last_id: i64,
    asked: HashMap<i64, Asked>,
    /// The counts changed while they were being asked for.
    counts_again: bool,
    requests: Vec<String>,
    /// Why there is no daemon, as the echo said it.
    outage: Option<String>,
    pub quit: bool,
}

impl App {
    pub fn new(keymap: Keymap) -> Self {
        Self {
            shell: Shell::default(),
            theme: &Theme::all()[0],
            preview: None,
            glyphs: Glyphs::default(),
            keymap,
            pending: String::new(),
            commands: commands().to_vec(),
            line: None,
            history: History::default(),
            purpose: Purpose::Read,
            player: PlayerState::default(),
            granted: Vec::new(),
            revs: BTreeMap::new(),
            last_id: 0,
            asked: HashMap::new(),
            counts_again: false,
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
        self.preview.unwrap_or(self.theme)
    }

    /// The screen at this instant, in Unix milliseconds.
    pub fn screen(&mut self, width: u16, height: u16, now_ms: u64) -> Screen {
        self.shell.position_ms = self.position(now_ms);
        self.shell.typing = self.line.as_ref().map(CommandLine::typing);
        self.shell.modeline.typing = self.line.is_some();
        self.shell
            .draw(width.into(), height.into(), &look(self.glyphs))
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

    /// How long until the screen changes by itself: when the clock of the track does.
    pub fn next_change_ms(&self, now_ms: u64) -> Option<u64> {
        let shown = self.shell.modeline.mode == Mode::Home && self.shell.player.is_some();
        (shown && self.player.playing).then(|| 1000 - self.position(now_ms) % 1000)
    }

    /// The lines to send to the daemon, in order.
    pub fn take_requests(&mut self) -> Vec<String> {
        std::mem::take(&mut self.requests)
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
        self.granted = topics.filter(|t| granted.topics.contains(t)).collect();
        self.ask::<CommandList>(Asked::Commands, &Empty {});
        let topics = self.granted.clone();
        let params = SubscribeParams { topics, viz: None };
        self.ask::<Subscribe>(Asked::Subscribe, &params);
        self.ask_state(self.granted.clone());
        self.ask_counts();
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
        self.counts_again = false;
        self.player = PlayerState::default();
        let shell = &mut self.shell;
        (shell.player, shell.counts) = (None, None);
        shell.modeline.scan = None;
        shell.modeline.playing = None;
        shell.modeline.playlist = None;
        if self.shell.picker.is_none() {
            self.preview = None;
        }
    }

    fn ask<M: Method>(&mut self, asked: Asked, params: &M::Params) {
        self.last_id += 1;
        self.asked.insert(self.last_id, asked);
        let request = Request::new::<M>(Id::Number(self.last_id), params);
        self.requests.push(Message::Request(request).to_line());
    }

    fn ask_state(&mut self, topics: Vec<Topic>) {
        self.ask::<StateGet>(Asked::State, &TopicsParams { topics });
    }

    fn ask_counts(&mut self) {
        if self.asked.values().any(|asked| *asked == Asked::Counts) {
            self.counts_again = true;
        } else {
            self.ask::<LibraryCounts>(Asked::Counts, &Empty {});
        }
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
                    self.answer(asked, response);
                }
            }
            Message::Request(_) => {}
        }
    }

    fn event(&mut self, event: Event) {
        let topic = event.topic();
        let rev = match &event {
            Event::Player(new) => new.rev,
            Event::Playlist(new) => new.rev,
            Event::Library(new) => new.rev,
            Event::Jobs(new) => new.rev,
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
            Event::Playlist(new) => self.set_playlist(new.state),
            Event::Library(_) => self.ask_counts(),
            Event::Jobs(new) => self.set_jobs(&new.state),
            Event::Config(new) => self.set_config(&new.state.values),
            Event::Echo(new) => self.shell.echo = Some(new.state),
            _ => {}
        }
    }

    fn answer(&mut self, asked: Asked, response: Response) {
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
            Asked::State => {
                if let Ok(state) = response.result::<StateGet>() {
                    self.set_state(state);
                }
            }
            Asked::Counts => {
                if let Ok(counts) = response.result::<LibraryCounts>() {
                    self.shell.counts = Some(counts);
                }
                if std::mem::take(&mut self.counts_again) {
                    self.ask_counts();
                }
            }
            Asked::Run | Asked::Theme => {
                if asked == Asked::Theme && self.shell.picker.is_none() {
                    // Saved, it is the current one. Refused, it is over.
                    self.preview = None;
                }
                match response.result::<CommandRun>() {
                    Ok(done) => {
                        self.shell.echo = Some(done.echo);
                        let list = done.output.map(serde_json::from_value::<Folders>);
                        if let Some(Ok(list)) = list {
                            self.show_folders(&list);
                        }
                    }
                    Err(error) => {
                        let confirm = ishell_proto::jsonrpc::ErrorCode::CONFIRMATION_REQUIRED;
                        let level = if error.code == confirm {
                            Level::Warn
                        } else {
                            Level::Error
                        };
                        self.echo(error.message, level);
                    }
                }
            }
        }
    }

    fn set_state(&mut self, state: StateGetResult) {
        let mut newer = |topic, rev: u64| {
            let known = self.revs.entry(topic).or_insert(0);
            let newer = rev >= *known;
            *known = rev.max(*known);
            newer
        };
        let player = state.player.filter(|new| newer(Topic::Player, new.rev));
        let playlist = state.playlist.filter(|new| newer(Topic::Playlist, new.rev));
        let jobs = state.jobs.filter(|new| newer(Topic::Jobs, new.rev));
        let config = state.config.filter(|new| newer(Topic::Config, new.rev));
        let echo = state.echo.filter(|new| newer(Topic::Echo, new.rev));
        let library = state.library.filter(|new| newer(Topic::Library, new.rev));
        if let Some(new) = player {
            self.set_player(new.state);
        }
        if let Some(new) = playlist {
            self.set_playlist(new.state);
        }
        if let Some(new) = jobs {
            self.set_jobs(&new.state);
        }
        if let Some(new) = config {
            self.set_config(&new.state.values);
        }
        // Whatever is there is newer: it was said by this interface.
        if let Some(new) = echo
            && self.shell.echo.is_none()
        {
            self.shell.echo = Some(new.state);
        }
        // The first ones were already asked for.
        if library.is_some() && self.shell.counts.is_some() {
            self.ask_counts();
        }
    }

    fn set_player(&mut self, player: PlayerState) {
        self.shell.modeline.playing = player.item.is_some().then_some(player.playing);
        self.shell.player = Some(player.clone());
        self.player = player;
    }

    fn set_playlist(&mut self, playlist: PlaylistState) {
        // A loose queue that nobody changed has nothing to say.
        let name = match playlist.checked_out {
            Some(head) => Some(head.name),
            None => playlist.dirty.then(|| "detached".to_owned()),
        };
        let dirty = playlist.dirty;
        self.shell.modeline.playlist = name.map(|name| Playlist { name, dirty });
    }

    fn set_jobs(&mut self, jobs: &JobsState) {
        let mut jobs = jobs.jobs.iter();
        let scan = jobs.find(|job| job.kind == "scan" && job.state == JobState::Run);
        self.shell.modeline.scan = scan.map(|scan| scan.percent);
    }

    fn set_config(&mut self, values: &BTreeMap<String, String>) {
        let value = |key: &str| values.get(key).map(String::as_str);
        // A theme of a newer daemon is the default here.
        let theme = value("theme").and_then(Theme::named);
        self.theme = theme.unwrap_or(&Theme::all()[0]);
        self.glyphs = value("glyphs").map_or(Glyphs::default(), Glyphs::named);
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
        }
    }

    pub fn key(&mut self, key: KeyEvent) {
        if self.shell.picker.is_some() {
            self.key_in_picker(key);
        } else if self.line.is_some() {
            self.key_in_line(key);
        } else {
            self.key_in_mode(key);
        }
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
        let mut found = self.keymap.find(&keys);
        if found == Found::Nothing && !before.is_empty() {
            // It was not a sequence: the key alone.
            found = self.keymap.find(&name);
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
        }
    }

    fn key_in_line(&mut self, key: KeyEvent) {
        let Some(line) = &mut self.line else {
            return;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.line = None,
            KeyCode::Char('c') if ctrl => self.line = None,
            KeyCode::Enter => {
                let text = line.text().trim().to_owned();
                self.line = None;
                if !text.is_empty() {
                    self.history.add(&text);
                    self.run(&text);
                }
            }
            KeyCode::Tab => line.complete(&self.commands, false),
            KeyCode::BackTab => line.complete(&self.commands, true),
            KeyCode::Up => line.older(&self.history),
            KeyCode::Down => line.newer(&self.history),
            KeyCode::Left => line.go(Motion::Left),
            KeyCode::Right => line.go(Motion::Right),
            KeyCode::Home => line.go(Motion::Start),
            KeyCode::End => line.go(Motion::End),
            // As in vim, deleting what is not there closes it.
            KeyCode::Backspace if line.text().is_empty() => self.line = None,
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

    fn key_in_picker(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let step = match key.code {
            KeyCode::Esc => return self.close_picker(),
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

    /// Changes the picker. A theme is shown as soon as it is selected.
    fn filter(&mut self, change: impl FnOnce(&mut Picker)) {
        let Some(picker) = &mut self.shell.picker else {
            return;
        };
        change(picker);
        if self.purpose == Purpose::Theme
            && let Some(entry) = picker.selected()
        {
            self.preview = entry.sample;
        }
    }

    fn close_picker(&mut self) {
        self.shell.picker = None;
        self.preview = None;
    }

    fn choose(&mut self) {
        let picker = self.shell.picker.as_ref();
        let Some(entry) = picker.and_then(Picker::selected).cloned() else {
            return;
        };
        let command = entry.command.trim_start_matches(':');
        self.shell.picker = None;
        match self.purpose {
            Purpose::Write => self.line = Some(CommandLine::new(command)),
            Purpose::Theme => {
                self.preview = entry.sample;
                self.run(command);
                if !self.asked.values().any(|asked| *asked == Asked::Theme) {
                    self.preview = None;
                }
            }
            Purpose::Read => {}
        }
    }

    // The commands.

    /// Runs a line, typed or of a key, without the `:`. The echo shows it at once, and then
    /// what the daemon answers.
    fn run(&mut self, line: &str) {
        self.echo(format!(": {line}"), Level::Info);
        let later = |what: &str, stage: &str| format!("{what}: chega no {stage}");
        match route(line) {
            Err(error) => self.echo(error.to_string(), Level::Error),
            Ok(Route::NotOnDesktop) => self.warn("não se aplica no desktop"),
            Ok(Route::Selection(_)) => self.warn(later(line, "D9")),
            Ok(Route::Daemon { call, forced }) => match call {
                // `:set theme` chooses, and `:set theme?` shows.
                Call::Set(SetArgs { key, value: None })
                    if key == "theme" && !line.ends_with('?') =>
                {
                    self.show_themes();
                }
                call => self.send(line, &call, forced),
            },
            Ok(Route::Interface(command)) => match command {
                Command::SwitchMode(number) => self.switch(number),
                Command::Stats { .. } => self.shell.modeline.mode = Mode::Stats,
                Command::Monitor => self.shell.modeline.mode = Mode::Monitor,
                Command::Quit if self.shell.modeline.mode == Mode::Home => self.quit = true,
                Command::Quit => self.shell.modeline.mode = Mode::Home,
                Command::Help => self.show_help(),
                Command::OpenOptionPicker(key) if key == "theme" => self.show_themes(),
                Command::OpenOptionPicker(_) | Command::VizFullScreen => {
                    self.warn(later(line, "D11"));
                }
                // They lack the path.
                Command::AddRoot { .. } | Command::Export { .. } | Command::Import { .. } => {
                    self.line = Some(CommandLine::new(format!("{line} ")));
                }
                _ => self.warn(later(line, "D15")),
            },
        }
    }

    fn send(&mut self, line: &str, call: &Call, forced: bool) {
        if self.shell.modeline.connection != Connection::Connected {
            return self.echo(NO_DAEMON, Level::Error);
        }
        // As in vim, any command may have a `!`. This is where it becomes a confirmation.
        let bang = line
            .split(' ')
            .next()
            .is_some_and(|word| word.ends_with('!'));
        let params = CommandRunParams {
            line: Some(line.to_owned()),
            confirm: forced || bang,
            ..CommandRunParams::default()
        };
        let asked = match call {
            Call::Set(SetArgs { key, .. }) if key == "theme" => Asked::Theme,
            _ => Asked::Run,
        };
        self.ask::<CommandRun>(asked, &params);
    }

    fn switch(&mut self, number: i32) {
        let key = if number == CONFIG_MODE {
            "c".to_owned()
        } else {
            number.to_string()
        };
        // The numbers without a mode were already refused.
        if let Some(mode) = Mode::ALL.into_iter().find(|mode| mode.key() == key) {
            self.shell.modeline.mode = mode;
        }
    }

    fn open_picker(&mut self, title: &str, purpose: Purpose, entries: Vec<Entry>) {
        self.shell.picker = Some(Picker::new(title, entries));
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
        self.open_picker("help", Purpose::Write, entries.collect());
    }

    fn show_themes(&mut self) {
        let entries = Theme::all().iter().map(|theme| Entry {
            label: theme.name.to_owned(),
            command: format!(":set theme={}", theme.name),
            sample: Some(theme),
            current: theme == self.theme,
            ..Entry::default()
        });
        self.open_picker("theme", Purpose::Theme, entries.collect());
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
        self.open_picker("library ls", Purpose::Read, entries.collect());
    }
}

/// Whether the key writes something. With Ctrl or Alt it is a shortcut, but AltGr is both.
fn is_text(key: KeyEvent) -> bool {
    let shortcut = KeyModifiers::CONTROL | KeyModifiers::ALT;
    !key.modifiers.intersects(shortcut) || key.modifiers.contains(shortcut)
}
