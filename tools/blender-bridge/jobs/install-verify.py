# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 the AGF/RGE authors.
#
# Blender job `install-verify` (docs/12 §9.6): checks a Blender build before the workshop
# adopts it (`agf blender install` runs it with the new build; the zip's SHA-256 is checked by
# the runner before Blender is ever started).
#
#   blender -b --factory-startup --python install-verify.py -- --spec in/job.json --out out/
#
# Checks, each with a tolerance from params.tolerances:
#   - glTF round trip per rigged asset: import the GLB, export it again, and compare the two
#     files as glTF (not Blender's view of them): skeleton (joint names and parents), bind pose
#     (inverse bind matrices and rest transforms), skin weights (per vertex, matched by
#     position, as joint-name -> weight maps), materials (factors, texture slots, alpha mode).
#   - one Cycles frame on OptiX (device really used, image not empty).
# Writes out/report.json with "ok" = every check passed, and out/cycles_frame.png.
import argparse
import json
import math
import os
import struct
import sys
import time

import bpy
import numpy as np

T0 = time.time()


def args():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    p = argparse.ArgumentParser()
    p.add_argument("--spec", required=True)
    p.add_argument("--out", required=True)
    return p.parse_args(argv)


# ---------------------------------------------------------------- minimal GLB reader

COMP = {5120: ("b", 1), 5121: ("B", 1), 5122: ("h", 2), 5123: ("H", 2), 5125: ("I", 4), 5126: ("f", 4)}
NCOMP = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}


class Glb:
    def __init__(self, path):
        data = open(path, "rb").read()
        assert data[:4] == b"glTF", "%s: not a GLB" % path
        jl = struct.unpack_from("<I", data, 12)[0]
        self.js = json.loads(data[20:20 + jl])
        self.bin = b""
        off = 20 + jl
        if off + 8 <= len(data):
            bl = struct.unpack_from("<I", data, off)[0]
            self.bin = data[off + 8:off + 8 + bl]

    def accessor(self, i):
        a = self.js["accessors"][i]
        fmt, size = COMP[a["componentType"]]
        n = NCOMP[a["type"]]
        count = a["count"]
        out = np.zeros((count, n), dtype=np.float64)
        if "bufferView" in a:
            v = self.js["bufferViews"][a["bufferView"]]
            base = v.get("byteOffset", 0) + a.get("byteOffset", 0)
            stride = v.get("byteStride", size * n)
            dt = np.dtype("<" + fmt)
            raw = np.frombuffer(self.bin, dtype=np.uint8, count=stride * (count - 1) + size * n, offset=base)
            rows = np.lib.stride_tricks.as_strided(raw, shape=(count, size * n), strides=(stride, 1))
            out = np.ascontiguousarray(rows).view(dt).reshape(count, n).astype(np.float64)
            if a.get("normalized"):
                out /= float(np.iinfo(dt).max)
        return out

    def node_name(self, i):
        return self.js["nodes"][i].get("name", "node%d" % i)

    def parents(self):
        p = {}
        for i, n in enumerate(self.js.get("nodes", [])):
            for c in n.get("children", []):
                p[c] = i
        return p

    def local(self, i):
        n = self.js["nodes"][i]
        if "matrix" in n:
            return np.array(n["matrix"], dtype=np.float64).reshape(4, 4).T
        t = n.get("translation", [0, 0, 0])
        x, y, z, w = n.get("rotation", [0, 0, 0, 1])
        s = n.get("scale", [1, 1, 1])
        r = np.array([
            [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
            [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
            [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
        ])
        m = np.eye(4)
        m[:3, :3] = r * np.array(s)[None, :]
        m[:3, 3] = t
        return m

    def world(self, i, parents):
        m = self.local(i)
        while i in parents:
            i = parents[i]
            m = self.local(i) @ m
        return m

    def skeleton(self):
        """{joint name: {parent, ibm (4x4), rest_world (4x4)}} over all skins."""
        parents = self.parents()
        out = {}
        for skin in self.js.get("skins", []):
            ibm = self.accessor(skin["inverseBindMatrices"]) if "inverseBindMatrices" in skin else None
            joints = skin["joints"]
            jset = set(joints)
            for k, j in enumerate(joints):
                p = parents.get(j)
                out[self.node_name(j)] = {
                    "parent": self.node_name(p) if p is not None and p in jset else None,
                    "ibm": ibm[k].reshape(4, 4).T if ibm is not None else np.eye(4),
                    "rest_world": self.world(j, parents),
                }
        return out

    def skinned_vertices(self):
        """(positions (N,3) in world space of the mesh node, list of {joint name: weight})."""
        parents = self.parents()
        pos_all, w_all = [], []
        for ni, node in enumerate(self.js.get("nodes", [])):
            if "mesh" not in node or "skin" not in node:
                continue
            skin = self.js["skins"][node["skin"]]
            names = [self.node_name(j) for j in skin["joints"]]
            wm = self.world(ni, parents)
            for prim in self.js["meshes"][node["mesh"]]["primitives"]:
                at = prim["attributes"]
                if "JOINTS_0" not in at:
                    continue
                pos = self.accessor(at["POSITION"])
                pos = (np.c_[pos, np.ones(len(pos))] @ wm.T)[:, :3]
                sets = [k for k in (0, 1) if "JOINTS_%d" % k in at and "WEIGHTS_%d" % k in at]
                js_ = [self.accessor(at["JOINTS_%d" % k]).astype(int) for k in sets]
                ws_ = [self.accessor(at["WEIGHTS_%d" % k]) for k in sets]
                for v in range(len(pos)):
                    d = {}
                    for J, W in zip(js_, ws_):
                        for j, w in zip(J[v], W[v]):
                            if w > 0:
                                d[names[j]] = d.get(names[j], 0.0) + float(w)
                    s = sum(d.values()) or 1.0
                    w_all.append({k: v_ / s for k, v_ in d.items()})
                pos_all.append(pos)
        return (np.concatenate(pos_all) if pos_all else np.zeros((0, 3))), w_all

    def materials(self):
        out = {}
        for i, m in enumerate(self.js.get("materials", [])):
            pbr = m.get("pbrMetallicRoughness", {})
            out[m.get("name", "material%d" % i)] = {
                "baseColorFactor": pbr.get("baseColorFactor", [1, 1, 1, 1]),
                "metallicFactor": pbr.get("metallicFactor", 1.0),
                "roughnessFactor": pbr.get("roughnessFactor", 1.0),
                "emissiveFactor": m.get("emissiveFactor", [0, 0, 0]),
                "textures": sorted(k for k in ("baseColorTexture", "metallicRoughnessTexture") if k in pbr)
                + sorted(k for k in ("normalTexture", "occlusionTexture", "emissiveTexture") if k in m),
                "alphaMode": m.get("alphaMode", "OPAQUE"),
                "doubleSided": bool(m.get("doubleSided", False)),
            }
        return out

    def summary(self):
        js = self.js
        return {
            "nodes": len(js.get("nodes", [])), "meshes": len(js.get("meshes", [])), "skins": len(js.get("skins", [])),
            "materials": len(js.get("materials", [])), "textures": len(js.get("textures", [])),
            "animations": [a.get("name", "") for a in js.get("animations", [])],
            "triangles": int(sum(js["accessors"][p["indices"]]["count"] // 3 for m in js.get("meshes", []) for p in m["primitives"] if "indices" in p)),
        }


# ---------------------------------------------------------------- comparisons

def mat_err(a, b):
    return float(np.max(np.abs(a - b)) / max(1.0, float(np.max(np.abs(a)))))


def compare(orig, back, tol):
    checks = []
    so, sb = orig.skeleton(), back.skeleton()
    missing, extra = sorted(set(so) - set(sb)), sorted(set(sb) - set(so))
    checks.append({"name": "skeleton_joints", "pass": not missing and not extra and len(so) > 0,
                   "value": {"original": len(so), "exported": len(sb), "missing": missing[:20], "extra": extra[:20]}})
    common = sorted(set(so) & set(sb))
    bad_parent = [j for j in common if so[j]["parent"] != sb[j]["parent"]]
    checks.append({"name": "skeleton_parents", "pass": not bad_parent, "value": {"mismatched": bad_parent[:20]}})
    ibm = max((mat_err(so[j]["ibm"], sb[j]["ibm"]) for j in common), default=0.0)
    checks.append({"name": "bind_pose_inverse_bind_matrices", "pass": ibm <= tol["bind_matrix_abs"], "value": ibm, "limit": tol["bind_matrix_abs"]})
    rest = max((mat_err(so[j]["rest_world"], sb[j]["rest_world"]) for j in common), default=0.0)
    checks.append({"name": "bind_pose_rest_world", "pass": rest <= tol["bind_matrix_abs"], "value": rest, "limit": tol["bind_matrix_abs"]})

    po, wo = orig.skinned_vertices()
    pb, wb = back.skinned_vertices()
    from mathutils.kdtree import KDTree
    weights = {"original_vertices": len(po), "exported_vertices": len(pb)}
    ok = False
    if len(po) and len(pb):
        kd = KDTree(len(pb))
        for i, p in enumerate(pb):
            kd.insert(p.tolist(), i)
        kd.balance()
        diag = float(np.linalg.norm(po.max(0) - po.min(0))) or 1.0
        lim = tol["position_m_rel"] * diag
        matched, l1s = 0, []
        for i, p in enumerate(po):
            _, j, d = kd.find(p.tolist())
            if d is None or d > lim:
                continue
            matched += 1
            a, b = wo[i], wb[j]
            l1s.append(sum(abs(a.get(k, 0.0) - b.get(k, 0.0)) for k in set(a) | set(b)))
        l1 = np.array(l1s) if l1s else np.array([np.inf])
        share = matched / len(po)
        within = float(np.mean(l1 <= tol["weight_l1"]))
        weights.update({"position_match_share": share, "position_limit_m": lim,
                        "weight_l1_max": float(l1.max()), "weight_l1_p99": float(np.quantile(l1, 0.99)),
                        "share_within_l1": within})
        ok = share >= tol["weight_match_share"] and within >= tol["weight_match_share"]
    checks.append({"name": "skin_weights", "pass": ok, "value": weights,
                   "limit": {"weight_l1": tol["weight_l1"], "share": tol["weight_match_share"]}})

    mo, mb = orig.materials(), back.materials()
    mat_problems = []
    for name, a in mo.items():
        b = mb.get(name)
        if b is None:
            mat_problems.append({"material": name, "problem": "missing after export"})
            continue
        for k in ("baseColorFactor", "emissiveFactor"):
            if max(abs(x - y) for x, y in zip(a[k], b[k])) > tol["material_factor_abs"]:
                mat_problems.append({"material": name, "field": k, "original": a[k], "exported": b[k]})
        for k in ("metallicFactor", "roughnessFactor"):
            if abs(a[k] - b[k]) > tol["material_factor_abs"]:
                mat_problems.append({"material": name, "field": k, "original": a[k], "exported": b[k]})
        for k in ("textures", "alphaMode", "doubleSided"):
            if a[k] != b[k]:
                mat_problems.append({"material": name, "field": k, "original": a[k], "exported": b[k]})
    checks.append({"name": "materials", "pass": not mat_problems, "value": {"materials": len(mo), "problems": mat_problems[:20]}})
    return checks


# ---------------------------------------------------------------- Blender steps

def reset():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def round_trip(src, dst):
    reset()
    t = time.time()
    bpy.ops.import_scene.gltf(filepath=src)
    t_import = time.time() - t
    t = time.time()
    bpy.ops.export_scene.gltf(filepath=dst, export_format="GLB")
    return t_import, time.time() - t


def setup_device():
    prefs = bpy.context.preferences.addons["cycles"].preferences
    for kind in ("OPTIX", "CUDA"):
        try:
            prefs.compute_device_type = kind
            prefs.get_devices()
        except Exception:  # noqa: BLE001
            continue
        devs = [d for d in prefs.devices if d.type == kind]
        if devs:
            for d in prefs.devices:
                d.use = d.type == kind
            bpy.context.scene.cycles.device = "GPU"
            return kind, [d.name for d in devs]
    bpy.context.scene.cycles.device = "CPU"
    return "CPU", []


def cycles_frame(src, out_png, size, samples):
    from mathutils import Vector
    reset()
    sc = bpy.context.scene
    sc.render.engine = "CYCLES"
    backend, names = setup_device()
    bpy.ops.import_scene.gltf(filepath=src)
    pts = [o.matrix_world @ Vector(c) for o in sc.objects if o.type == "MESH" for c in o.bound_box]
    lo = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    hi = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    centre, radius = (lo + hi) / 2, max((hi - lo).length / 2, 1e-3)
    cd = bpy.data.cameras.new("cam")
    cd.angle = math.radians(40)
    cam = bpy.data.objects.new("cam", cd)
    sc.collection.objects.link(cam)
    eye = centre + Vector((1.0, -1.6, 0.7)).normalized() * radius * 3.2
    cam.location = eye
    cam.rotation_mode = "QUATERNION"
    cam.rotation_quaternion = (centre - eye).to_track_quat("-Z", "Y")
    sc.camera = cam
    ld = bpy.data.lights.new("sun", "SUN")
    ld.energy = 4.0
    sun = bpy.data.objects.new("sun", ld)
    sc.collection.objects.link(sun)
    sun.rotation_euler = (math.radians(50), 0, math.radians(30))
    w = bpy.data.worlds.new("w")
    sc.world = w
    w.use_nodes = True
    w.node_tree.nodes["Background"].inputs["Strength"].default_value = 0.6
    sc.render.resolution_x, sc.render.resolution_y = size
    sc.cycles.samples = samples
    sc.render.image_settings.file_format = "PNG"
    sc.render.filepath = out_png
    t = time.time()
    bpy.ops.render.render(write_still=True)
    secs = time.time() - t
    img = bpy.data.images.load(out_png)
    px = np.empty(len(img.pixels), dtype=np.float32)
    img.pixels.foreach_get(px)
    rgb = px.reshape(-1, 4)[:, :3]
    return {"backend": backend, "devices": names, "seconds": secs, "mean": float(rgb.mean()), "std": float(rgb.std()),
            "pass": backend == "OPTIX" and float(rgb.std()) > 0.01}


def main():
    a = args()
    spec = json.load(open(a.spec))
    base = os.path.dirname(os.path.abspath(a.spec))
    out = os.path.abspath(a.out)
    os.makedirs(out, exist_ok=True)
    P = spec.get("params", {})
    tol = P["tolerances"]
    inputs = {k: os.path.join(base, v) for k, v in spec["inputs"].items()}
    assets = {}
    for name in P.get("assets", []):
        src = inputs[name]
        dst = os.path.join(out, "roundtrip_" + name)
        entry = {"input": name}
        try:
            entry["seconds_import"], entry["seconds_export"] = round_trip(src, dst)
            orig, back = Glb(src), Glb(dst)
            entry["original"], entry["exported"] = orig.summary(), back.summary()
            entry["checks"] = compare(orig, back, tol)
        except Exception as e:  # noqa: BLE001 - a failed step is a failed check, not a crash
            import traceback
            entry["checks"] = [{"name": "round_trip", "pass": False, "value": "%s: %s" % (type(e).__name__, e), "trace": traceback.format_exc()[-2000:]}]
        entry["pass"] = all(c["pass"] for c in entry["checks"])
        if os.path.exists(dst):
            os.remove(dst)  # the exported copy is evidence only through the numbers above
        assets[name] = entry
    cf = P.get("cycles_frame")
    frame = None
    if cf:
        try:
            frame = cycles_frame(inputs[cf["asset"]], os.path.join(out, "cycles_frame.png"), cf.get("size", [640, 360]), cf.get("samples", 64))
        except Exception as e:  # noqa: BLE001
            frame = {"pass": False, "error": "%s: %s" % (type(e).__name__, e)}
    ok = all(e["pass"] for e in assets.values()) and (frame is None or frame["pass"])
    report = {
        "ok": ok,
        "job": "install-verify",
        "blender": bpy.app.version_string,
        "build_hash": bpy.app.build_hash.decode() if isinstance(bpy.app.build_hash, bytes) else str(bpy.app.build_hash),
        "tolerances": tol,
        "assets": assets,
        "cycles_frame": frame,
        "seconds": time.time() - T0,
    }
    with open(os.path.join(out, "report.json"), "w") as f:
        json.dump(report, f, indent=2)
    print("agf install-verify: %s in %.1f s" % ("ok" if ok else "FAILED", time.time() - T0))


try:
    main()
except Exception:  # noqa: BLE001
    import traceback
    traceback.print_exc()
    sys.exit(3)
