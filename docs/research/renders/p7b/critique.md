# Round P-7b: lit windows, alley composition, thatch, generated detail (Tier A, against target-reference.png)

## Evidence
- Four-way comparison per hero, `compare-hero_*.jpg`:
  - P-7 as merged (`../p7-kits/after/`)
  - P-7b with kit + CC0 (`after/`)
  - P-7b with kit + generated detail (`generated/`)
  - P-7b with `--gi on` (`gi-on/`, P-3b GI merged from claude/realism-2 e0cac79)
- CC0 against generated side by side: `side-by-side-cc0-vs-generated-hero_*.jpg`
- Kit sheets:
  - `kit-sheet-golden.jpg`: lit windows at golden hour
  - `kit-sheet-generated.jpg`: trim and cut-outs
- The generated run uses `AGF_KIT_OVERRIDE=examples/overrides/gentex-detail.kit-override.json` and `AGF_PBR_OVERLAY=<records/p7b-generated-overlay>`. The overlay is private and not committed.
- The default scene is unchanged by the override. The castle is out of scope (P-9) and was not touched.
- GPU utilisation was 98 % at the start of the batch; it went through the shared gpu-lock.

## Scores
Only axes that moved are noted; the rest keep the P-7 values.

| Hero | P-7 | P-7b kit + CC0 | P-7b kit + generated |
|---|---|---|---|
| alley | 31 | **32** (lighting 6 → 7) | **33** (+ materials 5 → 6) |
| castle | 37 | 37 (untouched, P-9) | 37 |
| lakeside | 34 | **35** (materials 6 → 7) | 35 |

**Alley.**
- The two grey sheets are gone. The laundry is now small, muted cloths on a rope between two wall hooks; the rule is higher and sparser, and none happens to fall in this frame.
- The frame shows the smithy's jettied facade with a warm leaded window lit from a room behind it, the door, the plinth and steps, and the lane receding on the left. That is the focal point the reference has.
- The light pool on the cobbles is subtle, because the spill lights compete with the door lanterns.
- With generated detail:
  - the door is the Codex plank door with an arched head, strap hinges and a ring;
  - the rails carry the carved oak band, the posts and studs the plain oak strip, and the sills the sill strip.
  - Materials read richer and less "procedural".
- Still not the reference:
  - no grime, no soot, no sag;
  - the timber is too uniform;
  - the trim tiles visibly, at the same carving on every rail.

**Lakeside.**
- The thatch reads as light straw-brown, with the under-layers darker than the top course; before, it was almost black.
- In daylight it is now slightly too flat and yellow, and the eave fringe lacks dark shadowed straw ends.
- Windows are correctly dark at noon (sun gate).
- With generated detail the cut-outs are too small at this distance to change the score. A different seed sequence moved one chimney and some moss pads: the trim lookup consumes the random stream differently. That is a known side effect, not a regression.

**GI on.**
- The P-3b bake does pick up the window emissive and spill lights: interiors read warmer and the facades are overall slightly darker and more contrasted.
- A distinct warm bounce on the alley cobbles or opposite walls is **not visible** at this exposure. The spill lights are only 7 units within 6.5 m, and the bake resolution may smooth them out.
- No score change. Next step: raise the spill intensity per kit data and re-check with GI.

## Not done / gaps
- **Glass.** Translucent glass in front of the room hid it: the renderer's blend path covered the room. Windows with an interior therefore have no glass sheet, only cames. There is no glass reflection.
- **Parallax interior.** Not done: the room is a real box.
- **Lit windows and cards.** Generated window cards replace only unlit windows, so lit ones keep the room visible (`card.when_lit` is false).
- **Spill lights.** They are capped at 16 nearest the camera (renderer limit) and are point lights, not a proper light list per building.
