// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::HashSet;

use ishell_proto::command::call::{
    AddToArgs, BranchArgs, Call, CheckoutArgs, ExportArgs, LyricsOffsetArgs, MoveArgs, NameArgs,
    NoArgs, NumberArgs, PathArgs, PlayArgs, PlayTracksArgs, QueueAddArgs, QueueItemArgs,
    RelinkArgs, SeekArgs, SetArgs, VolumeArgs, WriteArgs,
};
use ishell_proto::command::parser::{Command, Direction};
use ishell_proto::command::route::{Route, call_from_line, route};
use ishell_proto::command::spec::{CommandSpec, Confirm, Effect, Runs, commands, find};
use ishell_proto::jsonrpc::ErrorCode;
use serde_json::json;

fn name(name: &str) -> NameArgs {
    NameArgs { name: name.into() }
}

fn path() -> PathArgs {
    PathArgs {
        path: "/tmp/x".into(),
    }
}

/// One of each, and the variants that change the JSON.
fn every_call() -> Vec<Call> {
    let item = QueueItemArgs {
        item_id: "i1".into(),
        rev: 4,
    };
    let ids = vec!["r1".to_owned(), "r2".to_owned()];
    vec![
        Call::Play(PlayArgs::default()),
        Call::Play(PlayArgs {
            item: Some(item.clone()),
        }),
        Call::Pause(NoArgs {}),
        Call::Toggle(NoArgs {}),
        Call::Stop(NoArgs {}),
        Call::Next(NoArgs {}),
        Call::Previous(NoArgs {}),
        Call::Seek(SeekArgs {
            position_ms: 80_000,
            relative: false,
        }),
        Call::SetVolume(VolumeArgs {
            percent: 100,
            relative: false,
        }),
        Call::Seek(SeekArgs {
            position_ms: -5_000,
            relative: true,
        }),
        Call::SetVolume(VolumeArgs {
            percent: -5,
            relative: true,
        }),
        Call::CycleRepeat(NoArgs {}),
        Call::ToggleShuffle(NoArgs {}),
        Call::QueueAdd(QueueAddArgs {
            recording_ids: ids.clone(),
            rev: None,
        }),
        Call::ClearQueue(NoArgs {}),
        Call::Remove(item),
        Call::Move(MoveArgs {
            item_id: "i1".into(),
            rev: 4,
            direction: Direction::Up,
        }),
        Call::AddTo(AddToArgs {
            target: "foco".into(),
            recording_ids: ids,
            rev: Some(4),
        }),
        Call::Write(WriteArgs { message: None }),
        Call::Write(WriteArgs {
            message: Some("noite calma".into()),
        }),
        Call::CreateBranch(BranchArgs {
            name: "foco".into(),
            empty: false,
        }),
        Call::CreateBranch(BranchArgs {
            name: "foco".into(),
            empty: true,
        }),
        Call::Checkout(CheckoutArgs {
            target: "foco".into(),
            force: true,
        }),
        Call::Log(NoArgs {}),
        Call::Diff(name("foco")),
        Call::Rename(name("foco")),
        Call::Duplicate(name("foco")),
        Call::Delete(name("foco")),
        Call::Scan(NoArgs {}),
        Call::AddRoot(path()),
        Call::ListRoots(NoArgs {}),
        Call::RemoveRoot(NumberArgs { number: 2 }),
        Call::PlayTracks(PlayTracksArgs {
            recording_ids: vec!["r1".into()],
            start: 0,
            force: false,
        }),
        Call::PlayTracks(PlayTracksArgs {
            recording_ids: vec!["r1".into(), "r2".into()],
            start: 1,
            force: true,
        }),
        Call::Relink(RelinkArgs {
            identity_id: "t1".into(),
            recording_id: "r1".into(),
        }),
        Call::Messages(NoArgs {}),
        Call::LyricsOffset(LyricsOffsetArgs {
            ms: -100,
            relative: true,
        }),
        Call::ClearHistory(NoArgs {}),
        Call::Set(SetArgs {
            key: "viz".into(),
            value: Some("off".into()),
        }),
        Call::Set(SetArgs {
            key: "viz".into(),
            value: None,
        }),
        Call::ResetConfig(NoArgs {}),
        Call::Undo(NoArgs {}),
        Call::Export(ExportArgs { path: None }),
        Call::Export(ExportArgs {
            path: Some("~/x".to_owned()),
        }),
        Call::Import(path()),
        Call::Kill(NumberArgs { number: 3 }),
        Call::Shutdown(NoArgs {}),
    ]
}

#[test]
fn no_name_or_alias_is_repeated() {
    let mut seen = HashSet::new();
    for spec in commands() {
        for name in std::iter::once(&spec.name).chain(&spec.aliases) {
            assert!(seen.insert(name), "{name}");
        }
    }
}

#[test]
fn every_command_has_a_description_and_an_effect_and_none_uses_the_network() {
    for spec in commands() {
        assert!(!spec.description.is_empty(), "{}", spec.name);
        assert_ne!(spec.effect, Effect::Network, "{}", spec.name);
        let json = serde_json::to_value(spec).unwrap();
        assert!(json["effect"].is_string(), "{}", spec.name);
    }
}

/// The rule of docs/protocol.md: what discards unsaved data, or deletes saved data,
/// needs `confirm`. A new command that writes fails here until it is in a list.
#[test]
fn every_command_that_discards_data_needs_confirmation() {
    let discards = [
        ("queue clear", Confirm::Always),
        ("co", Confirm::WithForce),
        ("library play", Confirm::WithForce),
        ("delete", Confirm::Always),
        ("history clear", Confirm::Always),
        ("set all&", Confirm::Always),
        ("import", Confirm::Always),
    ];
    // They add, or change only what they were asked to.
    let keeps = [
        "queue add",
        "rm",
        "mv",
        "add-to",
        "w",
        "branch",
        "rename",
        "dup",
        "library add",
        "library rm",
        // It can be done again if it was the wrong track.
        "relink",
        "lyrics offset",
        "set",
        // It refuses if the file changed since.
        "undo",
        "theme",
        "viz",
        "wallpaper pick",
        "export",
    ];
    for spec in commands() {
        let name = spec.name.as_str();
        let expected = discards
            .iter()
            .find(|(other, _)| *other == name)
            .map(|(_, when)| *when);
        assert_eq!(spec.confirm, expected.unwrap_or(Confirm::Never), "{name}");

        let writes = matches!(
            spec.effect,
            Effect::WriteQueue | Effect::WriteLibrary | Effect::WriteFile
        );
        assert_eq!(
            writes,
            expected.is_some() != keeps.contains(&name),
            "{name}: in which list?"
        );

        let has_force = spec.args.pointer("/properties/force").is_some();
        assert_eq!(has_force, spec.confirm == Confirm::WithForce, "{name}");
    }
}

#[test]
fn the_daemon_refuses_what_was_not_confirmed() {
    let mut refused = Vec::new();
    for call in every_call() {
        assert_eq!(call.require_confirmation(true), Ok(()));
        if let Err(error) = call.require_confirmation(false) {
            assert_eq!(error.code, ErrorCode::CONFIRMATION_REQUIRED);
            refused.push(error.message);
        }
    }
    assert_eq!(
        refused,
        [
            "confirme para esvaziar a fila",
            "confirme para descartar o que não foi salvo",
            "use :delete! foco para confirmar",
            "confirme para descartar o que não foi salvo",
            "confirme para apagar o histórico",
            "confirme para restaurar os padrões",
            "use :import! para confirmar · troca tudo pelo arquivo",
        ]
    );
    let plain = CheckoutArgs {
        target: "foco".into(),
        force: false,
    };
    assert_eq!(Call::Checkout(plain).require_confirmation(false), Ok(()));
}

/// The parser and the table can't drift apart: every name and alias is typed.
#[test]
fn the_parser_and_the_table_agree() {
    for spec in commands() {
        for typed in std::iter::once(&spec.name).chain(&spec.aliases) {
            let is_number = typed.parse::<i32>().is_ok();
            let line = if is_number || typed == "c" {
                typed.clone()
            } else {
                spec.example.replacen(&spec.name, typed, 1)
            };
            let route = route(&line).unwrap_or_else(|error| panic!("{line}: {error}"));
            // With a name they are `:set`, which the daemon runs.
            if matches!(typed.as_str(), "theme" | "viz") {
                assert!(
                    matches!(
                        route,
                        Route::Daemon {
                            call: Call::Set(_),
                            ..
                        }
                    ),
                    "{line}"
                );
                continue;
            }
            match route {
                Route::Daemon { call, .. } => {
                    assert_eq!(spec.runs, Runs::Daemon, "{line}");
                    assert_eq!(call.spec().name, spec.name, "{line}");
                }
                Route::Interface(_) => assert_eq!(spec.runs, Runs::Interface, "{line}"),
                Route::Selection(_) => assert_eq!(spec.runs, Runs::Selection, "{line}"),
                Route::NotOnDesktop => assert!(!spec.available, "{line}"),
            }
        }
    }
}

#[test]
fn every_call_is_in_the_table_and_back() {
    let mut called = HashSet::new();
    for call in every_call() {
        let (name, args) = call.to_parts();
        let spec = call.spec();
        assert_eq!(spec.name, name);
        assert_ne!(spec.runs, Runs::Interface, "{name}");
        assert_eq!(
            Call::from_parts(&name, Some(&args.clone().into())),
            Ok(call.clone())
        );

        let properties = spec.args.get("properties").cloned().unwrap_or_default();
        for field in args.keys() {
            assert!(
                properties.get(field).is_some(),
                "{name}: {field} is not in the schema"
            );
        }
        assert_eq!(
            spec.args.get("additionalProperties"),
            Some(&json!(false)),
            "{name}"
        );
        called.insert(name);
    }
    for spec in commands() {
        assert_eq!(
            called.contains(&spec.name),
            spec.runs != Runs::Interface,
            "{}",
            spec.name
        );
    }
}

#[test]
fn a_contract_survives_a_round_trip() {
    for spec in commands() {
        let json = serde_json::to_string(spec).unwrap();
        assert_eq!(&serde_json::from_str::<CommandSpec>(&json).unwrap(), spec);
    }
}

#[test]
fn an_alias_and_missing_args_are_accepted() {
    assert_eq!(Call::from_parts("next", None), Ok(Call::Next(NoArgs {})));
    assert_eq!(
        Call::from_parts("commit", None),
        Ok(Call::Write(WriteArgs { message: None }))
    );
    let args = json!({"target": "foco"});
    assert_eq!(
        Call::from_parts("checkout", Some(&args)),
        Ok(Call::Checkout(CheckoutArgs {
            target: "foco".into(),
            force: false
        }))
    );
}

#[test]
fn bad_calls_are_refused() {
    let cases = [
        ("frobnicate", json!({}), 492),
        ("vol", json!({"percent": 101}), 474),
        ("vol", json!({"percent": -1}), 474),
        ("vol", json!({"percent": -101, "relative": true}), 474),
        ("seek", json!({"position_ms": -1}), 474),
        ("branch", json!({"name": " "}), 471),
        ("queue add", json!({"recording_ids": []}), 471),
        ("library play", json!({"recording_ids": []}), 471),
        (
            "relink",
            json!({"identity_id": "t1", "recording_id": ""}),
            471,
        ),
        (
            "relink",
            json!({"identity_id": "t1"}),
            ErrorCode::INVALID_PARAMS.0,
        ),
        ("rm", json!({"item_id": "i1"}), ErrorCode::INVALID_PARAMS.0),
        ("next", json!({"twice": true}), ErrorCode::INVALID_PARAMS.0),
        ("seek", json!([1]), ErrorCode::INVALID_PARAMS.0),
        ("help", json!({}), ErrorCode::INTERFACE_COMMAND.0),
        ("lock", json!({}), ErrorCode::NOT_ON_DESKTOP.0),
    ];
    for (name, args, code) in cases {
        let error = Call::from_parts(name, Some(&args)).expect_err(name);
        assert_eq!(error.code.0, code, "{name}: {}", error.message);
    }
}

#[test]
fn the_effect_of_a_call_may_be_milder_than_the_contract() {
    let effect = |line| call_from_line(line).unwrap().effect();
    assert_eq!(effect(":set viz?"), Effect::Pure);
    assert_eq!(effect(":set viz=off"), Effect::WriteFile);
    let add = |target: &str| {
        let args = AddToArgs {
            target: target.into(),
            recording_ids: vec![],
            rev: None,
        };
        Call::AddTo(args).effect()
    };
    assert_eq!(add("queue"), Effect::WriteQueue);
    assert_eq!(add("foco"), Effect::WriteLibrary);
}

#[test]
fn the_bang_is_a_hint_for_the_interface() {
    let forced = |line| match route(line) {
        Ok(Route::Daemon { forced, .. }) => forced,
        other => panic!("{line}: {other:?}"),
    };
    assert!(forced(":delete! foco"));
    assert!(!forced(":delete foco"));
    assert!(forced(":import! /tmp/x"));
    assert!(forced(":co! foco"));
    assert!(!forced(":co foco"));
    assert!(
        call_from_line(":delete! foco")
            .unwrap()
            .require_confirmation(false)
            .is_err()
    );
}

#[test]
fn a_mode_that_does_not_exist_is_e492() {
    for line in [":5", ":9", ":99", ":0"] {
        let text = format!("E492: Not an editor command: {}", &line[1..]);
        assert_eq!(route(line).unwrap_err().to_string(), text);
    }
    assert_eq!(route(":2"), Ok(Route::Interface(Command::SwitchMode(2))));
}

#[test]
fn the_daemon_refuses_the_lines_that_need_a_screen() {
    let cases = [
        (
            ":help",
            ErrorCode::INTERFACE_COMMAND.0,
            "help: comando da interface",
        ),
        (
            ":rm",
            ErrorCode::SELECTION_REQUIRED.0,
            "rm: falta dizer qual item",
        ),
        (
            ":relink",
            ErrorCode::SELECTION_REQUIRED.0,
            "relink: falta dizer qual item",
        ),
        (":relink farol", 474, "E474: Invalid argument: relink farol"),
        (
            ":lock",
            ErrorCode::NOT_ON_DESKTOP.0,
            "não se aplica no desktop",
        ),
        (
            ":unlock",
            ErrorCode::NOT_ON_DESKTOP.0,
            "não se aplica no desktop",
        ),
        (
            ":wallpaper pick",
            ErrorCode::NOT_ON_DESKTOP.0,
            "não se aplica no desktop",
        ),
        (":library add", 471, "E471: Argument required: library add"),
        (
            ":seek later",
            492,
            "E492: Not an editor command: seek later",
        ),
    ];
    for (line, code, text) in cases {
        let error = call_from_line(line).expect_err(line);
        assert_eq!((error.code.0, error.message.as_str()), (code, text));
    }
}

#[test]
fn the_names_the_docs_promise_are_found() {
    let cases = [
        ("lib", "library"),
        ("stat", "stats"),
        ("cfg", "config"),
        ("commit", "w"),
    ];
    for (alias, name) in cases {
        assert_eq!(find(alias).unwrap().name, name);
    }
    assert_eq!(find("checkout").unwrap().name, "co");
}
