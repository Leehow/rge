#!/bin/sh
set -eu
cd "$(dirname "$0")"
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
    if [ -d /Volumes/samsung/rcl-build ]; then
        CARGO_TARGET_DIR=/Volumes/samsung/rcl-build/rge/target
    else
        CARGO_TARGET_DIR="$PWD/../../code2-support/rge/build/mac-play"
    fi
    export CARGO_TARGET_DIR
fi
if [ "${1:-}" = "--live" ]; then
    shift
    cargo build --offline --locked -j 3 -p agf-client
    exec python3 examples/hall_backend.py --client "$CARGO_TARGET_DIR/debug/agf-client" "$@"
fi
exec cargo run --offline --locked -j 3 -p agf-client -- "$@"
