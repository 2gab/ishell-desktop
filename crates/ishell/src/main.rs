// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The ishell command line. The terminal interface arrives in stage D8.

mod client;
mod ctl;
mod start;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// O ishell no terminal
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
        None => {
            println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
    }
}
