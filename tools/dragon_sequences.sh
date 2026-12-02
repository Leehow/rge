#!/bin/bash
# In-context dragon sequences over the castle (offscreen): one 5 s segment per flight phase from
# the chase camera, and the takeoff / landing / perch from the ground road camera, 8 fps.
# Usage: tools/dragon_sequences.sh <agf binary> <out dir>
set -e
AGF=$1; OUT=$2; W=examples/worlds/castle-dragon.world.json
mkdir -p "$OUT"
seg() { # name camera start_s
  "$AGF" capture --world $W --camera "$2" --time-s "$3" --frames 40 --fps 8 --size 1280x720 --out "$OUT/$1" --mp4 on
}
# Phase timings come from the routine timeline (perch 0-12, takeoff 12-19.7, climb 19.7-67.2,
# glide 67.2-75.3, dive 75.3-101.2, land 101.2-141.8 at commit e3ff46a).
seg chase_takeoff dragon_chase 12
seg chase_climb dragon_chase 30
seg chase_glide dragon_chase 68
seg chase_dive dragon_chase 82
seg chase_approach dragon_chase 118
seg chase_flare dragon_chase 136.5
seg road_perch castle_road 3
seg road_takeoff castle_road 12
seg road_climb castle_road 21
seg road_flare castle_road 136.5
