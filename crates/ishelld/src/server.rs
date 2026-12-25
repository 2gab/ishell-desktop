// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The life of the daemon: it accepts clients until something tells it to stop.

use std::sync::Arc;
use std::time::Duration;

use tokio::signal::unix::{SignalKind, signal};
use tokio::task::{JoinSet, spawn_blocking};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::commands::Engine;
use crate::hub::Hub;
use crate::mpris;
use crate::place::{Place, StartError};
use crate::session;

/// How long the clients have to read what is left for them.
const GOODBYE: Duration = Duration::from_secs(1);

/// How long the scan has to stop. It does between two files, and what it wrote is safe
/// even if it doesn't.
const SCAN_GOODBYE: Duration = Duration::from_secs(2);

/// How long the queue has to save what the autosave had left.
const QUEUE_GOODBYE: Duration = Duration::from_secs(2);

/// How long the history has to record what was playing. If it is not enough, the next
/// daemon does it.
const HISTORY_GOODBYE: Duration = Duration::from_secs(2);

/// How long the player has to stop. One that hangs in the sound card is left behind.
const PLAYER_GOODBYE: Duration = Duration::from_secs(1);

pub async fn run(
    place: &Place,
    idle: Option<Duration>,
    hub: Arc<Hub>,
    engine: Arc<Engine>,
) -> Result<(), StartError> {
    // Before the socket: whoever sees it can already ask the daemon to stop.
    let handler = |kind| signal(kind).map_err(|error| StartError::failed("signal", error));
    let mut terminate = handler(SignalKind::terminate())?;
    let mut interrupt = handler(SignalKind::interrupt())?;
    let listener = place.listen()?;
    let mut sessions = JoinSet::new();
    let mut empty_since = Instant::now();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        pid = std::process::id(),
        "started"
    );
    let on_the_bus = tokio::spawn(mpris::run(Arc::clone(&hub), Arc::clone(&engine)));
    // What changed while there was no daemon.
    if let Err(error) = engine.library.scan(false) {
        tracing::error!(%error, "could not scan");
    }

    let reason = loop {
        let idle_at = idle
            .filter(|_| sessions.is_empty())
            .map(|idle| empty_since + idle);
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    sessions.spawn(session::run(
                        stream,
                        Arc::clone(&hub),
                        Arc::clone(&engine),
                    ));
                }
                Err(error) => {
                    // Such as too many open files: trying again at once would only spin.
                    tracing::error!(%error, "could not accept a client");
                    sleep(Duration::from_millis(100)).await;
                }
            },
            Some(_) = sessions.join_next() => empty_since = Instant::now(),
            () = sleep_until(idle_at.unwrap_or(empty_since)), if idle_at.is_some() => {
                if !engine.library.is_busy() && !engine.player.is_playing() {
                    break "idle";
                }
                empty_since = Instant::now();
            }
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
    let quiet = spawn_blocking(move || {
        // It may have a commit to make. What it plays next is of no use anymore.
        engine.queue.stop(QUEUE_GOODBYE);
        engine.player.shut_down(PLAYER_GOODBYE);
        engine.library.stop(SCAN_GOODBYE);
        // It hears from the player when it stops, and shares the database with the scan.
        engine.history.stop(HISTORY_GOODBYE);
    });
    let everyone = async { while sessions.join_next().await.is_some() {} };
    if timeout(GOODBYE, everyone).await.is_err() {
        tracing::warn!("a client did not read its last messages");
    }
    // It leaves as soon as the hub stops, but for a command that is still running.
    let _ = timeout(GOODBYE, on_the_bus).await;
    let _ = quiet.await;
    tracing::info!("stopped");
    Ok(())
}
