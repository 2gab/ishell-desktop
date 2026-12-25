// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! One client, from the connection to the end of it.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use ishell_engine::library::{self, Library};
use ishell_proto::backup::PreviewParams;
use ishell_proto::command::call::Call;
use ishell_proto::command::spec::{Effect, commands};
use ishell_proto::daemon::MAX_LINE_BYTES;
use ishell_proto::event::Topic;
use ishell_proto::history::{RecentParams, TrackPlaysParams};
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject, Message, Request, Response};
use ishell_proto::library::{
    AlbumsParams, ArtistsParams, CandidatesParams, Folders, IdsParams, SearchParams, TrackParams,
    TracksParams,
};
use ishell_proto::method::{
    Actor, Capabilities, CommandList, CommandListResult, CommandRun, CommandRunParams,
    CommandRunResult, Empty, HistoryRecent, HistoryTrack, ImportPreview, Initialize,
    InitializeParams, InitializeResult, LibraryAlbums, LibraryArtists, LibraryCandidates,
    LibraryCounts, LibraryCover, LibraryFile, LibraryFolders, LibraryIds, LibraryMissing,
    LibraryRecent, LibrarySearch, LibraryTrack, LibraryTracks, Method, PROTOCOL_VERSION, Peer,
    PlaylistDiff, PlaylistList, PlaylistLog, StateGet, StateGetResult, Subscribe, SubscribeParams,
    SubscribeResult, TopicsParams, Unsubscribe,
};
use ishell_proto::playlist::DiffParams;
use tokio::io::{AsyncRead, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::mpsc;

use crate::commands::{self, Done, Engine, blocking};
use crate::hub::{Connection, Hub, TOPICS};
use crate::lines::{Line, Lines};

/// Lines waiting for a client to read them. A client with this many loses events.
const OUTBOX: usize = 256;

/// How long who asks for the lyrics waits for the files. On a disk that is slower, what is new
/// comes in an event.
const LYRICS_PATIENCE: Duration = Duration::from_secs(1);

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

    /// Notifications and responses get no answer: the daemon expects neither. `subscribe`
    /// queues its own.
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
            Ok(Message::Request(request)) if request.method == Subscribe::NAME => {
                self.subscribe(&request).await
            }
            Ok(Message::Request(request)) => Some(self.handle(&request).await),
            Ok(Message::Notification(_) | Message::Response(_)) => None,
            Err(rejected) => Some(rejected.into()),
        }
    }

    async fn handle(&mut self, request: &Request) -> Response {
        if request.method == Initialize::NAME {
            return reply::<Initialize>(request, |params| self.initialize(&params));
        }
        let granted = match self.granted() {
            Ok(granted) => granted.clone(),
            Err(error) => {
                return Response {
                    id: Some(request.id.clone()),
                    outcome: Err(error),
                };
            }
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
                self.bring_up_to_date(request).await;
                reply::<StateGet>(request, |params| self.state(&params, &granted))
            }
            Unsubscribe::NAME => reply::<Unsubscribe>(request, |params| {
                self.connection.unsubscribe(&params.topics);
                Ok(Empty {})
            }),
            LibraryCounts::NAME => {
                let counts = |library: &Library, Empty {}| library.counts();
                self.query::<LibraryCounts>(request, &granted, counts).await
            }
            LibraryFolders::NAME => {
                let folders = |library: &Library, Empty {}| {
                    Ok(Folders {
                        folders: library.folders()?,
                    })
                };
                self.query::<LibraryFolders>(request, &granted, folders)
                    .await
            }
            LibraryArtists::NAME => {
                let artists = |library: &Library, params: ArtistsParams| {
                    library.artists(params.folder.as_deref(), params.page)
                };
                self.query::<LibraryArtists>(request, &granted, artists)
                    .await
            }
            LibraryAlbums::NAME => {
                let albums = |library: &Library, params: AlbumsParams| {
                    library.albums(params.folder.as_deref(), &params.artist, params.page)
                };
                self.query::<LibraryAlbums>(request, &granted, albums).await
            }
            LibraryTracks::NAME => {
                let tracks = |library: &Library, params: TracksParams| library.tracks(&params);
                self.query::<LibraryTracks>(request, &granted, tracks).await
            }
            LibraryTrack::NAME => {
                let track =
                    |library: &Library, params: TrackParams| library.track(&params.recording_id);
                self.query::<LibraryTrack>(request, &granted, track).await
            }
            LibraryCover::NAME => {
                let cover =
                    |library: &Library, params: TrackParams| library.cover(&params.recording_id);
                self.query::<LibraryCover>(request, &granted, cover).await
            }
            LibraryFile::NAME => {
                let file =
                    |library: &Library, params: TrackParams| library.details(&params.recording_id);
                self.query::<LibraryFile>(request, &granted, file).await
            }
            LibraryIds::NAME => {
                let ids = |library: &Library, params: IdsParams| library.ids(&params);
                self.query::<LibraryIds>(request, &granted, ids).await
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
            LibraryMissing::NAME => {
                let missing = |library: &Library, page| library.missing(page);
                self.query::<LibraryMissing>(request, &granted, missing)
                    .await
            }
            LibraryCandidates::NAME => {
                let candidates = |library: &Library, params: CandidatesParams| {
                    library.candidates(&params.identity_id)
                };
                self.query::<LibraryCandidates>(request, &granted, candidates)
                    .await
            }
            // Whoever may import may look at the file first.
            ImportPreview::NAME if !granted.effects.contains(&Effect::WriteFile) => Response {
                id: Some(request.id.clone()),
                outcome: Err(not_granted(ImportPreview::NAME)),
            },
            ImportPreview::NAME => {
                let preview = |engine: &Engine, params: PreviewParams| {
                    let Engine {
                        backup,
                        library,
                        config,
                        ..
                    } = engine;
                    Ok(backup.preview(library, config, &params.path)?)
                };
                self.query_of::<ImportPreview>(Topic::Library, request, &granted, preview)
                    .await
            }
            PlaylistList::NAME => {
                let playlists = |engine: &Engine, Empty {}| Ok(engine.queue.playlists()?);
                self.query_of::<PlaylistList>(Topic::Playlist, request, &granted, playlists)
                    .await
            }
            PlaylistLog::NAME => {
                let log = |engine: &Engine, Empty {}| Ok(engine.queue.commits()?);
                self.query_of::<PlaylistLog>(Topic::Playlist, request, &granted, log)
                    .await
            }
            PlaylistDiff::NAME => {
                let diff = |engine: &Engine, params: DiffParams| {
                    Ok(engine.queue.compare(&params.target)?)
                };
                self.query_of::<PlaylistDiff>(Topic::Playlist, request, &granted, diff)
                    .await
            }
            HistoryTrack::NAME => {
                let track = |engine: &Engine, params: TrackPlaysParams| {
                    Ok(engine.history.track(&params.recording_id)?)
                };
                self.query_of::<HistoryTrack>(Topic::History, request, &granted, track)
                    .await
            }
            HistoryRecent::NAME => {
                let recent = |engine: &Engine, params: RecentParams| {
                    Ok(engine.history.recent(params.limit)?)
                };
                self.query_of::<HistoryRecent>(Topic::History, request, &granted, recent)
                    .await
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

    fn granted(&self) -> Result<&Capabilities, ErrorObject> {
        self.granted.as_ref().ok_or_else(|| {
            ErrorObject::new(ErrorCode::NOT_INITIALIZED, "initialize has to come first")
        })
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

    /// Whoever asks for the config or for the lyrics gets what is in the files now, even if
    /// they were edited by hand. The stats are only read while someone wants them.
    async fn bring_up_to_date(&self, request: &Request) {
        let asked = request.params::<StateGet>();
        let topics = asked.map(|params| params.topics).unwrap_or_default();
        let asked = [Topic::Config, Topic::Lyrics, Topic::Stats];
        let [config, lyrics, stats] = asked.map(|topic| topics.contains(&topic));
        if config || lyrics || stats {
            let engine = Arc::clone(&self.engine);
            // It only fails if it panics, and then they are the last ones.
            let _ = blocking(move || {
                if config {
                    engine.config.reload();
                }
                if lyrics {
                    engine.lyrics.reload(LYRICS_PATIENCE);
                }
                if stats {
                    engine.stats.refresh();
                }
                Ok(())
            })
            .await;
        }
    }

    /// The answer is queued along with the subscription, and not after it: an event could
    /// come between the two. Only a refusal is left to be sent.
    async fn subscribe(&self, request: &Request) -> Option<Response> {
        let answer = |outcome: Result<&SubscribeResult, ErrorObject>| {
            Response::new::<Subscribe>(request.id.clone(), outcome)
        };
        let params = self.granted().and_then(|granted| {
            let params = request.params::<Subscribe>()?;
            check_topics(&params.topics, granted)?;
            Ok(params)
        });
        let SubscribeParams { topics, viz } = match params {
            Ok(params) => params,
            Err(error) => return Some(answer(Err(error))),
        };
        // It waits for room before the subscription, because the hub can't. It fails if the
        // client is gone, and then there is nobody to answer.
        let room = self.outbox.reserve().await.ok()?;
        self.connection.subscribe(&topics, viz, |revs| {
            let response = answer(Ok(&SubscribeResult { revs }));
            room.send(Message::Response(response).to_line());
        });
        None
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
        self.query_of::<M>(Topic::Library, request, granted, |engine, params| {
            Ok(method(&engine.library, params)?)
        })
        .await
    }

    /// A method that only reads, for who may follow `topic`.
    async fn query_of<M: Method>(
        &self,
        topic: Topic,
        request: &Request,
        granted: &Capabilities,
        method: impl FnOnce(&Engine, M::Params) -> Result<M::Result, ErrorObject> + Send + 'static,
    ) -> Response
    where
        M::Params: Send + 'static,
        M::Result: Send + 'static,
    {
        let outcome = match check_topics(&[topic], granted).and_then(|()| request.params::<M>()) {
            Ok(params) => {
                let engine = Arc::clone(&self.engine);
                blocking(move || method(&engine, params)).await
            }
            Err(error) => Err(error),
        };
        Response::new::<M>(request.id.clone(), outcome.as_ref().map_err(Clone::clone))
    }

    async fn run_command(
        &mut self,
        params: &CommandRunParams,
        granted: &Capabilities,
    ) -> Result<CommandRunResult, ErrorObject> {
        let call = params.call();
        let name = call.as_ref().map_or("?", |call| &call.spec().name);
        let outcome = match &call {
            Ok(call) if !granted.effects.contains(&call.effect()) => Err(not_granted(name)),
            Ok(Call::Shutdown(_)) => {
                self.stop = true;
                Ok(Done::default())
            }
            Ok(call) => commands::execute(&self.engine, call).await,
            Err(error) => Err(error.clone()),
        };
        commands::report(&self.hub, self.connection.id, name, typed(params), outcome)
    }
}

fn not_granted(name: &str) -> ErrorObject {
    ErrorObject::new(
        ErrorCode::NOT_GRANTED,
        format!("{name}: este cliente não tem permissão"),
    )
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
