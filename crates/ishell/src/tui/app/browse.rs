// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The library and the playlist: asks the daemon for what they show, and moves in them.

use ishell_proto::command::call::{Call, CheckoutArgs, PlayArgs, QueueItemArgs, SeekArgs};
use ishell_proto::config::options;
use ishell_proto::event::{QueueItem, Topic};
use ishell_proto::history::{RecentParams, TrackPlaysParams};
use ishell_proto::jsonrpc::Response;
use ishell_proto::library::{
    AlbumsParams, ArtistsParams, Cover, CoverParams, IdsParams, Listing, Page, SearchParams,
    TrackParams, TracksParams,
};
use ishell_proto::method::{
    Empty, HistoryRecent, HistoryTrack, LibraryAlbums, LibraryArtists, LibraryCover, LibraryFile,
    LibraryFolders, LibraryIds, LibrarySearch, LibraryTrack, LibraryTracks, PlaylistDiff,
    PlaylistList, PlaylistLog,
};
use ishell_proto::playlist::{Diff, DiffParams};
use ishell_view::bars::Connection;
use ishell_view::config;
use ishell_view::cover;
use ishell_view::library::{Chosen, Level, Place};
use ishell_view::mode::Mode;
use ishell_view::playlist::Focus;
use ishell_view::shelf::{Item, Shelf};
use ishell_view::words::time;

use super::{App, Asked, PAGE};
use crate::tui::keymap::Move;
use crate::tui::line::CommandLine;

/// As on Android.
const GONE: &str = "arquivo não está mais na biblioteca";

/// A list that comes in pages.
#[derive(Debug)]
struct Load<T> {
    /// The answer that is waited for. Any other is of a list that was left.
    request: Option<i64>,
    items: Vec<T>,
    /// It changed while it came.
    again: bool,
}

impl<T> Default for Load<T> {
    fn default() -> Self {
        Self {
            request: None,
            items: Vec::new(),
            again: false,
        }
    }
}

impl<T: Item> Load<T> {
    /// Takes an answer, and says from where to go on asking, if there is more.
    fn take(&mut self, id: i64, page: Listing<T>, shelf: &mut Shelf<T>) -> Option<u32> {
        if self.request != Some(id) {
            return None;
        }
        self.request = None;
        let more = !page.items.is_empty();
        self.items.extend(page.items);
        if more && self.items.len() < page.total as usize {
            return Some(self.items.len() as u32);
        }
        shelf.set(std::mem::take(&mut self.items));
        std::mem::take(&mut self.again).then_some(0)
    }
}

/// What is known, or was asked, of the two modes.
#[derive(Debug, Default)]
pub(super) struct Browse {
    artists: Load<ishell_proto::library::Artist>,
    albums: Load<ishell_proto::library::Album>,
    tracks: Load<ishell_proto::library::Track>,
    /// The folders changed while they were being asked for.
    folders_again: bool,
    /// The history changed while the last tracks were being asked for.
    pub(super) recent_again: bool,
    /// For which track, playlist or commit each was asked.
    current: Option<String>,
    current_plays: Option<String>,
    /// Its file, which only the monitor shows.
    file: Option<String>,
    plays: Option<String>,
    diff: Option<String>,
    /// A playlist or a commit to select when the lists come.
    wanted: Option<String>,
}

impl App {
    /// The screen of this mode is up to date from now on.
    pub(super) fn enter(&mut self, mode: Mode) {
        self.filtering = None;
        self.shell.lyrics.follow();
        self.shell.modeline.mode = mode;
        self.refresh();
    }

    /// Asks for what the mode shows that doesn't come in the events.
    pub(super) fn refresh(&mut self) {
        if self.shell.modeline.connection != Connection::Connected {
            return;
        }
        match self.shell.modeline.mode {
            Mode::Library => {
                if self.is_waiting(&Asked::Folders) {
                    self.browse.folders_again = true;
                } else {
                    self.ask::<LibraryFolders>(Asked::Folders, &Empty {});
                }
            }
            Mode::Playlist => {
                self.browse.diff = None;
                self.ask_playlists();
                self.ask::<PlaylistLog>(Asked::Commits, &Empty {});
            }
            // The daemon looks for the file again.
            Mode::Lyrics if self.granted.contains(&Topic::Lyrics) => {
                self.ask_state(vec![Topic::Lyrics]);
            }
            Mode::Home => {
                self.ask_recent();
                self.ask_playlists();
            }
            _ => {}
        }
    }

    pub(super) fn ask_playlists(&mut self) {
        self.ask::<PlaylistList>(Asked::Playlists, &Empty {});
    }

    /// The tracks that the queue of the home starts with.
    pub(super) fn ask_recent(&mut self) {
        if self.is_waiting(&Asked::Recent) {
            self.browse.recent_again = true;
        } else {
            // The current one may be among them, and is not one of the three.
            let params = RecentParams { limit: Some(4) };
            self.ask::<HistoryRecent>(Asked::Recent, &params);
        }
    }

    pub(super) fn history_changed(&mut self) {
        if self.shell.modeline.mode == Mode::Home {
            self.ask_recent();
        }
        self.browse.plays = None;
        self.browse.current_plays = None;
    }

    /// The tags of the current track, or its cover, may be others. What is known stays until
    /// the answer comes.
    pub(super) fn forget_current(&mut self) {
        self.browse.current = None;
        self.browse.current_plays = None;
        self.browse.file = None;
    }

    /// What was asked of a daemon that is gone.
    pub(super) fn forget_browse(&mut self) {
        self.browse = Browse::default();
    }

    /// Asks for what goes with the selected item, when it is another.
    pub(super) fn follow(&mut self) {
        if self.shell.modeline.connection != Connection::Connected {
            return;
        }
        self.follow_current();
        match self.shell.modeline.mode {
            Mode::Library => {
                let track = self.shell.library.track();
                let track = track.map(|track| track.recording_id.clone());
                if track.is_some() && track != self.browse.plays {
                    self.browse.plays.clone_from(&track);
                    let recording_id = track.unwrap_or_default();
                    let asked = Asked::Plays(recording_id.clone());
                    self.ask::<HistoryTrack>(asked, &TrackPlaysParams { recording_id });
                }
            }
            Mode::Playlist => {
                let target = self.shell.playlists.target().map(str::to_owned);
                if target.is_some() && target != self.browse.diff {
                    self.browse.diff.clone_from(&target);
                    let target = target.unwrap_or_default();
                    let asked = Asked::Shown(target.clone());
                    self.ask::<PlaylistDiff>(asked, &DiffParams { target });
                }
            }
            _ => {}
        }
    }

    /// Once for each track, whatever the mode: the next one that shows it has it ready. While
    /// an answer about it is coming, what changed waits.
    fn follow_current(&mut self) {
        let item = self.player.item.as_ref();
        let current = item.and_then(|item| item.recording_id.clone());
        let Some(id) = current else {
            self.browse.current = None;
            self.browse.current_plays = None;
            self.browse.file = None;
            return;
        };
        let params = || TrackParams {
            recording_id: id.clone(),
        };
        let (track, cover) = (Asked::Current(id.clone()), Asked::CurrentCover(id.clone()));
        let waiting = self.is_waiting(&track) || self.is_waiting(&cover);
        if self.browse.current.as_ref() != Some(&id) && !waiting {
            self.browse.current = Some(id.clone());
            self.ask::<LibraryTrack>(track, &params());
            let params = CoverParams {
                recording_id: id.clone(),
                side: Some(if self.has_pictures {
                    Cover::MOST
                } else {
                    cover::SIDE
                }),
            };
            self.ask::<LibraryCover>(cover, &params);
        }
        let file = Asked::File(id.clone());
        let is_shown = self.shell.modeline.mode == Mode::Monitor;
        if is_shown && self.browse.file.as_ref() != Some(&id) && !self.is_waiting(&file) {
            self.browse.file = Some(id.clone());
            self.ask::<LibraryFile>(file, &params());
        }
        let plays = Asked::CurrentPlays(id.clone());
        if self.browse.current_plays.as_ref() != Some(&id) && !self.is_waiting(&plays) {
            self.browse.current_plays = Some(id.clone());
            self.ask::<HistoryTrack>(plays, &TrackPlaysParams { recording_id: id });
        }
    }

    /// Asks for a list again or, if it is already coming, for later.
    fn load(&mut self, level: Level) {
        let browse = &mut self.browse;
        let (waiting, again) = match level {
            Level::Folders => return,
            Level::Artists => (browse.artists.request, &mut browse.artists.again),
            Level::Albums => (browse.albums.request, &mut browse.albums.again),
            Level::Tracks => (browse.tracks.request, &mut browse.tracks.again),
        };
        if waiting.is_some() {
            *again = true;
        } else {
            self.ask_page(level, 0);
        }
    }

    fn ask_page(&mut self, level: Level, offset: u32) {
        let page = Page {
            offset,
            limit: Some(Page::MAX_LIMIT),
        };
        let library = &self.shell.library;
        let folder = library.folder().map(str::to_owned);
        let artist = library.artist().to_owned();
        let asked = Asked::List(level);
        match level {
            Level::Folders => {}
            Level::Artists => {
                let params = ArtistsParams { folder, page };
                let id = self.ask::<LibraryArtists>(asked, &params);
                self.browse.artists.request = Some(id);
            }
            Level::Albums => {
                let params = AlbumsParams {
                    artist,
                    folder,
                    page,
                };
                let id = self.ask::<LibraryAlbums>(asked, &params);
                self.browse.albums.request = Some(id);
            }
            Level::Tracks => {
                let params = TracksParams {
                    artist,
                    album: library.album().map(str::to_owned),
                    folder,
                    page,
                };
                let id = self.ask::<LibraryTracks>(asked, &params);
                self.browse.tracks.request = Some(id);
            }
        }
    }

    fn search(&mut self) {
        let query = self.shell.library.filter().trim().to_owned();
        if query.is_empty() {
            return;
        }
        let params = SearchParams {
            query: query.clone(),
            page: Page::first(Page::MAX_LIMIT),
        };
        self.ask::<LibrarySearch>(Asked::Found(query), &params);
    }

    pub(super) fn answer_folders(&mut self, response: Response) {
        if let Ok(list) = response.result::<LibraryFolders>() {
            self.shell.library.set_folders(list.folders);
            for level in [Level::Artists, Level::Albums, Level::Tracks] {
                if self.shell.library.passes(level) {
                    self.load(level);
                }
            }
            self.search();
        }
        if std::mem::take(&mut self.browse.folders_again) {
            self.refresh();
        }
    }

    pub(super) fn answer_list(&mut self, level: Level, id: i64, response: Response) {
        let (browse, library) = (&mut self.browse, &mut self.shell.library);
        let next = match level {
            Level::Folders => return,
            Level::Artists => response
                .result::<LibraryArtists>()
                .map(|page| browse.artists.take(id, page, &mut library.artists)),
            Level::Albums => response
                .result::<LibraryAlbums>()
                .map(|page| browse.albums.take(id, page, &mut library.albums)),
            Level::Tracks => response
                .result::<LibraryTracks>()
                .map(|page| browse.tracks.take(id, page, &mut library.tracks)),
        };
        if matches!(next, Ok(None | Some(0))) {
            library.reach(level);
        }
        library.settle();
        match next {
            Ok(Some(offset)) => self.ask_page(level, offset),
            Ok(None) => library.known |= level == library.level(),
            Err(error) => {
                self.drop_load(level);
                self.echo(error.message, ishell_proto::event::Level::Error);
            }
        }
    }

    fn drop_load(&mut self, level: Level) {
        match level {
            Level::Folders => {}
            Level::Artists => self.browse.artists = Load::default(),
            Level::Albums => self.browse.albums = Load::default(),
            Level::Tracks => self.browse.tracks = Load::default(),
        }
    }

    pub(super) fn answer_found(&mut self, query: &str, response: Response) {
        let library = &mut self.shell.library;
        if library.filter().trim() == query
            && let Ok(found) = response.result::<LibrarySearch>()
        {
            library.set_found(found.items);
        }
    }

    /// The diff that goes with the selected playlist or commit. One that can't be made is
    /// not shown: the other pane already has the name.
    pub(super) fn answer_shown(&mut self, target: String, response: Response) {
        let diff = response.result::<PlaylistDiff>().ok();
        self.shell.playlists.diff = diff.map(|diff| (target, diff));
    }

    /// `:diff nome` and `:log` show what they answer in the mode of the playlist.
    pub(super) fn show_playlists(&mut self, diff: Option<(String, Diff)>) {
        self.enter(Mode::Playlist);
        self.shell.playlists.set_filter("");
        match diff {
            Some((target, diff)) => {
                self.shell.playlists.diff = Some((target.clone(), diff));
                self.browse.wanted = Some(target);
                self.reach();
            }
            None if self.shell.playlists.has_commits() => {
                self.shell.playlists.focus = Focus::Commits;
            }
            None => {}
        }
    }

    /// Selects what is wanted, once it is in one of the lists.
    pub(super) fn reach(&mut self) {
        let Some(wanted) = self.browse.wanted.take() else {
            return;
        };
        let playlists = &mut self.shell.playlists;
        let mut named = playlists.playlists.items().iter();
        let mut commits = playlists.commits.items().iter();
        if named.any(|playlist| playlist.name == wanted) {
            playlists.focus = Focus::Playlists;
            let is = |playlist: &ishell_proto::playlist::Playlist| playlist.name == wanted;
            playlists.playlists.select(is);
        } else if commits.any(|commit| commit.short == wanted) {
            playlists.focus = Focus::Commits;
            playlists.commits.select(|commit| commit.short == wanted);
        } else {
            self.browse.wanted = Some(wanted);
        }
    }

    // The keys.

    pub(super) fn go(&mut self, to: Move) {
        let mode = self.shell.modeline.mode;
        if mode == Mode::Home {
            return self.go_to_pane(to);
        }
        // The last screen may be older than what the daemon said since then.
        let position = self.position(self.shell.now_ms);
        let (library, playlists) = (&mut self.shell.library, &mut self.shell.playlists);
        let rows = match to {
            Move::Down => 1,
            Move::Up => -1,
            Move::PageDown => PAGE,
            Move::PageUp => -PAGE,
            Move::First => isize::MIN,
            Move::Last => isize::MAX,
            Move::Back if mode == Mode::Library => return library.back(),
            Move::Back if mode == Mode::Lyrics => return self.shell.lyrics.follow(),
            Move::Back if matches!(mode, Mode::Stats | Mode::Config) => return,
            Move::Back => return playlists.set_filter(""),
            Move::NextPane | Move::PreviousPane if mode == Mode::Library => {
                return library.next_pane();
            }
            Move::NextPane | Move::PreviousPane if mode == Mode::Stats => {
                return self.shell.stats.next_pane(to == Move::PreviousPane);
            }
            Move::NextPane | Move::PreviousPane if mode == Mode::Config => return,
            Move::NextPane | Move::PreviousPane => {
                return playlists.next_pane(to == Move::PreviousPane);
            }
        };
        match mode {
            Mode::Library => library.step(rows),
            Mode::Playlist => playlists.step(rows),
            Mode::Lyrics => self.shell.lyrics.step(rows, position),
            Mode::Stats => self.shell.stats.step(rows),
            Mode::Config => self.shell.config.step(rows),
            _ => {}
        }
    }

    /// To another pane of the home, of the ones that are on the screen.
    fn go_to_pane(&mut self, to: Move) {
        let focus = self.shell.focus;
        let at = self.doors.iter().position(|door| Some(door.block) == focus);
        let last = self.doors.len().checked_sub(1);
        let next = match (to, at) {
            (Move::NextPane, Some(at)) if Some(at) != last => Some(at + 1),
            (Move::NextPane, _) => Some(0),
            (Move::PreviousPane, Some(at)) if at > 0 => Some(at - 1),
            (Move::PreviousPane, _) => last,
            (Move::Back, _) => None,
            _ => return,
        };
        self.shell.focus = next.and_then(|at| Some(self.doors.get(at)?.block));
    }

    /// The main thing to do with what is selected.
    pub(super) fn open(&mut self) {
        match self.shell.modeline.mode {
            Mode::Home => {
                let focus = self.shell.focus;
                // One that went away opens nothing.
                if let Some(door) = self.doors.iter().find(|door| Some(door.block) == focus) {
                    self.go_through(door.block);
                }
            }
            Mode::Library => {
                if self.shell.library.track().is_some() {
                    self.run("library play");
                } else if self.shell.library.open() {
                    let level = self.shell.library.level();
                    // What was coming was of another.
                    for level in [Level::Artists, Level::Albums, Level::Tracks] {
                        if level >= self.shell.library.level() {
                            self.drop_load(level);
                        }
                    }
                    self.load(level);
                }
            }
            Mode::Playlist => {
                if let Some(target) = self.shell.playlists.target() {
                    let line = format!("co {target}");
                    let args = CheckoutArgs {
                        target: target.to_owned(),
                        force: false,
                    };
                    self.say(&line);
                    self.call(Call::Checkout(args), false);
                } else if let Some(item) = self.queue_item().cloned() {
                    self.open_item(&item);
                }
            }
            Mode::Lyrics => self.seek_to_line(),
            Mode::Stats => match self.shell.stats.place() {
                Some(place) => {
                    self.ask_or_say::<LibraryFolders>(Asked::FoldersOf(place), &Empty {})
                }
                None if self.shell.stats.focused().is_some() => self.warn(GONE),
                None => {}
            },
            Mode::Config => self.change_selected(),
            _ => {}
        }
    }

    /// What is selected in the config: a list of its values or, for a text, a line to type it.
    fn change_selected(&mut self) {
        let line = match self.shell.config.selected() {
            Some(config::Item::Key(entry)) if !entry.used => {
                let text = entry.warning.clone();
                let text = text.unwrap_or_else(|| format!("{}: só no Android", entry.key));
                return self.warn(text);
            }
            Some(config::Item::Key(entry)) if options(&entry.key).is_empty() => {
                let line = format!("set {}={}", entry.key, entry.value);
                self.line = Some(CommandLine::new(line));
                return;
            }
            Some(config::Item::Key(entry)) => format!("set {}", entry.key),
            Some(config::Item::ClearHistory) => "history clear".to_owned(),
            Some(config::Item::Reset) => "set all&".to_owned(),
            None => return,
        };
        self.run(&line);
    }

    /// The library opens at the place, in the first folder that has it. It may have left the library
    /// and still be in the history.
    pub(super) fn answer_folders_of(&mut self, place: Place, response: Response) {
        match response.result::<LibraryFolders>() {
            Ok(list) if list.folders.len() > 1 => {
                let folders = list.folders.into_iter().map(|folder| Some(folder.path));
                self.look_in(place, folders.collect());
            }
            Ok(_) => self.look_in(place, vec![None]),
            Err(error) => self.echo(error.message, ishell_proto::event::Level::Error),
        }
    }

    fn look_in(&mut self, place: Place, folders: Vec<Option<String>>) {
        let Some(folder) = folders.first() else {
            return self.warn(GONE);
        };
        let params = IdsParams {
            folder: folder.clone(),
            artist: Some(place.artist.clone()),
            album: place.album.clone(),
        };
        self.ask::<LibraryIds>(Asked::IsIn(place, folders), &params);
    }

    pub(super) fn answer_is_in(
        &mut self,
        place: Place,
        mut folders: Vec<Option<String>>,
        response: Response,
    ) {
        // Whoever left meanwhile stays where they are.
        if self.shell.modeline.mode != Mode::Stats {
            return;
        }
        let ids = match response.result::<LibraryIds>() {
            Ok(ids) => ids.recording_ids,
            Err(error) => {
                return self.echo(error.message, ishell_proto::event::Level::Error);
            }
        };
        let folder = folders.remove(0);
        let has_it = match &place.recording_id {
            Some(id) => ids.contains(id),
            None => !ids.is_empty(),
        };
        if !has_it {
            return self.look_in(place, folders);
        }
        // What was coming was of another.
        for level in [Level::Artists, Level::Albums, Level::Tracks] {
            self.drop_load(level);
        }
        self.shell.library.reveal(folder, place);
        self.shell.echo = None;
        self.enter(Mode::Library);
    }

    /// Goes to the selected line, and follows the track from there.
    fn seek_to_line(&mut self) {
        let lyrics = &mut self.shell.lyrics;
        let state = lyrics.state();
        let line = lyrics.selected();
        let Some((line, position)) = line.and_then(|line| {
            let at = state.lines.get(line)?.at_ms?;
            Some((at, i64::try_from(state.position_of(line)?).ok()?))
        }) else {
            return;
        };
        lyrics.follow();
        self.say(&format!("seek {}", time(line)));
        let args = SeekArgs {
            position_ms: position,
            relative: false,
        };
        self.call(Call::Seek(args), false);
    }

    fn open_item(&mut self, item: &QueueItem) {
        if item.recording_id.is_none() {
            return self.relink(item.identity_id.clone());
        }
        let item = QueueItemArgs {
            item_id: item.item_id.clone(),
            rev: self.queue_rev(),
        };
        self.say("play");
        self.call(Call::Play(PlayArgs { item: Some(item) }), false);
    }

    /// The selected item of the queue, when the keys are on it.
    pub(super) fn queue_item(&self) -> Option<&QueueItem> {
        let playlists = &self.shell.playlists;
        let here = self.shell.modeline.mode == Mode::Playlist && playlists.focus == Focus::Queue;
        playlists.queue.selected().filter(|_| here)
    }

    pub(super) fn queue_rev(&self) -> u64 {
        self.revs.get(&Topic::Queue).copied().unwrap_or_default()
    }

    /// What the commands of the library act on.
    pub(super) fn chosen(&self) -> Option<Chosen> {
        if self.shell.modeline.mode == Mode::Library {
            return self.shell.library.chosen();
        }
        let item = self.queue_item()?;
        let track = ishell_proto::library::Track {
            recording_id: item.recording_id.clone()?,
            title: item.title.clone(),
            artist: item.artist.clone(),
            album: item.album.clone(),
            duration_ms: item.duration_ms,
            ..Default::default()
        };
        Some(Chosen::Track(vec![track], 0))
    }

    // The filter.

    pub(super) fn start_filter(&mut self) {
        let filter = match self.shell.modeline.mode {
            Mode::Library => self.shell.library.filter(),
            Mode::Playlist => self.shell.playlists.filter(),
            _ => return,
        };
        self.filtering = Some(CommandLine::new(filter));
    }

    pub(super) fn set_filter(&mut self, filter: &str) {
        match self.shell.modeline.mode {
            Mode::Library if self.shell.library.filter() != filter => {
                self.shell.library.set_filter(filter);
                self.search();
            }
            Mode::Playlist => self.shell.playlists.set_filter(filter),
            _ => {}
        }
    }
}
