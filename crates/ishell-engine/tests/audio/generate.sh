#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Gabriel da Silva
# SPDX-License-Identifier: GPL-3.0-or-later
# Makes the audio of the tests: one second of a tone, with invented tags. Needs ffmpeg.
set -euo pipefail
cd "$(dirname "$0")"

make() {
    local file="$1"
    shift
    ffmpeg -nostdin -v error -y -f lavfi -i sine=frequency=440:duration=1:sample_rate=48000 \
        -ac 1 -map_metadata -1 -fflags +bitexact -flags:a +bitexact \
        -metadata title="Farol" -metadata artist="Lia Prado" \
        -metadata album_artist="Maré Cheia" -metadata album="Costa Clara" \
        -metadata track=3/9 -metadata disc=1/2 -metadata date=2019 -metadata genre=Samba \
        "$@" "$file"
    cat >"$file.license" <<'LICENSE'
SPDX-FileCopyrightText: 2026 Gabriel da Silva
SPDX-License-Identifier: GPL-3.0-or-later
LICENSE
}

make tone.mp3 -c:a libmp3lame -b:a 32k
make tone.flac -c:a flac -ar 8000 -sample_fmt s16
make tone.ogg -c:a libvorbis -q:a 0
make tone.opus -c:a libopus -b:a 16k
make tone.m4a -c:a aac -b:a 24k
make tone.aac -c:a aac -b:a 24k -f adts -write_id3v2 1
make tone.wav -c:a pcm_u8 -ar 8000
