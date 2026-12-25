// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tells when `config.toml` is written.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use notify::{Event, EventKind, RecursiveMode, Watcher};

use crate::library::watch::debounce;

/// An editor writes a file in more than one step.
const QUIET: Duration = Duration::from_millis(50);

/// Calls `changed` in a thread of its own.
///
/// The folder is what is watched: many editors put a new file in the place of the old one, and
/// the old one never changes again. If the config is a link, so is the folder of what it points
/// to.
pub fn start(path: &Path, changed: impl Fn() + Send + 'static) -> notify::Result<()> {
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let files = [path, &real];
    let names: Vec<OsString> = files
        .iter()
        .filter_map(|file| Some(file.file_name()?.to_owned()))
        .collect();
    let (sender, changes) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        // An error means that something may have been missed.
        let matters = event.map_or(true, |event| {
            // Reading it, as this does, is an access too.
            let is_read = matches!(event.kind, EventKind::Access(kind)
                if kind != notify::event::AccessKind::Close(notify::event::AccessMode::Write));
            let mut paths = event.paths.iter();
            let is_it = paths.any(|path| names.iter().any(|name| path.file_name() == Some(name)));
            !is_read && (is_it || event.need_rescan())
        });
        if matters {
            let _ = sender.send(());
        }
    })?;
    for folder in files.iter().filter_map(|file| file.parent()) {
        watcher.watch(folder, RecursiveMode::NonRecursive)?;
    }
    thread::Builder::new()
        .name("config".to_owned())
        .spawn(move || {
            debounce(&changes, QUIET, changed);
            drop(watcher);
        })?;
    Ok(())
}
