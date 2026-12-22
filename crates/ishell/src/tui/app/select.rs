// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The commands that act on what is selected, and the pickers they open.

use ishell_proto::command::call::{
    AddToArgs, Call, MoveArgs, PlayTracksArgs, QueueAddArgs, QueueItemArgs, RelinkArgs,
};
use ishell_proto::command::parser::Command;
use ishell_proto::daemon::MAX_LINE_BYTES;
use ishell_proto::error::IshellError;
use ishell_proto::event::Level;
use ishell_proto::jsonrpc::Response;
use ishell_proto::library::{Candidate, CandidatesParams, MissingTrack, Page, Track, fold};
use ishell_proto::method::{
    CommandRun, CommandRunParams, Empty, LibraryCandidates, LibraryIds, LibraryMissing,
    PlaylistList,
};
use ishell_view::library::Chosen;
use ishell_view::mode::Mode;
use ishell_view::picker::{Entry, Picker};
use ishell_view::words;

use super::{App, Asked, Purpose};
use crate::tui::line::CommandLine;

/// What to do with some tracks of the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Then {
    Add,
    Play {
        force: bool,
    },
    To(String),
    /// Adds them to the queue, and runs the line that makes a playlist of it.
    Branch(String),
}

/// What to do with a queue that was not saved, before something takes its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unsaved {
    /// `:w`
    Write,
    /// `:branch`, with a name that is typed.
    Branch,
    Discard,
    Cancel,
}

impl App {
    /// A command that only this side can complete.
    pub(super) fn run_on_selection(&mut self, line: &str, command: Command) {
        let nothing = format!("{line}: nada selecionado");
        let item = self.queue_item().map(|item| item.item_id.clone());
        let rev = self.queue_rev();
        match (command, item) {
            (Command::Relink, _) => self.relink(None),
            (Command::RemoveSelected, Some(item_id)) => {
                self.call(Call::Remove(QueueItemArgs { item_id, rev }), false);
            }
            (Command::MoveSelected(direction), Some(item_id)) => {
                let args = MoveArgs {
                    item_id,
                    rev,
                    direction,
                };
                self.call(Call::Move(args), false);
            }
            (Command::QueueAddSelection, _) => self.act_on(self.chosen(), Then::Add, nothing),
            (Command::AddTo(target), _) => self.act_on(self.chosen(), Then::To(target), nothing),
            // In the queue, what is selected already has its place: `enter` plays it there.
            (Command::PlaySelection { force }, _) if self.shell.modeline.mode == Mode::Library => {
                self.act_on(self.chosen(), Then::Play { force }, nothing);
            }
            _ => self.warn(nothing),
        }
    }

    fn act_on(&mut self, chosen: Option<Chosen>, then: Then, nothing: String) {
        match chosen {
            None => self.warn(nothing),
            Some(Chosen::All(params, _)) => {
                self.ask_or_say::<LibraryIds>(Asked::Ids(then), &params);
            }
            Some(Chosen::Track(tracks, at)) => {
                if matches!(then, Then::Play { .. }) {
                    let ids = tracks.into_iter().map(|track| track.recording_id);
                    self.with_tracks(ids.collect(), at as u32, then);
                } else {
                    self.with_tracks(vec![tracks[at].recording_id.clone()], 0, then);
                }
            }
        }
    }

    pub(super) fn answer_ids(&mut self, then: Then, response: Response) {
        match response.result::<LibraryIds>() {
            Ok(ids) => self.with_tracks(ids.recording_ids, 0, then),
            Err(error) => self.echo(error.message, Level::Error),
        }
    }

    fn with_tracks(&mut self, recording_ids: Vec<String>, start: u32, then: Then) {
        if recording_ids.is_empty() {
            return self.warn("não há nenhuma faixa aí");
        }
        // The daemon doesn't take a longer line. The quotes, the comma and the rest.
        let bytes: usize = recording_ids.iter().map(|id| id.len() + 3).sum();
        if bytes + 1024 > MAX_LINE_BYTES {
            let count = recording_ids.len();
            return self.warn(format!(
                "{count} faixas de uma vez é demais · tente por artista"
            ));
        }
        let add = |recording_ids| {
            Call::QueueAdd(QueueAddArgs {
                recording_ids,
                rev: None,
            })
        };
        match then {
            Then::Add => self.call(add(recording_ids), false),
            Then::To(target) => {
                let args = AddToArgs {
                    target,
                    recording_ids,
                    rev: None,
                };
                self.call(Call::AddTo(args), false);
            }
            Then::Play { force } => {
                let args = PlayTracksArgs {
                    recording_ids,
                    start,
                    force,
                };
                self.call(Call::PlayTracks(args), force);
            }
            Then::Branch(line) => {
                self.call(add(recording_ids), false);
                self.run(&line);
            }
        }
    }

    // `:co` and `:library play` when they would lose something.

    /// Nothing was done yet. The first entry loses nothing.
    pub(super) fn ask_to_save(&mut self, call: Call, reason: String) {
        let (title, force) = match &call {
            Call::Checkout(args) => (
                format!("co {}", args.target),
                format!("co! {}", args.target),
            ),
            Call::PlayTracks(_) => ("library play".to_owned(), "library play!".to_owned()),
            _ => return,
        };
        // `:w` has nowhere to save a loose queue.
        let loose = reason == IshellError::UnsavedQueue.to_string();
        let save = if loose {
            (
                "salvar antes numa playlist…",
                ":branch <nome>",
                Unsaved::Branch,
            )
        } else {
            ("salvar antes", ":w", Unsaved::Write)
        };
        let discard = format!(":{force}");
        let options = [
            save,
            ("descartar o que não foi salvo", &discard, Unsaved::Discard),
            ("cancelar", "", Unsaved::Cancel),
        ];
        let entries = options.iter().map(|(label, command, _)| Entry {
            label: (*label).to_owned(),
            command: (*command).to_owned(),
            ..Entry::default()
        });
        let mut picker = Picker::new(title, entries.collect()).short();
        picker.notes = vec![[reason, String::new()]];
        picker.keys = ["escolher", "cancelar"];
        let ways = options.iter().map(|(_, _, way)| *way).collect();
        self.open_picker(picker, Purpose::Unsaved(call, ways));
    }

    pub(super) fn settle_unsaved(&mut self, mut call: Call, way: Unsaved, command: &str) {
        match way {
            Unsaved::Write => self.save_before(command, call),
            Unsaved::Branch => {
                self.line = Some(CommandLine::new("branch "));
                self.after_branch = Some(call);
            }
            Unsaved::Discard => {
                match &mut call {
                    Call::Checkout(args) => args.force = true,
                    Call::PlayTracks(args) => args.force = true,
                    _ => return,
                }
                self.say(command);
                self.call(call, true);
            }
            Unsaved::Cancel => {}
        }
    }

    /// Runs the line that saves the queue and, only if it does, the call.
    pub(super) fn save_before(&mut self, line: &str, call: Call) {
        self.say(line);
        let params = CommandRunParams {
            line: Some(line.to_owned()),
            ..CommandRunParams::default()
        };
        self.ask_or_say::<CommandRun>(Asked::SaveBefore(call), &params);
    }

    // Adding to a playlist.

    pub(super) fn choose_playlist(&mut self) {
        match self.chosen() {
            Some(chosen) => {
                self.ask_or_say::<PlaylistList>(Asked::AddTo(chosen), &Empty {});
            }
            None => self.warn("adicionar a…: nada selecionado"),
        }
    }

    pub(super) fn show_playlists_for(&mut self, chosen: Chosen, response: Response) {
        let playlists = match response.result::<PlaylistList>() {
            Ok(list) => list.playlists,
            Err(error) => return self.echo(error.message, Level::Error),
        };
        let mut entries = vec![Entry {
            label: "fila (tocar depois)".to_owned(),
            command: ":add-to queue".to_owned(),
            ..Entry::default()
        }];
        let mut thens = vec![Some(Then::To("queue".to_owned()))];
        for playlist in playlists {
            let mark = if playlist.checked_out { "* " } else { "" };
            entries.push(Entry {
                label: format!("{mark}{}", playlist.name),
                detail: playlist.tracks.to_string(),
                command: format!(":add-to {}", playlist.name),
                ..Entry::default()
            });
            thens.push(Some(Then::To(playlist.name)));
        }
        entries.push(Entry {
            label: "+ nova playlist…".to_owned(),
            command: ":branch <nome>".to_owned(),
            ..Entry::default()
        });
        thens.push(None);
        let mut picker = Picker::new("adicionar a…", entries);
        picker.notes = match &chosen {
            Chosen::All(_, name) => vec![[name.clone(), String::new()]],
            Chosen::Track(tracks, at) => {
                let track = &tracks[*at];
                let about = about(track);
                let lines = [track.title.clone(), about].into_iter();
                let lines = lines.filter(|line| !line.is_empty());
                lines.map(|line| [line, String::new()]).collect()
            }
        };
        self.open_picker(picker, Purpose::AddTo(chosen, thens));
    }

    pub(super) fn add_to(&mut self, chosen: Chosen, then: Option<Then>, command: &str) {
        match then {
            Some(then) => {
                self.say(command);
                self.act_on(Some(chosen), then, String::new());
            }
            // The name is typed, and then it is a playlist of the queue with this in it.
            None => {
                self.line = Some(CommandLine::new("branch "));
                self.for_branch = Some(chosen);
            }
        }
    }

    pub(super) fn branch_with(&mut self, chosen: Chosen, line: String) {
        self.act_on(Some(chosen), Then::Branch(line), String::new());
    }

    // The missing tracks.

    /// Opens the picker of `:relink` or, for a track that is known, its candidates.
    pub(super) fn relink(&mut self, identity_id: Option<String>) {
        self.say("relink");
        let open = identity_id.is_some();
        self.ask_missing(identity_id, open, false);
    }

    /// `at` is selected or, with `open`, its candidates are shown.
    pub(super) fn ask_missing(&mut self, at: Option<String>, open: bool, after: bool) {
        let asked = Asked::Missing { at, open, after };
        self.ask_or_say::<LibraryMissing>(asked, &Page::first(Page::MAX_LIMIT));
    }

    pub(super) fn show_missing(
        &mut self,
        at: Option<&str>,
        open: bool,
        after: bool,
        response: Response,
    ) {
        let missing = match response.result::<LibraryMissing>() {
            Ok(list) => list.items,
            Err(error) => return self.fail_picker(error.message),
        };
        if missing.is_empty() {
            self.close_picker();
            // The echo of the last one that was done stays.
            if !after {
                self.echo(": relink · nenhuma faixa sumida", Level::Info);
            }
            return;
        }
        let is_it = |track: &MissingTrack| Some(track.identity_id.as_str()) == at;
        if open && let Some(track) = missing.iter().find(|track| is_it(track)) {
            return self.ask_candidates(track.clone());
        }
        let entries = missing.iter().map(|track| Entry {
            label: track.title.clone(),
            more: vec![
                [about_missing(track), String::new()],
                [words::whereabouts(track), words::candidates(track)],
            ],
            command: ":relink".to_owned(),
            current: is_it(track),
            ..Entry::default()
        });
        let mut picker = Picker::new("relink · faixas sumidas", entries.collect()).short();
        picker.keys = ["ver candidatos", "fechar"];
        self.open_picker(picker, Purpose::Missing(missing));
    }

    pub(super) fn ask_candidates(&mut self, track: MissingTrack) {
        let params = CandidatesParams {
            identity_id: track.identity_id.clone(),
        };
        self.ask_or_say::<LibraryCandidates>(Asked::Candidates(track), &params);
    }

    pub(super) fn show_candidates(&mut self, missing: MissingTrack, response: Response) {
        let candidates = match response.result::<LibraryCandidates>() {
            Ok(list) => list.candidates,
            Err(error) => return self.fail_picker(error.message),
        };
        let entries = candidates.iter().map(|candidate| {
            let path = candidate.path.as_ref();
            Entry {
                label: path.map_or(candidate.track.title.clone(), |path| {
                    self.shell.library.short(path)
                }),
                path: path.is_some(),
                more: vec![[
                    differences(&missing, candidate),
                    words::reason(candidate.reason).to_owned(),
                ]],
                command: ":relink".to_owned(),
                ..Entry::default()
            }
        });
        let entries: Vec<_> = entries.collect();
        let mut picker = Picker::new(format!("relink · {}", missing.title), entries).short();
        let about = about_missing(&missing);
        if !about.is_empty() {
            picker.notes.push([about, String::new()]);
        }
        if let Some(place) = &missing.place {
            let place = self.shell.library.short(place);
            picker.notes.push(["estava em ".to_owned(), place]);
        }
        picker.keys = ["religar", "voltar"];
        picker.nothing = "nenhum candidato na biblioteca";
        self.open_picker(picker, Purpose::Candidates(missing, candidates));
    }

    pub(super) fn relink_to(&mut self, missing: MissingTrack, candidate: &Candidate) {
        let args = RelinkArgs {
            identity_id: missing.identity_id,
            recording_id: candidate.track.recording_id.clone(),
        };
        self.call(Call::Relink(args), false);
    }

    /// Without the picker, the echo is in view.
    fn fail_picker(&mut self, message: String) {
        self.close_picker();
        self.echo(message, Level::Error);
    }
}

/// `Vela Norte · Costa Clara · 2:29`
fn about(track: &Track) -> String {
    let time = track.duration_ms.map(words::time);
    words::join([track.artist.clone(), track.album.clone(), time])
}

fn about_missing(track: &MissingTrack) -> String {
    let time = track.duration_ms.map(words::time);
    words::join([track.artist.clone(), track.album.clone(), time])
}

/// `mp3 160k`, and only what is not the same as in the track that is gone.
fn differences(missing: &MissingTrack, candidate: &Candidate) -> String {
    let track = &candidate.track;
    let bitrate = track.bitrate.map(|bitrate| format!("{bitrate}k"));
    let format: Vec<_> = [track.codec.clone(), bitrate]
        .into_iter()
        .flatten()
        .collect();
    let other = |new: Option<&String>, old: Option<&String>| {
        let text = |text: Option<&String>| fold(text.map_or("", String::as_str));
        new.filter(|_| text(new) != text(old)).cloned()
    };
    let time = track.duration_ms.map(words::time);
    let old_time = missing.duration_ms.map(words::time);
    words::join([
        (!format.is_empty()).then(|| format.join(" ")),
        time.filter(|time| Some(time) != old_time.as_ref()),
        // Without a path, the title is already there.
        other(
            candidate.path.is_some().then_some(&track.title),
            Some(&missing.title),
        ),
        other(track.artist.as_ref(), missing.artist.as_ref()),
        other(track.album.as_ref(), missing.album.as_ref()),
    ])
}
