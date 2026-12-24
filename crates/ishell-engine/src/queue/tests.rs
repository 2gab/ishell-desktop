// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The queue over a real library and a player that drops the sound. The rules are those of
//! `QueueControllerTest`, in ishell-android.

use ishell_core::history::EndReason;
use ishell_proto::library::Page;
use tempfile::TempDir;

use super::*;
use crate::library::testing::{put, recording};
use crate::library::watch;
use crate::player::Null;

const PATIENCE: Duration = Duration::from_secs(10);

struct Fixture {
    queue: Option<Queue>,
    library: Arc<Library>,
    player: Arc<Player>,
    signals: Signals,
    news: Arc<Mutex<Vec<News>>>,
    /// In milliseconds. `None` is off.
    autosave: Arc<Mutex<Option<u64>>>,
    directory: TempDir,
}

impl Fixture {
    /// A library with one track of each title. The autosave is off.
    fn new(titles: &[&str]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let music = directory.path().join("music");
        fs::create_dir(&music).unwrap();
        for title in titles {
            put(&music.join(title).with_extension("flac"), title);
        }
        let news = Arc::new(Mutex::new(Vec::new()));
        let (signals, inbox) = signals();
        let hear = {
            let (news, signals) = (Arc::clone(&news), signals.clone());
            move |new: News| {
                signals.hear(&new);
                news.lock().unwrap().push(new);
            }
        };
        let library = Library::open_with(
            &directory.path().join("library.sqlite3"),
            None,
            watch::QUIET,
            Box::new(library::tags::read),
            None,
            Arc::new(hear.clone()),
        );
        let library = Arc::new(library.unwrap());
        library.add_folder(music.to_str().unwrap()).unwrap();
        for title in titles {
            recording(&library, title);
        }
        let player = Arc::new(Player::start(Null, hear).unwrap());
        let mut fixture = Self {
            queue: None,
            library,
            player,
            signals,
            news,
            autosave: Arc::default(),
            directory,
        };
        fixture.open(inbox);
        fixture
    }

    fn open(&mut self, inbox: Inbox) {
        let (news, autosave) = (Arc::clone(&self.news), Arc::clone(&self.autosave));
        let queue = Queue::open(
            inbox,
            Arc::clone(&self.library),
            Arc::clone(&self.player),
            move || autosave.lock().unwrap().map(Duration::from_millis),
            self.directory.path().join("state.toml"),
            move |new| news.lock().unwrap().push(new),
        );
        self.queue = Some(queue.unwrap());
    }

    /// As another daemon would find it.
    fn restart(&mut self) {
        self.queue.take().unwrap().stop(PATIENCE);
        self.player.unload().unwrap();
        self.player.set_volume(100, false).unwrap();
        self.news.lock().unwrap().clear();
        let (signals, inbox) = signals();
        self.signals = signals;
        self.open(inbox);
    }

    /// With these tracks in the queue, loose.
    fn with(titles: &[&str]) -> Self {
        let fixture = Self::new(titles);
        fixture.add(titles);
        fixture
    }

    /// The same, saved in `foco`, which is checked out.
    fn saved(titles: &[&str]) -> Self {
        let fixture = Self::with(titles);
        fixture.queue().branch("foco").unwrap();
        fixture
    }

    fn queue(&self) -> &Queue {
        self.queue.as_ref().unwrap()
    }

    fn add(&self, titles: &[&str]) {
        let ids: Vec<_> = titles.iter().map(|t| recording(&self.library, t)).collect();
        self.queue().add(&ids, None).unwrap();
    }

    fn state(&self) -> QueueState {
        let state = self.queue().shared.state();
        state.told_queue.clone().unwrap()
    }

    fn rev(&self) -> u64 {
        self.queue().shared.state().rev
    }

    fn playlist(&self) -> PlaylistState {
        let state = self.queue().shared.state();
        state.told_playlist.clone().unwrap()
    }

    fn titles(&self) -> String {
        let titles: Vec<_> = self.state().items.into_iter().map(|i| i.title).collect();
        titles.join(" ")
    }

    fn id(&self, title: &str) -> String {
        let mut items = self.state().items.into_iter();
        items.find(|item| item.title == title).unwrap().item_id
    }

    fn play(&self, title: &str) {
        self.queue().play_item(&self.id(title), self.rev()).unwrap();
    }

    fn remove(&self, title: &str) {
        self.queue().remove(&self.id(title), self.rev()).unwrap();
    }

    fn commits(&self) -> Vec<Commit> {
        match self.queue().log().unwrap().output {
            Some(Output::Commits(commits)) => commits.commits,
            other => panic!("{other:?}"),
        }
    }

    /// What the last event of the player says: the title, and if it plays.
    fn playing(&self) -> (String, bool) {
        let news = self.news.lock().unwrap();
        let last = news.iter().rev().find_map(|news| match news {
            News::Player(state) => Some(state.clone()),
            _ => None,
        });
        let last = last.unwrap_or_default();
        (last.item.map_or(String::new(), |i| i.title), last.playing)
    }

    /// What was heard since the last time this was asked: the title, the reason of the end
    /// and if it was from a playlist.
    fn heard(&self) -> Vec<(String, EndReason, bool)> {
        let mut heard = Vec::new();
        self.news.lock().unwrap().retain(|news| match news {
            News::Heard(record) => {
                let (track, _) = self.library.file(&record.recording_id).unwrap();
                let playlist = record.context_playlist_id.is_some();
                heard.push((track.title, record.end_reason, playlist));
                false
            }
            _ => true,
        });
        heard
    }

    fn echoes(&self) -> Vec<String> {
        let news = self.news.lock().unwrap();
        let echoes = news.iter().filter_map(|news| match news {
            News::Echo(echo) => Some(echo.text.clone()),
            _ => None,
        });
        echoes.collect()
    }

    fn wait(&self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !done(self) {
            assert!(Instant::now() < deadline, "{what}: {:?}", self.playing());
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn text(done: Result<Done, Error>) -> String {
    match done {
        Ok(done) => done.echo.text,
        Err(error) => error.to_string(),
    }
}

const LOOSE: &str = "E37: fila não salva · :branch <nome> ou !";
const DIRTY: &str = "E37: No write since last change (add ! to override)";

#[test]
fn items_are_added_moved_and_removed() {
    let fixture = Fixture::new(&["a", "b", "c"]);
    let queue = fixture.queue();
    assert_eq!((fixture.titles(), fixture.rev()), (String::new(), 1));
    let one = recording(&fixture.library, "a");
    assert_eq!(text(queue.add(&[one], Some(1))), ": queue add a");
    let ids = ["b", "c"].map(|title| recording(&fixture.library, title));
    assert_eq!(text(queue.add(&ids, None)), ": queue add 2 faixas");
    assert_eq!(fixture.titles(), "a b c");

    let shift = |title, direction| {
        let done = queue.shift(&fixture.id(title), fixture.rev(), direction);
        (text(done), fixture.titles())
    };
    let up = |titles: &str| (": mv up".to_owned(), titles.to_owned());
    let down = |titles: &str| (": mv down".to_owned(), titles.to_owned());
    assert_eq!(shift("c", Direction::Up), up("a c b"));
    assert_eq!(shift("c", Direction::Up), up("c a b"));
    assert_eq!(shift("a", Direction::Down), down("c b a"));
    // At the edges nothing changes, not even the revision.
    let rev = fixture.rev();
    assert_eq!(shift("c", Direction::Up), up("c b a"));
    assert_eq!(shift("a", Direction::Down), down("c b a"));
    assert_eq!(fixture.rev(), rev);

    assert_eq!(text(queue.remove(&fixture.id("b"), rev)), ": rm");
    assert_eq!(fixture.titles(), "c a");
    let unknown = queue.add(&["nope".to_owned()], None);
    assert_eq!(text(unknown), "faixa desconhecida");
    assert_eq!(text(queue.clear()), ": queue clear");
    assert_eq!(fixture.titles(), "");
    assert!(!fixture.playlist().dirty);
}

#[test]
fn an_old_revision_changes_nothing() {
    let fixture = Fixture::with(&["a", "b"]);
    let (queue, id) = (fixture.queue(), fixture.id("a"));
    let rev = fixture.rev();
    let old = rev - 1;
    let refused = [
        queue.remove(&id, old),
        queue.shift(&id, old, Direction::Down),
        queue.play_item(&id, old),
        queue.add(&[], Some(old)),
        queue.add_to("queue", &[], Some(old)),
    ];
    assert!(refused.iter().all(|done| *done == Err(Error::Stale(rev))));
    assert_eq!(fixture.titles(), "a b");
    let unknown = queue.remove("nope", rev);
    assert_eq!(text(unknown), "item desconhecido");
}

#[test]
fn next_and_previous_stop_at_the_ends_unless_it_repeats() {
    let fixture = Fixture::with(&["a", "b"]);
    let queue = fixture.queue();
    fixture.play("a");
    assert_eq!(text(queue.next()), ": next");
    assert_eq!(fixture.playing(), ("b".to_owned(), true));
    queue.next().unwrap();
    assert_eq!(fixture.playing(), ("b".to_owned(), true));

    assert_eq!(text(queue.cycle_repeat()), ": repeat all");
    queue.next().unwrap();
    assert_eq!(fixture.playing(), ("a".to_owned(), true));
    assert_eq!(text(queue.previous()), ": prev");
    assert_eq!(fixture.playing(), ("b".to_owned(), true));
    // Repeating one doesn't hold who asks for another, nor goes around.
    assert_eq!(text(queue.cycle_repeat()), ": repeat one");
    queue.previous().unwrap();
    assert_eq!(fixture.playing(), ("a".to_owned(), true));
    queue.previous().unwrap();
    assert_eq!(fixture.playing(), ("a".to_owned(), true));
    assert_eq!(text(queue.cycle_repeat()), ": repeat off");

    // Paused, it stays paused.
    fixture.player.pause().unwrap();
    queue.next().unwrap();
    assert_eq!(fixture.playing(), ("b".to_owned(), false));
}

#[test]
fn play_starts_the_queue() {
    let fixture = Fixture::new(&["a", "b"]);
    assert_eq!(text(fixture.queue().play()), "nada tocando");
    assert_eq!(text(fixture.queue().toggle()), "nada tocando");
    fixture.add(&["a", "b"]);
    assert_eq!(text(fixture.queue().toggle()), ": play");
    assert_eq!(fixture.playing(), ("a".to_owned(), true));
    assert_eq!(text(fixture.queue().toggle()), ": pause");
    assert_eq!(fixture.playing(), ("a".to_owned(), false));
}

#[test]
fn a_track_that_ends_is_followed_by_the_next() {
    let fixture = Fixture::with(&["a", "b", "c"]);
    fixture.play("a");
    // It is taken out while it plays, and goes on. After it comes what was after it.
    fixture.remove("a");
    assert_eq!(fixture.playing(), ("a".to_owned(), true));
    fixture.wait("b", |f| f.playing() == ("b".to_owned(), true));
    fixture.queue().next().unwrap();
    // The last one stops.
    fixture.wait("the end", |f| f.playing() == ("c".to_owned(), false));
    assert_eq!(fixture.echoes(), [": scan +3 ~0 -0"]);
}

#[test]
fn repeating_one_plays_it_again() {
    let fixture = Fixture::with(&["a", "b"]);
    fixture.play("a");
    fixture.queue().cycle_repeat().unwrap();
    fixture.queue().cycle_repeat().unwrap();
    let ends = |fixture: &Fixture| {
        let news = fixture.news.lock().unwrap();
        news.iter().filter(|new| matches!(new, News::Ended)).count()
    };
    fixture.wait("twice", |f| ends(f) == 2);
    fixture.wait("again", |f| f.playing() == ("a".to_owned(), true));
}

#[test]
fn an_end_that_came_late_is_ignored() {
    let fixture = Fixture::with(&["a", "b"]);
    fixture.play("a");
    fixture.signals.hear(&News::Ended);
    thread::sleep(Duration::from_millis(50));
    assert_eq!(fixture.playing(), ("a".to_owned(), true));
}

#[test]
fn what_can_not_play_is_skipped() {
    let fixture = Fixture::with(&["a", "b", "c", "d"]);
    let music = fixture.directory.path().join("music");
    fs::remove_file(music.join("b.flac")).unwrap();
    // Damaged since the scan.
    fs::write(music.join("c.flac"), "not audio").unwrap();
    fixture.play("a");
    fixture.queue().next().unwrap();
    assert_eq!(fixture.playing(), ("d".to_owned(), true));
    let echoes = fixture.echoes();
    let echo = echoes.last().unwrap();
    assert!(echo.starts_with("não deu para tocar c: "), "{echoes:?}");
    let missing = fixture.queue().play_item(&fixture.id("b"), fixture.rev());
    assert_eq!(text(missing), "faixa indisponível");
    assert_eq!(fixture.playing(), ("d".to_owned(), true));
}

#[test]
fn a_shuffle_plays_everything_once_and_leaves_the_queue_as_it_is() {
    let titles = ["a", "b", "c", "d", "e", "f"];
    let fixture = Fixture::with(&titles);
    fixture.play("c");
    assert_eq!(text(fixture.queue().toggle_shuffle()), ": shuffle on");
    assert_eq!(fixture.titles(), "a b c d e f");
    // Whoever follows the queue knows what comes, and not only what is next.
    let state = fixture.state();
    let title = |id: &String| {
        let item = state.items.iter().find(|item| item.item_id == *id);
        item.unwrap().title.clone()
    };
    let told: Vec<_> = state.order.iter().map(title).collect();
    let mut heard = vec![fixture.playing().0];
    for _ in 1..titles.len() {
        fixture.queue().next().unwrap();
        heard.push(fixture.playing().0);
    }
    fixture.queue().next().unwrap();
    assert_eq!(&fixture.playing().0, heard.last().unwrap());
    assert_eq!(heard, told);
    heard.sort();
    assert_eq!(heard, titles);
    assert_eq!(text(fixture.queue().toggle_shuffle()), ": shuffle off");
    assert!(fixture.state().order.is_empty());
    fixture.play("c");
    fixture.queue().next().unwrap();
    assert_eq!(fixture.playing().0, "d");
}

#[test]
fn the_player_says_what_comes_next() {
    let mut fixture = Fixture::with(&["a", "b", "c"]);
    // Whoever hears it gets the track and the one after it together.
    let next = |fixture: &Fixture| {
        // The queue only leaves what is next with the player: this waits for it.
        fixture.player.take_ended().unwrap();
        let news = fixture.news.lock().unwrap();
        let mut states = news.iter().rev().filter_map(|news| match news {
            News::Player(state) => Some(state.clone()),
            _ => None,
        });
        let state = states.next()?;
        state.next.map(|item| item.title)
    };
    assert_eq!(next(&fixture), None);
    fixture.play("b");
    assert_eq!(next(&fixture).as_deref(), Some("c"));
    for news in fixture.news.lock().unwrap().iter() {
        if let News::Player(state) = news
            && state.item.is_some()
        {
            assert_eq!(state.next.as_ref().unwrap().title, "c");
        }
    }
    fixture.remove("c");
    assert_eq!(next(&fixture), None);
    fixture.queue().cycle_repeat().unwrap();
    assert_eq!(next(&fixture).as_deref(), Some("a"));
    fixture.queue().cycle_repeat().unwrap();
    assert_eq!(next(&fixture).as_deref(), Some("b"));
    fixture.queue().cycle_repeat().unwrap();
    assert_eq!(next(&fixture), None);
    // Shuffled, the current one is the first.
    fixture.queue().toggle_shuffle().unwrap();
    assert_eq!(next(&fixture).as_deref(), Some("a"));

    fixture.restart();
    fixture.wait("the last track", |fixture| next(fixture).is_some());
}

#[test]
fn a_restart_keeps_everything_and_plays_nothing() {
    let mut fixture = Fixture::with(&["a", "b"]);
    fixture.play("b");
    fixture.queue().cycle_repeat().unwrap();
    fixture.queue().set_volume(70, false).unwrap();
    fixture.restart();
    assert_eq!(fixture.titles(), "a b");
    assert!(fixture.playlist().dirty);
    fixture.wait("b", |f| f.playing() == ("b".to_owned(), false));
    {
        let news = fixture.news.lock().unwrap();
        let last = news.iter().rev().find_map(|new| match new {
            News::Player(state) => Some(state),
            _ => None,
        });
        let last = last.unwrap();
        assert_eq!((last.volume, last.repeat), (70, Repeat::All));
        assert_eq!((last.position_ms, last.stopped), (0, true));
    }
    fixture.queue().play().unwrap();
    assert_eq!(fixture.playing(), ("b".to_owned(), true));
}

#[test]
fn restoring_does_not_stop_who_was_faster() {
    let mut fixture = Fixture::with(&["a", "b"]);
    fixture.play("a");
    fixture.restart();
    fixture.play("b");
    // As if its thread had only come now.
    fixture.queue().shared.restore().unwrap();
    assert_eq!(fixture.playing(), ("b".to_owned(), true));
}

#[test]
fn without_its_state_a_loose_queue_counts_as_edited() {
    let mut fixture = Fixture::saved(&["a"]);
    let head = fixture.commits()[0].short.clone();
    fixture.queue().checkout(&head, false).unwrap();
    assert!(!fixture.playlist().dirty);
    fixture.restart();
    assert!(!fixture.playlist().dirty);
    assert_eq!(fixture.playlist().commit, Some(head));

    let damage = |fixture: &mut Fixture| {
        fixture.queue.take().unwrap().stop(PATIENCE);
        fs::write(fixture.directory.path().join("state.toml"), "broken").unwrap();
        let (_, inbox) = signals();
        fixture.open(inbox);
    };
    // What is in a commit is not lost.
    damage(&mut fixture);
    assert!(!fixture.playlist().dirty);
    fixture.add(&["a"]);
    damage(&mut fixture);
    assert!(fixture.playlist().dirty);
    assert_eq!(text(fixture.queue().checkout("foco", false)), LOOSE);
}

#[test]
fn a_loose_queue_that_was_edited_is_not_lost_without_asking() {
    let fixture = Fixture::saved(&["a", "b"]);
    let queue = fixture.queue();
    let head = fixture.commits()[0].short.clone();
    assert_eq!(text(queue.checkout(&head, false)), format!(": co {head}"));
    // Nobody touched it: there is nothing to lose.
    assert_eq!(text(queue.checkout("foco", false)), ": co foco");

    queue.checkout(&head, false).unwrap();
    fixture.remove("a");
    let state = fixture.playlist();
    assert_eq!((state.checked_out, state.commit), (None, None));
    assert!(state.dirty);
    assert_eq!(text(queue.checkout("foco", false)), LOOSE);
    assert_eq!(fixture.titles(), "b");
    assert_eq!(text(queue.checkout("foco", true)), ": co foco");
    assert_eq!(fixture.titles(), "a b");
    assert!(!fixture.playlist().dirty);
    let nothing = queue.checkout("nope", false);
    assert_eq!(text(nothing), "nope não encontrado");
}

#[test]
fn a_checkout_is_ready_and_waits() {
    let fixture = Fixture::saved(&["a", "b"]);
    let queue = fixture.queue();
    fixture.play("b");
    queue.create_empty("vazia").unwrap();
    queue.checkout("vazia", false).unwrap();
    assert_eq!(fixture.playing(), (String::new(), false));
    assert_eq!(text(queue.play()), "nada tocando");
    queue.checkout("foco", false).unwrap();
    assert_eq!(fixture.playing(), ("a".to_owned(), false));
    queue.play().unwrap();
    assert_eq!(fixture.playing(), ("a".to_owned(), true));
}

#[test]
fn with_the_autosave_off_a_changed_playlist_asks_before_it_is_lost() {
    let fixture = Fixture::saved(&["a", "b"]);
    let queue = fixture.queue();
    queue.create_empty("outra").unwrap();
    let first = fixture.commits()[0].short.clone();
    fixture.remove("a");
    assert!(fixture.playlist().dirty);
    for target in ["outra", &first] {
        assert_eq!(text(queue.checkout(target, false)), DIRTY);
        assert_eq!(fixture.titles(), "b");
    }
    // By force, also for a commit.
    queue.checkout(&first, true).unwrap();
    assert_eq!(fixture.titles(), "a b");
    queue.checkout("foco", false).unwrap();
    assert_eq!(
        (fixture.titles().as_str(), fixture.commits().len()),
        ("a b", 1)
    );
    fixture.remove("a");
    queue.checkout("outra", true).unwrap();
    assert_eq!(fixture.titles(), "");
}

#[test]
fn write_commits_only_with_a_playlist_and_a_change() {
    let fixture = Fixture::with(&["a", "b"]);
    let queue = fixture.queue();
    let loose = "E32: sem playlist ativa — use :branch <nome>";
    assert_eq!(text(queue.write(None)), loose);
    assert_eq!(text(queue.branch("foco")), ": branch foco");
    assert_eq!(text(queue.write(None)), "nada para commitar");
    fixture.remove("a");
    let done = queue.write(Some("noite calma")).unwrap();
    assert_eq!(done.echo.text, ": w");
    let Some(Output::Commit(commit)) = done.output else {
        panic!("there is a commit");
    };
    assert_eq!((commit.added, commit.removed), (0, 1));
    assert_eq!(fixture.commits()[0], commit);
    assert_eq!(commit.message, "noite calma");
    let state = fixture.playlist();
    assert_eq!(state.checked_out.unwrap().head, commit.short);
    assert!(!state.dirty);
}

#[test]
fn playlists_are_created_copied_renamed_and_deleted() {
    let fixture = Fixture::with(&["a", "b"]);
    let queue = fixture.queue();
    for done in [queue.rename("x"), queue.duplicate("x")] {
        assert_eq!(text(done), "sem playlist ativa");
    }
    assert_eq!(fixture.commits(), []);
    queue.branch("foco").unwrap();
    let taken = "já existe uma playlist com esse nome";
    assert_eq!(text(queue.branch("foco")), taken);
    assert_eq!(
        text(queue.create_empty("vazia")),
        "playlist vazia criada vazia"
    );
    assert_eq!(text(queue.duplicate("cópia")), ": dup cópia");
    assert_eq!(text(queue.rename("calma")), ": rename calma");
    let list = || {
        let playlists = queue.playlists().unwrap().playlists.into_iter();
        let list = playlists.map(|p| (p.name, p.tracks, p.checked_out));
        list.collect::<Vec<_>>()
    };
    let row = |name: &str, tracks, current| (name.to_owned(), tracks, current);
    let expected = [
        row("calma", 2, true),
        row("cópia", 2, false),
        row("vazia", 0, false),
    ];
    assert_eq!(list(), expected);

    assert_eq!(text(queue.delete("nope")), "nope não encontrada");
    fixture.remove("a");
    assert_eq!(text(queue.delete("calma")), ": delete! calma");
    assert_eq!(list(), expected[1..]);
    // What was not saved goes on, loose.
    assert_eq!(fixture.titles(), "b");
    let state = fixture.playlist();
    assert_eq!((state.checked_out, state.dirty), (None, true));
}

#[test]
fn tracks_go_to_the_queue_or_to_another_playlist() {
    let fixture = Fixture::saved(&["a", "b"]);
    let queue = fixture.queue();
    queue.create_empty("outra").unwrap();
    let ids = [recording(&fixture.library, "a")];
    let done = queue.add_to("outra", &ids, None).unwrap();
    assert_eq!(done.echo.text, ": add-to outra");
    assert!(matches!(done.output, Some(Output::Commit(commit)) if commit.added == 1));
    assert_eq!(fixture.titles(), "a b");
    for target in ["queue", "foco"] {
        assert_eq!(text(queue.add_to(target, &ids, None)), ": queue add a");
    }
    assert_eq!(fixture.titles(), "a b a a");
    let nothing = queue.add_to("nope", &ids, None);
    assert_eq!(text(nothing), "nope não encontrado");

    let diff = |name| match queue.diff(name).unwrap() {
        Done {
            output: Some(Output::Diff(diff)),
            echo,
        } => (echo.text, diff),
        other => panic!("{other:?}"),
    };
    let (echo, other) = diff("outra");
    assert_eq!(echo, ": diff outra");
    assert_eq!(other.count(Change::Removed), 1);
    assert_eq!((other.lines[0].title.as_str(), other.unchanged), ("b", 1));
    // Against its own last commit.
    assert_eq!(diff("foco").1.lines, []);
    assert_eq!(text(queue.diff("nope")), "playlist desconhecida");
}

#[test]
fn a_burst_of_changes_is_one_automatic_commit() {
    let fixture = Fixture::saved(&["a", "b", "c"]);
    *fixture.autosave.lock().unwrap() = Some(300);
    for title in ["a", "b"] {
        fixture.remove(title);
        thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(fixture.commits().len(), 1);
    fixture.wait("the autosave", |f| f.commits().len() == 2);
    assert_eq!(fixture.commits()[0].removed, 2);
    fixture.wait("the echo", |f| f.echoes().last().unwrap() == ": w (auto)");
    let news = fixture.news.lock().unwrap();
    let jobs = news.iter().filter_map(|new| match new {
        News::Jobs(state) => Some(state.jobs.first()?.clone()),
        _ => None,
    });
    let jobs: Vec<_> = jobs
        .filter(|job| job.kind == "autosave")
        .map(|job| job.state)
        .collect();
    assert_eq!(jobs, [JobState::Wait, JobState::Run, JobState::Done]);
}

#[test]
fn the_autosave_comes_before_a_checkout_and_before_the_end() {
    let mut fixture = Fixture::saved(&["a", "b", "c"]);
    fixture.queue().create_empty("outra").unwrap();
    *fixture.autosave.lock().unwrap() = Some(60_000);
    fixture.remove("a");
    fixture.queue().checkout("outra", false).unwrap();
    fixture.queue().checkout("foco", false).unwrap();
    assert_eq!(
        (fixture.titles().as_str(), fixture.commits().len()),
        ("b c", 2)
    );

    fixture.remove("b");
    fixture.restart();
    assert_eq!(
        (fixture.titles().as_str(), fixture.commits().len()),
        ("c", 3)
    );
    assert!(!fixture.playlist().dirty);

    // A loose queue is never saved by itself.
    let head = fixture.commits()[0].short.clone();
    fixture.queue().checkout(&head, false).unwrap();
    fixture.remove("c");
    assert!(fixture.queue().shared.state().pending.is_none());
}

#[test]
fn turning_the_autosave_on_and_off_counts_for_what_is_there() {
    let fixture = Fixture::saved(&["a", "b"]);
    fixture.remove("a");
    let pending = |f: &Fixture| f.queue().shared.state().pending.is_some();
    assert!(!pending(&fixture));
    let config = News::Config(ishell_proto::event::ConfigState::default());
    *fixture.autosave.lock().unwrap() = Some(60_000);
    fixture.signals.hear(&config);
    fixture.wait("on", pending);
    let number = fixture
        .queue()
        .shared
        .state()
        .pending
        .as_ref()
        .unwrap()
        .number;
    let refused = fixture.library.kill(number).unwrap_err();
    assert_eq!(refused, library::Error::NotKillable(number));
    // A change that undoes itself has nothing to save.
    *fixture.autosave.lock().unwrap() = None;
    fixture.signals.hear(&config);
    fixture.wait("off", |f| !pending(f));
    assert_eq!(fixture.commits().len(), 1);
}

#[test]
fn a_file_that_leaves_and_returns_keeps_its_place() {
    let fixture = Fixture::saved(&["a", "b"]);
    let music = fixture.directory.path().join("music");
    let away = fixture.directory.path().join("a.flac");
    fixture.play("a");
    fs::rename(music.join("a.flac"), &away).unwrap();
    fixture.library.scan(true).unwrap();
    let available = |f: &Fixture| f.state().items[0].recording_id.is_some();
    fixture.wait("it left", |f| !available(f));
    // What plays goes on, and the playlist didn't change.
    assert_eq!(fixture.playing().0, "a");
    assert_eq!(fixture.titles(), "a b");
    assert!(!fixture.playlist().dirty);

    fs::rename(&away, music.join("outro nome.flac")).unwrap();
    fixture.library.scan(true).unwrap();
    fixture.wait("it is back", available);
}

#[test]
fn a_missing_track_is_listed_and_linked_to_another() {
    let fixture = Fixture::saved(&["Farol", "b"]);
    let library = &fixture.library;
    let none = library.missing(Page::default());
    assert_eq!(none.unwrap().total, 0);
    let music = fixture.directory.path().join("music");
    fs::remove_file(music.join("Farol.flac")).unwrap();
    fixture.library.scan(true).unwrap();
    fixture.wait("it left", |f| f.state().items[0].recording_id.is_none());

    let missing = library.missing(Page::default());
    let missing = missing.unwrap().items.remove(0);
    assert_eq!(missing.title, "Farol");
    assert!(missing.in_queue);
    assert_eq!((missing.playlists, missing.plays), (1, 0));
    let place = missing.place.unwrap();
    assert!(place.ends_with("music/Farol.flac"), "{place}");
    let candidates = library.candidates(&missing.identity_id).unwrap();
    assert_eq!(candidates.candidates.len(), missing.candidates as usize);

    let other = recording(library, "b");
    let unknown = library.relink(&missing.identity_id, "nope");
    assert_eq!(unknown, Err(library::Error::UnknownTrack));
    let unknown = library.relink("nope", &other).unwrap_err();
    assert_eq!(unknown.to_string(), "relink · não foi possível religar");
    let track = library.relink(&missing.identity_id, &other).unwrap();
    assert_eq!(track.title, "b");
    fixture.queue().refresh().unwrap();
    assert_eq!(fixture.state().items[0].recording_id, Some(other));
    let missing = library.missing(Page::default());
    assert_eq!(missing.unwrap().items, []);
    // It is the same playlist: no commit, and nothing to save.
    assert_eq!(fixture.commits().len(), 1);
    assert!(!fixture.playlist().dirty);
}

/// The cases of `PlayEndingsTest`, in ishell-android.
#[test]
fn only_who_goes_to_another_track_skips_it() {
    let fixture = Fixture::with(&["a", "b", "c"]);
    let queue = fixture.queue();
    let ended = |title: &str, reason, playlist| (title.to_owned(), reason, playlist);
    fixture.play("a");
    // From the start again: it is the same play.
    fixture.play("a");
    assert_eq!(fixture.heard(), []);
    fixture.play("b");
    assert_eq!(fixture.heard(), [ended("a", EndReason::Skipped, false)]);
    // In a pause too.
    queue.toggle().unwrap();
    queue.next().unwrap();
    assert_eq!(fixture.heard(), [ended("b", EndReason::Skipped, false)]);
    // It was loaded, and never played.
    queue.previous().unwrap();
    assert_eq!(fixture.heard(), []);

    // The playlist is the one of the start.
    fixture.play("b");
    queue.branch("foco").unwrap();
    queue.next().unwrap();
    assert_eq!(fixture.heard(), [ended("b", EndReason::Skipped, false)]);
    queue.play().unwrap();
    queue.checkout("foco", false).unwrap();
    assert_eq!(fixture.heard(), [ended("c", EndReason::Stopped, true)]);

    // Each lap is a play.
    queue.cycle_repeat().unwrap();
    queue.cycle_repeat().unwrap();
    fixture.play("a");
    let laps = Mutex::new(Vec::new());
    fixture.wait("two laps", |fixture| {
        let mut laps = laps.lock().unwrap();
        laps.extend(fixture.heard());
        laps.len() >= 2
    });
    let lap = ended("a", EndReason::Completed, true);
    assert_eq!(laps.into_inner().unwrap()[..2], [lap.clone(), lap]);
}

impl Fixture {
    fn play_tracks(&self, titles: &[&str], start: u32, force: bool) -> String {
        let ids: Vec<_> = titles.iter().map(|t| recording(&self.library, t)).collect();
        text(self.queue().play_tracks(&ids, start, force))
    }
}

#[test]
fn tracks_of_the_library_take_the_place_of_the_queue() {
    let fixture = Fixture::new(&["a", "b", "c"]);
    assert_eq!(fixture.play_tracks(&["a", "b"], 1, false), ": play b");
    assert_eq!(fixture.titles(), "a b");
    assert_eq!(fixture.playing(), ("b".to_owned(), true));
    // Nobody made this queue by hand: there is nothing to lose.
    assert_eq!(fixture.playlist(), PlaylistState::default());
    assert_eq!(fixture.play_tracks(&["c", "a"], 9, false), ": play a");
    assert_eq!(fixture.titles(), "c a");

    fixture.add(&["b"]);
    assert_eq!(fixture.play_tracks(&["a"], 0, false), LOOSE);
    assert_eq!(fixture.titles(), "c a b");
    assert_eq!(fixture.play_tracks(&["a"], 0, true), ": play a");
    assert_eq!(fixture.titles(), "a");

    // What can't be done changes nothing.
    let nothing = [vec![], vec!["nope".to_owned()]];
    for ids in nothing {
        let done = fixture.queue().play_tracks(&ids, 0, false);
        assert_eq!(text(done), "faixa desconhecida");
    }
    assert_eq!(fixture.titles(), "a");
}

#[test]
fn a_playlist_is_not_lost_by_playing_from_the_library() {
    let fixture = Fixture::saved(&["a", "b", "c"]);
    fixture.remove("a");
    assert_eq!(fixture.play_tracks(&["c"], 0, false), DIRTY);
    assert_eq!(fixture.titles(), "b c");
    assert_eq!(fixture.play_tracks(&["c"], 0, true), ": play c");
    assert_eq!(fixture.playlist(), PlaylistState::default());
    fixture.queue().checkout("foco", false).unwrap();
    assert_eq!(fixture.titles(), "a b c");

    // Saved first, nothing is lost.
    fixture.remove("c");
    assert_eq!(fixture.play_tracks(&["c"], 0, false), DIRTY);
    fixture.queue().write(None).unwrap();
    assert_eq!(fixture.play_tracks(&["c"], 0, false), ": play c");
    fixture.queue().checkout("foco", false).unwrap();
    assert_eq!(fixture.titles(), "a b");
    fixture.add(&["c"]);
    fixture.queue().write(None).unwrap();

    // With the autosave there is nothing to ask.
    *fixture.autosave.lock().unwrap() = Some(60_000);
    fixture.remove("b");
    assert_eq!(fixture.play_tracks(&["b"], 0, false), ": play b");
    fixture.queue().checkout("foco", false).unwrap();
    assert_eq!(fixture.titles(), "a c");
}

#[test]
fn shuffled_the_chosen_track_is_still_the_first() {
    let fixture = Fixture::new(&["a", "b", "c", "d"]);
    fixture.queue().toggle_shuffle().unwrap();
    let titles = ["a", "b", "c", "d"];
    assert_eq!(fixture.play_tracks(&titles, 2, false), ": play c");
    let mut played = vec![fixture.playing().0];
    for _ in 0..3 {
        fixture.queue().next().unwrap();
        played.push(fixture.playing().0);
    }
    played.sort();
    assert_eq!(played, titles);
}

#[test]
fn the_playlist_says_what_was_not_saved() {
    let mut fixture = Fixture::saved(&["a", "b", "c", "d"]);
    // The titles that came in, and the ones that left with what they came after.
    let changes = |fixture: &Fixture| {
        let changes = fixture.playlist().changes;
        let items = fixture.state().items;
        let title = |id: &String| {
            let item = items.iter().find(|item| item.item_id == *id);
            item.unwrap().title.clone()
        };
        let removed = changes.removed.iter();
        let removed = removed.map(|item| {
            let after = item.after.as_ref().map_or("-".to_owned(), title);
            format!("{}>{}", after, item.title)
        });
        let added: Vec<_> = changes.added.iter().map(title).collect();
        (added.join(" "), removed.collect::<Vec<_>>().join(" "))
    };
    let pair = |added: &str, removed: &str| (added.to_owned(), removed.to_owned());
    assert_eq!(changes(&fixture), pair("", ""));

    fixture.remove("a");
    fixture.remove("c");
    fixture.remove("d");
    assert_eq!(changes(&fixture), pair("", "->a b>c b>d"));
    fixture.add(&["d"]);
    assert_eq!(changes(&fixture), pair("d", "->a b>c b>d"));
    let queue = fixture.queue();
    let id = fixture.id("d");
    queue.shift(&id, fixture.rev(), Direction::Up).unwrap();
    assert_eq!(changes(&fixture), pair("d", "->a b>c b>d"));

    // After a restart it is not known where they were.
    fixture.restart();
    assert_eq!(changes(&fixture), pair("d", "b>a b>c b>d"));

    fixture.queue().write(None).unwrap();
    assert_eq!(changes(&fixture), pair("", ""));
    fixture.remove("b");
    fixture.queue().delete("foco").unwrap();
    assert!(fixture.playlist().dirty);
    assert_eq!(changes(&fixture), pair("", ""));
}

#[test]
fn an_old_commit_is_compared_with_the_last() {
    let fixture = Fixture::saved(&["a", "b"]);
    fixture.remove("a");
    let queue = fixture.queue();
    queue.write(None).unwrap();
    let commits = queue.commits().unwrap().commits;
    assert_eq!(commits.len(), 2);
    let diff = queue.compare(&commits[1].short).unwrap();
    assert_eq!((diff.lines.len(), diff.unchanged), (1, 1));
    assert_eq!(diff.lines[0].kind, Change::Added);
    assert_eq!(diff.lines[0].title, "a");
    assert_eq!(queue.compare("foco").unwrap().lines, []);
    let unknown = queue.compare("nope").unwrap_err();
    assert_eq!(unknown.to_string(), "nope não encontrado");
    assert_eq!(fixture.echoes(), [": scan +2 ~0 -0"]);
}
