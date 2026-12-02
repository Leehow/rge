"""Compose four 1600x900 Blender clay frames with rendered-mass mask lint & site crag checks."""
import argparse
import json
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("images", type=Path)
p.add_argument("lint", type=Path)
p.add_argument("output", type=Path)
p.add_argument("--commit", required=True)
p.add_argument("--mask-lint", type=Path, default=None)
p.add_argument("--title", default="CASTLE V6 CRAG  /  FOUR-VIEW MASSING REVIEW")
a = p.parse_args()

names = ("concept_castle", "road_approach", "aerial_three_quarter", "dragon_orbit")
lint = json.loads(a.lint.read_text())
mask_path = a.mask_lint or (a.images / "mask_lint.json")
mask_lint = json.loads(mask_path.read_text()) if mask_path.is_file() else None
if mask_lint and mask_lint.get("cameras"):
    metrics = {r["camera"]: r for r in mask_lint["cameras"]}
    table_header = "Rendered-mass mask lint  /  Blender 5.3 EEVEE per-camera semantic mask (front wall vs rest, with terrain occlusion)"
else:
    metrics = {r["camera"]: r for r in lint["silhouette"]["cameras"]}
    table_header = "Rust arch lint  /  projected plan silhouette (no mask_lint.json found)"
assert all(name in metrics for name in names), (list(metrics.keys()), names)

a.output.mkdir(parents=True, exist_ok=True)
W, H, PAD, TITLE, TABLE = 1200, 675, 24, 96, 330
sheet = Image.new("RGB", (W * 2 + PAD * 3, TITLE + (H + PAD) * 2 + TABLE + PAD), (28, 30, 33))
d = ImageDraw.Draw(sheet)


def write(pos, text, size=24, color=(230, 231, 232)):
    d.text(pos, text, fill=color, font=ImageFont.load_default(size=size))


write((PAD, 12), a.title, 32)
write(
    (PAD, 54),
    f"Blender 5.3 clay   |   host=amax GPU1   |   source={a.commit}   |   1.8 m figures at main gate & keep top   |   road strip + cliff outcrops",
    21,
    (190, 200, 210),
)

for i, name in enumerate(names):
    im = Image.open(a.images / f"{name}.png").convert("RGB")
    assert im.size == (1600, 900), (name, im.size)
    r, c = divmod(i, 2)
    sheet.paste(im.resize((W, H), Image.Resampling.LANCZOS), (PAD + c * (W + PAD), TITLE + r * (H + PAD)))

y = TITLE + 2 * (H + PAD)
write((PAD, y), table_header, 24, (240, 242, 246))
cols = (PAD, 430, 640, 880, 1140, 1410, 1710, 2040)
headers = (
    "Camera",
    "Tiers",
    "Front wall H",
    "Flat skyline",
    "Skyline std",
    "Max wall area",
    "Rock H / width",
    "Keep peak / X",
)
for x, t in zip(cols, headers):
    write((x, y + 38), t, 22, (170, 183, 194))

for i, name in enumerate(names):
    r = metrics[name]
    rock_str = f'{100 * r["rock_summit_over_width"]:.1f}%' if r.get("rock_summit_over_width") is not None else "n/a"
    kx = r.get("keep_x_frac")
    keep_str = f'{"TOP" if r.get("keep_is_highest") else "LOW"} ({kx:.2f})' if kx is not None else "n/a"
    values = (
        name,
        str(r["visible_tiers"]),
        f'{100 * r["front_wall_height_share"]:.1f}%',
        f'{100 * r["max_flat_skyline_share"]:.1f}%',
        f'{r.get("skyline_height_std", 0.0):.3f}',
        f'{100 * r["max_single_wall_area_share"]:.1f}%',
        rock_str,
        keep_str,
    )
    for x, t in zip(cols, values):
        write((x, y + 74 + i * 36), t, 23)

# Site crag & road lint summary footer
checks_by_rule = {c["rule"]: c for c in lint.get("checks", [])}
site_lines = []
for rule in ("site_summit_height_above_valley", "site_max_straight_terrace_edge", "site_no_bevel_without_wall_or_rock", "reachable_from_road", "tower_variety", "heroes_fit"):
    c = checks_by_rule.get(rule)
    if c:
        site_lines.append(f'{rule}: {c["status"].upper()} ({c["detail"]})')
y_foot = y + 228
write((PAD, y_foot), "Site & structure lints:", 22, (170, 183, 194))
for idx, line in enumerate(site_lines[:4]):
    col_x = PAD if idx % 2 == 0 else 1240
    row_y = y_foot + 30 + (idx // 2) * 30
    color = (165, 225, 175) if ": PASS " in line else (245, 165, 145)
    write((col_x, row_y), line[:92], 19, color)

sheet.save(a.output / "sheet.png")
(a.output / "lint.json").write_text(json.dumps(lint, indent=2) + "\n")
if mask_lint:
    (a.output / "mask_lint.json").write_text(json.dumps(mask_lint, indent=2) + "\n")
print("Wrote", a.output / "sheet.png")
