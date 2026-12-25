// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The config: `config.toml`, in the format of ishell-android. In this version only
//! the theme, the visualizer, the wallpapers, the autosave and the history change, and the
//! rest of the file stays as it is.

pub mod file;

use std::fmt;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ishell_proto::config::{DRAWN_WALLPAPERS, THEMES, VIZ_STYLES, WALLPAPERS};
use ishell_proto::error::IshellError;
use ishell_proto::event::{ConfigState, Echo, Level};
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject};

use crate::News;
use file::Values;
use toml::Value;

/// The keys of ishell-android that come in D15. They are not unknown options.
const LATER: [&str; 9] = [
    "density",
    "cover",
    "wallpaper_dim",
    "lyrics_style",
    "font",
    "panes",
    "fullscreen",
    "lock_on_screen_off",
    "nick",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Ishell(IshellError),
    /// The key exists, but this version doesn't change it.
    Later(String),
    /// The file can't be read, or written.
    File(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ishell(error) => error.fmt(f),
            Self::Later(key) => write!(f, "set {key}: ainda não disponível nesta versão"),
            Self::File(reason) => write!(f, "config.toml: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<Error> for ErrorObject {
    fn from(error: Error) -> Self {
        match error {
            Error::Ishell(error) => error.into(),
            Error::Later(_) => Self::new(ErrorCode::NOT_AVAILABLE, error.to_string()),
            Error::File(_) => Self::new(ErrorCode::FAILED, error.to_string()),
        }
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
    /// What was last said about the file, to say it only once.
    warning: Option<String>,
}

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
            config.refresh(&mut known);
            config.tell(&known);
        }
        config
    }

    /// Reads the file again: it may have been edited by hand.
    pub fn reload(&self) {
        let mut known = self.known();
        let before = (known.values.clone(), known.warning.clone());
        self.refresh(&mut known);
        if (&known.values, &known.warning) != (&before.0, &before.1) {
            self.tell(&known);
        }
    }

    /// What `:set key?` shows.
    pub fn get(&self, key: &str) -> Result<String, Error> {
        let values = self.known().values.clone();
        match key {
            "theme" => Ok(values.theme),
            "glyphs" => Ok(values.glyphs),
            "viz" => Ok(values.viz),
            "viz_fps" => Ok(values.viz_fps.to_string()),
            "wallpaper" => Ok(values.wallpaper),
            "player_wallpaper" => Ok(values.player_wallpaper),
            "player_cava" => Ok(on_or_off(values.player_cava)),
            "autosave" => Ok(on_or_off(values.autosave)),
            "autosave_interval" => Ok(values.autosave_interval.to_string()),
            "history" => Ok(on_or_off(values.history)),
            _ => Err(refused(key)),
        }
    }

    /// How long the changes to a playlist wait before they are saved. `None`: until
    /// someone does it.
    pub fn autosave(&self) -> Option<Duration> {
        let known = self.known();
        let seconds = known.values.autosave_interval.into();
        known.values.autosave.then(|| Duration::from_secs(seconds))
    }

    /// Changes a key, in the file first.
    pub fn set(&self, key: &str, value: &str) -> Result<(), Error> {
        let (section, new) = match key {
            "theme" => ("look", one_of(&THEMES, value)),
            "viz" => ("look", one_of(&VIZ_STYLES, value)),
            "viz_fps" => {
                let frames = value.parse().ok().and_then(file::fps);
                ("desktop", frames.map(|f| Value::Integer(f.into())))
            }
            // Android has it, and here nothing would change.
            "wallpaper" | "player_wallpaper"
                if WALLPAPERS.contains(&value) && !DRAWN_WALLPAPERS.contains(&value) =>
            {
                return Err(Error::Later(format!("{key}={value}")));
            }
            "wallpaper" | "player_wallpaper" => ("look", one_of(&WALLPAPERS, value)),
            "player_cava" => ("look", toggle(value)),
            "autosave" => ("playlist", toggle(value)),
            "history" => ("history", toggle(value)),
            "autosave_interval" => {
                let seconds = value.strip_suffix('s').unwrap_or(value).parse();
                let seconds = seconds.ok().and_then(file::interval);
                ("playlist", seconds.map(|s| Value::Integer(s.into())))
            }
            _ => return Err(refused(key)),
        };
        let new = new
            .ok_or_else(|| Error::Ishell(IshellError::InvalidArgument(format!("{key}={value}"))))?;
        let mut known = self.known();
        let text = self.text().map_err(Error::File)?;
        let changed = file::with(&text, section, key, new)
            .map_err(Error::File)?
            .text;
        if changed != text {
            replace(&self.path, &changed).map_err(|error| Error::File(error.to_string()))?;
        }
        let before = (known.values.clone(), known.warning.clone());
        self.refresh(&mut known);
        if (&known.values, &known.warning) != (&before.0, &before.1) {
            self.tell(&known);
        }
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

    /// A file that stops being valid while it is edited keeps the last values.
    fn refresh(&self, known: &mut Known) {
        let warning = match self.text().and_then(|text| file::read(&text)) {
            Ok((values, warnings)) => {
                known.values = values;
                (!warnings.is_empty()).then(|| format!("config.toml: {}", warnings.join(" · ")))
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

    fn tell(&self, known: &Known) {
        let values = &known.values;
        let values = [
            ("theme", values.theme.clone()),
            ("glyphs", values.glyphs.clone()),
            ("viz", values.viz.clone()),
            ("viz_fps", values.viz_fps.to_string()),
            ("wallpaper", values.wallpaper.clone()),
            ("player_wallpaper", values.player_wallpaper.clone()),
            ("player_cava", on_or_off(values.player_cava)),
            ("autosave", on_or_off(values.autosave)),
            ("autosave_interval", values.autosave_interval.to_string()),
            ("history", on_or_off(values.history)),
        ];
        (self.listener)(News::Config(ConfigState {
            values: values.map(|(key, value)| (key.to_owned(), value)).into(),
            warning: known.warning.clone(),
        }));
    }
}

fn one_of(options: &[&str], value: &str) -> Option<Value> {
    let known = options.contains(&value);
    known.then(|| Value::String(value.to_owned()))
}

fn toggle(value: &str) -> Option<Value> {
    match value {
        "on" | "true" => Some(Value::Boolean(true)),
        "off" | "false" => Some(Value::Boolean(false)),
        _ => None,
    }
}

fn on_or_off(on: bool) -> String {
    if on { "on" } else { "off" }.to_owned()
}

fn refused(key: &str) -> Error {
    if key == "glyphs" || LATER.contains(&key) {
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
