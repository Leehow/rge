# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 the AGF/RGE authors.
#
# Blender job `arch-kit` (docs/12 §9.6, docs/04 §11.3d): build the parametric architecture
# pieces an `rge-arch-plan/0.1` plan needs, on the plan's shared dimensions, with the plan's few
# shared materials projected at one world scale.
#
#   blender -b --factory-startup --python arch-kit.py -- --spec in/job.json --out out/
#
# in/job.json inputs:
#   plan.json   the (resolved) plan; needs.json  the piece list from `agf arch assemble --needs`;
#   one directory per material slot named in params.materials (albedo + normal + roughness|arm).
# params: {"device": "CPU", "materials": {"stone": "pbr_stone", ...}, "lods": 3}
#
# Writes out/library/<model>/<model>.glb (+ _lod1, _lod2, _col), out/library/manifest.json
# (rge-model-library/0.1), out/kit.json (rge-arch-kit/0.1: bounds, LOD triangles, texel density,
# walkable surfaces per piece; collision proxies in _col.glb) and out/report.json (pieces,
# triangles, measured texel density, course height of the stone at its world scale).
# Weathering is NOT baked into textures: the engine's world-space weathering applies; the
# per-corner masks (_MASKS: R edge wear, G cavity, B height above ground) ride along as a
# custom glTF attribute for it.
import argparse
import hashlib
import json
import math
import os
import sys
import time
import traceback

import bpy
import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lib_arch  # noqa: E402

T0 = time.time()


def args():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    p = argparse.ArgumentParser()
    p.add_argument("--spec", required=True)
    p.add_argument("--out", required=True)
    return p.parse_args(argv)


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def read_img(path):
    import OpenImageIO as oiio
    inp = oiio.ImageInput.open(path)
    spec = inp.spec()
    px = np.asarray(inp.read_image(0, 0, 0, min(3, spec.nchannels), oiio.FLOAT), dtype=np.float32)
    inp.close()
    return px.reshape(spec.height, spec.width, -1)


def write_jpg(path, img):
    import OpenImageIO as oiio
    h, w, c = img.shape
    out = oiio.ImageOutput.create(path)
    spec = oiio.ImageSpec(w, h, c, oiio.UINT8)
    spec.attribute("Compression", "jpeg:92")
    out.open(path, spec)
    out.write_image(np.clip(img * 255.0 + 0.5, 0, 255).astype(np.uint8))
    out.close()


def srgb_to_lin(c):
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def lin_to_srgb(c):
    c = np.clip(c, 0, 1)
    return np.where(c <= 0.0031308, c * 12.92, 1.055 * np.power(c, 1 / 2.4) - 0.055)


def course_height(img, world_size):
    """Dominant course period of a masonry texture at its world size: vertical spectrum of the
    height map, searched only over real course heights (0.15-0.7 m) so low-frequency patches do
    not win."""
    g = img[..., :3].mean(axis=2) if img.ndim == 3 else img
    n = 1024
    step = max(1, g.shape[0] // n)
    g = g[::step, ::step]
    g = g - g.mean(axis=0)
    spec = (np.abs(np.fft.rfft(g, axis=0)) ** 2).mean(axis=1)
    k0, k1 = max(2, int(world_size / 0.7)), min(len(spec) - 1, int(world_size / 0.15) + 1)
    band = spec[k0:k1]
    k = int(np.argmax(band)) + k0
    top = [int(i) + k0 for i in np.argsort(band)[::-1][:3]]
    return {"courses_per_tile": k, "course_m": round(world_size / k, 3), "top3_course_m": [round(world_size / t, 3) for t in top], "band_m": [0.15, 0.7]}


def joint_ratio(alb, disp):
    """Joint-to-stone value ratio: median luminance of the lowest 15% of the height map (the
    mortar joints) over the highest 40% (stone faces). The concept's lime mortar is light (> 0.6)."""
    lum = alb[..., :3] @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
    h = disp[..., :3].mean(axis=2) if disp.ndim == 3 else disp
    if h.shape != lum.shape:
        ys = (np.arange(lum.shape[0]) * h.shape[0] / lum.shape[0]).astype(int)
        xs = (np.arange(lum.shape[1]) * h.shape[1] / lum.shape[1]).astype(int)
        h = h[ys][:, xs]
    lo, hi = np.percentile(h, 15), np.percentile(h, 60)
    j, st = np.median(lum[h <= lo]), np.median(lum[h >= hi])
    return round(float(j / max(st, 1e-6)), 3)


def macro_tile(img, tiles, value_jitter, lichen, streaks, seed):
    """`tiles` x `tiles` copies of a texture with per-copy value jitter, smooth lichen blotches and
    vertical streaks baked in (linear-light multiplies), so a roof keeps variation at distance."""
    rng = np.random.default_rng(seed)
    h, w = img.shape[:2]
    out = np.tile(img, (tiles, tiles, 1)).astype(np.float32)
    lin = srgb_to_lin(out)
    for ty in range(tiles):
        for tx in range(tiles):
            lin[ty * h:(ty + 1) * h, tx * w:(tx + 1) * w] *= 1.0 + rng.uniform(-value_jitter, value_jitter)
    H, W = out.shape[:2]
    def noise(cells):
        g = rng.random((cells + 1, cells + 1)).astype(np.float32)
        ys = np.linspace(0, cells, H, endpoint=False)
        xs = np.linspace(0, cells, W, endpoint=False)
        y0, x0 = ys.astype(int), xs.astype(int)
        fy, fx = (ys - y0)[:, None], (xs - x0)[None, :]
        fy, fx = fy * fy * (3 - 2 * fy), fx * fx * (3 - 2 * fx)
        a = g[y0][:, x0]; b = g[y0][:, x0 + 1]; c = g[y0 + 1][:, x0]; d = g[y0 + 1][:, x0 + 1]
        return a * (1 - fx) * (1 - fy) + b * fx * (1 - fy) + c * (1 - fx) * fy + d * fx * fy
    if lichen > 0:
        m = np.clip((noise(6 * tiles) * 0.6 + noise(17 * tiles) * 0.4 - 0.62) * 6.0, 0, 1)[..., None] * lichen
        lin = lin * (1 - m) + np.array([0.22, 0.21, 0.11], dtype=np.float32) * m
    if streaks > 0:
        col = noise(9 * tiles)[0:1, :]
        st = np.clip((col - 0.55) * 4.0, 0, 1) * streaks
        lin = lin * (1 - st[..., None] * 0.45)
    return lin_to_srgb(lin)


def find(d, names):
    """A map in a PBR set directory: `albedo.jpg` style names, or Poly Haven download names
    such as `<asset>_diff_2k.jpg` / `_nor_gl_` / `_arm_` / `_disp_`."""
    files = sorted(os.listdir(d))
    for n in names:
        for ext in (".jpg", ".png", ".jpeg"):
            p = os.path.join(d, n + ext)
            if os.path.isfile(p):
                return p
        for f in files:
            fl = f.lower()
            if ("_" + n + "_") in fl or fl.endswith("_" + n + os.path.splitext(fl)[1]):
                return os.path.join(d, f)
    return None


def make_material(name, slot, src_dir, work, report):
    """A glTF-exportable Principled material for one slot; the albedo is graded once (shared)."""
    alb_p = find(src_dir, ["albedo", "diff", "basecolor"])
    nor_p = find(src_dir, ["normal", "nor_gl"])
    arm_p = find(src_dir, ["arm"])
    rough_p = find(src_dir, ["roughness", "rough"])
    if not alb_p:
        raise RuntimeError("slot %s: no albedo in %s" % (name, src_dir))
    alb = read_img(alb_p)[..., :3]
    mac0 = slot.get("macro") or {}
    src_px = int(mac0.get("source_px", 0))
    def shrink(im):
        # Box-filter a square map down to `source_px` (integer factor) before tiling.
        if src_px and im.shape[1] > src_px:
            f = im.shape[1] // src_px
            h, w = (im.shape[0] // f) * f, (im.shape[1] // f) * f
            im = im[:h, :w].reshape(h // f, f, w // f, f, -1).mean(axis=(1, 3))
        return im
    alb = shrink(alb)
    px = int(alb.shape[1])
    info = {"pbr": slot["pbr"], "world_size_m": slot["world_size_m"], "texture_px": px,
            "texel_density_px_per_m": round(px / slot["world_size_m"], 1),
            "sources": {k: os.path.basename(v) for k, v in (("albedo", alb_p), ("normal", nor_p), ("arm", arm_p), ("roughness", rough_p)) if v}}
    med0 = np.median(alb.reshape(-1, 3), axis=0)
    gain = np.ones(3, dtype=np.float32)
    if slot.get("target_srgb_median"):
        tgt = srgb_to_lin(np.asarray(slot["target_srgb_median"], dtype=np.float32) / 255.0)
        gain = tgt / np.maximum(srgb_to_lin(med0), 1e-4)
    if slot.get("tint"):
        gain = gain * np.asarray(slot["tint"], dtype=np.float32)
    if not np.allclose(gain, 1.0):
        alb = lin_to_srgb(srgb_to_lin(alb) * gain)
    med1 = np.median(alb.reshape(-1, 3), axis=0)
    info["albedo_median_srgb"] = {"source": [round(float(x) * 255, 1) for x in med0], "graded": [round(float(x) * 255, 1) for x in med1],
                                  "linear_gain": [round(float(x), 4) for x in gain]}
    disp_p = find(src_dir, ["displacement", "disp", "height"])
    if name == "stone":
        info["course"] = course_height(read_img(disp_p or alb_p), slot["world_size_m"])
        info["course"]["measured_on"] = os.path.basename(disp_p or alb_p)
        if disp_p:
            info["joint_to_stone_value"] = joint_ratio(alb, read_img(disp_p))
    mac = slot.get("macro")
    if mac:
        tiles = int(mac.get("tiles", 4))
        alb = macro_tile(alb, tiles, float(mac.get("value_jitter", 0.1)), float(mac.get("lichen", 0.0)), float(mac.get("streaks", 0.0)), 7)
        info["macro"] = {"tiles": tiles, "world_size_m": slot["world_size_m"] * tiles, "texture_px": px * tiles}
    lab = np.clip(alb, 0, 1)
    info["albedo_value_saturation"] = {"value_median": round(float(np.median(lab.max(axis=2))), 3),
                                       "saturation_median": round(float(np.median((lab.max(axis=2) - lab.min(axis=2)) / np.maximum(lab.max(axis=2), 1e-4))), 3)}
    # Every map is copied under a slot-prefixed name: they become library-shared files.
    alb_out = os.path.join(work, "%s_albedo.jpg" % name)
    write_jpg(alb_out, alb)
    def staged(src, role):
        if not src:
            return None
        if mac:
            im = shrink(read_img(src)[..., :3])
            im = np.tile(im, (int(mac.get("tiles", 4)), int(mac.get("tiles", 4)), 1))
            dst = os.path.join(work, "%s_%s.jpg" % (name, role))
            write_jpg(dst, im)
            return dst
        dst = os.path.join(work, "%s_%s%s" % (name, role, os.path.splitext(src)[1].lower()))
        import shutil
        shutil.copyfile(src, dst)
        return dst
    nor_p, arm_p, rough_p = staged(nor_p, "normal"), staged(arm_p, "arm"), staged(rough_p, "roughness")
    report["materials"][name] = info

    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    nt = mat.node_tree
    bsdf = next(n for n in nt.nodes if n.type == "BSDF_PRINCIPLED")
    def tex(path, colorspace):
        n = nt.nodes.new("ShaderNodeTexImage")
        n.image = bpy.data.images.load(path)
        n.image.colorspace_settings.name = colorspace
        return n
    a = tex(alb_out, "sRGB")
    nt.links.new(a.outputs["Color"], bsdf.inputs["Base Color"])
    if nor_p:
        nn = tex(nor_p, "Non-Color")
        nm = nt.nodes.new("ShaderNodeNormalMap")
        strength = slot.get("normal_strength") or (mac or {}).get("normal_strength")
        if strength:
            nm.inputs["Strength"].default_value = float(strength)
            info["normal_strength"] = float(strength)
        nt.links.new(nn.outputs["Color"], nm.inputs["Color"])
        nt.links.new(nm.outputs["Normal"], bsdf.inputs["Normal"])
    if arm_p:
        t = tex(arm_p, "Non-Color")
        sep = nt.nodes.new("ShaderNodeSeparateColor")
        nt.links.new(t.outputs["Color"], sep.inputs["Color"])
        nt.links.new(sep.outputs["Green"], bsdf.inputs["Roughness"])
        nt.links.new(sep.outputs["Blue"], bsdf.inputs["Metallic"])
    elif rough_p:
        t = tex(rough_p, "Non-Color")
        nt.links.new(t.outputs["Color"], bsdf.inputs["Roughness"])
        bsdf.inputs["Metallic"].default_value = 0.0
    else:
        bsdf.inputs["Roughness"].default_value = 0.85
        bsdf.inputs["Metallic"].default_value = 0.0
    return mat, info


def export_glb(obj, path, shared_dir=None, colors=False):
    """GLB, or with `shared_dir` a .gltf + .bin whose textures go to the library-shared folder
    (one copy per material map for the whole kit; URIs `../_shared/<name>`)."""
    for o in bpy.context.scene.objects:
        o.select_set(o == obj)
    bpy.context.view_layer.objects.active = obj
    kw = dict(filepath=path, export_format="GLB", use_selection=True, export_apply=True, export_yup=True,
              export_texcoords=True, export_normals=True, export_tangents=True, export_materials="EXPORT",
              export_image_format="JPEG", export_attributes=True)
    # COLOR_0 = the active colour attribute (weather masks), never a material's vertex colour.
    kw["export_vertex_color"] = "ACTIVE" if colors else "NONE"
    kw["export_all_vertex_colors"] = False
    if shared_dir:
        kw["export_format"] = "GLTF_SEPARATE"
        kw["export_texture_dir"] = os.path.relpath(shared_dir, os.path.dirname(path)).replace("\\", "/")
        kw["export_image_format"] = "AUTO"
    try:
        bpy.ops.export_scene.gltf(**kw)
    except TypeError:
        # Option names drift between Blender versions: retry with the ones every 4.x/5.x has.
        for k in ("export_image_format", "export_attributes", "export_tangents"):
            kw.pop(k, None)
        bpy.ops.export_scene.gltf(**kw)


def tris(builder):
    return sum(len(f["v"]) - 2 for f in builder.faces)


def bounds(builder):
    xs = [p for f in builder.faces for p in f["v"]]
    lo = [min(p[k] for p in xs) for k in range(3)]
    hi = [max(p[k] for p in xs) for k in range(3)]
    return [[round(v, 4) for v in lo], [round(v, 4) for v in hi]]


def ground_line(plan, kind, params):
    """Local y of the ground at the piece foot (footing depth), for the height mask."""
    if kind in ("wall", "tower_base", "building", "gatehouse", "windmill"):
        return 0.0
    if kind == "palisade":
        return plan["profiles"][params["profile"]].get("footing_m", 0.6)
    return None


def main():
    a = args()
    spec = json.load(open(a.spec))
    P = spec.get("params", {})
    ind = os.path.dirname(os.path.abspath(a.spec))
    out = os.path.abspath(a.out)
    plan = json.load(open(os.path.join(ind, "plan.json")))
    needs = json.load(open(os.path.join(ind, "needs.json")))
    if needs.get("plan") != plan["id"]:
        raise RuntimeError("needs.json is for plan %r, plan.json is %r" % (needs.get("plan"), plan["id"]))
    work = os.path.join(out, "_work")
    os.makedirs(work, exist_ok=True)
    lib = os.path.join(out, "library")
    os.makedirs(lib, exist_ok=True)
    shared = os.path.join(lib, "_shared")
    os.makedirs(shared, exist_ok=True)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    report = {"job": "arch-kit", "ok": True, "blender": bpy.app.version_string, "plan": plan["id"], "materials": {}, "pieces": {}, "checks": []}

    slots, mats = {}, {}
    for name, slot in plan["materials"].items():
        d = P.get("materials", {}).get(name)
        if not d:
            report["materials"][name] = {"pbr": slot["pbr"], "status": "not_used (no texture input)"}
            continue
        mat, info = make_material(name, slot, os.path.join(ind, d), work, report)
        mats[name] = mat
        slots[name] = {"world_size_m": slot["world_size_m"], "texture_px": info["texture_px"]}

    kit = {"schema": "rge-arch-kit/0.1", "plan": plan["id"], "library": "library", "materials": {}, "pieces": {},
           "tool": {"blender": bpy.app.version_string, "job": "arch-kit"}}
    for name, info in report["materials"].items():
        if "texture_px" in info:
            kit["materials"][name] = {"pbr": info["pbr"], "world_size_m": info["world_size_m"], "texture_px": info["texture_px"],
                                      "texel_density_px_per_m": info["texel_density_px_per_m"]}
    manifest = {"schema": "rge-model-library/0.1", "models": {}}
    # Licence of the textures the pieces use: CC0, or demo-only marketplace scans that must never
    # enter the repo or a public pack (the plan's material notes say which).
    demo = sorted(k for k, v in plan["materials"].items() if "demo-only" in (v.get("note") or "").lower())
    licence_note = ("geometry project-owned (agf blender arch-kit); textures CC0-1.0" if not demo else
                    "geometry project-owned; DEMO-ONLY textures (%s: Fab Standard License, owner's account) - do not redistribute or pack publicly" % ", ".join(demo))
    report["demo_only_materials"] = demo
    primary = plan["materials"].get("stone", {}).get("pbr", "")
    n_lods = int(P.get("lods", 3))
    for req in needs["pieces"]:
        pid, kind, params = req["id"], req["kind"], req["params"]
        model = "arch_%s_%s" % (plan["id"], pid)
        mdir = os.path.join(lib, model)
        os.makedirs(mdir, exist_ok=True)
        files, tri = {}, []
        b0 = None
        for lod in range(n_lods):
            b = lib_arch.build(plan, kind, params, lod)
            # Vertices at most ~0.5 m apart on large flat faces (1 m on LOD1), with support loops
            # near arrises, so the per-vertex weather masks resolve (agf-weather-masks/0.1).
            lib_arch.densify(b, (0.5, 1.0)[lod] if lod < 2 else None)
            if lod == 0:
                b0 = b
            used = {f["mat"] for f in b.faces}
            missing = used - set(mats)
            if missing:
                raise RuntimeError("piece %s uses material slot(s) %s with no texture input" % (pid, sorted(missing)))
            obj = lib_arch.to_mesh(bpy, "%s_lod%d" % (pid, lod), b, slots, {k: mats[k] for k in mats}, ground_line(plan, kind, params))
            fn = model + (".gltf" if lod == 0 else "_lod%d.gltf" % lod)
            export_glb(obj, os.path.join(mdir, fn), shared_dir=shared, colors=True)
            with open(os.path.join(mdir, fn)) as gf:
                if '"COLOR_0"' not in gf.read():
                    raise RuntimeError("%s: exported without COLOR_0 (weather masks); check the glTF exporter's vertex colour option" % fn)
            files["lod%d" % lod] = fn
            files["lod%d_bin" % lod] = os.path.splitext(fn)[0] + ".bin"
            tri.append(tris(b))
            bpy.data.objects.remove(obj)
        cb = lib_arch.collision(plan, kind, params)
        cm = bpy.data.materials.get("col") or bpy.data.materials.new("col")
        cobj = lib_arch.to_mesh(bpy, "%s_col" % pid, cb, {}, {"col": cm}, None, weather=False)
        cfn = model + "_col.glb"
        export_glb(cobj, os.path.join(mdir, cfn))
        files["collision"] = cfn
        bpy.data.objects.remove(cobj)
        bb = bounds(b0)
        td = lib_arch.texel_density(b0, slots)
        section = {}
        if "radius_m" in params:
            section = {"radius_m": params["radius_m"]}
        else:
            section = {"z_m": [bb[0][2], bb[1][2]], "top_y_m": bb[1][1]}
        kit["pieces"][pid] = {"kind": kind, "params": params, "model": model, "bounds_m": bb, "triangles": tri,
                              "files": files, "texel_density": td, "section": section,
                              "walkable": lib_arch.walkable(plan, kind, params),
                              "hulls": lib_arch.hulls(plan, kind, params)}
        manifest["models"][model] = {
            "weather_masks": {"carrier": "COLOR_0", "height_ref_m": lib_arch.HEIGHT_REF_M},
            "source": "generated", "source_url": "https://polyhaven.com/a/%s" % primary.replace("ph_", ""),
            "license": licence_note,
            "author": "agf blender arch-kit", "name": pid,
            "dimensions_m": [round(bb[1][k] - bb[0][k], 3) for k in range(3)],
            "polycount": tri[0], "resolution": "%dpx" % max([s["texture_px"] for s in slots.values()] or [0]),
            "gltf": files["lod0"], "tags": ["arch", kind],
            "generated_from": {"tool": "agf blender arch-kit", "plan": plan["id"], "kind": kind, "params": params,
                               "materials": {k: v["pbr"] for k, v in plan["materials"].items()}},
            "max_texture_px": 4096,
            "files": {f: {"sha256": sha256(os.path.join(mdir, f)), "bytes": os.path.getsize(os.path.join(mdir, f))} for f in sorted(set(files.values())) if os.path.isfile(os.path.join(mdir, f))},
        }
        report["pieces"][pid] = {"kind": kind, "triangles": tri, "bounds_m": bb, "texel_density": td}

    # Checks the job can judge on its own (the structure lint runs in the engine).
    for pid, pc in report["pieces"].items():
        if not all(pc["triangles"][i] >= pc["triangles"][i + 1] for i in range(len(pc["triangles"]) - 1)):
            report["checks"].append({"check": "lod_decreasing", "piece": pid, "ok": False, "triangles": pc["triangles"]})
    report["ok"] = all(c.get("ok", True) for c in report["checks"])
    # Library-shared material maps: one copy each, hash locked once in the manifest.
    manifest["shared"] = {f: {"sha256": sha256(os.path.join(shared, f)), "bytes": os.path.getsize(os.path.join(shared, f))} for f in sorted(os.listdir(shared))}
    report["library_bytes"] = {"shared": sum(v["bytes"] for v in manifest["shared"].values()),
                               "models": sum(fv["bytes"] for m in manifest["models"].values() for fv in m["files"].values())}
    json.dump(manifest, open(os.path.join(lib, "manifest.json"), "w"), indent=1, sort_keys=True)
    json.dump(kit, open(os.path.join(out, "kit.json"), "w"), indent=1, sort_keys=True)
    report["seconds"] = round(time.time() - T0, 1)
    json.dump(report, open(os.path.join(out, "report.json"), "w"), indent=1, sort_keys=True)
    import shutil
    shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    try:
        main()
    except Exception:  # noqa: BLE001
        traceback.print_exc()
        sys.exit(3)
