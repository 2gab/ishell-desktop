<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Interface

`ishell` with no arguments opens the terminal interface. It connects to `ishelld`, or
starts one. `q` closes it, and the music goes on.

The look and the texts are the ones of ishell-android (`docs/design.md` and
`docs/style.md` there).

## Screen

- **Tabs**: the modes and, on the right, the volume of ishell.
- **Modeline**: the nick, the mode, the playlist, what is happening now (`⟳ scan 42%`) and
  the state of the daemon. It never repeats what the screen shows.
  `⎇ maré*` is a playlist with changes that no commit has, and `⎇ fila solta*` a queue with
  tracks that is of no playlist: `:branch <nome>` saves it as one.
- **Echo**: the last result or, with `:`, the command being typed. Going to a mode leaves it
  empty, since the tabs show the mode. On the right, what the
  keys do with what is selected.
- **Sizes**: from 120×36, the layout of the board; from 80 columns, two columns; below
  that, one. A pane without room goes away whole.

The selected item is the only thing in yellow, but for its sample in the palette, and the border of the list that the keys act
on is in the accent color.

## Home

`1`. A map of ishell: each pane says how a part of it is, and is the door to its mode. As on Android,
its name is inside it, on the first row, with the key of the mode on the right.

| Pane | | What it has |
|---|---|---|
| `now playing` | `2` | the cover, what is known of the track, eight colors of the cover and, where it fits whole, the logo |
| `cava` | `2` | the [visualizer](#visualizer); it opens the player too |
| `queue` | `3` | the last tracks that played, up to three, with how long ago; the current one, between two dashed lines; and the next ones |
| `lyrics` | `6` | the current line, in the middle of the ones around it, or `sem letra` |
| `monitor` | `7` | the processor and the buffer of the daemon, where the sound goes, and the jobs, while they run |
| `playlist · git` | `3` | what the queue is of, and how much there is |

- `tab` goes through the panes, and `enter` opens the mode of the one with the border in the accent
  color. Back in the home, it is still that one. A click on a pane opens its mode too.
- Only the home takes the clicks. To select text there with the mouse, hold `shift`, as the
  terminals do; in the other modes, the mouse is of the terminal.
- What is zero, or isn't known, has no line: `jobs` without jobs, the branches without playlists.
- **Queue**: the next tracks are in the order they play, also shuffled, and the ones that can't play
  are not there. `+6 · 23:33` is how many don't fit, and how long they last. After the last one
  comes `fim da fila`, but not with `repeat=all`.
- **Playlist · git**: `não salvo · :branch <nome>` for a queue that is of no playlist, or
  `⎇ maré*` with `+2 −1`, which is what `:w` would save.
- The logo has two sizes, and the largest that fits whole is there: from 175 columns and 37 rows,
  the large one; from 158 and 31, or in a single column from 72 and 52, the small one. On any other
  screen there is none. Only a long title goes over it.

Where they go:

- **From 80 columns**, two columns that don't depend on each other: `now playing`, with 46% of the
  width, over `playlist · git`; and `cava` beside `queue`, over `lyrics`, with 40%, and `monitor`.
- Each pane is as tall as what it has, and none is stretched to end where another does. `cava` and
  `queue` are about square, and taller than `now playing`. On a tall screen only `queue` and
  `lyrics` grow, up to what they have.
- **Below 80 columns**, one: `now playing`, `cava`, `queue`, `lyrics`, `monitor` and
  `playlist · git`.
- On a short screen the cover gets smaller, and the panes that don't fit go away whole: the ones at
  the bottom or, with one column, `cava` first.

## Player

`2`. One column in the middle of the screen, with 64 columns or, on a narrow one, four less than it
has. The cover and the track are at the top; where it is, the buttons and what plays next, with the
shuffle and the repeat, are right above the modeline. What is left of the screen is between them.
The name `now playing` is on the border of the cover, and its dot is green while it plays.

- The cover is the one in the tags of the file or, without it, `cover` or `folder` (`.jpg`,
  `.jpeg` or `.png`) in its folder. In kitty it is the picture itself; see [Terminal](#terminal).
  In the others each cell has two pixels, with `▀`. A track without a cover has a mosaic in the
  colors of the theme, the same as on Android for the same title. With `glyphs = "ascii"`, the
  pixels are the background of the cells.
- The cover is square, its pane is as wide as it is, but never narrower than
  its name, and it is what shrinks first. With less than four rows it goes away; then the
  other parts do, whole, first the ones that say the least.
- The title doesn't repeat the artist, here and in the home: `Vela Norte - Farol`, of `Vela
  Norte`, is `Farol`.
- The plays of a track come after its codec, and one with none doesn't say so.
- After the last track, the line of the next one says `fim da fila`.
- `3 / 14`, on the border of the cover, is the place of the track among the ones of the queue that
  can play.

## Lyrics

`6` or `:lyrics`. The lyrics of the current track, from the `.lrc` next to its file or from its
tags; [daemon.md](daemon.md#lyrics) has which one comes first. The corner says it: `lrc` or `tag`,
with `palavra` if each word has its time, or `plain` without any. While a line is selected, it
says which one instead: `linha selecionada: 5 de 12`.

- **Synced**: the current line is in the accent color and stays in the middle. What was sung is
  faint, and the next two lines are the clearest. The interface knows the line from the clock of
  the track, without asking the daemon, so a pause and a `:seek` are seen at once.
- `j` and `k` select a line, starting at the current one, and Enter goes to its time. After five seconds without a key, the
  current one is followed again.
- The pane is as tall as the lyrics. When they don't fit, it takes the whole height and scrolls.
- **`:set lyrics_style=typewriter`** fills the line as it is sung, here and in the home, with the
  cursor over the next character. It needs the time of each word: a line without them has the
  `cursor` of always, the default, and nothing is made up.
- **Not synced**: the same keys scroll. Nothing moves by itself.
- **None**: it says the name that the `.lrc` must have. One that is written while the mode is open
  shows at once.
- The buttons say the keys of the offset, `<`, `0` and `>`, and are faint when there is nothing
  to adjust.
- From 80 columns, `now playing` and the offset are on the left. Below that, over and under the
  lyrics, which come first when the screen is short.

## Monitor

`7` or `:monitor`. The daemon only measures the levels while it is open, and itself also while
the home is.

- `audio` is the peak of the last 30 seconds, mirrored around the middle.
- `levels` has the RMS of each channel, on a scale of −60 to 0 dB, and the peak in the corner.
- `track` is the file of the current track: codec, bitrate, format, size, and whether it has the
  ids of MusicBrainz and AcoustID. `~256k` is the mean of a file that doesn't say its bitrate.
- `output` has what the sound goes through, how long it takes to be heard, how much of it is
  ready, and how much of one core the daemon takes.
- `jobs` has what the daemon is doing, what waits and the last of each kind that ended.
  `:kill 3` stops one. `:monitor` counts them in the echo.
- With less than 80 columns the panes are one under the other.
- In `track` and `output`, what isn't known has no line, and a pane without lines isn't there.
  Android has the line, with `—`.

## Stats

`8` or `:stats`. What was heard in a period, by the [history](daemon.md) of the daemon. It changes
by itself when a track ends.

- `w`, `m`, `y` and `a` choose the period, which is in the title: `week` is the last 7 days, `month`
  the last 30, the year since January goes by its number, and `all` is everything. `:stats month`
  is the same.
- `time` is all that was heard. `plays` are the ones that count, of at least half of the track or
  four minutes of it, and `tracks` how many different ones there are.
- The bars are the time of each day or, in more than 31 days, of each month. The corner has the
  best one, and how much it is: it is as tall as the pane. In `all`, January says the year. Months
  that don't fit become years.
- `tracks`, `artists` and `albums` have the 20 most played, with the plays and the time. With as
  many plays, first the one that was heard for longer, and then by name.
- `enter` goes to the selected one in the library. A track that has left it is faint, and says
  `arquivo não está mais na biblioteca`.
- What there is none of isn't there: a zero, a list, a bar. A period with nothing has only a
  line.
- `tracks`, `artists` and `albums` are side by side from 152 columns, where each has room for a
  common title beside its numbers. From 80, `artists` is over `albums`. Below that, one under the
  other. The bars have from three rows to eight, by the height of the screen.

## Config

Mode `c`, as the config of Android: the file `config.toml` on the screen, by section, with the path
and `salvo` at the top. What is wrong with the whole file takes the place of `salvo`.

- `enter` opens the values of the key, and each one is shown while it is selected: the theme, the
  symbols and the wallpaper on the whole screen, and `viz`, the wallpapers, `lyrics_style` and
  `glyphs` with a sample under the list too. `nick` has no list, and is typed.
- Choosing writes the file at once, with no question. The echo says the line, and `u` takes it
  back: `✓ theme gravado em config.toml:12 · u desfaz`.
- A value in `dim` is the default, which the file doesn't have.
- A key only of Android is `faint`, with `só no Android`. One that is unknown, invalid or in the
  wrong section says so beside it. So does one that is right and can't work here: without a D-Bus
  session, `mpris` says that the media keys are off.
- Changing the file with an editor changes the screen.
- `✕ apagar histórico` and `✕ restaurar padrões` ask first, as `:history clear` and `:set all&` do.
  The first does not come back; the second does, with `u`.
- `:about` goes to `[sobre]`, at the end.
- `:import <arquivo>` shows what is here now and what the file has, and which keys change, before it
  replaces everything: see [export.md](export.md). `:import!` doesn't ask.

Not as on Android: `[sobre]` has only the version and the license, and `nick` is in the list.

## Visualizer

The bars in the home, and behind the panes where a wallpaper has them. The daemon measures the
sound, and only for the bars that are on the screen: a mode without them asks for none.

- `:viz` chooses the style, and `:set viz=mirror` changes it directly:

  | `viz` | |
  |---|---|
  | `bars` | the default: one column for each bar, with eight heights in each row |
  | `blocks` | eight heights in all, and no space between the bars |
  | `mirror` | from the middle, up and down |
  | `wave` | a line over the tops, in braille |
  | `off` | nothing is drawn, and nothing is measured: in the home, `cava` says `viz off` |

- There are as many bars as fit, from 8 to 96. The color goes with the height, from `deep` to
  `accent` and to `accent2`: in the home, of the whole bar by how tall it is, as on Android.
- With nothing playing, the bars of the home are at rest, one eighth of a row tall. Behind the panes
  there is only a dotted line where they start, as in the `audio` of the monitor.
- `viz_fps`, in `[desktop]`, is the most frames a second, from 5 to 60: 30 without it. Paused
  there are none.
- With `glyphs = "ascii"`, a row has three heights: `.`, `:` and `#`.

## Wallpaper

What is behind the panes: `wallpaper` in every mode but the player, which has
`player_wallpaper`.

- `none` is the background of the theme, and the default of `wallpaper`. The one of
  `player_wallpaper` is `cava`, as on Android.
- `cava` is the visualizer, fainter. With `viz=off`, the mountains take its place.
- `mountains` are the ones of Android: three layers and a few stars, in dark colors.
- `image`, of Android, isn't drawn yet: in its place there are the mountains, or `cava` in the
  player. The config says so on the key, and so does the echo of an `:import` that brings it.
- `player_cava=on` puts the bars over the mountains of the player.
- The bars of the player are on the last two fifths of the screen, in one color and even fainter.
  They, or the mountains, are only on the sides of its column, and never between its parts.
- It is only seen where the screen is empty: a pane and a text always have a background.
- `:set wallpaper` and `:set player_wallpaper`, without a value, show the options.

## Library

`4`. Each list is inside the one before: folders, artists, albums and tracks. With a single
folder, it opens at the artists. The other column has the list that this one came from and,
for a track, its preview.

- An artist without any album in the tags has no list of albums: `enter` goes to the tracks.
- The tracks and the search take from the columns beside them the room their longest row
  needs. The artist is not said twice: under `Vela Norte`, `Vela Norte - Farol` is `Farol`.
- `/` filters the open list as it is typed, without minding case and accents. Beside it is
  what else the library has with the same words, from the search of the core: `tab` goes
  to it. A track that the open list shows is not there again, and with nothing else there
  is no such column.
- `▶` is the current track, and `•` the artist and the album it is in.
- `:queue add`, `:add-to <nome>` and `:library play` act on the selected track, album,
  artist or folder.
- `enter` on a track plays the list it is in from there, in the place of the queue. With
  `autosave`, the playlist is saved before. Without it, when there is something that was
  not saved, a picker asks: to save it first with `:w`, to discard it, or to cancel. The
  picker says the `E37`, and the last line only says it after it was closed with nothing
  chosen.
- A scan, or the hashing of the audio, is in the modeline while it runs.

## Playlist

`3`. On the left, the queue, which is what the playlist has now; on the right, the other
playlists and the commits of this one, which a loose queue doesn't have.

- The name in the first line has a `*` when there is something to save. A queue that is not
  of a playlist is `(solta)`, and one that came from a commit has its hash.
- `+` is what the last commit doesn't have, and `−` what was taken out since, in the place
  where it was. The corner counts both. `:w` saves, and `autosave` does it by itself.
- A track that has left the library is dim and says `indisponível`. `enter` opens what it
  may be now, and `:relink` lists all of the ones that are gone.
- `:mv up`, `:mv down` and `:rm` act on the selected item. `:rm` doesn't ask:
  the commits still have the track.
- Selecting a playlist or a commit shows its diff against the current one, and `enter`
  checks it out. When the queue has something that was not saved, it asks as `enter`
  does in the library. A queue of no playlist is saved with `:branch <nome>`, which
  `autosave` doesn't do.
- `:log` goes to the commits, and `:diff <nome>` to the diff.

Everything here follows the events of the daemon: what `ishell ctl` or another interface
does shows at once, and the selected item stays selected.

## Commands

`:` types one. Tab and Shift+Tab complete from the table of the protocol, ↑ and ↓ go
through the history, Enter sends and Esc cancels. A `!` confirms the commands that ask for
it: `:delete! foco`.

`:help` lists every command. Choosing one writes it after the `:`, and nothing runs until
the next Enter.

`:set theme`, without a value, chooses the theme and shows each one while it is selected. The same
goes for every key with a list of values.
`:set theme=gruvbox` changes it directly, and `:set theme?` shows the current one.

## Keys

The list is in [keys.md](keys.md). To change some, write only those in
`~/.config/ishell/keymap.toml`, which is read when the interface opens:

```toml
[normal]
"f5" = ":scan"
"q" = "none"

[playlist]
"x" = ":rm"
```

`[normal]` has the keys of every mode, and `[player]`, `[library]`, `[playlist]`, `[lyrics]` and
`[stats]` the ones of a single mode, which come first.

## Terminal

- **Colors**: true color if `COLORTERM` says so, or if `TERM` is `xterm-kitty` or ends in
  `-direct`. Otherwise, the nearest of 256.
- **Pictures**: with `TERM` as `xterm-kitty`, the covers of the home and of the player are pictures,
  by its [graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/). Inside tmux, whose
  `TERM` is another, they are made of `▀`.
- **Symbols**: `[desktop] glyphs` in `config.toml`. `unicode`, the default, works with any
  font. `nerd` has the arrows of powerline in the modeline, and needs a
  [Nerd Font](https://www.nerdfonts.com). `ascii` is for terminals without the others.

## The daemon goes away

The modeline says `reconectando`, and the interface connects again by itself. A daemon that
died is replaced by a new one. One that was stopped, with `:shutdown` for example, is not:
the modeline says `caiu` until someone starts another.
