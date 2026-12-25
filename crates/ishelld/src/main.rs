// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The ishell daemon. See `docs/daemon.md`.

mod commands;
mod hub;
mod lines;
mod log;
mod mpris;
mod place;
mod server;
mod session;
mod xdg;

use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use ishell_engine::News;
use ishell_engine::backup::Backup;
use ishell_engine::config::Config;
use ishell_engine::history::{self, History};
use ishell_engine::library::Library;
use ishell_engine::lyrics::{self, Lyrics};
use ishell_engine::player::{Alsa, Null, Player};
use ishell_engine::queue::{self, Queue};
use ishell_engine::stats::{self, Stats};
use ishell_engine::viz::{self, Viz};
use ishell_proto::daemon::EXIT_ALREADY_RUNNING;

use commands::Engine;
use hub::Hub;
use place::{Place, StartError};

/// O daemon do ishell. O `ishell ctl` sobe um quando precisa.
#[derive(Debug, Parser)]
#[command(version)]
struct Options {
    /// Segundos sem nenhum cliente até encerrar sozinho; 0 nunca encerra
    #[arg(
        long,
        env = "ISHELLD_IDLE_TIMEOUT",
        value_name = "SEGUNDOS",
        default_value_t = 600,
        // A year: more than that overflows some clocks.
        value_parser = clap::value_parser!(u64).range(..=31_536_000)
    )]
    idle_timeout: u64,

    /// O que vai para o log: error, warn, info, debug ou trace
    #[arg(long, value_name = "NÍVEL", default_value_t = tracing::Level::INFO)]
    log_level: tracing::Level,

    /// Para onde vai o som: alsa, ou null para descartar (é o que os testes usam)
    #[arg(
        long,
        env = "ISHELLD_AUDIO",
        value_name = "SAÍDA",
        default_value = "alsa"
    )]
    audio: Audio,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum Audio {
    Alsa,
    Null,
}

fn main() -> ExitCode {
    let options = Options::parse();
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Whoever started the daemon may have closed the other end.
            let _ = writeln!(std::io::stderr(), "ishelld: {error}");
            match error {
                StartError::AlreadyRunning => ExitCode::from(EXIT_ALREADY_RUNNING),
                StartError::Failed(_) => ExitCode::FAILURE,
            }
        }
    }
}

fn run(options: &Options) -> Result<(), StartError> {
    // The lock comes before anything that a second daemon could spoil: the log and
    // the socket of the first.
    let place = Place::take()?;
    log::start(options.log_level)?;
    let config = xdg::config()?;
    let database = xdg::database()?;
    let watched = viz::signals();
    let counted = stats::signals();
    let hub = Arc::new(Hub::new(watched.clone(), counted.clone()));
    // These follow the others, and need them to open.
    let (signals, inbox) = queue::signals();
    let (plays, played) = history::signals();
    let (sung, to_sing) = lyrics::signals();
    let news = || {
        let (hub, signals, plays) = (Arc::clone(&hub), signals.clone(), plays.clone());
        let (watched, sung, counted) = (watched.clone(), sung.clone(), counted.clone());
        move |news: News| {
            signals.hear(&news);
            plays.hear(&news);
            sung.hear(&news);
            watched.hear(&news);
            counted.hear(&news);
            hub.tell(news);
        }
    };
    let config = Arc::new(Config::open(config, news()));
    if let Err(error) = config.watch() {
        // It is still read when an interface opens.
        tracing::warn!(%error, "config.toml can't be watched");
    }
    let library = Library::open(&database, xdg::home(), news())
        .map_err(|error| StartError::failed(database.display(), error))?;
    let library = Arc::new(library);
    // What a daemon that died was playing is recorded before anything else plays.
    let history = History::open(played, &library, xdg::checkpoint()?, news())
        .map_err(|error| StartError::failed("histórico", error))?;
    let stats = Stats::start(counted.clone(), Arc::clone(&library), news())
        .map_err(|error| StartError::failed("stats", error))?;
    let lyrics = Lyrics::open(
        to_sing,
        Arc::clone(&library),
        xdg::lyrics_offsets()?,
        news(),
    )
    .map_err(|error| StartError::failed("letra", error))?;
    let player = match options.audio {
        Audio::Alsa => Player::start(Alsa, news()),
        Audio::Null => Player::start(Null, news()),
    }
    .map_err(|error| StartError::failed("player", error))?;
    let player = Arc::new(player);
    let frames = Arc::clone(&hub);
    let viz = Viz::start(watched.clone(), player.tap(), player.gauge(), move |news| {
        frames.tell(news);
    })
    .map_err(|error| StartError::failed("visualizador", error))?;
    let queue = Queue::open(
        inbox,
        Arc::clone(&library),
        Arc::clone(&player),
        {
            let config = Arc::clone(&config);
            move || config.autosave()
        },
        xdg::state()?,
        news(),
    )
    .map_err(|error| StartError::failed("fila", error))?;
    let data = database.parent().unwrap_or(&database).to_owned();
    let engine = Arc::new(Engine {
        backup: Backup::new(data, xdg::home()),
        config,
        library,
        player,
        queue,
        history,
        stats,
        lyrics,
    });
    let idle = (options.idle_timeout > 0).then(|| Duration::from_secs(options.idle_timeout));
    let done = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| StartError::failed("runtime", error))?
        .block_on(server::run(&place, idle, hub, engine));
    drop(viz);
    done
}
