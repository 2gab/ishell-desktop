// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! An export and an import over everything they change, with the sound dropped.

use std::os::unix::fs::PermissionsExt;
use std::sync::PoisonError;
use std::thread::sleep;
use std::time::Duration;

use ishell_core::history::{EndReason, PlayRecord};
use ishell_core::library::{Library as Index, SourceDescriptor, SourceKind};
use ishell_proto::backup::Contents;
use tempfile::TempDir;

use super::archive::tests::zip;
use super::*;
use crate::News;
use crate::library::testing::{put, recording};
use crate::player::{Null, Player};
use crate::{lyrics, queue};

/// Made by ishell-android 1.0.0-rc2, with invented tracks.
const ANDROID: &[u8] = include_bytes!("../../tests/assets/android-schema-4.zip");

const NOW: i64 = 1_790_000_000_000;

struct Bench {
    backup: Backup,
    config: Config,
    library: Arc<Library>,
    queue: Queue,
    history: History,
    lyrics: Lyrics,
    told: Arc<Mutex<Vec<News>>>,
    directory: TempDir,
}

impl Bench {
    /// With one track of each title in its folder.
    fn new(titles: &[&str]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for name in ["music", "data", "state"] {
            fs::create_dir(root.join(name)).unwrap();
        }
        for title in titles {
            put(
                &root.join("music").join(title).with_extension("flac"),
                title,
            );
        }
        let told = Arc::new(Mutex::new(Vec::new()));
        let (queued, queue_inbox) = queue::signals();
        let (played, history_inbox) = history::signals();
        let (sung, lyrics_inbox) = lyrics::signals();
        let news = {
            let told = Arc::clone(&told);
            move |news: News| {
                queued.hear(&news);
                played.hear(&news);
                sung.hear(&news);
                told.lock().unwrap().push(news);
            }
        };
        let config = Config::open(root.join("config.toml"), news.clone());
        let database = root.join("data").join(library::DATABASE);
        let library = Library::open(&database, None, news.clone()).unwrap();
        let library = Arc::new(library);
        let file = root.join("state/play.txt");
        let history = History::open(history_inbox, &library, file, news.clone()).unwrap();
        let file = root.join("data/lyrics_offsets.tsv");
        let lyrics = Lyrics::open(lyrics_inbox, Arc::clone(&library), file, news.clone()).unwrap();
        let player = Arc::new(Player::start(Null, news.clone()).unwrap());
        let file = root.join("state/state.toml");
        let queue = Queue::open(
            queue_inbox,
            Arc::clone(&library),
            player,
            || None,
            file,
            news,
        );
        let bench = Self {
            backup: Backup::new(root.join("data"), Some(root.to_owned())),
            config,
            library,
            queue: queue.unwrap(),
            history,
            lyrics,
            told,
            directory,
        };
        if !titles.is_empty() {
            bench.add_music();
        }
        bench
    }

    fn add_music(&self) {
        let music = self.path("music");
        self.library.add_folder(music.to_str().unwrap()).unwrap();
        self.wait();
    }

    fn wait(&self) {
        for _ in 0..2_000 {
            if !self.library.is_busy() {
                return;
            }
            sleep(Duration::from_millis(5));
        }
        panic!("the library didn't end");
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    fn export(&self) -> PathBuf {
        self.backup
            .export(&self.library, &self.config, None)
            .unwrap()
    }

    fn preview(&self, path: &Path) -> Result<Preview, Error> {
        let path = path.to_str().unwrap();
        self.backup.preview(&self.library, &self.config, path)
    }

    fn import(&self, path: &Path) -> Result<Imported, Error> {
        let parts = Parts {
            config: &self.config,
            library: &self.library,
            queue: &self.queue,
            history: &self.history,
            lyrics: &self.lyrics,
        };
        self.backup.import(&parts, path.to_str().unwrap())
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    /// A playlist with a commit, a change in the queue, and plays.
    fn listen(&self, titles: &[&str]) {
        let ids: Vec<_> = titles
            .iter()
            .map(|title| recording(&self.library, title))
            .collect();
        self.queue.add(&ids, None).unwrap();
        self.queue.branch("estrada").unwrap();
        self.queue.add(&ids[..1], None).unwrap();
        for (id, number) in ids.iter().zip(0..) {
            self.play(id, NOW + number * 300_000);
        }
    }

    fn play(&self, id: &str, at: i64) {
        let play = PlayRecord {
            recording_id: id.to_owned(),
            started_at: at,
            ended_at: at + 200_000,
            played_ms: 200_000,
            track_ms: 200_000,
            end_reason: EndReason::Completed,
            context_playlist_id: None,
        };
        self.library.history().record_play(play).unwrap();
    }

    /// Every row of the database, but how many scans there were.
    fn dump(&self) -> String {
        dump(&self.path("data").join(library::DATABASE))
    }

    fn jobs(&self) -> Vec<(String, JobState)> {
        let told = self.told.lock().unwrap();
        let mut jobs = Vec::new();
        for news in &*told {
            if let News::Jobs(state) = news {
                let ours = state.jobs.iter().filter(|job| job.kind.ends_with("port"));
                jobs.extend(ours.map(|job| (job.kind.clone(), job.state)));
            }
        }
        jobs.dedup();
        jobs
    }
}

fn dump(database: &Path) -> String {
    let index = Index::open(database.to_str().unwrap()).unwrap();
    let connection = index.shared_connection();
    let connection = connection.lock().unwrap_or_else(PoisonError::into_inner);
    let text = |query: &str| -> Vec<String> {
        let mut statement = connection.prepare(query).unwrap();
        let rows = statement.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let tables = text("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name");
    let mut dump = String::new();
    for table in tables {
        let columns = text(&format!("SELECT name FROM pragma_table_info('{table}')"));
        let columns: Vec<_> = columns
            .iter()
            .filter(|name| !["scan_seq", "last_seen_scan", "details_at"].contains(&name.as_str()))
            .map(|name| format!("quote({name})"))
            .collect();
        let columns = columns.join("||','||");
        let mut rows = text(&format!("SELECT {columns} FROM {table}"));
        rows.sort();
        dump += &format!("{table}\n{}\n", rows.join("\n"));
    }
    dump
}

#[test]
fn an_export_that_comes_back_is_the_same_database() {
    let bench = Bench::new(&["farol", "maré", "sal"]);
    bench.config.set("theme", "nord").unwrap();
    bench.listen(&["farol", "maré"]);
    let before = bench.dump();
    let path = bench.export();
    let date = bench.library.local_time("%Y-%m-%d").unwrap();
    assert_eq!(path, bench.path(&format!("ishell-{date}.zip")));
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    // Everything else that happens is gone afterwards.
    let sal = recording(&bench.library, "sal");
    bench.queue.branch("outra").unwrap();
    bench.queue.add(std::slice::from_ref(&sal), None).unwrap();
    bench.play(&sal, NOW + 9_000_000);
    bench.config.set("theme", "gruvbox").unwrap();
    let changed = bench.dump();
    assert_ne!(changed, before);

    let preview = bench.preview(&path).unwrap();
    let contents = |playlists, commits, queue, plays| Contents {
        playlists,
        commits,
        queue,
        plays,
    };
    assert_eq!(preview.file, contents(1, 1, 3, 2));
    assert_eq!(preview.current, contents(2, 2, 4, 3));
    let theme = &preview.config[0];
    assert_eq!(
        (theme.key.as_str(), theme.from.as_str(), theme.to.as_str()),
        ("theme", "gruvbox", "nord")
    );
    assert_eq!((preview.config.len(), preview.folders.len()), (1, 1));
    // Looking changes nothing.
    assert_eq!(bench.dump(), changed);

    let imported = bench.import(&path).unwrap();
    bench.wait();
    assert_eq!(bench.dump(), before);
    assert_eq!(imported.config, Ok(None));
    assert_eq!(bench.config.get("theme").unwrap(), "nord");
    // The config of before is not the one of this database.
    let shown = bench.backup.shown(&imported.backup);
    let refused = config::Error::Imported(shown);
    assert_eq!(bench.config.undo(), Err(refused));
    assert_eq!(bench.config.get("theme").unwrap(), "nord");
    // The copy has what was there, next to the database, and nothing is left behind.
    assert_eq!(imported.backup.parent(), Some(bench.path("data").as_path()));
    assert_eq!(dump(&imported.backup), changed);
    for left in ["export.part", "import.part"] {
        assert!(!bench.path("data").join(left).exists());
    }
    let of = |kind: &str, state| (kind.to_owned(), state);
    assert_eq!(
        bench.jobs(),
        [
            of("export", JobState::Run),
            of("export", JobState::Done),
            of("import", JobState::Run),
            of("import", JobState::Done),
        ]
    );
    // The daemon goes on with the new one.
    assert_eq!(bench.queue.playlists().unwrap().playlists.len(), 1);
    bench.queue.play().unwrap();
    bench.queue.write(None).unwrap();
}

#[test]
fn a_file_of_android_comes_in() {
    let bench = Bench::new(&["farol"]);
    bench.config.set("glyphs", "ascii").unwrap();
    bench.listen(&["farol"]);
    let path = bench.file("celular.zip", ANDROID);
    let preview = bench.preview(&path).unwrap();
    assert_eq!(preview.app, "1.0.0-rc2");
    assert!(preview.file.playlists > 0 && preview.file.plays > 0);
    let imported = bench.import(&path).unwrap();
    bench.wait();
    // The pictures of the phone aren't here.
    let about = "image ainda não existe no desktop; usando mountains";
    assert_eq!(imported.config, Ok(Some(about.to_owned())));
    assert_eq!(bench.library.contents().unwrap(), preview.file);
    let playlists = bench.queue.playlists().unwrap().playlists;
    assert!(playlists.iter().any(|playlist| playlist.name == "estrada"));
    // The config of the phone, and the part that is of this machine.
    for (key, value) in [("theme", "gruvbox"), ("nick", "teste"), ("glyphs", "ascii")] {
        assert_eq!(bench.config.get(key).unwrap(), value, "{key}");
    }
    // Only the folder of this machine, with its track. The ones of the phone are missing.
    assert_eq!(bench.library.folders().unwrap().len(), 1);
    assert_eq!(bench.library.counts().unwrap().tracks, 1);
    let index = Index::open(bench.path("data/library.sqlite3").to_str().unwrap()).unwrap();
    let sources = index.sources().unwrap();
    assert!(sources.iter().all(|source| source.kind == SourceKind::File));
    assert!(!index.missing_tracks().unwrap().is_empty());
}

/// The same tracks in the phone and here have other places, and not the same ids.
#[test]
fn the_tracks_of_a_phone_are_the_ones_of_this_machine() {
    let phone = Bench::new(&["farol", "maré", "sal"]);
    phone.listen(&["farol", "maré"]);
    let file = phone.export();
    // As if its folder were of Android.
    let bytes = fs::read(&file).unwrap();
    let database = phone.path("celular.sqlite3");
    let unpacked = archive::read(
        io::Cursor::new(bytes),
        archive::LIMITS,
        File::create(&database).unwrap(),
        |_| {},
    )
    .unwrap();
    {
        let index = Index::open(database.to_str().unwrap()).unwrap();
        let connection = index.shared_connection();
        let connection = connection.lock().unwrap();
        connection
            .execute_batch(
                // The invented tracks have the same audio, and only the tags tell them apart.
                "UPDATE source SET kind = 'saf_tree', root = 'content://tree/music';
                 UPDATE location SET audio_hash = NULL;
                 UPDATE track_identity SET audio_hash = NULL;",
            )
            .unwrap();
    }
    let database = fs::read(database).unwrap();
    let manifest = b"format=1\nschema=5\napp=1.0.0\n";
    let file = zip(&[
        ("ishell-export.txt", manifest),
        ("config.toml", unpacked.config.as_bytes()),
        ("library.sqlite3", &database),
    ]);

    let bench = Bench::new(&["farol", "sal"]);
    let farol = recording(&bench.library, "farol");
    let path = bench.file("celular.zip", &file);
    bench.import(&path).unwrap();
    bench.wait();
    // The one that is here plays, and the other waits for its file.
    let new = recording(&bench.library, "farol");
    assert_ne!(new, farol);
    assert_eq!(bench.history.track(&new).unwrap().plays, 1);
    bench.queue.play().unwrap();
    let missing = bench.library.missing(Default::default()).unwrap().items;
    let titles: Vec<_> = missing.iter().map(|track| track.title.as_str()).collect();
    assert_eq!(titles, ["maré"]);
    assert_eq!(bench.library.counts().unwrap().tracks, 2);
    // It comes, and is of the playlist again.
    put(&bench.path("music/maré.flac"), "maré");
    bench.library.scan(true).unwrap();
    bench.wait();
    assert_eq!(bench.library.missing(Default::default()).unwrap().total, 0);
}

#[test]
fn the_offsets_of_the_lyrics_follow_their_tracks() {
    let other = Bench::new(&["farol"]);
    other.listen(&["farol"]);
    let path = other.export();
    let bench = Bench::new(&["farol"]);
    let old = recording(&bench.library, "farol");
    let staged = bench.path("staged.sqlite3");
    let file = File::open(&path).unwrap();
    archive::read(
        file,
        archive::LIMITS,
        File::create(&staged).unwrap(),
        |_| {},
    )
    .unwrap();
    let staged = Staged::open(&staged).unwrap();
    let renamed = staged.adopt(bench.library.machine().unwrap()).unwrap();
    assert_eq!(renamed.len(), 1);
    assert_ne!(renamed[&old], old);
}

#[test]
fn a_file_that_is_refused_changes_nothing() {
    let bench = Bench::new(&["farol"]);
    bench.listen(&["farol"]);
    let before = bench.dump();
    let config = fs::read_to_string(bench.path("config.toml")).unwrap_or_default();
    let database = {
        let mut bytes = Vec::new();
        let file = File::open(bench.export()).unwrap();
        archive::read(file, archive::LIMITS, &mut bytes, |_| {}).unwrap();
        bytes
    };
    let mut newer = database.clone();
    newer[60..64].copy_from_slice(&99_u32.to_be_bytes());
    let mut damaged = database.clone();
    for byte in &mut damaged[5_000..9_000] {
        *byte = 0x5a;
    }
    let of = |config: &[u8], database: &[u8]| {
        let manifest = b"format=1\nschema=5\napp=1.0.0\n";
        zip(&[
            ("ishell-export.txt", manifest),
            ("config.toml", config),
            ("library.sqlite3", database),
        ])
    };
    for (bytes, expected) in [
        (b"nada".to_vec(), Error::NotAnExport),
        (ANDROID[..ANDROID.len() / 2].to_vec(), Error::Incomplete),
        (of(b"", b"nada"), Error::BadDatabase),
        (of(b"", &damaged), Error::BadDatabase),
        (of(b"", &newer), Error::TooNew),
        (of(b"[look", &database), Error::BadConfig),
        (of(b"\xff", &database), Error::BadConfig),
    ] {
        let path = bench.file("ruim.zip", &bytes);
        assert_eq!(bench.preview(&path), Err(expected.clone()));
        assert_eq!(bench.import(&path), Err(expected));
    }
    let missing = bench.path("nada.zip");
    let shown = missing.display().to_string();
    assert_eq!(bench.import(&missing), Err(Error::NotAFile(shown)));
    let relative = Error::RelativePath("x.zip".to_owned());
    assert_eq!(bench.import(Path::new("x.zip")), Err(relative));

    assert_eq!(bench.dump(), before);
    let after = fs::read_to_string(bench.path("config.toml")).unwrap_or_default();
    assert_eq!(after, config);
    // Not even a copy: there was nothing to protect.
    let mut left = fs::read_dir(bench.path("data")).unwrap();
    let is_ours = |name: &str| name.contains("import") || name.contains("export");
    assert!(!left.any(|entry| is_ours(&entry.unwrap().file_name().to_string_lossy())));
}

#[test]
fn an_export_never_replaces_a_file() {
    let bench = Bench::new(&[]);
    let first = bench.export();
    let second = bench.export();
    let date = bench.library.local_time("%Y-%m-%d").unwrap();
    assert_eq!(second, bench.path(&format!("ishell-{date}-2.zip")));
    let export = |typed: &str| {
        let backup = &bench.backup;
        backup.export(&bench.library, &bench.config, Some(typed))
    };
    let shown = first.display().to_string();
    let bytes = fs::read(&first).unwrap();
    assert_eq!(export(&shown), Err(Error::AlreadyThere(shown.clone())));
    assert_eq!(fs::read(&first).unwrap(), bytes);
    // A folder, and a name of its own.
    let folder = bench.path("music");
    let in_folder = export("~/music").unwrap();
    assert_eq!(in_folder.parent(), Some(folder.as_path()));
    assert_eq!(export("~/meu.zip"), Ok(bench.path("meu.zip")));
    assert_eq!(bench.backup.shown(&bench.path("meu.zip")), "~/meu.zip");
    let nowhere = export("~/nada/x.zip");
    assert!(matches!(nowhere, Err(Error::Files(_))));
    // A config that another ishell would refuse doesn't go out, and leaves no file.
    fs::write(bench.path("config.toml"), "[look").unwrap();
    assert!(matches!(export("~/outro.zip"), Err(Error::Config(_))));
    assert!(!bench.path("outro.zip").exists());
}

#[test]
fn only_one_runs_at_a_time() {
    let bench = Bench::new(&[]);
    let _running = bench.backup.running.lock().unwrap();
    let path = bench.path("x.zip");
    assert_eq!(bench.preview(&path), Err(Error::Busy));
    assert_eq!(bench.import(&path), Err(Error::Busy));
}

/// Another desktop has other folders. The ones that exist here stay.
#[test]
fn the_folders_of_another_desktop_come_in_if_they_are_here() {
    let other = Bench::new(&["farol"]);
    let here = other.path("mais");
    fs::create_dir(&here).unwrap();
    let gone = other.path("fora");
    {
        let index = Index::open(other.path("data/library.sqlite3").to_str().unwrap()).unwrap();
        for folder in [&here, &gone] {
            let source = SourceDescriptor {
                kind: SourceKind::File,
                root: folder.to_str().unwrap().to_owned(),
            };
            index.add_source(source).unwrap();
        }
    }
    let path = other.export();
    let bench = Bench::new(&["maré"]);
    bench.import(&path).unwrap();
    bench.wait();
    let folders = bench.library.folders().unwrap().into_iter();
    let mut folders: Vec<_> = folders.map(|folder| PathBuf::from(folder.path)).collect();
    folders.sort();
    let real = |path: PathBuf| fs::canonicalize(path).unwrap();
    let mut expected = [real(bench.path("music")), real(other.path("music")), here];
    expected.sort();
    assert_eq!(folders, expected);
}
