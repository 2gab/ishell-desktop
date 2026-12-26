// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The library and the playlist, with a daemon that answers from a small world of its own.

use ishell_proto::library::Cover;
use ishell_view::text::Span;
use ishell_view::theme::Token;
use ratatui::crossterm::event::KeyCode;
use serde_json::{Value, json};

use super::draw::Depth;
use super::tests::Bench;

const DAY: u64 = 24 * 60 * 60 * 1000;

/// The date of what happened so many days before the screens of [`Bench`].
fn days_ago(days: u64) -> u64 {
    super::tests::NOW - days * DAY
}

fn track(id: &str, title: &str, duration_ms: u64) -> Value {
    json!({
        "recording_id": id, "title": title, "artist": "Vela Norte", "album": "Costa Clara",
        "year": 2019, "duration_ms": duration_ms, "codec": "flac", "bitrate": 912,
        "added_at_ms": 0,
    })
}

fn tracks() -> Vec<Value> {
    vec![
        track("r1", "Farol Aceso", 162_000),
        track("r2", "Maré de Vidro", 215_000),
        track("r3", "Quando o Vento Vira", 188_000),
        track("r4", "Sal", 97_000),
    ]
}

fn item(id: &str, recording: Option<&str>, title: &str) -> Value {
    let mut item = json!({
        "item_id": id, "title": title, "artist": "Vela Norte", "album": "Costa Clara",
        "duration_ms": 162_000,
    });
    match recording {
        Some(recording) => item["recording_id"] = recording.into(),
        None => item["identity_id"] = format!("gone-{id}").into(),
    }
    item
}

/// A sun over the sea.
fn cover() -> Cover {
    let color = |at: u32| {
        let (x, y) = (at % 16, at / 16);
        match (x.abs_diff(8).pow(2) + y.abs_diff(6).pow(2), y) {
            (0..=9, 0..=8) => [0xf5, 0xa3, 0x5c],
            (_, 0..=8) => [0x2b, 0x1f, 0x4a],
            (_, _) if (x + y) % 5 == 0 => [0x3f, 0xa7, 0xd6],
            _ => [0x10, 0x3a, 0x5c],
        }
    };
    Cover::new(16, (0..256).map(color))
}

/// What the daemon answers to a method.
fn answer(method: &str, params: &Value) -> Option<Value> {
    let listing = |items: Vec<Value>| json!({"total": items.len(), "items": items});
    Some(match method {
        "library/folders" => json!({"folders": [
            {"number": 1, "path": "/home/ana/music", "tracks": 1204, "available": true},
        ]}),
        "library/artists" => listing(vec![
            json!({"name": "Bruma Lenta", "albums": 2, "tracks": 19}),
            json!({"name": "Lia Prado", "albums": 1, "tracks": 9}),
            json!({"name": "Maré Alta", "albums": 0, "tracks": 14}),
            json!({"name": "Vela Norte", "albums": 3, "tracks": 31}),
        ]),
        "library/albums" => listing(vec![
            json!({"title": "Costa Clara", "year": 2019, "tracks": 4, "duration_ms": 662_000}),
            json!({"title": "Ilha", "year": 2022, "tracks": 11, "duration_ms": 1}),
            json!({"tracks": 2, "duration_ms": 1}),
        ]),
        "library/tracks" => listing(tracks()),
        "library/search" => listing(vec![
            track("r2", "Maré de Vidro", 215_000),
            track(
                "r5",
                "Vela Norte - Quando o Vento Vira no Fim da Tarde",
                251_000,
            ),
        ]),
        "library/track" => {
            let id = params["recording_id"].as_str()?;
            let known = tracks()
                .into_iter()
                .find(|track| track["recording_id"] == id);
            let mut track = known?;
            track["sample_rate"] = 44_100.into();
            track
        }
        "library/cover" if params["recording_id"] == "r1" => json!({ "cover": cover() }),
        "library/cover" => json!({}),
        "library/file" => json!({
            "size": 18_470_000, "channels": 2, "bits": 16, "mbid": "0b1c",
        }),
        "library/ids" => json!({"recording_ids": ["r1", "r2", "r3", "r4"]}),
        "history/track" if params["recording_id"] == "r1" => {
            json!({"plays": 9, "last_played_at_ms": days_ago(2)})
        }
        "history/track" => json!({"plays": 0}),
        "history/recent" => json!({"tracks": [
            {"recording_id": "r1", "title": "Farol Aceso", "artist": "Vela Norte",
             "duration_ms": 162_000, "played_at_ms": days_ago(0)},
            {"recording_id": "r6", "title": "Onda Mansa", "artist": "Lia Prado",
             "duration_ms": 187_000, "played_at_ms": days_ago(0) - 12 * 60_000},
            {"recording_id": "r7", "title": "Lia Prado - Cais Antigo", "artist": "Lia Prado",
             "duration_ms": 254_000, "played_at_ms": days_ago(1)},
        ]}),
        "playlist/list" => json!({"playlists": [
            {"id": "1", "name": "maré", "tracks": 4, "head": "a41c9", "updated_at_ms": 0,
             "checked_out": true},
            {"id": "2", "name": "viagem", "tracks": 23, "head": "0be77", "updated_at_ms": 0,
             "checked_out": false},
        ]}),
        "playlist/log" => json!({"commits": [
            {"id": "a41c9f", "short": "a41c9", "message": "+2 -1", "added": 2, "removed": 1,
             "created_at_ms": days_ago(2)},
            {"id": "77d01b", "short": "77d01", "message": "primeira versão", "added": 3,
             "removed": 0, "created_at_ms": days_ago(65)},
        ]}),
        "playlist/diff" => json!({"unchanged": 2, "lines": [
            {"kind": "added", "title": "Ponte Baixa", "artist": "Lia Prado"},
            {"kind": "removed", "title": "Sal", "artist": "Vela Norte"},
        ]}),
        "library/missing" => listing(vec![
            json!({"identity_id": "gone-3", "title": "Último Barco", "artist": "Lia Prado",
                "album": "Ilha", "duration_ms": 149_000,
                "place": "/home/ana/music/antigas/Lia Prado/Ilha/03 Último Barco.mp3",
                "in_queue": true, "playlists": 2, "plays": 14, "candidates": 2}),
            json!({"identity_id": "gone-9", "title": "Neblina", "in_queue": false,
                "playlists": 1, "plays": 1, "candidates": 0}),
        ]),
        "library/candidates" => json!({"candidates": [
            {"reason": "audio-hash", "path": "/home/ana/music/Lia Prado/Ilha/03 Último Barco.flac",
             "track": {"recording_id": "r8", "title": "Último Barco", "artist": "Lia Prado",
                "album": "Ilha", "duration_ms": 149_000, "codec": "flac", "bitrate": 880,
                "added_at_ms": 0}},
            {"reason": "title", "path": "/home/ana/music/coletânea/Último Barco.mp3",
             "track": {"recording_id": "r9", "title": "Último Barco (ao vivo)",
                "artist": "Lia Prado", "album": "Coletânea", "duration_ms": 171_000,
                "codec": "mp3", "bitrate": 160, "added_at_ms": 0}},
        ]}),
        _ => return None,
    })
}

impl Bench {
    /// Answers what was asked, and what is asked because of the answers. What is left are
    /// the commands.
    fn serve(&mut self) -> Vec<Value> {
        let mut commands = Vec::new();
        loop {
            let requests = self.requests();
            if requests.is_empty() {
                return commands;
            }
            for request in requests {
                let method = request["method"].as_str().unwrap();
                match answer(method, &request["params"]) {
                    Some(result) => self.answer(&request, &result),
                    None if method == "command/run" => commands.push(request),
                    None => {}
                }
            }
        }
    }

    /// Serves, and says the only command there was.
    fn command(&mut self) -> Value {
        let mut commands = self.serve();
        assert_eq!(commands.len(), 1, "{commands:?}");
        commands.remove(0)["params"].take()
    }

    fn glyphs(&mut self, glyphs: &str) {
        let values = json!({"theme": "ishell", "glyphs": glyphs, "nick": "ana"});
        self.event("config", json!({ "values": values }));
    }

    /// The third is gone from the library, the second was added, and one was taken out.
    fn queue(&mut self) {
        let items = [
            item("1", Some("r1"), "Farol Aceso"),
            item("2", Some("r2"), "Maré de Vidro"),
            item("3", None, "Último Barco"),
            item("4", Some("r4"), "Sal"),
        ];
        let queue = json!({ "items": items });
        self.event("queue", queue);
        let playlist = json!({
            "checked_out": {"id": "1", "name": "maré", "head": "a41c9"}, "dirty": true,
            "changes": {
                "added": ["2"],
                "removed": [{"item_id": "9", "title": "Quando o Vento Vira", "after": "3"}],
            },
        });
        self.event("playlist", playlist);
        let mut player = json!({
            "playing": true, "position_ms": 60_000, "at_ms": super::tests::THEN, "volume": 72,
            "repeat": "off", "shuffle": false,
        });
        player["item"] = item("1", Some("r1"), "Farol Aceso");
        self.event("player", player);
    }

    /// With nothing in the queue.
    fn no_queue(&mut self) {
        self.event("queue", json!({"items": []}));
        self.event("playlist", json!({"dirty": false}));
        let player = json!({
            "playing": false, "stopped": true, "position_ms": 0, "at_ms": 0, "volume": 72,
            "repeat": "off", "shuffle": false,
        });
        self.event("player", player);
    }

    /// In a mode, with the queue and everything answered.
    fn at(mode: &str) -> Self {
        let mut bench = Self::playing();
        bench.event("jobs", json!({"jobs": []}));
        bench.queue();
        bench.keys(mode);
        assert!(bench.serve().is_empty());
        bench
    }

    /// Down to the tracks of an album.
    fn at_tracks() -> Self {
        let mut bench = Self::at("4");
        bench.keys("G");
        for _ in 0..2 {
            bench.press(KeyCode::Enter);
            bench.serve();
        }
        bench
    }

    fn refuse(&mut self, request: &Value, message: &str) {
        let error = json!({"code": 1, "message": message});
        self.receive(&json!({"jsonrpc": "2.0", "id": request["id"], "error": error}));
    }
}

#[test]
fn the_modes_in_every_width_and_font() {
    let library: fn() -> Bench = Bench::at_tracks;
    let playlist: fn() -> Bench = || Bench::at("3");
    let no_queue = |bench: &mut Bench| bench.no_queue();
    let gone = |bench: &mut Bench| bench.keys("jj");
    let relink = |bench: &mut Bench| {
        bench.run("relink");
        bench.serve();
        bench.press(KeyCode::Enter);
    };
    type Scene = (&'static str, fn() -> Bench, fn(&mut Bench));
    let scenes: [Scene; 7] = [
        ("library", library, |_| {}),
        ("library_no_queue", library, no_queue),
        ("library_relink", library, relink),
        ("playlist", playlist, |_| {}),
        ("playlist_no_queue", playlist, no_queue),
        ("playlist_gone", playlist, gone),
        ("playlist_relink", playlist, relink),
    ];
    for (name, open, change) in scenes {
        for glyphs in ["unicode", "nerd", "ascii"] {
            let mut bench = open();
            bench.glyphs(glyphs);
            change(&mut bench);
            bench.serve();
            for (width, height) in [(90, 24), (120, 36)] {
                let name = format!("{name}_{glyphs}_{width}");
                if glyphs == "unicode" {
                    insta::assert_snapshot!(name, bench.snapshot(width, height));
                } else {
                    insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
                }
                if glyphs == "ascii" {
                    let symbols = bench.rows(width, height).concat();
                    let symbols = symbols.replace(['·', '…'], "");
                    let symbols = symbols.replace(char::is_alphabetic, "");
                    assert!(symbols.is_ascii(), "{symbols}");
                }
            }
        }
    }
}

/// The two modes that show the current track, in all they can be.
#[test]
fn the_current_track_in_every_width_and_font() {
    for (mode, key) in [("player", "2"), ("home", "1")] {
        for cover in ["cover", "no_cover"] {
            for playing in [true, false] {
                let mut bench = Bench::at(key);
                let (id, recording, title) = match cover {
                    "cover" => ("1", "r1", "Farol Aceso"),
                    _ => ("2", "r2", "Maré de Vidro"),
                };
                bench.event(
                    "player",
                    json!({
                        "playing": playing, "position_ms": 60_000, "at_ms": super::tests::THEN,
                        "volume": 72, "repeat": if playing { "off" } else { "all" },
                        "shuffle": !playing, "item": item(id, Some(recording), title),
                        "next": item("4", Some("r4"), "Sal"),
                    }),
                );
                bench.serve();
                let does = if playing { "playing" } else { "paused" };
                for (glyphs, theme) in [
                    ("unicode", "ishell"),
                    ("unicode", "dracula"),
                    ("nerd", "ishell"),
                    ("ascii", "ishell"),
                ] {
                    let values = json!({"theme": theme, "glyphs": glyphs, "nick": "ana"});
                    bench.event("config", json!({ "values": values }));
                    for (width, height) in [(90, 24), (120, 36), (190, 50)] {
                        let name = format!("{mode}_{cover}_{does}_{glyphs}_{theme}_{width}");
                        insta::assert_snapshot!(name, bench.snapshot(width, height));
                    }
                }
            }
        }
    }
}

/// The keys of the config that these screens have besides the font.
fn config(glyphs: &str, look: &[(&str, &str)]) -> Value {
    let mut values = json!({"theme": "ishell", "glyphs": glyphs, "nick": "ana"});
    for (key, value) in look {
        values[*key] = (*value).into();
    }
    json!({ "values": values })
}

impl Bench {
    /// With the bars of a spectrum that never changes, as many as the screen asks for.
    fn spectrum(&mut self, width: u16, height: u16) {
        self.rows(width, height);
        self.requests();
        let of_bars = |asked: &&Value| asked["params"]["viz"].is_object();
        if let Some(asked) = self.frames.iter().rfind(of_bars) {
            let count = asked["params"]["viz"]["bars"].as_u64().unwrap();
            let bars = ishell_view::viz::still(count as usize);
            self.event("viz", json!({ "bars": bars }));
        }
    }
}

/// The same with every key, as the daemon tells it of a file that has some of them.
fn whole_config(glyphs: &str) -> Value {
    let mut state = config(glyphs, &[("viz", "wave"), ("wallpaper", "mountains")]);
    let key = |section: &str, key: &str, value: &str, line: u32| {
        let mut entry = json!({"section": section, "key": key, "value": value, "used": true});
        if line > 0 {
            entry["line"] = line.into();
        }
        entry
    };
    let mut entries = vec![
        key("look", "theme", "ishell", 4),
        key("look", "viz", "wave", 5),
        key("look", "wallpaper", "mountains", 7),
        key("look", "player_wallpaper", "cava", 8),
        key("look", "player_cava", "off", 0),
        key("look", "lyrics_style", "cursor", 0),
        key("look", "font", "14", 9),
        key("look", "glyphs", "nerd", 10),
        key("playlist", "autosave", "on", 0),
        key("playlist", "autosave_interval", "30", 13),
        key("history", "history", "on", 0),
        key("profile", "nick", "ana", 16),
        key("desktop", "glyphs", glyphs, 19),
        key("desktop", "viz_fps", "30", 0),
        key("desktop", "mpris", "on", 0),
    ];
    for at in [6, 7] {
        entries[at]["used"] = false.into();
    }
    let ignored = "glyphs em [look] é ignorado; use [desktop]";
    entries[3]["warning"] = "look.player_wallpaper inválido, usando cava".into();
    entries[7]["warning"] = ignored.into();
    entries[14]["warning"] = "sem D-Bus da sessão: teclas de mídia desligadas".into();
    state["warning"] = format!("config.toml: {ignored}").into();
    state["entries"] = entries.into();
    state["path"] = "/home/ana/.config/ishell/config.toml".into();
    state
}

#[test]
fn the_config_in_every_width_and_font() {
    // The keys that open each, and the line of the last picker.
    let scenes = [
        ("config", ""),
        ("config_theme", "\n"),
        ("config_viz", "j\n"),
        ("config_lyrics", ":set lyrics_style\nj"),
        ("config_reset", "G\n"),
    ];
    for (name, keys) in scenes {
        for glyphs in ["unicode", "nerd", "ascii"] {
            let mut bench = Bench::at("c");
            bench.event("config", whole_config(glyphs));
            for key in keys.chars() {
                match key {
                    '\n' => bench.press(KeyCode::Enter),
                    'j' if bench.app.has_picker() => bench.press(KeyCode::Down),
                    key => bench.press(KeyCode::Char(key)),
                }
            }
            for (width, height) in SIZES {
                let name = format!("{name}_{glyphs}_{width}");
                if glyphs == "unicode" {
                    insta::assert_snapshot!(name, bench.snapshot(width, height));
                } else {
                    insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
                }
            }
        }
    }
}

/// As a config of Android comes in: the picture is not drawn here, and something else is.
#[test]
fn an_image_that_is_not_drawn_says_so_on_its_key() {
    for glyphs in ["unicode", "nerd", "ascii"] {
        let mut bench = Bench::at("c");
        let mut state = whole_config(glyphs);
        let mut all = Vec::new();
        for (at, key, drawn) in [
            (2, "wallpaper", "mountains"),
            (3, "player_wallpaper", "cava"),
        ] {
            let warning = format!("look.{key} image ainda não existe no desktop; usando {drawn}");
            state["values"][key] = "image".into();
            state["entries"][at]["value"] = "image".into();
            state["entries"][at]["warning"] = warning.clone().into();
            all.push(warning);
        }
        state["warning"] = format!("config.toml: {}", all.join(" · ")).into();
        bench.event("config", state);
        for (width, height) in SIZES {
            let name = format!("config_image_{glyphs}_{width}");
            if glyphs == "unicode" {
                insta::assert_snapshot!(name, bench.snapshot(width, height));
            } else {
                insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
            }
        }
    }
}

#[test]
fn a_key_is_changed_from_a_list_of_its_values() {
    let mut bench = Bench::at("c");
    bench.event("config", whole_config("unicode"));
    // The glyphs, the first of the last three keys.
    bench.keys("GGkkk");
    bench.press(KeyCode::Enter);
    assert!(bench.screen().contains(":set glyphs=unicode"));
    // Shown at once, on the whole screen, and gone with the picker.
    bench.press(KeyCode::Down);
    bench.press(KeyCode::Down);
    assert!(bench.rows(120, 36)[34].contains("git:"));
    bench.press(KeyCode::Esc);
    assert!(bench.rows(120, 36)[34].contains("⎇"));
    assert!(bench.serve().is_empty());

    bench.press(KeyCode::Enter);
    bench.press(KeyCode::Down);
    bench.press(KeyCode::Enter);
    assert_eq!(bench.command()["line"], "set glyphs=nerd");
    // What the daemon says is what stays.
    let saved = "✓ glyphs gravado em config.toml:19 · u desfaz";
    bench.event("echo", json!({"text": saved, "level": "ok"}));
    assert_eq!(bench.echo(), saved);
    bench.keys("u");
    assert_eq!(bench.command()["line"], "undo");

    // A text is typed.
    bench.keys("k");
    bench.press(KeyCode::Enter);
    assert_eq!(bench.echo(), ":set nick=ana");
    bench.press(KeyCode::Esc);
    // A key of Android says so.
    bench.keys("ggjjjjjj");
    bench.press(KeyCode::Enter);
    assert_eq!(bench.echo(), "font: só no Android");
    assert!(bench.serve().is_empty());
}

#[test]
fn what_can_not_be_taken_back_is_asked_first() {
    for (line, does) in [("history clear", "apagar"), ("set all&", "restaurar")] {
        let mut bench = Bench::at("1");
        bench.run(line);
        // The first does nothing.
        bench.press(KeyCode::Enter);
        assert!(bench.serve().is_empty());
        bench.run(line);
        assert!(bench.screen().contains("não são apagados"));
        bench.press(KeyCode::Down);
        assert!(bench.screen().contains(does));
        bench.press(KeyCode::Enter);
        let command = bench.command();
        assert_eq!(
            (&command["name"], &command["confirm"]),
            (&line.into(), &true.into())
        );
    }
    // And the last rows of the config are the same.
    let mut bench = Bench::at("1");
    bench.run("about");
    assert!(bench.screen().contains("GPL-3.0-or-later"));
    bench.press(KeyCode::Enter);
    assert!(
        bench
            .screen()
            .contains("playlists, histórico e biblioteca não são apagados")
    );
}

fn preview() -> Value {
    let key = |key: &str, from: &str, to: &str| json!({"key": key, "from": from, "to": to});
    json!({
        "path": "/home/ana/ishell-2026-12-25.zip", "app": "1.0.0",
        "current": {"playlists": 2, "commits": 9, "queue": 12, "plays": 140},
        "file": {"playlists": 7, "commits": 41, "queue": 30, "plays": 2210},
        "config": [
            key("theme", "ishell", "gruvbox"), key("viz", "wave", "off"),
            key("wallpaper", "none", "image"), key("autosave", "on", "off"),
            key("nick", "ana", "teste"),
        ],
        "folders": ["/home/ana/music", "/mnt/disco/music"],
    })
}

/// The picker of the import, with what the daemon says of the file.
fn asked_to_import(glyphs: &str) -> Bench {
    let mut bench = Bench::at("c");
    bench.event("config", whole_config(glyphs));
    bench.requests();
    bench.run("import ~/ishell-2026-12-25.zip");
    let request = bench.requests().remove(0);
    assert_eq!(request["method"], "import/preview");
    assert_eq!(request["params"]["path"], "~/ishell-2026-12-25.zip");
    bench.answer(&request, &preview());
    bench
}

#[test]
fn the_confirmation_of_the_import_in_every_width_and_font() {
    for glyphs in ["unicode", "nerd", "ascii"] {
        let mut bench = asked_to_import(glyphs);
        bench.press(KeyCode::Down);
        for (width, height) in SIZES {
            let name = format!("import_{glyphs}_{width}");
            if glyphs == "unicode" {
                insta::assert_snapshot!(name, bench.snapshot(width, height));
            } else {
                insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
            }
        }
    }
}

#[test]
fn an_import_says_what_is_lost_and_waits() {
    let mut bench = asked_to_import("unicode");
    let screen = bench.screen();
    assert!(screen.contains("substitui a library, o histórico e as playlists atuais"));
    // Enter alone does nothing: the first is to cancel.
    bench.press(KeyCode::Enter);
    assert!(!bench.app.has_picker());
    assert!(bench.serve().is_empty());

    let mut bench = asked_to_import("unicode");
    bench.press(KeyCode::Down);
    bench.press(KeyCode::Enter);
    let command = bench.command();
    let args = json!({"path": "~/ishell-2026-12-25.zip"});
    assert_eq!(
        command,
        json!({"name": "import", "args": args, "confirm": true})
    );

    // With the `!`, it was confirmed already.
    let mut bench = Bench::at("c");
    bench.run("import! ~/x.zip");
    let command = bench.command();
    assert_eq!(command, json!({"line": "import! ~/x.zip", "confirm": true}));

    // What the daemon refuses is said, with no picker.
    bench.run("import ~/x.zip");
    let request = bench.requests().remove(0);
    bench.refuse(&request, "não é um arquivo do :export");
    assert_eq!(bench.echo(), "não é um arquivo do :export");
    assert!(!bench.app.has_picker());

    // The export needs nothing, and the import asks for the path.
    bench.run("export");
    assert_eq!(bench.command()["line"], "export");
    bench.run("import");
    assert_eq!(bench.echo(), ":import");
}

const SIZES: [(u16, u16); 3] = [(90, 24), (120, 36), (190, 50)];

#[test]
fn the_visualizer_in_every_width_and_font() {
    type Scene = (
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str)],
    );
    let scenes: [Scene; 9] = [
        ("viz_home", "1", &[]),
        ("viz_home_blocks", "1", &[("viz", "blocks")]),
        ("viz_home_mirror", "1", &[("viz", "mirror")]),
        ("viz_home_wave", "1", &[("viz", "wave")]),
        ("viz_home_off", "1", &[("viz", "off")]),
        ("viz_player", "2", &[("player_wallpaper", "cava")]),
        ("wallpaper_cava", "3", &[("wallpaper", "cava")]),
        ("wallpaper_mountains", "3", &[("wallpaper", "mountains")]),
        (
            "wallpaper_player_cava",
            "2",
            &[("player_wallpaper", "mountains"), ("player_cava", "on")],
        ),
    ];
    for (name, mode, look) in scenes {
        for glyphs in ["unicode", "nerd", "ascii"] {
            for (width, height) in SIZES {
                let mut bench = Bench::at(mode);
                bench.event("config", config(glyphs, look));
                bench.spectrum(width, height);
                let name = format!("{name}_{glyphs}_{width}");
                // The colors don't depend on the font.
                if glyphs == "unicode" {
                    insta::assert_snapshot!(name, bench.snapshot(width, height));
                } else {
                    insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
                }
                if glyphs == "ascii" {
                    let symbols = bench.rows(width, height).concat();
                    let symbols = symbols.replace(['·', '…'], "");
                    let symbols = symbols.replace(char::is_alphabetic, "");
                    assert!(symbols.is_ascii(), "{symbols}");
                }
            }
        }
    }
}

/// Paused, the last frame has nothing in it: in the home the bars are at rest.
#[test]
fn with_no_sound_the_bars_are_at_rest_or_a_dotted_line() {
    for (name, mode) in [("viz_home_paused", "1"), ("viz_player_paused", "2")] {
        let mut bench = Bench::at(mode);
        bench.event("config", config("unicode", &[("player_wallpaper", "cava")]));
        bench.spectrum(120, 36);
        bench.event("viz", json!({"bars": vec![0; 27]}));
        insta::assert_snapshot!(name, bench.snapshot(120, 36));
    }
}

/// Whatever the wallpaper, what is read is the same.
#[test]
fn a_wallpaper_is_only_seen_where_nothing_is() {
    for mode in ["1", "2", "3", "4"] {
        let rows = |look: &[(&str, &str)]| {
            let mut bench = Bench::at(mode);
            bench.event("config", config("unicode", look));
            bench.spectrum(120, 36);
            bench.rows(120, 36)
        };
        let plain = rows(&[]);
        let behind = "▁▂▃▄▅▆▇█·";
        for wallpaper in ["cava", "mountains", "none", "image"] {
            let look = [("wallpaper", wallpaper), ("player_wallpaper", wallpaper)];
            let mut seen = false;
            for (row, with) in plain.iter().zip(rows(&look)) {
                let count = row.chars().count();
                assert_eq!(count, with.chars().count(), "{with}");
                for (one, other) in row.chars().zip(with.chars()) {
                    let is_behind = one != other;
                    seen |= is_behind;
                    assert!(!is_behind || one == ' ' && behind.contains(other), "{with}");
                }
            }
            let drawn = ["cava", "mountains", "image"].contains(&wallpaper);
            assert_eq!(seen, drawn, "{mode} {wallpaper}");
        }
    }
}

#[test]
fn the_frames_are_only_followed_while_they_are_seen() {
    let mut bench = Bench::at("1");
    let asked = |bench: &mut Bench, width: u16| {
        bench.rows(width, 36);
        assert!(bench.serve().is_empty());
        let frames = std::mem::take(&mut bench.frames);
        let of_bars = |request: &&Value| request["params"]["topics"] == json!(["viz"]);
        let what = |request: &Value| {
            let bars = request["params"]["viz"]["bars"].clone();
            (request["method"].as_str().unwrap().to_owned(), bars)
        };
        frames.iter().filter(of_bars).map(what).collect::<Vec<_>>()
    };
    let subscribe = |bars: u32| vec![("subscribe".to_owned(), json!(bars))];
    let nothing: Vec<(String, Value)> = Vec::new();
    let unsubscribe = vec![("unsubscribe".to_owned(), Value::Null)];
    // Asked for already, when the mode was served.
    bench.frames.clear();
    assert_eq!(asked(&mut bench, 120), subscribe(13));
    assert_eq!(asked(&mut bench, 120), nothing);
    assert_eq!(asked(&mut bench, 190), subscribe(23));
    // The library has no bars, and what still comes is for nobody.
    bench.keys("4");
    assert_eq!(asked(&mut bench, 190), unsubscribe);
    bench.event("viz", json!({"bars": [1000, 1000]}));
    bench.event("config", config("unicode", &[("wallpaper", "cava")]));
    assert_eq!(asked(&mut bench, 190), subscribe(95));
    assert!(!bench.rows(190, 36).concat().contains('█'));
    // With the visualizer off, the mountains take the place of the bars.
    let off = [("wallpaper", "cava"), ("viz", "off")];
    bench.event("config", config("unicode", &off));
    assert_eq!(asked(&mut bench, 190), unsubscribe);
    // Another daemon doesn't know of it.
    bench.event("config", config("unicode", &[("wallpaper", "cava")]));
    assert_eq!(asked(&mut bench, 190), subscribe(95));
    bench.app.lost();
    assert_eq!(asked(&mut bench, 190), nothing);
    bench.connect();
    bench.serve();
    bench.frames.clear();
    bench.event("config", config("unicode", &[("wallpaper", "cava")]));
    assert_eq!(asked(&mut bench, 190), subscribe(95));
}

impl Bench {
    /// What the daemon says of itself in half a minute.
    fn measured(&mut self) {
        for cpu in [12, 15, 31, 28, 19, 22, 31] {
            let output = json!({
                "route": ["ishelld", "alsa", "pipewire"],
                "latency_ms": 82, "buffer_ms": 1_300, "target_ms": 2_000,
            });
            self.event("monitor", json!({"cpu": cpu, "output": output}));
        }
    }

    /// Half a minute of a wave that never changes, and a daemon with some work.
    fn monitored(&mut self) {
        // The first screen asks for the frames.
        self.rows(90, 24);
        self.serve();
        for at in 0..260_u32 {
            let turn = f64::from(at);
            let swell = 0.35 + 0.25 * (turn / 23.0).sin() + 0.2 * (turn * 1.9).sin().abs();
            let peak = (swell * 1000.0) as u32;
            let channel = |rms: u32| json!({"rms": rms, "peak": peak});
            let channels = [channel(peak / 2), channel(peak / 3)];
            self.event("levels", json!({ "channels": channels }));
        }
        self.measured();
        let job = |number: u32, kind: &str, state: &str, percent: Option<u32>| {
            let mut job = json!({"number": number, "kind": kind, "state": state});
            job["killable"] = (state != "done").into();
            if let Some(percent) = percent {
                job["percent"] = percent.into();
            }
            job
        };
        let jobs = json!({
            "jobs": [
                job(12, "audio hash", "wait", None),
                job(11, "scan", "run", Some(64)),
            ],
            "done": [
                job(9, "export", "done", Some(100)),
                job(7, "backup", "done", Some(100)),
            ],
        });
        self.event("jobs", jobs);
    }
}

#[test]
fn the_monitor_in_every_width_and_font() {
    for glyphs in ["unicode", "nerd", "ascii"] {
        for (width, height) in [(60, 40), (90, 24), (120, 36), (190, 50)] {
            let mut bench = Bench::at("7");
            bench.glyphs(glyphs);
            bench.monitored();
            let name = format!("monitor_{glyphs}_{width}");
            if glyphs == "unicode" {
                insta::assert_snapshot!(name, bench.snapshot(width, height));
            } else {
                insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
            }
        }
    }
    let mut bench = Bench::at("7");
    insta::assert_snapshot!("monitor_nothing_yet", bench.snapshot(90, 24));
}

#[test]
fn the_monitor_is_only_followed_while_it_is_seen() {
    let mut bench = Bench::at("7");
    let asked = |bench: &mut Bench| {
        bench.rows(120, 36);
        assert!(bench.serve().is_empty());
        let frames = std::mem::take(&mut bench.frames);
        let of_bars = |request: &&Value| request["params"]["topics"] != json!(["viz"]);
        let what = |request: &Value| {
            let topics = request["params"]["topics"].to_string();
            format!("{} {topics}", request["method"].as_str().unwrap())
        };
        frames.iter().filter(of_bars).map(what).collect::<Vec<_>>()
    };
    assert_eq!(asked(&mut bench), [r#"subscribe ["levels","monitor"]"#]);
    assert!(asked(&mut bench).is_empty());
    bench.monitored();
    bench.frames.clear();
    // The home has some of it.
    bench.keys("1");
    assert_eq!(asked(&mut bench), [r#"unsubscribe ["levels"]"#]);
    assert!(bench.screen().contains("buf    ■■■■■"));
    bench.keys("4");
    assert_eq!(asked(&mut bench), [r#"unsubscribe ["monitor"]"#]);
    bench.keys("1");
    assert_eq!(asked(&mut bench), [r#"subscribe ["monitor"]"#]);
    bench.keys("4");
    asked(&mut bench);
    // By its name, it says what the daemon is doing.
    bench.run("monitor");
    assert_eq!(bench.echo(), ": jobs · 1 run · 1 wait · 2 done");
    assert_eq!(asked(&mut bench), [r#"subscribe ["levels","monitor"]"#]);
    // And another daemon has another monitor.
    bench.app.lost();
    let rows = bench.rows(120, 36).concat();
    assert!(!rows.contains("audio hash") && !rows.contains("pipewire"));
}

#[test]
fn what_is_wrong_with_the_config_is_said_on_opening() {
    let warning = "config.toml: glyphs em [look] é ignorado; use [desktop]";
    let opened = |keymap: Option<&str>| {
        let mut bench = Bench::new();
        if let Some(problem) = keymap {
            bench.app.warn(problem);
        }
        bench.connect();
        for request in bench.requests() {
            if request["method"] == "state/get" {
                let config = json!({
                    "rev": 1, "values": {"theme": "nord"}, "warning": warning,
                });
                // The daemon has said other things since it read the file.
                let echo = json!({"rev": 9, "text": ": next", "level": "info"});
                bench.answer(&request, &json!({"config": config, "echo": echo}));
            }
        }
        bench
    };
    let mut bench = opened(None);
    assert_eq!(bench.echo(), warning);
    assert!(bench.rows(90, 24).concat().contains(warning));
    // The rest of the file counts.
    assert_eq!(bench.app.theme().name, "nord");
    // It is not in the way of what comes next.
    bench.keys("2");
    assert_eq!(bench.echo(), ":");
    let problem = "keymap.toml: visual desconhecido";
    let both = format!("{problem} · {warning}");
    assert_eq!(opened(Some(problem)).echo(), both);
}

#[test]
fn the_visualizer_is_chosen_from_a_list() {
    for (line, key, value) in [
        ("viz", "viz", "blocks"),
        ("set viz", "viz", "blocks"),
        ("set wallpaper", "wallpaper", "mountains"),
        ("set player_wallpaper", "player_wallpaper", "mountains"),
    ] {
        let mut bench = Bench::at("1");
        let first = [("viz", "bars"), ("wallpaper", "cava")];
        let look = [&first[..], &[("player_wallpaper", "cava")]].concat();
        bench.event("config", config("unicode", &look));
        bench.run(line);
        bench.press(KeyCode::Down);
        bench.press(KeyCode::Enter);
        let command = bench.command();
        assert_eq!(command["line"], format!("set {key}={value}"));
    }
}

/// The modes that show the current track, in what the screens of above don't have: the last track,
/// whose title starts with the artist, a queue longer than the screen, and a screen with few rows.
#[test]
fn the_current_track_in_every_queue_and_height() {
    type Scene = (&'static str, fn(&mut Bench), [(u16, u16); 3]);
    let last = |bench: &mut Bench| {
        let title = "Vela Norte - Quando o Vento Vira no Fim da Tarde";
        let player = json!({
            "playing": true, "position_ms": 0, "at_ms": super::tests::THEN, "volume": 72,
            "repeat": "off", "shuffle": false, "item": item("4", Some("r4"), title),
        });
        bench.event("player", player);
    };
    let long = |bench: &mut Bench| {
        bench.event("queue", long_queue());
        let player = json!({
            "playing": true, "position_ms": 60_000, "at_ms": super::tests::THEN, "volume": 72,
            "repeat": "off", "shuffle": false, "item": item("3", Some("r1"), "Farol Aceso"),
            "next": item("4", Some("q4"), "Maré Baixa"),
        });
        bench.event("player", player);
    };
    let scenes: [Scene; 4] = [
        ("end", last, SIZES),
        ("long_queue", long, SIZES),
        ("short", long, [(90, 16), (120, 20), (190, 24)]),
        ("tall", long, [(90, 50), (120, 60), (190, 70)]),
    ];
    for (mode, key) in [("home", "1"), ("player", "2")] {
        for (name, change, sizes) in scenes {
            for glyphs in ["unicode", "nerd", "ascii"] {
                for (width, height) in sizes {
                    let mut bench = Bench::at(key);
                    bench.event("config", config(glyphs, &[("player_wallpaper", "cava")]));
                    change(&mut bench);
                    bench.event("lyrics", home_lyrics());
                    bench.serve();
                    bench.spectrum(width, height);
                    bench.measured();
                    let name = format!("{mode}_{name}_{glyphs}_{width}");
                    if glyphs == "unicode" {
                        insta::assert_snapshot!(name, bench.snapshot(width, height));
                    } else {
                        insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
                    }
                }
            }
        }
    }
}

/// The home has the largest of the two logos that fits whole, or none.
#[test]
fn the_logo_of_each_size() {
    let logo = |width, height| {
        let mut bench = Bench::at("1");
        bench.event("lyrics", home_lyrics());
        bench.serve();
        let rows = bench.rows(width, height).concat();
        // A row that only one of them has.
        match (
            rows.contains("llllll......llllllll'"),
            rows.contains("cllll..::..llllll"),
        ) {
            (true, false) => "large",
            (false, true) => "small",
            (false, false) => "",
            both => panic!("{both:?}"),
        }
    };
    // As documented in docs/interface.md.
    let sizes = [
        (71, 52, ""),
        (72, 51, ""),
        (72, 52, "small"),
        (80, 60, ""),
        (120, 36, ""),
        (157, 50, ""),
        (158, 30, ""),
        (158, 31, "small"),
        (174, 50, "small"),
        (175, 36, "small"),
        (175, 37, "large"),
        (190, 50, "large"),
    ];
    for (width, height, expected) in sizes {
        assert_eq!(logo(width, height), expected, "{width}x{height}");
    }
}

/// The small logo, beside the track and in the single column.
#[test]
fn the_small_logo() {
    for glyphs in ["unicode", "nerd", "ascii"] {
        for (width, height) in [(78, 60), (160, 40), (190, 36)] {
            let mut bench = Bench::at("1");
            bench.event("config", config(glyphs, &[]));
            bench.event("lyrics", home_lyrics());
            bench.serve();
            bench.spectrum(width, height);
            bench.measured();
            let name = format!("home_small_logo_{glyphs}_{width}");
            if glyphs == "unicode" {
                insta::assert_snapshot!(name, bench.snapshot(width, height));
            } else {
                insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
            }
        }
    }
}

/// A cover that is narrower than its name is in the middle of a pane that has it whole.
#[test]
fn the_low_cover_of_the_player() {
    for glyphs in ["unicode", "nerd", "ascii"] {
        for (width, height) in [(90, 25), (120, 27), (190, 28)] {
            let mut bench = Bench::at("2");
            bench.event("config", config(glyphs, &[("player_wallpaper", "cava")]));
            bench.serve();
            bench.spectrum(width, height);
            let name = format!("player_low_cover_{glyphs}_{width}");
            if glyphs == "unicode" {
                insta::assert_snapshot!(name, bench.snapshot(width, height));
            } else {
                insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
            }
        }
    }
}

/// The bars and the mountains are beside the column of the player, and never between its parts.
#[test]
fn nothing_is_behind_the_column_of_the_player() {
    let looks: [&[(&str, &str)]; 2] = [
        &[("player_wallpaper", "cava")],
        &[("player_wallpaper", "mountains"), ("player_cava", "on")],
    ];
    for look in looks {
        for (width, height) in SIZES.into_iter().chain([(190, 24), (190, 80), (60, 40)]) {
            let mut bench = Bench::at("2");
            bench.event("config", config("unicode", look));
            bench.serve();
            bench.spectrum(width, height);
            let behind = bench.buffer(width, height, Depth::TrueColor);
            bench.event("config", config("unicode", &[("player_wallpaper", "none")]));
            let alone = bench.buffer(width, height, Depth::TrueColor);
            let columns = 64.min(width - 4);
            let left = (width - columns) / 2;
            let mut beside = 0;
            // Without the tabs and the modeline.
            for y in 2..height - 3 {
                for x in 0..width {
                    let is_same = behind[(x, y)] == alone[(x, y)];
                    if (left..left + columns).contains(&x) {
                        assert!(is_same, "{x},{y} of {width}x{height}");
                    } else if !is_same {
                        beside += 1;
                    }
                }
            }
            assert!(beside > 0, "{width}x{height}");
        }
    }
}

/// Where the cover is drawn as a picture is where it is made of characters.
#[test]
fn the_picture_goes_over_the_cover() {
    for mode in ["1", "2"] {
        for (width, height) in SIZES
            .into_iter()
            .chain([(190, 24), (60, 40), (90, 25), (121, 27)])
        {
            let mut bench = Bench::at(mode);
            bench.app.has_pictures = true;
            bench.app.cell = 15.0 / 9.0;
            bench.event("library", json!({"tracks": 5}));
            let asked = bench.serve();
            assert!(asked.is_empty(), "{asked:?}");
            let screen = bench.app.screen(width, height, super::tests::NOW);
            let area = screen.cover;
            let rows = bench.rows(width, height);
            let is_cover = |x: usize, y: usize| rows[y].chars().nth(x) == Some('▀');
            let cells = rows.concat().matches('▀').count();
            assert_eq!(
                cells,
                area.map_or(0, |area| area.width * area.height),
                "{rows:#?}"
            );
            if let Some(area) = area {
                let (right, bottom) = (area.x + area.width - 1, area.y + area.height - 1);
                assert!(is_cover(area.x, area.y) && is_cover(right, bottom));
            }
            // The same cover is not another one because the library changed.
            let number = bench.app.large_cover().unwrap().0;
            bench.event("library", json!({"tracks": 6}));
            bench.serve();
            assert_eq!(bench.app.large_cover().unwrap().0, number);
            // Something is over it.
            bench.keys("?");
            let screen = bench.app.screen(width, height, super::tests::NOW);
            assert!(screen.over.is_empty() || screen.cover.is_none());
        }
    }
}

#[test]
fn a_late_answer_is_not_of_the_current_track() {
    let mut bench = Bench::at("2");
    let next = |recording: &str| {
        json!({
            "playing": true, "position_ms": 0, "at_ms": super::tests::THEN, "volume": 72,
            "repeat": "off", "shuffle": false, "item": item("2", Some(recording), "Sal"),
        })
    };
    bench.event("player", next("r4"));
    let late = bench.requests();
    assert_eq!(late.len(), 3);
    bench.event("player", next("r1"));
    bench.serve();
    let before = bench.snapshot(120, 36);
    for request in late {
        let method = request["method"].as_str().unwrap();
        let result = answer(method, &request["params"]).unwrap();
        bench.answer(&request, &result);
    }
    assert_eq!(bench.snapshot(120, 36), before);
    // Nothing else is asked while the track is the same.
    bench.event("player", next("r1"));
    let asked = bench.requests();
    assert!(
        asked.iter().all(|r| r["method"] == "state/get"),
        "{asked:?}"
    );
}

#[test]
fn the_other_lists_of_the_playlist() {
    let mut bench = Bench::at("3");
    bench.press(KeyCode::Tab);
    bench.keys("j");
    bench.serve();
    insta::assert_snapshot!("playlist_diff_120", bench.snapshot(120, 36));
    bench.keys("t");
    assert_eq!(bench.echo(), "adicionar a…: nada selecionado");
    bench.press(KeyCode::Enter);
    let expected = json!({"name": "co", "args": {"target": "viagem", "force": false}});
    assert_eq!(bench.command(), expected);
    bench.press(KeyCode::Tab);
    bench.keys("G");
    bench.press(KeyCode::Enter);
    assert_eq!(bench.command()["args"]["target"], "77d01");
}

#[test]
fn the_keys_of_the_queue_say_which_item() {
    let mut bench = Bench::at("3");
    bench.keys("j");
    let rev = bench.rev - 2;
    for (key, name) in [("J", "mv"), ("K", "mv"), ("d", "rm")] {
        bench.keys(key);
        let command = bench.command();
        assert_eq!(command["name"], name);
        assert_eq!(command["args"]["item_id"], "2");
        assert_eq!(command["args"]["rev"], rev);
    }
    bench.press(KeyCode::Enter);
    let expected = json!({"name": "play", "args": {"item": {"item_id": "2", "rev": rev}}});
    assert_eq!(bench.command(), expected);
    bench.keys("w");
    assert_eq!(bench.command(), json!({"line": "w"}));
    // Moved by another interface, it is still the selected one.
    let items = [
        item("2", Some("r2"), "Maré de Vidro"),
        item("1", Some("r1"), "Farol Aceso"),
    ];
    bench.event("queue", json!({ "items": items }));
    bench.keys("d");
    assert_eq!(bench.command()["args"]["item_id"], "2");
}

#[test]
fn the_library_adds_and_plays() {
    let mut bench = Bench::at_tracks();
    bench.keys("ja");
    let add = |ids: &[&str]| json!({"name": "queue add", "args": {"recording_ids": ids}});
    assert_eq!(bench.command(), add(&["r2"]));
    bench.press(KeyCode::Enter);
    let play = bench.command();
    assert_eq!(play["name"], "library play");
    assert_eq!(play["args"]["start"], 1);
    assert_eq!(play["args"]["recording_ids"].as_array().unwrap().len(), 4);
    // An album has all of its tracks.
    bench.press(KeyCode::Backspace);
    bench.keys("a");
    assert_eq!(bench.command(), add(&["r1", "r2", "r3", "r4"]));
    bench.run("add-to viagem");
    let command = bench.command();
    assert_eq!(command["name"], "add-to");
    assert_eq!(command["args"]["target"], "viagem");
}

#[test]
fn a_playlist_is_chosen_from_a_list() {
    let mut bench = Bench::at_tracks();
    bench.keys("t");
    bench.serve();
    insta::assert_snapshot!("add_to_90", bench.rows(90, 24).join("\n"));
    bench.keys("viag");
    bench.press(KeyCode::Enter);
    let expected = json!({
        "name": "add-to", "args": {"target": "viagem", "recording_ids": ["r1"]},
    });
    assert_eq!(bench.command(), expected);
    // A new one is the queue with the track in it.
    bench.keys("t");
    bench.serve();
    bench.press(KeyCode::End);
    bench.press(KeyCode::Enter);
    bench.keys("noite");
    bench.press(KeyCode::Enter);
    let commands = bench.serve();
    assert_eq!(commands[0]["params"]["name"], "queue add");
    assert_eq!(commands[1]["params"], json!({"line": "branch noite"}));
}

/// Both of what `enter` does that puts something in the place of the queue: a track of the
/// library and a playlist. Answers with the call, already refused.
fn refused(library: bool, reason: &str) -> (Bench, Value) {
    let mut bench = if library {
        Bench::at_tracks()
    } else {
        let mut bench = Bench::at("3");
        bench.press(KeyCode::Tab);
        bench.keys("j");
        bench
    };
    bench.press(KeyCode::Enter);
    let request = bench.serve().remove(0);
    assert_eq!(request["params"]["args"]["force"], false);
    assert_eq!(request["params"]["confirm"], Value::Null);
    bench.refuse(&request, reason);
    // Nothing else is sent until something is chosen.
    assert!(bench.serve().is_empty());
    // The picker says why, and only it.
    assert_eq!(bench.screen().matches("E37").count(), 1);
    assert!(!bench.echo().contains("E37"));
    (bench, request["params"].clone())
}

const DIRTY: &str = "E37: No write since last change (add ! to override)";
const LOOSE: &str = "E37: fila não salva · :branch <nome> ou !";

#[test]
fn what_was_not_saved_can_be_saved_first() {
    for library in [true, false] {
        let (mut bench, call) = refused(library, DIRTY);
        assert!(bench.screen().contains("= :w"));
        bench.press(KeyCode::Enter);
        assert_eq!(bench.echo(), ": w");
        let write = bench.serve();
        assert_eq!(write.len(), 1);
        assert_eq!(write[0]["params"], json!({"line": "w"}));
        // The same call, that still loses nothing: it is not forced.
        let echo = json!({"echo": {"text": ": w", "level": "info"}});
        bench.answer(&write[0], &echo);
        assert_eq!(bench.command(), call);
    }
    // What could not be saved is not lost.
    let (mut bench, _) = refused(true, DIRTY);
    bench.press(KeyCode::Enter);
    let write = bench.serve().remove(0);
    bench.refuse(&write, "erro de banco de dados: cheio");
    assert!(bench.serve().is_empty());
    assert_eq!(bench.echo(), "erro de banco de dados: cheio");
}

#[test]
fn what_was_not_saved_is_only_discarded_when_chosen() {
    for (library, command) in [(true, ":library play!"), (false, ":co! viagem")] {
        let (mut bench, mut call) = refused(library, DIRTY);
        bench.press(KeyCode::Down);
        assert!(bench.screen().contains(&format!("= {command}")));
        bench.press(KeyCode::Enter);
        assert_eq!(bench.echo(), command.replacen(':', ": ", 1));
        call["args"]["force"] = true.into();
        call["confirm"] = true.into();
        assert_eq!(bench.command(), call);
    }
}

#[test]
fn cancelling_leaves_the_queue_as_it_was() {
    for library in [true, false] {
        for keys in [&[KeyCode::Esc][..], &[KeyCode::End, KeyCode::Enter]] {
            let (mut bench, _) = refused(library, DIRTY);
            for key in keys {
                bench.press(*key);
            }
            assert!(!bench.screen().contains("descartar"));
            assert!(bench.serve().is_empty());
            assert_eq!(bench.echo(), DIRTY);
        }
    }
}

#[test]
fn a_loose_queue_is_saved_in_a_new_playlist_first() {
    let (mut bench, call) = refused(true, LOOSE);
    assert!(bench.screen().contains("= :branch <nome>"));
    bench.press(KeyCode::Enter);
    bench.keys("noite");
    bench.press(KeyCode::Enter);
    let branch = bench.serve();
    assert_eq!(branch.len(), 1);
    assert_eq!(branch[0]["params"], json!({"line": "branch noite"}));
    let echo = json!({"echo": {"text": ": branch noite", "level": "info"}});
    bench.answer(&branch[0], &echo);
    assert_eq!(bench.command(), call);
    // Without a name, nothing goes on, not even with a later branch.
    let (mut bench, _) = refused(true, LOOSE);
    bench.press(KeyCode::Enter);
    bench.press(KeyCode::Esc);
    assert_eq!(bench.echo(), LOOSE);
    bench.run("branch noite");
    let branch = bench.serve().remove(0);
    bench.answer(&branch, &echo);
    assert!(bench.serve().is_empty());
}

#[test]
fn the_picker_of_what_was_not_saved() {
    let (mut bench, _) = refused(true, DIRTY);
    insta::assert_snapshot!("unsaved_90", bench.rows(90, 24).join("\n"));
}

#[test]
fn a_missing_track_is_relinked() {
    let mut bench = Bench::at("3");
    // The one that is gone goes straight to what it may be.
    bench.keys("jj");
    bench.press(KeyCode::Enter);
    bench.serve();
    assert!(bench.screen().contains("estava em ~/music/antigas"));
    bench.press(KeyCode::Esc);
    bench.serve();
    let screen = bench.screen();
    assert!(screen.contains("faixas sumidas") && screen.contains("na fila · 2 playlists"));
    bench.press(KeyCode::Enter);
    bench.serve();
    bench.press(KeyCode::Down);
    bench.press(KeyCode::Enter);
    let request = bench.serve().remove(0);
    let args = json!({"identity_id": "gone-3", "recording_id": "r9"});
    assert_eq!(request["params"]["args"], args);
    let echo = json!({"echo": {"text": ": relink Último Barco", "level": "ok"}});
    bench.answer(&request, &echo);
    // And then what is left.
    let request = bench.requests().remove(0);
    assert_eq!(request["method"], "library/missing");
    bench.answer(&request, &json!({"total": 0, "items": []}));
    assert_eq!(bench.echo(), ": relink Último Barco");
    assert!(!bench.screen().contains("faixas sumidas"));
    bench.run("relink");
    let request = bench.requests().remove(0);
    bench.answer(&request, &json!({"total": 0, "items": []}));
    assert_eq!(bench.echo(), ": relink · nenhuma faixa sumida");
}

#[test]
fn a_picker_closes_without_a_daemon() {
    let mut bench = Bench::at("3");
    bench.keys("jj");
    bench.press(KeyCode::Enter);
    bench.serve();
    assert!(bench.screen().contains("estava em"));
    bench.app.lost();
    bench.press(KeyCode::Esc);
    assert!(!bench.screen().contains("estava em"));
}

#[test]
fn an_artist_with_no_album_goes_straight_to_the_tracks() {
    let mut bench = Bench::at("4");
    bench.keys("jj");
    insta::assert_snapshot!("artists_120", bench.snapshot(120, 36));
    bench.press(KeyCode::Enter);
    let asked = bench.requests();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["method"], "library/tracks");
    assert_eq!(asked[0]["params"]["artist"], "Maré Alta");
    assert_eq!(asked[0]["params"]["album"], Value::Null);
    let result = answer("library/tracks", &Value::Null).unwrap();
    bench.answer(&asked[0], &result);
    bench.serve();
    // `r1` was played, and this one never.
    bench.keys("j");
    bench.serve();
    insta::assert_snapshot!("no_albums_120", bench.snapshot(120, 36));
    // A change in the library doesn't ask for the level that is not there.
    bench.event("library", json!({"tracks": 1205}));
    let folders = bench.requests();
    let folders = folders.iter().find(|r| r["method"] == "library/folders");
    bench.answer(
        folders.unwrap(),
        &answer("library/folders", &Value::Null).unwrap(),
    );
    let asked = bench.requests();
    assert!(asked.iter().all(|r| r["method"] != "library/albums"));
    assert!(asked.iter().any(|r| r["method"] == "library/tracks"));
    bench.keys("h");
    assert!(bench.screen().contains("14 faixas"));
}

#[test]
fn the_tracks_have_the_room_they_need() {
    let mut bench = Bench::at("4");
    bench.keys("jj");
    bench.press(KeyCode::Enter);
    let asked = bench.requests();
    let long = "Maré Alta - Quando o Vento Vira no Fim da Tarde (ao vivo)";
    let tracks = [track("r2", "Sal", 97_000), track("r5", long, 251_000)];
    bench.answer(&asked[0], &json!({"total": 2, "items": tracks}));
    bench.keys("j");
    bench.serve();
    for (width, height) in [(90, 24), (120, 36), (190, 50)] {
        let name = format!("tracks_{width}");
        insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
    }
}

#[test]
fn the_search_has_the_room_it_needs() {
    let mut bench = Bench::at("4");
    bench.keys("/vela");
    bench.serve();
    bench.press(KeyCode::Enter);
    bench.press(KeyCode::Tab);
    bench.serve();
    for (width, height) in [(90, 24), (120, 36), (190, 50)] {
        let name = format!("search_{width}");
        insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
    }
}

#[test]
fn the_search_does_not_repeat_the_open_list() {
    let mut bench = Bench::at_tracks();
    bench.keys("/vela");
    bench.serve();
    // `r2` is in both, and `r5` only in the search.
    for (width, height) in [(90, 24), (120, 36), (190, 50)] {
        let name = format!("search_in_tracks_{width}");
        insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
    }
    // Here it finds only `r2`.
    bench.press(KeyCode::Esc);
    bench.keys("/m");
    let asked = bench.requests();
    let found = json!({"total": 1, "items": [track("r2", "Maré de Vidro", 215_000)]});
    for request in &asked {
        let method = request["method"].as_str().unwrap();
        if method == "library/search" {
            bench.answer(request, &found);
        } else if let Some(result) = answer(method, &request["params"]) {
            bench.answer(request, &result);
        }
    }
    bench.serve();
    for (width, height) in [(90, 24), (120, 36)] {
        let name = format!("search_nothing_else_{width}");
        insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
    }
}

#[test]
fn the_filter_is_typed_over_the_echo() {
    let mut bench = Bench::at("4");
    bench.keys("/vela");
    bench.serve();
    let screen = bench.screen();
    assert!(!screen.contains("Bruma Lenta") && screen.contains("search"));
    // The letters are text, and the arrows go through the list.
    assert!(bench.rows(120, 36).pop().unwrap().starts_with(" /vela"));
    bench.press(KeyCode::Enter);
    bench.press(KeyCode::Tab);
    bench.keys("a");
    assert_eq!(bench.command()["args"]["recording_ids"], json!(["r2"]));
    bench.press(KeyCode::Esc);
    assert!(bench.screen().contains("Bruma Lenta"));
}

#[test]
fn what_others_do_is_seen() {
    let mut bench = Bench::at("3");
    let items = [item("7", Some("r3"), "Ponte Baixa")];
    bench.event("queue", json!({ "items": items }));
    assert!(bench.screen().contains("Ponte Baixa"));
    // The lists are asked for when something says that they changed, and only then.
    let methods = |bench: &mut Bench| {
        let requests = bench.requests();
        let methods = requests
            .iter()
            .map(|r| r["method"].as_str().unwrap().to_owned());
        // The revisions of the bench skip.
        let methods = methods.filter(|method| method != "state/get");
        methods.collect::<Vec<_>>()
    };
    assert_eq!(methods(&mut bench), [""; 0]);
    bench.event("playlist", json!({"dirty": false}));
    assert_eq!(methods(&mut bench), ["playlist/list", "playlist/log"]);
    let mut bench = Bench::at_tracks();
    bench.event("history", json!({"plays": 10}));
    // The current track and the selected one.
    assert_eq!(methods(&mut bench), ["history/track"; 2]);
    let job = json!({"number": 4, "kind": "audio hash", "state": "run", "percent": 7,
        "killable": true});
    bench.event("jobs", json!({ "jobs": [job] }));
    assert!(bench.screen().contains("audio hash 7%"));
    // While one answer is waited for, more events don't ask again.
    for _ in 0..5 {
        bench.event("library", json!({"tracks": 1205}));
    }
    let asked = methods(&mut bench);
    let folders = asked.iter().filter(|method| *method == "library/folders");
    assert_eq!(folders.count(), 1);
}

#[test]
fn the_log_and_the_diff_open_the_playlist() {
    let mut bench = Bench::at("4");
    bench.run("diff viagem");
    let request = bench.serve().remove(0);
    let output = answer("playlist/diff", &Value::Null);
    let result =
        json!({"echo": {"text": ": diff viagem +1 -1", "level": "info"}, "output": output});
    bench.answer(&request, &result);
    bench.serve();
    let screen = bench.screen();
    assert!(screen.contains("diff · maré..viagem"), "{screen}");
    assert!(screen.contains("+ Ponte Baixa"));
}

/// Invented, as every lyrics in the tests. The track is at 1:01.
fn lyrics() -> Value {
    let texts = [
        "o cais acorda antes do sol",
        "a rede seca no portão",
        "ninguém pergunta pela hora",
        "",
        "mas o farol segue aceso, contando as ondas uma a uma até o barco voltar",
        "a maré devolve a garrafa",
        "sem carta e sem endereço",
        "",
        "deixa a janela encostada",
        "que o vento sabe o caminho",
        "e traz de longe o cheiro de sal, de lenha molhada e de café passado agora",
        "o cais acorda antes do sol",
    ];
    // One each five seconds, and the fifth is the current one.
    let lines = texts
        .iter()
        .zip(0..)
        .map(|(text, at)| json!({"at_ms": 40_000 + at * 5_000, "text": text}));
    json!({
        "recording_id": "r1", "source": "lrc", "lines": lines.collect::<Vec<_>>(),
        "offset_ms": 120, "file": "01 Farol Aceso.lrc",
    })
}

/// More lines than any of the screens has: 60, one each two seconds.
fn long_lyrics() -> Value {
    let mut long = lyrics();
    let lines = long["lines"].as_array().unwrap().iter().cycle();
    let lines = lines
        .zip(0..60)
        .map(|(line, at)| json!({"at_ms": at * 2_000, "text": line["text"]}));
    long["lines"] = lines.collect::<Vec<_>>().into();
    long
}

/// The same without the times.
fn plain_lyrics() -> Value {
    let mut lyrics = lyrics();
    lyrics["source"] = "tag".into();
    lyrics["offset_ms"] = 0.into();
    for line in lyrics["lines"].as_array_mut().unwrap() {
        line.as_object_mut().unwrap().remove("at_ms");
    }
    lyrics
}

fn no_lyrics() -> Value {
    json!({
        "recording_id": "r1", "lines": [], "offset_ms": 0, "file": "01 Farol Aceso.lrc",
    })
}

#[test]
fn the_lyrics_in_every_width_and_font() {
    type Scene = (&'static str, fn() -> Value, &'static str);
    let scenes: [Scene; 5] = [
        ("lyrics_synced", lyrics, ""),
        ("lyrics_long", long_lyrics, ""),
        ("lyrics_selected", lyrics, "jj"),
        ("lyrics_plain", plain_lyrics, ""),
        ("lyrics_none", no_lyrics, ""),
    ];
    for (name, state, keys) in scenes {
        for glyphs in ["unicode", "nerd", "ascii"] {
            let mut bench = Bench::at("6");
            bench.glyphs(glyphs);
            bench.event("lyrics", state());
            bench.keys(keys);
            bench.serve();
            for (width, height) in [(90, 24), (120, 36), (190, 50)] {
                let name = format!("{name}_{glyphs}_{width}");
                if glyphs == "unicode" {
                    insta::assert_snapshot!(name, bench.snapshot(width, height));
                } else {
                    insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
                }
                if glyphs == "ascii" {
                    let symbols = bench.rows(width, height).concat();
                    let symbols = symbols.replace(['·', '…'], "");
                    let symbols = symbols.replace(char::is_alphabetic, "");
                    assert!(symbols.is_ascii(), "{symbols}");
                }
            }
        }
    }
}

/// The same with the time of each word, in the line that is being sung and in the next one.
fn word_lyrics() -> Value {
    let mut lyrics = lyrics();
    for line in lyrics["lines"].as_array_mut().unwrap() {
        let at = line["at_ms"].as_u64().unwrap();
        let text = line["text"].as_str().unwrap().to_owned();
        let words = text.split_inclusive(' ').zip(0..);
        let words = words.map(|(word, n)| json!({"at_ms": at + n * 300, "text": word}));
        let words: Vec<_> = words.collect();
        if !words.is_empty() {
            line["words"] = words.into();
        }
    }
    lyrics
}

#[test]
fn the_typewriter_in_every_width_and_font() {
    for glyphs in ["unicode", "nerd", "ascii"] {
        let mut bench = Bench::at("6");
        let look = [("lyrics_style", "typewriter")];
        bench.event("config", config(glyphs, &look));
        bench.event("lyrics", word_lyrics());
        bench.serve();
        for (width, height) in SIZES {
            let name = format!("lyrics_typewriter_{glyphs}_{width}");
            if glyphs == "unicode" {
                insta::assert_snapshot!(name, bench.snapshot(width, height));
            } else {
                insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
            }
        }
    }
    let mut bench = Bench::home();
    let look = [("lyrics_style", "typewriter")];
    bench.event("config", config("unicode", &look));
    bench.event("lyrics", word_lyrics());
    insta::assert_snapshot!("home_typewriter_120", bench.snapshot(120, 36));
}

/// The row of the current line, or nothing.
fn current(bench: &mut Bench, now_ms: u64) -> String {
    let screen = bench.app.screen(120, 36, now_ms);
    let rows = screen.lines.iter().map(|placed| {
        let texts = placed.line.iter().map(|span| span.text.as_str());
        texts.collect::<String>()
    });
    let row = rows.filter_map(|row| Some(row.split_once("  > ")?.1.to_owned()));
    let row = row.collect::<String>();
    row.split("  ").next().unwrap_or_default().trim().to_owned()
}

#[test]
fn the_lyrics_follow_the_track_without_asking() {
    let now = super::tests::NOW;
    let mut bench = Bench::at("6");
    let player = |playing: bool, position: u64, at: u64| {
        json!({
            "playing": playing, "position_ms": position, "at_ms": at, "volume": 72,
            "repeat": "off", "shuffle": false, "item": item("1", Some("r1"), "Farol Aceso"),
        })
    };
    let mut state = lyrics();
    state["offset_ms"] = 0.into();
    bench.event("lyrics", state);
    bench.event("player", player(true, 64_700, now));
    bench.serve();
    assert!(current(&mut bench, now).starts_with("mas o farol"));
    // It wakes up when the line changes, and not only with the clock and the cursor.
    let next = "a maré devolve a garrafa";
    let mut at = now;
    while !current(&mut bench, at).starts_with(next) {
        assert!(at < now + 300, "{at}");
        at += bench.app.next_change_ms(at).unwrap();
    }
    assert_eq!(at, now + 300);
    // Paused, it stays, and nothing wakes up.
    bench.event("player", player(false, 64_900, now));
    assert!(current(&mut bench, now + 60_000).starts_with("mas o farol"));
    assert_eq!(bench.app.next_change_ms(now + 60_000), None);
    // A seek is seen at once.
    bench.event("player", player(false, 80_000, now));
    let after = "deixa a janela encostada";
    assert!(current(&mut bench, now + 60_000).starts_with(after));
    bench.event("player", player(false, 0, now));
    assert_eq!(current(&mut bench, now), "");
    assert!(bench.requests().is_empty());
}

#[test]
fn a_line_is_a_place_to_go_to() {
    let now = super::tests::NOW;
    let mut bench = Bench::at("6");
    bench.event("lyrics", lyrics());
    bench.serve();
    // Without a selection there is nowhere to go.
    bench.press(KeyCode::Enter);
    assert!(bench.serve().is_empty());
    bench.app.screen(120, 36, now);
    // The current line, and then the next one.
    bench.keys("jj");
    bench.press(KeyCode::Enter);
    // The line is at 1:05, and the lyrics are 120 ms earlier.
    let sent = bench.command();
    assert_eq!(sent["name"], "seek");
    assert_eq!(sent["args"]["position_ms"], 64_880);
    assert_eq!(bench.echo(), ": seek 1:05");
    // It lasts five seconds, also when nothing else changes.
    bench.keys("k");
    bench.app.screen(120, 36, now);
    assert!(bench.app.screen(120, 36, now + 4_999).lines.len() > 1);
    bench.press(KeyCode::Esc);
    bench.press(KeyCode::Enter);
    assert!(bench.serve().is_empty());
    bench.keys("k");
    bench.app.screen(120, 36, now);
    bench.app.screen(120, 36, now + 5_000);
    bench.press(KeyCode::Enter);
    assert!(bench.serve().is_empty());
}

#[test]
fn the_lyrics_are_of_the_track_that_plays() {
    let mut bench = Bench::at("6");
    bench.event("lyrics", lyrics());
    assert!(bench.screen().contains("mas o farol segue aceso"));
    // The next one plays, and its lyrics are still being read.
    let player = json!({
        "playing": true, "position_ms": 0, "at_ms": super::tests::NOW, "volume": 72,
        "repeat": "off", "shuffle": false, "item": item("2", Some("r2"), "Maré de Vidro"),
    });
    bench.event("player", player);
    let screen = bench.screen();
    assert!(!screen.contains("farol segue") && !screen.contains("sem letra"));
    let mut state = no_lyrics();
    state["recording_id"] = "r2".into();
    state["file"] = "Maré de Vidro.lrc".into();
    bench.event("lyrics", state);
    let text = "sem letra · coloque Maré de Vidro.lrc ao lado do áudio";
    assert!(bench.screen().contains(text), "{}", bench.screen());
    bench.no_queue();
    assert!(bench.screen().contains("sem letra · nada tocando"));
}

#[test]
fn the_lyrics_that_are_not_synced_scroll_by_hand() {
    let mut bench = Bench::at("6");
    bench.event("lyrics", plain_lyrics());
    let first = "o cais acorda antes do sol";
    let count = |bench: &mut Bench| bench.rows(90, 16).concat().matches(first).count();
    assert_eq!(count(&mut bench), 1);
    bench.keys("G");
    let last = bench.rows(90, 16).concat();
    assert!(
        last.contains("café passado") && !last.contains("portão"),
        "{last}"
    );
    bench.keys("gg");
    assert!(bench.rows(90, 16).concat().contains("portão"));
}

#[test]
fn the_selection_starts_at_the_current_line() {
    let now = super::tests::NOW;
    // The line in yellow, and its text.
    let selected = |bench: &mut Bench| {
        let screen = bench.app.screen(120, 36, now);
        let is_selected = |span: &&Span| span.bg == Some(Token::Selection);
        let spans = screen.lines.iter().flat_map(|placed| &placed.line);
        let texts = spans.filter(is_selected).map(|span| span.text.as_str());
        texts.collect::<String>().trim().to_owned()
    };
    for key in ["j", "k"] {
        let mut bench = Bench::at("6");
        bench.event("lyrics", lyrics());
        bench.app.screen(120, 36, now);
        // A seek that no screen has shown yet.
        let player = json!({
            "playing": true, "position_ms": 80_000, "at_ms": now, "volume": 72,
            "repeat": "off", "shuffle": false, "item": item("1", Some("r1"), "Farol Aceso"),
        });
        bench.event("player", player);
        bench.keys(key);
        let row = selected(&mut bench);
        assert!(row.starts_with("1:20  > deixa a janela"), "{key}: {row}");
        bench.keys("j");
        let row = selected(&mut bench);
        assert!(row.starts_with("1:25    que o vento"), "{key}: {row}");
    }
}

#[test]
fn a_queue_of_no_playlist_says_so() {
    let mut bench = Bench::at("6");
    bench.event("playlist", json!({"dirty": true}));
    assert!(bench.screen().contains("⎇ fila solta* "));
    // Without changes there is nothing to lose.
    bench.event("playlist", json!({"dirty": false}));
    assert!(!bench.screen().contains('⎇'));
}

#[test]
fn going_to_a_mode_leaves_no_echo() {
    let mut bench = Bench::at("1");
    let ways = [
        "6",
        "gt",
        "gT",
        ":lyrics\n",
        ":6\n",
        ":7\n",
        ":stats\n",
        ":q\n",
    ];
    for way in ways {
        bench.app.warn("algo de antes");
        assert_eq!(bench.echo(), "algo de antes");
        for key in way.chars() {
            match key {
                '\n' => bench.press(KeyCode::Enter),
                key => bench.keys(&key.to_string()),
            }
        }
        assert_eq!(bench.echo(), ":", "{way}");
    }
}

/// More tracks than any screen has rows, with the third playing.
fn long_queue() -> Value {
    let titles = [
        "Cais Antigo",
        "Onda Mansa",
        "Farol Aceso",
        "Maré Baixa",
        "Rua Sete",
        "Vento de Agosto",
        "Vela Norte - Quando o Vento Vira no Fim da Tarde, Outra Vez, Mais Devagar (ao vivo)",
        "Linha do Mar",
        "Pedra Lisa",
        "Sal e Areia",
        "Noite Clara",
        "Porto Velho",
        "Barco Azul",
        "Fim de Tarde",
    ];
    let items = titles.iter().enumerate().map(|(at, title)| {
        let id = (at + 1).to_string();
        let recording = if at == 2 {
            "r1".to_owned()
        } else {
            format!("q{id}")
        };
        let mut item = item(&id, Some(&recording), title);
        item["duration_ms"] = (162_000 + 7_000 * at as u64).into();
        item
    });
    json!({ "items": items.collect::<Vec<_>>() })
}

/// Invented, as all of the lyrics here: one line each five seconds.
fn home_lyrics() -> Value {
    let texts = [
        "acende a luz do farol",
        "que a noite vem devagar",
        "o barco sabe o caminho",
        "mesmo sem ver o mar",
        "a corda presa no cais segura o que vai voltar quando a maré deixar",
    ];
    let lines = (0..24).map(|at| json!({"at_ms": at * 5_000, "text": texts[at % texts.len()]}));
    json!({
        "recording_id": "r1", "source": "lrc", "offset_ms": 0,
        "lines": lines.collect::<Vec<_>>(),
    })
}

fn home_jobs() -> Value {
    json!({"jobs": [
        {"number": 4, "kind": "scan", "state": "run", "killable": true},
        {"number": 5, "kind": "audio hash", "state": "run", "percent": 64, "killable": true},
        {"number": 6, "kind": "autosave", "state": "wait", "killable": false},
    ]})
}

impl Bench {
    /// The home with everything but jobs.
    fn home() -> Self {
        let mut bench = Self::at("1");
        bench.event("queue", long_queue());
        let mut player = json!({
            "playing": true, "position_ms": 60_000, "at_ms": super::tests::THEN, "volume": 72,
            "repeat": "off", "shuffle": false,
        });
        player["item"] = item("3", Some("r1"), "Farol Aceso");
        bench.event("player", player);
        bench.event("lyrics", home_lyrics());
        bench.serve();
        bench
    }
}

#[test]
fn the_home_in_every_width_and_font() {
    type Scene = (&'static str, fn(&mut Bench));
    let scenes: [Scene; 6] = [
        ("full", |_| {}),
        ("no_lyrics", |bench| {
            bench.event(
                "lyrics",
                json!({"recording_id": "r1", "lines": [], "offset_ms": 0}),
            );
        }),
        ("no_queue", |bench| {
            bench.event("queue", json!({"items": []}))
        }),
        ("checked_out", |bench| {
            let head = json!({"id": "2", "name": "viagem", "head": "0be77"});
            bench.event("playlist", json!({"checked_out": head, "dirty": true}));
        }),
        ("jobs", |bench| bench.event("jobs", home_jobs())),
        ("focused", |bench| {
            // It goes through the panes that the last screen had.
            bench.press(KeyCode::Tab);
            bench.press(KeyCode::Tab);
        }),
    ];
    for (name, change) in scenes {
        for glyphs in ["unicode", "nerd", "ascii"] {
            for (width, height) in SIZES {
                let mut bench = Bench::home();
                bench.event("config", config(glyphs, &[]));
                bench.spectrum(width, height);
                bench.measured();
                change(&mut bench);
                let name = format!("map_{name}_{glyphs}_{width}");
                if glyphs == "unicode" {
                    insta::assert_snapshot!(name, bench.snapshot(width, height));
                } else {
                    insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
                }
            }
        }
    }
}

/// What the daemon says shows at once, without anything being asked for again.
#[test]
fn the_home_follows_the_daemon() {
    let mut bench = Bench::home();
    let shows = |bench: &mut Bench, there: &[&str], gone: &[&str]| {
        let screen = bench.screen();
        for text in there {
            assert!(screen.contains(text), "{text}: {screen}");
        }
        for text in gone {
            assert!(!screen.contains(text), "{text}: {screen}");
        }
    };
    // What played before, and not the current one, which also played today.
    shows(
        &mut bench,
        &[
            "▮▮ Farol Aceso",
            "   Maré Baixa",
            "    1d │",
            "a41c9 · 14 faixas · 2 branches",
            "fim da fila",
        ],
        &["nada tocando"],
    );
    // The line of the lyrics changes with the clock of the track alone.
    shows(&mut bench, &["▸ o barco sabe"], &[]);
    let now = super::tests::NOW;
    assert_eq!(bench.app.next_change_ms(now), Some(1_000));
    bench.app.screen(120, 36, now + 4_000);
    let wait = bench.app.next_change_ms(now + 3_500);
    assert_eq!(wait, Some(500));

    // The queue, edited in another terminal.
    let queue = json!({"items": [
        item("3", Some("r1"), "Farol Aceso"),
        item("20", Some("r20"), "Ponte Baixa"),
        item("21", None, "Último Barco"),
        item("22", Some("r22"), "Neblina"),
    ]});
    bench.event("queue", queue.clone());
    // What can't play is not next.
    shows(
        &mut bench,
        &["   Ponte Baixa", "   Neblina", "fim da fila"],
        &["Maré Baixa", "Último Barco"],
    );
    let mut shuffled = queue;
    shuffled["order"] = json!(["3", "22", "21", "20"]);
    bench.event("queue", shuffled);
    let screen = bench.screen();
    assert!(screen.find("   Neblina") < screen.find("   Ponte Baixa"));
    let head = json!({"id": "2", "name": "viagem", "head": "0be77"});
    bench.event("playlist", json!({"checked_out": head, "dirty": false}));
    shows(
        &mut bench,
        &["⎇ viagem ", "0be77 · 4 faixas"],
        &["viagem*", "+1", "−1"],
    );
    bench.event("playlist", json!({"dirty": false}));
    shows(
        &mut bench,
        &["sem playlist · :branch <nome>", "4 faixas na fila solta"],
        &["não salvo"],
    );

    // The jobs come and go.
    bench.event("jobs", home_jobs());
    shows(&mut bench, &["jobs   2 run", "⟳"], &["autosave", "0 wait"]);
    let ended = json!({"jobs": [{"number": 5, "kind": "audio hash", "state": "done",
        "percent": 100, "killable": false}]});
    bench.event("jobs", ended);
    shows(&mut bench, &["● ", "monitor"], &["jobs", "0 run"]);

    // Another track: its lyrics are not the ones of before.
    let player = json!({
        "playing": true, "position_ms": 0, "at_ms": super::tests::THEN, "volume": 72,
        "repeat": "off", "shuffle": true, "item": item("22", Some("r22"), "Neblina"),
    });
    bench.event("player", player);
    shows(
        &mut bench,
        &["▮▮ Neblina", "   Ponte Baixa"],
        &["▸ ", "sem letra"],
    );
    let mut lyrics = home_lyrics();
    lyrics["recording_id"] = "r22".into();
    bench.event("lyrics", lyrics);
    shows(&mut bench, &["▸ acende a luz"], &[]);

    // What played is asked for when the history says that there is something new.
    bench.serve();
    bench.event("history", json!({"plays": 4}));
    let asked = bench.requests();
    assert!(
        asked
            .iter()
            .any(|request| request["method"] == "history/recent")
    );

    // A new playlist, made by someone else.
    bench.event("playlist", json!({"dirty": true}));
    let asked = bench.requests();
    let asked = asked.iter().find(|r| r["method"] == "playlist/list");
    let playlist = |id: &str| json!({"id": id, "name": id, "tracks": 1, "head": "0be77"});
    let playlists = json!({"playlists": [playlist("a"), playlist("b")]});
    bench.answer(asked.unwrap(), &playlists);
    bench.event("queue", json!({"items": []}));
    shows(
        &mut bench,
        &[
            "não salvo · :branch <nome>",
            "fila vazia · 2 branches",
            "⎇ fila solta*",
        ],
        &[],
    );
}

/// Of the texts that this has, none is cut without an ellipsis.
#[test]
fn the_home_cuts_nothing_without_saying_so() {
    let long = "a corda presa no cais segura o que vai voltar quando a maré deixar";
    for (width, height) in SIZES {
        let mut bench = Bench::home();
        let lines = json!([{"at_ms": 0, "text": long}, {"at_ms": 200_000, "text": long}]);
        bench.event(
            "lyrics",
            json!({"recording_id": "r1", "source": "lrc", "offset_ms": 0, "lines": lines}),
        );
        let head = json!({"id": "2", "name": "viagem de volta pela costa inteira, sem pressa",
            "head": "0be77"});
        let changes = json!({"added": ["2", "4"], "removed": []});
        let playlist = json!({"checked_out": head, "dirty": true, "changes": changes});
        bench.event("playlist", playlist);
        let screen = bench.rows(width, height).join("\n");
        for text in [long, "viagem de volta pela costa inteira, sem pressa"] {
            // The longest start of it that is there.
            let start = "a corda".len().min(text.len());
            let mut ends = (start..=text.len()).filter(|end| text.is_char_boundary(*end));
            let shown = ends.rfind(|end| screen.contains(&text[..*end]));
            let shown = shown.unwrap();
            let next = screen.split(&text[..shown]).nth(1).unwrap();
            assert!(shown == text.len() || next.starts_with('…'), "{screen}");
        }
        assert!(screen.contains("* ") && screen.contains(" +2 "), "{screen}");
    }
}

impl Bench {
    /// The mode that is open, by its tab.
    fn mode(&mut self) -> String {
        let row = self.rows(120, 36).swap_remove(34);
        let is_mode = |word: &&str| word.len() > 3 && word.chars().all(char::is_uppercase);
        row.split_whitespace().find(is_mode).unwrap().to_owned()
    }

    /// The labels of the panes whose border is in the accent color.
    fn focused(&mut self) -> Vec<String> {
        let screen = self.app.screen(120, 36, super::tests::NOW);
        let is_label = |line: &&ishell_view::text::Placed| {
            line.line[0].text.starts_with('┌') && line.line[0].fg == Token::Accent
        };
        let tops = screen.lines.iter().filter(is_label);
        let label = |top: &ishell_view::text::Placed| {
            if let Some(label) = top.line.get(2) {
                return label.text.trim().to_owned();
            }
            // In the row below, after the dot if there is one.
            let is_below =
                |line: &&ishell_view::text::Placed| line.x == top.x && line.y == top.y + 1;
            let header = &screen.lines.iter().find(is_below).unwrap().line;
            let said = header.iter().map(|span| span.text.trim());
            let mut said = said.filter(|text| !["", "│", "●"].contains(text));
            said.next().unwrap().trim_start_matches("● ").to_owned()
        };
        tops.map(label).collect()
    }
}

#[test]
fn tab_goes_through_the_panes_and_enter_opens_them() {
    let mut bench = Bench::home();
    bench.event("jobs", home_jobs());
    assert!(bench.focused().is_empty());
    // Nothing is chosen yet.
    bench.press(KeyCode::Enter);
    assert_eq!(bench.mode(), "HOME");
    let panes = [
        ("now playing", "PLAYER"),
        ("cava", "PLAYER"),
        ("queue", "PLAYLIST"),
        ("lyrics", "LYRICS"),
        ("monitor", "MONITOR"),
        ("playlist · git", "PLAYLIST"),
    ];
    for (label, mode) in panes {
        bench.press(KeyCode::Tab);
        assert_eq!(bench.focused(), [label]);
        assert!(bench.screen().contains("tab painel · ⏎ abre"));
        bench.press(KeyCode::Enter);
        assert_eq!(bench.mode(), mode);
        assert_eq!(bench.echo(), ":");
        // Who comes back is where they were.
        bench.keys("1");
        assert_eq!(bench.focused(), [label]);
    }
    bench.press(KeyCode::Tab);
    assert_eq!(bench.focused(), ["now playing"]);
    bench.press(KeyCode::BackTab);
    assert_eq!(bench.focused(), ["playlist · git"]);
    bench.press(KeyCode::Esc);
    assert!(bench.focused().is_empty());
    // The lists of the playlist are where they were.
    bench.keys("3");
    assert_eq!(bench.focused(), ["queue · working tree"]);
}

#[test]
fn the_key_in_the_corner_opens_the_pane() {
    let mut bench = Bench::home();
    bench.event("jobs", home_jobs());
    let screen = bench.app.screen(120, 36, super::tests::NOW);
    assert_eq!(screen.doors.len(), 6);
    for door in screen.doors {
        let rows = bench.rows(120, 36);
        let top: Vec<_> = rows[door.area.y + 1].chars().skip(door.area.x).collect();
        let top: String = top[..door.area.width].iter().collect();
        let key = door.block.mode().key();
        assert!(top.ends_with(&format!(" {key} │")), "{top}");
        bench.keys(key);
        assert_eq!(bench.mode(), door.block.mode().name().to_uppercase());
        bench.keys("1");
    }
}

#[test]
fn a_click_opens_the_pane_it_is_on() {
    for (width, height) in SIZES {
        let mut bench = Bench::home();
        bench.event("jobs", home_jobs());
        let doors = bench.app.screen(width, height, super::tests::NOW).doors;
        assert_eq!(doors.len(), 6);
        for door in doors {
            let area = door.area;
            let (right, bottom) = (area.x + area.width - 1, area.y + area.height - 1);
            for (x, y) in [(area.x, area.y), (right, bottom)] {
                bench.app.screen(width, height, super::tests::NOW);
                bench.app.click(x as u16, y as u16);
                assert_eq!(bench.mode(), door.block.mode().name().to_uppercase());
                // In another mode the mouse is of the terminal.
                assert!(!bench.app.takes_clicks());
                bench.app.click(x as u16, y as u16);
                assert_eq!(bench.mode(), door.block.mode().name().to_uppercase());
                bench.keys("1");
            }
        }
        // The space below and the tabs open nothing, and neither does what is behind a picker or a
        // command.
        bench.app.screen(width, height, super::tests::NOW);
        for (x, y) in [(width / 2, height - 1), (3, 0), (width, height)] {
            bench.app.click(x, y);
            assert_eq!(bench.mode(), "HOME");
        }
        for open in [":", "?"] {
            bench.keys(open);
            bench.app.screen(width, height, super::tests::NOW);
            bench.app.click(5, 5);
            bench.press(KeyCode::Esc);
            assert_eq!(bench.mode(), "HOME");
        }
    }
}

/// Someone who has listened for a year and a half until the day of [`Bench`], a Tuesday.
fn stats() -> Value {
    const MINUTE: u64 = 60_000;
    let track = |id: Option<&str>, title: &str, artist: &str, album: &str, plays: u64| {
        let mut track = json!({
            "title": title, "artist": artist, "album": album, "plays": plays,
            "listening_ms": plays * 3 * MINUTE + 20_000,
        });
        if let Some(id) = id {
            track["recording_id"] = id.into();
        }
        track
    };
    let period = |times: u64, by: &str, from: &str, minutes: Vec<u64>| {
        let tracks = vec![
            track(
                Some("r1"),
                "Farol Aceso",
                "Vela Norte",
                "Costa Clara",
                9 * times,
            ),
            track(
                Some("r6"),
                "Lia Prado - Cais Antigo",
                "Lia Prado",
                "Ilha",
                7 * times,
            ),
            track(None, "Último Barco", "Lia Prado", "Ilha", 4 * times),
            track(
                Some("r3"),
                "Quando o Vento Vira no Fim da Tarde, Outra Vez (ao vivo)",
                "Vela Norte",
                "Costa Clara",
                2 * times,
            ),
            track(Some("r7"), "Neblina", "Bruma Lenta", "Serra", 2 * times),
        ];
        let artist = |name: &str, plays: u64| json!({"name": name, "plays": plays, "listening_ms": plays * 3 * MINUTE});
        let album = |title: &str, artist: &str, plays: u64| {
            json!({"title": title, "artist": artist, "plays": plays,
                "listening_ms": plays * 3 * MINUTE})
        };
        let times_ms: Vec<_> = minutes.iter().map(|minutes| minutes * MINUTE).collect();
        json!({
            "listening_ms": minutes.iter().sum::<u64>() * MINUTE,
            "plays": 24 * times, "tracks": 5,
            "timeline": {"by": by, "from": from, "listening_ms": times_ms},
            "top_tracks": tracks,
            "top_artists": [artist("Lia Prado", 11 * times), artist("Vela Norte", 11 * times),
                artist("Bruma Lenta", 2 * times)],
            "top_albums": [album("Costa Clara", "Vela Norte", 11 * times),
                album("Ilha", "Lia Prado", 11 * times), album("Serra", "Bruma Lenta", 2 * times)],
        })
    };
    let month = (0..30).map(|at| if at % 6 == 2 { 0 } else { at * 37 % 95 });
    let year = [310, 420, 95, 0, 610, 700, 1_240, 980, 615, 720, 402];
    let all = [120, 260, 340, 80, 510, 460, 390].iter().chain(&year);
    json!({
        "today": "2023-11-14",
        "week": period(1, "day", "2023-11-08", vec![34, 0, 21, 72, 58, 3, 12]),
        "month": period(4, "day", "2023-10-16", month.collect()),
        "year": period(31, "month", "2023-01-01", year.to_vec()),
        "all": period(48, "month", "2022-06-01", all.copied().collect()),
    })
}

fn no_stats() -> Value {
    let nothing = json!({"listening_ms": 0, "plays": 0, "tracks": 0});
    json!({"today": "2023-11-14", "week": nothing, "month": nothing, "year": nothing,
        "all": nothing})
}

/// Long ago, and nothing since.
fn old_stats() -> Value {
    let mut old = no_stats();
    old["all"] = stats()["all"].take();
    old
}

#[test]
fn the_stats_in_every_period_width_and_font() {
    type Scene = (&'static str, fn() -> Value, &'static str);
    let scenes: [Scene; 7] = [
        ("stats_week", stats, "w"),
        ("stats_month", stats, "m"),
        ("stats_year", stats, "y"),
        ("stats_all", stats, "a"),
        ("stats_empty_week", old_stats, "w"),
        ("stats_empty_year", old_stats, "y"),
        ("stats_no_history", no_stats, ""),
    ];
    for (name, state, keys) in scenes {
        for glyphs in ["unicode", "nerd", "ascii"] {
            let mut bench = Bench::at("8");
            bench.glyphs(glyphs);
            bench.event("stats", state());
            bench.keys(keys);
            for (width, height) in SIZES {
                let name = format!("{name}_{glyphs}_{width}");
                if glyphs == "unicode" {
                    insta::assert_snapshot!(name, bench.snapshot(width, height));
                } else {
                    insta::assert_snapshot!(name, bench.rows(width, height).join("\n"));
                }
                if glyphs == "ascii" {
                    let symbols = bench.rows(width, height).concat();
                    let symbols = symbols.replace(['·', '…'], "");
                    let symbols = symbols.replace(char::is_alphabetic, "");
                    assert!(symbols.is_ascii(), "{symbols}");
                }
            }
        }
    }
}

/// Where the library is and what is selected in it, after Enter on what the keys choose.
fn opened(keys: &str) -> (Bench, String) {
    let mut bench = Bench::at("8");
    bench.event("stats", stats());
    for key in keys.chars() {
        match key {
            '\t' => bench.press(KeyCode::Tab),
            key => bench.keys(&key.to_string()),
        }
    }
    bench.press(KeyCode::Enter);
    assert!(bench.serve().is_empty());
    let screen = bench.app.screen(120, 36, super::tests::NOW);
    let spans = screen.lines.iter().flat_map(|placed| &placed.line);
    let selected = spans.filter(|span| span.bg == Some(Token::Selection));
    let texts: String = selected.map(|span| span.text.as_str()).collect();
    (
        bench,
        texts.split_whitespace().collect::<Vec<_>>().join(" "),
    )
}

#[test]
fn enter_goes_to_it_in_the_library() {
    let (mut bench, selected) = opened("jjj");
    assert_eq!(selected, "Quando o Vento Vira 3:08");
    let screen = bench.screen();
    assert!(screen.contains("/Vela Norte/Costa Clara"), "{screen}");
    assert_eq!(bench.echo(), ":");
    // And from there the library is as always.
    bench.keys("k");
    assert!(bench.screen().contains("Maré de Vidro"));
    bench.keys("hh");
    assert!(bench.screen().contains("Bruma Lenta"));

    let (_, selected) = opened("\tj");
    assert_eq!(selected, "• Vela Norte 3 al · 31 faixas");
    let (mut bench, selected) = opened("\t\tj");
    assert_eq!(selected, "Ilha 11 · 2022");
    assert!(bench.screen().contains("/Lia Prado"));
    // Of an artist with nothing but loose tracks, without the list of albums.
    let mut bench = Bench::at("8");
    let mut state = stats();
    let track = json!({"recording_id": "r2", "title": "Maré de Vidro", "artist": "MARE ALTA",
        "plays": 1, "listening_ms": 1});
    state["week"]["top_tracks"] = json!([track]);
    bench.event("stats", state);
    bench.press(KeyCode::Enter);
    bench.serve();
    let screen = bench.screen();
    assert!(
        screen.contains("/Maré Alta ") && !screen.contains("albums"),
        "{screen}"
    );
}

#[test]
fn what_left_the_library_says_so() {
    let gone = "arquivo não está mais na biblioteca";
    // The daemon already said that this one is gone.
    let (mut bench, _) = opened("jj");
    assert_eq!(bench.echo(), gone);
    assert!(bench.screen().contains("stats · week"));
    // It is only known when asked.
    let mut bench = Bench::at("8");
    bench.event("stats", stats());
    bench.keys("\t");
    bench.press(KeyCode::Tab);
    bench.press(KeyCode::Enter);
    let folders = bench.requests().remove(0);
    let two = json!({"folders": [
        {"number": 1, "path": "/home/ana/music", "tracks": 4, "available": true},
        {"number": 2, "path": "/mnt/discos", "tracks": 9, "available": true},
    ]});
    bench.answer(&folders, &two);
    for folder in ["/home/ana/music", "/mnt/discos"] {
        let ids = bench.requests().remove(0);
        assert_eq!(ids["method"], "library/ids");
        let expected = json!({"folder": folder, "artist": "Lia Prado"});
        assert_eq!(ids["params"], expected);
        bench.answer(&ids, &json!({"recording_ids": []}));
    }
    assert_eq!(bench.echo(), gone);
    // In the second folder.
    bench.press(KeyCode::Enter);
    let folders = bench.requests().remove(0);
    bench.answer(&folders, &two);
    for found in [json!([]), json!(["r6"])] {
        let ids = bench.requests().remove(0);
        bench.answer(&ids, &json!({ "recording_ids": found }));
    }
    let folders = bench.requests().remove(0);
    assert_eq!(folders["method"], "library/folders");
    bench.answer(&folders, &two);
    let artists = bench.requests().remove(0);
    assert_eq!(artists["params"]["folder"], "/mnt/discos");
    let found = answer("library/artists", &Value::Null).unwrap();
    bench.answer(&artists, &found);
    let screen = bench.screen();
    assert!(
        screen.contains("/mnt/discos") && screen.contains("9 faixas"),
        "{screen}"
    );
    // Whoever went to another mode stays there.
    let mut bench = Bench::at("8");
    bench.event("stats", stats());
    bench.press(KeyCode::Enter);
    bench.keys("7");
    bench.serve();
    assert!(bench.screen().contains(" MONITOR "));
}

#[test]
fn the_stats_follow_the_history() {
    let mut bench = Bench::at("8");
    bench.event("stats", stats());
    bench.keys("j");
    assert!(bench.screen().contains("time     3h 20min"));
    let mut state = stats();
    state["week"]["listening_ms"] = (4 * 60 * 60 * 1000).into();
    state["week"]["top_tracks"]
        .as_array_mut()
        .unwrap()
        .swap(0, 1);
    bench.event("stats", state);
    let screen = bench.screen();
    assert!(screen.contains("time     4h 0min"));
    // Nothing is asked for, and the selected one is the same in its new place.
    assert!(
        bench
            .requests()
            .iter()
            .all(|r| r["method"] != "history/recent")
    );
    bench.press(KeyCode::Enter);
    let request = bench.requests().remove(0);
    assert_eq!(request["method"], "library/folders");
    bench.answer(&request, &answer("library/folders", &Value::Null).unwrap());
    assert_eq!(bench.requests()[0]["params"]["artist"], "Lia Prado");
    // It is of the daemon that went away.
    bench.app.lost();
    assert!(!bench.screen().contains("4h 0min"));
}

#[test]
fn the_period_and_the_list_have_commands() {
    let mut bench = Bench::at("1");
    bench.event("stats", stats());
    bench.run("stats top albums");
    assert_eq!(bench.echo(), ": stats top albums");
    bench.run("stats year");
    assert!(bench.screen().contains("stats · 2023"));
    // The period stays for who comes back.
    bench.keys("18");
    assert!(bench.screen().contains("stats · 2023"));
    bench.keys("a");
    assert!(bench.screen().contains("stats · all"));
    assert_eq!(bench.echo(), ": stats all");
    bench.event("stats", no_stats());
    bench.event("config", config("unicode", &[("history", "off")]));
    let off = "histórico desligado · :set history=on";
    assert!(bench.screen().contains(off));
}
