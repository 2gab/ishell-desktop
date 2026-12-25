<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Export and import

`:export` and `:import` take the playlists, the history and the config from one ishell to another:
between two computers, or a computer and a phone. The file and the rules are the ones of
ishell-android (`app/src/main/kotlin/com/ishell/app/backup/Backup.kt` there), in both directions.

## The file

`ishell-2026-12-25.zip`, a zip with three entries, compressed with deflate:

| Entry | What it is | At most |
|---|---|---|
| `ishell-export.txt` | `format=1`, `schema=5` (the version of the database) and `app=0.1.0` (of ishell), one by line | 1 MiB |
| `config.toml` | the whole file, `[desktop]` and comments included | 1 MiB |
| `library.sqlite3` | the database of `ishell-core`, whole in one file: playlists with every commit, the queue, the history and the library | 1 GiB |

It has no audio, no covers, no lyrics and no offsets of lyrics, and no password: it says what was
listened to and when.

`format` goes up when an older ishell couldn't read the file. A file with a newer `format` or
`schema` is refused, and one with an older `schema` is brought up to date by the core.

## `:export`

- `:export` writes `ishell-<date>.zip` in the home. With a folder, it goes there; with another name,
  it has that name.
- A file that exists is never replaced. With the name of the day taken, it is `ishell-<date>-2.zip`.
- It is only readable by its owner (`0600`).
- A `config.toml` that isn't valid is said, and nothing is written: the other side would refuse it.

## `:import`

It **replaces, and merges nothing**: the queue, the playlists, the history and the library are the
ones of the file afterwards.

1. The file is read and checked whole, in `import.part`, next to the database. With anything wrong
   in it, nothing changes.
2. The interface shows what is there now, what the file has, and which keys of the config change, and
   asks. From `ishell ctl` it is refused without `--confirm`:
   `ishell ctl run ':import ~/ishell-2026-12-25.zip' --confirm`.
3. The music stops, and the database is copied to `antes-do-import-<date>-<time>.sqlite3`, next to
   it. The echo ends with where it is. If the copy fails, nothing changes.
4. Everything is replaced in one transaction: a crash leaves the old database or the new one, whole.
5. The keys of `config.toml` change in their lines.
6. A scan follows.

What is of this machine stays:

- **The folders of the library.** What the queue, the playlists and the history have goes to the
  files that are here with the same title, artist, album, number and duration (2 seconds more or
  less). What isn't here is missing, and comes back by itself when a file does; when more than one
  could be it, `:relink` asks. The folders of the phone go away, and the ones of another computer stay
  only if they exist here.
- **`[desktop]`** of the config, the comments and the order. A key that the file doesn't have gets its
  default.
- **The offsets of the lyrics**, which follow their tracks.
- The volume, `repeat` and `shuffle`.

### Taking it back

`u` doesn't take back an import, and neither the config that came with it: the config of before
would be with the database of the file. It says `o import não se desfaz com u · a cópia está em
<caminho>`. What is changed after the import is undone as always, back to it.

To have the database of before, with the daemon stopped:

```sh
ishell ctl shutdown
cd ~/.local/share/ishell
rm -f library.sqlite3-wal library.sqlite3-shm
cp antes-do-import-2026-12-25-101500.sqlite3 library.sqlite3
```

ishell never deletes these copies.

### A file from anyone

Only the three names above are looked for. Whatever else the zip has is ignored, and no name in it
becomes a path: the daemon writes only in a folder of its own, with a name of its own. No entry is
read past its limit, whatever size the zip says it has.

## Not as on Android

- `:import` without `!` shows what would change and asks. On Android, it says to use `:import!`.
- On Android the file takes the place of `config.toml`, and here only its values do.
- Android applies it when it starts again. Here the daemon goes on.
- Android keeps no copy of the database.
- The folders have to be added again on Android, and stay here.
