// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The interface without a terminal or a daemon: keys and messages go in, and screens and
//! requests come out.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ishell_proto::command::spec::commands;
use ishell_proto::event::Topic;
use ishell_proto::jsonrpc::Message;
use ishell_proto::method::Capabilities;
use ishell_view::mode::Mode;
use ishell_view::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use serde_json::{Value, json};

use super::app::App;
use super::draw::{Depth, paint};
use super::keymap::{Action, Keymap};

/// When the player said where it was, and how long ago that is.
pub(super) const THEN: u64 = 1_700_000_000_000;
pub(super) const NOW: u64 = THEN + 1_000;

pub(super) struct Bench {
    pub app: App,
    pub rev: u64,
    /// What was asked of the frames, which goes with the screen and not with the keys.
    pub frames: Vec<Value>,
}

impl Bench {
    pub fn new() -> Self {
        Self {
            app: App::new(Keymap::default(), Some("/home/ana".to_owned())),
            rev: 10,
            frames: Vec::new(),
        }
    }

    /// Connected to a daemon that has some music and is playing.
    pub fn playing() -> Self {
        let mut bench = Self::new();
        bench.connect();
        let mut answers = 0;
        for request in bench.requests() {
            let result = match request["method"].as_str().unwrap() {
                "state/get" if request["params"]["topics"] == json!(["stats"]) => json!({}),
                "state/get" => json!({
                    "player": {
                        "rev": 1, "playing": true, "position_ms": 60_000, "at_ms": THEN,
                        "item": {
                            "item_id": "1", "title": "Farol Aceso", "artist": "Vela Norte",
                            "album": "Costa Clara", "duration_ms": 162_000,
                        },
                        "volume": 72, "repeat": "off", "shuffle": false,
                    },
                    "playlist": {
                        "rev": 1, "dirty": true,
                        "checked_out": {"id": "1", "name": "daft-mix", "head": "a41c9"},
                    },
                    "library": {"rev": 1, "tracks": 1204},
                    "jobs": {"rev": 1, "jobs": [{
                        "number": 3, "kind": "scan", "state": "run", "percent": 42,
                        "killable": true,
                    }]},
                    "config": {"rev": 1, "values": {"theme": "ishell", "nick": "2gab"}},
                }),
                "library/counts" => json!({
                    "folders": 1, "artists": 87, "albums": 112, "tracks": 1204,
                    "duration_ms": 280_920_000,
                }),
                "history/recent" => json!({"tracks": []}),
                _ => continue,
            };
            bench.answer(&request, &result);
            answers += 1;
        }
        assert_eq!(answers, 4);
        bench
    }

    pub fn connect(&mut self) {
        self.app.connected(&Capabilities {
            effects: Vec::new(),
            topics: Topic::ALL.to_vec(),
        });
    }

    pub fn requests(&mut self) -> Vec<Value> {
        let lines = self.app.take_requests();
        let parsed = lines
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap());
        let of_frames = |request: &Value| {
            let topics = request["params"]["topics"].as_array();
            let topics = topics.filter(|_| request["method"] != "state/get");
            let mut topics = topics.into_iter().flatten();
            topics.any(|topic| {
                ["viz", "levels", "monitor"]
                    .iter()
                    .any(|name| topic == name)
            })
        };
        let (frames, others) = parsed.partition(of_frames);
        self.frames.extend::<Vec<_>>(frames);
        others
    }

    pub fn receive(&mut self, message: &Value) {
        let message = Message::from_line(&message.to_string()).unwrap();
        self.app.message(message);
    }

    pub fn answer(&mut self, request: &Value, result: &Value) {
        self.receive(&json!({"jsonrpc": "2.0", "id": request["id"], "result": result}));
    }

    pub fn event(&mut self, topic: &str, mut state: Value) {
        self.rev += 1;
        state["rev"] = self.rev.into();
        let method = format!("event/{topic}");
        self.receive(&json!({"jsonrpc": "2.0", "method": method, "params": state}));
    }

    pub fn theme(&mut self, name: &str) {
        self.event("config", json!({"values": {"theme": name, "nick": "2gab"}}));
    }

    pub fn press(&mut self, code: KeyCode) {
        self.app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    pub fn keys(&mut self, text: &str) {
        for c in text.chars() {
            self.press(KeyCode::Char(c));
        }
    }

    /// Types a command and sends it.
    pub fn run(&mut self, line: &str) {
        self.keys(":");
        self.keys(line);
        self.press(KeyCode::Enter);
    }

    pub fn buffer(&mut self, width: u16, height: u16, depth: Depth) -> Buffer {
        let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
        let screen = self.app.screen(width, height, NOW);
        paint(&mut buffer, &screen, self.app.theme(), depth);
        buffer
    }

    pub fn rows(&mut self, width: u16, height: u16) -> Vec<String> {
        rows(&self.buffer(width, height, Depth::TrueColor))
    }

    pub fn screen(&mut self) -> String {
        self.rows(120, 36).join("\n")
    }

    /// The last line, without the keys on the right.
    pub fn echo(&mut self) -> String {
        let last = self.rows(120, 36).pop().unwrap();
        last.trim().split("  ").next().unwrap().to_owned()
    }

    pub fn snapshot(&mut self, width: u16, height: u16) -> String {
        drawn(&self.buffer(width, height, Depth::TrueColor))
    }
}

/// The text. The second half of a wide character is not there.
fn rows(buffer: &Buffer) -> Vec<String> {
    let width = usize::from(buffer.area.width);
    let row = |cells: &[ratatui::buffer::Cell]| {
        let mut text = String::new();
        let mut skip = 0;
        for cell in cells {
            if skip == 0 {
                text.push_str(cell.symbol());
                skip = ratatui::text::Span::raw(cell.symbol()).width().max(1);
            }
            skip -= 1;
        }
        text
    };
    buffer.content.chunks(width).map(row).collect()
}

/// The text, then a letter for the style of each cell, and what each letter is.
fn drawn(buffer: &Buffer) -> String {
    let color = |color: Color| match color {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        other => other.to_string(),
    };
    let mut out = String::new();
    for row in rows(buffer) {
        let _ = writeln!(out, "|{row}|");
    }
    let mut letters = BTreeMap::new();
    let mut legend = String::new();
    for cells in buffer.content.chunks(buffer.area.width.into()) {
        out.push('\n');
        for cell in cells {
            // The color of a space is not seen.
            let text = if cell.symbol() == " " {
                "—".to_owned()
            } else {
                color(cell.fg)
            };
            let mut style = format!("{text} on {}", color(cell.bg));
            for (modifier, name) in [(Modifier::BOLD, " bold"), (Modifier::ITALIC, " italic")] {
                if cell.modifier.contains(modifier) && cell.symbol() != " " {
                    style += name;
                }
            }
            // The list of themes has more colors than there are letters in ASCII.
            let next = ('a'..='z')
                .chain('A'..='Z')
                .chain('Α'..='Ω')
                .chain('α'..='ω')
                .chain('а'..='я');
            let next = next
                .filter(|c| c.is_alphabetic())
                .nth(letters.len())
                .unwrap();
            let letter = *letters.entry(style).or_insert_with_key(|style| {
                let _ = writeln!(legend, "{} {style}", next);
                next
            });
            out.push(letter);
        }
    }
    format!("{out}\n\n{legend}")
}

const SIZES: [(u16, u16); 3] = [(120, 36), (90, 24), (60, 20)];

#[test]
fn the_shell_in_every_theme_and_width() {
    for theme in Theme::all() {
        let mut bench = Bench::playing();
        bench.theme(theme.name);
        for (width, height) in SIZES {
            let name = format!("home_{}_{width}", theme.name);
            insta::assert_snapshot!(name, bench.snapshot(width, height));
        }
    }
}

#[test]
fn the_pickers_and_the_command_line() {
    let mut bench = Bench::playing();
    bench.keys("?");
    insta::assert_snapshot!("help_90", bench.snapshot(90, 24));
    bench.press(KeyCode::Esc);
    bench.run("set theme");
    insta::assert_snapshot!("themes_120", bench.snapshot(120, 36));
    bench.press(KeyCode::Esc);
    bench.keys("4:library add ~/Music");
    insta::assert_snapshot!("typing_60", bench.snapshot(60, 20));
}

#[test]
fn the_symbols_follow_the_font() {
    for glyphs in ["nerd", "ascii"] {
        let mut bench = Bench::playing();
        let values = json!({"theme": "ishell", "glyphs": glyphs, "nick": "2gab"});
        bench.event("config", json!({ "values": values }));
        let name = format!("glyphs_{glyphs}");
        insta::assert_snapshot!(name, bench.rows(90, 24).join("\n"));
        if glyphs == "ascii" {
            // Only the texts have accents and dots.
            let symbols = bench
                .screen()
                .replace('·', "")
                .replace(char::is_alphabetic, "");
            assert!(symbols.is_ascii(), "{symbols}");
        }
    }
}

#[test]
fn with_256_colors_there_is_no_true_color() {
    let mut bench = Bench::playing();
    bench.keys("?");
    let buffer = bench.buffer(90, 24, Depth::Colors256);
    let indexed = |color| matches!(color, Color::Indexed(16..));
    assert!(
        buffer
            .content
            .iter()
            .all(|cell| indexed(cell.fg) && indexed(cell.bg))
    );
}

/// Style guide, first principle: whoever uses the keys learns the commands.
#[test]
fn every_key_shows_its_command() {
    let keymap = Keymap::default();
    let mut checked = 0;
    for (mode, keys, action) in keymap.all() {
        let mut bench = Bench::playing();
        if let Some(mode) = mode {
            bench.keys(mode.key());
        }
        for key in keys.split(' ') {
            let code = match key {
                "space" => KeyCode::Char(' '),
                "left" => KeyCode::Left,
                "right" => KeyCode::Right,
                "delete" => KeyCode::Delete,
                key if key.chars().count() > 1 => continue,
                key => KeyCode::Char(key.chars().next().unwrap()),
            };
            bench.press(code);
        }
        let expected = match action {
            // There is nothing to act on.
            Action::Run(line)
                if matches!(mode, Some(Mode::Library | Mode::Playlist)) && line != "w" =>
            {
                format!("{line}: nada selecionado")
            }
            // The tabs show the mode. The line is empty.
            Action::Run(line) if Mode::ALL.iter().any(|mode| mode.key() == line) => ":".to_owned(),
            Action::Run(line) => format!(": {line}"),
            Action::NextMode | Action::PreviousMode => ":".to_owned(),
            // These don't change anything.
            _ => continue,
        };
        bench
            .app
            .key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(bench.echo(), expected, "{keys}");
        checked += 1;
    }
    assert_eq!(checked, 34);
}

#[test]
fn a_key_sends_its_command() {
    let mut bench = Bench::playing();
    bench.press(KeyCode::Char(' '));
    let request = &bench.requests()[0];
    assert_eq!(request["method"], "command/run");
    assert_eq!(request["params"], json!({"line": "toggle"}));
    let echo = json!({"echo": {"text": ": pause", "level": "info"}});
    bench.answer(request, &echo);
    assert_eq!(bench.echo(), ": pause");
}

#[test]
fn the_keys_change_the_mode() {
    let mut bench = Bench::playing();
    let mut shows = |keys: &str, text: &str| {
        bench.keys(keys);
        let screen = bench.screen();
        assert!(screen.contains(text), "{keys}: {screen}");
    };
    shows("4", " LIBRARY ");
    shows("gt", "sem letra");
    shows("gT", " LIBRARY ");
    shows("c", "config · chega no D15");
    shows("gt", "now playing");
    shows("gT", "config · chega no D15");
    shows("8", " STATS ");
    // Not a sequence: the second key is what it is alone.
    shows("gc", "config · chega no D15");
    shows(":q\n", "config · chega no D15");
    bench.press(KeyCode::Enter);
    assert!(bench.screen().contains("now playing"));
    assert!(!bench.app.quit);
    bench.run("q");
    assert!(bench.app.quit);
    // Only what the mode shows is asked for.
    let commands = |request: &Value| request["method"] == "command/run";
    assert!(!bench.requests().iter().any(commands));
}

#[test]
fn tab_completes_and_the_history_returns() {
    let mut bench = Bench::playing();
    bench.keys(":sh");
    bench.press(KeyCode::Tab);
    assert_eq!(bench.echo(), ":shuffle");
    bench.press(KeyCode::Tab);
    assert_eq!(bench.echo(), ":shutdown");
    bench.press(KeyCode::BackTab);
    bench.press(KeyCode::Enter);
    assert_eq!(bench.requests()[0]["params"]["line"], "shuffle");
    bench.keys(":");
    bench.press(KeyCode::Up);
    assert_eq!(bench.echo(), ":shuffle");
    bench.press(KeyCode::Esc);
    assert_eq!(bench.echo(), ": shuffle");
}

#[test]
fn only_a_bang_confirms() {
    let mut bench = Bench::playing();
    let mut params = |line: &str| {
        bench.run(line);
        bench.requests()[0]["params"].clone()
    };
    let confirmed = |line| json!({"line": line, "confirm": true});
    assert_eq!(params("delete foco"), json!({"line": "delete foco"}));
    for line in ["delete! foco", "co! foco", "history! clear", "set! all&"] {
        assert_eq!(params(line), confirmed(line));
    }
}

#[test]
fn what_is_not_there_yet_says_so() {
    let mut bench = Bench::playing();
    for (line, echo) in [
        ("nope", "E492: Not an editor command: nope"),
        ("5", "E492: Not an editor command: 5"),
        ("lock", "não se aplica no desktop"),
        ("rm", "rm: nada selecionado"),
        ("viz full", "viz full: ainda não disponível nesta versão"),
        ("about", "about: chega no D15"),
    ] {
        bench.run(line);
        assert_eq!(bench.echo(), echo);
    }
    // It lacks the path.
    bench.run("library add");
    assert_eq!(bench.echo(), ":library add");
    assert_eq!(bench.requests(), [Value::Null; 0]);
}

#[test]
fn the_help_reaches_the_last_command() {
    let mut bench = Bench::playing();
    bench.run("help");
    let available = commands().iter().filter(|spec| spec.available);
    let last = available.clone().next_back().unwrap();
    for _ in 1..available.count() {
        bench.press(KeyCode::Down);
    }
    let screen = bench.rows(60, 20).join("\n");
    assert!(screen.contains(&format!(":{}", last.name)), "{screen}");
    // Choosing writes it, and a second enter sends it.
    bench.press(KeyCode::Enter);
    assert_eq!(bench.echo(), format!(":{}", last.example));
    assert_eq!(bench.requests(), [Value::Null; 0]);
}

#[test]
fn a_theme_is_seen_before_it_is_saved() {
    let mut bench = Bench::playing();
    bench.run("theme");
    bench.keys("gruv");
    assert_eq!(bench.app.theme().name, "gruvbox");
    bench.press(KeyCode::Esc);
    assert_eq!(bench.app.theme().name, "ishell");

    bench.run("set theme");
    bench.press(KeyCode::Down);
    bench.press(KeyCode::Enter);
    assert_eq!(bench.app.theme().name, "tokyonight");
    let request = &bench.requests()[0];
    assert_eq!(request["params"]["line"], "set theme=tokyonight");
    let error = json!({"code": 1, "message": "config.toml: não deu"});
    bench.receive(&json!({"jsonrpc": "2.0", "id": request["id"], "error": error}));
    assert_eq!(bench.app.theme().name, "ishell");
    assert_eq!(bench.echo(), "config.toml: não deu");

    // Another interface changed it.
    bench.theme("nord");
    assert_eq!(bench.app.theme().name, "nord");
}

#[test]
fn the_state_of_the_daemon_is_in_the_modeline() {
    let mut bench = Bench::new();
    assert!(bench.screen().contains("ishelld · conectando"));
    bench = Bench::playing();
    assert!(bench.screen().contains("ishelld · local"));
    // In the home it is in a pane, and not twice.
    assert!(!bench.screen().contains("⟳ scan 42%"));
    assert!(bench.screen().contains("─ monitor ─"));
    bench.keys("8");
    assert!(bench.screen().contains("⟳ scan 42%"));
    bench.keys("1");

    bench.app.lost();
    let screen = bench.screen();
    assert!(screen.contains("ishelld · reconectando"), "{screen}");
    for gone in ["Farol Aceso", "scan", "72%"] {
        assert!(!screen.contains(gone), "{screen}");
    }
    bench.press(KeyCode::Char(' '));
    assert_eq!(bench.echo(), "o ishelld não está rodando");
    assert_eq!(bench.requests(), [Value::Null; 0]);
    bench.app.down("sem ele".to_owned());
    assert!(bench.screen().contains("ishelld · caiu"));
    assert_eq!(bench.echo(), "sem ele");
    // Only once.
    bench.keys("4");
    bench.app.down("sem ele".to_owned());
    assert_eq!(bench.echo(), ":");

    // The new one starts counting again.
    bench.connect();
    assert!(bench.screen().contains("ishelld · local"));
    let asked = bench.requests();
    let methods: Vec<_> = asked.iter().map(|request| &request["method"]).collect();
    // The mode of the library is open.
    let expected = [
        "command/list",
        "subscribe",
        "state/get",
        "library/counts",
        "library/folders",
        // Of the stats.
        "state/get",
    ];
    assert_eq!(methods, expected);
    // What was said about the outage goes with it.
    bench.app.lost();
    bench.app.down("sem ele".to_owned());
    bench.connect();
    assert_eq!(bench.echo(), ":");
    bench.rev = 0;
    let echo = json!({"text": ": scan +1", "level": "ok"});
    bench.event("echo", echo);
    assert_eq!(bench.echo(), ": scan +1");
}

#[test]
fn a_lost_event_is_asked_for() {
    let mut bench = Bench::playing();
    bench.event("jobs", json!({"jobs": []}));
    assert_eq!(bench.requests()[0]["method"], "state/get");
    bench.event("jobs", json!({"jobs": []}));
    assert_eq!(bench.requests(), [Value::Null; 0]);
    // An old one changes nothing.
    bench.rev = 0;
    bench.event(
        "jobs",
        json!({"jobs": [
            {"number": 1, "kind": "scan", "state": "run", "killable": true},
        ]}),
    );
    assert!(!bench.screen().contains("scan"));
}

#[test]
fn a_command_being_typed_is_not_interrupted() {
    let mut bench = Bench::playing();
    bench.keys(":vol");
    bench.event("echo", json!({"text": ": scan +1", "level": "ok"}));
    assert_eq!(bench.echo(), ":vol");
    assert!(bench.screen().contains(" CMD "));
    // A pasted line break does not send anything.
    bench.app.paste(" 70\n:stop\n");
    assert_eq!(bench.echo(), ":vol 70 :stop");
    bench.press(KeyCode::Esc);
    assert_eq!(bench.echo(), ": scan +1");
}

#[test]
fn the_clock_of_the_track_moves_by_itself() {
    let mut bench = Bench::playing();
    assert!(bench.screen().contains("1:01 / 2:42"));
    assert_eq!(bench.app.next_change_ms(NOW + 250), Some(750));
    // It never goes past the end.
    bench.app.screen(120, 36, NOW + 1_000_000);
    bench.keys("4");
    assert_eq!(bench.app.next_change_ms(NOW), None);
}

#[test]
fn the_folders_are_a_list() {
    let mut bench = Bench::playing();
    bench.run("library ls");
    let request = &bench.requests()[0];
    let folder = json!({"number": 1, "path": "/m/farol", "tracks": 1, "available": false});
    let result = json!({
        "echo": {"text": ": library ls", "level": "info"},
        "output": {"folders": [folder]},
    });
    bench.answer(request, &result);
    assert!(bench.screen().contains("1  /m/farol  1 faixa · fora do ar"));
}
