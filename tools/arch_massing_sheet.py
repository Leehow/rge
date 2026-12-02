#!/usr/bin/env python3
"""Helper for untextured massing world assembly and 4-camera silhouette evidence sheets.

Two modes:
1. --merge-world: combine a base world JSON, `agf arch site` relief stamps, and `agf arch massing`
   props into a ready-to-render world JSON (preserving `skip_parts` on any legacy compound).
2. --sheet: stitch the 4 rendered showcase frames (`concept_castle`, `road_approach`,
   `aerial_three_quarter`, `dragon_orbit`) into a 2x2 evidence sheet annotated with each camera's
   `agf arch lint` silhouette numbers and commit stamp.
"""
import argparse
import json
import os
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont


DEFAULT_CAMERAS = [
    "concept_castle",
    "road_approach",
    "aerial_three_quarter",
    "dragon_orbit",
]


def merge_world(
    base_path: Path,
    site_path: Path,
    massing_props_path: Path,
    out_path: Path,
    massing_mode: bool = True,
) -> None:
    world = json.loads(base_path.read_text())
    site = json.loads(site_path.read_text())
    massing = json.loads(massing_props_path.read_text())

    relief = list(world.get("relief", []))
    new_stamps = site.get("relief", [])
    new_ids = {r.get("id") for r in new_stamps if r.get("id")}
    relief = [r for r in relief if r.get("id") not in new_ids]
    relief.extend(new_stamps)
    world["relief"] = relief

    plan_prefix = f"{massing.get('plan', 'arch')}."
    props = [p for p in world.get("props", []) if not str(p.get("id", "")).startswith(plan_prefix)]
    props.extend(massing.get("props", []))
    world["props"] = props

    if massing_mode:
        render = dict(world.get("render") or {})
        render["massing"] = {"enabled": True}
        world["render"] = render

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(world, indent=2) + "\n")
    print(
        f"Wrote {out_path}: {len(world['relief'])} relief stamps "
        f"(+{len(new_stamps)} site), {len(world['props'])} props (+{len(massing.get('props', []))} massing), "
        f"massing_mode={massing_mode}"
    )


def find_frame(render_dir: Path, cam: str) -> Path:
    for ext in ("png", "jpg", "jpeg"):
        for cand in (
            render_dir / f"{cam}.{ext}",
            render_dir / "frames" / f"{cam}.{ext}",
            render_dir / f"{cam}_color.{ext}",
        ):
            if cand.is_file():
                return cand
    raise FileNotFoundError(f"Could not find rendered frame for camera `{cam}` in {render_dir}")


def build_sheet(render_dir: Path, lint_path: Path, out_path: Path, cameras: list[str], tile_w: int, commit: str) -> None:
    lint = json.loads(lint_path.read_text()) if lint_path and lint_path.is_file() else {}
    sil_by_cam = {
        m["camera"]: m
        for m in lint.get("silhouette", {}).get("cameras", [])
    }

    tiles = []
    for cam in cameras:
        im = Image.open(find_frame(render_dir, cam)).convert("RGB")
        tile_h = round(tile_w * im.height / im.width)
        tiles.append((cam, im.resize((tile_w, tile_h), Image.Resampling.LANCZOS)))

    tile_h = tiles[0][1].height
    header_h = 56
    bar_h = 44
    pad = 12
    cols = 2
    rows = (len(tiles) + 1) // 2
    sheet_w = cols * tile_w + (cols + 1) * pad
    sheet_h = header_h + rows * (tile_h + bar_h + pad) + pad

    sheet = Image.new("RGB", (sheet_w, sheet_h), (20, 22, 27))
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.load_default()

    overall = "PASS" if lint.get("pass") else ("FAIL" if "pass" in lint else "NO-LINT")
    plan_id = lint.get("plan", "arch")
    n_pass = sum(1 for c in lint.get("checks", []) if c.get("status") == "pass")
    n_fail = sum(1 for c in lint.get("checks", []) if c.get("status") == "fail")
    n_not_run = sum(1 for c in lint.get("checks", []) if c.get("status") == "not_run")
    mode = lint.get("mode", "massing")
    title = (
        f"Untextured Massing Evidence Sheet | plan={plan_id} | mode={mode} | lint={overall} "
        f"({n_pass} pass, {n_fail} fail, {n_not_run} not_run)"
    )
    if commit:
        title += f" | commit={commit}"
    draw.text((pad, 14), title, fill=(240, 242, 246), font=font)
    draw.text(
        (pad, 34),
        "Criteria: >=4 visible tiers | front curtain <=35% height | behind median >=50% | flat skyline <=15% | skyline std >=0.08 | single wall <=50% area | keep highest & off-centre",
        fill=(170, 180, 195),
        font=font,
    )

    for idx, (cam, im) in enumerate(tiles):
        r, c = divmod(idx, cols)
        x0 = pad + c * (tile_w + pad)
        y0 = header_h + r * (tile_h + bar_h + pad)
        sheet.paste(im, (x0, y0))
        m = sil_by_cam.get(cam)
        if m:
            line1 = (
                f"{cam} | tiers={m['visible_tiers']} | front={m['front_wall_height_share']*100:.1f}% "
                f"| behind_med={m['behind_visible_median']*100:.1f}% | flat={m['max_flat_skyline_share']*100:.1f}% "
                f"| std={m['skyline_height_std']:.3f}"
            )
            line2 = (
                f"max_wall={m['max_single_wall_area_share']*100:.1f}% ({m['max_single_wall_id']}) "
                f"| keep_highest={m['keep_is_highest']} | keep_x={m.get('keep_x_frac')} "
                f"| tier_shares={m.get('tier_pixel_shares')}"
            )
        else:
            line1 = f"{cam} (no silhouette metrics in lint JSON)"
            line2 = ""
        draw.text((x0 + 4, y0 + tile_h + 6), line1, fill=(235, 240, 245), font=font)
        if line2:
            draw.text((x0 + 4, y0 + tile_h + 24), line2, fill=(175, 185, 200), font=font)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(out_path)
    print(f"Wrote {out_path} ({sheet_w}x{sheet_h})")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--merge-world", type=Path, help="Base world JSON to merge site stamps & massing props into")
    ap.add_argument("--site", type=Path, help="Output JSON from `agf arch site`")
    ap.add_argument("--massing-props", type=Path, help="props.json from `agf arch massing`")
    ap.add_argument("--sheet", type=Path, help="Directory of rendered showcase camera PNGs")
    ap.add_argument("--lint", type=Path, help="Output JSON from `agf arch lint`")
    ap.add_argument("--cameras", default=",".join(DEFAULT_CAMERAS), help="Comma-separated camera names")
    ap.add_argument("--tile-width", type=int, default=960, help="Tile width in pixels for --sheet")
    ap.add_argument("--commit", default="", help="Git commit hash stamp for --sheet header")
    ap.add_argument("--no-massing-mode", action="store_true", help="Do not set render.massing.enabled=true in --merge-world")
    ap.add_argument("--out", type=Path, required=True, help="Output path")
    args = ap.parse_args()

    if args.merge_world:
        if not args.site or not args.massing_props:
            ap.error("--merge-world requires --site and --massing-props")
        merge_world(args.merge_world, args.site, args.massing_props, args.out, massing_mode=not args.no_massing_mode)
    elif args.sheet:
        cams = [c.strip() for c in args.cameras.split(",") if c.strip()]
        build_sheet(args.sheet, args.lint, args.out, cams, args.tile_width, args.commit)
    else:
        ap.error("Specify either --merge-world or --sheet")


if __name__ == "__main__":
    main()
