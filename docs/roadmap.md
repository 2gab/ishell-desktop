<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Roadmap

The road to 1.0, in stages. Each one is a branch and a PR. The architecture is in
[adr/0001-architecture.md](adr/0001-architecture.md).

| Stage | What it brings | How it is tested |
|---|---|---|
| **D1** skeleton | workspace, CI, licenses, REUSE, `CLAUDE.md`, architecture ADR | green CI; `reuse lint` |
| **D2** protocol | `ishell-proto`: messages, contracts, effects, `:` parser | the Android `CommandParserTest` cases; JSON round trip |
| **D3** daemon | socket, lock, `initialize`, events, `ishell ctl` | two clients; `kill -9` and reconnect |
| **D4** library | core, `:library add/ls/rm`, incremental scan, tags, jobs | temporary folder; a second scan opens no files |
| **D5** audio | symphonia + cpal, play/pause/seek/vol, Opus | fake output in tests; listen to mp3, flac, opus, m4a |
| **D6** queue and playlists | worktree, commit, branch, checkout, autosave, detached queue, repeat, shuffle, `state.toml` | the `QueueControllerTest` cases; a restart keeps the queue |
| **D7** history | play tracker, checkpoint, `history=off` | the `PlayTrackerTest` cases; killed halfway, records `stopped` |
| **D8** TUI shell | `ishell-view`, 8 themes, tabs, modeline, echo, picker, `:help` | snapshots by theme and width; contrast test |
| **D9** library and playlist | modes `4` and `3`, search, `+ add to…` | a whole day of use with only the keyboard |
| **D10** player | mode `2`, cover in `▀` and kitty graphics, logo | kitty and a terminal without graphics |
| **D11** cava and monitor | PCM, FFT, levels, mode `7`, `:viz full` | test tones; with no subscribers, no FFT |
| **D12** lyrics | LRC, tags, mode `6`, offset | the `LrcParserTest` cases; invented lyrics |
| **D13** home | the whole board and the smaller sizes | compare with the approved board |
| **D14** stats | mode `8` with bars, and a pane in the home | same numbers as the phone with the same database |
| **D14b** stats: parity with Android | the 26-week map (heatmap), streak, new tracks, mean by day, trend, comparison with the period before, plays by hour, most skipped, `playlists · git` | same numbers as the phone with the same database |
| **D15** config, export, import | mode `c`, zip, relinking of the phone's tracks | import a copy of a real export; check playlists, plays and streak |
| **D16** MPRIS and i3 | MPRIS, `ctl status --follow` | media keys; `busctl --user` |
| **D17** 1.0 rc | performance, docs, man page, proposed `PKGBUILD` | a week of real use |
| **D18** ae | `ishell-ae` | only after ae has packages |

- **D8 came before D6 and D7**, to have something on the screen sooner.
- **D9 is the first version for daily use**, and a stop: real use decides what comes
  next. Until D7, everything is tested through `ishell ctl`.
- **D5** has the highest technical risk, and **D15** the highest risk for the data.
- D16 may come right after D7 if the media keys are missed.

## After 1.0

- **1.1**: podcast (mode `5`) and radio (mode `9`), as on Android.
- The logic written twice, in Kotlin and in Rust, moves to `ishell-core`.
- **2.0**: `ishelld` as an OpenSubsonic client (yit, Navidrome, Gonic).
