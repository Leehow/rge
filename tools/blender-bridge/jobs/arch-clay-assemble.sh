#!/bin/bash
set -euo pipefail
OUT=runs/clay-input
mkdir -p "$OUT"
cargo build --offline --locked --release -p agf-cli
cargo build --offline --locked --release -p agf-client --no-default-features --example arch_clay_export
AGF="$CARGO_TARGET_DIR/release/agf"
PLAN=examples/arch/rivervale-castle.arch.json
BASE=examples/worlds/rivervale-arch-v5-base.world.json
SITED=examples/worlds/rivervale-arch-v5-clay-sited.world.json
WORLD=examples/worlds/rivervale-arch-v5-clay-merged.world.json
CAMS=concept_castle,road_approach,aerial_three_quarter,dragon_orbit
"$AGF" arch site "$PLAN" --world "$BASE" --out "$OUT/site.json"
python3 - "$BASE" "$OUT/site.json" "$SITED" <<'PY'
import sys, json
w = json.load(open(sys.argv[1]))
site_relief = json.load(open(sys.argv[2]))["relief"]
new_ids = {r.get("id") for r in site_relief if r.get("id")}
w["relief"] = [r for r in w.get("relief", []) if r.get("id") not in new_ids] + site_relief
json.dump(w, open(sys.argv[3], "w"))
PY
"$AGF" arch massing "$PLAN" --world "$SITED" --out "$OUT/massing"
python3 tools/arch_massing_sheet.py --merge-world "$BASE" --site "$OUT/site.json" --massing-props "$OUT/massing/props.json" --out "$WORLD"
"$AGF" arch lint "$PLAN" --world "$WORLD" --cameras "$CAMS" --mode massing > "$OUT/lint.json"
"$CARGO_TARGET_DIR/release/examples/arch_clay_export" "$WORLD" "$OUT/massing/library" "$CAMS" "$OUT/geometry.json" "$PLAN"
cp "$WORLD" "$OUT/world.json"
