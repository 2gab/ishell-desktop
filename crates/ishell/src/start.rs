// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finds the daemon, or starts one.

use std::env;
use std::io::{ErrorKind, Read};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use ishell_proto::daemon::{self, EXIT_ALREADY_RUNNING};

use crate::client::{Client, Error};

/// How long a daemon has to open its socket.
const PATIENCE: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(20);

pub fn connect(name: &str) -> Result<Client, Error> {
    Client::connect(&socket()?, name)
}

/// Connects, starting a daemon if there is none. Two of these at the same time may
/// start two, but only one gets the lock; the other ends and both connect to the
/// first.
pub fn connect_or_start(name: &str) -> Result<Client, Error> {
    let socket = socket()?;
    let deadline = Instant::now() + PATIENCE;
    let mut started: Option<Child> = None;
    loop {
        match Client::connect(&socket, name) {
            Err(Error::NoDaemon) => {}
            outcome => return outcome,
        }
        if Instant::now() > deadline {
            return Err(Error::Failed(
                "o ishelld não ficou pronto a tempo; veja o log dele".to_owned(),
            ));
        }
        started = match started {
            None => Some(spawn()?),
            Some(child) => still_starting(child)?,
        };
        sleep(PAUSE);
    }
}

/// Connects again after the daemon went away. One that was told to stop took its socket
/// with it, and is not started behind the back of whoever stopped it. One that died left
/// the socket, and is replaced.
pub fn reconnect(name: &str) -> Result<Client, Error> {
    let socket = socket()?;
    match Client::connect(&socket, name) {
        Err(Error::NoDaemon) if socket.exists() => connect_or_start(name),
        outcome => outcome,
    }
}

fn socket() -> Result<PathBuf, Error> {
    daemon::directory(env::var_os("XDG_RUNTIME_DIR"))
        .map(|directory| daemon::socket(&directory))
        .map_err(|error| Error::Failed(error.to_string()))
}

fn spawn() -> Result<Child, Error> {
    let program = program();
    Command::new(&program)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // For the reason, if it doesn't start.
        .stderr(Stdio::piped())
        // It outlives this process: no Ctrl-C from its terminal, and no directory
        // that can't be unmounted.
        .process_group(0)
        .current_dir("/")
        .spawn()
        .map_err(|error| match error.kind() {
            ErrorKind::NotFound => Error::Failed(
                "ishelld não encontrado: ele fica na mesma pasta do ishell, ou no PATH".to_owned(),
            ),
            _ => Error::Failed(format!("{}: {error}", program.display())),
        })
}

/// The one installed with this program, or the first in `PATH`.
fn program() -> PathBuf {
    env::current_exe()
        .ok()
        .map(|path| path.with_file_name("ishelld"))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| "ishelld".into())
}

/// `None` if the daemon found another one: either it answers soon, or it was already
/// leaving and a new one has to start.
fn still_starting(mut child: Child) -> Result<Option<Child>, Error> {
    let failed = |error| Error::Failed(format!("ishelld: {error}"));
    let Some(status) = child.try_wait().map_err(failed)? else {
        return Ok(Some(child));
    };
    if status.code() == Some(EXIT_ALREADY_RUNNING.into()) {
        return Ok(None);
    }
    let mut reason = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        // Without it, the status is what there is to say.
        let _ = stderr.read_to_string(&mut reason);
    }
    let reason = reason.trim();
    Err(Error::Failed(if reason.is_empty() {
        format!("o ishelld não subiu: {status}")
    } else {
        reason.to_owned()
    }))
}
