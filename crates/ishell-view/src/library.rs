// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The library: folders, artists, albums and tracks, each inside the one before.
//!
//! What is in it comes from the daemon. Here is where the user is, and how it is drawn.

use std::collections::HashSet;

use ishell_proto::history::TrackPlays;
use ishell_proto::library::{Album, AlbumTitle, Artist, Folder, IdsParams, Track, fold};

use crate::home::Area;
use crate::list::{Block, Highlight, Row, stack};
use crate::pane::NARROWEST;
use crate::screen::Stage;
use crate::shelf::{Item, Shelf};
use crate::text::{Placed, span};
use crate::theme::Token;
use crate::words::{count, join, plays, time, without_artist};

const UNKNOWN_ALBUM: &str = "unknown album";
const UNKNOWN_ARTIST: &str = "unknown artist";

impl Item for Folder {
    fn is(&self, other: &Self) -> bool {
        self.path == other.path
    }

    fn text(&self) -> String {
        self.path.clone()
    }
}

impl Item for Artist {
    fn is(&self, other: &Self) -> bool {
        self.name == other.name
    }

    fn text(&self) -> String {
        self.name.clone()
    }
}

impl Item for Album {
    fn is(&self, other: &Self) -> bool {
        self.title == other.title
    }

    fn text(&self) -> String {
        album_name(self.title.as_ref()).to_owned()
    }
}

impl Item for Track {
    fn is(&self, other: &Self) -> bool {
        self.recording_id == other.recording_id
    }

    fn text(&self) -> String {
        format!("{} {}", self.title, self.artist.as_deref().unwrap_or(""))
    }
}

fn album_name(title: Option<&String>) -> &str {
    title.map_or(UNKNOWN_ALBUM, String::as_str)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Only with more than one folder.
    Folders,
    #[default]
    Artists,
    Albums,
    Tracks,
}

/// What a command of the library acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chosen {
    /// A track among others: which ones, and where it is.
    Track(Vec<Track>, usize),
    /// Everything that is there, and its name.
    All(IdsParams, String),
}

/// Where something of the library is, by the names that who asks for it has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    pub artist: String,
    /// Without it, the place is the artist.
    pub album: Option<AlbumTitle>,
    /// Without it, the place is the album.
    pub recording_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Library {
    /// What `~` is in a path.
    pub home: Option<String>,
    /// The daemon has answered what the open list has.
    pub known: bool,
    level: Level,
    folder: Option<String>,
    artist: String,
    album: Option<String>,
    /// The artist has no album with a name: from it, straight to the tracks.
    no_albums: bool,
    pub folders: Shelf<Folder>,
    pub artists: Shelf<Artist>,
    pub albums: Shelf<Album>,
    pub tracks: Shelf<Track>,
    /// What the whole library has with the words of the filter, but not what the open list
    /// already shows.
    found: Shelf<Track>,
    /// The same, with everything.
    results: Vec<Track>,
    filter: String,
    /// The keys act on what was found, and not on the open list.
    in_found: bool,
    /// Of the track in the preview, by its id.
    pub plays: Option<(String, TrackPlays)>,
    /// What to select in the lists as they come.
    wanted: Option<Place>,
}

impl Library {
    pub fn level(&self) -> Level {
        self.level
    }

    pub fn folder(&self) -> Option<&str> {
        self.folder.as_deref()
    }

    pub fn artist(&self) -> &str {
        &self.artist
    }

    pub fn album(&self) -> Option<&str> {
        self.album.as_deref()
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Whether the level is on the way to the open one.
    pub fn passes(&self, level: Level) -> bool {
        level <= self.level && !(level == Level::Albums && self.no_albums)
    }

    /// The folders of the library. With more than one, they are the first list.
    pub fn set_folders(&mut self, folders: Vec<Folder>) {
        let gone = |path: &String| !folders.iter().any(|folder| folder.path == *path);
        let several = folders.len() > 1;
        let lost = self.folder.as_ref().is_some_and(gone);
        if several && (lost || self.folder.is_none()) {
            self.go(Level::Folders);
        } else if !several && (self.folder.take().is_some() || self.level == Level::Folders) {
            self.go(Level::Artists);
        }
        self.known |= folders.is_empty();
        self.folders.set(folders);
    }

    /// Opens a list, empty until it comes. The ones after it are over.
    fn go(&mut self, level: Level) {
        self.set_filter("");
        self.wanted = None;
        self.level = level;
        self.known = level == Level::Folders;
        if level <= Level::Folders {
            self.folder = None;
            self.artists.clear();
        }
        if level <= Level::Artists {
            self.albums.clear();
        }
        if level <= Level::Albums {
            self.tracks.clear();
        }
    }

    /// Filters the open list. What was found in the library comes later.
    pub fn set_filter(&mut self, filter: &str) {
        filter.clone_into(&mut self.filter);
        // What the open list stops showing is not of the new filter: it doesn't go to the
        // search while the answer comes.
        self.results = self.found.items().to_vec();
        match self.level {
            Level::Folders => self.folders.filter(filter),
            Level::Artists => self.artists.filter(filter),
            Level::Albums => self.albums.filter(filter),
            Level::Tracks => self.tracks.filter(filter),
        }
        if filter.trim().is_empty() {
            self.results.clear();
            self.found.clear();
        }
        self.leave_out();
        self.in_found &= self.is_empty();
    }

    /// What the library has with the words of the filter.
    pub fn set_found(&mut self, results: Vec<Track>) {
        self.results = results;
        self.settle();
    }

    /// After the open list or the search change: takes from one what is in the other. The
    /// keys go to the search when the filter left nothing in the open list.
    pub fn settle(&mut self) {
        self.leave_out();
        self.in_found |= self.is_empty() && !self.found.is_empty();
    }

    fn leave_out(&mut self) {
        // The other lists have no tracks.
        let shown = if self.level == Level::Tracks {
            self.tracks.len()
        } else {
            0
        };
        let shown = (0..shown).filter_map(|at| self.tracks.get(at));
        let shown: HashSet<&str> = shown.map(|track| &*track.recording_id).collect();
        let others = self.results.iter();
        let others = others.filter(|track| !shown.contains(&*track.recording_id));
        self.found.set(others.cloned().collect());
        self.in_found &= !self.found.is_empty();
    }

    fn is_empty(&self) -> bool {
        match self.level {
            Level::Folders => self.folders.is_empty(),
            Level::Artists => self.artists.is_empty(),
            Level::Albums => self.albums.is_empty(),
            Level::Tracks => self.tracks.is_empty(),
        }
    }

    /// The keys go to the other list, if there is one.
    pub fn next_pane(&mut self) {
        self.in_found = !self.in_found && !self.found.is_empty();
    }

    pub fn step(&mut self, rows: isize) {
        self.wanted = None;
        match self.level {
            _ if self.in_found => self.found.step(rows),
            Level::Folders => self.folders.step(rows),
            Level::Artists => self.artists.step(rows),
            Level::Albums => self.albums.step(rows),
            Level::Tracks => self.tracks.step(rows),
        }
    }

    /// Opens what is selected. A track is not opened: `false`.
    pub fn open(&mut self) -> bool {
        if self.in_found {
            return false;
        }
        match self.level {
            Level::Folders => {
                if let Some(folder) = self.folders.selected() {
                    let path = folder.path.clone();
                    self.artists.clear();
                    self.go(Level::Artists);
                    self.folder = Some(path);
                }
            }
            Level::Artists => {
                if let Some(artist) = self.artists.selected() {
                    self.artist.clone_from(&artist.name);
                    self.no_albums = artist.albums == 0;
                    self.album = None;
                    self.albums.clear();
                    self.tracks.clear();
                    self.go(if self.no_albums {
                        Level::Tracks
                    } else {
                        Level::Albums
                    });
                }
            }
            Level::Albums => {
                if let Some(album) = self.albums.selected() {
                    self.album.clone_from(&album.title);
                    self.tracks.clear();
                    self.go(Level::Tracks);
                }
            }
            Level::Tracks => return false,
        }
        true
    }

    /// Opens the list that has it, where it is selected when the lists come. `folder` is only for
    /// a library with more than one.
    pub fn reveal(&mut self, folder: Option<String>, place: Place) {
        // Nothing of the lists that were open.
        self.go(Level::Folders);
        self.level = match place {
            Place { album: None, .. } => Level::Artists,
            Place {
                recording_id: None, ..
            } => Level::Albums,
            _ => Level::Tracks,
        };
        self.known = false;
        self.folder = folder;
        self.no_albums = false;
        self.artist.clone_from(&place.artist);
        let album = place.album.as_ref();
        self.album = album.and_then(|album| album.title.clone());
        self.wanted = Some(place);
    }

    /// Selects what is wanted in a list that came.
    pub fn reach(&mut self, level: Level) {
        let Some(place) = &self.wanted else {
            return;
        };
        // An answer that came for another list left it as it was.
        let is_empty = match level {
            Level::Folders => true,
            Level::Artists => self.artists.is_empty(),
            Level::Albums => self.albums.is_empty(),
            Level::Tracks => self.tracks.is_empty(),
        };
        if is_empty {
            return;
        }
        match level {
            Level::Folders => {}
            Level::Artists => {
                let is = |artist: &Artist| same(&artist.name, &place.artist);
                if let Some(artist) = self.artists.items().iter().find(|artist| is(artist)) {
                    // As the library spells it.
                    self.artist.clone_from(&artist.name);
                    self.no_albums = artist.albums == 0;
                }
                self.artists.select(is);
            }
            Level::Albums => {
                let wanted = place
                    .album
                    .as_ref()
                    .and_then(|album| album.title.as_deref());
                self.albums.select(|album| match (&album.title, wanted) {
                    (Some(one), Some(other)) => same(one, other),
                    (one, other) => one.is_none() && other.is_none(),
                });
                if let Some(album) = self.albums.selected().filter(|_| wanted.is_some()) {
                    self.album.clone_from(&album.title);
                }
            }
            Level::Tracks => {
                let wanted = place.recording_id.as_ref();
                self.tracks
                    .select(|track| Some(&track.recording_id) == wanted);
            }
        }
        // The last one. From here on, the lists follow the user.
        if level == self.level {
            self.wanted = None;
        }
    }

    /// The level that the open one came from.
    fn before(&self) -> Option<Level> {
        match self.level {
            Level::Tracks if !self.no_albums => Some(Level::Albums),
            Level::Tracks | Level::Albums => Some(Level::Artists),
            Level::Artists if self.folder.is_some() => Some(Level::Folders),
            Level::Artists | Level::Folders => None,
        }
    }

    /// Out of the filter or, without one, back to the list before.
    pub fn back(&mut self) {
        if !self.filter.is_empty() {
            return self.set_filter("");
        }
        if let Some(level) = self.before() {
            self.go(level);
            self.known = true;
        }
    }

    /// The track that is selected, if it is one.
    pub fn track(&self) -> Option<&Track> {
        match self.level {
            _ if self.in_found => self.found.selected(),
            Level::Tracks => self.tracks.selected(),
            _ => None,
        }
    }

    pub fn chosen(&self) -> Option<Chosen> {
        if let Some(track) = self.track() {
            // The filter only helps to find one: the others play too.
            let shelf = if self.in_found {
                &self.found
            } else {
                &self.tracks
            };
            let at = shelf.items().iter().position(|other| other.is(track))?;
            return Some(Chosen::Track(shelf.items().to_vec(), at));
        }
        let folder = self.folder.clone();
        let (ids, name) = match self.level {
            _ if self.in_found => return None,
            Level::Folders => {
                let path = self.folders.selected()?.path.clone();
                let ids = IdsParams {
                    folder: Some(path.clone()),
                    ..IdsParams::default()
                };
                (ids, self.short(&path))
            }
            Level::Artists => {
                let name = self.artists.selected()?.name.clone();
                let ids = IdsParams {
                    folder,
                    artist: Some(name.clone()),
                    album: None,
                };
                (ids, name)
            }
            Level::Albums => {
                let title = self.albums.selected()?.title.clone();
                let name = album_name(title.as_ref()).to_owned();
                let ids = IdsParams {
                    folder,
                    artist: Some(self.artist.clone()),
                    album: Some(AlbumTitle { title }),
                };
                (ids, name)
            }
            Level::Tracks => return None,
        };
        Some(Chosen::All(ids, name))
    }

    /// `~/music`
    pub fn short(&self, path: &str) -> String {
        let inside = self
            .home
            .as_deref()
            .and_then(|home| path.strip_prefix(home));
        match inside.filter(|rest| rest.is_empty() || rest.starts_with('/')) {
            Some(rest) => format!("~{rest}"),
            None => path.to_owned(),
        }
    }

    /// `~/music/Vela Norte/Costa Clara`: where this is.
    fn crumb(&self) -> [String; 2] {
        let only = || self.folders.items().first().map(|folder| &folder.path);
        let folder = self.folder.as_ref().or_else(only);
        let folder = folder.filter(|_| self.level > Level::Folders);
        let folder = folder.map_or("library".to_owned(), |path| self.short(path));
        let mut rest = String::new();
        if self.level >= Level::Albums {
            rest = format!("/{}", self.artist);
        }
        if self.level >= Level::Tracks && !self.no_albums {
            rest = format!("{rest}/{}", album_name(self.album.as_ref()));
        }
        [folder, rest]
    }

    pub fn draw(&self, area: Area, stage: &Stage) -> Vec<Placed> {
        let look = stage.look;
        let Some(room) = area.height.checked_sub(1).filter(|_| area.width > 0) else {
            return Vec::new();
        };
        if self.folders.items().is_empty() {
            return if self.known {
                nothing(area, stage)
            } else {
                Vec::new()
            };
        }
        let [folder, rest] = self.crumb();
        let whole = format!("{folder}{rest}");
        let crumb = if (look.measure)(&whole) > area.width {
            vec![span(look.tail(&whole, area.width), Token::Accent)]
        } else {
            vec![span(folder, Token::Dim), span(rest, Token::Accent)]
        };
        let mut placed = vec![Placed {
            x: area.x,
            y: area.y,
            line: crumb,
        }];

        let mut open = self.list(self.level, self.highlight(false), stage);
        if !self.filter.is_empty() {
            open.corner = format!("/{}", self.filter);
        }
        let before = self
            .before()
            .map(|level| self.list(level, Highlight::Open, stage));
        let found = (!self.found.is_empty()).then(|| {
            let corner = self.found.items().len().to_string();
            let track = |at| {
                self.found
                    .get(at)
                    .map(|track| track_row(track, None, stage))
            };
            let list = list(
                "search",
                &self.found,
                self.highlight(true),
                true,
                stage,
                track,
            );
            list.corner(corner)
        });
        let preview = self.preview(stage);
        let columns: Vec<Vec<Block>> = match (stage.columns, found) {
            (3, Some(found)) => vec![vec![open], vec![found], preview.into_iter().collect()],
            (2, Some(found)) => vec![vec![open], [found].into_iter().chain(preview).collect()],
            (_, Some(found)) => {
                let first = if self.in_found { found } else { open };
                vec![[first].into_iter().chain(preview).collect()]
            }
            (3, None) => vec![
                before.into_iter().collect(),
                vec![open],
                preview.into_iter().collect(),
            ],
            (2, None) => vec![
                before.into_iter().collect(),
                [open].into_iter().chain(preview).collect(),
            ],
            (_, None) => vec![[open].into_iter().chain(preview).collect()],
        };
        // The first list starts on the left: there is nothing before it.
        let columns = columns.into_iter().filter(|column| !column.is_empty());
        let widths = self.widths(area, room, stage);
        let mut x = area.x;
        for (blocks, width) in columns.zip(widths) {
            let column = Area {
                x,
                y: area.y + 1,
                width,
                height: room,
            };
            placed.extend(stack(blocks, column, look));
            x += width + stage.gap;
        }
        placed
    }

    /// The columns are all the same, but the ones with tracks take from the others what
    /// their longest row needs, down to the narrowest pane. The search comes first.
    fn widths(&self, area: Area, room: usize, stage: &Stage) -> Vec<usize> {
        let count = stage.columns;
        let all = area.width.saturating_sub(stage.gap * (count - 1));
        let same = all / count;
        // All of the rows, and not only the ones in view: it must not change on scrolling.
        let needs = |shelf: &Shelf<Track>, under: Option<&str>| {
            let rows = shelf.items().iter();
            let rows = rows.map(|track| track_row(track, under, stage).pane_width(stage.look));
            // Below it there may be the preview, and then the scroll bar comes sooner.
            let scrolls = shelf.len() + 2 + if count == 2 { 6 } else { 0 } > room;
            rows.max().unwrap_or_default() + if scrolls { 2 } else { 0 }
        };
        let mut wanted = vec![0; count];
        let searching = !self.found.is_empty();
        if count > 1 && self.level == Level::Tracks {
            wanted[usize::from(!searching)] = needs(&self.tracks, Some(&self.artist));
        }
        if count > 1 && searching {
            wanted[1] = needs(&self.found, None);
        }
        let mut widths = vec![same; count];
        if wanted.iter().all(|wanted| *wanted <= same) {
            return widths;
        }
        let mut left = all;
        for (others, at) in (0..count).rev().zip([1, 0, 2]) {
            let even = left / (others + 1);
            let most = left.saturating_sub(others * NARROWEST).max(even);
            widths[at] = wanted[at].clamp(even, most);
            left -= widths[at];
        }
        widths
    }

    /// There is only one selected item on the screen.
    fn highlight(&self, found: bool) -> Highlight {
        if self.in_found == found {
            Highlight::Selected
        } else {
            Highlight::None
        }
    }

    fn list<'a>(&'a self, level: Level, highlight: Highlight, stage: &'a Stage) -> Block<'a> {
        let current = stage.current;
        let playing = |same: bool, row: Row| {
            if same {
                row.mark(stage.look.glyphs.bullet(), Token::Dim)
            } else {
                row
            }
        };
        match level {
            Level::Folders => list(
                "folders",
                &self.folders,
                highlight,
                self.known,
                stage,
                move |at| {
                    self.folders.get(at).map(|folder| {
                        let detail = if folder.available {
                            count(folder.tracks, "faixa")
                        } else {
                            "fora do ar".to_owned()
                        };
                        Row::new(self.short(&folder.path), detail)
                    })
                },
            ),
            Level::Artists => list(
                "artists",
                &self.artists,
                highlight,
                self.known,
                stage,
                move |at| {
                    self.artists.get(at).map(|artist| {
                        let same = current.is_some_and(|track| same(shelved(track), &artist.name));
                        let albums = artist.albums;
                        let albums = (albums > 0).then(|| format!("{albums} al"));
                        let tracks = count(artist.tracks, "faixa");
                        playing(same, Row::new(&artist.name, join([albums, Some(tracks)])))
                    })
                },
            ),
            Level::Albums => list(
                "albums",
                &self.albums,
                highlight,
                self.known,
                stage,
                move |at| {
                    self.albums.get(at).map(|album| {
                        let title = album_name(album.title.as_ref());
                        let is_playing = current.is_some_and(|track| {
                            let other = track.album.as_deref().filter(|a| !a.trim().is_empty());
                            same(shelved(track), &self.artist)
                                && same(other.unwrap_or(UNKNOWN_ALBUM), title)
                        });
                        let year = album.year.map(|year| year.to_string());
                        let detail = join([Some(album.tracks.to_string()), year]);
                        playing(is_playing, Row::new(title, detail))
                    })
                },
            ),
            Level::Tracks => list("tracks", &self.tracks, highlight, self.known, stage, |at| {
                let track = self.tracks.get(at);
                track.map(|track| track_row(track, Some(&self.artist), stage))
            }),
        }
    }

    fn preview(&self, stage: &Stage) -> Option<Block<'static>> {
        let track = self.track()?;
        let mut lines = vec![vec![span(&track.title, Token::Accent)]];
        let mut say = |text: String| {
            if !text.is_empty() {
                lines.push(vec![span(text, Token::Dim)]);
            }
        };
        if self.in_found {
            say(join([track.artist.clone(), track.album.clone()]));
        }
        say(join([
            track.duration_ms.map(time),
            track.codec.clone(),
            track.year.map(|year| year.to_string()),
        ]));
        if let Some((id, known)) = &self.plays
            && *id == track.recording_id
        {
            say(plays(known, stage.now_ms));
        }
        Some(Block::text("preview", lines))
    }
}

/// A shelf as a list. A row that is not there is empty.
fn list<'a, T: Item>(
    label: &str,
    shelf: &'a Shelf<T>,
    highlight: Highlight,
    known: bool,
    stage: &'a Stage,
    row: impl Fn(usize) -> Option<Row> + 'a,
) -> Block<'a> {
    if shelf.is_empty() {
        let line = match (shelf.items().is_empty(), stage.scanning) {
            (false, _) => span("nada encontrado", Token::Dim),
            (true, true) => span("scan em andamento", Token::Warn),
            (true, false) if known => span("vazio", Token::Dim),
            (true, false) => span("", Token::Dim),
        };
        let mut block = Block::text(label, vec![vec![line]]);
        block.focused = highlight == Highlight::Selected;
        return block;
    }
    let row = move |at| row(at).unwrap_or_else(|| Row::new("", ""));
    let selected = Some(shelf.at());
    Block::list(label, shelf.len(), selected, highlight, stage.look, row)
}

/// A track with its artist or, under the name of one, without it. It is never said twice.
fn track_row(track: &Track, under: Option<&str>, stage: &Stage) -> Row {
    let text = if let Some(artist) = under {
        without_artist(&track.title, artist).to_owned()
    } else {
        let artist = track.artist.clone();
        let artist = artist.filter(|artist| !starts_with(&track.title, artist));
        join([Some(track.title.clone()), artist])
    };
    let row = Row::new(text, track.duration_ms.map_or(String::new(), time));
    match stage.playing(|item| item.recording_id.as_ref() == Some(&track.recording_id)) {
        Some(mark) => row.mark(mark, Token::Accent),
        None => row,
    }
}

/// Whether the title already says the artist: `Vela Norte - Farol`. Only whole words count.
fn starts_with(title: &str, artist: &str) -> bool {
    let (title, artist) = (fold(title.trim()), fold(artist.trim()));
    let rest = title.strip_prefix(&artist).filter(|_| !artist.is_empty());
    rest.is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
}

/// The artist that the library has the track under.
fn shelved(track: &Track) -> &str {
    let named = |name: &'_ Option<String>| name.as_ref().is_some_and(|n| !n.trim().is_empty());
    let artist = [&track.album_artist, &track.artist];
    let artist = artist.into_iter().find(|name| named(name));
    artist.map_or(UNKNOWN_ARTIST, |name| name.as_deref().unwrap_or_default())
}

/// The library puts together names that only differ in case and accents.
fn same(one: &str, other: &str) -> bool {
    fold(one.trim()) == fold(other.trim())
}

/// With no folder at all, or in the middle of the first scan.
fn nothing(area: Area, stage: &Stage) -> Vec<Placed> {
    let lines = vec![
        vec![span("library vazia", Token::Fg)],
        vec![span("dica: :library add <caminho>", Token::Dim)],
    ];
    let width = area.width.min(48);
    stack(
        vec![Block::text("library", lines)],
        Area { width, ..area },
        stage.look,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::{LOOK, plain};

    fn track(title: &str, artist: &str) -> Track {
        Track {
            recording_id: title.to_lowercase(),
            title: title.to_owned(),
            artist: Some(artist.to_owned()),
            duration_ms: Some(149_000),
            ..Track::default()
        }
    }

    fn folder(path: &str) -> Folder {
        Folder {
            number: 1,
            path: path.to_owned(),
            tracks: 3,
            available: true,
        }
    }

    fn open_at_tracks() -> Library {
        let mut library = Library {
            home: Some("/home/ana".to_owned()),
            ..Library::default()
        };
        library.set_folders(vec![folder("/home/ana/music")]);
        let artist = |name: &str| Artist {
            name: name.to_owned(),
            albums: 1,
            tracks: 3,
        };
        library
            .artists
            .set(vec![artist("Costa Clara"), artist("Vela Norte")]);
        library.step(1);
        assert!(library.open());
        library.albums.set(vec![Album {
            title: None,
            tracks: 3,
            year: None,
            duration_ms: 447_000,
        }]);
        assert!(library.open());
        let titles = ["Farol", "Maré", "Vento"];
        let tracks = titles.map(|title| track(title, "Vela Norte"));
        library.tracks.set(tracks.to_vec());
        library
    }

    fn draw(library: &Library, columns: usize, area: Area) -> Vec<String> {
        let stage = Stage {
            look: &LOOK,
            current: None,
            player: None,
            now_ms: 0,
            scanning: false,
            columns,
            gap: 1,
        };
        let placed = library.draw(area, &stage);
        let mut selected = 0;
        for line in &placed {
            assert!(line.y >= area.y && line.y < area.y + area.height);
            assert!(line.x + LOOK.width(&line.line) <= area.x + area.width);
            let marked = |s: &crate::text::Span| s.bg == Some(Token::Selection);
            selected += usize::from(line.line.iter().any(marked));
        }
        assert!(selected <= 1);
        placed.iter().map(|placed| plain(&placed.line)).collect()
    }

    const AREA: Area = Area {
        x: 1,
        y: 2,
        width: 90,
        height: 20,
    };

    #[test]
    fn it_goes_in_and_out() {
        let mut library = open_at_tracks();
        assert!(!library.open());
        let rows = draw(&library, 2, AREA);
        assert_eq!(rows[0], "~/music/Vela Norte/unknown album");
        library.step(1);
        let Some(Chosen::Track(tracks, 1)) = library.chosen() else {
            panic!("{:?}", library.chosen());
        };
        assert_eq!(tracks.len(), 3);
        library.back();
        let everything = |artist: &str, album| IdsParams {
            folder: None,
            artist: Some(artist.to_owned()),
            album,
        };
        let album = everything("Vela Norte", Some(AlbumTitle { title: None }));
        let name = "unknown album".to_owned();
        assert_eq!(library.chosen(), Some(Chosen::All(album, name)));
        library.back();
        let artist = everything("Vela Norte", None);
        let name = "Vela Norte".to_owned();
        assert_eq!(library.chosen(), Some(Chosen::All(artist, name)));
        // With one folder, there is nothing before the artists.
        library.back();
        assert_eq!(library.level(), Level::Artists);
        assert_eq!(draw(&library, 2, AREA)[0], "~/music");
    }

    #[test]
    fn folders_come_first_when_there_are_many() {
        let mut library = open_at_tracks();
        library.set_folders(vec![folder("/home/ana/music"), folder("/mnt/sons")]);
        assert_eq!(library.level(), Level::Folders);
        library.step(1);
        library.open();
        assert_eq!(library.folder(), Some("/mnt/sons"));
        assert_eq!(library.level(), Level::Artists);
        // The folder that was open is gone.
        library.set_folders(vec![folder("/home/ana/music")]);
        assert_eq!((library.level(), library.folder()), (Level::Artists, None));
    }

    #[test]
    fn the_filter_plays_among_all_of_the_album() {
        let mut library = open_at_tracks();
        library.set_filter("mare");
        assert!(matches!(library.chosen(), Some(Chosen::Track(all, 1)) if all.len() == 3));
        library.set_filter("areia");
        assert_eq!(library.chosen(), None);
        library.set_found(vec![track("Areia", "Costa Clara")]);
        assert_eq!(library.track().unwrap().title, "Areia");
        let area = Area { width: 120, ..AREA };
        let rows = draw(&library, 3, area).join("\n");
        assert!(rows.contains("search") && rows.contains("Areia · Costa Clara"));
        library.back();
        assert_eq!(library.level(), Level::Tracks);
        assert_eq!(library.track().unwrap().title, "Farol");
    }

    #[test]
    fn the_search_has_only_what_the_open_list_does_not() {
        let mut library = open_at_tracks();
        let area = Area { width: 120, ..AREA };
        let rows = |library: &Library| draw(library, 3, area).join("\n");
        library.set_filter("farol");
        let farol = track("Farol", "Vela Norte");
        library.set_found(vec![farol.clone(), track("Farol Baixo", "Lia Prado")]);
        let both = rows(&library);
        assert!(both.contains("Farol Baixo · Lia Prado"));
        assert!(!both.contains("Farol · Vela Norte"));
        library.next_pane();
        assert_eq!(library.track().unwrap().title, "Farol Baixo");
        // With nothing else, there is no column, the keys don't go there, and the list before
        // is back in its place.
        library.set_found(vec![farol.clone()]);
        assert_eq!(library.track().unwrap().title, "Farol");
        library.next_pane();
        assert_eq!(library.track().unwrap().title, "Farol");
        let alone = rows(&library);
        assert!(!alone.contains("search") && alone.contains("albums"));
        // Until the answer comes, what left the open list is not of the search.
        library.set_filter("farolx");
        assert!(!rows(&library).contains("search"));
        // The list may come after the search, or change.
        library.set_filter("farol");
        let tracks = library.tracks.items().to_vec();
        library.tracks.clear();
        library.set_found(vec![farol]);
        assert!(rows(&library).contains("Farol · Vela Norte"));
        library.tracks.set(tracks);
        library.tracks.filter("farol");
        library.settle();
        assert!(!rows(&library).contains("search"));
        // The artists are not tracks: nothing is repeated.
        library.back();
        library.back();
        library.back();
        library.set_filter("vela");
        library.set_found(vec![track("Farol", "Vela Norte")]);
        assert!(rows(&library).contains("Farol · Vela Norte"));
    }

    #[test]
    fn an_artist_with_no_album_opens_at_the_tracks() {
        let mut library = open_at_tracks();
        library.back();
        library.back();
        let artist = |name: &str, albums, tracks| Artist {
            name: name.to_owned(),
            albums,
            tracks,
        };
        let artists = vec![artist("Lia Prado", 2, 14), artist("Vela Norte", 0, 1)];
        library.artists.set(artists);
        let rows = draw(&library, 2, AREA).join("\n");
        assert!(rows.contains("2 al · 14 faixas"));
        assert!(rows.contains(" 1 faixa ") && !rows.contains("0 al"));
        assert!(library.open());
        assert_eq!((library.level(), library.album()), (Level::Tracks, None));
        assert!(!library.passes(Level::Albums));
        // The list before is the one of the artists, and `back` goes to it.
        let rows = draw(&library, 2, AREA);
        assert_eq!(rows[0], "~/music/Vela Norte");
        assert!(rows.join("\n").contains("artists"));
        library.back();
        assert_eq!(library.level(), Level::Artists);
        assert_eq!(library.artists.selected().unwrap().name, "Vela Norte");
        library.step(-1);
        library.open();
        assert_eq!(library.level(), Level::Albums);
    }

    #[test]
    fn the_search_is_as_wide_as_what_it_found() {
        let mut library = open_at_tracks();
        library.set_filter("v");
        let long = "Vela Norte - Quando o Vento Vira no Fim da Tarde (ao vivo)";
        library.set_found(vec![track(long, "Vela Norte")]);
        let rows = |width, columns| {
            let area = Area { width, ..AREA };
            draw(&library, columns, area).join("\n")
        };
        // Not `… · Vela Norte`.
        assert!(rows(160, 3).contains(&format!("{long}  2:29")));
        assert!(rows(100, 2).contains(&format!("{long}  2:29")));
        // There is no more room to take.
        assert!(rows(80, 2).contains("…  2:29"));
        let short = track("Neblina", "Vela Norte");
        library.set_found(vec![short]);
        let area = Area { width: 160, ..AREA };
        assert!(
            draw(&library, 3, area)
                .join("\n")
                .contains("Neblina · Vela Norte")
        );
    }

    #[test]
    fn the_artist_is_said_once() {
        assert!(starts_with("VELA NORTE — Maré", "Vela Norte"));
        assert!(starts_with("Ícaro", "icaro"));
        assert!(!starts_with("Marejada", "Maré"));
        assert!(!starts_with("Farol", " "));
    }

    #[test]
    fn the_tracks_are_as_wide_as_their_titles() {
        let mut library = open_at_tracks();
        let long = "Quando o Vento Vira no Fim da Tarde, Outra Vez (ao vivo)";
        let title = format!("Vela Norte - {long}");
        library.tracks.set(vec![track(&title, "Vela Norte")]);
        let rows = |library: &Library, width, columns| {
            let area = Area { width, ..AREA };
            draw(library, columns, area).join("\n")
        };
        for (width, columns) in [(160, 3), (100, 2)] {
            let rows = rows(&library, width, columns);
            assert!(rows.contains(&format!("  {long}  2:29")), "{rows}");
        }
        // There is no more room to take.
        assert!(rows(&library, 80, 2).contains("…  2:29"));
        // The search is served first, and the tracks have what is left.
        library.set_filter("v");
        let other = title.replace("Vela Norte", "Lia Prado");
        library.set_found(vec![track(&other, "Lia Prado")]);
        let both = rows(&library, 160, 3);
        assert!(both.contains(&format!("{other}  2:29")) && both.contains("…  2:29"));
    }

    #[test]
    fn it_fits_in_any_area() {
        let mut library = open_at_tracks();
        for filter in ["", "a"] {
            library.set_filter(filter);
            for height in 0..14 {
                for (width, columns) in [(0, 1), (24, 1), (78, 2), (120, 3)] {
                    let area = Area {
                        width,
                        height,
                        ..AREA
                    };
                    draw(&library, columns, area);
                }
            }
        }
        let empty = Library {
            known: true,
            ..Library::default()
        };
        let rows = draw(&empty, 2, AREA);
        assert!(rows[1].contains("library vazia"));
    }
}
