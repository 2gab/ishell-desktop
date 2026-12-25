// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The file of `:export`, in the format of ishell-android: a zip with [`MANIFEST`], the config
//! and the database.
//!
//! Someone else may have made the file that is read. Only the three entries of the format are
//! looked for, by their whole names; no name in the file becomes a path here, and none of them
//! is read past its limit, whatever size the file says it has.

use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::Error;

const MANIFEST: &str = "ishell-export.txt";
const CONFIG: &str = "config.toml";
const DATABASE: &str = "library.sqlite3";

/// The version of the file as a whole. It goes up when an older ishell couldn't read it.
const FORMAT: u32 = 1;

/// How much of each entry is read, in bytes.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub text: u64,
    pub database: u64,
}

/// The ones of ishell-android.
pub const LIMITS: Limits = Limits {
    text: 1 << 20,
    database: 1 << 30,
};

/// What the file has besides the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpacked {
    /// The version of ishell that made it.
    pub app: String,
    pub config: String,
}

/// `schema` is the one of the database, and `progress` hears how many of its bytes are done.
pub fn write(
    out: impl Write + Seek,
    schema: u32,
    config: &str,
    database: impl Read,
    mut progress: impl FnMut(u64),
) -> io::Result<()> {
    let mut zip = ZipWriter::new(out);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let app = env!("CARGO_PKG_VERSION");
    zip.start_file(MANIFEST, options)?;
    write!(zip, "format={FORMAT}\nschema={schema}\napp={app}\n")?;
    zip.start_file(CONFIG, options)?;
    zip.write_all(config.as_bytes())?;
    zip.start_file(DATABASE, options)?;
    copy(database, &mut zip, &mut progress)?;
    zip.finish()?.flush()
}

/// Writes the database of the file in `database`, and answers the rest.
pub fn read(
    mut file: impl Read + Seek,
    limits: Limits,
    mut database: impl Write,
    mut progress: impl FnMut(u64),
) -> Result<Unpacked, Error> {
    let mut start = Vec::new();
    file.by_ref()
        .take(4)
        .read_to_end(&mut start)
        .map_err(|_| Error::NotAnExport)?;
    file.seek(SeekFrom::Start(0))
        .map_err(|_| Error::NotAnExport)?;
    let mut zip = ZipArchive::new(BufReader::new(file)).map_err(|_| {
        // The list of what it has is at the end, and a file that was cut has none.
        if start == b"PK\x03\x04" {
            Error::Incomplete
        } else {
            Error::NotAnExport
        }
    })?;

    let mut entry = |name: &str, limit: u64, out: &mut dyn Write, progress: &mut dyn FnMut(u64)| {
        let entry = match zip.by_name(name) {
            Ok(entry) if entry.is_file() => entry,
            Ok(_) => return Err(Error::NotAnExport),
            Err(zip::result::ZipError::FileNotFound) => return Err(Error::Incomplete),
            Err(_) => return Err(Error::NotAnExport),
        };
        // What the file says about its own size is not to be trusted.
        let read = copy(entry.take(limit + 1), out, progress).map_err(|error| {
            match error.kind() {
                // The checksum, or the end before the end.
                io::ErrorKind::InvalidData
                | io::ErrorKind::InvalidInput
                | io::ErrorKind::UnexpectedEof => Error::Incomplete,
                _ => Error::Files(error.to_string()),
            }
        })?;
        if read > limit {
            return Err(Error::TooBig);
        }
        Ok(())
    };
    let mut text = |name: &str| {
        let mut text = Vec::new();
        entry(name, limits.text, &mut text, &mut |_| {})?;
        Ok(text)
    };
    let manifest = text(MANIFEST).map_err(|error| match error {
        Error::Incomplete => Error::NotAnExport,
        error => error,
    })?;
    let manifest = String::from_utf8_lossy(&manifest).into_owned();
    let field = |name: &str| {
        let mut fields = manifest.lines().filter_map(|line| line.split_once('='));
        fields.find_map(|(key, value)| (key == name).then(|| value.trim().to_owned()))
    };
    let format = field("format").and_then(|format| format.parse::<u32>().ok());
    match format {
        None => return Err(Error::NotAnExport),
        Some(format) if format > FORMAT => return Err(Error::TooNew),
        Some(_) => {}
    }
    let config = String::from_utf8(text(CONFIG)?).map_err(|_| Error::BadConfig)?;
    entry(DATABASE, limits.database, &mut database, &mut progress)?;
    Ok(Unpacked {
        app: field("app").unwrap_or_default(),
        config,
    })
}

fn copy(
    mut from: impl Read,
    to: &mut (impl Write + ?Sized),
    progress: &mut (impl FnMut(u64) + ?Sized),
) -> io::Result<u64> {
    let mut buffer = vec![0; 1 << 16];
    let mut done = 0;
    loop {
        let read = match from.read(&mut buffer) {
            Ok(0) => return Ok(done),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        to.write_all(&buffer[..read])?;
        done += read as u64;
        progress(done);
    }
}

#[cfg(test)]
pub mod tests {
    use std::io::Cursor;

    use super::*;

    const MANIFEST_1: &str = "format=1\nschema=5\napp=1.0.0\n";

    /// A zip with these entries, whatever their names.
    pub fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn unpack(bytes: &[u8], limits: Limits) -> (Result<Unpacked, Error>, Vec<u8>) {
        let mut database = Vec::new();
        let unpacked = read(Cursor::new(bytes), limits, &mut database, |_| {});
        (unpacked, database)
    }

    #[test]
    fn what_is_written_is_read() {
        let mut file = Cursor::new(Vec::new());
        let mut heard = 0;
        write(&mut file, 5, "a = 1\n", &b"banco"[..], |done| heard = done).unwrap();
        assert_eq!(heard, 5);
        let (unpacked, database) = unpack(&file.into_inner(), LIMITS);
        let app = env!("CARGO_PKG_VERSION").to_owned();
        let config = "a = 1\n".to_owned();
        assert_eq!(unpacked, Ok(Unpacked { app, config }));
        assert_eq!(database, b"banco");
    }

    #[test]
    fn an_entry_that_is_not_of_the_format_is_not_read() {
        // Each of them would be somewhere else if its name were a path.
        let file = zip(&[
            ("../../fora.txt", b"x"),
            ("/etc/fora.txt", b"x"),
            ("../library.sqlite3", b"outro"),
            ("x/config.toml", b"outro = 1"),
            (MANIFEST, MANIFEST_1.as_bytes()),
            (CONFIG, b""),
            (DATABASE, b"banco"),
            ("leia.txt", b"x"),
        ]);
        let (unpacked, database) = unpack(&file, LIMITS);
        assert_eq!(unpacked.unwrap().config, "");
        assert_eq!(database, b"banco");
        // And it doesn't take the place of the one that is missing.
        let file = zip(&[
            (MANIFEST, MANIFEST_1.as_bytes()),
            (CONFIG, b""),
            ("../library.sqlite3", b"outro"),
        ]);
        assert_eq!(unpack(&file, LIMITS), (Err(Error::Incomplete), vec![]));
    }

    #[test]
    fn an_entry_bigger_than_it_may_be_is_not_unpacked() {
        let zeros = vec![0; 4 << 20];
        let bomb = zip(&[
            (MANIFEST, MANIFEST_1.as_bytes()),
            (CONFIG, b""),
            (DATABASE, &zeros),
        ]);
        assert!(bomb.len() < 10_000);
        let limits = Limits {
            text: 100,
            database: 1 << 20,
        };
        let (unpacked, database) = unpack(&bomb, limits);
        assert_eq!(unpacked, Err(Error::TooBig));
        assert!(database.len() <= (1 << 20) + 1);
        // In the texts, with the real limit.
        for name in [MANIFEST, CONFIG] {
            let mut entries = vec![(MANIFEST, MANIFEST_1.as_bytes()), (CONFIG, b"")];
            entries.retain(|(other, _)| *other != name);
            entries.push((name, &zeros));
            assert_eq!(unpack(&zip(&entries), LIMITS).0, Err(Error::TooBig));
        }
        // One of exactly the limit is not too big.
        let fits = Limits {
            text: 100,
            database: 4 << 20,
        };
        assert!(unpack(&bomb, fits).0.is_ok());
    }

    #[test]
    fn a_file_that_is_something_else_is_told_as_such() {
        let of = |manifest: &str| {
            let entries = [
                (MANIFEST, manifest.as_bytes()),
                (CONFIG, b"".as_slice()),
                (DATABASE, b"banco"),
            ];
            zip(&entries)
        };
        for file in [
            b"".to_vec(),
            b"PK".to_vec(),
            b"qualquer coisa".to_vec(),
            zip(&[("leia.txt", b"x")]),
            of("schema=5\n"),
            of("format=um\n"),
        ] {
            assert_eq!(unpack(&file, LIMITS).0, Err(Error::NotAnExport));
        }
        assert_eq!(unpack(&of("format=2\n"), LIMITS).0, Err(Error::TooNew));
        // Cut anywhere, and with a byte of the data changed.
        let whole = of(MANIFEST_1);
        assert!(unpack(&whole, LIMITS).0.is_ok());
        for end in [10, whole.len() / 2, whole.len() - 10] {
            assert_eq!(unpack(&whole[..end], LIMITS).0, Err(Error::Incomplete));
        }
        let mut damaged = whole.clone();
        let at = whole.windows(5).position(|bytes| bytes == b"banco");
        if let Some(at) = at {
            damaged[at] ^= 1;
            assert_eq!(unpack(&damaged, LIMITS).0, Err(Error::Incomplete));
        }
    }
}
