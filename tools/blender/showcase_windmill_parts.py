# SPDX-License-Identifier: GPL-3.0-or-later
"""Export a review-only windmill split using the C1 recipe and installed kit materials."""
import argparse
import hashlib
import importlib.util
import json
import math
from pathlib import Path
import re
import struct
import sys

ROOT = Path(__file__).resolve().parents[2]
JOBS = ROOT / "tools/blender-bridge/jobs"
sys.path.insert(0, str(JOBS))
import lib_arch
from lib_arch_bldg import windmill_parts


def glb_json(path):
    raw = path.read_bytes()
    magic, version, length, chunk_len, chunk_type = struct.unpack_from("<4s4I", raw)
    if magic != b"glTF" or version != 2 or length != len(raw) or chunk_type != 0x4E4F534A:
        raise ValueError(f"invalid GLB: {path.name}")
    return json.loads(raw[20:20 + chunk_len])


def run(plan_path, library_dir, out):
    import bpy
    from mathutils import Matrix, Vector

    spec = importlib.util.spec_from_file_location("arch_kit", JOBS / "arch-kit.py")
    arch_kit = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(arch_kit)
    plan = json.loads(plan_path.read_text(encoding="utf-8"))
    mill, = [m for m in plan["windmills"] if m["id"] == "mill"]
    model = f"arch_{plan['id']}_windmill-{mill['id']}"
    entry = json.loads((library_dir / "manifest.json").read_text(encoding="utf-8"))["models"][model]
    source = library_dir / model / entry["gltf"]
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=str(source))
    slots = plan["materials"]
    materials = {}
    for mat in bpy.data.materials:
        name = re.sub(r"\.\d+$", "", mat.name)
        if name in slots:
            if name in materials:
                raise ValueError(f"ambiguous kit material: {name}")
            materials[name] = mat
    # Retain imported materials/images but do not include the original mesh in exports.
    for obj in list(bpy.context.scene.objects):
        bpy.data.objects.remove(obj, do_unlink=True)

    out.mkdir(parents=True, exist_ok=True)
    report = {"status": "review-only", "blender": bpy.app.version_string,
              "model": model, "source_license": entry["license"], "lods": []}
    for lod in range(3):
        body, rotor, pivot = windmill_parts(plan, mill, lod)
        pivot_b = Vector((pivot[0], -pivot[2], pivot[1]))
        report["pivot_m"] = list(pivot)
        report["axis"] = [0, 0, 1]
        row = {}
        for part, geom in (("body", body), ("rotor", rotor)):
            lib_arch.densify(geom, (0.5, 1.0)[lod] if lod < 2 else None)
            used = sorted({face["mat"] for face in geom.faces})
            obj = lib_arch.to_mesh(bpy, f"{part}_lod{lod}", geom, slots,
                                   {name: materials[name] for name in used}, 0.0)
            if part == "rotor":
                # Do not change UV or weather inputs by shifting the recipe before to_mesh.
                old = [v.co.copy() for v in obj.data.vertices]
                obj.data.transform(Matrix.Translation(-pivot_b))
                obj.location = pivot_b
                if max((v.co + pivot_b - ref).length for v, ref in zip(obj.data.vertices, old)) > 1e-5:
                    raise ValueError("shifted rotor does not reconstruct the static geometry")
                axis_b = Vector((0, -1, 0))
                quarter_turn = Matrix.Rotation(math.pi / 2, 4, axis_b)
                if max(abs(axis_b.dot(v.co)) for v in obj.data.vertices) > 0.12:
                    raise ValueError("rotor vertices not centred on the axle plane")
                tip = max((v.co for v in obj.data.vertices), key=lambda co: co.length_squared)
                turned = quarter_turn @ tip
                if (turned-tip).length < 1.0 or abs(axis_b.dot(turned-tip)) > 1e-5:
                    raise ValueError("quarter turn failed to move the tip in the rotor plane")
            path = out / f"{part}_lod{lod}.glb"
            arch_kit.export_glb(obj, str(path), colors=True)
            exported = glb_json(path)
            node, = [n for n in exported["nodes"] if "mesh" in n]
            expected = pivot if part == "rotor" else (0.0, 0.0, 0.0)
            if max(abs(a-b) for a, b in zip(node.get("translation", [0, 0, 0]), expected)) > 1e-5:
                raise ValueError(f"{path.name}: exported node is not at the expected pivot")
            for primitive in exported["meshes"][node["mesh"]]["primitives"]:
                if not {"COLOR_0", "TEXCOORD_0"} <= primitive["attributes"].keys():
                    raise ValueError(f"{path.name}: export lost weather masks or UVs")
                if "baseColorTexture" not in exported["materials"][primitive["material"]]["pbrMetallicRoughness"]:
                    raise ValueError(f"{path.name}: export lost a kit base-colour texture")
            row[part] = {"file": path.name, "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
                         "triangles_source": arch_kit.tris(geom), "materials": used}
            bpy.data.objects.remove(obj, do_unlink=True)
        report["lods"].append(row)
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--spec", type=Path, required=True, help="resolved arch plan")
    parser.add_argument("--input", type=Path, required=True, help="installed model library")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:])
    run(args.spec, args.input, args.out)
