#!/usr/bin/env bash
set -euo pipefail

export ENV=production
export DOT_ENV_FILE=/home/rodda/black-rod/.env
export BLACK_ROD_RELEASE_ROOT=/var/lib/standings-rust/current

set -a
source /etc/default/standings-rust
set +a
exec "$BLACK_ROD_RELEASE_ROOT/black-rod" "${1:-cache_mittab_results}"
