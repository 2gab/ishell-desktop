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
            .env("XDG_STATE_HOME", self.directory.path().join("state"));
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
                "topics": ["player", "echo", "jobs"],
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
    assert_eq!(result["capabilities"]["topics"], json!(["echo", "jobs"]));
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

    assert_eq!(client.refused(":scan"), -32008);
    assert_eq!(client.refused(":help"), -32005);
    assert_eq!(client.refused(":rm"), -32006);
    assert_eq!(client.refused(":lock"), -32007);
    assert_eq!(client.refused(":nope"), 492);
    let error = client.call("command/run", json!({})).unwrap_err();
    assert_eq!(error["code"], -32602);
    let error = client.call("library/tracks", json!({})).unwrap_err();
    assert_eq!(error["code"], -32601);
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
