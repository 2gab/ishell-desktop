<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Keys

The default keys, which are in [`keymap.toml`](../crates/ishell/assets/keymap.toml). To
change some, see [interface.md](interface.md#keys).

A key that is the same as a command shows it in the echo line: whoever uses the keys learns
the commands. The ones that go to a mode don't, since the tabs show it.

## In every mode

| Key | What it does |
|---|---|
| `1` `2` `3` `4` `6` `7` `8` `c` | goes to the mode |
| `g t` `g T` | the next mode, the previous one |
| `:` | types a command |
| `?` | `:help` |
| `q` `ctrl+c` | closes the interface; the music goes on |
| `space` | `:toggle` |
| `left` `right` | `:seek -5s`, `:seek +5s` |
| `-` `+` | `:vol -5`, `:vol +5` |

## In the home (`1`)

| Key | What it does |
|---|---|
| `tab`, `backtab` | the next pane, the previous one |
| `enter` | opens the mode of the pane |
| `esc` | leaves the panes |

The key in the corner of a pane opens it too, and so does a click on it.

## In the player (`2`)

| Key | What it does |
|---|---|
| `n` | `:next` |
| `p` | `:prev` |
| `s` | `:shuffle` |
| `r` | `:repeat` |

## In a list

They work in the library, in the playlist and in the stats, which have no filter.

| Key | What it does |
|---|---|
| `down` `j`, `up` `k` | the next item, the previous one |
| `pagedown`, `pageup` | ten items at a time |
| `home` `g g`, `end` `G` | the first item, the last one |
| `enter` | the main thing to do with the item |
| `tab`, `backtab` | the next list of the screen, the previous one |
| `/` | filters the list |
| `esc` | clears the filter; in the library, without one, goes back |

While the filter is typed, the arrows go through the list, `enter` keeps the filter and
`esc` clears it.

## In the library (`4`)

| Key | What it does |
|---|---|
| `enter` `l` | opens a folder, an artist or an album; plays a track, and the others of the list after it |
| `h` `backspace` | goes back |
| `P` | `:library play`: plays what is selected in the place of the queue |
| `a` | `:queue add`: to the end of the queue |
| `t` | chooses a playlist for what is selected |

`P`, `a` and `t` take a track, and also a whole album, artist or folder.

## In the playlist (`3`)

| Key | What it does |
|---|---|
| `enter` | plays the item; on a playlist or a commit, `:co`; on a track that is gone, `:relink` |
| `J` `K` | `:mv down`, `:mv up` |
| `d` `delete` | `:rm` |
| `w` | `:w` |
| `t` | chooses a playlist for the track |

## In the lyrics (`6`)

| Key | What it does |
|---|---|
| `<` `>` | `:lyrics offset -100`, which delays the lyrics, and `:lyrics offset +100` |
| `0` | `:lyrics offset 0` |
| `down` `j`, `up` `k`, and the others of a list | select a line; without times, scroll |
| `enter` | `:seek` to the selected line |
| `esc` | follows the current line again, which also happens after five seconds |

## In the stats (`8`)

| Key | What it does |
|---|---|
| `w` `m` `y` `a` | the period: `:stats week`, `:stats month`, `:stats year`, `:stats all` |
| `tab`, `backtab` | the next list, the previous one, of tracks, artists and albums |
| `enter` | goes to the track, the artist or the album in the library |

## In the config (`c`)

| Key | What it does |
|---|---|
| `down` `j`, `up` `k`, and the others of a list | select a key |
| `enter` | shows the values of the key, to choose one; for `nick`, types it |
| `u` | `:undo`: takes back the last change |

## In a picker

| Key | What it does |
|---|---|
| any letter | filters, when there is a filter |
| `up` `down`, `tab` `backtab`, `ctrl+p` `ctrl+n`, `pageup` `pagedown`, `home` `end` | go through the list |
| `enter` | chooses |
| `esc` | closes, or goes back one step |
| `ctrl+u` | clears the filter |

These, and the ones of the line where a command is typed, don't change.
