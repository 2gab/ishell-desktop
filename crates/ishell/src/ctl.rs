// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ishell ctl`: one request to the daemon, or its events as they come.

use std::fmt::Write as _;
use std::io::{self, ErrorKind, Write};
use std::process::ExitCode;

use clap::{Args, Subcommand};
use ishell_proto::command::spec::CommandSpec;
use ishell_proto::event::{Event, JobState, JobsState, Level, PlayerState, QueueItem, Topic};
use ishell_proto::jsonrpc::ErrorCode;
use ishell_proto::library::{Counts, Folders, Listing, Page, SearchParams, Track};
use ishell_proto::method::{
    CommandList, CommandRun, CommandRunParams, CommandRunResult, DaemonState, DebugLoad,
    DebugLoadParams, Empty, LibraryCounts, LibraryRecent, LibrarySearch, StateGet, Subscribe,
    SubscribeParams, TopicsParams,
};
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
    /// Carrega uma faixa para o ':play' tocar. TEMPORÁRIO: sai no D6, quando vier a fila
    #[command(name = "debug-load")]
    DebugLoad {
        /// O id que 'library' mostra. O ishelld precisa ter subido com --debug
        recording_id: String,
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

/// Who this is, for the daemon.
const NAME: &str = "ishell ctl";

/// How many tracks `library` shows.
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
        // One that this starts would have no `--debug`.
        let no_start = self.no_start || matches!(self.action, Action::DebugLoad { .. });
        let mut client = if no_start {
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
            Action::DebugLoad { recording_id } => {
                let recording_id = recording_id.clone();
                let item = client
                    .call::<DebugLoad>(&DebugLoadParams { recording_id })
                    .map_err(|error| match error {
                        Error::Refused(refused) if refused.code == ErrorCode::METHOD_NOT_FOUND => {
                            Error::Failed(
                                "o ishelld subiu sem --debug: encerre e rode 'ishelld --debug'"
                                    .to_owned(),
                            )
                        }
                        error => error,
                    })?;
                self.show(&json!(item), || {
                    format!("carregada: {} · :play", song(&item))
                })
            }
            Action::Library { .. } => {
                let counts = client.call::<LibraryCounts>(&Empty {})?;
                let recent = client.call::<LibraryRecent>(&Page::first(RECENT))?.items;
                self.show(&json!({"counts": counts, "recent": recent}), || {
                    library(&counts, &recent)
                })
            }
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
        match serde_json::from_value::<Folders>(output.clone()) {
            Ok(list) => text = folders(&list),
            Err(_) => {
                let _ = write!(text, "\n{output:#}");
            }
        }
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

fn song(item: &QueueItem) -> String {
    let mut text = visible(&item.title);
    if let Some(artist) = &item.artist {
        let _ = write!(text, " — {}", visible(artist));
    }
    text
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
    let time = |ms: u64| format!("{}:{:02}", ms / 60_000, ms / 1000 % 60);
    let total = item.duration_ms.map_or("-:--".to_owned(), time);
    format!(
        "{icon} {} / {total}  {}  vol {}",
        time(state.position_ms),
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
        Event::Library(library) => format!("library  {}", tracks(library.state.tracks)),
        // The others get their own form in the stage that brings them.
        other => format!("{}  {}", other.topic().name(), json!(other)["params"]),
    }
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
    use ishell_proto::event::{Echo, Job, Rev};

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
        let state = JobsState { jobs };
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
