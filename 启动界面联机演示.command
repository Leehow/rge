#!/bin/zsh
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release --locked -p agf-client
BIN="${CARGO_TARGET_DIR:-$PWD/target}/release/agf-client"
exec python3 examples/hall_backend.py \
  --project examples/archive-room/project.agf.json \
  --client "$BIN" \
  --ui examples/ui-showcase/live_hall.ui.json \
  --project examples/archive-room/project.agf.json \
  --profile 3d "$@"
