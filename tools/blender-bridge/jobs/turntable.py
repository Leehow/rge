# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 the AGF/RGE authors.
#
# Blender job `turntable` (docs/12 §9.7): one asset under neutral studio light, N views around
# it plus optional top/front views, packed into one QA sheet for agents to judge by eye.
#
#   blender -b --factory-startup --python turntable.py -- --spec in/job.json --out out/
# in/job.json: inputs {"asset.glb": ...} (glTF/GLB, or .fbx/.obj by extension), params
# {views: 8, elevation_deg: 20, extra: ["top", "front"], tile: [512, 512], columns: 4,
#  samples: 64, ground: true, background: 0.18, device: "GPU"}.
# Writes out/sheet.png, out/views/<n>.png and out/report.json (size in metres, triangles,
# materials, textures; which views went where on the sheet). Neutral light = uniform grey sky
# plus one soft key, so colours read as albedo, not as a look.
import argparse
import json
import math
import os
import sys
import time

import bpy
import numpy as np
from mathutils import Vector

T0 = time.time()


def args():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    p = argparse.ArgumentParser()
    p.add_argument("--spec", required=True)
    p.add_argument("--out", required=True)
    return p.parse_args(argv)


def setup_device(want):
    sc = bpy.context.scene
    if want == "GPU":
        prefs = bpy.context.preferences.addons["cycles"].preferences
        for kind in ("OPTIX", "CUDA"):
            try:
                prefs.compute_device_type = kind
                prefs.get_devices()
            except Exception:  # noqa: BLE001
                continue
            if any(d.type == kind for d in prefs.devices):
                for d in prefs.devices:
                    d.use = d.type == kind
                sc.cycles.device = "GPU"
                return kind
    sc.cycles.device = "CPU"
    return "CPU"


def import_asset(path):
    ext = os.path.splitext(path)[1].lower()
    if ext in (".glb", ".gltf"):
        bpy.ops.import_scene.gltf(filepath=path)
    elif ext == ".fbx":
        bpy.ops.import_scene.fbx(filepath=path)
    elif ext == ".obj":
        if hasattr(bpy.ops.wm, "obj_import"):
            bpy.ops.wm.obj_import(filepath=path)
        else:
            bpy.ops.import_scene.obj(filepath=path)
    else:
        raise RuntimeError("unsupported asset type %s" % ext)


def read_png(path):
    import OpenImageIO as oiio
    inp = oiio.ImageInput.open(path)
    spec = inp.spec()
    px = np.asarray(inp.read_image(0, 0, 0, 3, oiio.UINT8), dtype=np.uint8).reshape(spec.height, spec.width, 3)
    inp.close()
    return px


def write_png(path, img):
    import OpenImageIO as oiio
    h, w, c = img.shape
    o = oiio.ImageOutput.create(path)
    o.open(path, oiio.ImageSpec(w, h, c, oiio.UINT8))
    o.write_image(np.ascontiguousarray(img))
    o.close()


def main():
    a = args()
    spec = json.load(open(a.spec))
    base = os.path.dirname(os.path.abspath(a.spec))
    out = os.path.abspath(a.out)
    os.makedirs(os.path.join(out, "views"), exist_ok=True)
    P = spec.get("params", {})
    name, rel = next(iter(spec["inputs"].items()))
    src = os.path.join(base, rel)

    bpy.ops.wm.read_factory_settings(use_empty=True)
    sc = bpy.context.scene
    sc.render.engine = "CYCLES"
    backend = setup_device(P.get("device", "GPU"))
    sc.cycles.samples = int(P.get("samples", 64))
    sc.cycles.use_denoising = True
    sc.view_settings.view_transform = "AgX" if "AgX" in [i.identifier for i in sc.view_settings.bl_rna.properties["view_transform"].enum_items] else "Filmic"
    import_asset(src)
    meshes = [o for o in sc.objects if o.type == "MESH"]
    if not meshes:
        raise RuntimeError("no mesh in %s" % name)
    deps = bpy.context.evaluated_depsgraph_get()
    pts, tris = [], 0
    for o in meshes:
        pts += [o.matrix_world @ Vector(c) for c in o.bound_box]
        ev = o.evaluated_get(deps)
        m = ev.to_mesh()
        m.calc_loop_triangles()
        tris += len(m.loop_triangles)
        ev.to_mesh_clear()
    lo = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    hi = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    centre, size = (lo + hi) / 2, hi - lo
    radius = max(size.length / 2, 1e-3)
    mats = {s.material.name for o in meshes for s in o.material_slots if s.material}
    images = [i for i in bpy.data.images if i.size[0] > 0]

    # Neutral studio: uniform grey environment, one soft key from the front-left above.
    w = bpy.data.worlds.new("studio")
    sc.world = w
    w.use_nodes = True
    bgn = w.node_tree.nodes["Background"]
    bgn.inputs["Color"].default_value = (0.8, 0.8, 0.8, 1.0)
    bgn.inputs["Strength"].default_value = 0.6
    ld = bpy.data.lights.new("key", "SUN")
    ld.energy = 3.0
    ld.angle = math.radians(8)
    key = bpy.data.objects.new("key", ld)
    sc.collection.objects.link(key)
    key.rotation_euler = (math.radians(45), 0, math.radians(-35))
    if P.get("ground", True):
        bpy.ops.mesh.primitive_circle_add(vertices=64, radius=radius * 6, fill_type="NGON", location=(centre.x, centre.y, lo.z))
        g = bpy.context.active_object
        gm = bpy.data.materials.new("ground")
        gm.use_nodes = True
        b = gm.node_tree.nodes.get("Principled BSDF")
        v = float(P.get("background", 0.18))
        b.inputs["Base Color"].default_value = (v, v, v, 1)
        b.inputs["Roughness"].default_value = 0.9
        g.data.materials.append(gm)

    cd = bpy.data.cameras.new("cam")
    cd.angle = math.radians(30)
    cd.clip_start, cd.clip_end = radius * 0.01, radius * 100
    cam = bpy.data.objects.new("cam", cd)
    sc.collection.objects.link(cam)
    sc.camera = cam
    tw, th = P.get("tile", [512, 512])
    sc.render.resolution_x, sc.render.resolution_y = tw, th
    sc.render.image_settings.file_format = "PNG"
    dist = radius / math.sin(math.radians(15)) * 1.1
    n = int(P.get("views", 8))
    elev = math.radians(float(P.get("elevation_deg", 20)))
    views = []
    for i in range(n):
        az = 2 * math.pi * i / n
        views.append(("az%03d" % round(math.degrees(az)), Vector((math.sin(az) * math.cos(elev), -math.cos(az) * math.cos(elev), math.sin(elev)))))
    for e in P.get("extra", ["top", "front"]):
        if e == "top":
            views.append(("top", Vector((0, -1e-3, 1))))
        elif e == "front":
            views.append(("front", Vector((0, -1, 0))))
    tiles = []
    t = time.time()
    for label, d in views:
        eye = centre + d.normalized() * dist
        cam.location = eye
        cam.rotation_mode = "QUATERNION"
        cam.rotation_quaternion = (centre - eye).to_track_quat("-Z", "Y")
        path = os.path.join(out, "views", label + ".png")
        sc.render.filepath = path
        bpy.ops.render.render(write_still=True)
        tiles.append((label, path))
    render_s = time.time() - t
    cols = int(P.get("columns", 4))
    rows = (len(tiles) + cols - 1) // cols
    sheet = np.full((rows * th, cols * tw, 3), 255, dtype=np.uint8)
    layout = []
    for k, (label, path) in enumerate(tiles):
        r, c = divmod(k, cols)
        sheet[r * th:(r + 1) * th, c * tw:(c + 1) * tw] = read_png(path)[:th, :tw]
        layout.append({"view": label, "row": r, "column": c})
    write_png(os.path.join(out, "sheet.png"), sheet)
    report = {
        "ok": True,
        "job": "turntable",
        "blender": bpy.app.version_string,
        "asset": name,
        "device": backend,
        "size_m": [size.x, size.z, size.y],
        "size_axes": "x, up, depth (Blender Z up shown as up)",
        "triangles": tris,
        "mesh_objects": len(meshes),
        "materials": sorted(mats),
        "images": [{"name": i.name, "size": list(i.size)} for i in images],
        "sheet": "sheet.png",
        "layout": layout,
        "tile": [tw, th],
        "light": "uniform grey sky (0.8 x 0.6) + 3 W/m2 sun, 8 deg, from front-left above; AgX view",
        "seconds": {"render": render_s, "total": time.time() - T0},
    }
    with open(os.path.join(out, "report.json"), "w") as f:
        json.dump(report, f, indent=2)
    print("agf turntable: %d views -> sheet.png" % len(tiles))


try:
    main()
except Exception:  # noqa: BLE001
    import traceback
    traceback.print_exc()
    sys.exit(3)
