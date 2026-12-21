// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! One client, from the connection to the end of it.

use std::io;
use std::sync::Arc;

use ishell_proto::command::call::Call;
use ishell_proto::command::spec::{Effect, commands};
use ishell_proto::daemon::MAX_LINE_BYTES;
use ishell_proto::event::{Echo, Level, Topic};
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject, Message, Request, Response};
use ishell_proto::method::{
    Actor, Capabilities, CommandList, CommandListResult, CommandRun, CommandRunParams,
    CommandRunResult, Empty, Initialize, InitializeParams, InitializeResult, Method,
    PROTOCOL_VERSION, Peer, StateGet, StateGetResult, Subscribe, SubscribeParams, SubscribeResult,
    TopicsParams, Unsubscribe,
};
use tokio::io::{AsyncRead, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::mpsc;

use crate::hub::{Connection, Hub, TOPICS};
use crate::lines::{Line, Lines};

/// Lines waiting for a client to read them. A client with this many loses events.
const OUTBOX: usize = 256;

/// An echo is one line on a screen, and goes to every subscriber.
const MAX_ECHO_CHARS: usize = 500;

pub async fn run(stream: UnixStream, hub: Arc<Hub>) {
    let (reader, writer) = stream.into_split();
    let (outbox, queued) = mpsc::channel(OUTBOX);
    let session = Session {
        connection: hub.connect(outbox.clone()),
        hub,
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
            let Some(response) = self.answer(&line) else {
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
    fn answer(&mut self, line: &Line) -> Option<Response> {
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
            Ok(Message::Request(request)) => Some(self.handle(&request)),
            Ok(Message::Notification(_) | Message::Response(_)) => None,
            Err(rejected) => Some(rejected.into()),
        }
    }

    fn handle(&mut self, request: &Request) -> Response {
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
                reply::<CommandRun>(request, |params| self.run_command(&params, &granted))
            }
            StateGet::NAME => reply::<StateGet>(request, |params| self.state(&params, &granted)),
            Subscribe::NAME => {
                reply::<Subscribe>(request, |params| self.subscribe(&params, &granted))
            }
            Unsubscribe::NAME => reply::<Unsubscribe>(request, |params| {
                self.connection.unsubscribe(&params.topics);
                Ok(Empty {})
            }),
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

    fn run_command(
        &mut self,
        params: &CommandRunParams,
        granted: &Capabilities,
    ) -> Result<CommandRunResult, ErrorObject> {
        let call = params.call();
        let name = call.as_ref().map_or("?", |call| &call.spec().name);
        let outcome = match &call {
            Ok(call) => self.execute(call, granted),
            Err(error) => Err(error.clone()),
        };
        let (code, text, level) = match &outcome {
            Ok(()) => (0, format!(": {}", typed(params)), Level::Info),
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
        outcome.map(|()| CommandRunResult { echo, output: None })
    }

    fn execute(&mut self, call: &Call, granted: &Capabilities) -> Result<(), ErrorObject> {
        let name = &call.spec().name;
        if !granted.effects.contains(&call.effect()) {
            return Err(ErrorObject::new(
                ErrorCode::NOT_GRANTED,
                format!("{name}: este cliente não tem permissão"),
            ));
        }
        match call {
            Call::Shutdown(_) => {
                self.stop = true;
                Ok(())
            }
            // The others need the engine.
            _ => Err(ErrorObject::new(
                ErrorCode::NOT_AVAILABLE,
                format!("{name}: ainda não disponível nesta versão"),
            )),
        }
    }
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
