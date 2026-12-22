// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! One client, from the connection to the end of it.

use std::io;
use std::sync::Arc;

use ishell_engine::config::{self, Config};
use ishell_engine::library::{self, Asked, Library};
use ishell_engine::player::{self, Player};
use ishell_proto::command::call::{
    Call, NumberArgs, PathArgs, PlayArgs, SeekArgs, SetArgs, VolumeArgs,
};
use ishell_proto::command::spec::{Effect, commands};
use ishell_proto::daemon::MAX_LINE_BYTES;
use ishell_proto::event::{Echo, Level, QueueItem, Topic};
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject, Message, Request, Response};
use ishell_proto::library::{AlbumsParams, Folders, SearchParams, TracksParams};
use ishell_proto::method::{
    Actor, Capabilities, CommandList, CommandListResult, CommandRun, CommandRunParams,
    CommandRunResult, DebugLoad, DebugLoadParams, Empty, Initialize, InitializeParams,
    InitializeResult, LibraryAlbums, LibraryArtists, LibraryCounts, LibraryRecent, LibrarySearch,
    LibraryTracks, Method, PROTOCOL_VERSION, Peer, StateGet, StateGetResult, Subscribe,
    SubscribeParams, SubscribeResult, TopicsParams, Unsubscribe,
};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::mpsc;
use tokio::task::spawn_blocking;

use crate::hub::{Connection, Hub, TOPICS};
use crate::lines::{Line, Lines};

/// Lines waiting for a client to read them. A client with this many loses events.
const OUTBOX: usize = 256;

/// An echo is one line on a screen, and goes to every subscriber.
const MAX_ECHO_CHARS: usize = 500;

/// What the commands act on.
pub struct Engine {
    pub config: Config,
    pub library: Library,
    pub player: Player,
    /// TEMPORARY, to be removed in D6: whether `debug/load` exists.
    pub debug: bool,
}

pub async fn run(stream: UnixStream, hub: Arc<Hub>, engine: Arc<Engine>) {
    let (reader, writer) = stream.into_split();
    let (outbox, queued) = mpsc::channel(OUTBOX);
    let session = Session {
        connection: hub.connect(outbox.clone()),
        hub,
        engine,
        outbox,
        granted: None,
        stop: false,
    };
    let id = session.connection.id;
    tracing::debug!(client = id, "connected");
    // When the first ends, nobody else can queue a line, and the second ends after
    // writing the ones that are left.
    let (read, written) = tokio::join!(session.read(reader), write(writer, queued));
    match read.and(written) {
        Ok(()) => tracing::debug!(client = id, "disconnected"),
        Err(error) => tracing::debug!(client = id, %error, "disconnected"),
    }
}

async fn write(mut writer: OwnedWriteHalf, mut queued: mpsc::Receiver<String>) -> io::Result<()> {
    while let Some(mut line) = queued.recv().await {
        line.push('\n');
        writer.write_all(line.as_bytes()).await?;
    }
    Ok(())
}

struct Session {
    hub: Arc<Hub>,
    engine: Arc<Engine>,
    connection: Connection,
    outbox: mpsc::Sender<String>,
    /// What `initialize` granted. `None` before it.
    granted: Option<Capabilities>,
    /// The daemon has to stop once this client has its answer.
    stop: bool,
}

impl Session {
    async fn read(mut self, reader: impl AsyncRead + Unpin) -> io::Result<()> {
        let hub = Arc::clone(&self.hub);
        let mut lines = Lines::new(reader, MAX_LINE_BYTES);
        loop {
            let line = tokio::select! {
                () = hub.stopped() => return Ok(()),
                line = lines.next() => line?,
            };
            let Some(line) = line else {
                return Ok(());
            };
            let Some(response) = self.answer(&line).await else {
                continue;
            };
            let sent = self.outbox.send(Message::Response(response).to_line());
            let closed = sent.await.is_err();
            if self.stop {
                hub.stop();
            }
            if closed {
                return Ok(());
            }
        }
    }

    /// Notifications and responses get no answer: the daemon expects neither.
    async fn answer(&mut self, line: &Line) -> Option<Response> {
        let rejected = |code, message: String| {
            Some(Response {
                id: None,
                outcome: Err(ErrorObject::new(code, message)),
            })
        };
        let text = match line {
            Line::Complete(bytes) => match std::str::from_utf8(bytes) {
                Ok(text) => text,
                Err(error) => {
                    return rejected(ErrorCode::PARSE_ERROR, format!("Parse error: {error}"));
                }
            },
            Line::TooLong => {
                return rejected(
                    ErrorCode::INVALID_REQUEST,
                    format!("Invalid Request: a line has at most {MAX_LINE_BYTES} bytes"),
                );
            }
        };
        match Message::from_line(text) {
            Ok(Message::Request(request)) => Some(self.handle(&request).await),
            Ok(Message::Notification(_) | Message::Response(_)) => None,
            Err(rejected) => Some(rejected.into()),
        }
    }

    async fn handle(&mut self, request: &Request) -> Response {
        if request.method == Initialize::NAME {
            return reply::<Initialize>(request, |params| self.initialize(&params));
        }
        let Some(granted) = self.granted.clone() else {
            return Response {
                id: Some(request.id.clone()),
                outcome: Err(ErrorObject::new(
                    ErrorCode::NOT_INITIALIZED,
                    "initialize has to come first",
                )),
            };
        };
        match request.method.as_str() {
            CommandList::NAME => reply::<CommandList>(request, |Empty {}| {
                Ok(CommandListResult {
                    commands: commands().to_vec(),
                })
            }),
            CommandRun::NAME => {
                let outcome = match request.params::<CommandRun>() {
                    Ok(params) => self.run_command(&params, &granted).await,
                    Err(error) => Err(error),
                };
                Response::new::<CommandRun>(
                    request.id.clone(),
                    outcome.as_ref().map_err(Clone::clone),
                )
            }
            StateGet::NAME => {
                self.reload_config(request).await;
                reply::<StateGet>(request, |params| self.state(&params, &granted))
            }
            Subscribe::NAME => {
                reply::<Subscribe>(request, |params| self.subscribe(&params, &granted))
            }
            Unsubscribe::NAME => reply::<Unsubscribe>(request, |params| {
                self.connection.unsubscribe(&params.topics);
                Ok(Empty {})
            }),
            LibraryCounts::NAME => {
                let counts = |library: &Library, Empty {}| library.counts();
                self.query::<LibraryCounts>(request, &granted, counts).await
            }
            LibraryArtists::NAME => {
                let artists = |library: &Library, page| library.artists(page);
                self.query::<LibraryArtists>(request, &granted, artists)
                    .await
            }
            LibraryAlbums::NAME => {
                let albums = |library: &Library, params: AlbumsParams| {
                    library.albums(&params.artist, params.page)
                };
                self.query::<LibraryAlbums>(request, &granted, albums).await
            }
            LibraryTracks::NAME => {
                let tracks = |library: &Library, params: TracksParams| {
                    library.tracks(&params.artist, params.album.as_deref(), params.page)
                };
                self.query::<LibraryTracks>(request, &granted, tracks).await
            }
            LibrarySearch::NAME => {
                let search = |library: &Library, params: SearchParams| {
                    library.search(&params.query, params.page)
                };
                self.query::<LibrarySearch>(request, &granted, search).await
            }
            LibraryRecent::NAME => {
                let recent = |library: &Library, page| library.recent(page);
                self.query::<LibraryRecent>(request, &granted, recent).await
            }
            // TEMPORARY, to be removed in D6. Without `--debug`, it is an unknown method.
            DebugLoad::NAME if self.engine.debug => {
                let outcome = self.debug_load(request, &granted).await;
                Response::new::<DebugLoad>(
                    request.id.clone(),
                    outcome.as_ref().map_err(Clone::clone),
                )
            }
            method => Response {
                id: Some(request.id.clone()),
                outcome: Err(ErrorObject::new(
                    ErrorCode::METHOD_NOT_FOUND,
                    format!("Method not found: {method}"),
                )),
            },
        }
    }

    fn initialize(&mut self, params: &InitializeParams) -> Result<InitializeResult, ErrorObject> {
        if self.granted.is_some() {
            return Err(ErrorObject::new(
                ErrorCode::INVALID_REQUEST,
                "Invalid Request: already initialized",
            ));
        }
        params.check_protocol()?;
        let granted = params.capabilities.intersection(&allowed(params.actor));
        tracing::info!(
            client = self.connection.id,
            name = ?params.client.name,
            version = ?params.client.version,
            actor = ?params.actor,
            "initialized"
        );
        self.granted = Some(granted.clone());
        Ok(InitializeResult {
            protocol: PROTOCOL_VERSION,
            server: Peer {
                name: env!("CARGO_PKG_NAME").to_owned(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
            },
            capabilities: granted,
        })
    }

    fn state(
        &self,
        params: &TopicsParams,
        granted: &Capabilities,
    ) -> Result<StateGetResult, ErrorObject> {
        check_topics(&params.topics, granted)?;
        Ok(self.hub.get(&params.topics))
    }

    /// Whoever asks for the config gets what is in the file now, even if it was edited by
    /// hand.
    async fn reload_config(&self, request: &Request) {
        let asked = request.params::<StateGet>();
        if asked.is_ok_and(|params| params.topics.contains(&Topic::Config)) {
            let engine = Arc::clone(&self.engine);
            // It only fails if it panics, and then the config is the last one.
            let _ = blocking(move || {
                engine.config.reload();
                Ok(())
            })
            .await;
        }
    }

    fn subscribe(
        &self,
        params: &SubscribeParams,
        granted: &Capabilities,
    ) -> Result<SubscribeResult, ErrorObject> {
        check_topics(&params.topics, granted)?;
        Ok(SubscribeResult {
            revs: self.connection.subscribe(&params.topics),
        })
    }

    /// A `library/*` method. Who may follow the library may read it.
    async fn query<M: Method>(
        &self,
        request: &Request,
        granted: &Capabilities,
        method: impl FnOnce(&Library, M::Params) -> Result<M::Result, library::Error> + Send + 'static,
    ) -> Response
    where
        M::Params: Send + 'static,
        M::Result: Send + 'static,
    {
        let outcome =
            match check_topics(&[Topic::Library], granted).and_then(|()| request.params::<M>()) {
                Ok(params) => {
                    let engine = Arc::clone(&self.engine);
                    blocking(move || Ok(method(&engine.library, params)?)).await
                }
                Err(error) => Err(error),
            };
        Response::new::<M>(request.id.clone(), outcome.as_ref().map_err(Clone::clone))
    }

    /// TEMPORARY, to be removed in D6: what the queue will do.
    async fn debug_load(
        &self,
        request: &Request,
        granted: &Capabilities,
    ) -> Result<QueueItem, ErrorObject> {
        if !granted.effects.contains(&Effect::Playback) {
            return Err(not_granted(DebugLoad::NAME));
        }
        let DebugLoadParams { recording_id } = request.params::<DebugLoad>()?;
        let engine = Arc::clone(&self.engine);
        blocking(move || {
            let (track, path) = engine.library.file(&recording_id)?;
            let item = QueueItem {
                item_id: "debug".to_owned(),
                recording_id: Some(track.recording_id),
                title: track.title,
                artist: track.artist,
                album: track.album,
                duration_ms: track.duration_ms,
            };
            Ok(engine.player.load(item, path)?)
        })
        .await
    }

    async fn run_command(
        &mut self,
        params: &CommandRunParams,
        granted: &Capabilities,
    ) -> Result<CommandRunResult, ErrorObject> {
        let call = params.call();
        let name = call.as_ref().map_or("?", |call| &call.spec().name);
        let outcome = match &call {
            Ok(call) => self.execute(call, granted).await,
            Err(error) => Err(error.clone()),
        };
        let (code, text, level) = match &outcome {
            Ok(done) => match &done.echo {
                Some(echo) => (0, echo.text.clone(), echo.level),
                None => (0, format!(": {}", typed(params)), Level::Info),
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
        tracing::info!(client = self.connection.id, name, code, "command");
        let echo = Echo {
            text: shorten(text),
            level,
        };
        self.hub.echo(&echo);
        outcome.map(|done| CommandRunResult {
            echo,
            output: done.output,
        })
    }

    async fn execute(&mut self, call: &Call, granted: &Capabilities) -> Result<Done, ErrorObject> {
        let name = &call.spec().name;
        if !granted.effects.contains(&call.effect()) {
            return Err(not_granted(name));
        }
        match call {
            Call::Shutdown(_) => {
                self.stop = true;
                Ok(Done::default())
            }
            Call::Scan(_)
            | Call::AddRoot(_)
            | Call::ListRoots(_)
            | Call::RemoveRoot(_)
            | Call::Kill(_) => {
                let (engine, call) = (Arc::clone(&self.engine), call.clone());
                blocking(move || Ok(run_in_library(&engine.library, &call)?)).await
            }
            Call::Play(PlayArgs { item: None })
            | Call::Pause(_)
            | Call::Toggle(_)
            | Call::Stop(_)
            | Call::Seek(_)
            | Call::SetVolume(_) => {
                let (engine, call) = (Arc::clone(&self.engine), call.clone());
                blocking(move || Ok(run_in_player(&engine.player, &call)?)).await
            }
            Call::Set(set) => {
                let (engine, set) = (Arc::clone(&self.engine), set.clone());
                blocking(move || Ok(run_in_config(&engine.config, &set)?)).await
            }
            // The others come in later stages.
            _ => Err(ErrorObject::new(
                ErrorCode::NOT_AVAILABLE,
                format!("{name}: ainda não disponível nesta versão"),
            )),
        }
    }
}

/// What a command answers.
#[derive(Default)]
struct Done {
    /// Without it, the echo is the command itself.
    echo: Option<Echo>,
    output: Option<Value>,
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

/// With the echoes of ishell-android.
fn run_in_config(config: &Config, SetArgs { key, value }: &SetArgs) -> Result<Done, config::Error> {
    let text = match value {
        Some(value) => {
            config.set(key, value)?;
            // `60s` and `true` are written in another way.
            format!(": set {key}={}", config.get(key)?)
        }
        None => format!(": {key}={}", config.get(key)?),
    };
    let level = Level::Info;
    Ok(Done {
        echo: Some(Echo { text, level }),
        output: None,
    })
}

/// With the echoes of ishell-android: they say what happened, and not what was typed.
fn run_in_player(player: &Player, call: &Call) -> Result<Done, player::Error> {
    let text = match call {
        Call::Play(_) => {
            player.play()?;
            ": play".to_owned()
        }
        Call::Pause(_) => {
            player.pause()?;
            ": pause".to_owned()
        }
        Call::Toggle(_) => {
            let playing = player.toggle()?;
            if playing { ": play" } else { ": pause" }.to_owned()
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
        Call::SetVolume(VolumeArgs { percent, relative }) => {
            format!(": vol {}", player.set_volume(*percent, *relative)?)
        }
        _ => unreachable!("only the calls of the player come here"),
    };
    let level = Level::Info;
    Ok(Done {
        echo: Some(Echo { text, level }),
        output: None,
    })
}

fn not_granted(name: &str) -> ErrorObject {
    ErrorObject::new(
        ErrorCode::NOT_GRANTED,
        format!("{name}: este cliente não tem permissão"),
    )
}

/// Runs what waits for the disk without stopping the other clients.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ErrorObject> + Send + 'static,
) -> Result<T, ErrorObject> {
    spawn_blocking(work).await.unwrap_or_else(|error| {
        tracing::error!(%error, "a request failed");
        let message = "Internal error".to_owned();
        Err(ErrorObject::new(ErrorCode::INTERNAL_ERROR, message))
    })
}

/// Reads the params, runs `method` and wraps what it returns.
fn reply<M: Method>(
    request: &Request,
    method: impl FnOnce(M::Params) -> Result<M::Result, ErrorObject>,
) -> Response {
    let outcome = request.params::<M>().and_then(method);
    Response::new::<M>(request.id.clone(), outcome.as_ref().map_err(Clone::clone))
}

/// The most a client can get. For now, an AI gets the same as the user: destructive
/// commands need `confirm` from both.
fn allowed(actor: Actor) -> Capabilities {
    match actor {
        Actor::User | Actor::Ai => Capabilities {
            effects: Effect::ALL
                .into_iter()
                .filter(|effect| *effect != Effect::Network)
                .collect(),
            topics: TOPICS.to_vec(),
        },
    }
}

fn check_topics(topics: &[Topic], granted: &Capabilities) -> Result<(), ErrorObject> {
    match topics.iter().find(|topic| !granted.topics.contains(topic)) {
        None => Ok(()),
        Some(topic) => Err(ErrorObject::new(
            ErrorCode::NOT_GRANTED,
            format!("tópico não concedido: {}", topic.name()),
        )),
    }
}

fn typed(params: &CommandRunParams) -> &str {
    let line = params.line.as_deref().or(params.name.as_deref());
    let line = line.unwrap_or_default().trim();
    line.strip_prefix(':').unwrap_or(line).trim()
}

fn shorten(mut text: String) -> String {
    if let Some((end, _)) = text.char_indices().nth(MAX_ECHO_CHARS) {
        text.truncate(end);
        text.push('…');
    }
    text
}
