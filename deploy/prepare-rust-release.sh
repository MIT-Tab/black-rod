#!/usr/bin/env bash
set -euo pipefail
umask 077

revision=${1:-}
checksum=${2:-}
if [[ ! $revision =~ ^[0-9a-f]{40}$ || ! $checksum =~ ^[0-9a-f]{64}$ || $# != 2 ]]; then
    echo 'Usage: standings-prepare-rust REVISION SHA256 < release.tar.gz' >&2
    exit 2
fi

base=/var/lib/standings-rust
install -d -m 0750 -o root -g rodda "$base" "$base/releases"
exec 9>"$base/prepare.lock"
flock 9
incoming=$(mktemp -d "$base/releases/.incoming.XXXXXXXX")
trap 'rm -rf -- "$incoming"' EXIT
cat >"$incoming/release.tar.gz"
printf '%s  %s\n' "$checksum" "$incoming/release.tar.gz" | sha256sum --check --status

target="$base/releases/$revision"
if [[ ! -d "$target" ]]; then
    mkdir "$incoming/payload"
    # The release contains only ordinary files and directories with portable paths.
    LC_ALL=C tar -tzf "$incoming/release.tar.gz" --absolute-names --quoting-style=escape > "$incoming/names"
    LC_ALL=C tar -tvzf "$incoming/release.tar.gz" --absolute-names --quoting-style=escape > "$incoming/types"
    while IFS= read -r member; do
        if [[ ! $member =~ ^[A-Za-z0-9_./+@-]+$ || /$member/ =~ /\.{1,2}/ || $member == /* || $member == *//* ]]; then
            echo 'Invalid path in Standings release' >&2
            exit 1
        fi
        case "$member" in
            black-rod|webpack-stats.json|revision|apda/assets/*|rust/assets/oty_guide.txt|rust/static/vendor/*) ;;
            *) echo 'Unexpected path in Standings release' >&2; exit 1 ;;
        esac
    done < "$incoming/names"
    if LC_ALL=C grep -q '^[^-d]' "$incoming/types"; then
        echo 'Unexpected member type in Standings release' >&2
        exit 1
    fi
    tar -xzf "$incoming/release.tar.gz" -C "$incoming/payload" --no-same-owner --no-same-permissions
    payload="$incoming/payload"
    test "$(cat "$payload/revision")" = "$revision"
    test -x "$payload/black-rod"
    DOT_ENV_FILE=/dev/null "$payload/black-rod" verify-release
    chgrp -R rodda "$payload"
    chmod -R g+rX,o-rwx "$payload"
    mv -- "$payload" "$target"
else
    test "$(cat "$target/revision")" = "$revision"
fi

ln -s "releases/$revision" "$incoming/prepared"
mv -Tf -- "$incoming/prepared" "$base/prepared"
printf 'Prepared Standings release %s\n' "$revision"
