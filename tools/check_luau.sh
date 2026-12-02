#!/usr/bin/env bash
# Strict Luau type check for RGE scripts against generated `scripts/types/rge.d.luau`.
#
# Usage: tools/check_luau.sh [--require] [files...]
# Exit codes:
#   0  all checked Luau scripts passed strict analysis
#   1  type/syntax errors found (or missing analyzer when --require is set)
#  77  luau-analyze / luau-lsp not installed on this host (not_run)
set -uo pipefail
cd "$(dirname "$0")/.."

REQUIRE=0
TARGETS=()
for arg in "$@"; do
  case "$arg" in
    --require) REQUIRE=1 ;;
    *) TARGETS+=("$arg") ;;
  esac
done

DEFS="scripts/types/rge.d.luau"
if [ ! -f "$DEFS" ]; then
  echo "error: missing generated Luau type definitions: $DEFS" >&2
  exit 1
fi

if [ ${#TARGETS[@]} -eq 0 ]; then
  while IFS= read -r f; do
    TARGETS+=("$f")
  done < <(find scripts examples/scripts -type f -name '*.luau' ! -name '*.d.luau' 2>/dev/null | sort)
fi

if [ ${#TARGETS[@]} -eq 0 ]; then
  echo "no .luau scripts found to check"
  exit 0
fi

ANALYZER="${LUAU_ANALYZE:-}"
if [ -z "$ANALYZER" ]; then
  if command -v luau-analyze >/dev/null 2>&1; then
    ANALYZER="$(command -v luau-analyze)"
  elif command -v luau-lsp >/dev/null 2>&1; then
    ANALYZER="$(command -v luau-lsp)"
  fi
fi

if [ -z "$ANALYZER" ]; then
  echo "not_run: luau-analyze not installed (checked LUAU_ANALYZE, luau-analyze, luau-lsp)"
  if [ "$REQUIRE" = 1 ]; then
    exit 1
  fi
  exit 77
fi

base="$(basename "$ANALYZER")"
if [[ "$base" == luau-lsp* ]]; then
  exec "$ANALYZER" analyze --force-strict-mode "--defs=$DEFS" "${TARGETS[@]}"
fi

HELP="$("$ANALYZER" --help 2>&1 || true)"
CMD=("$ANALYZER")
if printf '%s' "$HELP" | grep -q -- '--mode='; then
  CMD+=(--mode=strict)
elif printf '%s' "$HELP" | grep -q -- '--strict'; then
  CMD+=(--strict)
fi
if printf '%s' "$HELP" | grep -q -- '--defs'; then
  CMD+=("--defs=$DEFS")
  CMD+=("${TARGETS[@]}")
else
  # Upstream luau-analyze reads `--!strict` / `.luaurc` aliases (e.g. `require("@rge")`).
  CMD+=("$DEFS" "${TARGETS[@]}")
fi

exec "${CMD[@]}"
