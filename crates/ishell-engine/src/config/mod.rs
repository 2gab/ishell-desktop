// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The config: `config.toml`, in the format of ishell-android. A change touches only the value
//! that changed, and is written at once.

pub mod file;
mod watch;

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ishell_proto::backup::ConfigChange;
use ishell_proto::config::{DRAWN_WALLPAPERS, WALLPAPERS};
use ishell_proto::error::IshellError;
use ishell_proto::event::{ConfigEntry, ConfigState, Echo, Level};
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject};

use crate::News;
use file::{Changed, USED, Values};

/// The keys of ishell-android that may come. They are not unknown options.
const LATER: [&str; 4] = ["density", "cover", "wallpaper_dim", "panes"];

/// The ones that a computer has no use for.
const NOT_HERE: [&str; 3] = ["font", "fullscreen", "lock_on_screen_off"];

/// How many changes can be undone.
const MOST_UNDONE: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Ishell(IshellError),
    /// The key exists, but this version doesn't change it.
    Later(String),
    /// The key exists, and is only for Android.
    NotHere(String),
    /// The file can't be read, or written.
    File(String),
    NothingToUndo,
    /// The last thing that changed it was an import. Where the copy of the database is.
    Imported(String),
    /// The file is not the one that the last change left.
    ChangedSince,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ishell(error) => error.fmt(f),
            Self::Later(key) => write!(f, "set {key}: ainda não disponível nesta versão"),
            Self::NotHere(key) => write!(f, "set {key}: não se aplica no desktop"),
            Self::File(reason) => write!(f, "config.toml: {reason}"),
            Self::NothingToUndo => f.write_str("nada para desfazer em config.toml"),
            Self::Imported(copy) => {
                write!(f, "o import não se desfaz com u · a cópia está em {copy}")
            }
            Self::ChangedSince => {
                f.write_str("config.toml mudou por fora depois disso · nada foi desfeito")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<Error> for ErrorObject {
    fn from(error: Error) -> Self {
        let code = match error {
            Error::Ishell(error) => return error.into(),
            Error::Later(_) => ErrorCode::NOT_AVAILABLE,
            Error::NotHere(_) => ErrorCode::NOT_ON_DESKTOP,
            Error::File(_) | Error::NothingToUndo | Error::Imported(_) | Error::ChangedSince => {
                ErrorCode::FAILED
            }
        };
        Self::new(code, error.to_string())
    }
}

pub struct Config {
    path: PathBuf,
    listener: Box<dyn Fn(News) + Send + Sync>,
    known: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    values: Values,
    entries: Vec<ConfigEntry>,
    /// What to say beside a key that the file has right, and that can't do what it says.
    notices: BTreeMap<&'static str, String>,
    /// What was last said about the file, to say it only once.
    warning: Option<String>,
    /// The last changes made here, the newest last.
    changes: Vec<Change>,
    /// Where the copy of the database is, if the changes come after an import.
    imported: Option<String>,
}

struct Change {
    /// The key.
    what: String,
    /// Where it was, if it was there.
    line: Option<u32>,
    before: String,
    after: String,
}

/// What was undone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    pub what: String,
    /// Where it is now. Without it, the file no longer has it.
    pub line: Option<u32>,
}

/// What [`Config::reset`] is in the changes.
const DEFAULTS: &str = "padrões";

impl Config {
    /// Reads the file and tells what is in it. One that can't be read is not touched, and
    /// everything has its default.
    pub fn open(path: PathBuf, listener: impl Fn(News) + Send + Sync + 'static) -> Self {
        let config = Self {
            path,
            listener: Box::new(listener),
            known: Mutex::default(),
        };
        {
            let mut known = config.known();
            // The defaults, for when it is not valid.
            known.entries = file::entries("", &known.values, &[]);
            config.refresh(&mut known);
            config.tell(&known);
        }
        config
    }

    /// Reads the file again each time that something writes it, from now on.
    pub fn watch(self: &Arc<Self>) -> notify::Result<()> {
        let config = Arc::downgrade(self);
        watch::start(&self.path, move || {
            if let Some(config) = config.upgrade() {
                config.reload();
            }
        })
    }

    /// Reads the file again: it may have been edited by hand.
    pub fn reload(&self) {
        self.refresh_and_tell(&mut self.known());
    }

    /// What `:set key?` shows.
    pub fn get(&self, key: &str) -> Result<String, Error> {
        self.known().values.get(key).ok_or_else(|| refused(key))
    }

    /// How long the changes to a playlist wait before they are saved. `None`: until
    /// someone does it.
    pub fn autosave(&self) -> Option<Duration> {
        let known = self.known();
        let seconds = known.values.autosave_interval.into();
        known.values.autosave.then(|| Duration::from_secs(seconds))
    }

    /// Whether the player goes on the D-Bus of the session.
    pub fn mpris(&self) -> bool {
        self.known().values.mpris
    }

    /// What to show beside a key, for as long as it is so: the file is right, and something
    /// outside of it keeps the key from working.
    pub fn set_notice(&self, key: &'static str, notice: Option<String>) {
        let mut known = self.known();
        if known.notices.get(key) == notice.as_ref() {
            return;
        }
        match notice {
            Some(notice) => known.notices.insert(key, notice),
            None => known.notices.remove(key),
        };
        self.tell(&known);
    }

    /// Changes a key, in the file first, and says in which line it is. `None` if it already had
    /// this value there.
    pub fn set(&self, key: &str, value: &str) -> Result<Option<u32>, Error> {
        let Some((section, _)) = USED.iter().find(|(_, used)| *used == key) else {
            return Err(refused(key));
        };
        let is_wallpaper = matches!(key, "wallpaper" | "player_wallpaper");
        if is_wallpaper && WALLPAPERS.contains(&value) && !DRAWN_WALLPAPERS.contains(&value) {
            // Android has it, and here nothing would change.
            return Err(Error::Later(format!("{key}={value}")));
        }
        let new = file::typed(key, value)
            .ok_or_else(|| Error::Ishell(IshellError::InvalidArgument(format!("{key}={value}"))))?;
        let mut known = self.known();
        let before = self.text().map_err(Error::File)?;
        let Changed { text, line } = file::with(&before, section, key, new).map_err(Error::File)?;
        if text == before {
            self.refresh_and_tell(&mut known);
            return Ok(None);
        }
        self.write(&mut known, key, before, text)?;
        Ok(Some(line))
    }

    /// Gives its default to every key of this version that has another value. What is only for
    /// Android stays. `false` if there was nothing to change.
    pub fn reset(&self) -> Result<bool, Error> {
        let mut known = self.known();
        let before = self.text().map_err(Error::File)?;
        let (values, problems) = file::read(&before).map_err(Error::File)?;
        let mut text = before.clone();
        for entry in file::entries(&before, &values, &problems) {
            let default = Values::default().get(&entry.key);
            let Some(default) = default.filter(|_| entry.used) else {
                continue;
            };
            // One that is not valid has the default already, but not in the file.
            if entry.value != default || entry.warning.is_some() {
                let value = file::typed(&entry.key, &default).unwrap_or_else(|| default.into());
                let changed = file::with(&text, &entry.section, &entry.key, value);
                text = changed.map_err(Error::File)?.text;
            }
        }
        if text == before {
            return Ok(false);
        }
        self.write(&mut known, DEFAULTS, before, text)?;
        Ok(true)
    }

    /// The text of the file, if it can be read.
    pub(crate) fn whole(&self) -> Result<String, Error> {
        let text = self.text().map_err(Error::File)?;
        file::read(&text).map_err(Error::File)?;
        Ok(text)
    }

    /// What [`import`](Self::import) would change, of what this version uses.
    pub(crate) fn changes_of(&self, imported: &str) -> Result<Vec<ConfigChange>, Error> {
        let before = self.text().map_err(Error::File)?;
        let after = file::merged(&before, imported).map_err(Error::File)?;
        let [(before, _), (after, _)] = [file::read(&before), file::read(&after)]
            .map(|read| read.map_err(Error::File))
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?
            .try_into()
            .unwrap_or_else(|_| unreachable!("there are two"));
        let changes = USED.into_iter().filter_map(|(_, key)| {
            let (from, to) = (before.get(key)?, after.get(key)?);
            (from != to).then(|| ConfigChange {
                key: key.to_owned(),
                from,
                to,
            })
        });
        Ok(changes.collect())
    }

    /// Takes the values of another config, after its database. What is only of this machine stays,
    /// as do the comments. Nothing from here back is undone, even if this fails: the config of
    /// before is not the one of this database. `copy` is where the database of before is.
    /// Answers with what to say of the values that this version doesn't draw.
    pub(crate) fn import(&self, imported: &str, copy: String) -> Result<Option<String>, Error> {
        let mut known = self.known();
        known.changes.clear();
        known.imported = Some(copy);
        let before = self.text().map_err(Error::File)?;
        let after = file::merged(&before, imported).map_err(Error::File)?;
        if after != before {
            replace(&self.path, &after).map_err(|error| Error::File(error.to_string()))?;
        }
        self.refresh_and_tell(&mut known);
        Ok(known.values.about_images())
    }

    /// Takes back the last change made here, byte by byte. Another one before it may follow, up
    /// to the last import.
    pub fn undo(&self) -> Result<Undone, Error> {
        let mut known = self.known();
        let Some(change) = known.changes.last() else {
            let imported = known.imported.clone();
            return Err(imported.map_or(Error::NothingToUndo, Error::Imported));
        };
        if self.text().map_err(Error::File)? != change.after {
            return Err(Error::ChangedSince);
        }
        replace(&self.path, &change.before).map_err(|error| Error::File(error.to_string()))?;
        let undone = Undone {
            what: change.what.clone(),
            line: change.line,
        };
        known.changes.pop();
        self.refresh_and_tell(&mut known);
        Ok(undone)
    }

    /// Writes the file, and remembers what it was.
    fn write(
        &self,
        known: &mut Known,
        what: &str,
        before: String,
        after: String,
    ) -> Result<(), Error> {
        replace(&self.path, &after).map_err(|error| Error::File(error.to_string()))?;
        // From the text, since the file may have been edited since it was last read.
        let entries = file::read(&before).map_or(Vec::new(), |(values, problems)| {
            file::entries(&before, &values, &problems)
        });
        let entry = entries.iter().find(|entry| entry.used && entry.key == what);
        if known.changes.len() == MOST_UNDONE {
            known.changes.remove(0);
        }
        known.changes.push(Change {
            what: what.to_owned(),
            line: entry.and_then(|entry| entry.line),
            before,
            after,
        });
        self.refresh_and_tell(known);
        Ok(())
    }

    /// Nothing is left halfway by a panic.
    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn text(&self) -> Result<String, String> {
        match fs::read_to_string(&self.path) {
            Ok(text) => Ok(text),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
            Err(error) => Err(error.to_string()),
        }
    }

    fn refresh_and_tell(&self, known: &mut Known) {
        let before = self.state(known);
        self.refresh(known);
        if self.state(known) != before {
            self.tell(known);
        }
    }

    /// A file that stops being valid while it is edited keeps the last values.
    fn refresh(&self, known: &mut Known) {
        let read = self.text().and_then(|text| {
            let (values, problems) = file::read(&text)?;
            let entries = file::entries(&text, &values, &problems);
            Ok((values, problems, entries))
        });
        let warning = match read {
            Ok((values, problems, entries)) => {
                (known.values, known.entries) = (values, entries);
                let texts: Vec<_> = problems.into_iter().map(|problem| problem.text).collect();
                (!texts.is_empty()).then(|| format!("config.toml: {}", texts.join(" · ")))
            }
            Err(reason) => Some(format!("config.toml: não deu para ler ({reason})")),
        };
        if known.warning != warning {
            known.warning = warning;
            if let Some(text) = known.warning.clone() {
                let level = Level::Warn;
                (self.listener)(News::Echo(Echo { text, level }));
            }
        }
    }

    fn state(&self, known: &Known) -> ConfigState {
        let mut entries = known.entries.clone();
        for entry in entries.iter_mut().filter(|entry| entry.used) {
            // What is wrong in the file comes first.
            if entry.warning.is_none() {
                entry.warning = known.notices.get(entry.key.as_str()).cloned();
            }
        }
        let value = |(_, key): (&str, &str)| Some((key.to_owned(), known.values.get(key)?));
        ConfigState {
            values: USED.into_iter().filter_map(value).collect(),
            warning: known.warning.clone(),
            path: self.path.to_string_lossy().into_owned(),
            entries,
        }
    }

    fn tell(&self, known: &Known) {
        (self.listener)(News::Config(self.state(known)));
    }
}

fn refused(key: &str) -> Error {
    if NOT_HERE.contains(&key) {
        Error::NotHere(key.to_owned())
    } else if LATER.contains(&key) {
        Error::Later(key.to_owned())
    } else {
        Error::Ishell(IshellError::UnknownOption(key.to_owned()))
    }
}

/// A crash halfway leaves the old file, whole. If the path is a link, as in a repository
/// of dotfiles, the file it points to is the one replaced.
pub(crate) fn replace(path: &Path, text: &str) -> io::Result<()> {
    let path = match fs::canonicalize(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => path.to_owned(),
        found => found?,
    };
    let mode = fs::metadata(&path).map_or(0o600, |data| data.permissions().mode() & 0o777);
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".tmp");
    let temporary = path.with_file_name(name);
    let written = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.set_permissions(Permissions::from_mode(mode))?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temporary, &path));
    if written.is_err() {
        // The error that matters is the first.
        let _ = fs::remove_file(&temporary);
    }
    written
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// A config in its own directory, and what it told.
    struct Bench {
        directory: tempfile::TempDir,
        told: Arc<Mutex<Vec<String>>>,
    }

    impl Bench {
        fn new(text: &str) -> Self {
            let bench = Self {
                directory: tempfile::tempdir().unwrap(),
                told: Arc::default(),
            };
            fs::write(bench.path(), text).unwrap();
            bench
        }

        fn path(&self) -> PathBuf {
            self.directory.path().join("config.toml")
        }

        fn text(&self) -> String {
            fs::read_to_string(self.path()).unwrap()
        }

        fn open(&self) -> Config {
            let told = Arc::clone(&self.told);
            Config::open(self.path(), move |news| {
                let text = match news {
                    News::Config(state) => state.values["theme"].clone(),
                    News::Echo(echo) => echo.text,
                    _ => unreachable!(),
                };
                told.lock().unwrap().push(text);
            })
        }

        fn told(&self) -> Vec<String> {
            std::mem::take(&mut self.told.lock().unwrap())
        }
    }

    #[test]
    fn a_theme_is_saved_and_told() {
        let bench = Bench::new("# meu\nschema_version = 1\n");
        let config = bench.open();
        assert_eq!(bench.told(), ["ishell"]);
        config.set("theme", "gruvbox").unwrap();
        assert_eq!(bench.told(), ["gruvbox"]);
        assert_eq!(config.get("theme").unwrap(), "gruvbox");
        let expected = "# meu\nschema_version = 1\n\n[look]\ntheme = \"gruvbox\"\n";
        assert_eq!(bench.text(), expected);
        assert_eq!(fs::read_dir(bench.directory.path()).unwrap().count(), 1);

        config.set("theme", "gruvbox").unwrap();
        assert_eq!(bench.told(), [""; 0]);
    }

    #[test]
    fn the_autosave_changes_as_on_android() {
        let bench = Bench::new("");
        let config = bench.open();
        assert_eq!(config.autosave(), Some(Duration::from_secs(30)));
        config.set("autosave_interval", "60s").unwrap();
        assert_eq!(config.get("autosave_interval").unwrap(), "60");
        assert_eq!(config.autosave(), Some(Duration::from_secs(60)));
        config.set("autosave", "false").unwrap();
        assert_eq!(config.get("autosave").unwrap(), "off");
        assert_eq!(config.autosave(), None);
        let expected = "[playlist]\nautosave_interval = 60\nautosave = false\n";
        assert_eq!(bench.text(), expected);
        for (key, value) in [("autosave", "maybe"), ("autosave_interval", "15")] {
            let error = config.set(key, value).unwrap_err().to_string();
            assert_eq!(error, format!("E474: Invalid argument: {key}={value}"));
        }
    }

    #[test]
    fn the_history_is_turned_off() {
        let bench = Bench::new("");
        let config = bench.open();
        assert_eq!(config.get("history").unwrap(), "on");
        config.set("history", "off").unwrap();
        assert_eq!(config.get("history").unwrap(), "off");
        assert_eq!(bench.text(), "[history]\nhistory = false\n");
        let error = config.set("history", "clear").unwrap_err().to_string();
        assert_eq!(error, "E474: Invalid argument: history=clear");
    }

    #[test]
    fn the_mpris_is_on_and_a_notice_stays_beside_it() {
        let bench = Bench::new("");
        let config = bench.open();
        assert!(config.mpris());
        let warning = |config: &Config| {
            let entries = config.state(&config.known()).entries;
            let entry = entries.into_iter().find(|entry| entry.key == "mpris");
            entry.unwrap().warning
        };
        assert_eq!(warning(&config), None);
        bench.told();
        for _ in 0..2 {
            config.set_notice("mpris", Some("sem D-Bus".to_owned()));
        }
        // Told once, and still there after the file is read again.
        assert_eq!(bench.told(), ["ishell"]);
        config.set("mpris", "off").unwrap();
        assert_eq!(bench.text(), "[desktop]\nmpris = false\n");
        assert!(!config.mpris());
        assert_eq!(warning(&config).as_deref(), Some("sem D-Bus"));
        // It is not of the file.
        assert_eq!(config.known().warning, None);

        fs::write(bench.path(), "[desktop]\nmpris = 1\n").unwrap();
        config.reload();
        assert!(config.mpris());
        let invalid = "desktop.mpris inválido, usando true";
        assert_eq!(warning(&config).as_deref(), Some(invalid));
        fs::write(bench.path(), "").unwrap();
        config.reload();
        config.set_notice("mpris", None);
        assert_eq!(warning(&config), None);
    }

    #[test]
    fn the_visualizer_is_changed_where_android_has_it() {
        let bench = Bench::new("");
        let config = bench.open();
        for (key, default, new) in [
            ("viz", "bars", "off"),
            ("wallpaper", "none", "mountains"),
            ("player_wallpaper", "cava", "none"),
            ("player_cava", "off", "on"),
            ("viz_fps", "30", "15"),
        ] {
            assert_eq!(config.get(key).unwrap(), default);
            config.set(key, new).unwrap();
            assert_eq!(config.get(key).unwrap(), new);
        }
        let expected = concat!(
            "[look]\nviz = \"off\"\nwallpaper = \"mountains\"\n",
            "player_wallpaper = \"none\"\nplayer_cava = true\n\n[desktop]\nviz_fps = 15\n",
        );
        assert_eq!(bench.text(), expected);
    }

    #[test]
    fn a_wrong_key_or_value_changes_nothing() {
        let bench = Bench::new("");
        let config = bench.open();
        let refused = |key, value| config.set(key, value).unwrap_err().to_string();
        assert_eq!(refused("nope", "1"), "E518: Unknown option: nope");
        assert_eq!(refused("theme", "x"), "E474: Invalid argument: theme=x");
        assert_eq!(refused("viz", "full"), "E474: Invalid argument: viz=full");
        assert_eq!(
            refused("viz_fps", "90"),
            "E474: Invalid argument: viz_fps=90"
        );
        assert_eq!(
            refused("wallpaper", "image"),
            "set wallpaper=image: ainda não disponível nesta versão"
        );
        assert_eq!(
            refused("density", "compact"),
            "set density: ainda não disponível nesta versão"
        );
        assert_eq!(refused("font", "14"), "set font: não se aplica no desktop");
        assert_eq!(bench.text(), "");
    }

    #[test]
    fn a_file_edited_by_hand_is_read_again() {
        let bench = Bench::new("");
        let config = bench.open();
        fs::write(bench.path(), "[look]\ntheme = \"nord\"\n").unwrap();
        config.reload();
        config.reload();
        assert_eq!(bench.told(), ["ishell", "nord"]);

        // Broken: the theme stays, it is said once, and the file is not touched.
        fs::write(bench.path(), "[look\n").unwrap();
        config.reload();
        config.reload();
        let broken = "config.toml: não deu para ler (linha 1)";
        assert_eq!(bench.told(), [broken, "nord"]);
        assert_eq!(config.get("theme").unwrap(), "nord");
        assert!(config.set("theme", "matrix").is_err());
        assert_eq!(bench.text(), "[look\n");
    }

    #[test]
    fn a_key_in_the_wrong_section_is_told_until_it_is_fixed() {
        let bench = Bench::new("[look]\nglyphs = \"nerd\"\n");
        let config = bench.open();
        let warning = "config.toml: glyphs em [look] é ignorado; use [desktop]";
        assert_eq!(bench.told(), [warning, "ishell"]);
        assert_eq!(config.known().warning.as_deref(), Some(warning));
        // It stays where it is, and the others still change.
        config.set("theme", "nord").unwrap();
        assert_eq!(bench.told(), ["nord"]);
        assert!(bench.text().contains("glyphs = \"nerd\""));
        fs::write(bench.path(), "[desktop]\nglyphs = \"nerd\"\n").unwrap();
        config.reload();
        assert_eq!(config.known().warning, None);
        assert_eq!(config.get("glyphs").unwrap(), "nerd");
    }

    #[test]
    fn a_change_says_its_line_and_is_undone() {
        let text = "# meu\n[look]\ntheme = \"nord\" # noite\n\n[playlist]\nautosave = false\n";
        let bench = Bench::new(text);
        let config = bench.open();
        assert_eq!(config.undo(), Err(Error::NothingToUndo));
        assert_eq!(config.set("theme", "gruvbox"), Ok(Some(3)));
        assert_eq!(config.set("theme", "gruvbox"), Ok(None));
        assert_eq!(config.set("viz", "wave"), Ok(Some(4)));
        let undone = |what: &str, line| {
            let what = what.to_owned();
            Ok(Undone { what, line })
        };
        assert_eq!(config.undo(), undone("viz", None));
        assert!(!bench.text().contains("viz"));
        assert_eq!(config.undo(), undone("theme", Some(3)));
        assert_eq!(bench.text(), text);
        assert_eq!(
            bench.told(),
            ["nord", "gruvbox", "gruvbox", "gruvbox", "nord"]
        );

        // What was done by hand since is not lost.
        config.set("theme", "gruvbox").unwrap();
        let edited = format!("{}# mais\n", bench.text());
        fs::write(bench.path(), &edited).unwrap();
        assert_eq!(config.undo(), Err(Error::ChangedSince));
        assert_eq!(bench.text(), edited);
    }

    #[test]
    fn nothing_is_undone_past_an_import() {
        let bench = Bench::new("[look]\ntheme = \"nord\"\n");
        let config = bench.open();
        config.set("viz", "wave").unwrap();
        let copy = "~/antes.sqlite3";
        let refused = Err(Error::Imported(copy.to_owned()));
        for theme in ["gruvbox", "matrix", "matrix"] {
            let other = format!("[look]\ntheme = \"{theme}\"\n");
            config.import(&other, copy.to_owned()).unwrap();
            let after = bench.text();
            assert!(after.contains(theme));
            assert_eq!(config.undo(), refused);
            assert_eq!(bench.text(), after);
        }
        // What is changed after it is undone, and only that.
        let after = bench.text();
        config.set("theme", "dracula").unwrap();
        assert_eq!(config.undo().unwrap().what, "theme");
        assert_eq!(bench.text(), after);
        assert_eq!(config.undo(), refused);
        // The database is another one even if the config doesn't take the values.
        config.set("theme", "dracula").unwrap();
        assert!(config.import("[look", copy.to_owned()).is_err());
        assert_eq!(config.undo(), refused);
    }

    #[test]
    fn the_defaults_return_and_the_rest_stays() {
        let bench = Bench::new(concat!(
            "# meu\n[look]\ntheme = \"nord\" # noite\nviz = 3\nfont = 14\n",
            "wallpaper = \"image\"\n[profile]\nnick = \"ana\"\n[outra]\na = 1\n",
        ));
        let before = bench.text();
        let config = bench.open();
        assert_eq!(config.reset(), Ok(true));
        let expected = concat!(
            "# meu\n[look]\ntheme = \"ishell\" # noite\nviz = \"bars\"\nfont = 14\n",
            "wallpaper = \"none\"\n[profile]\nnick = \"\"\n[outra]\na = 1\n",
        );
        assert_eq!(bench.text(), expected);
        assert_eq!(config.reset(), Ok(false));
        assert_eq!(config.undo().unwrap().what, "padrões");
        assert_eq!(bench.text(), before);
    }

    #[test]
    fn what_another_program_writes_is_seen_at_once() {
        for linked in [false, true] {
            let bench = Bench::new("");
            let real = tempfile::tempdir().unwrap();
            let real = real.path().join("ishell.toml");
            let written = if linked {
                fs::create_dir_all(real.parent().unwrap()).unwrap();
                fs::rename(bench.path(), &real).unwrap();
                std::os::unix::fs::symlink(&real, bench.path()).unwrap();
                real.clone()
            } else {
                bench.path()
            };
            let config = Arc::new(bench.open());
            config.watch().unwrap();
            let sees = |theme: &str| {
                for _ in 0..1_000 {
                    if config.get("theme").unwrap() == theme {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                panic!("{theme} was not seen, linked: {linked}");
            };
            fs::write(&written, "[look]\ntheme = \"nord\"\n").unwrap();
            sees("nord");
            // As many editors do.
            let other = written.with_extension("swp");
            fs::write(&other, "[look]\ntheme = \"matrix\"\n").unwrap();
            fs::rename(other, &written).unwrap();
            sees("matrix");
        }
    }

    #[test]
    fn a_link_and_the_permissions_stay() {
        let bench = Bench::new("");
        let real = bench.directory.path().join("dotfiles.toml");
        fs::rename(bench.path(), &real).unwrap();
        fs::set_permissions(&real, Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(&real, bench.path()).unwrap();
        bench.open().set("theme", "nord").unwrap();
        assert!(fs::symlink_metadata(bench.path()).unwrap().is_symlink());
        assert_eq!(bench.text(), "[look]\ntheme = \"nord\"\n");
        let mode = fs::metadata(&real).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644);
    }
}
