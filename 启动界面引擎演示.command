#!/bin/zsh
set -euo pipefail
cd "$(dirname "$0")"
exec cargo run --release -p agf-client -- \
  --ui examples/ui-showcase/tactical.ui.json \
  --project examples/archive-room/project.agf.json \
  --snapshot examples/archive-room/initial-view.json \
  --profile 3d "$@"
