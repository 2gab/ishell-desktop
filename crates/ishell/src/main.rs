// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The ishell terminal interface, and `ishell ctl`.

mod client;
mod ctl;
mod start;
mod tui;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// O ishell no terminal. Sem nenhum comando, abre a interface
#[derive(Debug, Parser)]
#[command(version)]
struct Options {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Fala com o ishelld pela linha de comando
    Ctl(ctl::Options),
}

fn main() -> ExitCode {
    match Options::parse().command {
        Some(Command::Ctl(options)) => ctl::run(&options),
        None => tui::run(),
    }
}
