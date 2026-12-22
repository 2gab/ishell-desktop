<!--
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# CLAUDE.md — working rules for this repository

## Git and PR flow

- Never commit directly to `main` (its only direct commit is the empty root). One
  branch per task, prefixed with `feat/`, `fix/`, `docs/` or `chore/`.
- Commits in [Conventional Commits](https://www.conventionalcommits.org/), in
  English. Each one compiles and passes the tests on its own.
- Never run `git push`, create a repository, open a PR or merge. When a task is
  finished: write the PR body in `~/pr-desktop-<stage>.md` (sections "O que mudou"
  and "Como testar", with commands and steps) and hand the user the commands ready
  for them to run:
  ```
  git push -u origin <branch>
  gh pr create --base main --title "..." --body-file ~/pr-desktop-<stage>.md
  ```
- Subagents only read. Only the main agent writes files or commits.
- Untracked files that don't belong to the current task are not added, moved or
  deleted.

## Architecture

The why is in [docs/adr/0001-architecture.md](docs/adr/0001-architecture.md); the
stages are in [docs/roadmap.md](docs/roadmap.md).

- **Only `ishelld` opens the database.** `ishell-engine` is the only crate that
  depends on `ishell-core`, and `ishelld` the only binary that uses it.
- **The protocol is the only door.** The TUI, `ishell ctl` and ae do nothing that
  another client couldn't do. If an interface needs a way around, the protocol is
  wrong: fix the protocol.
- `ishell-proto` has no audio, database or terminal code. `ishell-view` doesn't
  depend on ratatui.
- Every command has a contract: name, description, arguments and effect.
  Destructive ones are refused without `confirm: true`.
- Logic that ishell-android also has (LRC, play tracker, `:` parser, config) is
  written pure and isolated, with no tokio and no I/O: after 1.0 it moves to
  `ishell-core`.
- The audio callback (`player/mixer.rs`) never waits, allocates or locks: a test counts
  its allocations. The visualizer only processes
  PCM while someone is subscribed to it.
- `config.toml`, the database and the export have the same format as on Android.
  What only exists here goes in `[desktop]`.

## ishell-core

Pinned by `rev` in the root `Cargo.toml`: always the commit that ishell-android has
in `third_party/ishell-core`, never a branch.

To work against a local checkout, create `.cargo/config.toml`, which is in
`.gitignore`:

```toml
[patch."https://github.com/2gab/ishell-core"]
ishell-core = { path = "../ishell-core/core" }
```

The path is relative to the root of this repository. While the patch is on, Cargo
removes the `source` line of `ishell-core` from `Cargo.lock`. Never commit that:
delete `.cargo/config.toml` and run `git checkout Cargo.lock` before committing (or
`cargo check`, if the lock file has other changes to keep). CI uses `--locked` and
fails if it slips through.

## License

- Every new file is GPL-3.0-or-later and has the two SPDX lines (copyright and
  license) at the top, in a comment. A file that can't have them gets a `.license`
  file next to it or an entry in `REUSE.toml`.
- The old desktop ishell is a fork of termusic and mostly MIT (except
  `lib/src/podcast/`, GPLv3). A file with code from there keeps its copyright notice
  and stays `MIT` (or `MIT AND GPL-3.0-or-later` if substantially modified here),
  and says which commit it came from. It is never silently relicensed. When in doubt
  about where code came from, stop and ask.
- `LICENSES/MIT.txt` is there for those files. `reuse lint` fails on a license that no
  file uses, so it leaves with the last of them.
- The logo is not GPL: every file that has it carries a `.license` with
  `LicenseRef-ishell-trademark`. See [TRADEMARKS.md](TRADEMARKS.md).
- A new dependency needs a license in `deny.toml`, and enters only in the stage that
  uses it. One that the plan doesn't list is asked about first.
- Third-party reference images (moodboards, screenshots of other apps) never enter
  the repository.

## Content

- **No downloader.** Nothing here extracts audio from streaming services; that stays
  in yit, a separate tool. Fetching a podcast episode from its RSS feed is not that,
  and is allowed.
- Audio never goes to another person, only control and metadata. No circumventing
  DRM. No telemetry. Anything that uses the network is optional and off by default.
- Tests, examples and screenshots use synthesized, Creative Commons or public domain
  audio, with invented names and never real lyrics.

## Environment

- Don't install anything on the system (`pacman`, `rustup`, `cargo install`, `pip`,
  etc.) without asking first.
- Temporary files and backups go in `~/`, never in `/tmp`, which a reboot clears.
- Never touch `~/.android-keys/`.

## Mandatory checks before saying it is finished

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny --all-features check
./scripts/check-spdx.sh
./scripts/check-no-downloaders.sh
reuse lint
```

If a tool isn't installed, say so and leave that check to CI.
