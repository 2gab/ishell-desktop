<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Daemon

`ishelld` owns the library, the queue and the audio; everything else is a client of it.
What they say to each other is in [protocol.md](protocol.md), and the why in
[adr/0001-architecture.md](adr/0001-architecture.md).

> In this stage (D16) there is a library, a player, a queue, playlists, the listening
> history and its stats, the visualizer, the lyrics and [MPRIS](#mpris). These commands still answer error -32008, "ainda não disponível nesta versão":
> `:messages` and the keys of `:set`
> that are not in [Config](#config). The topics are `player`, `queue`, `playlist`,
> `library`, `jobs`, `history`, `stats`, `lyrics`, `config`, `echo`, `viz`, `levels` and
> `monitor`.

## Files

| Path | Mode | |
|---|---|---|
| `$XDG_RUNTIME_DIR/ishell/` | `0700` | |
| `$XDG_RUNTIME_DIR/ishell/ishelld.sock` | `0600` | the socket; it exists while the daemon runs |
| `$XDG_RUNTIME_DIR/ishell/ishelld.lock` | `0600` | always empty, and never deleted |
| `$XDG_DATA_HOME/ishell/` | `0700` | |
| `$XDG_DATA_HOME/ishell/library.sqlite3` | | the database, opened only by the daemon; SQLite keeps a `-wal` and a `-shm` next to it |
| `$XDG_DATA_HOME/ishell/antes-do-import-*.sqlite3` | `0600` | the database before each `:import`, never deleted; see [export.md](export.md) |
| `$XDG_DATA_HOME/ishell/lyrics_offsets.tsv` | `0600` | what `:lyrics offset` set for each track; see [Lyrics](#lyrics) |
| `$XDG_CONFIG_HOME/ishell/config.toml` | `0600` | created with only its version; see [Config](#config) |
| `$XDG_STATE_HOME/ishell/state.toml` | `0600` | what a restart keeps; see [Queue](#queue) |
| `$XDG_STATE_HOME/ishell/play-checkpoint.txt` | `0600` | what is playing, while it plays; see [History](#history) |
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
- **The result** is an echo: `: scan +12 ~1 -2` is new, changed and gone, and a zero isn't
  there. Without changes it is `: scan · nada mudou`, or nothing if nobody asked for the scan.
- **A deleted file** leaves the library, and its playlist items stay as unavailable. If it
  returns, or comes in with another name, they are linked to it again when it is certainly
  the same track. When more than one could be, none is chosen, and the echo ends with
  `· 1 em dúvida, :relink`.
- **The audio hash** (`ishell-audiohash`, prefix `a1`) comes after the scan, in a thread of
  its own, because it takes reading each file whole. It is the job `audio hash`: one file at
  a time, first the ones that the queue and the playlists need, and only the new and the
  changed ones. A scan or `:kill` stops it, and after the next scan it goes on from where it
  was. The hash is of the audio alone, so a file with another name and other tags is still
  the same track. A file that has none (a format the core doesn't know, a damaged file)
  stays without it, and nothing is said.
- **A disk that is out**: a folder that is missing, or empty when it had music, stays as it
  was, and `:library ls` shows it as `fora do ar`.
- **Limits**: network folders may not tell about changes, and inotify has a maximum of
  folders (`fs.inotify.max_user_watches`). In both cases, use `:scan`.

## Config

`config.toml` has the format of ishell-android. These are the keys that do something here:

```toml
[look]
theme = "gruvbox"     # ishell, tokyonight, gruvbox, catppuccin, nord, dracula, matrix, discovery
viz = "bars"            # bars, blocks, mirror, wave, off
wallpaper = "none"      # cava, mountains, none: behind every mode but the player
player_wallpaper = "cava"  # the same, behind the player
player_cava = false     # the visualizer over the wallpaper of the player
lyrics_style = "cursor" # cursor, typewriter: how the current line of the lyrics is drawn

[playlist]
autosave = true         # saves the changes to a playlist by itself
autosave_interval = 30  # after this many seconds: 10 to 120, in steps of 10

[history]
history = true          # records what plays

[profile]
nick = "ana"            # in the modeline: one word of up to 16 characters, or nothing

[desktop]
glyphs = "nerd"         # unicode (the default), nerd, ascii
viz_fps = 30            # frames of the visualizer a second, at most: 5 to 60
mpris = true            # the media keys and playerctl, through the D-Bus of the session
```

- **`:set theme=gruvbox`** writes the key at once and tells every interface. Only that value changes
  in the file: comments, order and spaces stay, byte by byte. A key that isn't there goes to the
  end of its section, and a section that isn't there to the end of the file. The echo says where:
  `✓ theme gravado em config.toml:12 · u desfaz`.
- **`:undo`**, or `:u`, takes back the last change that was made here, and again the one before it.
  The file goes back to exactly what it was. If something else wrote the file since, nothing is
  undone, and the echo says so. The daemon forgets the changes when it stops. An `:import` is not
  undone, nor anything from before it: see [export.md](export.md).
- **`:set all&`** gives the default back to every key above, and `:undo` takes that back too. What
  is only for Android stays.
- **Only for Android**: `density`, `cover`, `wallpaper_dim`, `font`, `panes`, `fullscreen` and
  `lock_on_screen_off` stay in the file as they are. `:set` refuses them.
- On Android the default of `wallpaper` is `mountains`; here it is `none`. `system` and
  `image`, which only Android has, stay in the file. `system` is the same as `none`. In the place
  of `image` there are the mountains, or `cava` in the player, and the key says so: `image ainda
  não existe no desktop; usando mountains`.
- **Edited by hand**: the daemon follows the file, and every interface shows what changed at once. A
  config that is a link is followed where it points to.
- **What is not read is told**: a key that doesn't exist, or that is in the wrong section, as in
  `config.toml: glyphs em [look] é ignorado; use [desktop]`. The rest of the file counts, and
  nothing is moved. The daemon says it when it reads the file, and the interface each time it
  opens. The keys that only Android uses are right, and nothing is said of them.
- **`intervalo`**, the old name of `autosave_interval`, is still read, as on Android, and the
  daemon says to use the new one. With both in the file, the new one counts.
- **A file that is not valid** is never written over. The daemon says which line is wrong,
  and uses the last values it read, or the defaults.

## Export and import

`:export` and `:import` are in [export.md](export.md). Each one is a job, `export` or `import`, that
can't be stopped. Only one runs at a time, and the music goes on during an export. While it works it
uses `export.part` or `import.part`, next to the database; what a daemon that died left there goes
away the next time.

## Queue

- **It is in the database**, as the worktree of the playlists of `ishell-core`, so it
  survives a restart and has the same format as on Android. What has no place there is in
  `state.toml`: the item that was playing, the volume, repeat, shuffle, and whether a loose
  queue was edited. After a restart that item is loaded, at its start, and waits for
  `:play`.
- **Who changes it** says which revision was seen. If someone else changed the queue
  since, the command is refused with "a fila mudou" (-32003) and nothing happens.
- **`:next` and `:prev`** stop at the ends, unless everything repeats. Repeating one track
  counts only for a track that ends by itself.
- **Shuffle** changes only what plays next: the queue stays in its order. A new track goes
  somewhere after the current one.
- **A track that is unavailable** is skipped, and a damaged one too, with an echo.
- **Removing what plays** doesn't stop it. When it ends, what was after it comes next.

## Playlists

- **A playlist has commits**, as a branch of git. `:branch foco` saves the queue in a new
  one and `:co foco` puts it in the queue. From then on, `:w` saves what changed.
- **Autosave**: after `autosave_interval` with no changes, the daemon makes the commit by
  itself, with the echo `: w (auto)`. It is the job `autosave`. It also does it before a
  checkout and before the daemon ends. A loose queue is never saved by itself.
- **What would be lost** is refused with E37: changes with the autosave off, or a loose
  queue that was edited. `:co! foco`, with `confirm`, discards them. With the autosave
  on, even `:co!` makes the commit first, as on Android: nothing is discarded.
- **`:co a1f3c`** puts an old commit of the current playlist in the queue, loose. That is
  how to go back: there is no other undo.

## History

- **Who records it** is the daemon, whatever is open. The history is in the database, as on
  Android, and never leaves this machine.
- **What is recorded** is everything that plays, however short: when it started and ended, how
  long it was heard, why it ended and the playlist that was checked out. The time heard is
  the time playing: a pause adds nothing, nor does what a seek skips, and what is heard
  again counts again. Each lap of a track that repeats is recorded apart.
- **What counts as a play** is decided when it is read, by `ishell-core`: a track of 30
  seconds or more, of which half, or 4 minutes, was heard. The numbers and the last tracks
  have only that.
- **How it ended**: `completed` got to its end, `skipped` is only when someone goes to
  another track, `stopped` is everything else (`:stop`, a checkout, the end of the
  daemon) and `error` is a file that broke. Choosing the track that is already playing
  starts it over, and it is the same play.
- **If the daemon dies**, the next one records what was playing, as `stopped`, from
  `play-checkpoint.txt`. That file is written every 30 seconds, at a pause and as soon as
  the track counts, so a play that counted is not lost. When the daemon ends normally,
  what was playing is recorded right then.
- **`:set history=off`** stops recording and deletes nothing. What matters is how it is when
  the track ends. A checkpoint left by a daemon that died is then dropped.
- **`:history clear`**, with `confirm`, deletes everything, what doesn't count too. The
  playlists, the library and the config stay. What is playing is recorded when it ends.
- **A track that leaves the library** keeps its plays, and gets them back when it returns or
  with `relink`.

## Missing tracks

When a file is gone and the scan isn't sure of what it is now, `relink` links it to
another track of the library, in the queue, the playlists, their old commits and the
history. No commit is made. If it was the wrong track, the same `relink` with another
one replaces it.

## Audio

- **Formats**: mp3, flac, ogg/vorbis, opus, m4a/aac, aac and wav. Opus is decoded by the
  libopus of the system, in mono or stereo; the others by symphonia.
- **Path**: decoder → resampler, if the file has another rate → two seconds of buffer →
  volume → ALSA. On a desktop with PipeWire, ALSA goes through it (`pipewire-alsa` on
  Arch). The device is asked for 48 kHz in stereo.
- **Volume**: only of ishell, from 0 to 100, on a cubic curve. A restart
  keeps it.
- **Seek**: exact to the sample. Past the end is the end: playing, the track stops.
- **End**: the next of the [queue](#queue) plays. After the last one the track stops at
  its start, and `player` tells it. There is no echo.
- **A file that can't be played** is an error in the echo, and what was playing goes on.
- **The device goes away**: the track pauses, with an echo, and the daemon tries to open
  the device again, after 1 second and then less and less often, up to every 30. When it
  is back there is another echo, and the track waits for `:play`: music never starts by
  itself on another speaker. With PipeWire, changing the output only moves the stream, and
  the music goes on.
- **Nothing playing** for 5 seconds closes the device.
- `--audio null` (or `ISHELLD_AUDIO=null`) drops the sound, at the pace of a sound card.
  The tests use it.

## MPRIS

The daemon is `org.mpris.MediaPlayer2.ishell` on the D-Bus of the session, at
`/org/mpris/MediaPlayer2`. For the keys of i3 and a bar, see the
[README](../README.md#media-keys-and-i3).

```sh
playerctl -p ishell play-pause
playerctl -p ishell metadata
playerctl -p ishell position 30
```

- **The same commands**: what comes from the bus runs as the command of any client does, with
  its echo, and is `client=mpris` in the log.
- **The name**: when another ishelld has it, this one is
  `org.mpris.MediaPlayer2.ishell.instance<pid>`.
- **`Metadata`**: `mpris:trackid`, `mpris:length`, `xesam:title`, and `xesam:artist` and
  `xesam:album` when the track has them. `mpris:artUrl` is there only when the cover is a file
  in the folder of the track: one that is inside the audio has no address.
- **`CanGoNext` and `CanGoPrevious`** are of the queue as it is: at its end, without repeat, there
  is no next, and `Next` does nothing.
- **`Position`** is never told by itself, as the specification says: who wants it asks. A jump is
  told, with `Seeked`. `SetPosition` with the id of another track, or a time out of this one, does
  nothing.
- **`LoopStatus`, `Shuffle` and `Volume`** are the ones of the queue, and can be changed. The
  volume goes from 0 to 1. `Rate` is always 1.
- **What isn't there**: to quit, to raise a window, to open an address, or a `DesktopEntry`.
- **Without a session bus**, or when it goes away, the daemon goes on without it, says why once in
  the log and beside `mpris` in the config, and tries again every 30 seconds.
- **Turned off** with `:set mpris=off`, at once. `:set mpris=on` brings it back.
- What is on the bus is not a client: a bar that listens doesn't keep an idle daemon from ending.

## Visualizer

- **Who does the math** is the daemon, from the samples it plays, before the volume: the bars
  are the same with the volume at 0. The interfaces only draw.
- **The scale is the one of Android**: 2048 samples with a Hann window, bars from 30 Hz to
  16 kHz in equal steps to the ear, a gain that follows the music, and bars that rise at once
  and fall as if dropped.
- **Only for who subscribes**: with nobody subscribed, paused or with `viz = "off"`, the player
  copies nothing and the thread of the visualizer sleeps. The levels don't depend on `viz`.
- **The pace** is the one that the interface asks for, and never more than `viz_fps`.

## Lyrics

- **Only local files**, in the order of Android: the `.lrc` with the name of the track, in its
  folder, as `farol.lrc` for `farol.flac`; what is synced in the tags; and then the text that
  isn't. The `.lrc` comes first even without times. In the tags they are `SYLT` and `USLT`
  (mp3, aac, wav), `LYRICS` and `UNSYNCEDLYRICS` (flac, ogg, opus) and `©lyr` (m4a). Any of the
  texts may be a `.lrc`.
- **What a `.lrc` may have**: `[mm:ss]` with up to three digits of fraction, many times in one
  line, `<mm:ss.xx>` before each word and `[offset:±ms]`. UTF-8, UTF-16 with its mark, or
  Latin-1. A line that isn't valid is skipped. One of more than 512 KiB is not read.
- **When they are read**: when the track changes, as soon as a `.lrc` is written, renamed or
  deleted in a folder of the library, after a scan, and when an interface opens the mode or
  asks with `state/get`.
- **`:lyrics offset +100`** brings the lyrics 100 ms earlier, `-100` delays them and `0` goes
  back, up to 30 seconds. It is of the track, stays after a restart, and is added to the
  `[offset:]` of the file. The `.lrc` and the tags are never written.

## Life cycle

- **Start**: `ishell ctl` starts a daemon when there is none and waits up to 10 seconds
  for it. It looks for `ishelld` next to `ishell`, then in `PATH`.
- **Only one**: the daemon holds a lock on `ishelld.lock` while it runs. A second one
  ends with status 3 and touches nothing. The kernel releases the lock however the
  process ends, so after a `kill -9` the next daemon takes it and replaces the socket.
- **End**: `:shutdown`, SIGTERM or SIGINT. The daemon removes the socket, saves what
  the autosave had left, stops the music and the scan, records what was playing, gives the clients one second to read what is left for them, and exits with status 0.
- **Idle**: after 10 minutes with no clients, no music and no scan it ends by itself. An open `ishell ctl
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
| `ishell ctl library <words>` | the tracks that have every word, with their ids |
| `ishell ctl queue` | the queue, with the position of each item |
| `ishell ctl queue add <id>…` | adds tracks to the end, by the ids of `library` |
| `ishell ctl queue play <n>`, `rm <n>`, `mv <n> up`, `mv <n> down` | plays, removes or moves the item at a position |
| `ishell ctl queue clear --confirm` | empties the queue |
| `ishell ctl playlists` | the playlists; `*` is the one that is checked out |
| `ishell ctl playlists new <name>` | creates an empty one |
| `ishell ctl add-to <playlist> <id>…` | adds tracks to a playlist without touching the queue |
| `ishell ctl relink` | the missing tracks, with the id of each |
| `ishell ctl relink <missing>` | what it may be now, and why |
| `ishell ctl relink <missing> <id>` | links it to a track of the library |
| `ishell ctl history` | how many plays there are, those of the current track, and the last 10 tracks played |
| `ishell ctl history track <id>` | the plays of a track |
| `ishell ctl history clear --confirm` | deletes the history |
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

Optional: [ishelld.service](../packaging/systemd/ishelld.service) is a user unit that starts the
daemon with the graphical session, and again if it fails. The package installs it; how to have it
without the package is in the [README](../README.md#the-daemon-with-the-session).

```sh
systemctl --user enable --now ishelld
```

- **It doesn't end when idle**: the unit has `--idle-timeout 0`, which comes before
  `ISHELLD_IDLE_TIMEOUT`.
- **`ishell` and `ishell ctl` find that daemon**, and start none. If one of them had already
  started another, the unit ends with status 3 and is not tried again: `ishell ctl shutdown`, and
  then `systemctl --user start ishelld`.
- **`:shutdown` stops it** until the next session or `systemctl --user start ishelld`.
- **It needs `graphical-session.target`**, which GNOME and KDE start. An i3 opened by `startx` or by
  a display manager doesn't, and there `enable` alone never starts the daemon. In
  `~/.config/i3/config`:

  ```
  exec --no-startup-id systemctl --user start ishelld
  ```
