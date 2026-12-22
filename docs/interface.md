<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Interface

`ishell` with no arguments opens the terminal interface. It connects to `ishelld`, or
starts one. `q` closes it, and the music goes on.

> In this stage (D8) there is the frame: the bars, the commands, the pickers and the
> themes. The home shows the player and the size of the library. The other modes say in
> which stage of the [roadmap](roadmap.md) their content comes.

The look and the texts are the ones of ishell-android (`docs/design.md` and
`docs/style.md` there).

## Screen

- **Tabs**: the modes and, on the right, the volume of ishell.
- **Modeline**: the nick, the mode, the playlist, what is happening now (`⟳ scan 42%`) and
  the state of the daemon. It never repeats what the screen shows.
- **Echo**: the last result or, with `:`, the command being typed.
- **Sizes**: from 120×36, the layout of the board; from 80 columns, two columns; below
  that, one. A pane without room goes away whole.

## Commands

`:` types one. Tab and Shift+Tab complete from the table of the protocol, ↑ and ↓ go
through the history, Enter sends and Esc cancels. A `!` confirms the commands that ask for
it: `:delete! foco`.

`:help` lists every command. Choosing one writes it after the `:`, and nothing runs until
the next Enter.

`:set theme`, without a value, chooses the theme and shows each one while it is selected.
`:set theme=gruvbox` changes it directly, and `:set theme?` shows the current one.

## Keys

The keys are in [`keymap.toml`](../crates/ishell/assets/keymap.toml). To change some,
write only those in `~/.config/ishell/keymap.toml`, which is read when the interface opens:

```toml
[normal]
"f5" = ":scan"
"q" = "none"
```

## Terminal

- **Colors**: true color if `COLORTERM` says so, or if `TERM` is `xterm-kitty` or ends in
  `-direct`. Otherwise, the nearest of 256.
- **Symbols**: `[desktop] glyphs` in `config.toml`. `unicode`, the default, works with any
  font. `nerd` has the arrows of powerline in the modeline, and needs a
  [Nerd Font](https://www.nerdfonts.com). `ascii` is for terminals without the others.

## The daemon goes away

The modeline says `reconectando`, and the interface connects again by itself. A daemon that
died is replaced by a new one. One that was stopped, with `:shutdown` for example, is not:
the modeline says `caiu` until someone starts another.
