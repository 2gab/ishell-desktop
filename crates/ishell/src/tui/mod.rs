// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The terminal interface: a client of the daemon like any other.
//!
//! Two threads, one that waits for keys and one for the daemon, tell a third, which has
//! the state and draws.

mod app;
mod draw;
mod keymap;
mod kitty;
mod line;
mod link;
#[cfg(test)]
mod mode_tests;
#[cfg(test)]
mod tests;

use std::env;
use std::fs;
use std::io::{self, BufWriter, ErrorKind, IsTerminal, Stdout, Write};
use std::os::unix::net::UnixStream;
use std::panic;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ishell_view::theme::Token;
use ratatui::Terminal;
use ratatui::backend::{Backend, CrosstermBackend};
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind, MouseButton,
    MouseEventKind,
};
use ratatui::crossterm::execute;

use crate::start;
use app::App;
use draw::Depth;
use keymap::Keymap;
use kitty::Kitty;
use link::News;

/// Who this is, for the daemon.
const NAME: &str = "ishell";

/// How long the first screen waits for the daemon, so that it already has the theme.
const PATIENCE: Duration = Duration::from_millis(300);

enum Input {
    Terminal(Event),
    /// The terminal is gone.
    Closed,
    Daemon(News),
}

pub fn run() -> ExitCode {
    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        let message = "a interface do ishell precisa de um terminal; para scripts, 'ishell ctl'";
        let _ = writeln!(io::stderr(), "{message}");
        return ExitCode::FAILURE;
    }
    let mut keymap = Keymap::default();
    let problem = read_keymap(&mut keymap);
    let mut app = App::new(keymap, env::var("HOME").ok());
    if let Some(problem) = problem {
        app.warn(problem);
    }

    let (sender, inputs) = mpsc::channel();
    follow_daemon(sender.clone());
    let mut writer = None;
    let deadline = Instant::now() + PATIENCE;
    while !app.is_ready() {
        let left = deadline.saturating_duration_since(Instant::now());
        match inputs.recv_timeout(left) {
            Ok(input) => take(&mut app, input, &mut writer),
            Err(_) => break,
        }
    }

    // Only for the raw mode, the other screen and what undoes them if this one panics. Its
    // output goes in pieces of 1 KB, and a frame of the visualizer has dozens of them.
    drop(ratatui::init());
    let restore = panic::take_hook();
    app.has_pictures = kitty::is_here(env::var("TERM").ok().as_deref());
    let has_pictures = app.has_pictures;
    panic::set_hook(Box::new(move |info| {
        follow_mouse(false);
        if has_pictures {
            let _ = kitty::leave(&mut io::stdout());
        }
        restore(info);
    }));
    let _ = execute!(io::stdout(), EnableBracketedPaste);
    follow_terminal(sender);
    let whole_frames = BufWriter::with_capacity(FRAME_BYTES, io::stdout());
    let terminal = Terminal::new(CrosstermBackend::new(whole_frames));
    let outcome = terminal.and_then(|terminal| show(terminal, &mut app, &inputs, &mut writer));
    follow_mouse(false);
    if has_pictures {
        let _ = kitty::leave(&mut io::stdout());
    }
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr(), "terminal: {error}");
            ExitCode::FAILURE
        }
    }
}

/// About as much as a whole screen takes.
const FRAME_BYTES: usize = 256 * 1024;

fn show(
    mut terminal: Terminal<CrosstermBackend<BufWriter<Stdout>>>,
    app: &mut App,
    inputs: &Receiver<Input>,
    writer: &mut Option<UnixStream>,
) -> io::Result<()> {
    let variable = |name| env::var(name).ok();
    let depth = Depth::of(
        variable("COLORTERM").as_deref(),
        variable("TERM").as_deref(),
    );
    let mut has_mouse = false;
    let mut kitty = Kitty::default();
    while !app.quit {
        if app.takes_clicks() != has_mouse {
            has_mouse = !has_mouse;
            follow_mouse(has_mouse);
        }
        terminal.autoresize()?;
        if app.has_pictures {
            app.cell = kitty::cell(terminal.backend_mut().window_size().ok());
        }
        let size = terminal.get_frame().area();
        let mut screen = app.screen(size.width, size.height, now_ms());
        if let Some((area, (number, cover))) = screen.cover.zip(app.large_cover()) {
            kitty.send(terminal.backend_mut(), number, cover, area)?;
        }
        terminal.draw(|frame| {
            // It may have another size by now.
            let area = frame.area();
            if area != size {
                screen = app.screen(area.width, area.height, now_ms());
            }
            draw::paint(frame.buffer_mut(), &screen, app.theme(), depth);
            if let Some(cover) = screen.cover.filter(|_| app.has_pictures) {
                let panel = draw::rgb(app.theme().color(Token::Panel));
                kitty.place(frame.buffer_mut(), cover, panel);
            }
        })?;
        // The new screen may follow something else.
        send(app, writer);
        let first = match app.next_change_ms(now_ms()) {
            Some(ms) => inputs.recv_timeout(Duration::from_millis(ms)),
            None => inputs.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match first {
            Ok(input) => {
                take(app, input, writer);
                // What is already waiting goes on the same screen.
                while !app.quit
                    && let Ok(input) = inputs.try_recv()
                {
                    take(app, input, writer);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
    Ok(())
}

/// Asks the terminal for the clicks, or gives the mouse back to it. The command of crossterm also
/// asks for every move, and each one would draw the screen again.
fn follow_mouse(on: bool) {
    let end = if on { 'h' } else { 'l' };
    let mut out = io::stdout();
    // The buttons, and where they are in numbers of any size.
    let _ = write!(out, "\x1b[?1000{end}\x1b[?1006{end}");
    let _ = out.flush();
}

fn take(app: &mut App, input: Input, writer: &mut Option<UnixStream>) {
    match input {
        Input::Terminal(Event::Key(key)) if key.kind != KeyEventKind::Release => app.key(key),
        Input::Terminal(Event::Paste(text)) => app.paste(&text),
        Input::Terminal(Event::Mouse(mouse))
            if mouse.kind == MouseEventKind::Down(MouseButton::Left) =>
        {
            app.click(mouse.column, mouse.row);
        }
        // A new size only needs a new drawing.
        Input::Terminal(_) => {}
        Input::Closed => app.quit = true,
        Input::Daemon(News::Up {
            granted,
            writer: new,
        }) => {
            *writer = Some(new);
            app.connected(&granted);
        }
        Input::Daemon(News::Message(message)) => app.message(message),
        Input::Daemon(News::Lost) => {
            *writer = None;
            app.lost();
        }
        Input::Daemon(News::Down(reason)) => app.down(reason),
    }
    send(app, writer);
}

/// What the interface asks of the daemon.
fn send(app: &mut App, writer: &mut Option<UnixStream>) {
    for mut request in app.take_requests() {
        request.push('\n');
        if let Some(writer) = writer {
            // If it fails, the connection is over, and whoever reads it will tell.
            let _ = writer.write_all(request.as_bytes());
        }
    }
}

fn follow_daemon(sender: Sender<Input>) {
    let connect = |first| {
        if first {
            start::connect_or_start(NAME)
        } else {
            start::reconnect(NAME)
        }
    };
    thread::spawn(move || link::run(connect, |news| sender.send(Input::Daemon(news)).is_ok()));
}

fn follow_terminal(sender: Sender<Input>) {
    thread::spawn(move || {
        loop {
            let input = event::read().map_or(Input::Closed, Input::Terminal);
            let over = matches!(input, Input::Closed);
            if sender.send(input).is_err() || over {
                return;
            }
        }
    });
}

/// Changes the keymap with the one of the user, if there is one, and says what is wrong
/// with it.
fn read_keymap(keymap: &mut Keymap) -> Option<String> {
    let path = keymap_path()?;
    let problems = match fs::read_to_string(&path) {
        Ok(text) => keymap.change(&text),
        Err(error) if error.kind() == ErrorKind::NotFound => return None,
        Err(error) => vec![error.to_string()],
    };
    (!problems.is_empty()).then(|| format!("keymap.toml: {}", problems.join(" · ")))
}

fn keymap_path() -> Option<PathBuf> {
    let directory = |name| {
        let path = env::var_os(name).map(PathBuf::from);
        path.filter(|path| path.is_absolute())
    };
    directory("XDG_CONFIG_HOME")
        .or_else(|| Some(directory("HOME")?.join(".config")))
        .map(|config| config.join("ishell/keymap.toml"))
}

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_millis() as u64
}
