#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Gabriel da Silva
# SPDX-License-Identifier: GPL-3.0-or-later
# Puts together what a release has, from binaries that are already built:
#     cargo build --release --locked -p ishell -p ishelld
#
# Usage: dist.sh <version> <empty directory>
# It writes there ishell-desktop-<version>-x86_64-unknown-linux-gnu.tar.gz and SHA256SUMS, for
# the release, and NOTES.md, its text, from CHANGELOG.md.
set -euo pipefail

version="${1:?which version?}"
out="$(realpath "${2:?where to?}")"
cd "$(dirname "$0")/.."

binaries="${CARGO_TARGET_DIR:-target}/release"
name="ishell-desktop-$version-x86_64-unknown-linux-gnu"

for program in ishell ishelld; do
    if [[ "$("$binaries/$program" --version)" != "$program $version" ]]; then
        echo "$binaries/$program is not of version $version" >&2
        exit 1
    fi
done

awk -v title="## $version" '
    $0 == title { inside = 1; next }
    /^## / { inside = 0 }
    inside
' CHANGELOG.md | sed '/./,$!d' >"$out/NOTES.md"
if [[ ! -s "$out/NOTES.md" ]]; then
    echo "CHANGELOG.md says nothing of $version" >&2
    exit 1
fi

mkdir "$out/$name"
install -m755 "$binaries/ishell" "$binaries/ishelld" "$out/$name"
# The code that decodes audio is also under the MIT license, whose text has to go along.
install -m644 LICENSE LICENSES/MIT.txt README.md CHANGELOG.md \
    packaging/systemd/ishelld.service "$out/$name"
# The same files make the same tar, whoever builds it.
tar --create --directory="$out" --sort=name --owner=0 --group=0 --numeric-owner \
    --mtime="@$(git log -1 --format=%ct)" "$name" | gzip -n >"$out/$name.tar.gz"
rm -r "${out:?}/$name"

cd "$out"
sha256sum "$name.tar.gz" >SHA256SUMS
