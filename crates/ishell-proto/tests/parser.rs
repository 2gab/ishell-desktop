// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The cases of `CommandParserTest`, `StatsCommandTest`, `MonitorCommandTest`,
//! `AboutCommandTest` and, for what is the parser's, `CommandRouterTest` of
//! ishell-android (`fa9b5d4`). Those that only exist here are at the end.

use ishell_proto::command::parser::{
    CONFIG_MODE, Command, Direction, StatsPeriod, StatsTop, parse,
};
use ishell_proto::error::IshellError;

#[track_caller]
fn ok(input: &str, expected: Command) {
    assert_eq!(parse(input), Ok(expected), "{input}");
}

/// `E492`, with the text that was typed.
#[track_caller]
fn unknown(input: &str) {
    let raw = input.trim_start_matches(':').trim().to_owned();
    assert_eq!(
        parse(input),
        Err(IshellError::UnknownCommand(raw)),
        "{input}"
    );
}

#[track_caller]
fn error(input: &str, text: &str) {
    assert_eq!(parse(input).expect_err(input).to_string(), text);
}

fn set(key: &str, value: &str) -> Command {
    Command::SetOption {
        key: key.into(),
        value: value.into(),
    }
}

fn query(key: &str) -> Command {
    Command::QueryOption(key.into())
}

fn checkout(target: &str, force: bool) -> Command {
    Command::Checkout {
        target: target.into(),
        force,
    }
}

fn delete(name: &str, force: bool) -> Command {
    Command::DeletePlaylist {
        name: name.into(),
        force,
    }
}

fn write(message: Option<&str>) -> Command {
    Command::Write {
        message: message.map(Into::into),
    }
}

fn stats(period: Option<StatsPeriod>, top: Option<StatsTop>) -> Command {
    Command::Stats { period, top }
}

const ADD_ROOT: Command = Command::AddRoot { path: None };

#[test]
fn numeric_argument_is_a_mode_regardless_of_leading_colon() {
    ok(":1", Command::SwitchMode(1));
    ok("2", Command::SwitchMode(2));
    ok(":99", Command::SwitchMode(99));
}

#[test]
fn known_literal_commands_parse() {
    ok(":play", Command::Play);
    ok(":pause", Command::Pause);
    ok(":toggle", Command::Toggle);
    ok(":next", Command::Next);
    ok(":prev", Command::Previous);
    ok(":q", Command::Quit);
}

#[test]
fn unknown_text_is_reported_with_the_raw_input() {
    unknown(":x");
    unknown("frobnicate");
    error(":frobnicate", "E492: Not an editor command: frobnicate");
}

#[test]
fn surrounding_whitespace_is_trimmed() {
    ok(":  next  ", Command::Next);
}

#[test]
fn seek_parses_minutes_and_seconds_into_milliseconds() {
    ok(":seek 1:23", Command::Seek { ms: 83_000 });
    ok(":seek 0:00", Command::Seek { ms: 0 });
}

#[test]
fn seek_with_a_malformed_argument_is_unknown() {
    unknown(":seek later");
    unknown(":seek");
}

#[test]
fn vol_parses_an_in_range_percent() {
    ok(":vol 0", Command::SetVolume(0));
    ok(":vol 100", Command::SetVolume(100));
    ok(":vol 42", Command::SetVolume(42));
}

#[test]
fn a_sign_makes_the_volume_and_the_seek_relative() {
    ok(":vol +5", Command::ChangeVolume(5));
    ok(":vol -100", Command::ChangeVolume(-100));
    ok(":seek +5s", Command::SeekBy { ms: 5_000 });
    ok(":seek -5s", Command::SeekBy { ms: -5_000 });
    ok(":seek -90", Command::SeekBy { ms: -90_000 });
    for line in [
        ":seek +",
        ":seek -s",
        ":seek 5s",
        ":seek +-5s",
        ":seek +1000000s",
    ] {
        unknown(line);
    }
}

#[test]
fn stop_parses() {
    ok(":stop", Command::Stop);
}

#[test]
fn vol_outside_0_to_100_is_unknown() {
    unknown(":vol -101");
    unknown(":vol +101");
    unknown(":vol +");
    unknown(":vol +-5");
    unknown(":vol 101");
    unknown(":vol loud");
}

#[test]
fn repeat_and_shuffle_parse_with_no_arguments() {
    ok(":repeat", Command::CycleRepeat);
    ok(":shuffle", Command::ToggleShuffle);
}

#[test]
fn set_viz_and_set_theme_are_like_every_other_key() {
    for style in ["bars", "blocks", "mirror", "wave", "off"] {
        ok(&format!(":set viz={style}"), set("viz", style));
    }
    ok(":set theme=gruvbox", set("theme", "gruvbox"));
    ok(":set theme?", query("theme"));
    ok(":set viz?", query("viz"));
}

#[test]
fn theme_and_viz_shortcuts_set_the_key_or_open_its_picker_when_bare() {
    ok(":theme tokyonight", set("theme", "tokyonight"));
    ok(":theme dracula", set("theme", "dracula"));
    ok(":viz off", set("viz", "off"));
    ok(":theme", Command::OpenOptionPicker("theme".into()));
    ok(":viz  ", Command::OpenOptionPicker("viz".into()));
}

#[test]
fn viz_full_is_the_full_screen_not_a_style() {
    ok(":viz full", Command::VizFullScreen);
    ok(":theme full", set("theme", "full"));
    ok(":set viz=full", set("viz", "full"));
}

#[test]
fn set_accepts_any_key_and_value_which_are_checked_later() {
    ok(":set viz=sparkles", set("viz", "sparkles"));
    ok(":set theme=dark", set("theme", "dark"));
    ok(":set font=14", set("font", "14"));
    ok(":set density = compact", set("density", "compact"));
}

#[test]
fn set_with_a_question_mark_and_bare_set_are_queries() {
    ok(":set font?", query("font"));
    ok(":set font", query("font"));
    ok(":set viz?", query("viz"));
}

#[test]
fn set_all_ampersand_is_the_reset_command() {
    ok(":set all&", Command::ResetConfig);
}

#[test]
fn only_clear_goes_after_history() {
    ok(":history clear", Command::ClearHistory);
    unknown(":history");
    unknown(":history clear all");
    unknown(":history wipe");
}

#[test]
fn malformed_set_is_unknown() {
    unknown(":set");
    unknown(":set =14");
    unknown(":set ?");
    unknown(":set two words?");
}

#[test]
fn c_and_config_open_mode_c_but_its_internal_number_does_not() {
    ok(":c", Command::SwitchMode(CONFIG_MODE));
    ok(":config", Command::SwitchMode(CONFIG_MODE));
    unknown(&format!(":{CONFIG_MODE}"));
}

#[test]
fn library_commands_parse_with_no_arguments() {
    ok(":scan", Command::Scan);
    ok(":rescan", Command::Scan);
    ok(":add-folder", ADD_ROOT);
    ok(":sources", Command::ListRoots);
}

#[test]
fn library_handles_its_folders_and_alone_goes_to_the_mode() {
    ok(":library", Command::SwitchMode(4));
    ok(":library add", ADD_ROOT);
    ok(":library ls", Command::ListRoots);
    ok(":library rm 2", Command::RemoveRoot(2));
    error(":library rm x", "E474: Invalid argument: library rm x");
    error(":library rm", "E471: Argument required: library rm");
}

#[test]
fn queue_add_parses_but_queue_alone_or_with_another_word_does_not() {
    ok(":queue add", Command::QueueAddSelection);
    ok(":queue clear", Command::ClearQueue);
    unknown(":queue");
    unknown(":queue remove");
}

#[test]
fn relink_parses_alone() {
    ok(":relink", Command::Relink);
    error(":relink farol", "E474: Invalid argument: relink farol");
}

#[test]
fn w_parses_with_or_without_a_message() {
    ok(":w", write(None));
    ok(":w add Farol", write(Some("add Farol")));
}

#[test]
fn commit_is_w() {
    ok(":commit", write(None));
    ok(":commit noite calma", write(Some("noite calma")));
}

#[test]
fn branch_requires_a_name() {
    ok(
        ":branch road-trip",
        Command::CreateBranch("road-trip".into()),
    );
    unknown(":branch");
}

#[test]
fn co_takes_the_force_flag_from_the_trailing_bang() {
    ok(":co road-trip", checkout("road-trip", false));
    ok(":co! road-trip", checkout("road-trip", true));
    ok(":co a1f3c", checkout("a1f3c", false));
    unknown(":co");
}

#[test]
fn checkout_is_the_same_command_as_co() {
    for argument in [" mare-cheia", "! mare-cheia", " a1f3c"] {
        assert_eq!(
            parse(&format!(":co{argument}")),
            parse(&format!(":checkout{argument}"))
        );
    }
    ok(":checkout! mare-cheia", checkout("mare-cheia", true));
    unknown(":checkout");
}

#[test]
fn rm_and_log_parse_with_no_arguments() {
    ok(":rm", Command::RemoveSelected);
    ok(":log", Command::Log);
}

#[test]
fn diff_requires_a_name() {
    ok(":diff focus", Command::Diff("focus".into()));
    unknown(":diff");
}

#[test]
fn rename_requires_a_new_name() {
    ok(
        ":rename summer-mix",
        Command::RenamePlaylist("summer-mix".into()),
    );
    unknown(":rename");
}

#[test]
fn delete_requires_a_name_and_takes_the_force_flag_from_the_trailing_bang() {
    ok(":delete focus", delete("focus", false));
    ok(":delete! focus", delete("focus", true));
    unknown(":delete");
}

#[test]
fn mv_requires_up_or_down() {
    ok(":mv up", Command::MoveSelected(Direction::Up));
    ok(":mv down", Command::MoveSelected(Direction::Down));
    unknown(":mv");
    unknown(":mv sideways");
}

#[test]
fn add_to_requires_a_target() {
    ok(":add-to road-trip", Command::AddTo("road-trip".into()));
    ok(":add-to queue", Command::AddTo("queue".into()));
    unknown(":add-to");
}

#[test]
fn dup_requires_a_new_name() {
    ok(
        ":dup road-trip-copy",
        Command::DuplicatePlaylist("road-trip-copy".into()),
    );
    unknown(":dup");
}

#[test]
fn lyrics_opens_mode_6_like_the_number_does() {
    ok(":lyrics", Command::SwitchMode(6));
    ok(":6", Command::SwitchMode(6));
}

#[test]
fn lyrics_offset_is_relative_with_a_sign_and_absolute_without() {
    ok(
        ":lyrics offset +100",
        Command::LyricsOffset {
            ms: 100,
            relative: true,
        },
    );
    ok(
        ":lyrics offset -250",
        Command::LyricsOffset {
            ms: -250,
            relative: true,
        },
    );
    ok(
        ":lyrics offset 0",
        Command::LyricsOffset {
            ms: 0,
            relative: false,
        },
    );
    ok(
        ":lyrics offset 300ms",
        Command::LyricsOffset {
            ms: 300,
            relative: false,
        },
    );
}

#[test]
fn malformed_lyrics_commands_are_unknown() {
    unknown(":lyrics offset");
    unknown(":lyrics offset +abc");
    unknown(":lyrics karaoke");
}

#[test]
fn every_mode_opens_by_its_name_and_its_short_name() {
    let names: [(i32, &[&str]); 6] = [
        (1, &["home"]),
        (2, &["player"]),
        (3, &["playlist", "list"]),
        (4, &["library", "lib"]),
        (6, &["lyrics", "lyr"]),
        (CONFIG_MODE, &["config", "cfg"]),
    ];
    for (mode, words) in names {
        for word in words {
            ok(&format!(":{word}"), Command::SwitchMode(mode));
        }
    }
    ok("monitor", Command::Monitor);
    ok("mon", Command::Monitor);
    ok("stats", stats(None, None));
    ok("stat", stats(None, None));
}

#[test]
fn the_short_names_take_the_same_arguments_and_play_still_plays() {
    ok(":lib add", ADD_ROOT);
    assert_eq!(parse(":stat month"), parse(":stats month"));
    assert_eq!(parse(":lyr offset +100"), parse(":lyrics offset +100"));
    ok(":play", Command::Play);
    error(":home x", "E474: Invalid argument: home x");
}

#[test]
fn stats_and_its_arguments_parse() {
    ok(":stats", stats(None, None));
    ok(":stats week", stats(Some(StatsPeriod::Week), None));
    ok("stats month", stats(Some(StatsPeriod::Month), None));
    ok(":stats year", stats(Some(StatsPeriod::Year), None));
    ok(":stats   all ", stats(Some(StatsPeriod::All), None));
    ok(":stats top artists", stats(None, Some(StatsTop::Artists)));
    ok(":stats top albums", stats(None, Some(StatsTop::Albums)));
    ok(":stats top  tracks", stats(None, Some(StatsTop::Tracks)));
    ok(":8", Command::SwitchMode(8));
}

#[test]
fn bad_stats_arguments_are_vim_errors_not_unknown_commands() {
    error(
        ":stats fortnight",
        "E474: Invalid argument: stats fortnight",
    );
    error(":stats 2026", "E474: Invalid argument: stats 2026");
    error(
        ":stats week month",
        "E474: Invalid argument: stats week month",
    );
    error(
        ":stats top genres",
        "E474: Invalid argument: stats top genres",
    );
    error(
        ":stats top albums now",
        "E474: Invalid argument: stats top albums now",
    );
    error(":stats top", "E471: Argument required: stats top");
    unknown(":statz");
}

#[test]
fn monitor_and_kill_parse_and_bad_arguments_are_vim_errors() {
    ok(":monitor", Command::Monitor);
    ok(":7", Command::SwitchMode(7));
    ok(":kill 12", Command::Kill(12));
    ok("kill   12 ", Command::Kill(12));
    error(":kill", "E471: Argument required: kill");
    error(":kill scan", "E474: Invalid argument: kill scan");
    error(":kill -1", "E474: Invalid argument: kill -1");
    error(":kill 1 2", "E474: Invalid argument: kill 1 2");
    error(":monitor jobs", "E474: Invalid argument: monitor jobs");
}

#[test]
fn about_parses_alone() {
    ok(":about", Command::About);
    ok("about  ", Command::About);
    error(":about me", "E474: Invalid argument: about me");
}

#[test]
fn messages_help_wallpaper_and_lock_parse() {
    ok(":messages", Command::Messages);
    ok(":help", Command::Help);
    error(":help me", "E474: Invalid argument: help me");
    ok(":wallpaper pick", Command::PickWallpaper);
    error(":wallpaper", "E471: Argument required: wallpaper");
    error(":wallpaper mine", "E474: Invalid argument: wallpaper mine");
    ok(":lock", Command::Lock);
    ok(":unlock", Command::Unlock);
}

#[test]
fn import_takes_the_force_flag_from_the_trailing_bang() {
    ok(
        ":import",
        Command::Import {
            path: None,
            force: false,
        },
    );
    ok(
        ":import!",
        Command::Import {
            path: None,
            force: true,
        },
    );
    ok(":export", Command::Export { path: None });
}

// Only here.

#[test]
fn paths_keep_their_spaces() {
    let add = |path: &str| Command::AddRoot {
        path: Some(path.into()),
    };
    ok(":library add ~/music", add("~/music"));
    ok(":lib  add  ~/duas  pastas ", add("~/duas  pastas"));
    ok(":add-folder /srv/music", add("/srv/music"));
    error(":library adds", "E474: Invalid argument: library adds");
    ok(
        ":export ~/a b.zip",
        Command::Export {
            path: Some("~/a b.zip".into()),
        },
    );
    ok(
        ":import! ~/a b.zip",
        Command::Import {
            path: Some("~/a b.zip".into()),
            force: true,
        },
    );
}

#[test]
fn shutdown_parses_alone() {
    ok(":shutdown", Command::Shutdown);
    error(":shutdown now", "E474: Invalid argument: shutdown now");
}

/// What the Android code does but its tests don't say.
#[test]
fn details_of_the_android_grammar() {
    ok(":seek 1:5", Command::Seek { ms: 65_000 });
    for input in [
        ":seek 1:60",
        ":seek +1:20",
        ":seek 1:+2",
        ":seek 1:020",
        ":seek 1:20:00",
    ] {
        unknown(input);
    }
    ok(":play now", Command::Play);
    ok(":next!", Command::Next);
    unknown(":next!!");
    ok(
        ":lyrics offset 300 ms",
        Command::LyricsOffset {
            ms: 300,
            relative: false,
        },
    );
    unknown(":lyrics offset 1234567");
    unknown(":lyrics offset+100");
    ok(":set nick=", set("nick", ""));
    ok(":set nick=a=b", set("nick", "a=b"));
    error(":mon x", "E474: Invalid argument: monitor x");
    error(":lib x", "E474: Invalid argument: library x");
    error(":list x", "E474: Invalid argument: list x");
    error(
        ":kill 2147483648",
        "E474: Invalid argument: kill 2147483648",
    );
    unknown(":");
}

/// Android overflows here; a position that doesn't fit is just not a position.
#[test]
fn a_huge_seek_is_unknown() {
    unknown(":seek 99999999999999999999:00");
    unknown(":seek 18446744073709551615:00");
}

#[test]
fn library_play_takes_what_is_selected() {
    for line in [":library play", ":lib play"] {
        ok(line, Command::PlaySelection { force: false });
    }
    for line in [":library play!", ":lib play!", ":library! play"] {
        ok(line, Command::PlaySelection { force: true });
    }
    error(
        ":library play farol",
        "E474: Invalid argument: library play farol",
    );
}
