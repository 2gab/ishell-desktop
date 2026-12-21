#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Gabriel da Silva
# SPDX-License-Identifier: GPL-3.0-or-later
# ishell has no downloader: extracting audio from streaming services is not
# something it does (CLAUDE.md). Refuses any crate in Cargo.lock, direct or not,
# whose name or source mentions one.
#
# Usage: check-no-downloaders.sh [Cargo.lock]
set -euo pipefail

lock="${1:-$(dirname "$0")/../Cargo.lock}"
# "migu" alone would also match names such as "miguel".
refused='youtube|yt[-_]?dlp?|netease|migu([^e]|$)|kugou'

packages="$(grep -E '^(name|source) = ' "$lock" | tr -d '"')"

if found="$(grep -iE "$refused" <<<"$packages")"; then
    echo "downloader in the dependencies:" >&2
    echo "$found" >&2
    exit 1
fi

echo "no downloader in the dependencies"
