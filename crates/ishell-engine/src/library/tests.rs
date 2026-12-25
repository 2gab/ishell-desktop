// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

use std::ffi::OsStr;
use std::fs::Permissions;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::mpsc::{self, Receiver, Sender};

use ishell_core::library::{FileDetails, FileRow};
use ishell_core::playlist::{PlaylistStore, SqlitePlaylistStore};
use ishell_proto::library::AlbumTitle;
use lofty::config::WriteOptions;
use lofty::file::TaggedFileExt;
use lofty::tag::{Accessor, Tag, TagExt};
use notify::Watcher as _;
use tempfile::TempDir;

use super::testing::{AUDIO, audio, put};
use super::*;

const PATIENCE: Duration = Duration::from_secs(10);

/// A library with one folder, `music`, that is not in it yet. It only scans when it is
/// asked to: if it watched the folder too, what a test changes in it would start another
/// scan, that could be running when the test asks for its own.
struct Fixture {
    directory: TempDir,
    library: Library,
    news: Receiver<News>,
    /// The files that were opened since someone last looked.
    opened: Arc<Mutex<Vec<PathBuf>>>,
}

impl Fixture {
    fn new() -> Self {
        Self::reading(|_| {})
    }

    /// With something to do before each file is read.
    fn reading(before: impl Fn(&Path) + Send + Sync + 'static) -> Self {
        Self::with(before, None)
    }

    /// With the audio hash too.
    fn hashing(
        details: impl Fn(&FileRow, &dyn Fn() -> bool) -> Option<FileDetails> + Send + Sync + 'static,
    ) -> Self {
        Self::with(|_| {}, Some(Box::new(details)))
    }

    /// With the scans that the changes in the folder start.
    fn watching() -> Self {
        Self::open(|_| {}, None)
    }

    fn with(
        before: impl Fn(&Path) + Send + Sync + 'static,
        details: Option<Box<details::Reader>>,
    ) -> Self {
        let fixture = Self::open(before, details);
        // As where the system can't watch folders.
        *fixture.library.shared.watch() = None;
        fixture
    }

    fn open(
        before: impl Fn(&Path) + Send + Sync + 'static,
        details: Option<Box<details::Reader>>,
    ) -> Self {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir(directory.path().join("music")).unwrap();
        let (sender, news) = mpsc::channel();
        let opened = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&opened);
        let library = Library::open_with(
            &directory.path().join("library.sqlite3"),
            Some(directory.path().to_owned()),
            Duration::from_millis(50),
            Box::new(move |path| {
                before(path);
                seen.lock().unwrap().push(path.to_owned());
                tags::read(path)
            }),
            details,
            Arc::new(move |news| drop(sender.send(news))),
        );
        Self {
            directory,
            library: library.unwrap(),
            news,
            opened,
        }
    }

    fn path(&self, name: impl AsRef<Path>) -> PathBuf {
        self.directory.path().join("music").join(name)
    }

    /// Puts an audio file in the folder, with the title `title`.
    fn put(&self, name: impl AsRef<Path>, title: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(audio("flac"), &path).unwrap();
        retitle(&path, title);
    }

    fn add(&self) -> String {
        self.library.add_folder("~/music").unwrap();
        self.echo().text
    }

    /// Scans and answers what was told about it.
    fn scan(&self) -> String {
        assert_eq!(self.library.scan(true), Ok(Asked::Started));
        self.echo().text
    }

    fn next(&self) -> News {
        self.news.recv_timeout(PATIENCE).expect("no news")
    }

    fn echo(&self) -> Echo {
        loop {
            if let News::Echo(echo) = self.next() {
                return echo;
            }
        }
    }

    /// The names of the files opened since the last time.
    fn opened(&self) -> Vec<String> {
        let opened = std::mem::take(&mut *self.opened.lock().unwrap());
        let name = |path: PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
        opened.into_iter().map(name).collect()
    }

    fn titles(&self) -> Vec<String> {
        let tracks = self.library.shared.tracks().unwrap();
        let mut titles: Vec<_> = tracks.iter().map(|track| track.row.title.clone()).collect();
        titles.sort();
        titles
    }
}

fn retag(path: &Path, change: impl FnOnce(&mut Tag)) {
    let mut file = lofty::read_from_path(path).unwrap();
    let tag = file.primary_tag_mut().unwrap();
    change(tag);
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

fn retitle(path: &Path, title: &str) {
    retag(path, |tag| tag.set_title(title.to_owned()));
}

#[test]
fn a_scan_finds_every_format_and_the_next_one_opens_nothing() {
    let fixture = Fixture::new();
    for (extension, _) in AUDIO {
        let folder = fixture.path(extension);
        fs::create_dir(&folder).unwrap();
        fs::copy(
            audio(extension),
            folder.join("tone").with_extension(extension),
        )
        .unwrap();
    }
    fs::write(fixture.path("cover.jpg"), "not audio").unwrap();
    fs::write(fixture.path("._tone.mp3"), "not audio").unwrap();

    assert_eq!(fixture.add(), ": scan +7");
    assert_eq!(fixture.opened().len(), 7);
    assert_eq!(fixture.scan(), ": scan · nada mudou");
    assert_eq!(fixture.opened(), [""; 0]);

    // Not even after a restart.
    let database = fixture.directory.path().join("library.sqlite3");
    let (sender, news) = mpsc::channel();
    let read = |_: &Path| -> Result<tags::Tags, tags::Unreadable> { panic!("opened a file") };
    let tell = move |news| drop(sender.send(news));
    let library = Library::open_with(
        &database,
        None,
        watch::QUIET,
        Box::new(read),
        None,
        Arc::new(tell),
    )
    .unwrap();
    library.scan(true).unwrap();
    let echo = news.iter().find_map(|news| match news {
        News::Echo(echo) => Some(echo),
        _ => None,
    });
    assert_eq!(echo.unwrap().text, ": scan · nada mudou");
}

#[test]
fn only_what_changed_is_read_again() {
    let fixture = Fixture::new();
    fixture.put("a.flac", "Farol");
    fixture.put("b.flac", "Maré");
    fixture.add();
    fixture.opened();

    retitle(&fixture.path("b.flac"), "Vazante");
    fixture.put("disco/c.flac", "Recife");
    assert_eq!(fixture.scan(), ": scan +1 ~1");
    assert_eq!(fixture.opened(), ["b.flac", "c.flac"]);
    assert_eq!(fixture.titles(), ["Farol", "Recife", "Vazante"]);
}

#[test]
fn a_deleted_file_leaves_the_playlist_item_and_a_restored_one_returns_to_it() {
    let fixture = Fixture::new();
    fixture.put("a.flac", "Farol");
    fixture.put("b.flac", "Maré");
    fixture.add();
    let index = &fixture.library.shared.index;
    let playlists = SqlitePlaylistStore::new(index.shared_connection());
    let farol = fixture.library.search("farol", Page::default()).unwrap();
    let id = farol.items[0].recording_id.clone();
    playlists.worktree_replace(vec![id]).unwrap();
    let item = || playlists.worktree().unwrap().items.remove(0);
    assert!(item().available);

    let away = fixture.directory.path().join("away.flac");
    fs::rename(fixture.path("a.flac"), &away).unwrap();
    assert_eq!(fixture.scan(), ": scan -1");
    assert_eq!(fixture.titles(), ["Maré"]);
    assert!(!item().available);
    assert_eq!(item().title, "Farol");

    fs::rename(&away, fixture.path("a.flac")).unwrap();
    assert_eq!(
        fixture.scan(),
        ": scan +1 · há faixas de volta às playlists"
    );
    assert!(item().available);
}

#[test]
fn the_path_and_the_genres_are_in_the_index() {
    let fixture = Fixture::new();
    fixture.put("disco/a.flac", "Farol");
    let genres = |text: &str| {
        let text = text.to_owned();
        retag(&fixture.path("disco/a.flac"), |tag| tag.set_genre(text));
    };
    genres("Samba; Choro");
    fixture.add();
    let index = &fixture.library.shared.index;
    let file = || index.files(&index.sources().unwrap()[0].id).unwrap();
    let path = fs::canonicalize(fixture.path("disco/a.flac")).unwrap();
    assert_eq!(file()[0].path.as_deref(), path.to_str());
    let of_the_track = || {
        fixture.library.shared.tracks().unwrap()[0]
            .row
            .genres
            .clone()
    };
    assert_eq!(of_the_track(), ["Samba", "Choro"]);

    fixture.scan();
    assert_eq!(of_the_track(), ["Samba", "Choro"]);
    genres("Frevo");
    fixture.scan();
    assert_eq!(of_the_track(), ["Frevo"]);
}

#[test]
fn any_name_a_file_can_have_is_kept() {
    let fixture = Fixture::new();
    let strange = OsStr::from_bytes(b"mar\xe9 100%.flac");
    fixture.put(strange, "Farol");
    fixture.put("Lua Nova/02 coração #2?.flac", "Coração");
    assert_eq!(fixture.add(), ": scan +2");
    assert_eq!(fixture.scan(), ": scan · nada mudou");
    assert_eq!(fixture.opened().len(), 2);

    let tracks = fixture.library.shared.tracks().unwrap();
    let mut uris: Vec<_> = tracks.iter().map(|track| track.row.uri.as_str()).collect();
    uris.sort_unstable();
    assert!(uris[0].ends_with("/Lua%20Nova/02%20cora%C3%A7%C3%A3o%20%232%3F.flac"));
    assert!(uris[1].ends_with("/mar%E9%20100%25.flac"), "{uris:?}");
}

#[test]
fn a_file_with_no_tags_enters_with_its_name_and_is_opened_once() {
    let fixture = Fixture::new();
    fs::write(fixture.path("03 sem nome.mp3"), "not audio").unwrap();
    assert_eq!(fixture.add(), ": scan +1 · sem tags legíveis: 1");
    assert_eq!(fixture.titles(), ["03 sem nome"]);
    assert_eq!(fixture.scan(), ": scan · nada mudou");
    assert_eq!(fixture.opened().len(), 1);
}

#[test]
fn removing_a_folder_deletes_no_file() {
    let fixture = Fixture::new();
    fixture.put("a.flac", "Farol");
    fixture.put("disco/b.flac", "Maré");
    fixture.add();
    let contents = |name| fs::read(fixture.path(name)).unwrap();
    let before = [contents("a.flac"), contents("disco/b.flac")];

    let missing = fixture.library.remove_folder(2);
    assert_eq!(missing, Err(Error::UnknownFolder(2)));
    assert_eq!(
        fixture.library.remove_folder(0),
        Err(Error::UnknownFolder(0))
    );
    let path = fixture.library.remove_folder(1).unwrap();
    assert!(path.ends_with("/music"));
    assert_eq!(fixture.library.folders(), Ok(vec![]));
    assert_eq!(fixture.library.counts(), Ok(Counts::default()));
    assert_eq!([contents("a.flac"), contents("disco/b.flac")], before);
    assert_eq!(fixture.library.scan(true), Err(Error::NoFolders));
}

#[test]
fn only_a_folder_that_makes_sense_is_added() {
    let fixture = Fixture::new();
    let library = &fixture.library;
    fixture.put("disco/a.flac", "Farol");
    let home = fixture.directory.path().to_str().unwrap().to_owned();
    let at = |name: &str| format!("{home}/{name}");

    let add = |typed: &str| library.add_folder(typed).unwrap_err();
    assert_eq!(add("music"), Error::RelativePath("music".into()));
    assert_eq!(add("~/nope"), Error::FolderNotFound(at("nope")));
    let file = "music/disco/a.flac";
    assert_eq!(add(&at(file)), Error::NotAFolder(at(file)));
    assert_eq!(library.folders(), Ok(vec![]));

    library.add_folder("~/music/disco").unwrap();
    let disco = fs::canonicalize(at("music/disco")).unwrap();
    let disco = disco.to_str().unwrap().to_owned();
    assert_eq!(add("~/music"), Error::ContainsOther(disco.clone()));
    assert_eq!(
        add("~/music/disco/"),
        Error::AlreadyInLibrary(disco.clone())
    );
    // By another name.
    symlink(at("music/disco"), at("link")).unwrap();
    assert_eq!(add("~/link"), Error::AlreadyInLibrary(disco.clone()));
    fs::create_dir(at("music/disco/lado b")).unwrap();
    assert_eq!(
        add("~/music/disco/lado b"),
        Error::InsideOther(disco.clone())
    );

    fixture.echo();
    let folder = Folder {
        number: 1,
        path: disco,
        tracks: 1,
        available: true,
    };
    assert_eq!(library.folders(), Ok(vec![folder]));
}

#[test]
fn a_disk_that_is_out_loses_no_track() {
    let fixture = Fixture::new();
    fixture.put("a.flac", "Farol");
    fixture.add();
    let (music, away) = (fixture.path(""), fixture.directory.path().join("away"));
    fs::rename(&music, &away).unwrap();
    // First without the folder, then with the empty one where the disk is mounted.
    for _ in 0..2 {
        let text = fixture.scan();
        assert!(text.starts_with(": scan · fora do ar: /"), "{text}");
        assert_eq!(fixture.titles(), ["Farol"]);
        let _ = fs::create_dir(&music);
    }
    assert_eq!(fixture.library.folders().unwrap()[0].tracks, 1);
}

#[test]
fn what_can_not_be_read_now_is_not_deleted() {
    let fixture = Fixture::new();
    fixture.put("disco/a.flac", "Farol");
    fixture.put("b.flac", "Maré");
    fixture.add();
    let lock = |mode| fs::set_permissions(fixture.path("disco"), Permissions::from_mode(mode));
    lock(0o000).unwrap();
    if fs::read_dir(fixture.path("disco")).is_ok() {
        return; // Nothing is locked for root.
    }
    fs::remove_file(fixture.path("b.flac")).unwrap();
    fixture.put("c.flac", "Recife");
    let text = fixture.scan();
    lock(0o700).unwrap();
    assert_eq!(text, ": scan +1 -1");
    assert_eq!(fixture.titles(), ["Farol", "Recife"]);
}

#[test]
fn a_link_that_goes_in_circles_ends() {
    let fixture = Fixture::new();
    fixture.put("disco/a.flac", "Farol");
    symlink(fixture.path(""), fixture.path("disco/volta")).unwrap();
    symlink("nope", fixture.path("disco/nada.flac")).unwrap();
    assert_eq!(fixture.add(), ": scan +1");
}

/// By what the kernel says, not by what the scan does.
#[test]
fn the_second_scan_opens_no_file_for_the_kernel_either() {
    let fixture = Fixture::new();
    fixture.put("disco/a.flac", "Farol");
    fixture.put("b.flac", "Maré");
    fixture.add();

    let (sender, events) = mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = notify::recommended_watcher(sender).unwrap();
    let music = fs::canonicalize(fixture.path("")).unwrap();
    watcher
        .watch(&music, notify::RecursiveMode::Recursive)
        .unwrap();
    // The files that were opened until `last` was.
    let opened_until = |last: &str| {
        let last = music.join(last);
        let mut opened = Vec::new();
        loop {
            let event = events.recv_timeout(PATIENCE).unwrap().unwrap();
            if !matches!(event.kind, notify::EventKind::Access(_)) {
                continue;
            }
            let files = event.paths.into_iter().filter(|path| path.is_file());
            opened.extend(files);
            if opened.last() == Some(&last) {
                return opened;
            }
        }
    };

    assert_eq!(fixture.scan(), ": scan · nada mudou");
    fs::File::open(music.join("b.flac")).unwrap();
    assert_eq!(opened_until("b.flac"), [music.join("b.flac")]);

    // And it would tell.
    retitle(&music.join("disco/a.flac"), "Vazante");
    fixture.scan();
    fs::File::open(music.join("b.flac")).unwrap();
    assert!(opened_until("b.flac").contains(&music.join("disco/a.flac")));
}

#[test]
fn a_change_in_a_folder_starts_a_scan() {
    let fixture = Fixture::watching();
    fixture.put("a.flac", "Farol");
    fixture.add();
    // The scan itself reads the files, and must not start another.
    thread::sleep(Duration::from_millis(300));
    assert!(fixture.news.try_iter().all(|news| match news {
        News::Jobs(state) => state.jobs.is_empty(),
        _ => false,
    }));

    let until = |titles: &[&str]| {
        while fixture.titles() != titles {
            fixture.echo();
        }
    };
    fixture.put("b.flac", "Maré");
    until(&["Farol", "Maré"]);
    // In a new folder, and then in the same one once it is known.
    fixture.put("disco/c.flac", "Recife");
    until(&["Farol", "Maré", "Recife"]);
    fixture.put("disco/d.flac", "Vazante");
    until(&["Farol", "Maré", "Recife", "Vazante"]);
    fs::remove_dir_all(fixture.path("disco")).unwrap();
    until(&["Farol", "Maré"]);
    fixture.put("disco/c.flac", "Recife");
    until(&["Farol", "Maré", "Recife"]);
}

/// A fixture whose scan stops at each file until it is let through.
fn gated() -> (Fixture, Receiver<()>, Sender<()>) {
    let (arrived, arrivals) = mpsc::channel();
    let (go, gate) = mpsc::channel();
    let gate = Mutex::new(gate);
    let fixture = Fixture::reading(move |_| {
        let _ = arrived.send(());
        let _ = gate.lock().unwrap().recv();
    });
    (fixture, arrivals, go)
}

#[test]
fn a_scan_is_a_job_with_progress() {
    let (fixture, arrivals, go) = gated();
    for name in ["a.flac", "b.flac", "c.flac", "d.flac"] {
        fixture.put(name, name);
    }
    fixture.library.add_folder("~/music").unwrap();
    arrivals.recv_timeout(PATIENCE).unwrap();
    assert!(fixture.library.is_busy());

    // One at a time. What is asked for by a change waits for its turn.
    assert_eq!(fixture.library.scan(true), Ok(Asked::AlreadyRunning));
    assert_eq!(fixture.library.remove_folder(1), Err(Error::ScanRunning(1)));
    assert_eq!(fixture.library.scan(false), Ok(Asked::Started));
    assert_eq!(fixture.library.scan(false), Ok(Asked::Started));
    assert_eq!(fixture.library.kill(3), Err(Error::UnknownJob(3)));
    assert_eq!(fixture.library.kill(2), Ok(()));
    drop(go);

    let mut seen = Vec::new();
    let echo = loop {
        match fixture.next() {
            News::Jobs(state) => seen.push(
                state
                    .jobs
                    .iter()
                    .map(|job| (job.number, job.state, job.percent))
                    .collect::<Vec<_>>(),
            ),
            News::Library(_) | News::LyricsFiles => {}
            News::Echo(echo) => break echo,
            _ => unreachable!("the library only has its own news"),
        }
    };
    let run = |percent| vec![(1, JobState::Run, percent)];
    let waiting = vec![(1, JobState::Run, Some(0)), (2, JobState::Wait, None)];
    assert_eq!(
        seen,
        [
            run(None),
            run(Some(0)),
            waiting,
            run(Some(0)),
            run(Some(25)),
            run(Some(50)),
            run(Some(75)),
            run(Some(100)),
            vec![(1, JobState::Done, Some(100))],
            vec![],
        ]
    );
    assert_eq!(echo.level, Level::Ok);
    assert!(!fixture.library.is_busy());
}

#[test]
fn a_killed_scan_keeps_what_it_read_and_removes_nothing() {
    let (fixture, arrivals, go) = gated();
    fixture.put("a.flac", "Farol");
    fixture.put("z.flac", "Maré");
    go.send(()).unwrap();
    go.send(()).unwrap();
    fixture.add();
    arrivals.try_iter().count();

    fs::remove_file(fixture.path("z.flac")).unwrap();
    fixture.put("b.flac", "Recife");
    fixture.put("c.flac", "Vazante");
    fixture.library.scan(true).unwrap();
    arrivals.recv_timeout(PATIENCE).unwrap();
    fixture.library.kill(2).unwrap();
    go.send(()).unwrap();
    assert_eq!(fixture.echo().text, ": scan cancelado");
    assert_eq!(fixture.titles(), ["Farol", "Maré", "Recife"]);

    go.send(()).unwrap();
    assert_eq!(fixture.scan(), ": scan +1 -1");
    assert_eq!(fixture.titles(), ["Farol", "Recife", "Vazante"]);
}

#[test]
fn stopping_waits_for_the_file_that_is_open() {
    let (fixture, arrivals, go) = gated();
    fixture.put("a.flac", "Farol");
    fixture.put("b.flac", "Maré");
    fixture.library.add_folder("~/music").unwrap();
    arrivals.recv_timeout(PATIENCE).unwrap();
    // It doesn't wait forever.
    fixture.library.stop(Duration::from_millis(10));
    assert_eq!(fixture.library.shared.jobs().working, 1);
    drop(go);
    fixture.library.stop(PATIENCE);
    assert_eq!(fixture.library.shared.jobs().working, 0);
    assert_eq!(fixture.opened(), ["a.flac"]);
}

#[test]
fn the_queries_answer_in_pages() {
    let fixture = Fixture::new();
    fixture.put("a.flac", "Farol");
    fixture.put("b.flac", "Coração de Areia");
    fs::write(fixture.path("solta.mp3"), "not audio").unwrap();
    fixture.add();
    let library = &fixture.library;
    let all = Page::default();

    let counts = library.counts().unwrap();
    assert_eq!((counts.folders, counts.artists), (1, 2));
    assert_eq!((counts.albums, counts.tracks), (1, 3));
    assert_eq!(counts.duration_ms, 2_000);

    let artists = library.artists(None, all).unwrap();
    let names: Vec<_> = artists.items.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["Maré Cheia", "unknown artist"]);
    let second = library.artists(
        None,
        Page {
            offset: 1,
            limit: Some(1),
        },
    );
    let second = second.unwrap();
    assert_eq!((second.total, &second.items[..]), (2, &artists.items[1..]));

    let albums = library.albums(None, "Maré Cheia", all).unwrap();
    assert_eq!(albums.total, 1);
    assert_eq!(albums.items[0].title.as_deref(), Some("Costa Clara"));
    assert_eq!(albums.items[0].tracks, 2);
    let tracks = |artist: &str, album: Option<&str>, page| {
        let params = TracksParams {
            artist: artist.to_owned(),
            album: album.map(str::to_owned),
            folder: None,
            page,
        };
        library.tracks(&params).unwrap()
    };
    let loose = tracks("unknown artist", None, all);
    let tracks = tracks("Maré Cheia", Some("Costa Clara"), Page::first(1));
    assert_eq!((tracks.total, tracks.items.len()), (2, 1));
    assert_eq!(tracks.items[0].artist.as_deref(), Some("Lia Prado"));
    assert_eq!(loose.items[0].title, "solta");
    assert_eq!(library.albums(None, "ninguém", all).unwrap().total, 0);

    let search = |query| library.search(query, all).unwrap().total;
    assert_eq!(search("CORACAO"), 1);
    assert_eq!(search("lia farol"), 1);
    assert_eq!(search("costa"), 2);
    assert_eq!(search("farol areia"), 0);
    assert_eq!(search("  "), 0);

    fixture.put("nova.flac", "Recife");
    fixture.scan();
    assert_eq!(library.recent(all).unwrap().items[0].title, "Recife");
}

#[test]
fn a_folder_has_only_what_is_in_it() {
    let fixture = Fixture::new();
    fixture.put("a.flac", "Farol");
    fixture.put("b.flac", "Areia");
    fixture.add();
    let library = &fixture.library;
    let other = fixture.path("../outra");
    put(&other.join("c.flac"), "Cais");
    fs::write(other.join("solta.mp3"), "not audio").unwrap();
    library.add_folder(other.to_str().unwrap()).unwrap();
    fixture.echo();

    let folders = library.folders().unwrap();
    let (first, second) = (folders[0].path.as_str(), folders[1].path.as_str());
    let all = Page::default();
    let artists = |folder| {
        let artists = library.artists(Some(folder), all).unwrap().items;
        let artists = artists.into_iter();
        artists
            .map(|artist| (artist.name, artist.albums, artist.tracks))
            .collect::<Vec<_>>()
    };
    let named = |name: &str, albums, tracks| (name.to_owned(), albums, tracks);
    assert_eq!(artists(first), [named("Maré Cheia", 1, 2)]);
    let unknown = named("unknown artist", 0, 1);
    assert_eq!(artists(second), [named("Maré Cheia", 1, 1), unknown]);
    assert_eq!(artists("/nada"), []);

    // The same album is in both.
    for (folder, tracks) in [(None, 3), (Some(first), 2), (Some(second), 1)] {
        let albums = library.albums(folder, "Maré Cheia", all).unwrap().items;
        assert_eq!(albums.len(), 1);
        let album = &albums[0];
        assert_eq!((album.tracks, album.year), (tracks, Some(2019)));
        assert_eq!(album.duration_ms, u64::from(tracks) * 1_000);
        let params = TracksParams {
            artist: "Maré Cheia".to_owned(),
            album: album.title.clone(),
            folder: folder.map(str::to_owned),
            page: all,
        };
        assert_eq!(library.tracks(&params).unwrap().total, tracks);
        let ids = IdsParams {
            folder: folder.map(str::to_owned),
            artist: Some("Maré Cheia".to_owned()),
            album: Some(AlbumTitle {
                title: album.title.clone(),
            }),
        };
        let ids = library.ids(&ids).unwrap().recording_ids;
        assert_eq!(ids.len(), tracks as usize);
    }
    let ids = |params: IdsParams| library.ids(&params).unwrap().recording_ids;
    assert_eq!(ids(IdsParams::default()).len(), 4);
    // The history may have the names in another spelling.
    let albums = |artist| library.albums(Some(second), artist, all).unwrap().items;
    let [album] = &albums("MARE cheia")[..] else {
        panic!("{:?}", albums("MARE cheia"));
    };
    let spelled = IdsParams {
        folder: Some(second.to_owned()),
        artist: Some("mare CHEIA".to_owned()),
        album: Some(AlbumTitle {
            title: album.title.as_ref().map(|title| title.to_uppercase()),
        }),
    };
    assert_eq!(ids(spelled).len(), 1);
    assert_eq!(albums("Maré"), []);
    let folder = Some(second.to_owned());
    let every = ids(IdsParams {
        folder: folder.clone(),
        ..IdsParams::default()
    });
    assert_eq!(every.len(), 2);
    // The tracks with no album.
    let loose = ids(IdsParams {
        folder,
        album: Some(AlbumTitle::default()),
        ..IdsParams::default()
    });
    assert_eq!(loose, every[1..]);
    let track = library.track(&loose[0]).unwrap();
    assert_eq!((track.title.as_str(), track.codec), ("solta", None));
    let track = library.track(&every[0]).unwrap();
    assert_eq!(
        (track.title.as_str(), track.codec.as_deref()),
        ("Cais", Some("flac"))
    );
    assert!(track.bitrate.is_some_and(|rate| rate < 10_000));
    assert_eq!(library.track("nope"), Err(Error::UnknownTrack));
}

#[test]
fn a_track_has_a_file_to_play() {
    let fixture = Fixture::new();
    fixture.put("50% #1.flac", "Farol");
    fixture.add();
    let library = &fixture.library;
    let id = library.recent(Page::first(1)).unwrap().items[0]
        .recording_id
        .clone();
    let (track, path) = library.file(&id).unwrap();
    assert_eq!(track.title, "Farol");
    assert_eq!(path, fs::canonicalize(fixture.path("50% #1.flac")).unwrap());

    fs::remove_file(path).unwrap();
    assert_eq!(library.file(&id), Err(Error::TrackUnavailable));
    assert_eq!(library.file("nope"), Err(Error::UnknownTrack));
    assert_eq!(Error::UnknownTrack.to_string(), "faixa desconhecida");
}

/// The jobs that were told, by kind, until there are none.
fn jobs_until_quiet(fixture: &Fixture) -> Vec<(String, Option<u8>)> {
    let mut seen = Vec::new();
    let mut see = |news| match news {
        News::Jobs(state) => {
            let none = state.jobs.is_empty();
            seen.extend(state.jobs.into_iter().map(|job| (job.kind, job.percent)));
            none
        }
        _ => false,
    };
    while !see(fixture.next()) || fixture.library.is_busy() {}
    // The news may be older than the answer: between a scan and the audio hash there are no
    // jobs either. Now that both ended, what they told is all here.
    for news in fixture.news.try_iter() {
        see(news);
    }
    seen
}

fn files(fixture: &Fixture) -> Vec<FileRow> {
    let index = &fixture.library.shared.index;
    index.files(&index.sources().unwrap()[0].id).unwrap()
}

#[test]
fn the_audio_hash_is_calculated_once_after_the_scan() {
    let read = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&read);
    let fixture = Fixture::hashing(move |file, cancelled| {
        seen.lock().unwrap().push(file.title.clone());
        details::read(file, cancelled)
    });
    let read = || std::mem::take(&mut *read.lock().unwrap());
    fixture.put("a.flac", "Farol");
    fixture.put("b.flac", "Maré");
    // Without a hash, the file goes on without it.
    fs::write(fixture.path("c.mp3"), "not audio").unwrap();
    fixture.library.add_folder("~/music").unwrap();
    let jobs = jobs_until_quiet(&fixture);
    assert!(
        jobs.contains(&("audio hash".to_owned(), Some(100))),
        "{jobs:?}"
    );

    let found = files(&fixture);
    assert_eq!(read().len(), 3);
    let hash = found[0].audio_hash.as_deref().unwrap();
    assert!(hash.starts_with("a1:"), "{hash}");
    // Of the audio alone: the title is not in it.
    assert_eq!(found[1].audio_hash.as_deref(), Some(hash));
    assert_eq!(found[2].audio_hash, None);

    // Only the file that changed.
    retitle(&fixture.path("b.flac"), "Vazante");
    fixture.library.scan(true).unwrap();
    jobs_until_quiet(&fixture);
    assert_eq!(read(), ["Vazante"]);
    assert_eq!(files(&fixture)[1].audio_hash.as_deref(), Some(hash));
}

#[test]
fn a_file_that_can_not_be_read_now_is_tried_again() {
    let calls = Arc::new(Mutex::new(0));
    let count = Arc::clone(&calls);
    let fixture = Fixture::hashing(move |file, cancelled| {
        let mut calls = count.lock().unwrap();
        *calls += 1;
        (*calls > 1)
            .then(|| details::read(file, cancelled))
            .flatten()
    });
    fixture.put("a.flac", "Farol");
    fixture.library.add_folder("~/music").unwrap();
    jobs_until_quiet(&fixture);
    assert_eq!(files(&fixture)[0].audio_hash, None);
    fixture.library.scan(true).unwrap();
    jobs_until_quiet(&fixture);
    assert!(files(&fixture)[0].audio_hash.is_some());
}

#[test]
fn the_audio_hash_blocks_nobody_and_gives_way_to_a_scan() {
    let (arrived, arrivals) = mpsc::channel();
    let fixture = Fixture::hashing(move |_, cancelled| {
        let _ = arrived.send(());
        // A file that never ends, until it is told to stop.
        while !cancelled() {
            thread::sleep(Duration::from_millis(1));
        }
        None
    });
    fixture.put("a.flac", "Farol");
    fixture.library.add_folder("~/music").unwrap();
    arrivals.recv_timeout(PATIENCE).unwrap();

    // Everything answers meanwhile.
    let library = &fixture.library;
    assert!(library.is_busy());
    let found = library.search("farol", Page::default()).unwrap();
    assert!(library.file(&found.items[0].recording_id).is_ok());
    fixture.put("b.flac", "Maré");
    assert_eq!(library.scan(true), Ok(Asked::Started));
    arrivals.recv_timeout(PATIENCE).unwrap();
    assert_eq!(fixture.titles(), ["Farol", "Maré"]);

    // `:kill` stops it until the next scan.
    let number = loop {
        if let News::Jobs(state) = fixture.next()
            && let Some(job) = state.jobs.iter().find(|job| job.kind == "audio hash")
            && job.number > 2
        {
            break job.number;
        }
    };
    library.kill(number).unwrap();
    while library.is_busy() {
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(library.kill(number), Err(Error::UnknownJob(number)));
    assert_eq!(arrivals.try_iter().count(), 0);

    // And stopping the daemon doesn't wait for the file.
    library.scan(true).unwrap();
    arrivals.recv_timeout(PATIENCE).unwrap();
    library.stop(PATIENCE);
    assert_eq!(library.shared.jobs().working, 0);
}

#[test]
fn the_audio_hash_gives_way_to_a_scan_that_already_ended() {
    let (arrived, arrivals) = mpsc::channel();
    let (go, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let (tell, told) = mpsc::channel();
    let fixture = Fixture::hashing(move |_, cancelled| {
        let _ = arrived.send(());
        // It only asks when it is let through.
        let _ = gate.lock().unwrap().recv();
        let _ = tell.send(cancelled());
        None
    });
    fixture.put("a.flac", "Farol");
    fixture.add();
    arrivals.recv_timeout(PATIENCE).unwrap();
    assert_eq!(fixture.scan(), ": scan · nada mudou");
    go.send(()).unwrap();
    assert_eq!(told.recv_timeout(PATIENCE), Ok(true));
}

#[test]
fn a_moved_file_with_other_tags_is_known_by_its_audio() {
    let fixture = Fixture::hashing(details::read);
    fixture.put("a.flac", "Farol");
    fixture.library.add_folder("~/music").unwrap();
    jobs_until_quiet(&fixture);
    let index = &fixture.library.shared.index;
    let playlists = SqlitePlaylistStore::new(index.shared_connection());
    playlists
        .worktree_replace(vec![files(&fixture)[0].recording_id.clone()])
        .unwrap();
    let available = || playlists.worktree().unwrap().items[0].available;

    let (from, to) = (fixture.path("a.flac"), fixture.path("disco/outro.flac"));
    fs::create_dir(fixture.path("disco")).unwrap();
    fs::rename(&from, &to).unwrap();
    retag(&to, |tag| {
        tag.set_title("Outro Nome".to_owned());
        tag.set_artist("Outra Pessoa".to_owned());
        tag.remove_album();
        tag.remove_track();
    });
    assert_eq!(fixture.library.scan(true), Ok(Asked::Started));
    let deadline = std::time::Instant::now() + PATIENCE;
    while !available() {
        assert!(std::time::Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(playlists.worktree().unwrap().items.len(), 1);
}
