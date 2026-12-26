// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The real daemon, spoken to by its socket. Each test has its own directories.

#[path = "daemon/mpris.rs"]
mod mpris;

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
    /// The address of the D-Bus. Without it there is none, never the one of who runs the tests.
    bus: Option<String>,
}

impl Home {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir(directory.path().join("run")).unwrap();
        Self {
            directory,
            bus: None,
        }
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
        if let Some(bus) = &self.bus {
            command.env("DBUS_SESSION_BUS_ADDRESS", bus);
        }
        command
    }

    fn start(&self) -> Daemon {
        self.start_with(&[])
    }

    fn start_with(&self, args: &[&str]) -> Daemon {
        self.launch(self.command().args(args))
    }

    /// In this time zone, written as in the variable `TZ`.
    fn start_in(&self, zone: &str) -> Daemon {
        self.launch(self.command().env("TZ", zone))
    }

    fn launch(&self, command: &mut Command) -> Daemon {
        let mut daemon = Daemon(command.spawn().unwrap());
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
    fn events_until(&mut self, mut last: impl FnMut(&Value) -> bool) -> Vec<Value> {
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
                "topics": ["player", "queue", "playlist", "library", "echo", "jobs", "history",
                    "stats", "lyrics", "config", "viz", "levels", "monitor"],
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

    /// A command with its arguments, and not as a line.
    fn command(&mut self, name: &str, args: &Value) -> Result<Value, Value> {
        self.call("command/run", json!({"name": name, "args": args}))
    }

    /// What `state/get` says of a topic.
    fn topic(&mut self, name: &str) -> Value {
        let state = self.call("state/get", json!({"topics": [name]}));
        state.unwrap()[name].take()
    }

    /// The titles in the queue.
    fn queue(&mut self) -> Vec<String> {
        let queue = self.topic("queue");
        let items = queue["items"].as_array().unwrap().iter();
        items
            .map(|item| item["title"].as_str().unwrap().to_owned())
            .collect()
    }

    /// What a command needs to name the item at this position.
    fn item(&mut self, at: usize) -> Value {
        let queue = self.topic("queue");
        json!({"item_id": queue["items"][at]["item_id"], "rev": queue["rev"]})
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

    assert_eq!(third.refused(":messages"), -32008);
    let echo = json!({
        "rev": 1,
        "text": "messages: ainda não disponível nesta versão",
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
        "player", "queue", "playlist", "library", "echo", "jobs", "history", "stats", "lyrics",
        "config", "viz", "levels", "monitor"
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
    assert!(client.run(":log").is_ok());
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
    for line in [
        ":delete! foco",
        ":history clear",
        ":set all&",
        ":co! foco",
        ":queue clear",
    ] {
        assert_eq!(client.refused(line), -32002, "{line}");
    }
    let confirmed = json!({"line": ":delete! foco", "confirm": true});
    let error = client.call("command/run", confirmed).unwrap_err();
    assert_eq!(error["code"], 1);
    assert_eq!(error["message"], "foco não encontrada");
    let error = client.run(":messages").unwrap_err();
    assert_eq!(error["code"], -32008);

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
fn the_one_of_systemd_does_not_stop_by_itself() {
    let unit = include_str!("../../../packaging/systemd/ishelld.service");
    let line = unit
        .lines()
        .find_map(|line| line.strip_prefix("ExecStart="));
    let args: Vec<_> = line.unwrap().split_whitespace().skip(1).collect();
    let home = Home::new();
    let mut command = home.command();
    // What the unit says comes before what the session has in the variable.
    command.env("ISHELLD_IDLE_TIMEOUT", "1").args(args);
    let mut daemon = home.launch(&mut command);
    sleep(Duration::from_millis(2_500));
    assert_eq!(daemon.0.try_wait().unwrap(), None);
    assert_eq!(home.client().clients(), 1);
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
    assert!(log.contains("name=\"rename\" code=1"), "{log}");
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
    assert_eq!(echo["text"], ": scan +2");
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
    assert_eq!(events.last().unwrap()["params"]["text"], ": scan +1");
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

/// The same with a tone, which has as many waves a second as `hertz`.
fn tone(seconds: u32, hertz: f64) -> Vec<u8> {
    let mut wav = silence(seconds);
    for (at, sample) in wav[44..].iter_mut().enumerate() {
        let angle = std::f64::consts::TAU * hertz * at as f64 / 8_000.0;
        *sample = (128.0 + 100.0 * angle.sin()) as u8;
    }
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
    let _daemon = home.start();
    let (mut client, mut follower) = (home.client(), home.client());
    let id = only_track(&mut client);
    for line in [":play", ":pause", ":toggle", ":seek 0:10"] {
        let error = client.run(line).unwrap_err();
        assert_eq!(error["message"], "nada tocando", "{line}");
    }
    let subscribed = follower.call("subscribe", json!({"topics": ["player"]}));
    assert_eq!(subscribed.unwrap()["revs"]["player"], 1);

    client
        .command("queue add", &json!({"recording_ids": [id]}))
        .unwrap();
    // With nothing loaded, the next is the first. It waits, as nothing was playing.
    client.run(":next").unwrap();
    let item = client.topic("queue")["items"][0].take();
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
}

#[test]
fn only_who_subscribes_gets_the_bars_and_only_while_it_plays() {
    let home = Home::new();
    let path = home.put("a.wav");
    fs::write(path, tone(60, 1_000.0)).unwrap();
    let _daemon = home.start();
    let (mut client, mut few, mut many) = (home.client(), home.client(), home.client());
    let subscribe = |client: &mut Client, topics: Value, bars: u32| {
        let options = json!({"bars": bars, "fps": 60});
        let params = json!({"topics": topics, "viz": options});
        client.call("subscribe", params).unwrap()["revs"].take()
    };
    let revs = subscribe(&mut few, json!(["viz", "levels"]), 8);
    assert_eq!(revs, json!({"viz": 0, "levels": 0}));
    subscribe(&mut many, json!(["viz"]), 32);
    let id = only_track(&mut client);
    let args = json!({"recording_ids": [id]});
    client.command("queue add", &args).unwrap();
    client.run(":play").unwrap();

    // 30 Hz to 16 kHz in equal steps: 1 kHz is at 56% of them.
    for (follower, count, bar) in [(&mut few, 8, 4), (&mut many, 32, 17)] {
        let mut rev = 0;
        let loud = |event: &Value| {
            if event["method"] != "event/viz" {
                return false;
            }
            rev += 1;
            assert_eq!(event["params"]["rev"], rev);
            let bars = event["params"]["bars"].as_array().unwrap();
            assert_eq!(bars.len(), count);
            bars[bar] == 1000 && bars.iter().filter(|bar| **bar == 1000).count() == 1
        };
        follower.events_until(loud);
    }
    let events = few.events_until(|event| event["method"] == "event/levels");
    let channels = events.last().unwrap()["params"]["channels"].clone();
    assert_eq!(channels.as_array().unwrap().len(), 2);
    assert!(channels[0]["peak"].as_u64().unwrap() > 600, "{channels}");

    // Paused, one last frame with nothing in it.
    client.run(":pause").unwrap();
    let flat = json!([0, 0, 0, 0, 0, 0, 0, 0]);
    few.events_until(|event| event["params"]["bars"] == flat);
    client.run(":play").unwrap();
    few.events_until(|event| event["params"]["bars"][4] == 1000);
    // The same for `viz = off`, and the levels go on.
    client.run(":set viz=off").unwrap();
    few.events_until(|event| event["params"]["bars"] == flat);
    let next = few.receive();
    assert_eq!(next["method"], "event/levels");
    client.run(":set viz=wave").unwrap();
    few.events_until(|event| event["params"]["bars"][4] == 1000);

    // Who leaves gets no more, and has the other answers.
    few.call("unsubscribe", json!({"topics": ["viz", "levels"]}))
        .unwrap();
    assert_eq!(few.clients(), 3);
    sleep(Duration::from_millis(200));
    assert_eq!(few.clients(), 3);
}

/// A picture of one pixel, `#2dd4bf`.
const PNG: [u8; 69] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xd0, 0xbd, 0xb2, 0x1f,
    0x00, 0x02, 0xf2, 0x01, 0xc1, 0x74, 0x88, 0x0d, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];

#[test]
fn a_follower_sees_how_the_daemon_is_doing() {
    let home = Home::new();
    let path = home.put("a.wav");
    fs::write(&path, tone(60, 1_000.0)).unwrap();
    let _daemon = home.start();
    let (mut client, mut follower) = (home.client(), home.client());
    let topics = json!({"topics": ["monitor"]});
    follower.call("subscribe", topics).unwrap();
    let first = follower.receive();
    assert_eq!(first["method"], "event/monitor");
    // Nothing to compare with yet, and the device is closed.
    assert_eq!(first["params"], json!({"rev": 1}));

    let id = only_track(&mut client);
    let file = client.call("library/file", json!({"recording_id": id}));
    let size = fs::metadata(path).unwrap().len();
    let expected = json!({"size": size, "channels": 1, "bits": 8});
    assert_eq!(file.unwrap(), expected);
    let args = json!({"recording_ids": [id]});
    client.command("queue add", &args).unwrap();
    client.run(":play").unwrap();
    let events = follower.events_until(|event| event["params"]["output"].is_object());
    let frame = &events.last().unwrap()["params"];
    assert_eq!(frame["output"]["route"], json!(["null"]));
    assert_eq!(frame["output"]["target_ms"], 2_000);
    assert!(frame["output"]["buffer_ms"].as_u64().unwrap() > 1_000);
}

#[test]
fn a_track_has_the_cover_of_its_folder() {
    let home = Home::new();
    let track = home.put("a.mp3");
    let _daemon = home.start();
    let mut client = home.client();
    let id = only_track(&mut client);
    let mut cover = |id: &str| client.call("library/cover", json!({"recording_id": id}));
    assert_eq!(cover(&id).unwrap(), json!({}));
    fs::write(track.with_file_name("cover.png"), PNG).unwrap();
    let pixels = "2dd4bf".repeat(16 * 16);
    let expected = json!({"cover": {"side": 16, "pixels": pixels}});
    assert_eq!(cover(&id).unwrap(), expected);
    assert!(cover("nope").is_err());
    // As large as it is asked for, but no larger than the picture.
    let params = json!({"recording_id": id, "side": 300});
    let large = client.call("library/cover", params).unwrap();
    let side = large["cover"]["side"].as_u64().unwrap();
    assert!((16..=300).contains(&side));
    let pixels = large["cover"]["pixels"].as_str().unwrap();
    assert_eq!(pixels, "2dd4bf".repeat((side * side) as usize));
}

#[test]
fn it_does_not_stop_by_itself_while_it_plays() {
    let home = Home::new();
    let path = home.put("a.wav");
    fs::write(path, silence(3)).unwrap();
    let mut daemon = home.start_with(&["--idle-timeout", "1"]);
    let mut client = home.client();
    let id = only_track(&mut client);
    client
        .command("queue add", &json!({"recording_ids": [id]}))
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
        let saved = "✓ theme gravado em config.toml:4 · u desfaz";
        assert_eq!(answer["echo"]["text"], saved);
        let event = other.receive();
        assert_eq!(event["method"], "event/config");
        assert_eq!(event["params"]["values"]["theme"], "gruvbox");
        let entry = &event["params"]["entries"][0];
        assert_eq!(
            (&entry["key"], &entry["line"]),
            (&json!("theme"), &json!(4))
        );
        assert_eq!(event["params"]["path"], path.to_str().unwrap());
        let echo =
            |client: &mut Client, line: &str| client.run(line).unwrap()["echo"]["text"].clone();
        assert_eq!(echo(&mut one, ":theme gruvbox"), ": set theme=gruvbox");
        echo(&mut one, ":viz wave");
        assert_eq!(echo(&mut one, ":u"), "✓ viz desfeito em config.toml");
        let answer = one.call("command/run", run(":set theme?")).unwrap();
        assert_eq!(answer["echo"]["text"], ": theme=gruvbox");

        assert_eq!(one.refused(":set theme=nope"), 474);
        assert_eq!(one.refused(":set nope=1"), 518);
        assert_eq!(one.refused(":set density=compact"), -32008);
        assert_eq!(one.refused(":set viz=full"), 474);
        let answer = one.run(":set autosave_interval=60s").unwrap();
        let saved = "✓ autosave_interval gravado em config.toml:7 · u desfaz";
        assert_eq!(answer["echo"]["text"], saved);
        assert_eq!(one.refused(":set font=14"), -32007);
    }
    let text = fs::read_to_string(&path).unwrap();
    let look = "[look]\ntheme = \"gruvbox\"\n";
    let playlist = "[playlist]\nautosave_interval = 60\n";
    assert_eq!(text, format!("schema_version = 1\n\n{look}\n{playlist}"));

    let _daemon = home.start();
    let mut client = home.client();
    assert_eq!(theme(&mut client), "gruvbox");
    fs::write(&path, "[look]\ntheme = \"nord\"\n").unwrap();
    assert_eq!(theme(&mut client), "nord");
    // Without anyone asking.
    let topics = json!({"topics": ["config"]});
    client.call("subscribe", topics).unwrap();
    fs::write(&path, "[look]\ntheme = \"matrix\"\n").unwrap();
    let is_new = |event: &Value| event["params"]["values"]["theme"] == "matrix";
    client.events_until(is_new);
    // Everything goes back to the default, and then to what it was.
    let reset = json!({"line": ":set all&", "confirm": true});
    let mut client = home.client();
    client.call("command/run", reset).unwrap();
    assert_eq!(theme(&mut client), "ishell");
    client.run(":undo").unwrap();
    assert_eq!(theme(&mut client), "matrix");
}

/// Puts silent tracks in `music`, one of a second more than the other. Without tags, the
/// title is the name of the file.
fn put_songs(home: &Home, titles: &[&str]) {
    for (seconds, title) in (60..).zip(titles) {
        let path = home.put(&format!("{title}.wav"));
        fs::write(path, silence(seconds)).unwrap();
    }
}

/// The ids of the tracks with these titles, once they are in the library.
fn ids(client: &mut Client, titles: &[&str]) -> Vec<String> {
    let deadline = Instant::now() + PATIENCE;
    let mut id = |title: &str| loop {
        let page = json!({ "query": title });
        let found = client.call("library/search", page).unwrap();
        if let Some(id) = found["items"][0]["recording_id"].as_str() {
            return id.to_owned();
        }
        assert!(Instant::now() < deadline, "{title} didn't enter");
        sleep(Duration::from_millis(10));
    };
    titles.iter().map(|title| id(title)).collect()
}

/// With these tracks in the library and in the queue.
fn with_queue(home: &Home, titles: &[&str]) -> (Daemon, Client) {
    put_songs(home, titles);
    let daemon = home.start();
    let mut client = home.client();
    client.run(":library add ~/music").unwrap();
    let ids = ids(&mut client, titles);
    let args = json!({ "recording_ids": ids });
    client.command("queue add", &args).unwrap();
    (daemon, client)
}

fn echo(answer: &Result<Value, Value>) -> &str {
    let answer = answer.as_ref().unwrap();
    answer["echo"]["text"].as_str().unwrap()
}

#[test]
fn the_queue_is_changed_by_who_sees_it_as_it_is() {
    let home = Home::new();
    let (_daemon, mut client) = with_queue(&home, &["farol", "cais", "ponte"]);
    let mut follower = home.client();
    let topics = json!({"topics": ["queue", "playlist"]});
    let revs = follower.call("subscribe", topics).unwrap()["revs"].take();
    let queue = client.topic("queue");
    assert_eq!(queue["rev"], revs["queue"]);
    assert_eq!(client.queue(), ["farol", "cais", "ponte"]);

    let mut args = client.item(0);
    args["direction"] = json!("down");
    assert_eq!(echo(&client.command("mv", &args)), ": mv down");
    let event = follower.receive();
    assert_eq!(event["method"], "event/queue");
    assert_eq!(
        event["params"]["rev"],
        json!(queue["rev"].as_u64().unwrap() + 1)
    );
    assert_eq!(event["params"]["items"][0]["title"], "cais");

    // The same revision again: someone else changed the queue since.
    for (name, args) in [("mv", &args), ("rm", &queue_item(&args))] {
        let error = client.command(name, args).unwrap_err();
        assert_eq!(error["code"], -32003, "{name}");
        assert_eq!(error["message"], "a fila mudou");
        assert_eq!(error["data"]["rev"], event["params"]["rev"]);
    }
    let item = client.item(0);
    assert_eq!(echo(&client.command("rm", &item)), ": rm");
    let unknown = json!({"item_id": "nope", "rev": client.topic("queue")["rev"]});
    let error = client.command("rm", &unknown).unwrap_err();
    assert_eq!(
        (&error["code"], &error["message"]),
        (&json!(1), &json!("item desconhecido"))
    );

    let play = json!({"item": client.item(1)});
    assert_eq!(echo(&client.command("play", &play)), ": play ponte");
    assert_eq!(echo(&client.run(":prev")), ": prev");
    let player = client.topic("player");
    assert_eq!(player["item"]["title"], "farol");
    assert_eq!(player["playing"], true);
    assert_eq!(echo(&client.run(":next")), ": next");
    assert_eq!(client.topic("player")["item"]["title"], "ponte");
    assert_eq!(echo(&client.run(":repeat")), ": repeat all");
    assert_eq!(echo(&client.run(":shuffle")), ": shuffle on");
    let player = client.topic("player");
    assert_eq!(
        (&player["repeat"], &player["shuffle"]),
        (&json!("all"), &json!(true))
    );

    let clear = json!({"line": ":queue clear", "confirm": true});
    assert_eq!(client.refused(":queue clear"), -32002);
    assert_eq!(client.queue().len(), 2);
    assert_eq!(echo(&client.call("command/run", clear)), ": queue clear");
    assert_eq!(client.queue(), [""; 0]);
}

#[test]
fn the_library_plays_in_the_place_of_the_queue() {
    let home = Home::new();
    let (_daemon, mut client) = with_queue(&home, &["farol", "cais"]);
    let ids = ids(&mut client, &["cais", "farol"]);
    let mut args = json!({"recording_ids": ids, "start": 1});
    let refused = client.command("library play", &args).unwrap_err();
    assert_eq!(refused["code"], 37);
    args["force"] = json!(true);
    let refused = client.command("library play", &args).unwrap_err();
    assert_eq!(refused["code"], -32002);
    assert_eq!(client.queue(), ["farol", "cais"]);
    let run = json!({"name": "library play", "args": args, "confirm": true});
    assert_eq!(echo(&client.call("command/run", run)), ": play farol");
    assert_eq!(client.queue(), ["cais", "farol"]);
    let player = client.topic("player");
    assert_eq!(player["item"]["title"], "farol");
    assert_eq!(player["playing"], true);
    assert_eq!(client.refused(":library play"), -32006);

    let mut folders = client.call("library/folders", json!({})).unwrap();
    let folder = folders["folders"][0]["path"].take();
    let all = client.call("library/ids", json!({"folder": folder}));
    assert_eq!(all.unwrap()["recording_ids"], args["recording_ids"]);
}

/// Only what names the item.
fn queue_item(args: &Value) -> Value {
    json!({"item_id": args["item_id"], "rev": args["rev"]})
}

#[test]
fn a_track_that_ends_gives_place_to_the_next() {
    let home = Home::new();
    let (_daemon, mut client) = with_queue(&home, &["farol", "cais"]);
    client.run(":play").unwrap();
    client.run(":seek 0:59").unwrap();
    let deadline = Instant::now() + PATIENCE;
    loop {
        let player = client.topic("player");
        if player["item"]["title"] == "cais" && player["playing"] == true {
            break;
        }
        assert!(Instant::now() < deadline, "{player}");
        sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_queue_is_the_same_after_a_restart() {
    for signal in ["TERM", "KILL"] {
        let home = Home::new();
        let (mut daemon, mut client) = with_queue(&home, &["farol", "cais", "ponte"]);
        client.run(":branch foco").unwrap();
        let second = client.item(1);
        client.command("play", &json!({"item": second})).unwrap();
        for line in [":vol 40", ":repeat"] {
            client.run(line).unwrap();
        }
        let first = client.item(0);
        client.command("rm", &first).unwrap();
        let before = client.topic("queue")["items"].take();
        daemon.signal(signal);
        daemon.wait();

        let _daemon = home.start();
        let mut client = home.client();
        assert_eq!(client.topic("queue")["items"], before, "{signal}");
        let playlist = client.topic("playlist");
        assert_eq!(playlist["checked_out"]["name"], "foco");
        // The autosave comes before a stop, and not before a kill.
        assert_eq!(playlist["dirty"], signal == "KILL");
        let commits = client.run(":log").unwrap()["output"]["commits"].take();
        let count = if signal == "KILL" { 1 } else { 2 };
        assert_eq!(commits.as_array().unwrap().len(), count);

        client.run(":play").unwrap();
        let player = client.topic("player");
        assert_eq!(player["item"]["title"], "cais");
        assert_eq!(
            (&player["volume"], &player["repeat"]),
            (&json!(40), &json!("all"))
        );
    }
}

#[test]
fn a_checkout_that_would_lose_changes_asks_first() {
    let home = Home::new();
    let (_daemon, mut client) = with_queue(&home, &["farol", "cais"]);
    client.run(":set autosave=off").unwrap();
    let empty = json!({"name": "vazia", "empty": true});
    let created = client.command("branch", &empty);
    assert_eq!(echo(&created), "playlist vazia criada vazia");

    // A loose queue, and then a playlist with something to save.
    let loose = client.run(":co vazia").unwrap_err();
    assert_eq!(loose["code"], 37);
    assert_eq!(
        loose["message"],
        "E37: fila não salva · :branch <nome> ou !"
    );
    assert_eq!(client.refused(":w"), 32);
    assert_eq!(echo(&client.run(":branch foco")), ": branch foco");
    let item = client.item(0);
    client.command("rm", &item).unwrap();
    let playlist = client.topic("playlist");
    assert_eq!(playlist["dirty"], true);
    assert_eq!(playlist["changes"]["removed"][0]["title"], "farol");
    assert_eq!(client.refused(":co vazia"), 37);
    // The `!` alone is not enough.
    assert_eq!(client.refused(":co! vazia"), -32002);
    assert_eq!(client.queue(), ["cais"]);
    let force = json!({"line": ":co! vazia", "confirm": true});
    assert_eq!(echo(&client.call("command/run", force)), ": co vazia");
    assert_eq!(client.queue(), [""; 0]);

    // What was discarded is not in the playlist, and what is saved needs no question.
    client.run(":co foco").unwrap();
    assert_eq!(client.queue(), ["farol", "cais"]);
    let item = client.item(0);
    client.command("rm", &item).unwrap();
    let written = client.run(":w").unwrap()["output"].take();
    assert_eq!(
        (&written["added"], &written["removed"]),
        (&json!(0), &json!(1))
    );
    let commits = client.run(":log").unwrap()["output"]["commits"].take();
    assert_eq!(commits[0], written);
    let log = client.call("playlist/log", json!({})).unwrap();
    assert_eq!(log["commits"], commits);
    let target = json!({"target": commits[1]["short"]});
    let diff = client.call("playlist/diff", target).unwrap();
    assert_eq!(diff["lines"][0]["title"], "farol");
    assert_eq!(echo(&client.run(":co vazia")), ": co vazia");

    // An old commit is a loose queue.
    client.run(":co foco").unwrap();
    let first = commits[1]["short"].as_str().unwrap();
    client.run(&format!(":co {first}")).unwrap();
    assert_eq!(client.queue(), ["farol", "cais"]);
    assert_eq!(client.topic("playlist")["commit"], first);
}

#[test]
fn every_command_of_the_playlists_answers() {
    let home = Home::new();
    let (_daemon, mut client) = with_queue(&home, &["farol", "cais"]);
    for (line, message) in [
        (":rename x", "sem playlist ativa"),
        (":dup x", "sem playlist ativa"),
        (":diff x", "playlist desconhecida"),
        (":co x", "x não encontrado"),
    ] {
        let error = client.run(line).unwrap_err();
        assert_eq!(
            (&error["code"], &error["message"]),
            (&json!(1), &json!(message))
        );
    }
    client.run(":branch foco").unwrap();
    assert_eq!(
        client.run(":w").unwrap_err()["message"],
        "nada para commitar"
    );
    assert_eq!(echo(&client.run(":rename calma")), ": rename calma");
    assert_eq!(echo(&client.run(":dup outra")), ": dup outra");
    let id = ids(&mut client, &["farol"]).remove(0);
    let args = json!({"target": "outra", "recording_ids": [id]});
    let added = client.command("add-to", &args);
    assert_eq!(echo(&added), ": add-to outra");
    assert_eq!(added.unwrap()["output"]["added"], 1);
    let diff = client.run(":diff outra").unwrap()["output"].take();
    assert_eq!(diff["lines"][0], json!({"kind": "added", "title": "farol"}));
    assert_eq!(diff["unchanged"], 2);

    let playlists = client.call("playlist/list", json!({})).unwrap();
    let playlists = playlists["playlists"].as_array().unwrap().clone();
    let shown: Vec<_> = playlists
        .iter()
        .map(|p| (p["name"].as_str().unwrap(), p["tracks"].as_u64().unwrap()))
        .collect();
    assert_eq!(shown, [("calma", 2), ("outra", 3)]);
    assert_eq!(client.refused(":delete outra"), -32002);
    let delete = json!({"line": ":delete outra", "confirm": true});
    assert_eq!(echo(&client.call("command/run", delete)), ": delete! outra");

    let mut other = home.connect();
    let only = json!({"effects": ["pure"], "topics": ["queue"]});
    other.initialize_with(1, only).unwrap();
    for method in [
        "playlist/list",
        "playlist/log",
        "library/missing",
        "history/recent",
    ] {
        let error = other.call(method, json!({})).unwrap_err();
        assert_eq!(error["code"], -32004, "{method}");
    }
    for line in [":next", ":w", ":branch x", ":rename x", ":co calma"] {
        assert_eq!(other.refused(line), -32004, "{line}");
    }
    let relink = json!({"identity_id": "x", "recording_id": "y"});
    let error = other.command("relink", &relink).unwrap_err();
    assert_eq!(error["code"], -32004);
}

#[test]
fn a_moved_track_is_linked_by_hand() {
    let home = Home::new();
    let (_daemon, mut client) = with_queue(&home, &["farol", "cais"]);
    client.run(":branch foco").unwrap();
    let none = client.call("library/missing", json!({})).unwrap();
    assert_eq!(none, json!({"total": 0, "items": []}));

    // In another folder, and with other audio too: only the user can tell.
    let old = home.directory.path().join("music/farol.wav");
    fs::write(home.put("disco/farol.wav"), silence(61)).unwrap();
    fs::remove_file(old).unwrap();
    let _ = client.run(":scan");
    let deadline = Instant::now() + PATIENCE;
    let missing = loop {
        let missing = client.call("library/missing", json!({})).unwrap();
        if missing["total"] == 1 && missing["items"][0]["candidates"] != 0 {
            break missing["items"][0].clone();
        }
        assert!(Instant::now() < deadline, "{missing}");
        sleep(Duration::from_millis(10));
    };
    assert_eq!(
        (&missing["title"], &missing["in_queue"]),
        (&json!("farol"), &json!(true))
    );
    let identity = &missing["identity_id"];
    let candidates = client.call("library/candidates", json!({"identity_id": identity}));
    let candidate = candidates.unwrap()["candidates"][0].take();
    let path = candidate["path"].as_str().unwrap();
    assert!(path.ends_with("music/disco/farol.wav"), "{path}");
    let new = &candidate["track"]["recording_id"];

    let wrong = json!({"identity_id": identity, "recording_id": "nope"});
    let error = client.command("relink", &wrong).unwrap_err();
    assert_eq!(error["message"], "faixa desconhecida");
    let wrong = json!({"identity_id": "nope", "recording_id": new});
    let error = client.command("relink", &wrong).unwrap_err();
    assert_eq!(error["message"], "relink · não foi possível religar");
    let args = json!({"identity_id": identity, "recording_id": new});
    assert_eq!(echo(&client.command("relink", &args)), ": relink farol");
    assert_eq!(client.topic("queue")["items"][0]["recording_id"], *new);
    assert_eq!(client.topic("playlist")["dirty"], false);
    let none = client.call("library/missing", json!({})).unwrap();
    assert_eq!(none["total"], 0);
}

#[test]
fn the_audio_hash_keeps_nobody_waiting() {
    let home = Home::new();
    // Hours of audio, so that there is always something left to read.
    for hours in 1..=5 {
        let path = home.put(&format!("longa {hours}.wav"));
        fs::write(path, silence(3_600 * hours)).unwrap();
    }
    let _daemon = home.start();
    let mut client = home.client();
    client.run(":library add ~/music").unwrap();
    let id = ids(&mut client, &["longa 1"]);
    let hashing = |client: &mut Client| {
        let jobs = client.topic("jobs")["jobs"].take();
        let jobs = jobs.as_array().unwrap().iter();
        jobs.clone().any(|job| job["kind"] == "audio hash")
    };
    let deadline = Instant::now() + PATIENCE;
    while !hashing(&mut client) {
        assert!(Instant::now() < deadline, "it never starts");
        sleep(Duration::from_millis(1));
    }
    let asked = Instant::now();
    client
        .command("queue add", &json!({"recording_ids": id}))
        .unwrap();
    client.run(":play").unwrap();
    client.run(":branch foco").unwrap();
    client.call("library/counts", json!({})).unwrap();
    let waited = asked.elapsed();
    assert_eq!(client.topic("player")["playing"], true);
    assert!(
        hashing(&mut client),
        "it ended before the others: {waited:?}"
    );
}

/// The next event of the history that says something of a play, for who only follows it.
fn last_play(follower: &mut Client) -> Value {
    let event = follower.receive();
    assert_eq!(event["method"], "event/history");
    event["params"]["last"].clone()
}

fn follower(home: &Home, topic: &str) -> Client {
    let mut follower = home.client();
    let topics = json!({"topics": [topic]});
    follower.call("subscribe", topics).unwrap();
    follower
}

/// What a daemon that died in the middle of a track leaves: 40 of its 60 seconds.
fn leave_checkpoint(home: &Home, recording_id: &str, started_at: u64) -> PathBuf {
    let file = home
        .directory
        .path()
        .join("state/ishell/play-checkpoint.txt");
    let ended_at = started_at + 40_000;
    let text = format!(
        "version=1\nrecording_id={recording_id}\nstarted_at={started_at}\n\
         ended_at={ended_at}\nplayed_ms=40000\ntrack_ms=60000\n"
    );
    fs::write(&file, text).unwrap();
    file
}

const PLAYED_AT: u64 = 1_798_000_000_000;

#[test]
fn what_plays_is_recorded_with_nobody_looking() {
    let home = Home::new();
    let (_daemon, mut client) = with_queue(&home, &["farol", "cais"]);
    client.run(":play").unwrap();
    client.run(":seek 0:59").unwrap();
    // It ends, and the next one plays, without a client.
    drop(client);
    sleep(Duration::from_millis(1_800));
    let mut client = home.client();
    let history = client.topic("history");
    let last = &history["last"];
    assert_eq!(
        (&last["title"], &last["end"]),
        (&json!("farol"), &json!("completed"))
    );
    assert_eq!(last["track_ms"], 60_000);
    // A seek to the end is not a play.
    let heard = last["played_ms"].as_u64().unwrap();
    assert!((900..5_000).contains(&heard), "{heard}");
    assert_eq!(
        (&last["counted"], &history["plays"]),
        (&json!(false), &json!(0))
    );
    let none = client.call("history/recent", json!({})).unwrap();
    assert_eq!(none, json!({"tracks": []}));

    let mut follower = follower(&home, "history");
    client.run(":prev").unwrap();
    let last = last_play(&mut follower);
    assert_eq!(
        (&last["title"], &last["end"]),
        (&json!("cais"), &json!("skipped"))
    );
    client.run(":stop").unwrap();
    let last = last_play(&mut follower);
    assert_eq!(
        (&last["title"], &last["end"]),
        (&json!("farol"), &json!("stopped"))
    );
}

#[test]
fn a_daemon_that_ends_in_the_middle_of_a_track_records_it_once() {
    for signal in ["TERM", "KILL"] {
        let home = Home::new();
        let (mut daemon, mut client) = with_queue(&home, &["farol"]);
        client.run(":play").unwrap();
        sleep(Duration::from_millis(300));
        let file = home
            .directory
            .path()
            .join("state/ishell/play-checkpoint.txt");
        if signal == "KILL" {
            // A pause leaves a checkpoint at once.
            client.run(":pause").unwrap();
            let deadline = Instant::now() + PATIENCE;
            while !file.exists() {
                assert!(Instant::now() < deadline, "no checkpoint");
                sleep(Duration::from_millis(5));
            }
        }
        daemon.signal(signal);
        daemon.wait();
        assert_eq!(file.exists(), signal == "KILL");
        let mut daemon = home.start();
        let last = home.client().topic("history")["last"].take();
        assert_eq!(last["end"], "stopped", "{signal}");
        assert!(last["played_ms"].as_u64().unwrap() >= 250, "{last}");
        assert_eq!(last["counted"], false);
        assert!(!file.exists());
        // One more start doesn't record it again.
        daemon.signal("TERM");
        daemon.wait();
        let _daemon = home.start();
        let clear = json!({"line": ":history clear", "confirm": true});
        let cleared = home.client().call("command/run", clear).unwrap();
        assert_eq!(cleared["output"]["deleted"], 1);
    }
}

#[test]
fn the_plays_are_asked_for_and_cleared() {
    let home = Home::new();
    let (mut daemon, mut client) = with_queue(&home, &["farol", "cais"]);
    let id = ids(&mut client, &["farol"]).remove(0);
    daemon.signal("TERM");
    daemon.wait();
    leave_checkpoint(&home, &id, PLAYED_AT);
    let _daemon = home.start();
    let mut client = home.client();
    let track = json!({"recording_id": id});
    let plays = client.call("history/track", track.clone()).unwrap();
    assert_eq!(plays, json!({"plays": 1, "last_played_at_ms": PLAYED_AT}));
    let recent = client.call("history/recent", json!({"limit": 5})).unwrap();
    let recent = recent["tracks"].as_array().unwrap().clone();
    assert_eq!(recent.len(), 1);
    assert_eq!(
        (&recent[0]["title"], &recent[0]["played_at_ms"]),
        (&json!("farol"), &json!(PLAYED_AT))
    );

    let mut follower = follower(&home, "history");
    assert_eq!(client.refused(":history clear"), -32002);
    assert_eq!(client.topic("history")["plays"], 1);
    let clear = json!({"line": ":history clear", "confirm": true});
    let cleared = client.call("command/run", clear).unwrap();
    let echo = json!({"text": ": history clear", "level": "ok"});
    assert_eq!(cleared, json!({"echo": echo, "output": {"deleted": 1}}));
    assert_eq!(last_play(&mut follower), Value::Null);
    let plays = client.call("history/track", track).unwrap();
    assert_eq!(plays, json!({"plays": 0}));
    // The queue is not the history.
    assert_eq!(client.queue(), ["farol", "cais"]);
}

#[test]
fn the_stats_have_the_day_of_the_place_and_follow_the_history() {
    let home = Home::new();
    let (mut daemon, mut client) = with_queue(&home, &["farol"]);
    let id = ids(&mut client, &["farol"]).remove(0);
    let nothing = json!({"listening_ms": 0, "plays": 0, "tracks": 0});
    assert_eq!(client.topic("stats")["all"], nothing);
    daemon.signal("TERM");
    daemon.wait();

    // Ten seconds before midnight, in a place three hours from Greenwich, where it is December.
    leave_checkpoint(&home, &id, 1_796_093_990_000);
    let _daemon = home.start_in("<-03>3");
    let mut client = home.client();
    let all = client.topic("stats")["all"].take();
    assert_eq!(all["plays"], 1);
    assert_eq!(all["listening_ms"], 40_000);
    assert_eq!(all["top_tracks"][0]["recording_id"], id);
    // By day or by month, as it is long ago.
    let from = all["timeline"]["from"].as_str().unwrap();
    assert!(["2026-11-30", "2026-11-01"].contains(&from), "{from}");

    let mut follower = follower(&home, "stats");
    client.run(":play").unwrap();
    sleep(Duration::from_millis(300));
    client.run(":stop").unwrap();
    let event = follower.receive();
    assert_eq!(event["method"], "event/stats");
    // What was not enough for a play has a time.
    let week = &event["params"]["week"];
    assert_eq!(week["plays"], 0);
    assert!(week["listening_ms"].as_u64().unwrap() >= 250, "{week}");
    let clear = json!({"line": ":history clear", "confirm": true});
    client.call("command/run", clear).unwrap();
    assert_eq!(follower.receive()["params"]["all"], nothing);
}

#[test]
fn with_the_history_off_nothing_is_recorded() {
    let home = Home::new();
    let (_daemon, mut client) = with_queue(&home, &["farol"]);
    let saved = "✓ history gravado em config.toml:4 · u desfaz";
    assert_eq!(echo(&client.run(":set history=off")), saved);
    client.run(":play").unwrap();
    client.run(":stop").unwrap();
    client.run(":set history=on").unwrap();
    let mut follower = follower(&home, "history");
    client.run(":play").unwrap();
    client.run(":stop").unwrap();
    assert_eq!(last_play(&mut follower)["title"], "farol");
    let clear = json!({"line": ":history clear", "confirm": true});
    let cleared = client.call("command/run", clear).unwrap();
    assert_eq!(cleared["output"]["deleted"], 1);
}

#[test]
fn the_plays_go_with_the_track_that_is_linked() {
    let home = Home::new();
    let (mut daemon, mut client) = with_queue(&home, &["farol", "cais"]);
    let old = ids(&mut client, &["farol"]).remove(0);
    daemon.signal("TERM");
    daemon.wait();
    leave_checkpoint(&home, &old, PLAYED_AT);
    let _daemon = home.start();
    let mut client = home.client();
    let mut follower = follower(&home, "history");

    // Gone, with the play left behind.
    fs::remove_file(home.directory.path().join("music/farol.wav")).unwrap();
    let _ = client.run(":scan");
    let last = last_play(&mut follower);
    assert_eq!(
        (&last["title"], &last["recording_id"]),
        (&json!("farol"), &Value::Null)
    );
    assert_eq!(client.topic("history")["plays"], 1);
    let missing = client.call("library/missing", json!({})).unwrap()["items"][0].take();
    assert_eq!(missing["plays"], 1);
    let gone = client.call("history/recent", json!({})).unwrap();
    assert_eq!(gone, json!({"tracks": []}));

    let new = ids(&mut client, &["cais"]).remove(0);
    let args = json!({"identity_id": missing["identity_id"], "recording_id": new});
    client.command("relink", &args).unwrap();
    assert_eq!(last_play(&mut follower)["recording_id"], *new);
    let plays = client.call("history/track", json!({"recording_id": new}));
    assert_eq!(plays.unwrap()["plays"], 1);
}

/// Only invented lyrics.
#[test]
fn the_lyrics_come_with_the_track_and_follow_the_file() {
    let home = Home::new();
    let path = home.put("a.wav");
    fs::write(&path, silence(60)).unwrap();
    let lrc = path.with_extension("lrc");
    fs::write(
        &lrc,
        "[offset:+50]\n[00:01.00]<00:01.00>luz <00:01.50>acesa\n[00:05]",
    )
    .unwrap();
    let mut daemon = home.start();
    let (mut client, mut follower) = (home.client(), follower(&home, "lyrics"));
    assert_eq!(
        client.topic("lyrics"),
        json!({"rev": 0, "lines": [], "offset_ms": 0})
    );
    let warned = client.run(":lyrics offset +100").unwrap();
    let text = ": lyrics offset +100 · sem letra sincronizada";
    assert_eq!(warned["echo"], json!({"text": text, "level": "warn"}));
    let id = only_track(&mut client);
    client
        .command("queue add", &json!({"recording_ids": [id]}))
        .unwrap();
    client.run(":next").unwrap();
    let words = json!([{"at_ms": 1_000, "text": "luz "}, {"at_ms": 1_500, "text": "acesa"}]);
    let lines = json!([
        {"at_ms": 1_000, "text": "luz acesa", "words": words},
        {"at_ms": 5_000, "text": ""},
    ]);
    let mut expected = json!({
        "rev": 1, "recording_id": id, "source": "lrc", "lines": lines, "offset_ms": 0,
        "source_offset_ms": 50, "file": "a.lrc",
    });
    assert_eq!(follower.receive()["params"], expected);

    // Only this track, and still there after a restart.
    let echo = client.run(":lyrics offset -80").unwrap()["echo"].take();
    let text = ": lyrics offset -80 → -80 ms";
    assert_eq!(echo, json!({"text": text, "level": "info"}));
    expected["rev"] = 2.into();
    expected["offset_ms"] = (-80).into();
    assert_eq!(follower.receive()["params"], expected);
    client.run(":shutdown").unwrap();
    daemon.wait();
    let offsets = home.directory.path().join("data/ishell/lyrics_offsets.tsv");
    assert_eq!(
        fs::read_to_string(&offsets).unwrap(),
        format!("{id}\t-80\n")
    );
    let _daemon = home.start();
    let mut client = home.client();
    assert_eq!(client.topic("lyrics")["offset_ms"], -80);

    // Whoever asks gets what is in the file now.
    fs::write(&lrc, "sem tempo nenhum").unwrap();
    let state = client.topic("lyrics");
    assert_eq!(state["lines"], json!([{"text": "sem tempo nenhum"}]));
}

#[test]
fn an_import_is_shown_and_confirmed_before_it_replaces_everything() {
    let home = Home::new();
    home.put("farol.mp3");
    let _daemon = home.start();
    let mut client = home.client();
    client.run(":library add ~/music").unwrap();
    client.run(":set theme=nord").unwrap();
    client
        .command("branch", &json!({"name": "estrada", "empty": true}))
        .unwrap();
    let exported = client.run(":export").unwrap();
    let path = exported["output"]["path"].as_str().unwrap().to_owned();
    let name = path.rsplit('/').next().unwrap();
    assert_eq!(exported["echo"]["text"], format!("✓ exportado em ~/{name}"));
    assert_eq!(fs::read(&path).unwrap()[..2], *b"PK");

    client
        .command("branch", &json!({"name": "outra", "empty": true}))
        .unwrap();
    client.run(":set theme=gruvbox").unwrap();
    let preview = client
        .call("import/preview", json!({ "path": path }))
        .unwrap();
    assert_eq!(preview["current"]["playlists"], 2);
    assert_eq!(preview["file"]["playlists"], 1);
    let theme = json!([{"key": "theme", "from": "gruvbox", "to": "nord"}]);
    assert_eq!(preview["config"], theme);

    // Refused until it is confirmed, and only then something changes.
    assert_eq!(client.refused(&format!(":import {path}")), -32002);
    let count = |client: &mut Client| {
        let playlists = client.call("playlist/list", json!({})).unwrap();
        playlists["playlists"].as_array().unwrap().len()
    };
    assert_eq!(count(&mut client), 2);
    let line = format!(":import! {path}");
    let imported = client.call("command/run", json!({"line": line, "confirm": true}));
    let imported = imported.unwrap();
    let copy = imported["output"]["backup"].as_str().unwrap();
    assert!(PathBuf::from(copy).is_file());
    let text = imported["echo"]["text"].as_str().unwrap();
    assert!(text.ends_with(copy.rsplit('/').next().unwrap()), "{text}");
    let shown = text.rsplit(' ').next().unwrap();
    let undone = client.call("command/run", json!({"line": ":undo"}));
    assert_eq!(
        undone.unwrap_err()["message"],
        format!("o import não se desfaz com u · a cópia está em {shown}")
    );
    assert_eq!(count(&mut client), 1);
    assert_eq!(
        client.run(":set theme?").unwrap()["echo"]["text"],
        ": theme=nord"
    );
    // What is not an export says so.
    let config = home.directory.path().join("config/ishell/config.toml");
    let params = json!({ "path": config });
    let refused = client.call("import/preview", params).unwrap_err();
    assert_eq!(refused["message"], "não é um arquivo do :export");
}

/// The file is of ishell-android, with invented data.
#[test]
fn an_import_from_the_phone_says_that_its_picture_is_not_here() {
    let home = Home::new();
    let _daemon = home.start();
    let mut client = home.client();
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ishell-engine/tests/assets/android-schema-4.zip"
    );
    let line = format!(":import! {file}");
    let imported = client.call("command/run", json!({"line": line, "confirm": true}));
    let echo = imported.unwrap()["echo"].take();
    let text = echo["text"].as_str().unwrap();
    let about = "image ainda não existe no desktop; usando mountains";
    let start = format!("✓ importado · {about} · banco de antes: ");
    assert!(text.starts_with(&start), "{text}");
    assert!(text.ends_with(".sqlite3"), "{text}");
    let config = client.topic("config");
    let entries = config["entries"].as_array().unwrap();
    let entry = entries.iter().find(|entry| entry["key"] == "wallpaper");
    let entry = entry.unwrap();
    assert_eq!(entry["value"], "image");
    assert_eq!(entry["warning"], format!("look.wallpaper {about}"));
}
