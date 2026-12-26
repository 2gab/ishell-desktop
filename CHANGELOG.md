<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Changelog

Format based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). What comes next is in
[`docs/roadmap.md`](docs/roadmap.md).

## Unreleased

- **Home** and **player** are laid out as on the phone: the home has two columns that don't depend on
  each other, with the name of each pane inside it, and the player is one, in the middle. The library
  and the stats have no pane in the home anymore, and the monitor is always there.
- In **kitty**, the cover is the picture itself. In the other terminals it has a pixel for each half
  of a cell, and not 16×16 in all.
- The bars of the home are at rest with no music, and no longer a dotted line.
- `library/cover` takes the `side` of the picture, up to 512.

## 0.1.0-rc1

First release candidate of ishell for Linux: a daemon, `ishelld`, that plays your files, and
`ishell`, its terminal interface. Closing the interface doesn't stop the music.

- **Home** (`1`): what is playing, the visualizer, the queue, the current line of the lyrics, the
  library, the week and the jobs. Each pane opens its mode.
- **Player** (`2`): mp3, flac, ogg, opus, m4a, aac and wav, with the cover in pixels, seek,
  volume, shuffle, repeat and a visualizer in four styles.
- **Library and playlists** (`4`, `3`): your folders, read again by themselves when they change,
  and playlists versioned like git, with commits, branches and diffs. A file that was renamed or
  moved goes back to its place.
- **Lyrics** (`6`): from a `.lrc` or from the tags, by line or by word, with an offset for each
  track.
- **Stats** (`8`): the time, the plays, the tracks, the artists and the albums of the week, the
  month, the year or everything.
- **Config** (`c`): `config.toml`, the same file as on Android, on the screen, with each value shown
  before it is chosen, and `u` to take it back. Eight themes.
- **Export and import**: `:export` and `:import` take the playlists, the history and the config to
  another computer, or to and from the phone.
- **MPRIS**: the media keys, `playerctl` and the bars of the desktop control it.
- **`ishell ctl`**: the same from scripts, with `--json`.

### Known limits

- Only Linux with ALSA, also through PipeWire.
- Some stats of Android are missing, such as the streak and the map of the weeks, and so are its
  wallpapers of pictures.
