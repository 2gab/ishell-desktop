<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# 0001 — Architecture

Accepted on 2026-12-21.

## Context

ishell on the desktop has to keep playing with the interface closed, answer to the
media keys and, later, show up inside ae, the text editor. The library, the playlists
and the history come from `ishell-core`, which uses a single SQLite connection behind
an internal lock: a second process writing to the same database would break the queue.

## Decision

### One daemon owns everything

`ishelld` is the only owner of the database, the audio and the queue. It is the only
process that opens the database.

```
                 ┌──────────────── ishelld ────────────────┐
 ishell (TUI) ───┤ socket  commands → queue · player · jobs│
 ishell ctl  ────┤ JSON-RPC            ↓                   │
 ishell-ae   ────┤            ishell-core (SQLite)         │
                 │ MPRIS (internal module)  audio (cpal)   │
                 │ sources: files  │  2.0: OpenSubsonic    │──→ yit, Navidrome…
                 └─────────────────────────────────────────┘
```

- `ishell` connects and, if there is no daemon, starts one. A `flock` prevents two.
- Closing the TUI doesn't stop the music. Stopped and with no clients for 10 minutes,
  the daemon exits (configurable). A `systemd --user` unit is optional.

### Thin interfaces, one protocol

The TUI, `ishell ctl` and ae are clients with no privileges: the protocol is the only
door. The TUI is the first proof of it. If it needs a way around, the protocol is
wrong.

- Unix socket with mode `0600`, in a `0700` directory. No TCP.
- **JSON-RPC 2.0, one message per line.** It can be debugged by hand, and ae already
  uses this format for MCP.
- `initialize` negotiates version and capabilities, so new features don't break old
  clients.
- Clients subscribe to events by topic. Each topic has a revision number: a client
  that missed an event asks for the state again.
- The position is not sent every frame. The event says "position X at instant T,
  playing", and the interface computes the rest.
- A recording ID is local to one device, never a global identity.

### Commands are contracts with an effect

Each command has a name, a description, arguments (JSON Schema) and an effect. `:help`,
Tab completion and the list of tools for ae come from that one table.

| Effect | Examples |
|---|---|
| `pure` | `state/get`, `:log`, `:diff` |
| `playback` | `:play`, `:next`, `:seek`, `:vol` |
| `read-file` | `:scan` |
| `write-queue` | `:rm`, `:mv`, `:add-to queue` |
| `write-library` | `:w`, `:branch`, `:delete!`, `:history clear` |
| `write-file` | `:export`, `:import!`, `:set` |
| `network` | none in 1.0 |

- The daemon doesn't know what is selected on each screen. The interface completes
  `:rm` or `:mv up` with the explicit item and the queue revision, so that two open
  interfaces never remove the wrong track.
- Commands that discard unsaved data or delete saved data (`:co!`, `:delete!`,
  `:import!`, `:history clear`, `:set all&`) are refused without `confirm: true`.

### Crates

| Crate | Role |
|---|---|
| `ishell-proto` | protocol types, command contracts, `:` parser. No audio, database or ratatui |
| `ishell-engine` | queue, player, scan, lyrics, history, config; uses `ishell-core` |
| `ishelld` | binary: socket, MPRIS, life cycle |
| `ishell-view` | layout and content of the panes, as lines with tokens. No ratatui |
| `ishell` | binary: TUI and `ishell ctl` |

`ishell-view` returns lines of text with theme tokens (`Accent`, `Dim`, `Ok`…) instead
of widgets. ae uses ratatui 0.29 and the TUI will use 0.30, and the types of one don't
fit the other.

### ae and yit

- **ae**: the package will be a small process, `ishell-ae`, that speaks to `ishelld` on
  one side and to ae on the other. Only the second side depends on how ae packages turn
  out. No ishell code goes into ae before that. Commands use the same vocabulary of
  effects as ae, not its code.
- **yit** stays a separate tool. In 2.0 `ishelld` is an OpenSubsonic client, and yit is
  a server like Navidrome or Gonic. Until then, the folders yit fills are ordinary
  library folders. Where audio comes from is behind a `MediaSource` trait, with one
  implementation for now: local files.

## Consequences

- The music survives the interface, and a crash in one interface doesn't take the
  others with it.
- MPRIS, `ishell ctl` and the TUI run the same commands, with the same messages.
- The cost: one more process, versions to negotiate and connection tests. Adding the
  daemon later would cost more.

## Rejected alternatives

- **A single process with the player inside the TUI**: the music stops with the
  interface, and a second client would need a second owner for the database.
- **gRPC**, as in the previous desktop ishell: needs protoc, and is more work for an ae
  package.
- **tui-realm**: modal keys, prefixes and the global picker need one dispatcher, and
  its ready-made components would not be used.
- **ratatui widgets in `ishell-view`**: they would tie the TUI and ae to one version.
