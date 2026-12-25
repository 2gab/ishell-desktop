// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! A connection to the daemon.

use std::fmt;
use std::io::{self, BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use ishell_proto::command::spec::Effect;
use ishell_proto::event::{Event, Topic};
use ishell_proto::jsonrpc::{ErrorObject, Id, Message, Request};
use ishell_proto::method::{
    Actor, Capabilities, CommandRun, Initialize, InitializeParams, Method, PROTOCOL_VERSION, Peer,
};

/// Every answer is immediate: a daemon that takes this long is stuck.
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub enum Error {
    /// Nobody is at the socket, or whoever was there is leaving.
    NoDaemon,
    /// The daemon refused what was asked.
    Refused(ErrorObject),
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDaemon => f.write_str("o ishelld não está rodando"),
            Self::Refused(error) => f.write_str(&error.message),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            ErrorKind::WouldBlock | ErrorKind::TimedOut => {
                Self::Failed("o ishelld não respondeu".to_owned())
            }
            _ => Self::Failed(format!("conexão com o ishelld: {error}")),
        }
    }
}

pub struct Client {
    stream: BufReader<UnixStream>,
    last_id: i64,
    /// What the daemon lets this client do.
    pub granted: Capabilities,
}

impl Client {
    /// `name` is who is connecting, for the log of the daemon.
    pub fn connect(socket: &Path, name: &str) -> Result<Self, Error> {
        let stream = UnixStream::connect(socket).map_err(|error| match error.kind() {
            // Refused is a socket left by a daemon that died.
            ErrorKind::NotFound | ErrorKind::ConnectionRefused => Error::NoDaemon,
            _ => Error::Failed(format!("{}: {error}", socket.display())),
        })?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let mut client = Self {
            stream: BufReader::new(stream),
            last_id: 0,
            granted: Capabilities::default(),
        };
        client.initialize(name)?;
        Ok(client)
    }

    fn initialize(&mut self, name: &str) -> Result<(), Error> {
        let params = InitializeParams {
            protocol: PROTOCOL_VERSION,
            client: Peer {
                name: name.to_owned(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
            },
            actor: Actor::User,
            capabilities: Capabilities {
                effects: Effect::ALL.to_vec(),
                topics: Topic::ALL.to_vec(),
            },
        };
        self.granted = self.call::<Initialize>(&params)?.capabilities;
        Ok(())
    }

    pub fn call<M: Method>(&mut self, params: &M::Params) -> Result<M::Result, Error> {
        // An export of a large library takes as long as it takes.
        if M::NAME == CommandRun::NAME {
            self.stream.get_ref().set_read_timeout(None)?;
        }
        self.last_id += 1;
        let id = Id::Number(self.last_id);
        let mut line = Message::Request(Request::new::<M>(id.clone(), params)).to_line();
        line.push('\n');
        self.stream
            .get_mut()
            .write_all(line.as_bytes())
            .map_err(closed_or_failed)?;
        loop {
            // Events may come first. Nothing here calls a method after `subscribe`.
            match self.read()?.ok_or(Error::NoDaemon)? {
                Message::Response(response) if response.id.as_ref() == Some(&id) => {
                    return response.result::<M>().map_err(Error::Refused);
                }
                _ => {}
            }
        }
    }

    /// Waits for the next event of a topic this version knows. `None` when the daemon
    /// has closed the connection.
    pub fn next_event(&mut self) -> Result<Option<Event>, Error> {
        self.stream.get_ref().set_read_timeout(None)?;
        while let Some(message) = self.read()? {
            if let Message::Notification(notification) = message
                && let Ok(event) = Event::from_notification(notification)
            {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }

    /// The two directions of the connection, for whoever sends without waiting for the
    /// answers. Reading waits for as long as it takes.
    pub fn split(self) -> Result<(Reader, UnixStream), Error> {
        self.stream.get_ref().set_read_timeout(None)?;
        let writer = self.stream.get_ref().try_clone()?;
        Ok((Reader(self), writer))
    }

    /// Waits for the daemon to close the connection.
    pub fn wait_for_the_end(mut self) -> Result<(), Error> {
        while self.read()?.is_some() {}
        Ok(())
    }

    fn read(&mut self) -> Result<Option<Message>, Error> {
        let mut line = String::new();
        match self.stream.read_line(&mut line) {
            Ok(0) => Ok(None),
            Ok(_) => Message::from_line(&line)
                .map(Some)
                .map_err(|rejected| Error::Failed(rejected.error.message)),
            Err(error) if error.kind() == ErrorKind::ConnectionReset => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

pub struct Reader(Client);

impl Reader {
    /// The next message, or `None` when the connection is over. One that this version
    /// doesn't understand is skipped.
    pub fn next(&mut self) -> Option<Message> {
        loop {
            let mut line = String::new();
            match self.0.stream.read_line(&mut line) {
                Ok(0) | Err(_) => return None,
                Ok(_) => {}
            }
            if let Ok(message) = Message::from_line(&line) {
                return Some(message);
            }
        }
    }
}

fn closed_or_failed(error: io::Error) -> Error {
    match error.kind() {
        ErrorKind::BrokenPipe | ErrorKind::ConnectionReset => Error::NoDaemon,
        _ => error.into(),
    }
}
