// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Keeps the interface connected to the daemon, in a thread of its own.

use std::os::unix::net::UnixStream;
use std::thread;
use std::time::Duration;

use ishell_proto::jsonrpc::Message;
use ishell_proto::method::Capabilities;

use crate::client::{Client, Error};

/// The first wait before trying again, which doubles until the longest. A daemon that is
/// stopping needs it to leave.
const WAIT: Duration = Duration::from_millis(300);
const LONGEST_WAIT: Duration = Duration::from_secs(2);

pub enum News {
    /// Connected, for the first time or again: nothing that was known is still true.
    Up {
        granted: Capabilities,
        /// Where the requests go.
        writer: UnixStream,
    },
    Message(Message),
    /// The connection is over, and another is being tried.
    Lost,
    /// Could not connect, with the reason. It goes on trying.
    Down(String),
}

/// Runs until nobody hears it. `connect` is told whether it is the first time.
pub fn run(connect: impl Fn(bool) -> Result<Client, Error>, tell: impl Fn(News) -> bool) {
    let mut first = true;
    let mut wait = WAIT;
    loop {
        let news = match connect(first).and_then(|client| {
            let granted = client.granted.clone();
            client
                .split()
                .map(|(reader, writer)| (reader, writer, granted))
        }) {
            Ok((mut reader, writer, granted)) => {
                wait = WAIT;
                if !tell(News::Up { granted, writer }) {
                    return;
                }
                while let Some(message) = reader.next() {
                    if !tell(News::Message(message)) {
                        return;
                    }
                }
                News::Lost
            }
            Err(error) => News::Down(error.to_string()),
        };
        if !tell(news) {
            return;
        }
        first = false;
        thread::sleep(wait);
        wait = (wait * 2).min(LONGEST_WAIT);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::path::Path;
    use std::sync::mpsc;

    use serde_json::{Value, json};

    use super::*;

    /// A daemon that takes one client, sends it `line` and dies, leaving its socket.
    fn daemon(socket: &Path, line: &str) {
        let _ = fs::remove_file(socket);
        let listener = UnixListener::bind(socket).unwrap();
        let line = line.to_owned();
        thread::spawn(move || {
            let mut stream = BufReader::new(listener.accept().unwrap().0);
            let mut request = String::new();
            stream.read_line(&mut request).unwrap();
            let request: Value = serde_json::from_str(&request).unwrap();
            let answer = json!({"jsonrpc": "2.0", "id": request["id"], "result": {
                "protocol": 1,
                "server": {"name": "fake", "version": "0"},
                "capabilities": {"effects": [], "topics": ["echo"]},
            }});
            write!(stream.get_mut(), "{answer}\n{line}\n").unwrap();
        });
    }

    #[test]
    fn it_connects_again_when_the_daemon_returns() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("socket");
        let event = |text| {
            let params = json!({"rev": 1, "text": text, "level": "info"});
            json!({"jsonrpc": "2.0", "method": "event/echo", "params": params}).to_string()
        };
        daemon(&socket, &event("one"));

        let (sender, news) = mpsc::channel();
        let path = socket.clone();
        thread::spawn(move || {
            run(
                |_| Client::connect(&path, "test"),
                |news| sender.send(news).is_ok(),
            );
        });
        let next = || news.recv_timeout(Duration::from_secs(10)).unwrap();
        let session = |text: &str| {
            let Message::Notification(message) = (match next() {
                News::Message(message) => message,
                _ => panic!("expected a message"),
            }) else {
                panic!("expected an event");
            };
            assert_eq!(message.params.unwrap()["text"], text);
            assert!(matches!(next(), News::Lost));
        };

        assert!(matches!(next(), News::Up { .. }));
        session("one");
        let News::Down(reason) = next() else {
            panic!("there is no daemon");
        };
        assert_eq!(reason, "o ishelld não está rodando");
        daemon(&socket, &event("two"));
        let up = loop {
            match next() {
                News::Down(_) => {}
                other => break other,
            }
        };
        assert!(matches!(up, News::Up { granted, .. } if granted.topics.len() == 1));
        session("two");
    }
}
