<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Daemon

`ishelld` owns the library, the queue and the audio; everything else is a client of it.
What they say to each other is in [protocol.md](protocol.md), and the why in
[adr/0001-architecture.md](adr/0001-architecture.md).

> In this stage (D4) there is a library, and no queue or audio yet. The commands that run
> are `:scan`, `:library add`, `:library ls`, `:library rm`, `:kill` and `:shutdown`. The
> others that belong to the daemon answer error -32008, "ainda não disponível nesta
> versão". The topics are `library`, `jobs` and `echo`.

## Files

| Path | Mode | |
|---|---|---|
| `$XDG_RUNTIME_DIR/ishell/` | `0700` | |
| `$XDG_RUNTIME_DIR/ishell/ishelld.sock` | `0600` | the socket; it exists while the daemon runs |
| `$XDG_RUNTIME_DIR/ishell/ishelld.lock` | `0600` | always empty, and never deleted |
| `$XDG_DATA_HOME/ishell/` | `0700` | |
| `$XDG_DATA_HOME/ishell/library.sqlite3` | | the database, opened only by the daemon; SQLite keeps a `-wal` and a `-shm` next to it |
| `$XDG_CONFIG_HOME/ishell/config.toml` | `0600` | created with only its version, and not read yet |
| `$XDG_STATE_HOME/ishell/ishelld.log` | `0600` | the log |
| `$XDG_STATE_HOME/ishell/ishelld.log.1` | `0600` | the previous log |

- Without `XDG_RUNTIME_DIR`, neither program runs. There is no fallback to `/tmp`, which
  other users can write to.
- Without the others, they are `~/.local/share`, `~/.config` and `~/.local/state`.
- The names and the formats are the ones of ishell-android. A file that exists is never
  replaced.
- The log changes files at 1 MiB, so it takes at most 2 MiB. It has who connected, as
  `user` or `ai`, and the name and the result of each command, never its arguments.

## Library

```sh
ishell ctl run ':library add ~/Music'
ishell ctl follow        # in another terminal: the progress and the result
ishell ctl library       # how much there is, and the last tracks added
ishell ctl run ':library ls'
ishell ctl run ':library rm 1'
```

- **What enters**: mp3, flac, ogg, oga, opus, m4a, m4b, mp4, aac and wav, by the extension.
  Names that start with a dot are skipped, links are followed. A file whose tags can't be
  read enters with its name as the title.
- **Folders**: one can't be inside another. `:library rm` takes a folder out of the
  library and touches no file. During a scan it is refused.
- **When it scans**: when the daemon starts, after `:library add`, with `:scan`, and two
  seconds after the last change in a folder. All of them open only the files that are new
  or have another size or time.
- **One at a time**: during a scan, `:scan` answers `scan já em andamento`, and the others
  wait for their turn. `:kill` stops it, with the number that `follow` shows: what was read
  stays, and nothing leaves the library.
- **The result** is an echo, as on Android: `: scan +12 ~1 -2` is new, changed and gone. A
  scan nobody asked for says nothing if nothing changed.
- **A deleted file** leaves the library, and its playlist items stay as unavailable. If it
  returns, they are linked to it again, by title, artist, album and duration. In this version
  of `ishell-core` that only works when the artist of the track is also the album artist.
- **A disk that is out**: a folder that is missing, or empty when it had music, stays as it
  was, and `:library ls` shows it as `fora do ar`.
- **Limits**: network folders may not tell about changes, and inotify has a maximum of
  folders (`fs.inotify.max_user_watches`). In both cases, use `:scan`.

## Life cycle

- **Start**: `ishell ctl` starts a daemon when there is none and waits up to 10 seconds
  for it. It looks for `ishelld` next to `ishell`, then in `PATH`.
- **Only one**: the daemon holds a lock on `ishelld.lock` while it runs. A second one
  ends with status 3 and touches nothing. The kernel releases the lock however the
  process ends, so after a `kill -9` the next daemon takes it and replaces the socket.
- **End**: `:shutdown`, SIGTERM or SIGINT. The daemon removes the socket, stops the scan,
  gives the clients one second to read what is left for them, and exits with status 0.
- **Idle**: after 10 minutes with no clients and no scan it ends by itself. An open `ishell ctl
  follow` is a client. The time is `--idle-timeout`, in seconds, or the variable
  `ISHELLD_IDLE_TIMEOUT`, which also reaches a daemon started by `ishell ctl`. 0 turns
  it off.
- **Slow clients**: up to 256 lines wait for a client that doesn't read. After that it
  loses events, seen as a gap in `rev`, and nobody else waits for it.

`--log-level` takes `error`, `warn`, `info`, `debug` or `trace`.

## `ishell ctl`

| Command | |
|---|---|
| `ishell ctl status` | version, pid, uptime and clients |
| `ishell ctl run ':seek 1:20'` | runs a command, with or without the `:` |
| `ishell ctl list` | every command |
| `ishell ctl library` | how much there is in the library, and the last 10 tracks added |
| `ishell ctl follow [topics]` | one line per event, until the daemon ends; `echo` and `jobs` by default |
| `ishell ctl shutdown` | stops the daemon; it never starts one |

- `--no-start` fails instead of starting a daemon.
- `--json` answers in JSON: one value, or one per line in `follow`. An error is
  `{"error":{"code":…,"message":…}}`, also on the standard output; `code` is missing when
  the error is not from the daemon.
- The exit status is 0, 1 for an error and 2 for a wrong command line. `follow` ends
  with 1 when the daemon ends.
- What deletes or discards data needs `--confirm`. The `!` of `:delete!` is not enough,
  so a script never confirms by accident.

## systemd

Optional: [ishelld.service](ishelld.service) is an example of a user unit. Copy it to
`~/.config/systemd/user/`, fix the path in `ExecStart` and run:

```sh
systemctl --user daemon-reload
systemctl --user enable --now ishelld
```

`ishell ctl` then finds that daemon, and starts none.
