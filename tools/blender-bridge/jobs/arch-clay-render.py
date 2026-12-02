"""Blender 5.3 background job: render architectural massing in clay + per-camera mask lint.

Outputs in `dest`:
- `<camera>.png` (1600x900 clay beauty renders with terrain, broken cliff rocks, road strip,
  all castle masses, and 1.8 m scale figures at main gate and keep top);
- `<camera>_mask.png` (1600x900 unlit flat-ID semantic masks: terrain/rock/road=black, castle
  elements encoded in RGB by tier, category, and element index);
- `mask_lint.json` (pixel-derived silhouette & vertical-drama metrics computed directly from
  the rendered Blender masks, rather than from projected plan boxes).
"""
import bpy
import gpu
import json
import math
import os
import sys
from pathlib import Path
from mathutils import Vector
from bpy_extras.object_utils import world_to_camera_view

source, dest = map(Path, sys.argv[sys.argv.index("--") + 1 :])
dest.mkdir(parents=True, exist_ok=True)
data = json.loads(source.read_text())
if bpy.app.version[:3] != (5, 3, 0):
    raise RuntimeError(f"expected Blender 5.3.0, got {bpy.app.version_string}")

bpy.ops.wm.read_factory_settings(use_empty=True)
gpu.init()
print("GPU:", gpu.platform.backend_type_get(), gpu.platform.device_type_get(), gpu.platform.renderer_get(), flush=True)

scene = bpy.context.scene
scene.render.engine = "BLENDER_EEVEE"
scene.render.resolution_x = 1600
scene.render.resolution_y = 900
scene.render.resolution_percentage = 100
scene.render.image_settings.file_format = "PNG"
scene.render.image_settings.color_mode = "RGB"
scene.render.film_transparent = False
scene.view_settings.view_transform = "AgX"

world = bpy.data.worlds.new("neutral sky")
world.use_nodes = True
bg_node = world.node_tree.nodes["Background"]
bg_node.inputs[0].default_value = (0.14, 0.14, 0.14, 1.0)
bg_node.inputs[1].default_value = 0.65
scene.world = world


def make_clay(name, rgb, rough=0.86):
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    bsdf = mat.node_tree.nodes["Principled BSDF"]
    bsdf.inputs["Base Color"].default_value = (*rgb, 1.0)
    bsdf.inputs["Roughness"].default_value = rough
    return mat


def make_emission(name, rgb):
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    nt = mat.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    em = nt.nodes.new("ShaderNodeEmission")
    em.inputs["Color"].default_value = (*rgb, 1.0)
    em.inputs["Strength"].default_value = 1.0
    nt.links.new(em.outputs["Emission"], out.inputs["Surface"])
    return mat


mat_terrain = make_clay("ClayTerrain", (0.43, 0.43, 0.42), 0.90)
mat_rock = make_clay("ClayRock", (0.35, 0.35, 0.36), 0.92)
mat_road = make_clay("ClayRoad", (0.20, 0.19, 0.18), 0.95)
mat_castle = make_clay("ClayCastle", (0.52, 0.51, 0.49), 0.85)
mat_keep = make_clay("ClayKeep", (0.58, 0.57, 0.54), 0.84)
mat_figure = make_clay("ClayFigure", (0.94, 0.22, 0.14), 0.65)
mat_black_mask = make_emission("MaskBlack", (0.0, 0.0, 0.0))


def coords(v):
    return (v[0], -v[2], v[1])


def make_mesh(name, vertices, faces, mat, smooth=False):
    geom = bpy.data.meshes.new(name)
    geom.from_pydata(vertices, [], faces)
    geom.update()
    obj = bpy.data.objects.new(name, geom)
    scene.collection.objects.link(obj)
    geom.materials.append(mat)
    if smooth:
        for p in geom.polygons:
            p.use_smooth = True
    return obj


def add_scale_figure(fig):
    """Build an exact 1.80 m tall human silhouette figure at `fig['at_m']`."""
    h = float(fig.get("height_m", 1.8))
    x, y, z = fig["at_m"]
    fx, fz = fig.get("facing_xz", [0.0, 1.0])
    yaw = math.atan2(-fz, fx)
    bx, by, bz = coords([x, y, z])
    parts = [
        # legs (0.0 -> 0.88 m)
        ("leg_l", (-0.11, 0.0, 0.44), (0.14, 0.16, 0.88)),
        ("leg_r", (0.11, 0.0, 0.44), (0.14, 0.16, 0.88)),
        # torso (0.88 -> 1.50 m)
        ("torso", (0.0, 0.0, 1.19), (0.44, 0.24, 0.62)),
        # head (1.50 -> 1.80 m)
        ("head", (0.0, 0.0, 1.65), (0.22, 0.24, 0.30)),
    ]
    scale = h / 1.8
    objs = []
    for pname, (ox, oy, oz), (sx, sy, sz) in parts:
        bpy.ops.mesh.primitive_cube_add(size=1.0, location=(0.0, 0.0, 0.0))
        o = bpy.context.active_object
        o.name = f'{fig["id"]}_{pname}'
        o.scale = (sx * scale, sy * scale, sz * scale)
        cy = math.cos(yaw)
        syw = math.sin(yaw)
        wx = bx + (ox * cy - oy * syw) * scale
        wy = by + (ox * syw + oy * cy) * scale
        wz = bz + oz * scale
        o.location = (wx, wy, wz)
        o.rotation_euler = (0.0, 0.0, yaw)
        o.data.materials.append(mat_figure)
        objs.append(o)
    return objs


# 1. Sampled crag terrain
axis = data["axis"]
n = len(axis)
assert len(data["heights"]) == n * n
terrain_verts = [(x, -z, data["heights"][j * n + i]) for j, z in enumerate(axis) for i, x in enumerate(axis)]
quads = [(j * n + i, (j + 1) * n + i, (j + 1) * n + i + 1, j * n + i + 1) for j in range(n - 1) for i in range(n - 1)]
bg_objs = [make_mesh("sampled_terrain", terrain_verts, quads, mat_terrain, smooth=False)]

# 2. Broken cliff rock outcrops
for rk in data.get("rocks", []):
    bg_objs.append(make_mesh(rk["id"], [coords(v) for v in rk["vertices"]], rk["triangles"], mat_rock, smooth=False))

# 3. Road strips
for rd in data.get("road_strips", []):
    bg_objs.append(make_mesh(rd["id"], [coords(v) for v in rd["vertices"]], rd["triangles"], mat_road, smooth=False))

# 4. Castle masses (track beauty & semantic mask materials per object)
KIND_CODE = {
    "front_wall": 1,
    "curtain": 2,
    "tower": 3,
    "gate": 4,
    "building": 5,
    "keep": 6,
    "palisade": 7,
}
castle_entries = []
for idx, obj in enumerate(data["objects"]):
    tier = int(obj.get("tier", 0))
    cat = str(obj.get("category", "curtain"))
    is_front = bool(obj.get("is_front_wall", cat == "front_wall"))
    kcode = 1 if is_front else KIND_CODE.get(cat, 2)
    bmat = mat_keep if cat == "keep" else mat_castle
    # Exact 8-bit integer channels encoded as sRGB -> linear for Standard view transform.
    r_u8 = min(250, (tier + 1) * 50)
    g_u8 = min(240, kcode * 30)
    b_u8 = (idx % 245) + 5
    def s2l(c):
        x = c / 255.0
        return x / 12.92 if x <= 0.04045 else ((x + 0.055) / 1.055) ** 2.4
    mmat = make_emission(f"Mask_{idx}", (s2l(r_u8), s2l(g_u8), s2l(b_u8)))
    bo = make_mesh(obj["id"], [coords(v) for v in obj["vertices"]], obj["triangles"], bmat, smooth=False)
    castle_entries.append({
        "obj": bo,
        "id": obj["id"],
        "tier": tier,
        "category": cat,
        "is_front_wall": is_front,
        "beauty_mat": bmat,
        "mask_mat": mmat,
        "rgb": (r_u8, g_u8, b_u8),
    })

# 5. Two 1.8 m scale figures (main gate + keep top)
fig_objs = []
for fig in data.get("scale_figures", []):
    fig_objs.extend(add_scale_figure(fig))

# 6. Lighting
light = bpy.data.lights.new("plan concept sun", "SUN")
light.energy = 2.6
light.angle = math.radians(4)
sun = bpy.data.objects.new(light.name, light)
scene.collection.objects.link(sun)
sun.rotation_euler = (-Vector(coords(data["sun_toward"]))).to_track_quat("-Z", "Y").to_euler()

fill_data = bpy.data.lights.new("neutral fill", "SUN")
fill_data.energy = 0.45
fill_data.angle = math.radians(30)
fill = bpy.data.objects.new(fill_data.name, fill_data)
scene.collection.objects.link(fill)
fill.rotation_euler = Vector((0.4, -0.6, -1.0)).to_track_quat("-Z", "Y").to_euler()

# 7. Camera + stamp
camdata = bpy.data.cameras.new("showcase")
camdata.sensor_fit = "VERTICAL"
camdata.sensor_height = 24
camdata.clip_start = 0.1
camdata.clip_end = 5000
cam = bpy.data.objects.new("showcase", camdata)
scene.collection.objects.link(cam)
scene.camera = cam

scene.render.use_stamp = True
scene.render.use_stamp_note = True
scene.render.use_stamp_date = False
scene.render.use_stamp_time = False
scene.render.use_stamp_render_time = False
scene.render.use_stamp_frame = False
scene.render.use_stamp_scene = False
scene.render.use_stamp_camera = False
scene.render.use_stamp_lens = False
scene.render.use_stamp_filename = False
scene.render.use_stamp_marker = False
scene.render.stamp_font_size = 20
scene.render.stamp_background = (0.04, 0.04, 0.04, 0.8)

commit = os.environ.get("AGF_BUILD_COMMIT", "local")[:8]
host_label = os.environ.get("LPC_HOST_LABEL", "amax GPU1")

# Pass 1: Clay beauty renders
cam_proj_info = {}
site_metrics = data.get("site_metrics", {})
front_foot_pt = site_metrics.get("front_wall_foot_m")
rock_summit_pt = site_metrics.get("rock_summit_m")

for c in data["cameras"]:
    cam.location = coords(c["eye"])
    cam.rotation_euler = (Vector(coords(c["target"])) - cam.location).to_track_quat("-Z", "Y").to_euler()
    camdata.lens = camdata.sensor_height / (2.0 * math.tan(c["fov_y_rad"] / 2.0))
    bpy.context.view_layer.update()
    proj = {}
    if front_foot_pt and rock_summit_pt:
        pf = world_to_camera_view(scene, cam, Vector(coords(front_foot_pt)))
        ps = world_to_camera_view(scene, cam, Vector(coords(rock_summit_pt)))
        proj["front_foot_uv"] = [round(pf.x, 5), round(pf.y, 5)]
        proj["rock_summit_uv"] = [round(ps.x, 5), round(ps.y, 5)]
    cam_proj_info[c["name"]] = proj
    scene.render.stamp_note_text = f'{c["name"]} | {commit} | Blender 5.3 clay | host={host_label}'
    scene.render.filepath = str((dest / (c["name"] + ".png")).resolve())
    print("Rendering clay", c["name"], flush=True)
    bpy.ops.render.render(write_still=True)

# Pass 2: Unlit exact per-camera semantic mask renders (front wall vs rest, with real terrain occlusion)
scene.render.use_stamp = False
scene.view_settings.view_transform = "Standard"
scene.view_settings.look = "None"
scene.view_settings.exposure = 0.0
scene.render.filter_size = 0.01
if hasattr(scene.eevee, "taa_render_samples"):
    scene.eevee.taa_render_samples = 1
if hasattr(scene.eevee, "use_taa_reprojection"):
    scene.eevee.use_taa_reprojection = False
bg_node.inputs[0].default_value = (0.0, 0.0, 0.0, 1.0)
bg_node.inputs[1].default_value = 0.0
for bo in bg_objs + fig_objs:
    bo.data.materials[0] = mat_black_mask
for entry in castle_entries:
    entry["obj"].data.materials[0] = entry["mask_mat"]

# Build lookup from quantized (r_tier, g_kind, b_elem) -> entry metadata
by_elem = {e["rgb"][2]: e for e in castle_entries}
tier_names = {0: "tier0:outer", 1: "tier1:middle", 2: "tier2:inner", 3: "tier3:keep"}

import numpy as np

mask_cameras = []
for c in data["cameras"]:
    cam.location = coords(c["eye"])
    cam.rotation_euler = (Vector(coords(c["target"])) - cam.location).to_track_quat("-Z", "Y").to_euler()
    camdata.lens = camdata.sensor_height / (2.0 * math.tan(c["fov_y_rad"] / 2.0))
    bpy.context.view_layer.update()
    mask_path = (dest / (c["name"] + "_mask.png")).resolve()
    scene.render.filepath = str(mask_path)
    print("Rendering mask", c["name"], flush=True)
    bpy.ops.render.render(write_still=True)

    # Read rendered mask directly via Blender image API (no extra deps needed)
    img = bpy.data.images.load(str(mask_path))
    w, h = img.size
    arr = np.array(img.pixels[:], dtype=np.float32).reshape((h, w, 4))
    bpy.data.images.remove(img)
    # Flip vertically so row 0 is top of image (standard image coordinates)
    arr = arr[::-1, :, :3]
    u8 = np.clip(np.rint(arr * 255.0), 0, 255).astype(np.uint8)
    r_ch = u8[:, :, 0]
    g_ch = u8[:, :, 1]
    b_ch = u8[:, :, 2]

    # Snap quantized channels (tolerant to +/- 8 rounding, reject anti-aliased edge blends)
    r_bin = np.rint(r_ch.astype(np.float32) / 50.0).astype(np.int32)
    g_bin = np.rint(g_ch.astype(np.float32) / 30.0).astype(np.int32)
    valid = (r_bin >= 1) & (r_bin <= 4) & (np.abs(r_ch.astype(np.int32) - r_bin * 50) <= 6) & (g_bin >= 1) & (g_bin <= 7) & (np.abs(g_ch.astype(np.int32) - g_bin * 30) <= 6)
    tier_map = r_bin - 1  # 0..3

    ys, xs = np.nonzero(valid)
    total_px = int(ys.size)
    if total_px < 100:
        mask_cameras.append({"camera": c["name"], "castle_pixels": total_px, "visible_tiers": 0})
        continue

    x_min, x_max = int(xs.min()), int(xs.max())
    y_min, y_max = int(ys.min()), int(ys.max())
    castle_w = float(x_max - x_min + 1)
    castle_h = float(y_max - y_min + 1)

    # Visible tiers (>= 0.8% of rendered castle pixels)
    min_tier_px = max(200, int(total_px * 0.008))
    tier_shares = {}
    visible_tiers = 0
    for t in range(4):
        cnt = int(np.count_nonzero(valid & (tier_map == t)))
        if cnt > 0:
            tier_shares[tier_names[t]] = round(cnt / total_px, 4)
        if cnt >= min_tier_px:
            visible_tiers += 1

    # Front wall (g_bin == 1: outer-curtain wall spans) height share across columns where front wall is visible
    front_mask = valid & (g_bin == 1)
    front_shares = []
    col_tops = []
    behind_above_cols = 0
    front_cols = 0
    for px in range(x_min, x_max + 1):
        col_v = np.nonzero(valid[:, px])[0]
        if col_v.size == 0:
            continue
        ctop = int(col_v[0])
        col_tops.append(ctop)
        col_f = np.nonzero(front_mask[:, px])[0]
        if col_f.size > 0:
            front_cols += 1
            ftop = int(col_f[0])
            front_shares.append(max(0.0, min(1.0, (y_max - ftop) / castle_h)))
            col_beh = np.nonzero(valid[:, px] & (tier_map >= 1))[0]
            if col_beh.size > 0 and int(col_beh[0]) < ftop:
                behind_above_cols += 1
    front_shares.sort()
    front_wall_height_share = front_shares[len(front_shares) // 2] if front_shares else 0.0
    front_wall_height_p75 = front_shares[(len(front_shares) * 3) // 4] if front_shares else 0.0
    behind_above_front_share = (behind_above_cols / front_cols) if front_cols > 0 else 1.0

    # Skyline variation (flat run & normalized std)
    sky = np.array(col_tops, dtype=np.float64)
    flat_tol = max(2.0, 0.02 * castle_h)
    longest_flat = 0
    n_sky = len(sky)
    for i in range(n_sky):
        lo = hi = sky[i]
        j = i
        while j < n_sky:
            if sky[j] < lo:
                lo = sky[j]
            if sky[j] > hi:
                hi = sky[j]
            if hi - lo > flat_tol:
                break
            j += 1
        if j - i > longest_flat:
            longest_flat = j - i
    max_flat_skyline_share = longest_flat / max(1.0, castle_w)
    norm_sky = np.clip((y_max - sky) / castle_h, 0.0, 1.0)
    skyline_height_std = float(np.std(norm_sky))

    # Max single wall screen area share (g_bin in {1, 2})
    wall_mask = valid & ((g_bin == 1) | (g_bin == 2))
    wall_bs = b_ch[wall_mask]
    max_wall_share = 0.0
    max_wall_id = ""
    if wall_bs.size > 0:
        vals, counts = np.unique(wall_bs, return_counts=True)
        k_best = int(np.argmax(counts))
        max_wall_share = float(counts[k_best]) / total_px
        einfo = by_elem.get(int(vals[k_best]))
        max_wall_id = einfo["id"] if einfo else f"elem_{vals[k_best]}"

    # Keep dominance & off-centre
    keep_mask = valid & (tier_map == 3)
    ky, kx = np.nonzero(keep_mask)
    if ky.size > 0:
        k_idx = int(np.argmin(ky))
        keep_top_y = int(ky[k_idx])
        keep_top_x = int(kx[k_idx])
        keep_is_highest = keep_top_y <= y_min + max(3.0, 0.03 * castle_h)
        keep_x_frac = round((keep_top_x - x_min) / max(1.0, castle_w), 4)
    else:
        keep_is_highest = False
        keep_x_frac = None

    # Rock vertical drama ratio: (y_px(front_wall_foot) - y_px(rock_summit)) / castle_width_px
    rock_drama = None
    pinfo = cam_proj_info.get(c["name"], {})
    if "front_foot_uv" in pinfo and "rock_summit_uv" in pinfo:
        dy_px = (pinfo["rock_summit_uv"][1] - pinfo["front_foot_uv"][1]) * h
        rock_drama = round(dy_px / max(1.0, castle_w), 4)

    mask_cameras.append({
        "camera": c["name"],
        "castle_pixels": total_px,
        "castle_bbox_px": [x_min, y_min, x_max, y_max],
        "visible_tiers": visible_tiers,
        "tier_pixel_shares": tier_shares,
        "front_wall_height_share": round(front_wall_height_share, 4),
        "front_wall_height_p75": round(front_wall_height_p75, 4),
        "behind_above_front_share": round(behind_above_front_share, 4),
        "max_flat_skyline_share": round(max_flat_skyline_share, 4),
        "skyline_height_std": round(skyline_height_std, 4),
        "max_single_wall_area_share": round(max_wall_share, 4),
        "max_single_wall_id": max_wall_id,
        "keep_is_highest": bool(keep_is_highest),
        "keep_x_frac": keep_x_frac,
        "rock_summit_over_width": rock_drama,
    })

mask_report = {
    "kind": "rendered_mask_lint",
    "source": "Blender 5.3 EEVEE per-camera semantic mask render (front wall vs rest, with terrain occlusion)",
    "commit": commit,
    "site_metrics": site_metrics,
    "cameras": mask_cameras,
}
(dest / "mask_lint.json").write_text(json.dumps(mask_report, indent=2) + "\n")
print("Wrote", dest / "mask_lint.json", flush=True)
