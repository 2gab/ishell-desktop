<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# ishell-desktop

ishell for Linux: a music player for your own files that lives in the terminal
and is driven by `:` commands, with playlists that are versioned like git.

> **Status: pre-alpha.** There is a daemon with the library, the queue, the
> playlists and the listening history ([docs/daemon.md](docs/daemon.md)),
> `ishell ctl`, and the terminal interface
> ([docs/interface.md](docs/interface.md)), with the player, the library and
> the playlist; the other modes are still empty. What comes next is in
> [docs/roadmap.md](docs/roadmap.md).

## How it works

`ishelld` is a daemon that owns the library, the queue and the audio. `ishell`
is the terminal interface, one client among others: closing it doesn't stop the
music. The reasons are in
[docs/adr/0001-architecture.md](docs/adr/0001-architecture.md).

| Crate | What it is |
|---|---|
| `ishell-proto` | the protocol: messages, command contracts, the `:` parser |
| `ishell-engine` | queue, player, library, lyrics, history, config |
| `ishell-view` | content of the panes, independent of the terminal library |
| `ishelld` | the daemon |
| `ishell` | the terminal interface and `ishell ctl` |

## The ishell ecosystem

- [ishell-android](https://github.com/2gab/ishell-android): the Android app.
- [ishell-core](https://github.com/2gab/ishell-core): track identity, versioned
  playlists and listening history, in Rust. The app and this project use the
  same one, with the same database format.
- **ae**: a text editor. ishell is planned to run inside it, as another client
  of `ishelld`.

ishell plays files you already have. It has no downloader.

## Building

Needs [rustup](https://rustup.rs), which installs the version pinned in
`rust-toolchain.toml`, a C compiler, for the bundled SQLite, and `pkg-config` with
ALSA and libopus from the system: `alsa-lib` and `opus` on Arch, `libasound2-dev` and
`libopus-dev` on Debian and Ubuntu.

```sh
cargo build
cargo test
```

## Powerline arrows

The interface works with any font. If your terminal uses a
[Nerd Font](https://www.nerdfonts.com), the modeline can have the arrows of powerline: put
this in `~/.config/ishell/config.toml` and open `ishell` again. If the file already has a
`[desktop]` section, add only the second line to it.

```toml
[desktop]
glyphs = "nerd"
```

## Media keys and i3

`ishelld` is an [MPRIS](https://specifications.freedesktop.org/mpris-spec/latest/) player, so
what controls the others controls it too, with the interface closed. With
[playerctl](https://github.com/altdesktop/playerctl), in `~/.config/i3/config`:

```
bindsym XF86AudioPlay exec --no-startup-id playerctl -p ishell play-pause
bindsym XF86AudioNext exec --no-startup-id playerctl -p ishell next
bindsym XF86AudioPrev exec --no-startup-id playerctl -p ishell previous
```

Without `-p ishell` the keys go to whichever player `playerctl` finds first. They don't start
the daemon, which ends after 10 minutes with nothing to do: to always have it, see
[systemd](docs/daemon.md#systemd).

What is playing, in the bar, as a block of [i3blocks](https://github.com/vivien/i3blocks). It
changes when the track does, and asks nothing in between:

```ini
[ishell]
command=playerctl -p ishell --follow metadata --format '{{ status }}: {{ artist }} - {{ title }}'
interval=persist
```

`mpris = false` in `[desktop]` of `~/.config/ishell/config.toml`, or `:set mpris=off`, takes
ishell off the D-Bus. The rest is in [docs/daemon.md](docs/daemon.md#mpris).

## License

The code is GPL-3.0-or-later: see [LICENSE](LICENSE). The repository follows
[REUSE](https://reuse.software), so every file states its own license. The one that
decodes audio comes from the older ishell, a fork of
[termusic](https://github.com/tramhao/termusic), and also carries its MIT notice.

The name "ishell" and the logo are not covered by the GPL: see
[TRADEMARKS.md](TRADEMARKS.md).
