// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every method and event, to a line and back.

use std::collections::BTreeMap;
use std::fmt::Debug;

use ishell_proto::command::call::{Call, NameArgs, NoArgs, SeekArgs};
use ishell_proto::command::spec::{Effect, commands};
use ishell_proto::event::{
    Changes, ChannelLevel, ConfigEntry, ConfigState, Echo, Event, HistoryState, Job, JobState,
    JobsState, Level, LevelsFrame, LibraryState, LyricsLine, LyricsSource, LyricsState, LyricsWord,
    MonitorFrame, OutputState, PlayerState, PlaylistHead, PlaylistState, QueueItem, QueueState,
    RemovedItem, Repeat, Rev, Topic, VizFrame,
};
use ishell_proto::history::{
    Play, PlayEnd, RecentParams, RecentTrack, RecentTracks, TrackPlays, TrackPlaysParams,
};
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject, Id, Message, Notification, Request, Response};
use ishell_proto::library::{
    Album, AlbumTitle, AlbumsParams, Artist, ArtistsParams, BitrateMode, Candidate, Candidates,
    CandidatesParams, Counts, Folder, Folders, Ids, IdsParams, Listing, MissingTrack, Page, Reason,
    SearchParams, Track, TrackFile, TrackParams, TracksParams,
};
use ishell_proto::method::{
    Actor, Capabilities, CommandList, CommandListResult, CommandRun, CommandRunParams,
    CommandRunResult, DaemonState, Empty, HistoryRecent, HistoryTrack, Initialize,
    InitializeParams, InitializeResult, LibraryAlbums, LibraryArtists, LibraryCandidates,
    LibraryCounts, LibraryFile, LibraryFolders, LibraryIds, LibraryMissing, LibraryRecent,
    LibrarySearch, LibraryTrack, LibraryTracks, METHODS, Method, PROTOCOL_VERSION, Peer,
    PlaylistDiff, PlaylistList, PlaylistLog, RESERVED_PREFIXES, StateGet, StateGetResult,
    Subscribe, SubscribeParams, SubscribeResult, TopicsParams, Unsubscribe, VizOptions,
};
use ishell_proto::playlist::{
    Change, Commit, Commits, Diff, DiffLine, DiffParams, Playlist, Playlists,
};
use ishell_proto::stats::{
    Day, PeriodStats, StatsState, TimeUnit, Timeline, TopAlbum, TopArtist, TopTrack,
};
use serde_json::json;

fn through_a_line(message: Message) -> Message {
    let read = Message::from_line(&message.to_line()).unwrap();
    assert_eq!(read, message);
    read
}

fn round_trip<M: Method>(params: M::Params, result: M::Result)
where
    M::Params: PartialEq + Debug,
    M::Result: PartialEq + Debug,
{
    let id = Id::Number(1);
    match through_a_line(Message::Request(Request::new::<M>(id.clone(), &params))) {
        Message::Request(request) => {
            assert_eq!(request.method, M::NAME);
            assert_eq!(request.params::<M>(), Ok(params));
        }
        other => panic!("{other:?}"),
    }
    match through_a_line(Message::Response(Response::new::<M>(id, Ok(&result)))) {
        Message::Response(response) => assert_eq!(response.result::<M>(), Ok(result)),
        other => panic!("{other:?}"),
    }
}

fn item(recording_id: Option<&str>) -> QueueItem {
    QueueItem {
        item_id: "i1".into(),
        recording_id: recording_id.map(Into::into),
        identity_id: recording_id.is_none().then(|| "t1".into()),
        title: "Farol".into(),
        artist: Some("Maré Cheia".into()),
        album: None,
        duration_ms: Some(215_000),
    }
}

fn player() -> PlayerState {
    PlayerState {
        playing: true,
        stopped: false,
        position_ms: 80_000,
        at_ms: 1_798_000_000_000,
        item: Some(item(Some("r1"))),
        next: Some(item(Some("r2"))),
        volume: 70,
        repeat: Repeat::All,
        shuffle: false,
    }
}

fn play(end: PlayEnd) -> Play {
    Play {
        recording_id: Some("r1".into()),
        title: "Farol".into(),
        artist: "Lia Prado".into(),
        album: None,
        started_at_ms: 1_798_000_000_000,
        ended_at_ms: 1_798_000_200_000,
        played_ms: 180_000,
        track_ms: 215_000,
        end,
        counted: true,
    }
}

fn stats() -> StatsState {
    let period = PeriodStats {
        listening_ms: 395_000,
        plays: 2,
        tracks: 1,
        timeline: Some(Timeline {
            by: TimeUnit::Month,
            from: Day::new(2026, 11, 1),
            listening_ms: vec![180_000, 215_000],
        }),
        top_tracks: vec![TopTrack {
            title: "Farol".into(),
            artist: "Lia Prado".into(),
            plays: 2,
            listening_ms: 395_000,
            ..TopTrack::default()
        }],
        top_artists: vec![TopArtist::default()],
        top_albums: vec![TopAlbum::default()],
    };
    StatsState {
        today: Day::new(2026, 12, 24),
        all: period,
        ..StatsState::default()
    }
}

fn every_event() -> Vec<Event> {
    let head = PlaylistHead {
        id: "p1".into(),
        name: "foco".into(),
        head: "a1f3c".into(),
    };
    let job = Job {
        number: 3,
        kind: "scan".into(),
        state: JobState::Run,
        percent: Some(40),
        killable: true,
    };
    let lines = vec![
        LyricsLine {
            at_ms: Some(1_500),
            text: "la la".into(),
            words: vec![
                LyricsWord {
                    at_ms: 1_500,
                    text: "la ".into(),
                    end_ms: None,
                },
                LyricsWord {
                    at_ms: 1_900,
                    text: "la".into(),
                    end_ms: Some(2_300),
                },
            ],
        },
        LyricsLine {
            at_ms: None,
            ..LyricsLine::default()
        },
    ];
    let lyrics = LyricsState {
        recording_id: Some("r1".into()),
        source: Some(LyricsSource::Lrc),
        lines,
        offset_ms: -120,
        source_offset_ms: 80,
        file: Some("Farol.lrc".into()),
    };
    let values = BTreeMap::from([("viz".to_owned(), "bars".to_owned())]);
    let level = ChannelLevel {
        rms: 300,
        peak: 1000,
    };
    vec![
        Event::Player(Rev {
            rev: 42,
            state: player(),
        }),
        Event::Player(Rev {
            rev: 0,
            state: PlayerState::default(),
        }),
        Event::Queue(Rev {
            rev: 1,
            state: QueueState {
                items: vec![item(None)],
                order: vec!["i1".into()],
            },
        }),
        Event::Playlist(Rev {
            rev: 2,
            state: PlaylistState {
                checked_out: Some(head),
                dirty: true,
                commit: None,
                changes: Changes {
                    added: vec!["i2".into()],
                    removed: vec![RemovedItem {
                        item_id: "i0".into(),
                        title: "Cais".into(),
                        artist: None,
                        after: Some("i1".into()),
                    }],
                },
            },
        }),
        Event::Playlist(Rev {
            rev: 3,
            state: PlaylistState {
                commit: Some("a1f3c".into()),
                ..PlaylistState::default()
            },
        }),
        Event::Playlist(Rev {
            rev: 3,
            state: PlaylistState::default(),
        }),
        Event::Library(Rev {
            rev: 4,
            state: LibraryState { tracks: 1200 },
        }),
        Event::Jobs(Rev {
            rev: 5,
            state: JobsState {
                jobs: vec![job.clone()],
                done: vec![job],
            },
        }),
        Event::History(Rev {
            rev: 0,
            state: HistoryState::default(),
        }),
        Event::History(Rev {
            rev: 6,
            state: HistoryState {
                plays: 128,
                last: Some(play(PlayEnd::Skipped)),
            },
        }),
        Event::Stats(Rev {
            rev: 0,
            state: StatsState::default(),
        }),
        Event::Stats(Rev {
            rev: 7,
            state: stats(),
        }),
        Event::Lyrics(Rev {
            rev: 6,
            state: lyrics,
        }),
        Event::Config(Rev {
            rev: 7,
            state: ConfigState {
                values,
                warning: Some("config.toml: a em [look] é ignorado".into()),
                path: "/home/ana/.config/ishell/config.toml".into(),
                entries: vec![ConfigEntry {
                    section: "look".into(),
                    key: "theme".into(),
                    value: "nord".into(),
                    line: Some(3),
                    used: true,
                    warning: None,
                }],
            },
        }),
        Event::Echo(Rev {
            rev: 8,
            state: Echo {
                text: ": next".into(),
                level: Level::Info,
            },
        }),
        Event::Viz(Rev {
            rev: 9,
            state: VizFrame {
                bars: vec![0, 500, 1000],
            },
        }),
        Event::Levels(Rev {
            rev: 10,
            state: LevelsFrame {
                channels: vec![level, level],
            },
        }),
        Event::Monitor(Rev {
            rev: 11,
            state: MonitorFrame {
                cpu: Some(31),
                output: Some(OutputState {
                    route: vec!["cpal".into(), "alsa".into()],
                    latency_ms: Some(82),
                    buffer_ms: 1_900,
                    target_ms: 2_000,
                }),
            },
        }),
    ]
}

#[test]
fn every_method_survives_a_round_trip() {
    let capabilities = Capabilities {
        effects: vec![Effect::Pure, Effect::Playback],
        topics: Topic::ALL.to_vec(),
    };
    let peer = |name: &str| Peer {
        name: name.into(),
        version: "0.1.0".into(),
    };
    for actor in [Actor::User, Actor::Ai] {
        round_trip::<Initialize>(
            InitializeParams {
                protocol: PROTOCOL_VERSION,
                client: peer("ishell"),
                actor,
                capabilities: capabilities.clone(),
            },
            InitializeResult {
                protocol: PROTOCOL_VERSION,
                server: peer("ishelld"),
                capabilities: capabilities.clone(),
            },
        );
    }
    round_trip::<CommandList>(
        Empty {},
        CommandListResult {
            commands: commands().to_vec(),
        },
    );

    let echo = Echo {
        text: ": seek 1:20".into(),
        level: Level::Info,
    };
    let seek = Call::Seek(SeekArgs {
        position_ms: 80_000,
        relative: false,
    });
    round_trip::<CommandRun>(
        CommandRunParams {
            line: Some(":seek 1:20".into()),
            ..Default::default()
        },
        CommandRunResult {
            echo: echo.clone(),
            output: None,
        },
    );
    round_trip::<CommandRun>(
        CommandRunParams::new(&seek, true),
        CommandRunResult {
            echo: echo.clone(),
            output: Some(json!({"commits": []})),
        },
    );

    let topics = vec![Topic::Player, Topic::Viz];
    let mut state = StateGetResult {
        daemon: Some(DaemonState {
            version: "0.1.0".into(),
            pid: 4242,
            uptime_ms: 192_000,
            clients: 2,
        }),
        ..StateGetResult::default()
    };
    round_trip::<StateGet>(
        TopicsParams {
            topics: topics.clone(),
        },
        state.clone(),
    );
    for event in every_event() {
        match event {
            Event::Player(value) => state.player = Some(value),
            Event::Queue(value) => state.queue = Some(value),
            Event::Playlist(value) => state.playlist = Some(value),
            Event::Library(value) => state.library = Some(value),
            Event::Jobs(value) => state.jobs = Some(value),
            Event::History(value) => state.history = Some(value),
            Event::Stats(value) => state.stats = Some(value),
            Event::Lyrics(value) => state.lyrics = Some(value),
            Event::Config(value) => state.config = Some(value),
            Event::Echo(value) => state.echo = Some(value),
            Event::Viz(_) | Event::Levels(_) | Event::Monitor(_) => {
                assert!(event.topic().is_stream())
            }
        }
    }
    round_trip::<StateGet>(
        TopicsParams {
            topics: topics.clone(),
        },
        state,
    );

    round_trip::<Subscribe>(
        SubscribeParams {
            topics: topics.clone(),
            viz: Some(VizOptions { bars: 32, fps: 30 }),
        },
        SubscribeResult {
            revs: BTreeMap::from([(Topic::Player, 42), (Topic::Viz, 0)]),
        },
    );
    round_trip::<Unsubscribe>(TopicsParams { topics }, Empty {});
}

#[test]
fn the_library_methods_survive_a_round_trip() {
    let page = Page {
        offset: 100,
        limit: Some(50),
    };
    let track = Track {
        recording_id: "r1".into(),
        title: "Farol".into(),
        artist: Some("Lia Prado".into()),
        album: None,
        album_artist: None,
        disc_no: None,
        track_no: Some(3),
        year: Some(2019),
        duration_ms: Some(215_000),
        codec: Some("flac".into()),
        bitrate: None,
        sample_rate: Some(44_100),
        added_at_ms: 1_798_000_000_000,
    };
    let tracks = Listing {
        total: 1,
        items: vec![track.clone()],
    };
    round_trip::<LibraryCounts>(
        Empty {},
        Counts {
            folders: 1,
            artists: 2,
            albums: 3,
            tracks: 4,
            duration_ms: 5,
        },
    );
    let folder = Some("/music".to_owned());
    for folder in [None, folder.clone()] {
        let ids = IdsParams {
            artist: folder.clone(),
            album: folder
                .clone()
                .map(|title| AlbumTitle { title: Some(title) }),
            folder,
        };
        let recording_ids = vec!["r1".into()];
        round_trip::<LibraryIds>(ids, Ids { recording_ids });
    }
    let recording_id = "r1".into();
    round_trip::<LibraryTrack>(TrackParams { recording_id }, track.clone());
    let folders = vec![Folder {
        number: 1,
        path: "/music".into(),
        tracks: 4,
        available: false,
    }];
    round_trip::<LibraryFolders>(Empty {}, Folders { folders });
    round_trip::<LibraryArtists>(
        ArtistsParams {
            folder: folder.clone(),
            page,
        },
        Listing {
            total: 1,
            items: vec![Artist {
                name: "Maré Cheia".into(),
                albums: 1,
                tracks: 9,
            }],
        },
    );
    round_trip::<LibraryAlbums>(
        AlbumsParams {
            artist: "Maré Cheia".into(),
            folder,
            page,
        },
        Listing {
            total: 1,
            items: vec![Album {
                title: None,
                year: None,
                tracks: 1,
                duration_ms: 0,
            }],
        },
    );
    for album in [None, Some("Costa Clara".to_owned())] {
        let artist = "Maré Cheia".to_owned();
        let params = TracksParams {
            artist,
            folder: album.clone(),
            album,
            page,
        };
        round_trip::<LibraryTracks>(params, tracks.clone());
    }
    let query = "farol".to_owned();
    round_trip::<LibrarySearch>(SearchParams { query, page }, tracks.clone());
    round_trip::<LibraryRecent>(Page::default(), tracks.clone());

    let missing = MissingTrack {
        identity_id: "t1".into(),
        title: "Farol".into(),
        artist: None,
        album: None,
        duration_ms: Some(215_000),
        place: Some("/music/farol.flac".into()),
        in_queue: true,
        playlists: 2,
        plays: 14,
        candidates: 6,
    };
    let items = vec![missing];
    round_trip::<LibraryMissing>(page, Listing { total: 1, items });
    let reasons = [
        Reason::Mbid,
        Reason::AudioHash,
        Reason::Tags,
        Reason::Place,
        Reason::Title,
        Reason::FileName,
    ];
    let candidates = reasons.map(|reason| Candidate {
        track: tracks.items[0].clone(),
        path: Some("/music/outro.flac".into()),
        reason,
    });
    round_trip::<LibraryCandidates>(
        CandidatesParams {
            identity_id: "t1".into(),
        },
        Candidates {
            candidates: candidates.into(),
        },
    );
}

#[test]
fn the_playlists_survive_a_round_trip() {
    let playlist = Playlist {
        id: "p1".into(),
        name: "foco".into(),
        tracks: 12,
        head: "a1f3c".into(),
        updated_at_ms: 1_798_000_000_000,
        checked_out: true,
    };
    let playlists = vec![playlist];
    round_trip::<PlaylistList>(Empty {}, Playlists { playlists });

    let commit = Commit {
        id: "c1".into(),
        short: "a1f3c".into(),
        message: "+2 -0".into(),
        created_at_ms: 1_798_000_000_000,
        added: 2,
        removed: 0,
    };
    let commits = vec![commit];
    round_trip::<PlaylistLog>(Empty {}, Commits { commits });
    let line = DiffLine {
        kind: Change::Moved,
        title: "Farol".into(),
        artist: None,
    };
    let diff = Diff {
        lines: vec![line],
        unchanged: 3,
    };
    let target = "foco".into();
    round_trip::<PlaylistDiff>(DiffParams { target }, diff);
}

#[test]
fn the_history_survives_a_round_trip() {
    let params = TrackPlaysParams {
        recording_id: "r1".into(),
    };
    round_trip::<HistoryTrack>(params.clone(), TrackPlays::default());
    let plays = TrackPlays {
        plays: 9,
        last_played_at_ms: Some(1_798_000_000_000),
    };
    round_trip::<HistoryTrack>(params, plays);
    let track = RecentTrack {
        recording_id: "r1".into(),
        title: "Farol".into(),
        artist: "Lia Prado".into(),
        album: Some("Costa Clara".into()),
        duration_ms: Some(162_000),
        played_at_ms: 1_798_000_000_000,
    };
    let tracks = vec![track];
    round_trip::<HistoryRecent>(RecentParams { limit: Some(5) }, RecentTracks { tracks });
    for (end, name) in [
        (PlayEnd::Completed, "completed"),
        (PlayEnd::Skipped, "skipped"),
        (PlayEnd::Stopped, "stopped"),
        (PlayEnd::Error, "error"),
    ] {
        assert_eq!(serde_json::to_value(play(end)).unwrap()["end"], name);
    }
}

#[test]
fn every_topic_has_an_event_that_survives_a_round_trip() {
    let mut topics = Vec::new();
    for event in every_event() {
        let notification = event.to_notification();
        let name = serde_json::to_value(event.topic()).unwrap();
        assert_eq!(
            notification.method,
            format!("event/{}", name.as_str().unwrap())
        );
        match through_a_line(Message::Notification(notification)) {
            Message::Notification(read) => {
                assert_eq!(Event::from_notification(read), Ok(event.clone()));
            }
            other => panic!("{other:?}"),
        }
        topics.push(event.topic());
    }
    topics.dedup();
    assert_eq!(topics, Topic::ALL);
}

#[test]
fn what_is_not_known_of_a_file_is_missing() {
    let params = TrackParams {
        recording_id: "r1".into(),
    };
    let full = TrackFile {
        size: 24_760_000,
        channels: Some(2),
        bits: Some(16),
        bitrate_mode: Some(BitrateMode::Vbr),
        mbid: Some("m".into()),
        acoustid: Some("a".into()),
    };
    round_trip::<LibraryFile>(params.clone(), full.clone());
    assert_eq!(serde_json::to_value(full).unwrap()["bitrate_mode"], "vbr");
    let nothing = TrackFile {
        size: 3,
        ..TrackFile::default()
    };
    assert_eq!(serde_json::to_value(&nothing).unwrap(), json!({"size": 3}));
    round_trip::<LibraryFile>(params, nothing);
}

/// The line the architecture ADR's format was designed around.
#[test]
fn an_event_is_flat() {
    let state = PlayerState {
        item: None,
        next: None,
        ..player()
    };
    let line = Message::Notification(Event::Player(Rev { rev: 42, state }).to_notification());
    assert_eq!(
        line.to_line(),
        r#"{"jsonrpc":"2.0","method":"event/player","params":{"at_ms":1798000000000,"playing":true,"position_ms":80000,"repeat":"all","rev":42,"shuffle":false,"volume":70}}"#
    );
}

#[test]
fn an_unknown_event_is_an_error_and_a_new_field_is_not() {
    let read = |method: &str, params| {
        Event::from_notification(Notification {
            method: method.into(),
            params: Some(params),
        })
    };
    assert!(read("event/podcast", json!({"rev": 1})).is_err());
    assert_eq!(
        read("event/library", json!({"rev": 1, "tracks": 2, "albums": 3})),
        Ok(Event::Library(Rev {
            rev: 1,
            state: LibraryState { tracks: 2 }
        }))
    );
}

#[test]
fn no_method_uses_a_reserved_name() {
    assert_eq!(METHODS.len(), 24);
    for method in METHODS {
        assert!(
            !RESERVED_PREFIXES
                .iter()
                .any(|prefix| method.starts_with(prefix)),
            "{method}"
        );
    }
}

#[test]
fn capabilities_are_negotiated() {
    let asked: InitializeParams = serde_json::from_value(json!({
        "protocol": 1,
        "client": {"name": "ishell-ae", "version": "9.0.0"},
        "actor": "ai",
        "capabilities": {
            "effects": ["playback", "write-library", "teleport"],
            "topics": ["queue", "podcast", "player"],
        },
    }))
    .unwrap();
    assert_eq!(asked.check_protocol(), Ok(()));
    let allowed = Capabilities {
        effects: vec![Effect::Pure, Effect::Playback],
        topics: Topic::ALL.into(),
    };
    assert_eq!(
        asked.capabilities.intersection(&allowed),
        Capabilities {
            effects: vec![Effect::Playback],
            topics: vec![Topic::Queue, Topic::Player],
        }
    );

    let error = InitializeParams {
        protocol: 2,
        ..asked
    }
    .check_protocol()
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::UNSUPPORTED_PROTOCOL);
    assert_eq!(error.data, Some(json!({"supported": 1})));
}

fn run(params: serde_json::Value) -> Result<Call, ErrorObject> {
    let request = Request {
        id: Id::Number(1),
        method: CommandRun::NAME.into(),
        params: Some(params),
    };
    request.params::<CommandRun>()?.call()
}

#[test]
fn a_command_runs_by_line_or_by_name() {
    let seek = Call::Seek(SeekArgs {
        position_ms: 80_000,
        relative: false,
    });
    assert_eq!(run(json!({"line": ":seek 1:20"})), Ok(seek.clone()));
    assert_eq!(
        run(json!({"name": "seek", "args": {"position_ms": 80_000}})),
        Ok(seek)
    );
    assert_eq!(run(json!({"name": "next"})), Ok(Call::Next(NoArgs {})));
    for bad in [
        json!({}),
        json!({"line": ":next", "name": "next"}),
        json!({"line": ":next", "args": {}}),
        json!({"line": ":next", "confrim": true}),
        json!([":next"]),
    ] {
        assert_eq!(
            run(bad.clone()).unwrap_err().code,
            ErrorCode::INVALID_PARAMS,
            "{bad}"
        );
    }
}

#[test]
fn a_destructive_command_needs_confirm_even_with_the_bang() {
    let delete = Call::Delete(NameArgs {
        name: "foco".into(),
    });
    for refused in [
        json!({"line": ":delete foco"}),
        json!({"line": ":delete! foco"}),
        json!({"line": ":history clear"}),
        json!({"line": ":co! foco"}),
        json!({"name": "co", "args": {"target": "foco", "force": true}}),
        json!({"name": "delete", "args": {"name": "foco"}}),
    ] {
        let code = run(refused.clone()).unwrap_err().code;
        assert_eq!(code, ErrorCode::CONFIRMATION_REQUIRED, "{refused}");
    }
    assert_eq!(
        run(json!({"line": ":delete! foco", "confirm": true})),
        Ok(delete.clone())
    );
    assert!(run(json!({"line": ":co! foco", "confirm": true})).is_ok());
    assert!(run(json!({"line": ":co foco"})).is_ok());
    assert_eq!(CommandRunParams::new(&delete, true).call(), Ok(delete));
}

#[test]
fn missing_params_are_the_same_as_empty() {
    let request = Request {
        id: Id::Number(1),
        method: CommandList::NAME.into(),
        params: None,
    };
    assert_eq!(request.params::<CommandList>(), Ok(Empty {}));
}

#[test]
fn the_name_of_a_topic_is_the_one_in_the_messages() {
    for topic in Topic::ALL {
        assert_eq!(serde_json::to_value(topic).unwrap(), topic.name());
    }
}

fn lyrics(times: &[u64], offset_ms: i64, source_offset_ms: i64) -> LyricsState {
    let line = |at: &u64| LyricsLine {
        at_ms: Some(*at),
        ..LyricsLine::default()
    };
    LyricsState {
        lines: times.iter().map(line).collect(),
        offset_ms,
        source_offset_ms,
        ..LyricsState::default()
    }
}

#[test]
fn the_current_line_follows_the_position_and_the_offsets() {
    let state = lyrics(&[1_000, 5_000, 5_000, 9_000], 0, 0);
    let current = [0, 999, 1_000, 4_999, 5_000, 8_999, 9_000, 1_000_000];
    let expected = [
        None,
        None,
        Some(0),
        Some(0),
        Some(2),
        Some(2),
        Some(3),
        Some(3),
    ];
    assert_eq!(current.map(|at| state.current(at)), expected);
    let left = [0, 1_000, 5_000, 9_000].map(|at| state.until_next_ms(at));
    assert_eq!(left, [Some(1_000), Some(4_000), Some(4_000), None]);

    // Positive is earlier, and both are added.
    let early = lyrics(&[1_000, 5_000], 300, -100);
    assert_eq!(early.current(799), None);
    assert_eq!(early.current(800), Some(0));
    assert_eq!(early.position_of(1), Some(4_800));
    assert_eq!(early.current(early.position_of(1).unwrap()), Some(1));
    // Before the start is the start.
    assert_eq!(lyrics(&[100], 500, 0).position_of(0), Some(0));
    assert_eq!(early.position_of(2), None);
    // Whatever a file says.
    let far = lyrics(&[u64::MAX], i64::MAX, i64::MAX);
    assert_eq!(far.current(u64::MAX), Some(0));
    let far = lyrics(&[u64::MAX], i64::MIN, i64::MIN);
    assert_eq!(far.current(0), None);
}

#[test]
fn lyrics_without_times_have_no_current_line() {
    let line = LyricsLine {
        text: "la".into(),
        ..LyricsLine::default()
    };
    let state = LyricsState {
        lines: vec![line],
        ..LyricsState::default()
    };
    assert!(!state.is_synced());
    assert_eq!((state.current(5_000), state.until_next_ms(0)), (None, None));
    assert_eq!(state.position_of(0), None);
}

/// With the numbers of the tests of `LyricsTimeline` in ishell-android: a word fills until the
/// next one, until its own end or, being the last, for 800 ms at most.
#[test]
fn a_line_is_sung_by_the_times_of_its_words() {
    let word = |at_ms, text: &str, end_ms| LyricsWord {
        at_ms,
        text: text.into(),
        end_ms,
    };
    let mut state = lyrics(&[1_000, 9_000], 0, 0);
    state.lines[0].text = "sobe maré".into();
    state.lines[0].words = vec![word(1_000, "sobe ", None), word(2_000, "maré", None)];
    let sung = |state: &LyricsState, at| state.sung(0, at).unwrap();
    for (at, expected) in [
        (0, 0),
        (1_000, 0),
        (1_199, 0),
        (1_200, 1),
        (1_999, 4),
        (2_000, 5),
        (2_400, 7),
        (2_799, 8),
        (2_800, 9),
        (8_000, 9),
    ] {
        assert_eq!(sung(&state, at), expected, "{at}");
        // The next one comes when it says, and not before.
        if let Some(next) = state.until_sung_ms(0, at).filter(|_| at >= 1_000) {
            assert!(next > 0);
            assert_eq!(sung(&state, at + next - 1), expected, "{at}");
        }
    }
    assert_eq!(state.until_sung_ms(0, 1_000), Some(200));
    assert_eq!(state.until_sung_ms(0, 2_800), None);
    // The end of its own, and a pause until the next word.
    state.lines[0].words[0].end_ms = Some(1_500);
    assert_eq!(sung(&state, 1_500), 5);
    assert_eq!(state.until_sung_ms(0, 1_500), Some(500));
    // The next line comes before the 800 ms.
    state.lines[1].at_ms = Some(2_400);
    assert_eq!(sung(&state, 2_200), 7);
    // The offset moves the words with the line.
    state.offset_ms = 1_000;
    assert_eq!(sung(&state, 500), 5);
    // Without words there is nothing to say.
    assert_eq!(state.sung(1, 5_000), None);
    assert_eq!(state.until_sung_ms(1, 5_000), None);
}
