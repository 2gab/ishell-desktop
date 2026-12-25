// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The commands, whoever asks for them: a client of the socket, or the D-Bus.

use std::fmt;
use std::sync::Arc;

use ishell_engine::backup::{self, Backup};
use ishell_engine::config::{self, Config, Undone};
use ishell_engine::history::History;
use ishell_engine::library::{self, Asked, Library};
use ishell_engine::lyrics::Lyrics;
use ishell_engine::player::{self, Player};
use ishell_engine::queue::{self, Queue};
use ishell_engine::stats::Stats;
use ishell_proto::backup::{Exported, Imported};
use ishell_proto::command::call::{
    AddToArgs, BranchArgs, Call, CheckoutArgs, ExportArgs, LyricsOffsetArgs, MoveArgs, NameArgs,
    NumberArgs, PathArgs, PlayArgs, PlayTracksArgs, QueueAddArgs, QueueItemArgs, RelinkArgs,
    SeekArgs, SetArgs, VolumeArgs, WriteArgs,
};
use ishell_proto::event::{Echo, Level};
use ishell_proto::history::Cleared;
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject};
use ishell_proto::library::Folders;
use ishell_proto::method::CommandRunResult;
use serde_json::{Value, json};
use tokio::task::spawn_blocking;

use crate::hub::Hub;

/// An echo is one line on a screen, and goes to every subscriber.
const MAX_ECHO_CHARS: usize = 500;

/// What the commands act on.
pub struct Engine {
    pub backup: Backup,
    pub config: Arc<Config>,
    pub library: Arc<Library>,
    pub player: Arc<Player>,
    pub queue: Queue,
    pub history: History,
    pub stats: Stats,
    pub lyrics: Lyrics,
}

/// Runs what is already allowed. `:shutdown` is of who has the connection to answer first.
pub async fn execute(engine: &Arc<Engine>, call: &Call) -> Result<Done, ErrorObject> {
    match call {
        Call::Scan(_)
        | Call::AddRoot(_)
        | Call::ListRoots(_)
        | Call::RemoveRoot(_)
        | Call::Kill(_) => {
            let (engine, call) = (Arc::clone(engine), call.clone());
            blocking(move || Ok(run_in_library(&engine.library, &call)?)).await
        }
        Call::Pause(_) | Call::Stop(_) | Call::Seek(_) => {
            let (engine, call) = (Arc::clone(engine), call.clone());
            blocking(move || Ok(run_in_player(&engine.player, &call)?)).await
        }
        Call::Set(_) | Call::ResetConfig(_) | Call::Undo(_) => {
            let (engine, call) = (Arc::clone(engine), call.clone());
            blocking(move || Ok(run_in_config(&engine.config, &call)?)).await
        }
        Call::Play(_)
        | Call::PlayTracks(_)
        | Call::Toggle(_)
        | Call::Next(_)
        | Call::Previous(_)
        | Call::SetVolume(_)
        | Call::CycleRepeat(_)
        | Call::ToggleShuffle(_)
        | Call::QueueAdd(_)
        | Call::ClearQueue(_)
        | Call::Remove(_)
        | Call::Move(_)
        | Call::AddTo(_)
        | Call::Write(_)
        | Call::CreateBranch(_)
        | Call::Checkout(_)
        | Call::Log(_)
        | Call::Diff(_)
        | Call::Rename(_)
        | Call::Duplicate(_)
        | Call::Delete(_) => {
            let (engine, call) = (Arc::clone(engine), call.clone());
            blocking(move || Ok(run_in_queue(&engine.queue, &call)?.into())).await
        }
        Call::Relink(relink) => {
            let (engine, relink) = (Arc::clone(engine), relink.clone());
            blocking(move || run_relink(&engine, &relink)).await
        }
        Call::ClearHistory(_) => {
            let engine = Arc::clone(engine);
            blocking(move || clear_history(&engine.history)).await
        }
        Call::LyricsOffset(LyricsOffsetArgs { ms, relative }) => {
            let (engine, ms, relative) = (Arc::clone(engine), *ms, *relative);
            blocking(move || {
                Ok(Done {
                    echo: Some(engine.lyrics.offset(ms, relative)),
                    output: None,
                })
            })
            .await
        }
        Call::Export(ExportArgs { path }) => {
            let (engine, path) = (Arc::clone(engine), path.clone());
            blocking(move || run_export(&engine, path.as_deref())).await
        }
        Call::Import(PathArgs { path }) => {
            let (engine, path) = (Arc::clone(engine), path.clone());
            blocking(move || run_import(&engine, &path)).await
        }
        // The others come in later stages.
        _ => Err(ErrorObject::new(
            ErrorCode::NOT_AVAILABLE,
            format!("{}: ainda não disponível nesta versão", call.spec().name),
        )),
    }
}

/// Tells everyone how a command ended, and answers it. `who` is for the log, and `typed` is the
/// echo of a command that has none of its own.
pub fn report(
    hub: &Hub,
    who: impl fmt::Display,
    name: &str,
    typed: &str,
    outcome: Result<Done, ErrorObject>,
) -> Result<CommandRunResult, ErrorObject> {
    let (code, text, level) = match &outcome {
        Ok(done) => match &done.echo {
            Some(echo) => (0, echo.text.clone(), echo.level),
            None => (0, format!(": {typed}"), Level::Info),
        },
        // Nobody typed this: it is a mistake in the client.
        Err(error) if error.code == ErrorCode::INVALID_PARAMS => {
            return Err(error.clone());
        }
        Err(error) if error.code == ErrorCode::CONFIRMATION_REQUIRED => {
            (error.code.0, error.message.clone(), Level::Warn)
        }
        Err(error) => (error.code.0, error.message.clone(), Level::Error),
    };
    // Without the arguments: they may have names of playlists and paths.
    tracing::info!(client = %who, name, code, "command");
    let echo = Echo {
        text: shorten(text),
        level,
    };
    hub.echo(&echo);
    outcome.map(|done| CommandRunResult {
        echo,
        output: done.output,
    })
}

/// What a command answers.
#[derive(Default)]
pub struct Done {
    /// Without it, the echo is the command itself.
    echo: Option<Echo>,
    output: Option<Value>,
}

impl From<queue::Done> for Done {
    fn from(done: queue::Done) -> Self {
        Self {
            echo: Some(done.echo),
            output: done.output.map(|output| json!(output)),
        }
    }
}

fn run_in_queue(queue: &Queue, call: &Call) -> Result<queue::Done, queue::Error> {
    match call {
        Call::Play(PlayArgs { item: None }) => queue.play(),
        Call::Play(PlayArgs {
            item: Some(QueueItemArgs { item_id, rev }),
        }) => queue.play_item(item_id, *rev),
        Call::PlayTracks(PlayTracksArgs {
            recording_ids,
            start,
            force,
        }) => queue.play_tracks(recording_ids, *start, *force),
        Call::Toggle(_) => queue.toggle(),
        Call::Next(_) => queue.next(),
        Call::Previous(_) => queue.previous(),
        Call::SetVolume(VolumeArgs { percent, relative }) => queue.set_volume(*percent, *relative),
        Call::CycleRepeat(_) => queue.cycle_repeat(),
        Call::ToggleShuffle(_) => queue.toggle_shuffle(),
        Call::QueueAdd(QueueAddArgs { recording_ids, rev }) => queue.add(recording_ids, *rev),
        Call::ClearQueue(_) => queue.clear(),
        Call::Remove(QueueItemArgs { item_id, rev }) => queue.remove(item_id, *rev),
        Call::Move(MoveArgs {
            item_id,
            rev,
            direction,
        }) => queue.shift(item_id, *rev, *direction),
        Call::AddTo(AddToArgs {
            target,
            recording_ids,
            rev,
        }) => queue.add_to(target, recording_ids, *rev),
        Call::Write(WriteArgs { message }) => queue.write(message.as_deref()),
        Call::CreateBranch(BranchArgs { name, empty: false }) => queue.branch(name),
        Call::CreateBranch(BranchArgs { name, empty: true }) => queue.create_empty(name),
        Call::Checkout(CheckoutArgs { target, force }) => queue.checkout(target, *force),
        Call::Log(_) => queue.log(),
        Call::Diff(NameArgs { name }) => queue.diff(name),
        Call::Rename(NameArgs { name }) => queue.rename(name),
        Call::Duplicate(NameArgs { name }) => queue.duplicate(name),
        Call::Delete(NameArgs { name }) => queue.delete(name),
        _ => unreachable!("only the calls of the queue come here"),
    }
}

fn run_relink(engine: &Engine, relink: &RelinkArgs) -> Result<Done, ErrorObject> {
    let RelinkArgs {
        identity_id,
        recording_id,
    } = relink;
    let track = engine.library.relink(identity_id, recording_id)?;
    engine.queue.refresh()?;
    engine.history.relinked();
    let (text, level) = (format!(": relink {}", track.title), Level::Ok);
    Ok(Done {
        echo: Some(Echo { text, level }),
        output: None,
    })
}

fn clear_history(history: &History) -> Result<Done, ErrorObject> {
    let deleted = history.clear()?;
    let (text, level) = (": history clear".to_owned(), Level::Ok);
    Ok(Done {
        echo: Some(Echo { text, level }),
        output: Some(json!(Cleared { deleted })),
    })
}

fn run_export(engine: &Engine, path: Option<&str>) -> Result<Done, ErrorObject> {
    let Engine {
        backup,
        library,
        config,
        ..
    } = engine;
    let path = backup.export(library, config, path)?;
    let text = format!("✓ exportado em {}", backup.shown(&path));
    let (path, level) = (path.display().to_string(), Level::Ok);
    Ok(Done {
        echo: Some(Echo { text, level }),
        output: Some(json!(Exported { path })),
    })
}

fn run_import(engine: &Engine, path: &str) -> Result<Done, ErrorObject> {
    let parts = backup::Parts {
        config: &engine.config,
        library: &engine.library,
        queue: &engine.queue,
        history: &engine.history,
        lyrics: &engine.lyrics,
    };
    let backup::Imported { backup, config } = engine.backup.import(&parts, path)?;
    let shown = engine.backup.shown(&backup);
    let (text, level) = match config {
        Ok(about) => {
            let about = about.map_or(String::new(), |about| format!("{about} · "));
            // The path is the last thing: it is what stays on a narrow screen.
            let text = format!("✓ importado · {about}banco de antes: {shown}");
            (text, Level::Ok)
        }
        Err(error) => (
            format!("importado sem o config ({error}) · banco de antes: {shown}"),
            Level::Warn,
        ),
    };
    Ok(Done {
        echo: Some(Echo { text, level }),
        output: Some(json!(Imported {
            backup: backup.display().to_string()
        })),
    })
}

fn run_in_library(library: &Library, call: &Call) -> Result<Done, library::Error> {
    let mut done = Done::default();
    let echo = |text, level| Some(Echo { text, level });
    match call {
        Call::Scan(_) => {
            if library.scan(true)? == Asked::AlreadyRunning {
                done.echo = echo("scan já em andamento".to_owned(), Level::Warn);
            }
        }
        Call::AddRoot(PathArgs { path }) => library.add_folder(path)?,
        Call::ListRoots(_) => {
            let folders = library.folders()?;
            done.output = Some(json!(Folders { folders }));
        }
        Call::RemoveRoot(NumberArgs { number }) => {
            let path = library.remove_folder(*number)?;
            let text = format!("fora da biblioteca, com os arquivos no lugar: {path}");
            done.echo = echo(text, Level::Ok);
        }
        Call::Kill(NumberArgs { number }) => library.kill(*number)?,
        _ => unreachable!("only the calls of the library come here"),
    }
    Ok(done)
}

/// What changed the file says where. The others have the echoes of ishell-android.
fn run_in_config(config: &Config, call: &Call) -> Result<Done, config::Error> {
    let (text, level) = match call {
        Call::Set(SetArgs { key, value }) => match value {
            Some(value) => match config.set(key, value)? {
                Some(line) => {
                    let text = format!("✓ {key} gravado em config.toml:{line} · u desfaz");
                    (text, Level::Ok)
                }
                // `60s` and `true` are written in another way.
                None => (format!(": set {key}={}", config.get(key)?), Level::Info),
            },
            None => (format!(": {key}={}", config.get(key)?), Level::Info),
        },
        Call::ResetConfig(_) if config.reset()? => {
            let text = "✓ padrões gravados em config.toml · u desfaz";
            (text.to_owned(), Level::Ok)
        }
        Call::ResetConfig(_) => (": set all& · nada mudou".to_owned(), Level::Info),
        Call::Undo(_) => {
            let Undone { what, line } = config.undo()?;
            let line = line.map_or(String::new(), |line| format!(":{line}"));
            (format!("✓ {what} desfeito em config.toml{line}"), Level::Ok)
        }
        _ => unreachable!("only the calls of the config come here"),
    };
    Ok(Done {
        echo: Some(Echo { text, level }),
        output: None,
    })
}

/// With the echoes of ishell-android: they say what happened, and not what was typed.
fn run_in_player(player: &Player, call: &Call) -> Result<Done, player::Error> {
    let text = match call {
        Call::Pause(_) => {
            player.pause()?;
            ": pause".to_owned()
        }
        Call::Stop(_) => {
            player.stop()?;
            ": stop".to_owned()
        }
        Call::Seek(SeekArgs {
            position_ms,
            relative,
        }) => {
            let seconds = player.seek(*position_ms, *relative)? / 1000;
            format!(": seek {}:{:02}", seconds / 60, seconds % 60)
        }
        _ => unreachable!("only the calls of the player come here"),
    };
    let level = Level::Info;
    Ok(Done {
        echo: Some(Echo { text, level }),
        output: None,
    })
}

/// Runs what waits for the disk without stopping the other clients.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ErrorObject> + Send + 'static,
) -> Result<T, ErrorObject> {
    spawn_blocking(work).await.unwrap_or_else(|error| {
        tracing::error!(%error, "a request failed");
        let message = "Internal error".to_owned();
        Err(ErrorObject::new(ErrorCode::INTERNAL_ERROR, message))
    })
}

fn shorten(mut text: String) -> String {
    if let Some((end, _)) = text.char_indices().nth(MAX_ECHO_CHARS) {
        text.truncate(end);
        text.push('…');
    }
    text
}
