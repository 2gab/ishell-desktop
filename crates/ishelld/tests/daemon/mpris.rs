// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The daemon on a D-Bus of its own, never the one of who runs the tests.

use std::collections::HashMap;
use std::io;
use std::pin::Pin;

use tokio::runtime::Runtime;
use tokio::time::timeout;
use zbus::export::futures_core::Stream;
use zbus::message::Type;
use zbus::{Connection, MatchRule, Message, MessageStream, ObjectPath, OwnedVariant, Variant};

use super::*;

const NAME: &str = "org.mpris.MediaPlayer2.ishell";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// A `dbus-daemon`, which goes away with everything it has at the end of the test, also when it
/// fails.
struct Bus {
    daemon: Child,
    address: String,
    /// Where its socket is. It is deleted after the daemon ends.
    _directory: TempDir,
}

impl Bus {
    /// `None` without the program, and then the test has nothing to do. With
    /// `ISHELL_REQUIRE_DBUS=1`, as in CI, that is a failure.
    fn start() -> Option<Self> {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("bus");
        let started = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .arg(format!("--address=unix:path={}", socket.display()))
            .env("XDG_RUNTIME_DIR", directory.path())
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdout(Stdio::piped())
            .spawn();
        let mut daemon = match started {
            Ok(daemon) => daemon,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let required = std::env::var_os("ISHELL_REQUIRE_DBUS");
                assert!(
                    required.is_none_or(|value| value != "1"),
                    "ISHELL_REQUIRE_DBUS=1, and there is no dbus-daemon"
                );
                // Not `eprintln!`, which is only shown for a test that fails.
                let text = "SKIPPED a test of MPRIS: there is no dbus-daemon in PATH";
                let mut stderr = io::stderr();
                writeln!(stderr, "{text}").unwrap();
                return None;
            }
            Err(error) => panic!("dbus-daemon: {error}"),
        };
        let mut address = String::new();
        let output = daemon.stdout.take().unwrap();
        let read = BufReader::new(output).read_line(&mut address);
        let bus = Self {
            daemon,
            address: address.trim().to_owned(),
            _directory: directory,
        };
        assert!(read.unwrap() > 0, "dbus-daemon said no address");
        Some(bus)
    }

    fn home(&self) -> Home {
        Home {
            bus: Some(self.address.clone()),
            ..Home::new()
        }
    }

    fn desktop(&self) -> Desktop {
        Desktop::new(&self.address)
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// What a bar or the media keys do.
struct Desktop {
    runtime: Runtime,
    bus: Connection,
    signals: MessageStream,
}

type Values = HashMap<String, OwnedVariant>;

impl Desktop {
    fn new(address: &str) -> Self {
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.enable_all().build().unwrap();
        let (bus, signals) = runtime.block_on(async {
            let bus = zbus::connection::Builder::address(address)
                .method_timeout(PATIENCE)
                .build()
                .await
                .unwrap();
            let rule = MatchRule::builder()
                .msg_type(Type::Signal)
                .path(PATH)
                .build()
                .unwrap();
            let most = Some(1_000.try_into().unwrap());
            let signals = MessageStream::for_match_rule(rule, &bus, most).await;
            (bus, signals.unwrap())
        });
        Self {
            runtime,
            bus,
            signals,
        }
    }

    fn call_at<B>(
        &self,
        name: &str,
        interface: &str,
        method: &str,
        body: &B,
    ) -> zbus::Result<Message>
    where
        B: serde::Serialize + zbus::DynamicType,
    {
        let bus = &self.bus;
        self.runtime
            .block_on(bus.call_method(Some(name), PATH, Some(interface), method, body))
    }

    /// A method of the player.
    fn call<B>(&self, method: &str, body: &B)
    where
        B: serde::Serialize + zbus::DynamicType,
    {
        self.call_at(NAME, PLAYER, method, body).unwrap();
    }

    fn all_of(&self, interface: &str) -> Values {
        let answer = self.call_at(NAME, PROPERTIES, "GetAll", &(interface,));
        answer.unwrap().body().deserialize().unwrap()
    }

    fn get(&self, property: &str) -> OwnedVariant {
        self.all_of(PLAYER).remove(property).unwrap()
    }

    fn set(&self, property: &str, value: Variant<'_>) -> zbus::Result<()> {
        let body = (PLAYER, property, value);
        self.call_at(NAME, PROPERTIES, "Set", &body).map(|_| ())
    }

    fn metadata(&self) -> Values {
        values(&self.get("Metadata"))
    }

    fn title(&self) -> String {
        text(&self.metadata()["xesam:title"])
    }

    /// The players on the bus.
    fn players(&self) -> Vec<String> {
        let name = "org.freedesktop.DBus";
        let answer = self.call_at(name, name, "ListNames", &());
        let mut names: Vec<String> = answer.unwrap().body().deserialize().unwrap();
        names.retain(|name| name.starts_with("org.mpris.MediaPlayer2."));
        names.sort();
        names
    }

    fn wait_for_players(&self, expected: &[&str]) {
        let deadline = Instant::now() + PATIENCE;
        while self.players() != expected {
            let players = self.players();
            assert!(Instant::now() < deadline, "{players:?}, not {expected:?}");
            sleep(Duration::from_millis(10));
        }
    }

    /// The next signal, by its name.
    fn signal(&mut self) -> (String, Message) {
        let signals = &mut self.signals;
        let next = std::future::poll_fn(|context| Pin::new(&mut *signals).poll_next(context));
        let next = self
            .runtime
            .block_on(async { timeout(PATIENCE, next).await });
        let message = next.expect("no signal came").unwrap().unwrap();
        let name = message.header().member().unwrap().to_string();
        (name, message)
    }

    /// What changed, up to the first time that this property did, and its value then.
    fn until_changed(&mut self, property: &str) -> OwnedVariant {
        loop {
            let (name, message) = self.signal();
            if name == "PropertiesChanged" {
                let body = message.body();
                let (interface, mut changed, gone): (String, Values, Vec<String>) =
                    body.deserialize().unwrap();
                assert_eq!(interface, PLAYER);
                assert!(gone.is_empty());
                assert!(!changed.contains_key("Position"));
                if let Some(value) = changed.remove(property) {
                    return value;
                }
            }
        }
    }

    /// The position of the next `Seeked`, in seconds.
    fn until_seeked(&mut self) -> f64 {
        loop {
            let (name, message) = self.signal();
            if name == "Seeked" {
                let position: i64 = message.body().deserialize().unwrap();
                return position as f64 / 1e6;
            }
        }
    }
}

fn text(value: &Variant<'_>) -> String {
    value.downcast_ref::<String>().unwrap()
}

fn values(value: &OwnedVariant) -> Values {
    value.try_clone().unwrap().try_into().unwrap()
}

/// What the config says beside `mpris`.
fn notice(client: &mut Client) -> Value {
    let config = client.topic("config");
    let entries = config["entries"].as_array().unwrap();
    let entry = entries.iter().find(|entry| entry["key"] == "mpris");
    entry.unwrap()["warning"].clone()
}

fn wait_for_notice(client: &mut Client, expected: &Value) {
    let deadline = Instant::now() + PATIENCE;
    while notice(client) != *expected {
        let notice = notice(client);
        assert!(Instant::now() < deadline, "{notice}, not {expected}");
        sleep(Duration::from_millis(10));
    }
}

#[test]
fn play_pause_changes_the_state_and_is_told() {
    let Some(bus) = Bus::start() else { return };
    let home = bus.home();
    let (_daemon, mut client) = with_queue(&home, &["farol", "mare"]);
    let mut desktop = bus.desktop();
    desktop.wait_for_players(&[NAME]);
    let root = desktop.all_of("org.mpris.MediaPlayer2");
    assert_eq!(text(&root["Identity"]), "ishell");
    assert_eq!(*root["CanQuit"], false.into());
    assert_eq!(*root["CanRaise"], false.into());
    assert!(!root.contains_key("DesktopEntry"));

    // Nothing is loaded: it starts the queue.
    assert_eq!(text(&desktop.get("PlaybackStatus")), "Stopped");
    assert!(desktop.metadata().is_empty());
    let mut follower = follower(&home, "echo");
    desktop.call("PlayPause", &());
    assert_eq!(text(&desktop.until_changed("PlaybackStatus")), "Playing");
    assert_eq!(client.topic("player")["playing"], true);
    assert_eq!(text(&desktop.get("PlaybackStatus")), "Playing");
    // The others see it as a command of theirs.
    let mut echo = follower.receive();
    if echo["params"]["text"]
        .as_str()
        .unwrap()
        .starts_with(": scan")
    {
        // The library had the tracks before it said that it was done.
        echo = follower.receive();
    }
    assert_eq!(echo["params"]["text"], ": play");

    let metadata = desktop.metadata();
    assert_eq!(text(&metadata["xesam:title"]), "farol");
    assert_eq!(*metadata["mpris:length"], 60_000_000_i64.into());
    for missing in ["xesam:album", "xesam:artist", "mpris:artUrl"] {
        assert!(!metadata.contains_key(missing), "{missing}");
    }

    desktop.call("PlayPause", &());
    assert_eq!(text(&desktop.until_changed("PlaybackStatus")), "Paused");
    assert_eq!(client.topic("player")["playing"], false);
    // What another client does is told too.
    client.run(":stop").unwrap();
    assert_eq!(text(&desktop.until_changed("PlaybackStatus")), "Stopped");
    client.run(":vol 40").unwrap();
    assert_eq!(*desktop.until_changed("Volume"), 0.4.into());
    desktop.set("Volume", 0.7.into()).unwrap();
    assert_eq!(client.topic("player")["volume"], 70);
}

#[test]
fn at_the_end_of_the_queue_there_is_no_next() {
    let Some(bus) = Bus::start() else { return };
    let home = bus.home();
    let (_daemon, mut client) = with_queue(&home, &["farol", "mare"]);
    client.run(":play").unwrap();
    let mut desktop = bus.desktop();
    desktop.wait_for_players(&[NAME]);
    let can = |desktop: &Desktop| {
        let player = desktop.all_of(PLAYER);
        let is = |name: &str| *player[name] == true.into();
        (is("CanGoNext"), is("CanGoPrevious"))
    };
    assert_eq!(can(&desktop), (true, false));
    desktop.call("Next", &());
    // What `:play` changed may be told only now.
    while *desktop.until_changed("CanGoNext") != false.into() {}
    assert_eq!(can(&desktop), (false, true));
    assert_eq!(desktop.title(), "mare");
    // It has no effect, and the music goes on.
    desktop.call("Next", &());
    assert_eq!(desktop.title(), "mare");
    assert_eq!(text(&desktop.get("PlaybackStatus")), "Playing");
    // Past the end of the track is the next one, and there is none.
    desktop.call("Seek", &(90_000_000_i64,));
    assert_eq!(desktop.title(), "mare");
    assert_eq!(text(&desktop.get("PlaybackStatus")), "Playing");

    // The last that `:repeat` goes to, and then the one before it.
    desktop.set("LoopStatus", "Track".into()).unwrap();
    assert_eq!(client.topic("player")["repeat"], "one");
    assert_eq!(can(&desktop), (false, true));
    desktop.set("LoopStatus", "Playlist".into()).unwrap();
    assert_eq!(client.topic("player")["repeat"], "all");
    assert_eq!(can(&desktop), (true, true));
    assert!(desktop.set("LoopStatus", "nope".into()).is_err());
    desktop.call("Next", &());
    assert_eq!(desktop.title(), "farol");
    desktop.set("LoopStatus", "None".into()).unwrap();
    assert_eq!(can(&desktop), (true, false));
    // Asked for twice, it is still on.
    desktop.set("Shuffle", true.into()).unwrap();
    desktop.set("Shuffle", true.into()).unwrap();
    assert_eq!(client.topic("player")["shuffle"], true);
}

#[test]
fn a_track_added_while_the_only_one_plays_is_a_next() {
    let Some(bus) = Bus::start() else { return };
    let home = bus.home();
    put_songs(&home, &["farol", "mare"]);
    let _daemon = home.start();
    let mut client = home.client();
    client.run(":library add ~/music").unwrap();
    let ids = ids(&mut client, &["farol", "mare"]);
    let add = |client: &mut Client, id: &Value| {
        let args = json!({ "recording_ids": [id] });
        client.command("queue add", &args).unwrap();
    };
    add(&mut client, &json!(ids[0]));
    let mut desktop = bus.desktop();
    desktop.wait_for_players(&[NAME]);
    client.run(":play").unwrap();
    // With nothing loaded there was a next, the only track. Now it plays, and there is none.
    assert_eq!(text(&desktop.until_changed("PlaybackStatus")), "Playing");
    assert_eq!(*desktop.get("CanGoNext"), false.into());

    add(&mut client, &json!(ids[1]));
    assert_eq!(*desktop.until_changed("CanGoNext"), true.into());
    assert_eq!(*desktop.get("CanGoNext"), true.into());
    // The same track goes on.
    assert_eq!(desktop.title(), "farol");
    assert_eq!(text(&desktop.get("PlaybackStatus")), "Playing");
}

#[test]
fn a_position_is_only_of_the_track_that_was_seen() {
    let Some(bus) = Bus::start() else { return };
    let home = bus.home();
    let (_daemon, mut client) = with_queue(&home, &["farol", "mare"]);
    client.run(":play").unwrap();
    client.run(":pause").unwrap();
    let mut desktop = bus.desktop();
    desktop.wait_for_players(&[NAME]);
    let id = |desktop: &Desktop| -> ObjectPath<'static> {
        let metadata = desktop.metadata();
        let id = metadata["mpris:trackid"].downcast_ref::<ObjectPath<'_>>();
        id.unwrap().into_owned()
    };
    let position = |client: &mut Client| client.topic("player")["position_ms"].clone();

    let before = position(&mut client);
    let old = id(&desktop);
    let wrong = ObjectPath::from_static_str("/org/ishell/track/nope").unwrap();
    desktop.call("SetPosition", &(&wrong, 30_000_000_i64));
    // Out of the track.
    desktop.call("SetPosition", &(&old, 61_000_000_i64));
    desktop.call("SetPosition", &(&old, -1_i64));
    assert_eq!(position(&mut client), before);
    desktop.call("SetPosition", &(&old, 30_000_000_i64));
    assert_eq!(position(&mut client), 30_000);
    // The first that is told is the first that had an effect.
    assert!((desktop.until_seeked() - 30.0).abs() < 0.01);
    assert_eq!(*desktop.get("Position"), 30_000_000_i64.into());

    desktop.call("Seek", &(-5_000_000_i64,));
    assert!((desktop.until_seeked() - 25.0).abs() < 0.01);
    desktop.call("Seek", &(-90_000_000_i64,));
    assert!(desktop.until_seeked().abs() < 0.01);

    // The track is another one now, and its start is no jump.
    desktop.call("Next", &());
    assert_ne!(id(&desktop), old);
    desktop.call("SetPosition", &(&old, 30_000_000_i64));
    assert_eq!(position(&mut client), 0);
    client.run(":seek 0:10").unwrap();
    assert!((desktop.until_seeked() - 10.0).abs() < 0.01);
}

#[test]
fn a_second_daemon_has_its_pid_in_the_name() {
    let Some(bus) = Bus::start() else { return };
    let (first, second) = (bus.home(), bus.home());
    let desktop = bus.desktop();
    let one = first.start();
    desktop.wait_for_players(&[NAME]);
    let two = second.start();
    let other = format!("{NAME}.instance{}", two.0.id());
    desktop.wait_for_players(&[NAME, &other]);
    let answer = desktop.call_at(&other, PROPERTIES, "GetAll", &(PLAYER,));
    assert!(answer.is_ok());
    // Each name leaves with its daemon.
    drop(one);
    desktop.wait_for_players(&[&other]);
    second.client().run(":shutdown").unwrap();
    desktop.wait_for_players(&[]);
}

#[test]
fn the_cover_is_told_only_while_it_is_a_file() {
    let Some(bus) = Bus::start() else { return };
    let home = bus.home();
    let (_daemon, mut client) = with_queue(&home, &["farol"]);
    client.run(":play").unwrap();
    let desktop = bus.desktop();
    desktop.wait_for_players(&[NAME]);
    assert!(!desktop.metadata().contains_key("mpris:artUrl"));
    let cover = home.directory.path().join("music/cover.png");
    fs::write(&cover, PNG).unwrap();
    let url = format!("file://{}", cover.display());
    assert_eq!(text(&desktop.metadata()["mpris:artUrl"]), url);
    fs::remove_file(cover).unwrap();
    assert!(!desktop.metadata().contains_key("mpris:artUrl"));
}

#[test]
fn it_leaves_the_bus_when_it_is_turned_off() {
    let Some(mut bus) = Bus::start() else { return };
    let home = bus.home();
    let _daemon = home.start();
    let mut client = home.client();
    let desktop = bus.desktop();
    desktop.wait_for_players(&[NAME]);
    assert_eq!(notice(&mut client), Value::Null);
    client.run(":set mpris=off").unwrap();
    desktop.wait_for_players(&[]);
    client.run(":undo").unwrap();
    desktop.wait_for_players(&[NAME]);

    // Without a bus any more, the daemon goes on and says so.
    bus.daemon.kill().unwrap();
    let lost = "a conexão com o D-Bus caiu: teclas de mídia desligadas";
    wait_for_notice(&mut client, &lost.into());
    // Nothing is wrong with what is turned off.
    client.run(":set mpris=off").unwrap();
    wait_for_notice(&mut client, &Value::Null);
}

/// The player stops to load another track, and nobody has to see it.
#[test]
fn a_new_track_does_not_blink() {
    let Some(bus) = Bus::start() else { return };
    let home = bus.home();
    let (_daemon, mut client) = with_queue(&home, &["farol", "mare"]);
    let mut desktop = bus.desktop();
    desktop.wait_for_players(&[NAME]);
    client.run(":play").unwrap();
    assert_eq!(text(&desktop.until_changed("PlaybackStatus")), "Playing");
    for title in ["mare", "farol"] {
        let method = if title == "mare" { "Next" } else { "Previous" };
        desktop.call(method, &());
        loop {
            let (name, message) = desktop.signal();
            assert_eq!(name, "PropertiesChanged");
            let body = message.body();
            let (_, changed, _): (String, Values, Vec<String>) = body.deserialize().unwrap();
            assert!(!changed.contains_key("PlaybackStatus"), "{changed:?}");
            if let Some(metadata) = changed.get("Metadata") {
                assert_eq!(text(&values(metadata)["xesam:title"]), title);
                break;
            }
        }
    }
}

/// It needs no `dbus-daemon`: that is what is missing.
#[test]
fn without_a_bus_the_config_says_why_and_the_music_plays() {
    let home = Home::new();
    let (_daemon, mut client) = with_queue(&home, &["farol"]);
    let missing = "sem D-Bus da sessão: teclas de mídia desligadas";
    wait_for_notice(&mut client, &missing.into());
    client.run(":play").unwrap();
    assert_eq!(client.topic("player")["playing"], true);
    // The file is right, and it is not about it.
    assert_eq!(client.topic("config")["warning"], Value::Null);
    let log = home.directory.path().join("state/ishell/ishelld.log");
    let log = fs::read_to_string(log).unwrap();
    assert_eq!(log.matches("no MPRIS reason=").count(), 1, "{log}");
}
