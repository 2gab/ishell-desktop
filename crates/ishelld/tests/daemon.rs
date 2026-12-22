// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The real daemon, spoken to by its socket. Each test has its own directories.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

const PATIENCE: Duration = Duration::from_secs(10);

struct Home {
    directory: TempDir,
}

impl Home {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir(directory.path().join("run")).unwrap();
        Self { directory }
    }

    fn runtime(&self) -> PathBuf {
        self.directory.path().join("run/ishell")
    }

    fn socket(&self) -> PathBuf {
        self.runtime().join("ishelld.sock")
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ishelld"));
        command
            .env_clear()
            .env("XDG_RUNTIME_DIR", self.directory.path().join("run"))
            .env("XDG_STATE_HOME", self.directory.path().join("state"))
            .env("XDG_DATA_HOME", self.directory.path().join("data"))
            .env("XDG_CONFIG_HOME", self.directory.path().join("config"))
            .env("HOME", self.directory.path())
            // No test makes a sound, or needs a sound card.
            .env("ISHELLD_AUDIO", "null");
        command
    }

    fn start(&self) -> Daemon {
        self.start_with(&[])
    }

    fn start_with(&self, args: &[&str]) -> Daemon {
        let mut daemon = Daemon(self.command().args(args).spawn().unwrap());
        let deadline = Instant::now() + PATIENCE;
        while UnixStream::connect(self.socket()).is_err() {
            assert!(Instant::now() < deadline, "the daemon didn't open a socket");
            assert_eq!(daemon.0.try_wait().unwrap(), None, "the daemon ended");
            sleep(Duration::from_millis(10));
        }
        daemon
    }

    /// Puts an audio file in `music`, in the home. Its title is Farol.
    fn put(&self, name: &str) -> PathBuf {
        let path = self.directory.path().join("music").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let audio = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../ishell-engine/tests/audio/tone.mp3"
        );
        fs::copy(audio, &path).unwrap();
        path
    }

    /// Connected, before `initialize`.
    fn connect(&self) -> Client {
        let stream = UnixStream::connect(self.socket()).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        Client {
            reader: BufReader::new(stream),
            last_id: 0,
        }
    }

    fn client(&self) -> Client {
        let mut client = self.connect();
        client.initialize().unwrap();
        client
    }
}

/// Killed at the end of the test, if it is still there.
struct Daemon(Child);

impl Daemon {
    fn signal(&self, name: &str) {
        let pid = self.0.id().to_string();
        let status = Command::new("kill").args(["-s", name, &pid]).status();
        assert!(status.unwrap().success());
    }

    fn wait(&mut self) -> ExitStatus {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "the daemon didn't end");
            sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Client {
    reader: BufReader<UnixStream>,
    last_id: i64,
}

impl Client {
    fn send(&mut self, bytes: &[u8]) {
        self.reader.get_mut().write_all(bytes).unwrap();
    }

    fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("{line:?}: {error}"))
    }

    /// The next events, up to the first that `last` accepts.
    fn events_until(&mut self, last: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut events = Vec::new();
        loop {
            events.push(self.receive());
            if last(events.last().unwrap()) {
                return events;
            }
        }
    }

    fn is_closed(&mut self) -> bool {
        self.reader.read(&mut [0]).unwrap() == 0
    }

    /// Calls a method with no events expected before the answer.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        self.last_id += 1;
        let id = self.last_id;
        let request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.send(format!("{request}\n").as_bytes());
        let mut answer = self.receive();
        assert_eq!(answer["id"], id, "{answer}");
        match answer.get("error") {
            Some(error) => Err(error.clone()),
            None => Ok(answer["result"].take()),
        }
    }

    fn initialize(&mut self) -> Result<Value, Value> {
        self.initialize_with(
            1,
            json!({
                "effects": ["pure", "playback", "read-file", "write-queue", "write-library",
                    "write-file", "network"],
                "topics": ["player", "queue", "playlist", "library", "echo", "jobs", "config"],
            }),
        )
    }

    fn initialize_with(&mut self, protocol: u32, capabilities: Value) -> Result<Value, Value> {
        let client = json!({"name": "test", "version": "0"});
        self.call(
            "initialize",
            json!({
                "protocol": protocol,
                "client": client,
                "actor": "ai",
                "capabilities": capabilities,
            }),
        )
    }

    fn run(&mut self, line: &str) -> Result<Value, Value> {
        self.call("command/run", json!({"line": line}))
    }

    /// The code of the error that a line gets.
    fn refused(&mut self, line: &str) -> i64 {
        self.run(line).unwrap_err()["code"].as_i64().unwrap()
    }

    fn clients(&mut self) -> u64 {
        let state = self.call("state/get", json!({"topics": []})).unwrap();
        state["daemon"]["clients"].as_u64().unwrap()
    }
}

#[test]
fn two_clients_get_the_same_echo() {
    let home = Home::new();
    let _daemon = home.start();
    let (mut first, mut second, mut third) = (home.client(), home.client(), home.client());
    for client in [&mut first, &mut second] {
        let subscribed = client.call("subscribe", json!({"topics": ["echo", "jobs"]}));
        assert_eq!(subscribed.unwrap(), json!({"revs": {"echo": 0, "jobs": 0}}));
    }

    assert_eq!(third.refused(":next"), -32008);
    let echo = json!({
        "rev": 1,
        "text": "next: ainda não disponível nesta versão",
        "level": "error",
    });
    let event = json!({"jsonrpc": "2.0", "method": "event/echo", "params": echo});
    assert_eq!(first.receive(), event);
    assert_eq!(second.receive(), event);
    let state = third.call("state/get", json!({"topics": ["echo", "jobs"]}));
    let state = state.unwrap();
    assert_eq!(state["echo"], echo);
    assert_eq!(state["jobs"], json!({"rev": 0, "jobs": []}));

    // Only the one that stays hears the next.
    let unsubscribed = first.call("unsubscribe", json!({"topics": ["echo"]}));
    assert_eq!(unsubscribed, Ok(json!({})));
    third.refused(":pause");
    assert_eq!(second.receive()["params"]["rev"], 2);
    assert_eq!(first.clients(), 3);
}

#[test]
fn initialize_comes_first_and_only_once() {
    let home = Home::new();
    let _daemon = home.start();
    let mut client = home.connect();
    for method in ["command/list", "command/run", "state/get", "subscribe", "x"] {
        let error = client.call(method, json!({})).unwrap_err();
        assert_eq!(error["code"], -32000, "{method}");
    }

    let error = client.initialize_with(2, json!({})).unwrap_err();
    assert_eq!(error["code"], -32001);
    assert_eq!(error["data"], json!({"supported": 1}));
    // The refused one doesn't count.
    let error = client.call("command/list", json!({})).unwrap_err();
    assert_eq!(error["code"], -32000);

    let result = client.initialize().unwrap();
    assert_eq!(result["protocol"], 1);
    assert_eq!(result["server"]["name"], "ishelld");
    // Only what this version has.
    let effects = result["capabilities"]["effects"].as_array().unwrap();
    assert!(!effects.contains(&json!("network")));
    let topics = json!([
        "player", "queue", "playlist", "library", "echo", "jobs", "config"
    ]);
    assert_eq!(result["capabilities"]["topics"], topics);
    assert_eq!(client.initialize().unwrap_err()["code"], -32600);
}

#[test]
fn a_client_only_does_what_it_was_granted() {
    let home = Home::new();
    let mut daemon = home.start();
    let mut client = home.connect();
    client
        .initialize_with(1, json!({"effects": ["pure"], "topics": ["echo"]}))
        .unwrap();

    assert_eq!(client.refused(":shutdown"), -32004);
    assert_eq!(client.refused(":log"), -32008);
    for method in ["subscribe", "state/get"] {
        let error = client.call(method, json!({"topics": ["jobs"]}));
        assert_eq!(error.unwrap_err()["code"], -32004, "{method}");
    }
    let error = client.call("library/counts", json!({})).unwrap_err();
    assert_eq!(error["code"], -32004);
    assert_eq!(daemon.0.try_wait().unwrap(), None);
}

#[test]
fn commands_follow_the_table() {
    let home = Home::new();
    let _daemon = home.start();
    let mut client = home.client();
    let list = client.call("command/list", json!({})).unwrap();
    let expected = serde_json::to_value(ishell_proto::command::spec::commands()).unwrap();
    assert_eq!(list["commands"], expected);

    // Destructive, with no confirmation. The `!` is not one.
    for line in [":delete! foco", ":history clear", ":set all&", ":co! foco"] {
        assert_eq!(client.refused(line), -32002, "{line}");
    }
    let confirmed = json!({"line": ":delete! foco", "confirm": true});
    let error = client.call("command/run", confirmed).unwrap_err();
    assert_eq!(error["code"], -32008);
    assert_eq!(
        error["message"],
        "delete: ainda não disponível nesta versão"
    );

    // No folder to scan, remove or stop yet.
    for line in [":scan", ":library rm 1", ":kill 1", ":library add nope"] {
        assert_eq!(client.refused(line), 1, "{line}");
    }
    assert_eq!(client.refused(":help"), -32005);
    assert_eq!(client.refused(":rm"), -32006);
    assert_eq!(client.refused(":lock"), -32007);
    assert_eq!(client.refused(":nope"), 492);
    let error = client.call("command/run", json!({})).unwrap_err();
    assert_eq!(error["code"], -32602);
    let error = client.call("stats/plays", json!({})).unwrap_err();
    assert_eq!(error["code"], -32601);
    let error = client.call("library/tracks", json!({})).unwrap_err();
    assert_eq!(error["code"], -32602);
}

#[test]
fn no_line_takes_the_daemon_down() {
    let home = Home::new();
    let _daemon = home.start();
    let mut client = home.client();
    let nested = "[".repeat(100_000) + "\n";
    let cases: [(&[u8], i64); 6] = [
        (b"{not json\n", -32700),
        (b"\n", -32700),
        (b"\xff\xfe\n", -32700),
        (b"[]\n", -32600),
        (b"{\"jsonrpc\":\"2.0\",\"id\":1}\n", -32600),
        (nested.as_bytes(), -32700),
    ];
    for (line, code) in cases {
        client.send(line);
        assert_eq!(client.receive()["error"]["code"], code);
    }

    // Answered before it even ends.
    let part = vec![b'x'; 1024 * 1024 + 1];
    client.send(&part);
    let answer = client.receive();
    assert_eq!(answer["id"], Value::Null);
    assert_eq!(answer["error"]["code"], -32600);
    client.send(&part);
    client.send(b"\n");
    assert_eq!(client.clients(), 1);

    // A notification gets no answer: the next one is of the next request.
    client.send(b"{\"jsonrpc\":\"2.0\",\"method\":\"command/run\"}\n");
    assert_eq!(client.clients(), 1);
}

#[test]
fn a_client_that_does_not_read_does_not_stop_the_others() {
    let home = Home::new();
    let _daemon = home.start();
    let mut deaf = home.client();
    deaf.call("subscribe", json!({"topics": ["echo"]})).unwrap();
    let mut client = home.client();
    // More than the queue and the buffer of the socket hold.
    for _ in 0..5_000 {
        client.refused(&format!(":{}", "x".repeat(400)));
    }

    // What is missing is seen in the revisions.
    let state = client.call("state/get", json!({"topics": ["echo"]}));
    assert_eq!(state.unwrap()["echo"]["rev"], 5_000);
    let first = deaf.receive()["params"]["rev"].as_u64().unwrap();
    assert_eq!(first, 1);
}

#[test]
fn shutdown_answers_everyone_and_leaves_nothing() {
    let home = Home::new();
    let mut daemon = home.start();
    let (mut client, mut other) = (home.client(), home.client());
    other
        .call("subscribe", json!({"topics": ["echo"]}))
        .unwrap();

    let echo = json!({"text": ": shutdown", "level": "info"});
    assert_eq!(client.run(":shutdown"), Ok(json!({"echo": echo})));
    assert_eq!(other.receive()["params"]["text"], ": shutdown");
    assert!(client.is_closed() && other.is_closed());
    assert!(daemon.wait().success());
    assert!(!home.socket().exists());
}

#[test]
fn signals_stop_it_cleanly() {
    for signal in ["TERM", "INT"] {
        let home = Home::new();
        let mut daemon = home.start();
        let mut client = home.client();
        daemon.signal(signal);

        assert!(client.is_closed());
        assert!(daemon.wait().success(), "{signal}");
        assert!(!home.socket().exists(), "{signal}");
    }
}

#[test]
fn it_stops_by_itself_only_without_clients() {
    let home = Home::new();
    let mut daemon = home.start_with(&["--idle-timeout", "1"]);
    let mut client = home.client();
    sleep(Duration::from_millis(1_500));
    assert_eq!(client.clients(), 1);

    let left = Instant::now();
    drop(client);
    assert!(daemon.wait().success());
    assert!(left.elapsed() >= Duration::from_millis(900));
    assert!(!home.socket().exists());
}

#[test]
fn only_one_runs_and_a_dead_one_is_replaced() {
    let home = Home::new();
    let mut first = home.start();
    let second = home.command().output().unwrap();
    assert_eq!(second.status.code(), Some(3));
    let message = String::from_utf8(second.stderr).unwrap();
    assert_eq!(message, "ishelld: já existe um ishelld rodando\n");
    assert_eq!(home.client().clients(), 1);

    first.signal("KILL");
    first.wait();
    assert!(home.socket().exists());
    let _third = home.start();
    assert_eq!(home.client().clients(), 1);
}

#[test]
fn only_the_user_can_reach_it() {
    let home = Home::new();
    fs::create_dir(home.runtime()).unwrap();
    fs::set_permissions(home.runtime(), fs::Permissions::from_mode(0o755)).unwrap();
    let _daemon = home.start();

    let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert!(fs::metadata(home.socket()).unwrap().file_type().is_socket());
    assert_eq!(mode(home.runtime()), 0o700);
    assert_eq!(mode(home.socket()), 0o600);
    let state = home.directory.path().join("state/ishell");
    assert_eq!(mode(state.clone()), 0o700);
    assert_eq!(mode(state.join("ishelld.log")), 0o600);
}

#[test]
fn the_log_says_who_acts_and_not_the_arguments() {
    let home = Home::new();
    let _daemon = home.start();
    home.client().refused(":rename segredo");

    let log = home.directory.path().join("state/ishell/ishelld.log");
    let log = fs::read_to_string(log).unwrap();
    assert!(log.contains("actor=Ai"), "{log}");
    assert!(log.contains("name=\"rename\" code=-32008"), "{log}");
    assert!(!log.contains("segredo"), "{log}");
}

#[test]
fn without_a_runtime_directory_it_does_not_start() {
    let home = Home::new();
    for value in [None, Some(""), Some("relative")] {
        let mut command = home.command();
        command.env_remove("XDG_RUNTIME_DIR").stdout(Stdio::null());
        if let Some(value) = value {
            command.env("XDG_RUNTIME_DIR", value);
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        let message = String::from_utf8(output.stderr).unwrap();
        assert!(message.contains("XDG_RUNTIME_DIR"), "{message}");
    }
}

/// The echo of the end of a scan.
fn scanned(event: &Value) -> bool {
    let text = event["params"]["text"].as_str();
    text.is_some_and(|text| text.starts_with(": scan +"))
}

#[test]
fn the_first_run_creates_the_files() {
    let home = Home::new();
    let mut daemon = home.start();
    let path = |name: &str| home.directory.path().join(name);
    let mode = |name| fs::metadata(path(name)).unwrap().permissions().mode() & 0o777;
    assert!(path("data/ishell/library.sqlite3").is_file());
    let config = path("config/ishell/config.toml");
    assert_eq!(fs::read_to_string(&config).unwrap(), "schema_version = 1\n");
    assert_eq!(mode("data/ishell"), 0o700);
    assert_eq!(mode("config/ishell"), 0o700);
    assert_eq!(mode("config/ishell/config.toml"), 0o600);

    // The next runs change nothing.
    fs::write(&config, "schema_version = 1\nmine = true\n").unwrap();
    daemon.signal("TERM");
    daemon.wait();
    let _daemon = home.start();
    let config = fs::read_to_string(config).unwrap();
    assert!(config.contains("mine = true"), "{config}");
}

#[test]
fn a_damaged_database_stops_it_and_is_not_touched() {
    let home = Home::new();
    let directory = home.directory.path().join("data/ishell");
    fs::create_dir_all(&directory).unwrap();
    let database = directory.join("library.sqlite3");
    let contents = "this is not a database".repeat(100);
    fs::write(&database, &contents).unwrap();
    let output = home.command().output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(message.contains("library.sqlite3"), "{message}");
    assert_eq!(fs::read_to_string(database).unwrap(), contents);
    assert!(!home.socket().exists());
}

#[test]
fn one_client_adds_a_folder_and_another_follows_the_scan() {
    let home = Home::new();
    let files = [home.put("a.mp3"), home.put("disco/maré alta.mp3")];
    let _daemon = home.start();
    let (mut client, mut follower) = (home.client(), home.client());
    let topics = json!({"topics": ["echo", "jobs", "library"]});
    follower.call("subscribe", topics).unwrap();

    let added = client.run(":library add ~/music").unwrap();
    assert_eq!(added["echo"]["text"], ": library add ~/music");
    let events = follower.events_until(scanned);
    let echo = &events.last().unwrap()["params"];
    assert_eq!(echo["text"], ": scan +2 ~0 -0");
    assert_eq!(echo["level"], "ok");
    let jobs: Vec<_> = events
        .iter()
        .filter(|event| event["method"] == "event/jobs")
        .map(|event| &event["params"]["jobs"][0])
        .collect();
    let running = json!({
        "number": 1, "kind": "scan", "state": "run", "percent": 50, "killable": true,
    });
    assert!(jobs.contains(&&running), "{jobs:?}");
    // The audio hash may have started before the echo.
    let done = jobs.iter().position(|job| job["state"] == "done").unwrap();
    assert_eq!(*jobs[done + 1], Value::Null);
    let changed =
        |event: &Value| event["method"] == "event/library" && event["params"]["tracks"] == json!(2);
    assert!(events.iter().any(changed));

    let counts = client.call("library/counts", json!({})).unwrap();
    assert_eq!(counts["tracks"], 2);
    let page = json!({"query": "MARE farol", "limit": 1});
    let found = client.call("library/search", page).unwrap();
    assert_eq!(found["total"], 2);
    assert_eq!(found["items"][0]["title"], "Farol");
    let artists = client.call("library/artists", json!({})).unwrap();
    let artist = json!({"name": "Maré Cheia", "albums": 1, "tracks": 2});
    assert_eq!(artists, json!({"total": 1, "items": [artist]}));

    let folders = client.run(":library ls").unwrap();
    let folder = &folders["output"]["folders"][0];
    assert_eq!(
        (&folder["number"], &folder["tracks"]),
        (&json!(1), &json!(2))
    );
    client.run(":library rm 1").unwrap();
    let folders = client.run(":library ls").unwrap();
    assert_eq!(folders["output"], json!({"folders": []}));
    assert!(files.iter().all(|file| file.is_file()));

    let log = home.directory.path().join("state/ishell/ishelld.log");
    let log = fs::read_to_string(log).unwrap();
    assert!(log.contains("name=\"library add\" code=0"), "{log}");
    assert!(!log.contains("music"), "{log}");
}

#[test]
fn it_finds_what_changed_with_and_without_it_running() {
    let home = Home::new();
    home.put("a.mp3");
    let mut daemon = home.start();
    let mut client = home.client();
    client
        .call("subscribe", json!({"topics": ["echo"]}))
        .unwrap();
    client.send(b"{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"command/run\",\"params\":{\"line\":\":library add ~/music\"}}\n");
    client.events_until(scanned);

    home.put("novo/b.mp3");
    let events = client.events_until(scanned);
    assert_eq!(events.last().unwrap()["params"]["text"], ": scan +1 ~0 -0");
    daemon.signal("TERM");
    daemon.wait();

    fs::remove_file(home.put("a.mp3")).unwrap();
    let _daemon = home.start();
    let mut client = home.client();
    let deadline = Instant::now() + PATIENCE;
    while client.call("library/counts", json!({})).unwrap()["tracks"] != json!(1) {
        assert!(Instant::now() < deadline, "it didn't scan when it started");
        sleep(Duration::from_millis(10));
    }
}

/// A wave file of silence.
fn silence(seconds: u32) -> Vec<u8> {
    const RATE: u32 = 8_000;
    let size = RATE * seconds;
    let mut wav = b"RIFF".to_vec();
    wav.extend((size + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    // PCM, one channel, 8 bits.
    wav.extend([1, 0, 1, 0]);
    wav.extend(RATE.to_le_bytes());
    wav.extend(RATE.to_le_bytes());
    wav.extend([1, 0, 8, 0]);
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.resize(wav.len() + size as usize, 0x80);
    wav
}

/// Adds the folder `music`, and answers the id of the only track in it.
fn only_track(client: &mut Client) -> String {
    client.run(":library add ~/music").unwrap();
    let deadline = Instant::now() + PATIENCE;
    loop {
        let recent = client.call("library/recent", json!({})).unwrap();
        if let Some(id) = recent["items"][0]["recording_id"].as_str() {
            return id.to_owned();
        }
        assert!(Instant::now() < deadline, "the track didn't enter");
        sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_track_plays_and_the_followers_know() {
    let home = Home::new();
    let path = home.put("a.wav");
    fs::write(path, silence(60)).unwrap();
    let _daemon = home.start_with(&["--debug"]);
    let (mut client, mut follower) = (home.client(), home.client());
    let id = only_track(&mut client);
    for line in [":play", ":pause", ":toggle", ":seek 0:10"] {
        let error = client.run(line).unwrap_err();
        assert_eq!(error["message"], "nada tocando", "{line}");
    }
    let subscribed = follower.call("subscribe", json!({"topics": ["player"]}));
    assert_eq!(subscribed.unwrap()["revs"]["player"], 1);

    let item = client.call("debug/load", json!({"recording_id": id}));
    let item = item.unwrap();
    assert_eq!(item["duration_ms"], 60_000);
    let mut rev = 1;
    let mut next = || {
        let event = follower.receive()["params"].take();
        rev += 1;
        assert_eq!(event["rev"], rev);
        event
    };
    let event = next();
    assert_eq!(event["item"], item);
    assert_eq!(event["stopped"], true);

    // What was typed, what is answered, and what the event has.
    let steps = [
        (":play", ": play", "playing", json!(true)),
        (":vol 70", ": vol 70", "volume", json!(70)),
        (":vol +5", ": vol 75", "volume", json!(75)),
        (":vol -100", ": vol 0", "volume", json!(0)),
        (":seek 0:20", ": seek 0:20", "position_ms", json!(20_000)),
        (":toggle", ": pause", "playing", json!(false)),
        (":seek 0:20", ": seek 0:20", "position_ms", json!(20_000)),
        (":seek +5s", ": seek 0:25", "position_ms", json!(25_000)),
        (":seek -90s", ": seek 0:00", "position_ms", json!(0)),
        (":seek 9:00", ": seek 1:00", "position_ms", json!(60_000)),
        (":stop", ": stop", "stopped", json!(true)),
    ];
    for (line, echo, field, value) in steps {
        let result = client.run(line).unwrap();
        assert_eq!(result["echo"], json!({"text": echo, "level": "info"}));
        assert_eq!(next()[field], value, "{line}");
    }
    let state = client.call("state/get", json!({"topics": ["player"]}));
    let state = state.unwrap()["player"].take();
    assert_eq!(state["volume"], 0);
    assert_eq!(state["position_ms"], 0);

    let unknown = client.call("debug/load", json!({"recording_id": "nope"}));
    assert_eq!(unknown.unwrap_err()["message"], "faixa desconhecida");
}

#[test]
fn there_is_no_debug_load_without_debug() {
    let home = Home::new();
    let _daemon = home.start();
    let mut client = home.client();
    let error = client.call("debug/load", json!({"recording_id": "x"}));
    assert_eq!(error.unwrap_err()["code"], -32601);
}

#[test]
fn debug_load_needs_the_effect_of_playing() {
    let home = Home::new();
    let _daemon = home.start_with(&["--debug"]);
    let mut client = home.connect();
    let only = json!({"effects": ["pure"], "topics": ["library"]});
    client.initialize_with(1, only).unwrap();
    let error = client.call("debug/load", json!({"recording_id": "x"}));
    assert_eq!(error.unwrap_err()["code"], -32004);
    assert_eq!(client.refused(":play"), -32004);
}

#[test]
fn it_does_not_stop_by_itself_while_it_plays() {
    let home = Home::new();
    let path = home.put("a.wav");
    fs::write(path, silence(3)).unwrap();
    let mut daemon = home.start_with(&["--debug", "--idle-timeout", "1"]);
    let mut client = home.client();
    let id = only_track(&mut client);
    client
        .call("debug/load", json!({"recording_id": id}))
        .unwrap();
    client.run(":play").unwrap();
    let left = Instant::now();
    drop(client);
    assert!(daemon.wait().success());
    assert!(left.elapsed() >= Duration::from_millis(2_900));
}

#[test]
fn a_theme_is_saved_and_everyone_hears_it() {
    let home = Home::new();
    let path = home.directory.path().join("config/ishell/config.toml");
    let theme = |client: &mut Client| {
        let state = client.call("state/get", json!({"topics": ["config"]}));
        state.unwrap()["config"]["values"]["theme"].clone()
    };
    {
        let _daemon = home.start();
        let (mut one, mut other) = (home.client(), home.client());
        assert_eq!(theme(&mut one), "ishell");
        let topics = json!({"topics": ["config"]});
        other.call("subscribe", topics).unwrap();
        let run = |line: &str| json!({ "line": line });
        let answer = one.call("command/run", run(":theme gruvbox")).unwrap();
        assert_eq!(answer["echo"]["text"], ": set theme=gruvbox");
        let event = other.receive();
        assert_eq!(event["method"], "event/config");
        assert_eq!(event["params"]["values"]["theme"], "gruvbox");
        let answer = one.call("command/run", run(":set theme?")).unwrap();
        assert_eq!(answer["echo"]["text"], ": theme=gruvbox");

        assert_eq!(one.refused(":set theme=nope"), 474);
        assert_eq!(one.refused(":set nope=1"), 518);
        assert_eq!(one.refused(":set viz=wave"), -32008);
    }
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text, "schema_version = 1\n\n[look]\ntheme = \"gruvbox\"\n");

    let _daemon = home.start();
    let mut client = home.client();
    assert_eq!(theme(&mut client), "gruvbox");
    fs::write(&path, "[look]\ntheme = \"nord\"\n").unwrap();
    assert_eq!(theme(&mut client), "nord");
}
