// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The config: `config.toml`, in the format of ishell-android. In this version only the
//! theme changes, and the rest of the file stays as it is.

pub mod file;

use std::fmt;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use ishell_proto::config::THEMES;
use ishell_proto::error::IshellError;
use ishell_proto::event::{ConfigState, Echo, Level};
use ishell_proto::jsonrpc::{ErrorCode, ErrorObject};

use crate::News;
use file::Values;

/// The keys of ishell-android that come in D15. They are not unknown options.
const LATER: [&str; 16] = [
    "density",
    "viz",
    "cover",
    "wallpaper",
    "player_wallpaper",
    "player_cava",
    "wallpaper_dim",
    "lyrics_style",
    "font",
    "panes",
    "fullscreen",
    "autosave",
    "autosave_interval",
    "history",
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
            config.tell(&known.values);
        }
        config
    }

    /// Reads the file again: it may have been edited by hand.
    pub fn reload(&self) {
        let mut known = self.known();
        let before = known.values.clone();
        self.refresh(&mut known);
        if known.values != before {
            self.tell(&known.values);
        }
    }

    /// What `:set key?` shows.
    pub fn get(&self, key: &str) -> Result<String, Error> {
        let values = self.known().values.clone();
        match key {
            "theme" => Ok(values.theme),
            "glyphs" => Ok(values.glyphs),
            _ => Err(refused(key)),
        }
    }

    /// Changes a key, in the file first.
    pub fn set(&self, key: &str, value: &str) -> Result<(), Error> {
        if key != "theme" {
            return Err(refused(key));
        }
        if !THEMES.contains(&value) {
            let argument = format!("{key}={value}");
            return Err(Error::Ishell(IshellError::InvalidArgument(argument)));
        }
        let mut known = self.known();
        let text = self.text().map_err(Error::File)?;
        let changed = file::with_theme(&text, value).map_err(Error::File)?;
        if changed != text {
            replace(&self.path, &changed).map_err(|error| Error::File(error.to_string()))?;
        }
        let before = known.values.clone();
        self.refresh(&mut known);
        if known.values != before {
            self.tell(&known.values);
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
                (!warnings.is_empty()).then(|| warnings.join(" · "))
            }
            Err(reason) => Some(format!("não deu para ler ({reason})")),
        };
        if known.warning != warning {
            known.warning = warning;
            if let Some(warning) = &known.warning {
                (self.listener)(News::Echo(Echo {
                    text: format!("config.toml: {warning}"),
                    level: Level::Warn,
                }));
            }
        }
    }

    fn tell(&self, values: &Values) {
        let values = [("theme", &values.theme), ("glyphs", &values.glyphs)];
        (self.listener)(News::Config(ConfigState {
            values: values
                .map(|(key, value)| (key.to_owned(), value.clone()))
                .into(),
        }));
    }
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
fn replace(path: &Path, text: &str) -> io::Result<()> {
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
    fn a_wrong_key_or_value_changes_nothing() {
        let bench = Bench::new("");
        let config = bench.open();
        let refused = |key, value| config.set(key, value).unwrap_err().to_string();
        assert_eq!(refused("nope", "1"), "E518: Unknown option: nope");
        assert_eq!(refused("theme", "x"), "E474: Invalid argument: theme=x");
        assert_eq!(
            refused("viz", "wave"),
            "set viz: ainda não disponível nesta versão"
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
        assert_eq!(bench.told(), ["config.toml: não deu para ler (linha 1)"]);
        assert_eq!(config.get("theme").unwrap(), "nord");
        assert!(config.set("theme", "matrix").is_err());
        assert_eq!(bench.text(), "[look\n");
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
