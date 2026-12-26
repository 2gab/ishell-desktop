#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Gabriel da Silva
# SPDX-License-Identifier: GPL-3.0-or-later
# What `reuse lint` does not check: new files are GPL unless they say otherwise
# on purpose, and the logo is never GPL.
set -euo pipefail

cd "$(dirname "$0")/.."

# REUSE-IgnoreStart
tag='SPDX-License-Identifier:'
# REUSE-IgnoreEnd
logo_license='LicenseRef-ishell-trademark'
status=0

while IFS= read -r -d '' file; do
    if ! head -n 5 "$file" | grep -qF "$tag"; then
        echo "missing SPDX header in the first 5 lines: $file" >&2
        status=1
    fi
done < <(git ls-files -z -- '*.rs' '*.toml' '*.sh' '*.yml' '*.service' '*PKGBUILD')

while IFS= read -r -d '' file; do
    [[ "$file" == *.license ]] && continue
    if ! grep -qxF "$tag $logo_license" "$file.license" 2>/dev/null; then
        echo "logo file not marked as $logo_license: $file" >&2
        status=1
    fi
done < <(git ls-files -z -- 'crates/ishell-view/assets/ascii/*')

exit "$status"
