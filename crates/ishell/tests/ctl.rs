// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ishell ctl` and the daemon it starts, as someone uses them. Each test has its own
//! directories.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

struct Home {
    directory: TempDir,
}

impl Home {
    fn new() -> Self {
        // `ctl` starts the one next to it. Cargo only builds that for the workspace.
        let daemon = PathBuf::from(env!("CARGO_BIN_EXE_ishell")).with_file_name("ishelld");
        assert!(daemon.is_file(), "run the tests with --workspace");
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir(directory.path().join("run")).unwrap();
        Self { directory }
    }

    fn ctl(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ishell"));
        command
            .arg("ctl")
            .args(args)
            .env_clear()
            .env("XDG_RUNTIME_DIR", self.directory.path().join("run"))
            .env("XDG_STATE_HOME", self.directory.path().join("state"))
            .env("XDG_DATA_HOME", self.directory.path().join("data"))
            .env("XDG_CONFIG_HOME", self.directory.path().join("config"))
            .env("HOME", self.directory.path())
            // No test makes a sound, or needs a sound card.
            .env("ISHELLD_AUDIO", "null")
            // Whatever goes wrong here, no daemon is left behind for long.
            .env("ISHELLD_IDLE_TIMEOUT", "20");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.ctl(args).output().unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(&[&["--json"], args].concat());
        serde_json::from_slice(&output.stdout).unwrap_or_else(|error| panic!("{output:?}: {error}"))
    }

    fn pid(&self) -> u64 {
        self.json(&["status"])["pid"].as_u64().unwrap()
    }

    fn starts(&self) -> usize {
        let log = self.directory.path().join("state/ishell/ishelld.log");
        let log = fs::read_to_string(log).unwrap();
        log.lines()
            .filter(|line| line.contains(" started "))
            .count()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.ctl(&["shutdown"]).output();
    }
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

struct Follow {
    child: Child,
    stdout: BufReader<std::process::ChildStdout>,
}

impl Follow {
    /// Returns once it is subscribed.
    fn start(home: &Home, args: &[&str]) -> Self {
        let mut child = home
            .ctl(&[&["follow"], args].concat())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let mut stderr = BufReader::new(child.stderr.take().unwrap());
        stderr.read_line(&mut line).unwrap();
        assert!(line.starts_with("seguindo: "), "{line}");
        child.stderr = Some(stderr.into_inner());
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self { child, stdout }
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        line
    }
}

#[test]
fn it_starts_a_daemon_only_when_it_may() {
    let home = Home::new();
    let output = home.run(&["status", "--no-start"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stderr), "o ishelld não está rodando\n");
    assert_eq!(output.stdout, b"");

    let output = home.run(&["status"]);
    assert!(output.status.success(), "{output:?}");
    let shown = text(&output.stdout);
    let version = concat!("ishelld   ", env!("CARGO_PKG_VERSION"), "\npid ");
    assert!(shown.starts_with(version), "{shown}");

    // It goes on after the one that started it.
    let state = home.json(&["status", "--no-start"]);
    assert!(shown.contains(&state["pid"].to_string()), "{shown}");
    assert_eq!(state["clients"], 1);
    assert_eq!(home.starts(), 1);
}

#[test]
fn many_at_the_same_time_start_only_one_daemon() {
    let home = Home::new();
    let running: Vec<_> = (0..8)
        .map(|_| {
            home.ctl(&["--json", "status"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let mut pids: Vec<_> = running
        .into_iter()
        .map(|child| {
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success());
            let state: Value = serde_json::from_slice(&output.stdout).unwrap();
            state["pid"].as_u64().unwrap()
        })
        .collect();
    pids.dedup();

    assert_eq!(pids.len(), 1);
    assert_eq!(home.starts(), 1);
}

#[test]
fn a_killed_daemon_is_replaced() {
    let home = Home::new();
    let first = home.pid();
    let kill = Command::new("kill")
        .args(["-9", &first.to_string()])
        .status();
    assert!(kill.unwrap().success());
    assert!(
        home.directory
            .path()
            .join("run/ishell/ishelld.sock")
            .exists()
    );

    let second = home.pid();
    assert_ne!(second, first);
    assert_eq!(home.pid(), second);
}

#[test]
fn a_daemon_that_is_leaving_is_replaced() {
    let home = Home::new();
    for _ in 0..10 {
        let first = home.pid();
        assert!(home.run(&["shutdown"]).status.success());
        assert_ne!(home.pid(), first);
    }
}

#[test]
fn run_shows_the_error_and_fails() {
    let home = Home::new();
    let output = home.run(&["run", ":messages"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, b"");
    assert_eq!(
        text(&output.stderr),
        "messages: ainda não disponível nesta versão\n"
    );

    let output = home.run(&["run", ":delete! foco"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output.stderr),
        "use :delete! foco para confirmar\nno ishell ctl, a confirmação é --confirm\n"
    );
    let error = home.json(&["run", ":delete foco"]);
    assert_eq!(error["error"]["code"], -32002);
    let error = home.json(&["run", ":delete foco", "--confirm"]);
    assert_eq!(error["error"]["message"], "foco não encontrada");
}

#[test]
fn list_has_every_command() {
    let home = Home::new();
    let commands = home.json(&["list"]);
    let table = home.run(&["list"]);
    let table = text(&table.stdout);
    let commands = commands.as_array().unwrap();
    assert_eq!(table.lines().count(), commands.len());
    assert!(table.contains(":co :checkout "), "{table}");
}

#[test]
fn follow_shows_one_event_per_line() {
    let home = Home::new();
    let mut texts = Follow::start(&home, &[]);
    let mut lines = Follow::start(&home, &["echo", "--json"]);
    home.run(&["run", ":messages"]);
    home.run(&["run", ":nope"]);

    assert_eq!(
        texts.line(),
        "echo  error  messages: ainda não disponível nesta versão\n"
    );
    assert_eq!(
        texts.line(),
        "echo  error  E492: Not an editor command: nope\n"
    );
    lines.line();
    let event: Value = serde_json::from_str(&lines.line()).unwrap();
    assert_eq!(event["method"], "event/echo");
    assert_eq!(event["params"]["rev"], 2);

    // It ends with the daemon, as an error.
    let output = home.json(&["shutdown"]);
    assert_eq!(output, json!({"was_running": true}));
    assert_eq!(texts.line(), "echo  info   : shutdown\n");
    assert_eq!(texts.line(), "");
    assert_eq!(texts.child.wait().unwrap().code(), Some(1));
    let mut message = String::new();
    let mut stderr = texts.child.stderr.take().unwrap();
    stderr.read_to_string(&mut message).unwrap();
    assert_eq!(message, "o ishelld encerrou\n");
    lines.child.wait().unwrap();
}

#[test]
fn follow_refuses_a_topic_the_daemon_does_not_have() {
    let home = Home::new();
    let output = home.run(&["follow", "lyrics"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stderr), "tópico não concedido: lyrics\n");
    assert_eq!(home.run(&["follow", "nope"]).status.code(), Some(2));
}

#[test]
fn shutdown_does_not_start_a_daemon() {
    let home = Home::new();
    let output = home.run(&["shutdown"]);
    assert!(output.status.success());
    assert_eq!(text(&output.stdout), "o ishelld não está rodando\n");
    assert!(!home.directory.path().join("run/ishell").exists());
}

#[test]
fn it_says_why_the_daemon_did_not_start() {
    let home = Home::new();
    let mut state = fs::File::create(home.directory.path().join("state")).unwrap();
    state.write_all(b"not a directory").unwrap();
    let output = home.run(&["status"]);
    assert_eq!(output.status.code(), Some(1));
    let message = text(&output.stderr);
    assert!(message.starts_with("ishelld: "), "{message}");
    assert!(message.contains("state/ishell"), "{message}");

    let output = home.ctl(&["status"]).env_remove("XDG_RUNTIME_DIR").output();
    let output = output.unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).starts_with("XDG_RUNTIME_DIR não está definido"));
}

#[test]
fn the_library_from_the_first_folder_to_the_last() {
    let home = Home::new();
    let empty = home.run(&["library"]);
    let empty = text(&empty.stdout);
    assert!(empty.ends_with("faixas    0 (0s)\n"), "{empty}");

    let music = home.directory.path().join("music");
    fs::create_dir(&music).unwrap();
    let audio = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ishell-engine/tests/audio/tone.opus"
    );
    fs::copy(audio, music.join("a.opus")).unwrap();
    let mut follow = Follow::start(&home, &[]);
    let output = home.run(&["run", ":library add ~/music"]);
    assert_eq!(text(&output.stdout), ": library add ~/music\n");
    let mut lines = Vec::new();
    while !lines
        .last()
        .is_some_and(|line| line == "echo  ok     : scan +1 ~0 -0\n")
    {
        lines.push(follow.line());
        assert_ne!(lines.last().unwrap(), "", "{lines:?}");
    }
    for line in ["⟳ scan 0% (:kill 1)", "✓ scan", "nenhum"] {
        assert!(lines.contains(&format!("jobs  {line}\n")), "{lines:?}");
    }

    let json = home.json(&["library"]);
    let id = json["recent"][0]["recording_id"].as_str().unwrap();
    let track = format!("{id}  Farol — Lia Prado · Costa Clara\n");
    let shown = home.run(&["library"]);
    assert_eq!(
        text(&shown.stdout),
        format!(
            "pastas    1\nartistas  1\nálbuns    1\nfaixas    1 (1s)\n\n\
             últimas adicionadas\n  {track}"
        )
    );
    let found = home.run(&["library", "farol", "lia"]);
    assert_eq!(text(&found.stdout), track);
    let found = home.run(&["library", "nope"]);
    assert_eq!(text(&found.stdout), "nenhuma faixa\n");
    assert_eq!(json["counts"]["tracks"], 1);

    assert_eq!(json["recent"][0]["title"], "Farol");

    let music = fs::canonicalize(music).unwrap();
    let list = home.run(&["run", ":library ls"]);
    let expected = format!("1  {}  1 faixa\n", music.display());
    assert_eq!(text(&list.stdout), expected);
    assert!(home.run(&["run", ":library rm 1"]).status.success());
    assert!(music.join("a.opus").is_file());
    let output = home.run(&["run", ":library add ~/nope"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).starts_with("a pasta não existe: /"));
}

#[test]
fn a_queue_becomes_a_playlist() {
    let home = Home::new();
    let shown = |args: &[&str]| {
        let output = home.run(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        text(&output.stdout).trim_end().to_owned()
    };
    let refused = |args: &[&str]| {
        let output = home.run(args);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {output:?}");
        text(&output.stderr).trim_end().to_owned()
    };
    let empty = "(solta)\nfila vazia · ishell ctl queue add <id>";
    assert_eq!(shown(&["queue"]), empty);
    assert_eq!(shown(&["playlists"]), "nenhuma playlist · :branch <nome>");
    assert_eq!(shown(&["relink"]), "nenhuma faixa sumida");
    let loose = "fila solta, sem commits · :branch <nome>";
    assert_eq!(shown(&["run", ":log"]), loose);

    let music = home.directory.path().join("music");
    fs::create_dir(&music).unwrap();
    let audio = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ishell-engine/tests/audio/tone.opus"
    );
    fs::copy(audio, music.join("a.opus")).unwrap();
    let mut follow = Follow::start(&home, &[]);
    shown(&["run", ":library add ~/music"]);
    while follow.line() != "echo  ok     : scan +1 ~0 -0\n" {}
    let id = home.json(&["library"])["recent"][0]["recording_id"].take();
    let id = id.as_str().unwrap();

    let mut follow = Follow::start(&home, &["queue", "playlist"]);
    assert_eq!(shown(&["queue", "add", id]), ": queue add Farol");
    assert_eq!(follow.line(), "queue  1 faixa\n");
    assert_eq!(follow.line(), "playlist  (solta) · não salva\n");
    assert_eq!(shown(&["queue", "add", id, id]), ": queue add 2 faixas");
    assert_eq!(shown(&["queue", "mv", "1", "down"]), ": mv down");
    assert_eq!(shown(&["queue", "rm", "3"]), ": rm");
    assert_eq!(refused(&["queue", "rm", "3"]), "não há item 3 na fila");
    assert_eq!(refused(&["queue", "play", "0"]), "não há item 0 na fila");
    assert_eq!(shown(&["run", ":branch foco"]), ": branch foco");
    assert_eq!(shown(&["queue", "play", "2"]), ": play Farol");
    let log = home.json(&["run", ":log"]);
    let head = log["output"]["commits"][0]["short"].as_str().unwrap();
    let song = "Farol — Lia Prado";
    let queue = format!("foco {head}\n  1  {song}\n▶ 2  {song}");
    assert_eq!(shown(&["queue"]), queue);
    assert_eq!(shown(&["run", ":log"]), format!("{head}  +2 -0"));

    let new = "playlist vazia criada vazia";
    assert_eq!(shown(&["playlists", "new", "vazia"]), new);
    let diff = format!("- {song}\n- {song}\n+0 -2 ~0 · 0 em comum");
    assert_eq!(shown(&["run", ":diff vazia"]), diff);
    let added = shown(&["add-to", "vazia", id]);
    assert!(added.starts_with(": add-to vazia\n"), "{added}");
    assert!(added.ends_with("  +1 -0"), "{added}");
    let list = shown(&["playlists"]);
    let first = format!("* {head}  foco  2 faixas\n");
    assert!(list.starts_with(&first), "{list}");
    assert!(list.ends_with("  vazia  1 faixa"), "{list}");
    // With it on, `:co!` would save the empty queue first, as on Android.
    shown(&["run", ":set autosave=off"]);
    let unconfirmed = refused(&["queue", "clear"]);
    let hint = "no ishell ctl, a confirmação é --confirm";
    assert!(unconfirmed.ends_with(hint), "{unconfirmed}");
    assert_eq!(shown(&["queue", "clear", "--confirm"]), ": queue clear");

    // The file leaves the library, and the playlist still has it.
    shown(&["run", ":co! foco", "--confirm"]);
    shown(&["run", ":library rm 1"]);
    let missing = shown(&["relink"]);
    let mut lines = missing.lines();
    let (identity, title) = lines.next().unwrap().split_once("  ").unwrap();
    assert_eq!(title, song);
    assert_eq!(
        lines.next(),
        Some("  na fila · 2 playlists · 1 play · sem candidatos")
    );
    let none = "sem candidatos · qualquer id de 'ishell ctl library' serve";
    assert_eq!(shown(&["relink", identity]), none);
    assert_eq!(refused(&["relink", identity, id]), "faixa desconhecida");
    assert!(shown(&["queue"]).ends_with(&format!(
        "▶ 1  {song}  indisponível\n  2  {song}  indisponível"
    )));
}

#[test]
fn the_history_is_shown_and_cleared() {
    let home = Home::new();
    let shown = |args: &[&str]| {
        let output = home.run(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        text(&output.stdout).trim_end().to_owned()
    };
    assert_eq!(shown(&["history"]), "plays  0");
    let music = home.directory.path().join("music");
    fs::create_dir(&music).unwrap();
    let audio = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ishell-engine/tests/audio/tone.opus"
    );
    fs::copy(audio, music.join("a.opus")).unwrap();
    let mut follow = Follow::start(&home, &[]);
    shown(&["run", ":library add ~/music"]);
    while follow.line() != "echo  ok     : scan +1 ~0 -0\n" {}
    let id = home.json(&["library"])["recent"][0]["recording_id"].take();
    let id = id.as_str().unwrap();
    shown(&["queue", "add", id]);

    // One second is too short to count.
    let mut follow = Follow::start(&home, &["history"]);
    shown(&["run", ":play"]);
    let line = follow.line();
    // The history has the artist of the album, and the queue the one of the track.
    let played = "history  0 plays · Farol — Maré Cheia  0:0";
    assert!(line.starts_with(played), "{line}");
    assert!(line.ends_with("  até o fim · não conta\n"), "{line}");
    let song = "Farol — Lia Prado";
    let current = format!("plays  0\natual  {song}  nunca tocada");
    assert_eq!(shown(&["history"]), current);

    // As a daemon that died leaves it.
    shown(&["shutdown"]);
    let file = home
        .directory
        .path()
        .join("state/ishell/play-checkpoint.txt");
    let checkpoint = format!(
        "version=1\nrecording_id={id}\nstarted_at=1798000000000\n\
         ended_at=1798000100000\nplayed_ms=100000\ntrack_ms=200000\n"
    );
    fs::write(file, checkpoint).unwrap();
    let current = format!("plays  1\natual  {song}  plays 1 · last ");
    let mut history = shown(&["history"]);
    // The new daemon answers before it has the last track again.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !history.starts_with(&current) {
        assert!(Instant::now() < deadline, "{history}");
        history = shown(&["history"]);
    }
    let recent = format!("\n\núltimas tocadas\n  {id}  Farol — Maré Cheia  ");
    assert!(history.contains(&recent), "{history}");
    assert!(shown(&["history", "track", id]).starts_with("plays 1 · last "));
    let json = home.json(&["history"]);
    assert_eq!(
        (&json["plays"], &json["current"]["plays"]["plays"]),
        (&json!(1), &json!(1))
    );

    let output = home.run(&["history", "clear"]);
    assert_eq!(output.status.code(), Some(1));
    let refused = "confirme para apagar o histórico\nno ishell ctl, a confirmação é --confirm\n";
    assert_eq!(text(&output.stderr), refused);
    let cleared = shown(&["history", "clear", "--confirm"]);
    assert_eq!(cleared, "histórico apagado, 2 plays");
    assert_eq!(shown(&["history", "track", id]), "nunca tocada");
}
