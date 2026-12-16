#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
export CANVASTTY_USER_DATA_DIR="$PWD/work/dev-profile"
mkdir -p -m 700 -- "$CANVASTTY_USER_DATA_DIR"
unset ELECTRON_RUN_AS_NODE ELECTRON_RENDERER_URL
exec ./node_modules/.bin/electron . "$@"
