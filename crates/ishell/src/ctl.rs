// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ishell ctl`: one request to the daemon, or its events as they come.

use std::fmt::Write as _;
use std::io::{self, ErrorKind, Write};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Args, Subcommand, ValueEnum};
use ishell_proto::command::call::{
    AddToArgs, BranchArgs, Call, MoveArgs, NoArgs, PlayArgs, QueueAddArgs, QueueItemArgs,
    RelinkArgs,
};
use ishell_proto::command::parser::Direction;
use ishell_proto::command::spec::CommandSpec;
use ishell_proto::event::{
    Event, HistoryState, JobState, JobsState, Level, LyricsSource, LyricsState, PlayerState,
    PlaylistState, QueueItem, QueueState, Rev, Topic, signed_ms,
};
use ishell_proto::history::{
    Cleared, PlayEnd, RecentParams, RecentTrack, TrackPlays, TrackPlaysParams,
};
use ishell_proto::jsonrpc::ErrorCode;
use ishell_proto::library::{
    Candidate, CandidatesParams, Counts, Folders, Listing, MissingTrack, Page, Reason,
    SearchParams, Track,
};
use ishell_proto::method::{
    CommandList, CommandRun, CommandRunParams, CommandRunResult, DaemonState, Empty, HistoryRecent,
    HistoryTrack, LibraryCandidates, LibraryCounts, LibraryMissing, LibraryRecent, LibrarySearch,
    PlaylistList, StateGet, StateGetResult, Subscribe, SubscribeParams, TopicsParams,
};
use ishell_proto::playlist::{Change, Commit, Commits, Diff, Playlist};
use ishell_proto::stats::StatsState;
use ishell_view::words;
use serde_json::{Value, json};

use crate::client::{Client, Error};
use crate::start;

#[derive(Debug, Args)]
pub struct Options {
    /// Não sobe um ishelld se não houver nenhum rodando
    #[arg(long, global = true)]
    no_start: bool,

    /// Responde em JSON, para scripts
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    action: Action,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// Mostra o estado do ishelld
    Status,
    /// Roda um comando do ishell, como ':next'
    Run {
        /// A linha, com ou sem o ':'
        line: String,
        /// Confirma um comando que apaga ou descarta dados; o '!' na linha não basta
        #[arg(long)]
        confirm: bool,
    },
    /// Lista os comandos
    List,
    /// Mostra quanto há na biblioteca e as últimas faixas adicionadas, com o id de cada
    Library {
        /// Mostra as faixas que têm estas palavras no título, no artista ou no álbum
        search: Vec<String>,
    },
    /// Mostra a fila, ou mexe nela pelas posições que ela mostra
    Queue {
        #[command(subcommand)]
        action: Option<QueueAction>,
    },
    /// Lista as playlists; para usar uma, 'run ":co <nome>"'
    Playlists {
        #[command(subcommand)]
        action: Option<PlaylistsAction>,
    },
    /// Põe faixas numa playlist, ou na fila com o nome 'queue'
    AddTo {
        target: String,
        /// Os ids que 'library' mostra
        #[arg(required = true)]
        recording_ids: Vec<String>,
    },
    /// Lista as faixas sumidas; com o id de uma, o que ela pode ser agora
    Relink {
        /// O id que 'relink' mostra
        identity_id: Option<String>,
        /// Liga a sumida a esta faixa da biblioteca, candidata ou não
        recording_id: Option<String>,
    },
    /// Mostra quantos plays há, os da faixa atual e as últimas tocadas
    History {
        #[command(subcommand)]
        action: Option<HistoryAction>,
    },
    /// Mostra os eventos conforme acontecem, um por linha
    Follow {
        /// echo, jobs, library, player… Sem nenhum, os dois primeiros
        #[arg(value_parser = topic)]
        topics: Vec<Topic>,
    },
    /// Encerra o ishelld, se houver um rodando
    Shutdown,
}

#[derive(Debug, Subcommand)]
enum QueueAction {
    /// Põe faixas no fim, pelos ids que 'library' mostra
    Add {
        #[arg(required = true)]
        recording_ids: Vec<String>,
    },
    /// Toca o item desta posição
    Play { position: usize },
    /// Tira o item desta posição
    Rm { position: usize },
    /// Move o item desta posição uma para cima ou para baixo
    Mv { position: usize, direction: Way },
    /// Esvazia a fila
    Clear {
        /// Sem isto, nada acontece
        #[arg(long)]
        confirm: bool,
    },
}

#[derive(Debug, Subcommand)]
enum PlaylistsAction {
    /// Cria uma playlist vazia; a fila continua como está
    New { name: String },
}

#[derive(Debug, Subcommand)]
enum HistoryAction {
    /// Mostra os plays de uma faixa, pelo id que 'library' mostra
    Track { recording_id: String },
    /// Apaga todo o histórico, e só ele
    Clear {
        /// Sem isto, nada acontece
        #[arg(long)]
        confirm: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Way {
    Up,
    Down,
}

/// Who this is, for the daemon.
const NAME: &str = "ishell ctl";

/// How many tracks `library` and `history` show.
const RECENT: u32 = 10;

/// How many a search shows.
const FOUND: u32 = 50;

fn topic(name: &str) -> Result<Topic, String> {
    Topic::ALL
        .into_iter()
        .find(|topic| topic.name() == name)
        .ok_or_else(|| {
            let names = Topic::ALL.map(Topic::name).join(", ");
            format!("os tópicos são: {names}")
        })
}

pub fn run(options: &Options) -> ExitCode {
    let error = match options.run() {
        Ok(()) => return ExitCode::SUCCESS,
        Err(error) => error,
    };
    if options.json {
        let error = match &error {
            Error::Refused(error) => json!(error),
            _ => json!({"message": error.to_string()}),
        };
        let _ = print(&json!({"error": error}).to_string());
        return ExitCode::FAILURE;
    }
    let _ = writeln!(io::stderr(), "{}", visible(&error.to_string()));
    if let Error::Refused(refused) = &error
        && refused.code == ErrorCode::CONFIRMATION_REQUIRED
    {
        let _ = writeln!(io::stderr(), "no ishell ctl, a confirmação é --confirm");
    }
    ExitCode::FAILURE
}

impl Options {
    fn run(&self) -> Result<(), Error> {
        if matches!(self.action, Action::Shutdown) {
            return self.shutdown();
        }
        let mut client = if self.no_start {
            start::connect(NAME)?
        } else {
            start::connect_or_start(NAME)?
        };
        match &self.action {
            Action::Status => self.status(&mut client),
            Action::Run { line, confirm } => {
                let result = run_line(&mut client, line, *confirm)?;
                self.show(&json!(result), || command_result(&result))
            }
            Action::List => {
                let commands = client.call::<CommandList>(&Empty {})?.commands;
                self.show(&json!(commands), || command_table(&commands))
            }
            Action::Library { search } if !search.is_empty() => {
                let found = client.call::<LibrarySearch>(&SearchParams {
                    query: search.join(" "),
                    page: Page::first(FOUND),
                })?;
                self.show(&json!(found), || search_result(&found))
            }
            Action::Library { .. } => {
                let counts = client.call::<LibraryCounts>(&Empty {})?;
                let recent = client.call::<LibraryRecent>(&Page::first(RECENT))?.items;
                self.show(&json!({"counts": counts, "recent": recent}), || {
                    library(&counts, &recent)
                })
            }
            Action::Queue { action } => self.queue(&mut client, action.as_ref()),
            Action::Playlists { action: None } => {
                let playlists = client.call::<PlaylistList>(&Empty {})?.playlists;
                self.show(&json!(playlists), || playlist_table(&playlists))
            }
            Action::Playlists {
                action: Some(PlaylistsAction::New { name }),
            } => {
                let (name, empty) = (name.clone(), true);
                let call = Call::CreateBranch(BranchArgs { name, empty });
                self.run_call(&mut client, &call, false)
            }
            Action::AddTo {
                target,
                recording_ids,
            } => {
                let call = Call::AddTo(AddToArgs {
                    target: target.clone(),
                    recording_ids: recording_ids.clone(),
                    rev: None,
                });
                self.run_call(&mut client, &call, false)
            }
            Action::Relink {
                identity_id,
                recording_id,
            } => self.relink(&mut client, identity_id.as_deref(), recording_id.as_deref()),
            Action::History { action } => self.history(&mut client, action.as_ref()),
            Action::Follow { topics } => self.follow(client, topics),
            Action::Shutdown => unreachable!("handled above"),
        }
    }

    fn show(&self, json: &Value, text: impl FnOnce() -> String) -> Result<(), Error> {
        print(&if self.json { json.to_string() } else { text() })
    }

    fn status(&self, client: &mut Client) -> Result<(), Error> {
        let state = client.call::<StateGet>(&TopicsParams::default())?;
        let daemon = state
            .daemon
            .ok_or_else(|| Error::Failed("o ishelld não disse o estado dele".to_owned()))?;
        self.show(&json!(daemon), || status(&daemon))
    }

    fn run_call(&self, client: &mut Client, call: &Call, confirm: bool) -> Result<(), Error> {
        let result = client.call::<CommandRun>(&CommandRunParams::new(call, confirm))?;
        self.show(&json!(result), || command_result(&result))
    }

    fn queue(&self, client: &mut Client, action: Option<&QueueAction>) -> Result<(), Error> {
        let (call, confirm) = match action {
            None => {
                let topics = vec![Topic::Queue, Topic::Playlist, Topic::Player];
                let state = client.call::<StateGet>(&TopicsParams { topics })?;
                return self.show(&json!(state), || queue_table(&state));
            }
            Some(QueueAction::Add { recording_ids }) => {
                let recording_ids = recording_ids.clone();
                let add = QueueAddArgs {
                    recording_ids,
                    rev: None,
                };
                (Call::QueueAdd(add), false)
            }
            Some(QueueAction::Play { position }) => {
                let item = Some(item_at(client, *position)?);
                (Call::Play(PlayArgs { item }), false)
            }
            Some(QueueAction::Rm { position }) => {
                (Call::Remove(item_at(client, *position)?), false)
            }
            Some(QueueAction::Mv {
                position,
                direction,
            }) => {
                let QueueItemArgs { item_id, rev } = item_at(client, *position)?;
                let direction = match direction {
                    Way::Up => Direction::Up,
                    Way::Down => Direction::Down,
                };
                let shift = MoveArgs {
                    item_id,
                    rev,
                    direction,
                };
                (Call::Move(shift), false)
            }
            Some(QueueAction::Clear { confirm }) => (Call::ClearQueue(NoArgs {}), *confirm),
        };
        self.run_call(client, &call, confirm)
    }

    fn relink(
        &self,
        client: &mut Client,
        identity_id: Option<&str>,
        recording_id: Option<&str>,
    ) -> Result<(), Error> {
        let Some(identity_id) = identity_id.map(str::to_owned) else {
            let missing = client.call::<LibraryMissing>(&Page::first(Page::MAX_LIMIT))?;
            return self.show(&json!(missing), || missing_list(&missing));
        };
        if let Some(recording_id) = recording_id.map(str::to_owned) {
            let call = Call::Relink(RelinkArgs {
                identity_id,
                recording_id,
            });
            return self.run_call(client, &call, false);
        }
        let found = client.call::<LibraryCandidates>(&CandidatesParams { identity_id })?;
        self.show(&json!(found), || candidate_list(&found.candidates))
    }

    fn history(&self, client: &mut Client, action: Option<&HistoryAction>) -> Result<(), Error> {
        match action {
            Some(HistoryAction::Track { recording_id }) => {
                let recording_id = recording_id.clone();
                let plays = client.call::<HistoryTrack>(&TrackPlaysParams { recording_id })?;
                self.show(&json!(plays), || words::plays(&plays, now_ms()))
            }
            Some(HistoryAction::Clear { confirm }) => {
                self.run_call(client, &Call::ClearHistory(NoArgs {}), *confirm)
            }
            None => {
                let topics = vec![Topic::History, Topic::Player];
                let state = client.call::<StateGet>(&TopicsParams { topics })?;
                let history = state.history.unwrap_or_default().state;
                let item = state.player.and_then(|player| player.state.item);
                let current = match item {
                    Some(item) => {
                        let recording_id = item.recording_id.clone().unwrap_or_default();
                        let params = TrackPlaysParams { recording_id };
                        Some((item, client.call::<HistoryTrack>(&params)?))
                    }
                    None => None,
                };
                let limit = Some(RECENT);
                let recent = client.call::<HistoryRecent>(&RecentParams { limit })?;
                let shown = current.as_ref();
                let json = json!({
                    "plays": history.plays,
                    "current": shown.map(|(item, plays)| json!({"item": item, "plays": plays})),
                    "recent": recent.tracks,
                });
                self.show(&json, || {
                    history_table(history.plays, shown, &recent.tracks, now_ms())
                })
            }
        }
    }

    /// Never starts a daemon: it would only be to stop it.
    fn shutdown(&self) -> Result<(), Error> {
        let was_running = match start::connect(NAME) {
            Ok(mut client) => {
                run_line(&mut client, ":shutdown", false)?;
                client.wait_for_the_end()?;
                true
            }
            Err(Error::NoDaemon) => false,
            Err(error) => return Err(error),
        };
        self.show(&json!({"was_running": was_running}), || {
            if was_running {
                "ishelld encerrado".to_owned()
            } else {
                Error::NoDaemon.to_string()
            }
        })
    }

    fn follow(&self, mut client: Client, topics: &[Topic]) -> Result<(), Error> {
        let topics = if topics.is_empty() {
            vec![Topic::Echo, Topic::Jobs]
        } else {
            topics.to_vec()
        };
        let names: Vec<_> = topics.iter().map(|topic| topic.name()).collect();
        client.call::<Subscribe>(&SubscribeParams { topics, viz: None })?;
        let _ = writeln!(io::stderr(), "seguindo: {}", names.join(", "));
        while let Some(event) = client.next_event()? {
            self.show(&json!(event), || event_line(&event))?;
        }
        Err(Error::Failed("o ishelld encerrou".to_owned()))
    }
}

fn run_line(client: &mut Client, line: &str, confirm: bool) -> Result<CommandRunResult, Error> {
    client.call::<CommandRun>(&CommandRunParams {
        line: Some(line.to_owned()),
        confirm,
        ..CommandRunParams::default()
    })
}

/// The item at a position of the queue as it is now. If someone changes it before the
/// command arrives, the daemon refuses the command.
fn item_at(client: &mut Client, position: usize) -> Result<QueueItemArgs, Error> {
    let topics = vec![Topic::Queue];
    let state = client.call::<StateGet>(&TopicsParams { topics })?;
    let queue = state.queue.unwrap_or_default();
    let item = position
        .checked_sub(1)
        .and_then(|at| queue.state.items.into_iter().nth(at))
        .ok_or_else(|| Error::Failed(format!("não há item {position} na fila")))?;
    Ok(QueueItemArgs {
        item_id: item.item_id,
        rev: queue.rev,
    })
}

/// Prints a line, or ends quietly if whoever was reading has left (`| head`).
fn print(text: &str) -> Result<(), Error> {
    match writeln!(io::stdout(), "{text}") {
        Err(error) if error.kind() == ErrorKind::BrokenPipe => std::process::exit(0),
        outcome => outcome.map_err(|error| Error::Failed(format!("saída: {error}"))),
    }
}

/// Texts may have what another client typed: a line break would split the line, and an
/// escape sequence would reach the terminal.
fn visible(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect()
}

fn command_result(result: &CommandRunResult) -> String {
    let mut text = visible(&result.echo.text);
    if let Some(output) = &result.output {
        if let Ok(list) = serde_json::from_value::<Folders>(output.clone()) {
            text = folders(&list);
        } else if let Ok(log) = serde_json::from_value::<Commits>(output.clone()) {
            text = commit_table(&log.commits);
        } else if let Ok(commit) = serde_json::from_value::<Commit>(output.clone()) {
            let _ = write!(text, "\n{}", commit_line(&commit));
        } else if let Ok(diff) = serde_json::from_value::<Diff>(output.clone()) {
            text = diff_lines(&diff);
        } else if let Ok(cleared) = serde_json::from_value::<Cleared>(output.clone()) {
            // As ishell-android says it aloud.
            text = format!("histórico apagado, {} plays", cleared.deleted);
        } else {
            let _ = write!(text, "\n{output:#}");
        }
    }
    text
}

fn commit_table(commits: &[Commit]) -> String {
    if commits.is_empty() {
        return "fila solta, sem commits · :branch <nome>".to_owned();
    }
    let lines: Vec<_> = commits.iter().map(commit_line).collect();
    lines.join("\n")
}

fn commit_line(commit: &Commit) -> String {
    let message = visible(&commit.message);
    let mut text = format!("{}  {message}", visible(&commit.short));
    // It is the message, when nobody writes one.
    let changes = format!("+{} -{}", commit.added, commit.removed);
    if message != changes {
        let _ = write!(text, "  ({changes})");
    }
    text
}

fn diff_lines(diff: &Diff) -> String {
    let lines = diff.lines.iter().map(|line| {
        let sign = match line.kind {
            Change::Added => '+',
            Change::Removed => '-',
            Change::Moved => '~',
        };
        format!("{sign} {}\n", named(&line.title, line.artist.as_deref()))
    });
    let mut text: String = lines.collect();
    let _ = write!(
        text,
        "+{} -{} ~{} · {} em comum",
        diff.count(Change::Added),
        diff.count(Change::Removed),
        diff.count(Change::Moved),
        diff.unchanged,
    );
    text
}

/// `▶` is the item that is playing, or that will.
fn queue_table(state: &StateGetResult) -> String {
    let empty = PlaylistState::default();
    let playlist = state.playlist.as_ref().map_or(&empty, |rev| &rev.state);
    let mut text = playlist_line(playlist);
    let items = state.queue.as_ref().map_or(&[][..], |rev| &rev.state.items);
    if items.is_empty() {
        text += "\nfila vazia · ishell ctl queue add <id>";
    }
    let current = state
        .player
        .as_ref()
        .and_then(|rev| rev.state.item.as_ref());
    let width = items.len().to_string().len();
    for (number, item) in (1..).zip(items) {
        let playing = current.is_some_and(|current| current.item_id == item.item_id);
        let icon = if playing { '▶' } else { ' ' };
        let away = if item.recording_id.is_none() {
            "  indisponível"
        } else {
            ""
        };
        let _ = write!(text, "\n{icon} {number:width$}  {}{away}", song(item));
    }
    text
}

/// `foco a1f3c · não salva`
fn playlist_line(state: &PlaylistState) -> String {
    let mut text = match (&state.checked_out, &state.commit) {
        (Some(playlist), _) => {
            format!("{} {}", visible(&playlist.name), visible(&playlist.head))
        }
        (None, Some(commit)) => format!("(solta) {}", visible(commit)),
        (None, None) => "(solta)".to_owned(),
    };
    if state.dirty {
        text += " · não salva";
    }
    text
}

fn playlist_table(playlists: &[Playlist]) -> String {
    if playlists.is_empty() {
        return "nenhuma playlist · :branch <nome>".to_owned();
    }
    let lines: Vec<_> = playlists
        .iter()
        .map(|playlist| {
            let icon = if playlist.checked_out { '*' } else { ' ' };
            let (name, head) = (visible(&playlist.name), visible(&playlist.head));
            format!("{icon} {head}  {name}  {}", tracks(playlist.tracks.into()))
        })
        .collect();
    lines.join("\n")
}

fn missing_list(missing: &Listing<MissingTrack>) -> String {
    if missing.items.is_empty() {
        return "nenhuma faixa sumida".to_owned();
    }
    let mut lines = Vec::new();
    for track in &missing.items {
        let title = named(&track.title, track.artist.as_deref());
        lines.push(format!("{}  {title}", visible(&track.identity_id)));
        let mut details = Vec::new();
        if track.in_queue {
            details.push("na fila".to_owned());
        }
        for (count, one, many) in [
            (track.playlists, "playlist", "playlists"),
            (track.plays, "play", "plays"),
        ] {
            if count > 0 {
                details.push(format!("{count} {}", if count == 1 { one } else { many }));
            }
        }
        details.push(match track.candidates {
            0 => "sem candidatos".to_owned(),
            1 => "1 candidato".to_owned(),
            count => format!("{count} candidatos"),
        });
        lines.push(format!("  {}", details.join(" · ")));
        if let Some(place) = &track.place {
            lines.push(format!("  estava em {}", visible(place)));
        }
    }
    let more = (missing.total as usize).saturating_sub(missing.items.len());
    if more > 0 {
        lines.push(format!("e mais {more}"));
    }
    lines.join("\n")
}

fn candidate_list(candidates: &[Candidate]) -> String {
    if candidates.is_empty() {
        return "sem candidatos · qualquer id de 'ishell ctl library' serve".to_owned();
    }
    let mut lines = Vec::new();
    for candidate in candidates {
        let reason = match candidate.reason {
            Reason::Mbid => "mesmo mbid",
            Reason::AudioHash => "mesmo áudio",
            Reason::Tags => "mesmas tags",
            Reason::Place => "mesmo lugar",
            Reason::Title => "mesmo título",
            Reason::FileName => "mesmo arquivo",
        };
        lines.push(format!("{}  ({reason})", track_line(&candidate.track)));
        if let Some(path) = &candidate.path {
            lines.push(format!("  {}", visible(path)));
        }
    }
    lines.join("\n")
}

fn named(title: &str, artist: Option<&str>) -> String {
    let mut text = visible(title);
    if let Some(artist) = artist {
        let _ = write!(text, " — {}", visible(artist));
    }
    text
}

fn tracks(count: u64) -> String {
    let word = if count == 1 { "faixa" } else { "faixas" };
    format!("{count} {word}")
}

fn folders(list: &Folders) -> String {
    if list.folders.is_empty() {
        return "nenhuma pasta · :library add <caminho>".to_owned();
    }
    let lines: Vec<_> = list
        .folders
        .iter()
        .map(|folder| {
            let away = if folder.available {
                ""
            } else {
                " · fora do ar"
            };
            let path = visible(&folder.path);
            let tracks = tracks(folder.tracks.into());
            format!("{}  {path}  {tracks}{away}", folder.number)
        })
        .collect();
    lines.join("\n")
}

fn library(counts: &Counts, recent: &[Track]) -> String {
    let mut text = format!(
        "pastas    {}\nartistas  {}\nálbuns    {}\nfaixas    {} ({})",
        counts.folders,
        counts.artists,
        counts.albums,
        counts.tracks,
        duration(counts.duration_ms / 1000),
    );
    if !recent.is_empty() {
        text += "\n\núltimas adicionadas";
    }
    for track in recent {
        let _ = write!(text, "\n  {}", track_line(track));
    }
    text
}

fn track_line(track: &Track) -> String {
    let id = visible(&track.recording_id);
    let mut text = format!("{id}  {}", visible(&track.title));
    for (separator, field) in [(" — ", &track.artist), (" · ", &track.album)] {
        if let Some(field) = field {
            let _ = write!(text, "{separator}{}", visible(field));
        }
    }
    text
}

fn search_result(found: &Listing<Track>) -> String {
    let mut lines: Vec<_> = found.items.iter().map(track_line).collect();
    let more = found.total as usize - found.items.len().min(found.total as usize);
    if lines.is_empty() {
        lines.push("nenhuma faixa".to_owned());
    } else if more > 0 {
        lines.push(format!("e mais {more}"));
    }
    lines.join("\n")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |now| now.as_millis() as u64)
}

fn history_table(
    plays: u32,
    current: Option<&(QueueItem, TrackPlays)>,
    recent: &[RecentTrack],
    now_ms: u64,
) -> String {
    let mut text = format!("plays  {plays}");
    if let Some((item, plays)) = current {
        let _ = write!(
            text,
            "\natual  {}  {}",
            song(item),
            words::plays(plays, now_ms)
        );
    }
    if !recent.is_empty() {
        text += "\n\núltimas tocadas";
    }
    for track in recent {
        let (id, ago) = (
            visible(&track.recording_id),
            words::ago(now_ms, track.played_at_ms),
        );
        let title = named(&track.title, Some(&track.artist));
        let _ = write!(text, "\n  {id}  {title}  {ago}");
    }
    text
}

/// `week 3h 2min · month 11h 40min · 2026 98h 5min · all 98h 5min`, without what has nothing.
fn stats_line(state: &StatsState) -> String {
    let year = state.today.date().0.to_string();
    let periods = [
        ("week", &state.week),
        ("month", &state.month),
        (&*year, &state.year),
        ("all", &state.all),
    ];
    let heard = periods.map(|(name, period)| {
        let is_heard = !period.is_empty();
        is_heard.then(|| format!("{name} {}", words::long_time(period.listening_ms)))
    });
    let line = words::join(heard);
    if line.is_empty() {
        "nada ouvido ainda".to_owned()
    } else {
        line
    }
}

/// `128 plays · Farol — Lia Prado  0:12 / 3:35  pulada · não conta`
fn history_line(state: &HistoryState) -> String {
    let word = if state.plays == 1 { "play" } else { "plays" };
    let mut text = format!("{} {word}", state.plays);
    if let Some(play) = &state.last {
        let end = match play.end {
            PlayEnd::Completed => "até o fim",
            PlayEnd::Skipped => "pulada",
            PlayEnd::Stopped => "interrompida",
            PlayEnd::Error => "erro",
        };
        let title = named(&play.title, Some(&play.artist));
        let (played, track) = (clock(play.played_ms), clock(play.track_ms));
        let _ = write!(text, " · {title}  {played} / {track}  {end}");
        if !play.counted {
            text += " · não conta";
        }
    }
    text
}

fn clock(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

fn song(item: &QueueItem) -> String {
    named(&item.title, item.artist.as_deref())
}

/// `▶ 1:20 / 3:35  Farol — Lia Prado  vol 70`
fn player_line(state: &PlayerState) -> String {
    let icon = match (state.playing, state.stopped) {
        (true, _) => "▶",
        (false, false) => "⏸",
        (false, true) => "■",
    };
    let Some(item) = &state.item else {
        return format!("{icon} nada tocando  vol {}", state.volume);
    };
    let total = item.duration_ms.map_or("-:--".to_owned(), clock);
    format!(
        "{icon} {} / {total}  {}  vol {}",
        clock(state.position_ms),
        song(item),
        state.volume
    )
}

fn status(daemon: &DaemonState) -> String {
    format!(
        "ishelld   {}\npid       {}\nno ar há  {}\nclientes  {} (contando este)",
        visible(&daemon.version),
        daemon.pid,
        duration(daemon.uptime_ms / 1000),
        daemon.clients,
    )
}

fn duration(seconds: u64) -> String {
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    match (hours, minutes) {
        (0, 0) => format!("{seconds}s"),
        (0, _) => format!("{minutes}min {}s", seconds % 60),
        _ => format!("{hours}h {minutes}min"),
    }
}

fn command_table(commands: &[CommandSpec]) -> String {
    let names: Vec<_> = commands
        .iter()
        .map(|spec| {
            let aliases: String = spec.aliases.iter().map(|a| format!(" :{a}")).collect();
            format!(":{}{aliases}", spec.name)
        })
        .collect();
    let width = names.iter().map(|name| name.chars().count()).max();
    let width = width.unwrap_or(0);
    let lines: Vec<_> = names
        .iter()
        .zip(commands)
        .map(|(name, spec)| format!("{name:width$}  {}", spec.description))
        .collect();
    lines.join("\n")
}

fn event_line(event: &Event) -> String {
    match event {
        Event::Echo(echo) => {
            let level = match echo.state.level {
                Level::Info => "info",
                Level::Ok => "ok",
                Level::Warn => "warn",
                Level::Error => "error",
            };
            format!("echo  {level:5}  {}", visible(&echo.state.text))
        }
        Event::Player(player) => format!("player  {}", player_line(&player.state)),
        Event::Jobs(jobs) => format!("jobs  {}", jobs_line(&jobs.state)),
        Event::History(history) => format!("history  {}", history_line(&history.state)),
        Event::Stats(stats) => format!("stats  {}", stats_line(&stats.state)),
        Event::Lyrics(lyrics) => format!("lyrics  {}", lyrics_line(&lyrics.state)),
        Event::Library(library) => format!("library  {}", tracks(library.state.tracks)),
        Event::Queue(Rev {
            state: QueueState { items, .. },
            ..
        }) => format!("queue  {}", tracks(items.len() as u64)),
        Event::Playlist(playlist) => format!("playlist  {}", playlist_line(&playlist.state)),
        // The others get their own form in the stage that brings them.
        other => format!("{}  {}", other.topic().name(), json!(other)["params"]),
    }
}

/// `24 linhas · lrc · offset +120`, without the lyrics themselves: `--json` has them.
fn lyrics_line(state: &LyricsState) -> String {
    let source = match state.source {
        None => return "sem letra".to_owned(),
        Some(LyricsSource::Lrc) => "lrc",
        Some(LyricsSource::Tag) => "tag",
    };
    let count = u32::try_from(state.lines.len()).unwrap_or(u32::MAX);
    let offset = state.offset_ms;
    words::join([
        Some(words::count(count, "linha")),
        Some(source.to_owned()),
        (!state.is_synced()).then(|| "sem sincronia".to_owned()),
        (offset != 0).then(|| format!("offset {}", signed_ms(offset))),
    ])
}

fn jobs_line(state: &JobsState) -> String {
    if state.jobs.is_empty() {
        return "nenhum".to_owned();
    }
    let jobs: Vec<_> = state
        .jobs
        .iter()
        .map(|job| {
            let kind = visible(&job.kind);
            let text = match job.state {
                JobState::Run => match job.percent {
                    Some(percent) => format!("⟳ {kind} {percent}%"),
                    None => format!("⟳ {kind}"),
                },
                JobState::Wait => format!("{kind} na fila"),
                JobState::Done => format!("✓ {kind}"),
            };
            if job.killable {
                format!("{text} (:kill {})", job.number)
            } else {
                text
            }
        })
        .collect();
    jobs.join(" · ")
}

#[cfg(test)]
mod tests {
    use ishell_proto::event::{Echo, Job, LyricsLine, Rev};

    use super::*;

    #[test]
    fn an_event_is_one_line_with_no_escapes() {
        let echo = Event::Echo(Rev {
            rev: 1,
            state: Echo {
                text: "a\nb\u{1b}[2J".to_owned(),
                level: Level::Ok,
            },
        });
        assert_eq!(event_line(&echo), "echo  ok     a\u{fffd}b\u{fffd}[2J");

        let mut lyrics = LyricsState {
            source: Some(LyricsSource::Lrc),
            lines: vec![LyricsLine::default()],
            ..LyricsState::default()
        };
        assert_eq!(lyrics_line(&lyrics), "1 linha · lrc · sem sincronia");
        lyrics.lines[0].at_ms = Some(1_000);
        lyrics.offset_ms = 120;
        assert_eq!(lyrics_line(&lyrics), "1 linha · lrc · offset +120");
        assert_eq!(lyrics_line(&LyricsState::default()), "sem letra");

        let mut stats = StatsState::default();
        assert_eq!(stats_line(&stats), "nada ouvido ainda");
        stats.all.listening_ms = 3 * 60 * 60 * 1000;
        assert_eq!(stats_line(&stats), "all 3h 0min");

        let job = |number, state, percent| Job {
            number,
            kind: "scan".to_owned(),
            state,
            percent,
            killable: true,
        };
        let jobs = vec![
            job(1, JobState::Run, Some(40)),
            job(2, JobState::Wait, None),
        ];
        let state = JobsState {
            jobs,
            ..JobsState::default()
        };
        assert_eq!(
            event_line(&Event::Jobs(Rev { rev: 1, state })),
            "jobs  ⟳ scan 40% (:kill 1) · scan na fila (:kill 2)"
        );
    }

    #[test]
    fn the_player_is_one_line() {
        let mut state = PlayerState {
            stopped: true,
            volume: 70,
            ..PlayerState::default()
        };
        assert_eq!(player_line(&state), "■ nada tocando  vol 70");
        state.item = Some(QueueItem {
            item_id: "i".to_owned(),
            recording_id: None,
            identity_id: None,
            title: "Farol".to_owned(),
            artist: Some("Lia Prado".to_owned()),
            album: None,
            duration_ms: Some(215_000),
        });
        (state.playing, state.stopped, state.position_ms) = (true, false, 80_999);
        assert_eq!(
            player_line(&state),
            "▶ 1:20 / 3:35  Farol — Lia Prado  vol 70"
        );
    }

    #[test]
    fn a_duration_has_at_most_two_units() {
        assert_eq!(duration(0), "0s");
        assert_eq!(duration(192), "3min 12s");
        assert_eq!(duration(7_380), "2h 3min");
    }
}
