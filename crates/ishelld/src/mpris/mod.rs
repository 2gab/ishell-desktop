// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The player on the D-Bus of the session, as MPRIS says: the media keys, `playerctl` and the
//! bars of the desktop. It reads what the clients of the socket read, and runs their commands.
//!
//! <https://specifications.freedesktop.org/mpris-spec/latest/>

mod view;

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ishell_engine::library::rules::file_uri;
use ishell_proto::command::call::{Call, NoArgs, PlayArgs, SeekArgs, VolumeArgs};
use ishell_proto::event::{PlayerState, QueueState};
use tokio::sync::{Mutex, watch};
use tokio::time::{sleep, timeout};
use zbus::fdo::{self, RequestNameFlags};
use zbus::names::InterfaceName;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, ObjectPath, Variant, connection, interface};

use crate::commands::{self, Engine, blocking};
use crate::hub::Hub;
use view::View;

const PATH: &str = "/org/mpris/MediaPlayer2";
const NAME: &str = "org.mpris.MediaPlayer2.ishell";
const PLAYER: InterfaceName<'static> =
    InterfaceName::from_static_str_unchecked("org.mpris.MediaPlayer2.Player");

/// The key of the config.
const KEY: &str = "mpris";

/// How long the bus has to answer.
const PATIENCE: Duration = Duration::from_secs(5);

/// How long until another try, without a bus. To try is only to open a socket.
const AGAIN: Duration = Duration::from_secs(30);

/// How long after a change the bus is told, so that many together are one. It is also how long
/// the queue has to hear that a track ended, before it is asked if it is at rest.
const SETTLE: Duration = Duration::from_millis(50);

/// Stays on the bus while the config says so, until the daemon stops. Without a bus the daemon
/// goes on, and the config says why the keys do nothing.
pub async fn run(hub: Arc<Hub>, engine: Arc<Engine>) {
    let mut changes = hub.changes();
    let mut last_problem = None;
    loop {
        let on = engine.config.mpris();
        let problem = if on {
            match connect(&hub, &engine).await {
                Ok(service) => {
                    last_problem = None;
                    notice(&engine, None).await;
                    match service.follow(&mut changes).await {
                        End::Stopped => return,
                        End::TurnedOff => continue,
                        End::Lost => Some(Problem {
                            shown: "a conexão com o D-Bus caiu: teclas de mídia desligadas",
                            detail: "the connection was closed".to_owned(),
                        }),
                    }
                }
                Err(problem) => Some(problem),
            }
        } else {
            None
        };
        if let Some(problem) = &problem
            && last_problem.as_ref() != Some(&problem.detail)
        {
            tracing::warn!(reason = problem.detail, "no MPRIS");
        }
        notice(&engine, problem.as_ref().map(|problem| problem.shown)).await;
        last_problem = problem.map(|problem| problem.detail);
        // Until it is turned on or off, or it is time to try again.
        let again = sleep(AGAIN);
        tokio::pin!(again);
        while engine.config.mpris() == on {
            tokio::select! {
                () = hub.stopped() => return,
                () = &mut again, if on => break,
                _ = changes.changed() => {}
            }
        }
    }
}

struct Problem {
    /// Beside the key, in the config.
    shown: &'static str,
    /// For the log.
    detail: String,
}

/// The config waits for its file, which is not for the thread of everyone.
async fn notice(engine: &Arc<Engine>, text: Option<&'static str>) {
    let engine = Arc::clone(engine);
    // It only fails if it panics, and then the log says it.
    let _ = blocking(move || {
        engine.config.set_notice(KEY, text.map(str::to_owned));
        Ok(())
    })
    .await;
}

async fn connect(hub: &Arc<Hub>, engine: &Arc<Engine>) -> Result<Service, Problem> {
    let remote = Remote {
        hub: Arc::clone(hub),
        engine: Arc::clone(engine),
        turn: Arc::default(),
    };
    let connecting = connection::Builder::session()
        .method_timeout(PATIENCE)
        .serve_at(PATH, Root)
        .serve_at(PATH, remote.clone())
        .build();
    let no_bus = |detail: String| Problem {
        shown: "sem D-Bus da sessão: teclas de mídia desligadas",
        detail,
    };
    let bus = match timeout(PATIENCE, connecting).await {
        Ok(Ok(bus)) => bus,
        Ok(Err(error)) => return Err(no_bus(error.to_string())),
        Err(_) => return Err(no_bus("the bus doesn't answer".to_owned())),
    };
    let name = take_name(&bus).await.map_err(|error| Problem {
        shown: "o D-Bus recusou o nome do ishell: teclas de mídia desligadas",
        detail: error.to_string(),
    })?;
    tracing::info!(name, "on the D-Bus");
    Ok(Service { remote, bus })
}

/// With another ishelld there, the name has the pid, as the specification says. The one who
/// came first keeps its own.
async fn take_name(bus: &Connection) -> zbus::Result<String> {
    let mine = format!("{NAME}.instance{}", std::process::id());
    let flags = RequestNameFlags::DO_NOT_QUEUE;
    match bus.request_name_with_flags(NAME, flags).await {
        Ok(_) => Ok(NAME.to_owned()),
        Err(zbus::Error::NameTaken) => {
            bus.request_name_with_flags(mine.as_str(), flags).await?;
            Ok(mine)
        }
        Err(error) => Err(error),
    }
}

struct Service {
    remote: Remote,
    bus: Connection,
}

enum End {
    Stopped,
    TurnedOff,
    Lost,
}

impl Service {
    /// Tells the bus what changes, until there is no reason to.
    async fn follow(self, changes: &mut watch::Receiver<()>) -> End {
        let Self { remote, bus } = self;
        let emitter =
            SignalEmitter::from_parts(bus.clone(), ObjectPath::from_static_str_unchecked(PATH));
        // What changed while it connected is still to be seen: it may have been turned off.
        let (mut player, mut view) = remote.now().await;
        let end = loop {
            tokio::select! {
                () = remote.hub.stopped() => break End::Stopped,
                () = bus.closed() => break End::Lost,
                _ = changes.changed() => sleep(SETTLE).await,
            }
            changes.mark_unchanged();
            if !remote.engine.config.mpris() {
                break End::TurnedOff;
            }
            let Some((new_player, new_view)) = remote.at_rest().await else {
                continue;
            };
            let told = tell(&emitter, (&player, &view), (&new_player, &new_view));
            if let Err(error) = told.await {
                // If the bus is gone, the next turn knows.
                tracing::debug!(%error, "a signal was not sent");
            }
            (player, view) = (new_player, new_view);
        };
        // The name goes with it.
        let _ = bus.close().await;
        end
    }
}

async fn tell(
    emitter: &SignalEmitter<'_>,
    before: (&PlayerState, &View),
    now: (&PlayerState, &View),
) -> zbus::Result<()> {
    let changes = before.1.changes(now.1);
    if !changes.is_empty() {
        let gone = Cow::Borrowed(&[][..]);
        fdo::Properties::properties_changed(emitter, PLAYER, changes, gone).await?;
    }
    if view::jumped(before.0, now.0) {
        let position = view::microseconds(now.0.position_ms);
        Remote::seeked(emitter, position).await?;
    }
    Ok(())
}

/// The application. There is no window to raise, and `ishelld` ends by itself.
struct Root;

#[interface(name = "org.mpris.MediaPlayer2", introspection_docs = false)]
impl Root {
    fn raise(&self) {}

    fn quit(&self) {}

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_quit(&self) -> bool {
        false
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_raise(&self) -> bool {
        false
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn identity(&self) -> &'static str {
        "ishell"
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

/// The player, as the bus sees it.
#[derive(Clone)]
struct Remote {
    hub: Arc<Hub>,
    engine: Arc<Engine>,
    /// One command at a time, in the order they come.
    turn: Arc<Mutex<()>>,
}

impl Remote {
    async fn now(&self) -> (PlayerState, View) {
        self.with_art(self.hub.playback(both)).await
    }

    /// The same, with no operation of the queue halfway: to go to another track is to stop, load
    /// it and play, and a bar would blink. `None` only if it panics.
    async fn at_rest(&self) -> Option<(PlayerState, View)> {
        let (hub, engine) = (Arc::clone(&self.hub), Arc::clone(&self.engine));
        let read = blocking(move || Ok(engine.queue.at_rest(|| hub.playback(both)))).await;
        Some(self.with_art(read.ok()?).await)
    }

    async fn with_art(&self, (player, mut view): (PlayerState, View)) -> (PlayerState, View) {
        if let Some(track) = &mut view.track {
            track.art = self.art(track.recording_id.clone()).await;
        }
        (player, view)
    }

    fn view(&self) -> View {
        self.hub.playback(View::of)
    }

    /// The URL of the cover, only while it is a file. It is looked for each time: it may have
    /// just been put there, or taken away.
    async fn art(&self, recording_id: Option<String>) -> Option<String> {
        let (engine, id) = (Arc::clone(&self.engine), recording_id?);
        let found = blocking(move || Ok(engine.library.cover_file(&id)?)).await;
        // A track that isn't there has no cover.
        let path = found.ok().flatten()?;
        Some(file_uri(&path))
    }

    /// The same as a client that sends the command, with the echo that everyone sees.
    async fn run(&self, call: Call) -> fdo::Result<()> {
        let _turn = self.turn.lock().await;
        self.run_now(&call).await
    }

    /// For who has the turn.
    async fn run_now(&self, call: &Call) -> fdo::Result<()> {
        let outcome = commands::execute(&self.engine, call).await;
        let name = &call.spec().name;
        commands::report(&self.hub, KEY, name, name, outcome)
            .map(|_| ())
            .map_err(|error| fdo::Error::Failed(error.message))
    }

    fn position_ms(&self) -> u64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_millis() as u64);
        self.hub
            .playback(|player, _| view::position_ms(player, now))
    }
}

fn both(player: &PlayerState, queue: &QueueState) -> (PlayerState, View) {
    (player.clone(), View::of(player, queue))
}

/// What the specification calls the player. Each call waits for the one before it.
#[interface(
    name = "org.mpris.MediaPlayer2.Player",
    spawn = false,
    introspection_docs = false
)]
impl Remote {
    async fn next(&self) -> fdo::Result<()> {
        self.run(Call::Next(NoArgs {})).await
    }

    async fn previous(&self) -> fdo::Result<()> {
        self.run(Call::Previous(NoArgs {})).await
    }

    async fn pause(&self) -> fdo::Result<()> {
        self.run(Call::Pause(NoArgs {})).await
    }

    async fn play_pause(&self) -> fdo::Result<()> {
        self.run(Call::Toggle(NoArgs {})).await
    }

    async fn stop(&self) -> fdo::Result<()> {
        self.run(Call::Stop(NoArgs {})).await
    }

    async fn play(&self) -> fdo::Result<()> {
        self.run(Call::Play(PlayArgs::default())).await
    }

    /// Past the end it is the same as `Next`, and before the start it is the start.
    async fn seek(&self, offset: i64) -> fdo::Result<()> {
        let Some(track) = self.view().track else {
            return Ok(());
        };
        let to = view::microseconds(self.position_ms()).saturating_add(offset);
        if track.length_us.is_some_and(|length| to > length) {
            return self.next().await;
        }
        self.run(Call::Seek(SeekArgs {
            position_ms: offset / 1000,
            relative: true,
        }))
        .await
    }

    /// Ignored if the track is no longer the one that the client saw, or if it doesn't have this
    /// position.
    async fn set_position(&self, track_id: ObjectPath<'_>, position: i64) -> fdo::Result<()> {
        let Some(track) = self.view().track else {
            return Ok(());
        };
        let is_out = position < 0 || track.length_us.is_some_and(|length| position > length);
        if track.id != track_id || is_out {
            return Ok(());
        }
        self.run(Call::Seek(SeekArgs {
            position_ms: position / 1000,
            relative: false,
        }))
        .await
    }

    /// Of the specification, and there is no scheme that it takes.
    fn open_uri(&self, _uri: &str) -> fdo::Result<()> {
        let text = "ishell only plays what is in its library";
        Err(fdo::Error::NotSupported(text.to_owned()))
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &'static str {
        self.view().status
    }

    #[zbus(property)]
    fn loop_status(&self) -> &'static str {
        self.view().loop_status
    }

    /// `:repeat` goes to the next one, so it is run until it gets there.
    #[zbus(property)]
    async fn set_loop_status(&self, status: String) -> fdo::Result<()> {
        let Some(wanted) = view::repeat(&status) else {
            return Err(fdo::Error::InvalidArgs(format!("LoopStatus: {status}")));
        };
        let _turn = self.turn.lock().await;
        for _ in 0..2 {
            if self.hub.playback(|player, _| player.repeat) == wanted {
                break;
            }
            self.run_now(&Call::CycleRepeat(NoArgs {})).await?;
        }
        Ok(())
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.view().shuffle
    }

    #[zbus(property)]
    async fn set_shuffle(&self, shuffle: bool) -> fdo::Result<()> {
        let _turn = self.turn.lock().await;
        if self.hub.playback(|player, _| player.shuffle) == shuffle {
            return Ok(());
        }
        self.run_now(&Call::ToggleShuffle(NoArgs {})).await
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.view().volume
    }

    #[zbus(property)]
    async fn set_volume(&self, volume: f64) -> fdo::Result<()> {
        let percent = (volume * 100.0).round().clamp(0.0, 100.0) as i16;
        self.run(Call::SetVolume(VolumeArgs {
            percent,
            relative: false,
        }))
        .await
    }

    #[zbus(property)]
    async fn metadata(&self) -> HashMap<&'static str, Variant<'static>> {
        let (_, view) = self.now().await;
        view.metadata()
    }

    /// Nobody is told of it as it moves, only when it jumps, by `Seeked`.
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        view::microseconds(self.position_ms())
    }

    /// Always the normal one.
    #[zbus(property(emits_changed_signal = "const"))]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn minimum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn maximum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.view().can_go_next
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.view().can_go_previous
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.view().can_play
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.view().can_pause
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.view().can_pause
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }
}
