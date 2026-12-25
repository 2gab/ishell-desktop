// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! `docs/protocol.md` says what the code does.

use std::collections::HashMap;

use ishell_proto::command::spec::{Confirm, commands};
use ishell_proto::event::Event;
use ishell_proto::jsonrpc::{Id, Message, Request, Response};
use ishell_proto::method::{
    CommandList, CommandRun, HistoryRecent, HistoryTrack, ImportPreview, Initialize, LibraryAlbums,
    LibraryArtists, LibraryCandidates, LibraryCounts, LibraryCover, LibraryFile, LibraryFolders,
    LibraryIds, LibraryMissing, LibraryRecent, LibrarySearch, LibraryTrack, LibraryTracks, METHODS,
    Method, PlaylistDiff, PlaylistList, PlaylistLog, StateGet, Subscribe, Unsubscribe,
};

const DOCS: &str = include_str!("../../../docs/protocol.md");

fn check<M: Method>(request: &Request, response: Response) {
    let line = &request.method;
    let params = request
        .params::<M>()
        .unwrap_or_else(|error| panic!("{line}: {error:?}"));
    // Nothing in the example was ignored for being unknown.
    assert_eq!(Request::new::<M>(request.id.clone(), &params), *request);
    if response.outcome.is_ok() {
        let result = response.clone().result::<M>().unwrap();
        assert_eq!(
            Response::new::<M>(request.id.clone(), Ok(&result)),
            response
        );
    }
}

#[test]
fn the_examples_are_valid_messages() {
    let mut requests: HashMap<Id, Request> = HashMap::new();
    let (mut answered, mut events) = (0, 0);
    for line in DOCS.lines().filter(|line| line.starts_with('{')) {
        match Message::from_line(line).unwrap_or_else(|error| panic!("{line}: {error:?}")) {
            Message::Request(request) => {
                assert!(
                    requests.insert(request.id.clone(), request).is_none(),
                    "{line}"
                );
            }
            Message::Notification(notification) => {
                let event = Event::from_notification(notification.clone()).unwrap();
                assert_eq!(event.to_notification(), notification);
                events += 1;
            }
            Message::Response(response) => {
                let request = &requests[response.id.as_ref().unwrap()];
                match request.method.as_str() {
                    Initialize::NAME => check::<Initialize>(request, response),
                    CommandList::NAME => check::<CommandList>(request, response),
                    CommandRun::NAME => check::<CommandRun>(request, response),
                    StateGet::NAME => check::<StateGet>(request, response),
                    Subscribe::NAME => check::<Subscribe>(request, response),
                    Unsubscribe::NAME => check::<Unsubscribe>(request, response),
                    LibraryCounts::NAME => check::<LibraryCounts>(request, response),
                    LibraryFolders::NAME => check::<LibraryFolders>(request, response),
                    LibraryTrack::NAME => check::<LibraryTrack>(request, response),
                    LibraryCover::NAME => check::<LibraryCover>(request, response),
                    LibraryFile::NAME => check::<LibraryFile>(request, response),
                    LibraryIds::NAME => check::<LibraryIds>(request, response),
                    LibraryArtists::NAME => check::<LibraryArtists>(request, response),
                    LibraryAlbums::NAME => check::<LibraryAlbums>(request, response),
                    LibraryTracks::NAME => check::<LibraryTracks>(request, response),
                    LibrarySearch::NAME => check::<LibrarySearch>(request, response),
                    LibraryRecent::NAME => check::<LibraryRecent>(request, response),
                    LibraryMissing::NAME => check::<LibraryMissing>(request, response),
                    LibraryCandidates::NAME => check::<LibraryCandidates>(request, response),
                    ImportPreview::NAME => check::<ImportPreview>(request, response),
                    PlaylistLog::NAME => check::<PlaylistLog>(request, response),
                    PlaylistDiff::NAME => check::<PlaylistDiff>(request, response),
                    PlaylistList::NAME => check::<PlaylistList>(request, response),
                    HistoryTrack::NAME => check::<HistoryTrack>(request, response),
                    HistoryRecent::NAME => check::<HistoryRecent>(request, response),
                    other => panic!("{other}"),
                }
                answered += 1;
            }
        }
    }
    assert_eq!(answered, requests.len());
    assert!(answered > 0 && events > 0);
}

#[test]
fn every_method_is_in_the_table() {
    for method in METHODS {
        assert!(DOCS.contains(&format!("| `{method}` |")), "{method}");
    }
}

#[test]
fn the_command_table_is_the_one_in_the_code() {
    let mut table =
        String::from("| Command | Aliases | Effect | Runs | |\n|---|---|---|---|---|\n");
    for spec in commands() {
        let json = serde_json::to_value(spec).unwrap();
        let aliases: Vec<_> = spec
            .aliases
            .iter()
            .map(|alias| format!("`:{alias}`"))
            .collect();
        let note = match (spec.confirm, spec.available) {
            (Confirm::Always, _) => "confirm",
            (Confirm::WithForce, _) => "confirm with `!`",
            (Confirm::Never, false) => "—",
            (Confirm::Never, true) => "",
        };
        table += &format!(
            "| `:{}` | {} | `{}` | `{}` | {note} |\n",
            spec.name,
            aliases.join(" "),
            json["effect"].as_str().unwrap(),
            json["runs"].as_str().unwrap(),
        );
    }
    assert!(
        DOCS.contains(&table),
        "the table in docs/protocol.md should be:\n\n{table}"
    );
}
