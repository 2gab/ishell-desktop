// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Lines with a maximum size, whatever the other side sends.

use std::io;

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    /// Without the line break.
    Complete(Vec<u8>),
    /// It passed the limit. What is left of it is skipped by the next read.
    TooLong,
}

pub struct Lines<R> {
    reader: BufReader<R>,
    max: usize,
    skipping: bool,
}

impl<R: AsyncRead + Unpin> Lines<R> {
    pub fn new(reader: R, max: usize) -> Self {
        Self {
            reader: BufReader::new(reader),
            max,
            skipping: false,
        }
    }

    /// The next line, or `None` at the end. The last one may have no line break.
    pub async fn next(&mut self) -> io::Result<Option<Line>> {
        let mut line = Vec::new();
        loop {
            let available = self.reader.fill_buf().await?;
            if available.is_empty() {
                let last = !line.is_empty();
                return Ok(last.then_some(Line::Complete(line)));
            }
            let end = available.iter().position(|byte| *byte == b'\n');
            let part = &available[..end.unwrap_or(available.len())];
            let used = part.len() + usize::from(end.is_some());
            if self.skipping {
                self.skipping = end.is_none();
                self.reader.consume(used);
                continue;
            }
            if line.len() + part.len() > self.max {
                self.skipping = end.is_none();
                self.reader.consume(used);
                return Ok(Some(Line::TooLong));
            }
            line.extend_from_slice(part);
            self.reader.consume(used);
            if end.is_some() {
                return Ok(Some(Line::Complete(line)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(text: &str, max: usize) -> Vec<Line> {
        let mut lines = Lines::new(text.as_bytes(), max);
        let mut read = Vec::new();
        while let Some(line) = lines.next().await.unwrap() {
            read.push(line);
        }
        read
    }

    fn complete(text: &str) -> Line {
        Line::Complete(text.into())
    }

    #[tokio::test]
    async fn the_last_line_may_have_no_line_break() {
        assert_eq!(read("", 4).await, []);
        assert_eq!(
            read("a\n\nbc", 4).await,
            [complete("a"), complete(""), complete("bc")]
        );
    }

    #[tokio::test]
    async fn a_long_line_is_skipped_and_the_next_one_is_read() {
        assert_eq!(
            read("1234\n12345\nab\n", 4).await,
            [complete("1234"), Line::TooLong, complete("ab")]
        );
        // Longer than the buffer of the reader.
        let long = "x".repeat(100_000);
        assert_eq!(
            read(&format!("{long}\nab\n{long}"), 4).await,
            [Line::TooLong, complete("ab"), Line::TooLong]
        );
    }
}
