#!/usr/bin/env bash
set -euo pipefail

revision=${1:?Expected the prepared release revision}
[[ $revision =~ ^[0-9a-f]{40}$ ]]
base=/var/lib/standings-rust
checkout=/home/rodda/black-rod
prepared="$base/releases/$revision"
test "$(cat "$base/prepared/revision")" = "$revision"
test "$(cat "$prepared/revision")" = "$revision"

if [[ -n ${FORUM_PROFILE_API_TOKEN:-} ]]; then
    [[ $FORUM_PROFILE_API_TOKEN =~ ^[a-f0-9]{64}$ ]]
    token_file=$(mktemp /etc/default/.standings-rust-forum.XXXXXXXX)
    chmod 600 "$token_file"
    printf 'FORUM_PROFILE_API_TOKEN=%s\n' "$FORUM_PROFILE_API_TOKEN" > "$token_file"
    mv -Tf -- "$token_file" /etc/default/standings-rust-forum
    unset FORUM_PROFILE_API_TOKEN
fi

(
    set -a
    source /etc/default/standings-rust
    set +a
    export ENV=production DOT_ENV_FILE="$checkout/.env" BLACK_ROD_RELEASE_ROOT="$prepared"
    "$prepared/black-rod" migrate
)

install -m 644 "$checkout/deploy/standings-rust.service" /etc/systemd/system/standings-rust.service
systemctl daemon-reload
previous=$(readlink "$base/current" || true)
switch_to() {
    local target=$1
    local update
    update=$(mktemp -d "$base/.activate.XXXXXXXX")
    ln -s "$target" "$update/current"
    mv -Tf -- "$update/current" "$base/current"
    rmdir "$update"
}
switch_to "releases/$revision"
if ! systemctl restart standings-rust.service || ! systemctl is-active --quiet standings-rust.service; then
    if [[ -n $previous ]]; then
        switch_to "$previous"
        systemctl restart standings-rust.service
    fi
    exit 1
fi
install -m 644 "$checkout/deploy/mittab-results-cache.cron" /etc/cron.d/black-rod-mittab-cache
