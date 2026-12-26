<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Protocol

What `ishelld` and its interfaces say to each other. The types are in
`crates/ishell-proto`, and a test reads the examples and the command table below, so
they can't drift from the code. The why is in
[adr/0001-architecture.md](adr/0001-architecture.md).

How to reach the daemon, and what it already does, is in [daemon.md](daemon.md). The
examples here also show what later stages of the [roadmap](roadmap.md) bring.

## Format

[JSON-RPC 2.0](https://www.jsonrpc.org/specification), in UTF-8, one message per
line. Two restrictions:

- No batches: a line is one object.
- `params` is always an object, and an `id` is an integer or a string.

A line sent to the daemon has at most 1 MiB. A longer one gets error -32600 with a null
`id`, and is skipped; the connection goes on.

A request has an `id` and gets one response with the same `id`. A notification has no
`id` and gets none; only the daemon sends them, for events.

## Methods

| Method | Params | Result |
|---|---|---|
| `initialize` | `protocol`, `client`, `actor`, `capabilities` | `protocol`, `server`, `capabilities` |
| `command/list` | none | `commands` |
| `command/run` | `line`, or `name` and `args`; `confirm` | `echo`, `output` |
| `state/get` | `topics` | `daemon`, and one field per topic |
| `subscribe` | `topics`, `viz` | `revs` |
| `unsubscribe` | `topics` | empty |
| `library/counts` | none | `folders`, `artists`, `albums`, `tracks`, `duration_ms` |
| `library/folders` | none | `folders`, as `:library ls` |
| `library/artists` | `folder`, page | list of `name`, `albums`, `tracks` |
| `library/albums` | `artist`, `folder`, page | list of `title`, `year`, `tracks`, `duration_ms` |
| `library/tracks` | `artist`, `album`, `folder`, page | list of tracks |
| `library/track` | `recording_id` | the track |
| `library/cover` | `recording_id`, `side` | `cover`: `side` and `pixels` |
| `library/file` | `recording_id` | `size`, `channels`, `bits`, `bitrate_mode`, `mbid`, `acoustid` |
| `library/ids` | `folder`, `artist`, `album` | `recording_ids` of everything there |
| `library/search` | `query`, page | list of tracks |
| `library/recent` | page | list of tracks, the last added first |
| `library/missing` | page | list of the tracks that are gone |
| `library/candidates` | `identity_id` | `candidates`: what a missing track may be now |
| `import/preview` | `path` | what `:import` would do with a file: see [Export and import](#export-and-import) |
| `playlist/list` | none | `playlists` |
| `playlist/log` | none | `commits` of the current playlist, the last one first |
| `playlist/diff` | `target` | `lines` and `unchanged`, as `:diff` |
| `history/track` | `recording_id` | `plays`, `last_played_at_ms` |
| `history/recent` | `limit` | `tracks`, the last played first |

`stats/*` is reserved for queries. Until they exist, they answer "method not found". What was
heard in each period is in the topic `stats`.

### `initialize`

Always the first. Anything before it gets error -32000.

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocol":1,"client":{"name":"ishell","version":"0.1.0"},"actor":"user","capabilities":{"effects":["pure","playback","write-queue"],"topics":["player","queue","echo"]}}}
{"jsonrpc":"2.0","id":1,"result":{"protocol":1,"server":{"name":"ishelld","version":"0.1.0"},"capabilities":{"effects":["pure","playback","write-queue"],"topics":["player","queue","echo"]}}}
```

- `protocol` is one integer. It only grows when an older client would break. A
  different one gets error -32001, with the supported version in `data`.
- `actor` is `user` or `ai`: who is behind the client. The daemon may grant less to an
  `ai`.
- `capabilities` are the effects of the commands the client wants to run and the topics
  it wants to read. The answer is what was granted, never more than what was asked.
  Names the other side doesn't know are ignored.

### `command/run`

By line, as typed after the `:`, or by name with explicit arguments:

```json
{"jsonrpc":"2.0","id":7,"method":"command/run","params":{"line":":seek 1:20"}}
{"jsonrpc":"2.0","id":7,"result":{"echo":{"text":": seek 1:20","level":"info"}}}
{"jsonrpc":"2.0","id":8,"method":"command/run","params":{"name":"rm","args":{"item_id":"01JF","rev":42}}}
{"jsonrpc":"2.0","id":8,"error":{"code":-32003,"message":"a fila mudou","data":{"rev":43}}}
```

- `echo` is ready to show. Its `level` is `info`, `ok`, `warn` or `error`.
- The same echo goes to every subscriber of `echo`, whoever ran the command. A command
  that was refused is echoed too, with the text of the error.
- `output` is what some commands answer besides the echo, such as the commits of `:log`.
  Its shape is defined with each command, in the stage that implements it. `:library ls`
  answers `folders`, each with `number`, `path`, `tracks` and `available`: whether the
  folder is there now.
- Paths are absolute or start with `~/`: the daemon has another working directory.

**Every command that discards data that was not saved (an edited queue, changes to the
playlist, the config) needs `confirm: true`, with no exception**, and so does what
deletes saved data. The daemon also serves `ishell ctl`, scripts and, later, an AI in
ae. Without `confirm` the command is refused with error -32002 and nothing changes.

- A `!` in the line is not a confirmation: the interface is the one that turns it into
  `confirm`.
- `:co!`, or `co` with `force: true`, needs it even if there is nothing to discard.
  `:co` alone doesn't: with unsaved changes, it answers `E37`. The same goes for
  `library play`.

```json
{"jsonrpc":"2.0","id":9,"method":"command/run","params":{"line":":delete! foco"}}
{"jsonrpc":"2.0","id":9,"error":{"code":-32002,"message":"use :delete! foco para confirmar"}}
{"jsonrpc":"2.0","id":10,"method":"command/run","params":{"line":":delete! foco","confirm":true}}
{"jsonrpc":"2.0","id":10,"result":{"echo":{"text":": delete! foco","level":"info"}}}
```

### `state/get`, `subscribe`, `unsubscribe`

```json
{"jsonrpc":"2.0","id":11,"method":"subscribe","params":{"topics":["player","viz"],"viz":{"bars":32,"fps":30}}}
{"jsonrpc":"2.0","id":11,"result":{"revs":{"player":42,"viz":0}}}
{"jsonrpc":"2.0","id":12,"method":"state/get","params":{"topics":["playlist"]}}
{"jsonrpc":"2.0","id":12,"result":{"daemon":{"version":"0.1.0","pid":4242,"uptime_ms":192000,"clients":2},"playlist":{"rev":5,"checked_out":{"id":"01JE","name":"foco","head":"a1f3c"},"dirty":true,"changes":{"added":["01JF"],"removed":[{"item_id":"01JB","title":"Cais","artist":"Vela Norte","after":"01JA"}]}}}}
{"jsonrpc":"2.0","id":13,"method":"unsubscribe","params":{"topics":["viz"]}}
{"jsonrpc":"2.0","id":13,"result":{}}
```

Subscribing again to a topic replaces its options. The first event of a topic comes after
the answer to the `subscribe` that asked for it, never before.

- `daemon` comes in every answer of `state/get`, even with no `topics`. It is not a
  topic: it has no `rev` and no events. `clients` counts the open connections, the one
  that asks included.
- A topic that `initialize` didn't grant gets error -32004.

### `library/*`

```json
{"jsonrpc":"2.0","id":14,"method":"library/counts","params":{}}
{"jsonrpc":"2.0","id":14,"result":{"folders":1,"artists":12,"albums":30,"tracks":402,"duration_ms":90180000}}
{"jsonrpc":"2.0","id":15,"method":"library/artists","params":{"offset":10,"limit":2}}
{"jsonrpc":"2.0","id":15,"result":{"total":12,"items":[{"name":"Maré Cheia","albums":2,"tracks":19},{"name":"Vela Norte","albums":1,"tracks":9}]}}
{"jsonrpc":"2.0","id":16,"method":"library/albums","params":{"artist":"Maré Cheia"}}
{"jsonrpc":"2.0","id":16,"result":{"total":2,"items":[{"tracks":1,"duration_ms":180000},{"title":"Costa Clara","year":2019,"tracks":18,"duration_ms":3870000}]}}
{"jsonrpc":"2.0","id":17,"method":"library/tracks","params":{"artist":"Maré Cheia","album":"Costa Clara","limit":1}}
{"jsonrpc":"2.0","id":17,"result":{"total":18,"items":[{"recording_id":"01JA","title":"Farol","artist":"Lia Prado","album":"Costa Clara","album_artist":"Maré Cheia","disc_no":1,"track_no":3,"year":2019,"duration_ms":215000,"codec":"flac","bitrate":921,"sample_rate":44100,"added_at_ms":1798000000000}]}}
{"jsonrpc":"2.0","id":27,"method":"library/folders","params":{}}
{"jsonrpc":"2.0","id":27,"result":{"folders":[{"number":1,"path":"/home/ana/music","tracks":402,"available":true}]}}
{"jsonrpc":"2.0","id":28,"method":"library/ids","params":{"folder":"/home/ana/music","artist":"Maré Cheia","album":{"title":"Costa Clara"}}}
{"jsonrpc":"2.0","id":28,"result":{"recording_ids":["01JC","01JD","01JA"]}}
{"jsonrpc":"2.0","id":29,"method":"library/track","params":{"recording_id":"01JB"}}
{"jsonrpc":"2.0","id":29,"result":{"recording_id":"01JB","title":"Farol (ao vivo)","artist":"Lia Prado","added_at_ms":1798000000000}}
{"jsonrpc":"2.0","id":32,"method":"library/cover","params":{"recording_id":"01JA"}}
{"jsonrpc":"2.0","id":32,"result":{"cover":{"side":2,"pixels":"0f3a5f2dd4bf1e8a9af5a35c"}}}
{"jsonrpc":"2.0","id":33,"method":"library/file","params":{"recording_id":"01JA"}}
{"jsonrpc":"2.0","id":33,"result":{"size":24760000,"channels":2,"bits":16,"mbid":"5b11f4ce-a62d-471e-81fc-a69a8278c7da"}}
{"jsonrpc":"2.0","id":18,"method":"library/search","params":{"query":"mare farol"}}
{"jsonrpc":"2.0","id":18,"result":{"total":0,"items":[]}}
```

- They need the topic `library` to be granted; without it, error -32004.
- **Pages**: `offset` is how many to skip, and `limit` how many to answer: 100 without
  it, never more than 500. `total` is the size of the whole list. If an event of
  `library` comes between two pages, start again.
- An artist is the album artist or, without one, the artist. Tracks with neither are
  under `unknown artist`.
- An album without `title` holds the tracks that have no album. `library/tracks` without
  `album` lists them.
- With `folder`, the `path` of one in `library/folders`, there is only what is inside it.
- `library/ids` is for the commands that take tracks, such as `queue add`: it has
  the ones of a folder, an artist or an album in one answer, by artist, album and number. An
  `album` with no `title`, as in `"album":{}`, is the tracks that have no album.
- `bitrate` is in kbit/s, and `sample_rate` in Hz.
- `library/cover` has the picture in the tags of the track or, without one, `cover` or
  `folder` (`.jpg`, `.jpeg` or `.png`) in its folder. It is a
  square of `side` pixels, row by row, with six hexadecimal digits for each. `side` in the request
  is the largest that is wanted: 16 without it, and 512 at most. With more than 16 pixels, a
  smaller picture is not enlarged, and the `side` of the answer says what came.
  Without a picture that can be read there is no `cover`, and each interface draws its own.
- `library/file` reads the file when it is asked: `size` in bytes, `channels`, the `bits` of each
  sample if it is lossless, the ids of MusicBrainz and AcoustID if the tags have them, and
  `bitrate_mode`, `cbr` or `vbr`, for an mp3 that says it.
- `library/search` wants every word in the title, the artist or the album. Case and
  accents don't matter.
- A field that a track doesn't have is missing.

### `library/missing` and `library/candidates`

A track whose files are gone stays in the queue, in the playlists and in the history. When
a file comes in that is certainly it, the daemon links it by itself. When it may be more
than one, the user chooses, with the command `relink`.

```json
{"jsonrpc":"2.0","id":21,"method":"library/missing","params":{}}
{"jsonrpc":"2.0","id":21,"result":{"total":1,"items":[{"identity_id":"01JT","title":"Farol","artist":"Lia Prado","duration_ms":215000,"place":"/home/ana/music/farol.flac","in_queue":true,"playlists":2,"plays":14,"candidates":1}]}}
{"jsonrpc":"2.0","id":22,"method":"library/candidates","params":{"identity_id":"01JT"}}
{"jsonrpc":"2.0","id":22,"result":{"candidates":[{"track":{"recording_id":"01JB","title":"Farol (ao vivo)","artist":"Lia Prado","added_at_ms":1798000000000},"path":"/home/ana/music/ao vivo/farol.flac","reason":"title"}]}}
{"jsonrpc":"2.0","id":23,"method":"command/run","params":{"name":"relink","args":{"identity_id":"01JT","recording_id":"01JB"}}}
{"jsonrpc":"2.0","id":23,"result":{"echo":{"text":": relink Farol","level":"ok"}}}
```

- `reason` is `mbid`, `audio-hash`, `tags`, `place`, `title` or `file-name`, from the
  strongest to the weakest. The candidates come in that order.
- `plays` is everything that the history has of the track, even what doesn't count as a play.
- An `identity_id` that is not known has no candidates.
- `relink` changes the queue, every commit and the history, without making a new commit.
  Any track of the library will do. The wrong one can be fixed by doing it again.

### `playlist/*`

They need the topic `playlist`.

```json
{"jsonrpc":"2.0","id":24,"method":"playlist/list","params":{}}
{"jsonrpc":"2.0","id":24,"result":{"playlists":[{"id":"01JE","name":"foco","tracks":12,"head":"a1f3c","updated_at_ms":1798000000000,"checked_out":true}]}}
{"jsonrpc":"2.0","id":30,"method":"playlist/log","params":{}}
{"jsonrpc":"2.0","id":30,"result":{"commits":[{"id":"01JG","short":"a1f3c","message":"+2 -1","created_at_ms":1798000000000,"added":2,"removed":1}]}}
{"jsonrpc":"2.0","id":31,"method":"playlist/diff","params":{"target":"calma"}}
{"jsonrpc":"2.0","id":31,"result":{"lines":[{"kind":"added","title":"Vazante","artist":"Vela Norte"},{"kind":"removed","title":"Farol"}],"unchanged":11}}
```

- `playlist/log` and `playlist/diff` answer what `:log` and `:diff` do, and echo nothing: they
  are for a screen that shows them, and not for someone who typed a command.
- `target` is what `:co` takes: the name of a playlist or the hash of a commit of the current
  one. What it has and the current playlist, as it was last saved, doesn't is `added`.

### `history/*`

They need the topic `history`.

```json
{"jsonrpc":"2.0","id":25,"method":"history/track","params":{"recording_id":"01JA"}}
{"jsonrpc":"2.0","id":25,"result":{"plays":9,"last_played_at_ms":1798000000000}}
{"jsonrpc":"2.0","id":26,"method":"history/recent","params":{"limit":1}}
{"jsonrpc":"2.0","id":26,"result":{"tracks":[{"recording_id":"01JA","title":"Farol","artist":"Lia Prado","album":"Costa Clara","duration_ms":162000,"played_at_ms":1798000000000}]}}
```

- The history keeps everything that played, and only some of it **counts as a play**: a
  track of 30 seconds or more, of which half, or 4 minutes, was heard. Both methods only
  look at the plays that count.
- `artist` is the album artist or, without one, the artist, as in `library/artists`.
- `history/track` answers 0 `plays`, with no `last_played_at_ms`, for a track that never
  played or that is not known.
- `history/recent` has each track once, and only the ones that are in the library. `limit`
  is 100 without it, and never more than 500. The track that is playing is there too, if it
  has played before.
- For the plays of the current track, as in `plays 9`, ask `history/track` when the track
  changes and at each event of `history`.

### Export and import

`:export` writes a file, and answers its `path`. `:import` replaces the database and the config with
the ones of a file, and merges nothing: it is refused without `confirm: true`. `import/preview` reads
and checks the same file with nothing changed, to show what is lost before asking. The file and the
rules are in [export.md](export.md).

```json
{"jsonrpc":"2.0","id":41,"method":"command/run","params":{"line":":export"}}
{"jsonrpc":"2.0","id":41,"result":{"echo":{"text":"✓ exportado em ~/ishell-2026-12-25.zip","level":"ok"},"output":{"path":"/home/ana/ishell-2026-12-25.zip"}}}
{"jsonrpc":"2.0","id":42,"method":"import/preview","params":{"path":"~/ishell-2026-12-25.zip"}}
{"jsonrpc":"2.0","id":42,"result":{"path":"/home/ana/ishell-2026-12-25.zip","app":"1.0.0","current":{"playlists":2,"commits":9,"queue":12,"plays":140},"file":{"playlists":7,"commits":41,"queue":30,"plays":2210},"config":[{"key":"theme","from":"ishell","to":"nord"}],"folders":["/home/ana/music"]}}
{"jsonrpc":"2.0","id":43,"method":"command/run","params":{"line":":import! ~/ishell-2026-12-25.zip","confirm":true}}
{"jsonrpc":"2.0","id":43,"result":{"echo":{"text":"✓ importado · banco de antes: ~/.local/share/ishell/antes-do-import-2026-12-25-101500.sqlite3","level":"ok"},"output":{"backup":"/home/ana/.local/share/ishell/antes-do-import-2026-12-25-101500.sqlite3"}}}
```

- `current` is what leaves and `file` what comes in. `plays` are the ones that count.
- `config` has only the keys that this version uses and that would have another value.
- `folders` are the ones of this machine, which stay.
- `import/preview` needs the effect `write-file`, as `:import` does.
- Only one export, import or preview runs at a time. The first two are a job, `export` or `import`.
- The answer comes when it is over. A client that wants something meanwhile uses another connection.

## Events

The method is `event/` and the topic; the params are the whole state of the topic and
its `rev`.

```json
{"jsonrpc":"2.0","method":"event/player","params":{"rev":43,"playing":true,"position_ms":80000,"at_ms":1798000000000,"item":{"item_id":"01JF","recording_id":"01JA","title":"Farol","artist":"Maré Cheia","duration_ms":215000},"next":{"item_id":"01JG","recording_id":"01JC","title":"Vazante","artist":"Maré Cheia","duration_ms":188000},"volume":70,"repeat":"off","shuffle":false}}
{"jsonrpc":"2.0","method":"event/history","params":{"rev":7,"plays":128,"last":{"recording_id":"01JA","title":"Farol","artist":"Lia Prado","started_at_ms":1798000000000,"ended_at_ms":1798000215000,"played_ms":215000,"track_ms":215000,"end":"completed","counted":true}}}
{"jsonrpc":"2.0","method":"event/stats","params":{"rev":4,"today":"2026-12-24","week":{"listening_ms":0,"plays":0,"tracks":0},"month":{"listening_ms":395000,"plays":2,"tracks":1,"timeline":{"by":"day","from":"2026-11-25","listening_ms":[0,215000,0,0,0,0,0,0,0,0,0,0,0,0,0,180000,0,0,0,0,0,0,0,0,0,0,0,0,0,0]},"top_tracks":[{"recording_id":"01JA","title":"Farol","artist":"Lia Prado","album":"Costa Clara","plays":2,"listening_ms":395000}],"top_artists":[{"name":"Lia Prado","plays":2,"listening_ms":395000}],"top_albums":[{"title":"Costa Clara","artist":"Lia Prado","plays":2,"listening_ms":395000}]},"year":{"listening_ms":395000,"plays":2,"tracks":1,"timeline":{"by":"month","from":"2026-01-01","listening_ms":[0,0,0,0,0,0,0,0,0,0,215000,180000]},"top_tracks":[{"recording_id":"01JA","title":"Farol","artist":"Lia Prado","album":"Costa Clara","plays":2,"listening_ms":395000}],"top_artists":[{"name":"Lia Prado","plays":2,"listening_ms":395000}],"top_albums":[{"title":"Costa Clara","artist":"Lia Prado","plays":2,"listening_ms":395000}]},"all":{"listening_ms":395000,"plays":2,"tracks":1,"timeline":{"by":"day","from":"2026-11-26","listening_ms":[215000,0,0,0,0,0,0,0,0,0,0,0,0,0,180000,0,0,0,0,0,0,0,0,0,0,0,0,0,0]},"top_tracks":[{"recording_id":"01JA","title":"Farol","artist":"Lia Prado","album":"Costa Clara","plays":2,"listening_ms":395000}],"top_artists":[{"name":"Lia Prado","plays":2,"listening_ms":395000}],"top_albums":[{"title":"Costa Clara","artist":"Lia Prado","plays":2,"listening_ms":395000}]}}}
{"jsonrpc":"2.0","method":"event/lyrics","params":{"rev":3,"recording_id":"01JA","source":"lrc","lines":[{"at_ms":12000,"text":"a maré subiu"},{"at_ms":15500,"text":""}],"offset_ms":120,"file":"Farol.lrc"}}
{"jsonrpc":"2.0","method":"event/viz","params":{"rev":1,"bars":[120,480,1000,310]}}
{"jsonrpc":"2.0","method":"event/monitor","params":{"rev":9,"cpu":21,"output":{"route":["cpal","alsa","pipewire"],"latency_ms":43,"buffer_ms":1950,"target_ms":2000}}}
```

| Topic | What it has |
|---|---|
| `player` | playing or stopped, position, current item, the next one, volume, repeat, shuffle |
| `queue` | the items, in order, and in `order` the one they play in, when shuffled |
| `playlist` | the playlist checked out, whether there are unsaved changes, and the commit that is in a loose queue |
| `library` | the number of tracks; it says that the library changed |
| `jobs` | what is running: number, kind, state, percent, whether `:kill` stops it; and `done`, the last one of each kind that ended |
| `history` | how many plays count, and the last thing that played |
| `stats` | what was heard in the week, in the month, in the year and in all: the time, how much, the most played, and how it goes along the period |
| `lyrics` | the lines of the current track, where they are from and the offset |
| `config` | in `values`, every key, with its value as `:set` writes it; in `warning`, what is wrong with the file; in `path`, where it is; and in `entries`, each key with its section, its `line` in the file, whether it is `used` on the desktop, and the `warning` that is about it |
| `echo` | the last text for the echo line, from any client |
| `viz` | the bars of the visualizer, 0 to 1000 |
| `levels` | RMS and peak of each channel, 0 to 1000 |
| `monitor` | how the daemon is doing: `cpu`, in tenths of a percent of one core, and the output |

- **Revisions**: each topic has its own, and it grows by one with every event. A gap
  means a lost event: ask for the state again. After `subscribe` and `state/get`, ignore
  the events whose `rev` is not greater than that of the state.
- **Position**: not sent as it moves. While playing, it is `position_ms` plus the time
  since `at_ms`, in Unix milliseconds. If the two drift apart, as when the computer
  sleeps, there is a new event.
- **Player**: with `playing` false, the track is paused, or stopped if there is `stopped`:
  at the start, with the file closed. A track that ends is stopped. `next` is what plays
  when the current track ends: with `repeat` in `one`, it is the same track, and at the end
  of the queue there is none. Shuffled, it is not the one after it in `queue`.
- **History**: there is an event when something that played is recorded, even if it doesn't
  count (`counted` is false), after `:history clear`, and when plays go to another track by
  `relink`. `end` is `completed`, `skipped`, `stopped` or `error`.
- **Stats**: there is an event when the history changes, when the library has other names for what
  was heard, and when the day does. The history is only read while someone is subscribed, or when
  `state/get` asks.
  - `week` is the last 7 days and `month` the last 30, with `today`; `year` is the one of `today`,
    since January; `all` is the whole history. A play is of the day it started, where the
    daemon is. The distance from UTC is the one of now, for all of them.
  - `listening_ms` is all that was heard, skips too, and `plays` only what counts. `tracks` is how
    many different ones have a play.
  - `top_tracks`, `top_artists` and `top_albums` have 20 at most, by `plays`, then by
    `listening_ms` and by name. A track without `recording_id` has left the library, and an artist
    or an album may have left it too. Tracks without an album are in no album.
  - `timeline` has a time for each `day` or `month`, one after the other since `from`, and 0 where
    nothing was heard. Up to 31 days it is by day.
  - What a period has none of is missing.
- **Lyrics**: `source` is `lrc`, the file next to the track, or `tag`, and is missing without
  lyrics; `file` is the name that the `.lrc` has, there or not. A line has no `at_ms` when they
  aren't synced, and an empty `text` in a pause. `words` is only there if the source has the
  time of each one. There is an event when the track or a file changes, and with
  `:lyrics offset`. While `recording_id` is not the one of `player`, they are still of the track
  before.
- **The current line** is never sent: it is the last one whose `at_ms` is not after the
  position plus `offset_ms` and `source_offset_ms`, which is 0 when missing. To go to a line,
  `seek` to its `at_ms` minus both.
- **Queue**: an item with no `recording_id` has left the library, and can't play. Its
  `identity_id` is what `library/candidates` and `relink` take. `order` has the `item_id` of all
  of them as they play, and is only there with the shuffle on. With `repeat` in `all`, the first
  comes after the last.
- **Playlist**: `changes` is what `:w` would save: the `item_id` of the items that are
  new, and the ones that were taken out, each with the item of the queue that it came
  `after`, or none if it was the first. It is missing if there is nothing but a new order,
  and in a loose queue.
- **Streams**: `viz`, `levels` and `monitor` are frames. The daemon drops the late ones, and
  `state/get` doesn't have them. The first two only come while the music plays: when it stops,
  there is one last frame, with every bar at 0 and no channels.
- **Bars**: `viz` in `subscribe` says how many, from 1 to 256, and how many times a second. A
  number out of that becomes the nearest, and without `viz` there are 32 bars and 30 frames.
  The key `viz_fps` of the config is the most frames there are. With `viz` in `off` there are
  none. Each client has its own bars, and its own `rev`.
- **Levels** come ten times a second, each of the tenth of a second before it.
- **Monitor** comes once a second, with no music too. `output` has the `route` of the samples,
  how long the device takes to play them, and how much is decoded, of how much there may be. It
  is missing with the device closed, and `cpu` in the first frame.
- **New fields** may appear at any time. Ignore the ones you don't know.
- A `recording_id` is local to one machine, never a global identity.

## Commands

`command/list` answers the contract of every command: `name`, `aliases`, `example`,
`description`, `effect`, `runs`, `confirm`, `available` and `args`, a JSON Schema.
`:help` and Tab come from the same table.

### Who runs it

| `runs` | |
|---|---|
| `daemon` | Any client sends it. |
| `interface` | Modes, pickers, help. Each interface has its own; the daemon answers error -32005. |
| `selection` | It acts on what is selected, which the daemon doesn't know. The interface sends it by name, with the explicit item; a line gets error -32006. |

`theme` and `viz` open a picker, so they belong to the interface. The line `:theme
gruvbox` is a shortcut for `:set theme=gruvbox`, which the daemon runs.

`rm` and `mv` need the `rev` of the queue where the item was seen, and are refused with
error -32003 if it has changed: two open interfaces never remove the wrong track. In
`play` the `item` is optional and has a `rev` too. `queue add` and `add-to` take tracks
of the library and only add at the end, so their `rev` is optional.

`library play` puts tracks of the library in the place of the queue, and plays them from
`start`, which is 0 without it. The queue stays loose, and nobody edited it by hand: playing
another album asks nothing.

### What a command answers

The `echo` is for the echo line. These also have an `output`:

| Command | `output` |
|---|---|
| `:w`, and `add-to` when it makes a commit | the commit: `id`, `short`, `message`, `created_at_ms`, `added`, `removed` |
| `:log` | `commits`, the last one first |
| `:diff` | `lines`, each with `kind` (`added`, `removed`, `moved`), `title` and `artist`; and `unchanged` |
| `:library ls` | `folders` |
| `:history clear` | `deleted`: how many plays, with the ones that didn't count |

### The queue and the playlists

The queue is the working tree, and a playlist is a branch, as on Android.

- **Loose or not**: with a playlist checked out, the queue is that playlist, plus what was
  not saved yet. Without one, it is loose, and only `:branch` saves it.
- **Autosave**: with `autosave` on, as it is by default, the changes to a playlist become a
  commit by themselves after `autosave_interval` seconds with no other, before `:co` and when
  the daemon stops. A loose queue is never saved by itself.
- **`:co`** takes the name of a playlist or the hash of a commit of the current one. It
  answers `E37` if something would be lost: the changes to a playlist, with `autosave` off, or
  a loose queue edited by hand. `:co!` with `confirm` discards it. `library play` answers the
  same.
- **`:queue clear`** empties the queue and leaves the playlist checked out.
- **`branch` with `empty: true`** creates a playlist with no tracks, and changes nothing
  else.

### Effects

| Effect | What it touches |
|---|---|
| `pure` | nothing |
| `playback` | what is playing, and how |
| `read-file` | reads files of the user |
| `write-queue` | the queue |
| `write-library` | playlists, history, the folders of the library |
| `write-file` | files: config, export, lyrics offsets |
| `network` | the network. No command in 1.0 |

The table has the strongest effect of each command. Two calls are milder: `set` without
a `value` is `pure`, and `add-to` with `queue` as the target is `write-queue`.

### Table

`confirm` marks the ones refused without `confirm: true`, and `—` the ones that answer
`não se aplica no desktop`. In the contract, `confirm` is `never`, `always` or
`with-force`.

| Command | Aliases | Effect | Runs | |
|---|---|---|---|---|
| `:home` | `:1` | `pure` | `interface` |  |
| `:player` | `:2` | `pure` | `interface` |  |
| `:playlist` | `:list` `:3` | `pure` | `interface` |  |
| `:library` | `:lib` `:4` | `pure` | `interface` |  |
| `:lyrics` | `:lyr` `:6` | `pure` | `interface` |  |
| `:monitor` | `:mon` `:7` | `pure` | `interface` |  |
| `:stats` | `:stat` `:8` | `pure` | `interface` |  |
| `:config` | `:cfg` `:c` | `pure` | `interface` |  |
| `:q` |  | `pure` | `interface` |  |
| `:play` |  | `playback` | `daemon` |  |
| `:pause` |  | `playback` | `daemon` |  |
| `:toggle` |  | `playback` | `daemon` |  |
| `:stop` |  | `playback` | `daemon` |  |
| `:next` |  | `playback` | `daemon` |  |
| `:prev` |  | `playback` | `daemon` |  |
| `:seek` |  | `playback` | `daemon` |  |
| `:vol` |  | `playback` | `daemon` |  |
| `:repeat` |  | `playback` | `daemon` |  |
| `:shuffle` |  | `playback` | `daemon` |  |
| `:queue add` |  | `write-queue` | `selection` |  |
| `:queue clear` |  | `write-queue` | `daemon` | confirm |
| `:rm` |  | `write-queue` | `selection` |  |
| `:mv` |  | `write-queue` | `selection` |  |
| `:add-to` |  | `write-library` | `selection` |  |
| `:w` | `:commit` | `write-library` | `daemon` |  |
| `:branch` |  | `write-library` | `daemon` |  |
| `:co` | `:checkout` | `write-queue` | `daemon` | confirm with `!` |
| `:log` |  | `pure` | `daemon` |  |
| `:diff` |  | `pure` | `daemon` |  |
| `:rename` |  | `write-library` | `daemon` |  |
| `:dup` |  | `write-library` | `daemon` |  |
| `:delete` |  | `write-library` | `daemon` | confirm |
| `:scan` | `:rescan` | `read-file` | `daemon` |  |
| `:library add` | `:lib add` `:add-folder` | `write-library` | `daemon` |  |
| `:library ls` | `:lib ls` `:sources` | `pure` | `daemon` |  |
| `:library rm` | `:lib rm` | `write-library` | `daemon` |  |
| `:library play` | `:lib play` | `write-queue` | `selection` | confirm with `!` |
| `:relink` |  | `write-library` | `selection` |  |
| `:messages` |  | `pure` | `daemon` |  |
| `:lyrics offset` | `:lyr offset` | `write-file` | `daemon` |  |
| `:history clear` |  | `write-library` | `daemon` | confirm |
| `:set` |  | `write-file` | `daemon` |  |
| `:set all&` |  | `write-file` | `daemon` | confirm |
| `:undo` | `:u` | `write-file` | `daemon` |  |
| `:theme` |  | `write-file` | `interface` |  |
| `:viz` |  | `write-file` | `interface` |  |
| `:viz full` |  | `pure` | `interface` |  |
| `:wallpaper pick` |  | `write-file` | `interface` | — |
| `:export` |  | `write-file` | `daemon` |  |
| `:import` |  | `write-file` | `daemon` | confirm |
| `:kill` |  | `read-file` | `daemon` |  |
| `:help` |  | `pure` | `interface` |  |
| `:about` |  | `pure` | `interface` |  |
| `:lock` |  | `pure` | `interface` | — |
| `:unlock` |  | `pure` | `interface` | — |
| `:shutdown` |  | `playback` | `daemon` |  |

What is typed follows the grammar of ishell-android, with these additions:

- `:library add` and `:import` take a path. Without one, the interface asks for it.
- `:export` takes a file that doesn't exist yet or a folder. Without either, it goes to the home.
- `:seek +5s` and `:seek -5s` move from where the track is, and `:vol +5` and `:vol -5`
  change the volume by that much. By name, they are `relative: true`. The echo has the
  result: `: seek 1:25`, `: vol 75`.
- `:stop`, `:queue clear`, `:library play` and `:shutdown` are new.

## Errors

| Code | Meaning |
|---|---|
| -32700, -32600 to -32603 | those of JSON-RPC |
| -32000 | `initialize` has not been called |
| -32001 | unsupported protocol; `data.supported` has the version |
| -32002 | the command needs `confirm: true` |
| -32003 | the queue changed; `data.rev` has the current revision |
| -32004 | the effect or the topic was not granted to this client |
| -32005 | the command belongs to the interface |
| -32006 | the command needs an explicit item |
| -32007 | the command doesn't apply to the desktop |
| -32008 | the command is not available yet in this version of the daemon |
| 32, 37, 471, 474, 492, 518 | errors of ishell, in the style of vim: `E37` is 37 |
| 1 | errors of ishell with no number |

The `message` of an ishell error is the text for the echo line, the same as on Android:

```json
{"jsonrpc":"2.0","id":19,"method":"command/run","params":{"line":":co foco"}}
{"jsonrpc":"2.0","id":19,"error":{"code":37,"message":"E37: No write since last change (add ! to override)"}}
```
