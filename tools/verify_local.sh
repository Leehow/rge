#!/usr/bin/env bash
# Local verification run on this machine. Runs the contract checks, CPU replay, workspace tests,
# GPU tests and, unless --no-scene-gate, the scene-quality gate, then writes an evidence report to
# docs/verification/<date>-<commit>.md. Exit code is non-zero if any step fails.
#
#   tools/verify_local.sh [--no-scene-gate] [--no-gpu] [--release]
#
# Daily scene-gate verification builds with `--profile dev-opt` (ARCH-M0); pass `--release`
# for final showcase / performance-gate verification.
set -uo pipefail
cd "$(dirname "$0")/.."
SCENE_GATE=1; GPU=1; GATE_PROFILE="dev-opt"
for a in "$@"; do
  case "$a" in
    --no-scene-gate) SCENE_GATE=0 ;;
    --no-gpu) GPU=0; SCENE_GATE=0 ;;
    --release) GATE_PROFILE="release" ;;
    *) echo "unknown option $a" >&2; exit 2 ;;
  esac
done
PY="${AGF_TEST_PYTHON:-python3}"
COMMIT=$(git rev-parse --short HEAD)
DIRTY=$(git status --porcelain | grep -v '^??' | wc -l | tr -d ' ')
STAMP=$(date -u +%Y-%m-%dT%H%MZ)
mkdir -p docs/verification
OUT="docs/verification/${STAMP}-${COMMIT}.md"
LOGDIR=$(mktemp -d)
trap 'rm -rf "$LOGDIR"' EXIT
FAIL=0
ROWS=""
step() {  # step <name> <command...>
  local name="$1"; shift
  local log="$LOGDIR/$(echo "$name" | tr ' /+' '___').log"
  local t0; t0=$(date +%s)
  local st rc=0
  "$@" >"$log" 2>&1 || rc=$?
  if [ "$rc" -eq 0 ]; then
    st=pass
  elif [ "$rc" -eq 77 ]; then
    st=not_run
  else
    st=FAIL
    FAIL=1
  fi
  local dt=$(( $(date +%s) - t0 ))
  local summary
  summary=$(grep -E "^test result:" "$log" | awk '{p+=$4;f+=$6;i+=$8} END{if(NR) printf "%d passed / %d failed / %d ignored", p,f,i}')
  [ -z "$summary" ] && summary=$(tail -1 "$log" | cut -c1-120 | tr '|' '/')
  ROWS+="| ${name} | ${st} | ${summary} | ${dt}s |"$'\n'
  echo "[$st] $name (${dt}s)"
  if [ "$st" = FAIL ]; then tail -20 "$log"; fi
}
step "contract + test specs" bash -c "$PY tools/validate_contract.py && $PY tools/validate_test_specs.py"
step "luau strict typecheck" bash tools/check_luau.sh
step "live backend contract" "$PY" tests/live/test_backend.py -v
step "workspace tests" cargo test --locked --workspace
step "client lib without graphics" cargo test --locked --no-default-features -p agf-client --lib
step "CPU replay suite" bash -c "cargo run --locked --no-default-features -p agf-cli --features test-tools -- test run --suite tests/runtime/suites/01-cpu-replay.json --out '$LOGDIR/replay' --json && $PY tests/runtime/check_replay.py --engine ${CARGO_TARGET_DIR:-target}/debug/agf --out '$LOGDIR/reference'"
if [ $GPU = 1 ]; then
  step "GPU render tests" cargo test --locked -p agf-render --features gpu-tests
fi
GATE=""
if [ $SCENE_GATE = 1 ]; then
  BUSY=$(ioreg -r -c IOAccelerator -d 1 2>/dev/null | grep -o '"Device Utilization %"=[0-9]*' | head -1 | cut -d= -f2)
  if [ "$GATE_PROFILE" = "release" ]; then
    GATE_CARGO_ARGS="--release"
  else
    GATE_CARGO_ARGS="--profile ${GATE_PROFILE}"
  fi
  step "scene gate (${GATE_PROFILE})" bash -c "cargo build --locked ${GATE_CARGO_ARGS} -p agf-cli && ${CARGO_TARGET_DIR:-target}/${GATE_PROFILE}/agf scene-gate --out '$LOGDIR/gate' > '$LOGDIR/gate.json'"
  ROWS_GATE=$(python3 -c "import json;d=json.load(open('$LOGDIR/gate.json'));[print(f'| {k} | {v[\"frame_ms_median\"]} | {v[\"frame_ms_best\"]} |') for k,v in d['timings'].items()]" 2>/dev/null)
  GATE="GPU utilisation before the gate: ${BUSY:-unknown}% (above ~10% means another job shares the GPU; timings are then upper bounds).

| Camera | Median ms | Best ms |
|---|---|---|
${ROWS_GATE}"
fi
{
  echo "# Local verification ${STAMP}"
  echo
  echo "- Commit: \`${COMMIT}\` (tracked files modified at run time: ${DIRTY})"
  echo "- Host: $(uname -sm)"
  echo "- Overall: $([ $FAIL = 0 ] && echo PASS || echo FAIL)"
  echo
  echo "| Step | Result | Summary | Time |"
  echo "|---|---|---|---|"
  printf "%s" "$ROWS"
  if [ -n "$GATE" ]; then
    echo
    echo "## Scene gate frame times (2560x1440, 4x MSAA, ${GATE_PROFILE})"
    echo
    echo "$GATE"
  fi
} > "$OUT"
echo "report: $OUT"
exit $FAIL
