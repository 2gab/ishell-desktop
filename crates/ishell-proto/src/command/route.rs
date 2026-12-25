// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Who runs what was typed.

use super::call::{
    BranchArgs, Call, CheckoutArgs, LyricsOffsetArgs, NameArgs, NoArgs, NumberArgs, PathArgs,
    PlayArgs, SeekArgs, SetArgs, VolumeArgs, WriteArgs, interface_command, not_on_desktop,
};
use super::parser::{CONFIG_MODE, Command, parse};
use super::spec;
use crate::error::IshellError;
use crate::jsonrpc::{ErrorCode, ErrorObject};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// The daemon runs it.
    Daemon {
        call: Call,
        /// The `!` was typed. It is a hint for the interface, which then sends
        /// `confirm: true`; the daemon never takes it as a confirmation.
        forced: bool,
    },
    /// The interface runs it: modes, pickers, lists, and the commands that lack a
    /// path, which it asks for.
    Interface(Command),
    /// The interface completes it with what is selected and sends the call.
    Selection(Command),
    /// It exists on Android and does nothing here.
    NotOnDesktop,
}

/// Parses a line and says who runs it.
pub fn route(line: &str) -> Result<Route, IshellError> {
    let command = parse(line)?;
    let mut forced = false;
    let call = match command {
        Command::SwitchMode(mode) if !mode_exists(mode) => {
            let typed = line.strip_prefix(':').unwrap_or(line).trim();
            return Err(IshellError::UnknownCommand(typed.to_owned()));
        }
        Command::SwitchMode(_)
        | Command::Quit
        | Command::OpenOptionPicker(_)
        | Command::Stats { .. }
        | Command::Monitor
        | Command::About
        | Command::VizFullScreen
        | Command::Help
        | Command::AddRoot { path: None }
        | Command::Export { path: None }
        | Command::Import { path: None, .. } => return Ok(Route::Interface(command)),
        Command::QueueAddSelection
        | Command::PlaySelection { .. }
        | Command::RemoveSelected
        | Command::MoveSelected(_)
        | Command::AddTo(_)
        | Command::Relink => return Ok(Route::Selection(command)),
        Command::Lock | Command::Unlock | Command::PickWallpaper => {
            return Ok(Route::NotOnDesktop);
        }
        Command::Play => Call::Play(PlayArgs::default()),
        Command::Pause => Call::Pause(NoArgs {}),
        Command::Toggle => Call::Toggle(NoArgs {}),
        Command::Stop => Call::Stop(NoArgs {}),
        Command::Next => Call::Next(NoArgs {}),
        Command::Previous => Call::Previous(NoArgs {}),
        Command::Seek { ms } => Call::Seek(SeekArgs {
            // The parser takes longer times than any track, but not than this.
            position_ms: i64::try_from(ms).unwrap_or(i64::MAX),
            relative: false,
        }),
        Command::SeekBy { ms } => Call::Seek(SeekArgs {
            position_ms: ms,
            relative: true,
        }),
        Command::SetVolume(percent) => Call::SetVolume(VolumeArgs {
            percent: percent.into(),
            relative: false,
        }),
        Command::ChangeVolume(percent) => Call::SetVolume(VolumeArgs {
            percent: percent.into(),
            relative: true,
        }),
        Command::CycleRepeat => Call::CycleRepeat(NoArgs {}),
        Command::ToggleShuffle => Call::ToggleShuffle(NoArgs {}),
        Command::Scan => Call::Scan(NoArgs {}),
        Command::AddRoot { path: Some(path) } => Call::AddRoot(PathArgs { path }),
        Command::ListRoots => Call::ListRoots(NoArgs {}),
        Command::RemoveRoot(number) => Call::RemoveRoot(NumberArgs { number }),
        Command::ClearQueue => Call::ClearQueue(NoArgs {}),
        Command::Write { message } => Call::Write(WriteArgs { message }),
        Command::CreateBranch(name) => Call::CreateBranch(BranchArgs { name, empty: false }),
        Command::Checkout { target, force } => {
            forced = force;
            Call::Checkout(CheckoutArgs { target, force })
        }
        Command::Log => Call::Log(NoArgs {}),
        Command::Diff(name) => Call::Diff(NameArgs { name }),
        Command::RenamePlaylist(name) => Call::Rename(NameArgs { name }),
        Command::DuplicatePlaylist(name) => Call::Duplicate(NameArgs { name }),
        Command::DeletePlaylist { name, force } => {
            forced = force;
            Call::Delete(NameArgs { name })
        }
        Command::SetOption { key, value } => Call::Set(SetArgs {
            key,
            value: Some(value),
        }),
        Command::QueryOption(key) => Call::Set(SetArgs { key, value: None }),
        Command::ResetConfig => Call::ResetConfig(NoArgs {}),
        Command::Undo => Call::Undo(NoArgs {}),
        Command::LyricsOffset { ms, relative } => {
            Call::LyricsOffset(LyricsOffsetArgs { ms, relative })
        }
        Command::ClearHistory => Call::ClearHistory(NoArgs {}),
        Command::Messages => Call::Messages(NoArgs {}),
        Command::Export { path: Some(path) } => Call::Export(PathArgs { path }),
        Command::Import {
            path: Some(path),
            force,
        } => {
            forced = force;
            Call::Import(PathArgs { path })
        }
        Command::Kill(number) => Call::Kill(NumberArgs { number }),
        Command::Shutdown => Call::Shutdown(NoArgs {}),
    };
    Ok(Route::Daemon { call, forced })
}

/// The same for the daemon, which has no screen to complete a line with.
pub fn call_from_line(line: &str) -> Result<Call, ErrorObject> {
    let typed = line.strip_prefix(':').unwrap_or(line).trim();
    match route(line)? {
        Route::Daemon { call, .. } => Ok(call),
        Route::Interface(
            Command::AddRoot { .. } | Command::Export { .. } | Command::Import { .. },
        ) => Err(IshellError::ArgumentRequired(typed.to_owned()).into()),
        Route::Interface(_) => Err(interface_command(typed)),
        Route::Selection(_) => Err(ErrorObject::new(
            ErrorCode::SELECTION_REQUIRED,
            format!("{typed}: falta dizer qual item"),
        )),
        Route::NotOnDesktop => Err(not_on_desktop()),
    }
}

/// The numbers of the modes are aliases in the table: `:2` is `:player`.
fn mode_exists(mode: i32) -> bool {
    mode == CONFIG_MODE || spec::find(&mode.to_string()).is_some()
}
