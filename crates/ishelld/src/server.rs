// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The life of the daemon: it accepts clients until something tells it to stop.

use std::sync::Arc;
use std::time::Duration;

use tokio::signal::unix::{SignalKind, signal};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::hub::Hub;
use crate::place::{Place, StartError};
use crate::session;

/// How long the clients have to read what is left for them.
const GOODBYE: Duration = Duration::from_secs(1);

pub async fn run(place: &Place, idle: Option<Duration>) -> Result<(), StartError> {
    // Before the socket: whoever sees it can already ask the daemon to stop.
    let handler = |kind| signal(kind).map_err(|error| StartError::failed("signal", error));
    let mut terminate = handler(SignalKind::terminate())?;
    let mut interrupt = handler(SignalKind::interrupt())?;
    let listener = place.listen()?;
    let hub = Arc::new(Hub::new());
    let mut sessions = JoinSet::new();
    let mut empty_since = Instant::now();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        pid = std::process::id(),
        "started"
    );

    let reason = loop {
        let idle_at = idle
            .filter(|_| sessions.is_empty())
            .map(|idle| empty_since + idle);
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    sessions.spawn(session::run(stream, Arc::clone(&hub)));
                }
                Err(error) => {
                    // Such as too many open files: trying again at once would only spin.
                    tracing::error!(%error, "could not accept a client");
                    sleep(Duration::from_millis(100)).await;
                }
            },
            Some(_) = sessions.join_next() => empty_since = Instant::now(),
            () = sleep_until(idle_at.unwrap_or(empty_since)), if idle_at.is_some() => break "idle",
            () = hub.stopped() => break ":shutdown",
            _ = terminate.recv() => break "SIGTERM",
            _ = interrupt.recv() => break "SIGINT",
        }
    };

    tracing::info!(reason, "stopping");
    // First the socket, so that nobody else finds this daemon.
    drop(listener);
    place.remove_socket();
    hub.stop();
    let everyone = async { while sessions.join_next().await.is_some() {} };
    if timeout(GOODBYE, everyone).await.is_err() {
        tracing::warn!("a client did not read its last messages");
    }
    tracing::info!("stopped");
    Ok(())
}
