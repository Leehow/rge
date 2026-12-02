# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 the AGF/RGE authors.
#
# Blender job `reference-render` (docs/12 §9.4): path-trace an exported engine view with Cycles
# as a physically based reference for the real-time renderer.
#
# Runs inside Blender (bpy), as a separate process started by `agf blender`; the engine never
# imports this file (ADR-032). Contract:
#   blender -b --factory-startup --python reference-render.py -- --spec in/job.json --out out/
# in/job.json: {"params": {...}, "inputs": {"scene.glb": "scene.glb", "view.json": "view.json"}}
# (input paths relative to the spec's directory). Outputs in out/:
#   cycles_radiance.pfm  RGB radiance in engine units (sun = lux / 10000, Lambert albedo / pi)
#   depth.pfm            Cycles Z (1e10 = no hit), normal.pfm (world normals, engine axes),
#   albedo.pfm           diffuse colour pass, sun_direct.pfm (sun-only direct diffuse light),
#   reference.exr        multilayer EXR of the main render, preview_agx.png (Blender AgX view at
#                        the engine's exposure, for people), report.json
#
# Engine axes are glTF axes (Y up); Blender is Z up: engine (x, y, z) -> Blender (x, -z, y).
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
WARN = []


def args():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    p = argparse.ArgumentParser()
    p.add_argument("--spec", required=True)
    p.add_argument("--out", required=True)
    return p.parse_args(argv)


def to_b(v):
    return Vector((v[0], -v[2], v[1]))


def to_engine(arr):
    """Blender-axes vectors (..., 3) -> engine axes."""
    return np.stack([arr[..., 0], arr[..., 2], -arr[..., 1]], axis=-1)


def write_pfm(path, img):
    """img: (H, W, 3) or (H, W) float32, row 0 = top. PFM stores rows bottom to top."""
    img = np.ascontiguousarray(np.flipud(img).astype("<f4"))
    h, w = img.shape[:2]
    kind = b"PF" if img.ndim == 3 else b"Pf"
    with open(path, "wb") as f:
        f.write(kind + b"\n%d %d\n-1.0\n" % (w, h))
        f.write(img.tobytes())


def read_exr(path):
    """Multilayer EXR -> {channel name: (H, W) float32}, row 0 = top."""
    import OpenImageIO as oiio
    inp = oiio.ImageInput.open(path)
    if inp is None:
        raise RuntimeError("cannot open %s: %s" % (path, oiio.geterror()))
    spec = inp.spec()
    px = inp.read_image(0, 0, 0, spec.nchannels, oiio.FLOAT)
    inp.close()
    px = np.asarray(px, dtype=np.float32).reshape(spec.height, spec.width, spec.nchannels)
    return {name: px[:, :, i] for i, name in enumerate(spec.channelnames)}


def channel(ch, suffix_options):
    for name, data in ch.items():
        for s in suffix_options:
            if name.endswith(s):
                return data
    raise KeyError("no channel ending in %s (have %s)" % (suffix_options, sorted(ch)[:40]))


def rgb(ch, pass_name):
    return np.stack([channel(ch, ["%s.%s" % (pass_name, c)]) for c in "RGB"], axis=-1)


def xyz(ch, pass_name):
    return np.stack([channel(ch, ["%s.%s" % (pass_name, c)]) for c in "XYZ"], axis=-1)


def setup_device(want):
    prefs = bpy.context.preferences.addons["cycles"].preferences
    scene = bpy.context.scene
    if want == "GPU":
        for kind in ("OPTIX", "CUDA"):
            try:
                prefs.compute_device_type = kind
                prefs.get_devices()
            except Exception:  # noqa: BLE001 - try the next backend
                continue
            devs = [d for d in prefs.devices if d.type == kind]
            if devs:
                for d in prefs.devices:
                    d.use = d.type == kind
                scene.cycles.device = "GPU"
                return {"device": "GPU", "backend": kind, "names": [d.name for d in devs]}
        WARN.append("no OptiX/CUDA device: rendering on the CPU")
    scene.cycles.device = "CPU"
    return {"device": "CPU", "backend": "CPU", "names": []}


def look_at(obj, eye, target):
    d = (target - eye).normalized()
    obj.location = eye
    obj.rotation_mode = "QUATERNION"
    obj.rotation_quaternion = d.to_track_quat("-Z", "Y")


def set_format(s, fmt):
    """Image format across Blender versions: 4.x has file_format OPEN_EXR_MULTILAYER; 5.x
    selects multilayer through media_type = MULTI_LAYER_IMAGE with file_format OPEN_EXR."""
    if hasattr(s, "media_type"):
        s.media_type = "MULTI_LAYER_IMAGE" if fmt == "OPEN_EXR_MULTILAYER" else "IMAGE"
        if fmt == "OPEN_EXR_MULTILAYER":
            fmt = "OPEN_EXR"
    s.file_format = fmt


def sky_model(node):
    """Single-scattering physical sky: NISHITA up to 4.x; later builds rename it."""
    items = [i.identifier for i in node.bl_rna.properties["sky_type"].enum_items]
    for want in ("NISHITA", "SINGLE_SCATTERING"):
        if want in items:
            return want
    raise RuntimeError("no single-scattering sky model in %s" % items)


def render_to(path, samples, denoise, fmt="OPEN_EXR_MULTILAYER"):
    sc = bpy.context.scene
    sc.cycles.samples = samples
    sc.cycles.use_denoising = denoise
    s = sc.render.image_settings
    set_format(s, fmt)
    if fmt.startswith("OPEN_EXR"):
        s.color_depth = "32"
        s.exr_codec = "ZIP"
    sc.render.filepath = path
    t = time.time()
    bpy.ops.render.render(write_still=True)
    return time.time() - t


def world_sky(strength, elevation, rotation, disc):
    w = bpy.context.scene.world or bpy.data.worlds.new("World")
    bpy.context.scene.world = w
    w.use_nodes = True
    nt = w.node_tree
    nt.nodes.clear()
    sky = nt.nodes.new("ShaderNodeTexSky")
    sky.sky_type = sky_model(sky)
    sky.sun_disc = disc
    sky.sun_elevation = elevation
    sky.sun_rotation = rotation
    sky.altitude = 0.0
    bg = nt.nodes.new("ShaderNodeBackground")
    bg.inputs["Strength"].default_value = strength
    out = nt.nodes.new("ShaderNodeOutputWorld")
    nt.links.new(sky.outputs["Color"], bg.inputs["Color"])
    nt.links.new(bg.outputs["Background"], out.inputs["Surface"])
    return sky, bg


def marker(name, direction, colour):
    """Small emissive sphere 1 km away in `direction` (Blender axes), for the sky probe."""
    bpy.ops.mesh.primitive_uv_sphere_add(radius=25.0, location=Vector(direction).normalized() * 1000.0)
    o = bpy.context.active_object
    o.name = name
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    nt = m.node_tree
    nt.nodes.clear()
    em = nt.nodes.new("ShaderNodeEmission")
    em.inputs["Color"].default_value = (*colour, 1.0)
    em.inputs["Strength"].default_value = 50.0
    outn = nt.nodes.new("ShaderNodeOutputMaterial")
    nt.links.new(em.outputs["Emission"], outn.inputs["Surface"])
    o.data.materials.append(m)
    return o


def sky_sun_azimuth(tmp, rotation, elevation):
    """Azimuth (radians, from +X toward +Y, Blender axes) where Nishita puts its sun for
    `sun_rotation`. Measured, not assumed: a small equirectangular render with a red marker at
    +X and a green one at +Y (both 20 deg up); longitude is linear in the image column, so the
    sun's azimuth follows from its column relative to the two markers."""
    sc = bpy.context.scene
    world_sky(1.0, elevation, rotation, True)
    hidden = [o for o in sc.objects if not o.hide_render]
    for o in hidden:
        o.hide_render = True
    up = math.tan(math.radians(20))
    mx = marker("probe_px", (1, 0, up), (1, 0, 0))
    my = marker("probe_py", (0, 1, up), (0, 1, 0))
    cam_data = bpy.data.cameras.new("probe_cam")
    cam_data.type = "PANO"
    try:
        cam_data.panorama_type = "EQUIRECTANGULAR"
    except AttributeError:
        cam_data.cycles.panorama_type = "EQUIRECTANGULAR"
    cam = bpy.data.objects.new("probe_cam", cam_data)
    sc.collection.objects.link(cam)
    cam.rotation_euler = (math.pi / 2, 0.0, 0.0)
    prev = (sc.camera, sc.render.resolution_x, sc.render.resolution_y)
    sc.camera = cam
    sc.render.resolution_x, sc.render.resolution_y = 1440, 720
    path = os.path.join(tmp, "sky_probe.exr")
    render_to(path, 4, False, "OPEN_EXR")
    sc.camera, sc.render.resolution_x, sc.render.resolution_y = prev
    for o in (cam, mx, my):
        bpy.data.objects.remove(o)
    for o in hidden:
        o.hide_render = False
    ch = read_exr(path)
    r, g, b = (channel(ch, [c]) for c in ("R", "G", "B"))
    h, w = r.shape
    col = lambda img: (np.unravel_index(np.argmax(img), img.shape)[1] + 0.5) / w  # noqa: E731
    u_s = col(r + g + b)
    u_x = col(r - g - b)
    u_y = col(g - r - b)
    span = (u_y - u_x) % 1.0
    sign = 1.0 if span < 0.5 else -1.0
    if abs(min(span, 1.0 - span) - 0.25) > 0.02:
        WARN.append("sky probe markers not 90 deg apart (span %.3f)" % span)
    du = (u_s - u_x) % 1.0
    return sign * du * 2 * math.pi


def disc_irradiance(tmp, rotation, elevation, sun_b):
    """Irradiance (Blender units, world strength 1) of the Nishita sun disc on a surface facing
    it: (disc on - disc off) radiance of a white Lambert plane times pi."""
    sc = bpy.context.scene
    hidden = [o for o in sc.objects if not o.hide_render]
    for o in hidden:
        o.hide_render = True
    bpy.ops.mesh.primitive_plane_add(size=2.0)
    plane = bpy.context.active_object
    plane.rotation_mode = "QUATERNION"
    plane.rotation_quaternion = sun_b.to_track_quat("Z", "Y")
    plane.location = (0.0, 0.0, 5000.0)
    mat = bpy.data.materials.new("calib_white")
    mat.use_nodes = True
    bsdf = mat.node_tree.nodes.get("Principled BSDF")
    bsdf.inputs["Base Color"].default_value = (1, 1, 1, 1)
    bsdf.inputs["Roughness"].default_value = 1.0
    for name in ("Specular IOR Level", "Specular"):
        if name in bsdf.inputs:
            bsdf.inputs[name].default_value = 0.0
    plane.data.materials.append(mat)
    cam_data = bpy.data.cameras.new("calib_cam")
    cam_data.type = "ORTHO"
    cam_data.ortho_scale = 0.5
    cam = bpy.data.objects.new("calib_cam", cam_data)
    sc.collection.objects.link(cam)
    look_at(cam, plane.location + sun_b * 3.0, plane.location)
    prev = (sc.camera, sc.render.resolution_x, sc.render.resolution_y)
    sc.camera = cam
    sc.render.resolution_x = sc.render.resolution_y = 16
    vals = []
    for disc in (True, False):
        world_sky(1.0, elevation, rotation, disc)
        p = os.path.join(tmp, "disc_%d.exr" % disc)
        render_to(p, 512, False, "OPEN_EXR")
        ch = read_exr(p)
        vals.append(float(np.mean(0.2126 * channel(ch, ["R"]) + 0.7152 * channel(ch, ["G"]) + 0.0722 * channel(ch, ["B"]))))
    sc.camera, sc.render.resolution_x, sc.render.resolution_y = prev
    bpy.data.objects.remove(cam)
    bpy.data.objects.remove(plane)
    for o in hidden:
        o.hide_render = False
    return math.pi * (vals[0] - vals[1]), vals


def fix_terrain_materials():
    """glTF COLOR_0 on `agf_terrain` is the per-vertex albedo: wire it into Base Color."""
    fixed = 0
    for obj in bpy.data.objects:
        if obj.type != "MESH":
            continue
        attrs = getattr(obj.data, "color_attributes", None)
        for slot in obj.material_slots:
            m = slot.material
            if not m or not m.name.startswith("agf_terrain") or not m.use_nodes:
                continue
            if not attrs or len(attrs) == 0:
                WARN.append("terrain mesh %s has no colour attribute; flat white albedo" % obj.name)
                continue
            nt = m.node_tree
            bsdf = next((n for n in nt.nodes if n.type == "BSDF_PRINCIPLED"), None)
            if bsdf is None:
                continue
            for link in list(bsdf.inputs["Base Color"].links):
                nt.links.remove(link)
            node = nt.nodes.new("ShaderNodeVertexColor")
            node.layer_name = attrs[0].name
            nt.links.new(node.outputs["Color"], bsdf.inputs["Base Color"])
            fixed += 1
    return fixed


def ball(name, centre_e, radius, albedo, index):
    bpy.ops.mesh.primitive_uv_sphere_add(segments=96, ring_count=48, radius=radius, location=to_b(centre_e))
    o = bpy.context.active_object
    o.name = name
    bpy.ops.object.shade_smooth()
    o.pass_index = index
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes.get("Principled BSDF")
    b.inputs["Base Color"].default_value = (albedo, albedo, albedo, 1.0)
    b.inputs["Roughness"].default_value = 0.9
    b.inputs["Metallic"].default_value = 0.0
    o.data.materials.append(m)
    o.hide_render = True
    return o


def ball_reading(rad, normal_e, index, idx, cam_obj, fov_y, sun_e):
    """Lit (n.l > 0.7) / shadow (n.l < -0.25) mean luminance of one ball, rim excluded
    (n.v < 0.35), matching the engine's lighting_lint."""
    h, w = idx.shape
    ys, xs = np.mgrid[0:h, 0:w]
    t = math.tan(fov_y / 2)
    dx = ((xs + 0.5) / w * 2 - 1) * t * w / h
    dy = (1 - (ys + 0.5) / h * 2) * t
    m = cam_obj.matrix_world.to_3x3()
    rx, ry, rz = (np.array(m.col[i]) for i in range(3))
    dirs = dx[..., None] * rx + dy[..., None] * ry - rz
    dirs /= np.linalg.norm(dirs, axis=-1, keepdims=True)
    view_e = to_engine(-dirs)
    sel = np.abs(idx - index) < 0.01
    n = normal_e
    ndv = np.sum(n * view_e, axis=-1)
    ndl = np.sum(n * np.asarray(sun_e), axis=-1)
    lum = 0.2126 * rad[..., 0] + 0.7152 * rad[..., 1] + 0.0722 * rad[..., 2]
    ok = sel & (ndv >= 0.35)
    lit = ok & (ndl > 0.7)
    sh = ok & (ndl < -0.25)
    out = {"pixels": int(sel.sum()), "lit_px": int(lit.sum()), "shadow_px": int(sh.sum())}
    if lit.sum() and sh.sum():
        out["lit"] = float(lum[lit].mean())
        out["shadow"] = float(lum[sh].mean())
        out["key_to_fill"] = out["lit"] / max(out["shadow"], 1e-9)
    return out


def main():
    a = args()
    spec = json.load(open(a.spec))
    base = os.path.dirname(os.path.abspath(a.spec))
    out = os.path.abspath(a.out)
    os.makedirs(out, exist_ok=True)
    tmp = os.path.join(out, "_tmp")
    os.makedirs(tmp, exist_ok=True)
    P = spec.get("params", {})
    inputs = {k: os.path.join(base, v) for k, v in spec["inputs"].items()}
    view = json.load(open(inputs["view.json"]))
    W, H = P.get("size", [view["camera"]["width"], view["camera"]["height"]])

    bpy.ops.wm.read_factory_settings(use_empty=True)
    sc = bpy.context.scene
    sc.render.engine = "CYCLES"
    dev = setup_device(P.get("device", "GPU"))
    sc.render.resolution_x, sc.render.resolution_y = W, H
    sc.render.resolution_percentage = 100
    sc.cycles.seed = int(P.get("seed", 1))
    sc.cycles.use_adaptive_sampling = True
    sc.cycles.adaptive_threshold = float(P.get("adaptive_threshold", 0.01))
    sc.cycles.max_bounces = int(P.get("max_bounces", 8))
    sc.cycles.diffuse_bounces = int(P.get("diffuse_bounces", 4))
    sc.cycles.glossy_bounces = int(P.get("glossy_bounces", 4))
    sc.cycles.transparent_max_bounces = 32
    sc.cycles.sample_clamp_indirect = float(P.get("clamp_indirect", 0.0))
    try:
        sc.cycles.denoiser = "OPENIMAGEDENOISE"
    except TypeError:
        pass
    sc.render.film_transparent = False
    sc.view_settings.view_transform = "Standard"
    sc.view_settings.exposure = 0.0

    t = time.time()
    bpy.ops.import_scene.gltf(filepath=inputs["scene.glb"])
    import_s = time.time() - t
    n_obj = len([o for o in sc.objects if o.type == "MESH"])
    terrain_fixed = fix_terrain_materials()

    cam_v = view["camera"]
    eye, target = to_b(cam_v["eye"]), to_b(cam_v["target"])
    cd = bpy.data.cameras.new("agf_camera")
    cd.sensor_fit = "VERTICAL"
    cd.angle_y = cam_v["fov_y_rad"]
    cd.clip_start, cd.clip_end = cam_v["clip_m"][0], cam_v["clip_m"][1]
    cam = bpy.data.objects.new("agf_camera", cd)
    sc.collection.objects.link(cam)
    look_at(cam, eye, target)
    sc.camera = cam

    sun_v = view["sun"]
    toward_e = np.array(sun_v["toward"], dtype=np.float64)
    toward_e /= np.linalg.norm(toward_e)
    sun_b = to_b(toward_e).normalized()
    col = sun_v.get("color_linear", [1, 1, 1])
    cmax = max(col) or 1.0
    E = float(sun_v["irradiance_engine_units"]) * cmax
    ld = bpy.data.lights.new("agf_sun", "SUN")
    ld.energy = E
    ld.color = [c / cmax for c in col]
    ld.angle = math.radians(float(P.get("sun_angle_deg", 0.545)))
    sun = bpy.data.objects.new("agf_sun", ld)
    sc.collection.objects.link(sun)
    sun.rotation_mode = "QUATERNION"
    sun.rotation_quaternion = (-sun_b).to_track_quat("-Z", "Y")

    # Physical sky: find Nishita's rotation convention, then scale the dome so that its own sun
    # disc would deliver the engine's key irradiance (sky:sun ratio stays physical).
    elevation = math.asin(max(min(sun_b.z, 1.0), -1.0))
    sky_cfg = P.get("sky", {"model": "nishita"})
    sky_report = {"model": sky_cfg.get("model", "nishita")}
    if sky_report["model"] == "nishita":
        target_az = math.atan2(sun_b.y, sun_b.x)
        a0 = sky_sun_azimuth(tmp, 0.0, elevation)
        a1 = sky_sun_azimuth(tmp, math.pi / 2, elevation)
        sign = 1.0 if math.sin(a1 - a0) > 0 else -1.0
        rotation = sign * (target_az - a0)
        rotation = math.atan2(math.sin(rotation), math.cos(rotation))
        got = sky_sun_azimuth(tmp, rotation, elevation)
        err = abs(math.degrees(math.atan2(math.sin(got - target_az), math.cos(got - target_az))))
        X, raw = disc_irradiance(tmp, rotation, elevation, sun_b)
        strength = E / X if X > 0 else 1.0
        world_sky(strength, elevation, rotation, False)
        if err > 2.0:
            WARN.append("Nishita sun azimuth off by %.2f deg after calibration" % err)
        sky_report.update({
            "blender_sky_type": bpy.context.scene.world.node_tree.nodes["Sky Texture"].sky_type,
            "sun_elevation_deg": math.degrees(elevation), "sun_rotation_rad": rotation,
            "azimuth_check_error_deg": err, "azimuth_rotation_sign": sign, "azimuth_at_rotation_0_rad": a0, "disc_irradiance_at_strength_1": X,
            "plane_radiance_disc_on_off": raw, "dome_strength": strength,
            "sun_disc_in_dome": False,
            "note": "dome = Nishita (air 1, dust 1, ozone 1, altitude 0) without its disc, scaled so its "
                    "disc irradiance equals the engine key; the direct sun is the sun lamp",
        })
    else:  # engine colours as a flat two-colour approximation (diagnostic only)
        world_sky(1.0, elevation, 0.0, False)
        sky_report["note"] = "unsupported sky model, Nishita at strength 1"
        WARN.append("sky model %s not implemented; Nishita strength 1" % sky_report["model"])

    balls = []
    for b in view.get("balls", []):
        balls.append(ball(b["name"], b["centre"], b["radius_m"], b["albedo"], b["pass_index"]))

    vl = sc.view_layers[0]
    vl.use_pass_z = True
    vl.use_pass_normal = True
    vl.use_pass_diffuse_color = True
    vl.use_pass_object_index = True

    samples = int(P.get("samples", 512))
    exr = os.path.join(out, "reference.exr")
    main_s = render_to(exr, samples, bool(P.get("denoise", True)))
    # Human preview with Blender's own AgX at the engine's exposure (the comparison uses the
    # engine's tone path on the PFM instead).
    exp = view["exposure"]
    total = float(exp.get("scene_factor", 1.0)) * float(exp.get("post_exposure", 1.0))
    sc.view_settings.view_transform = "AgX"
    sc.view_settings.exposure = math.log2(max(total, 1e-9))
    set_format(sc.render.image_settings, "PNG")
    sc.render.image_settings.color_depth = "8"
    bpy.data.images["Render Result"].save_render(os.path.join(out, "preview_agx.png"))
    sc.view_settings.view_transform = "Standard"
    sc.view_settings.exposure = 0.0
    ch = read_exr(exr)
    rad = rgb(ch, "Combined")
    depth = channel(ch, ["Depth.Z", ".Z"])
    normal_e = to_engine(xyz(ch, "Normal"))
    write_pfm(os.path.join(out, "cycles_radiance.pfm"), rad)
    write_pfm(os.path.join(out, "depth.pfm"), depth)
    write_pfm(os.path.join(out, "normal.pfm"), normal_e)
    write_pfm(os.path.join(out, "albedo.pfm"), rgb(ch, "DiffCol"))

    # Sun-only direct diffuse (shadow shape): no world light, no bounces.
    bg = sc.world.node_tree.nodes.get("Background")
    keep = bg.inputs["Strength"].default_value
    bg.inputs["Strength"].default_value = 0.0
    keep_bounces = sc.cycles.max_bounces
    sc.cycles.max_bounces = 0
    vl.use_pass_diffuse_direct = True
    sun_exr = os.path.join(tmp, "sun.exr")
    sun_s = render_to(sun_exr, int(P.get("sun_samples", 64)), False)
    write_pfm(os.path.join(out, "sun_direct.pfm"), rgb(read_exr(sun_exr), "DiffDir"))
    bg.inputs["Strength"].default_value = keep
    sc.cycles.max_bounces = keep_bounces
    vl.use_pass_diffuse_direct = False

    ball_report = {}
    calib_s = 0.0
    if balls:
        for o in balls:
            o.hide_render = False
        calib_exr = os.path.join(out, "calib.exr")
        calib_s = render_to(calib_exr, int(P.get("calib_samples", 256)), True)
        cch = read_exr(calib_exr)
        crad = rgb(cch, "Combined")
        cn = to_engine(xyz(cch, "Normal"))
        idx = channel(cch, ["IndexOB.X", "IndexOB.V", "IndexOB"])
        for b in view["balls"]:
            key = b["name"].replace("calib-", "")
            ball_report[key] = ball_reading(crad, cn, b["pass_index"], idx, cam, cam_v["fov_y_rad"], toward_e)
        for o in balls:
            o.hide_render = True

    for f in os.listdir(tmp):
        os.remove(os.path.join(tmp, f))
    os.rmdir(tmp)
    report = {
        "ok": True,
        "job": "reference-render",
        "blender": bpy.app.version_string,
        "device": dev,
        "size": [W, H],
        "samples": samples,
        "adaptive_threshold": sc.cycles.adaptive_threshold,
        "denoise": bool(P.get("denoise", True)),
        "bounces": {"max": keep_bounces, "diffuse": sc.cycles.diffuse_bounces, "glossy": sc.cycles.glossy_bounces},
        "imported_mesh_objects": n_obj,
        "terrain_materials_wired": terrain_fixed,
        "sun": {"irradiance_engine_units": E, "color": list(ld.color), "angle_deg": math.degrees(ld.angle), "toward_engine": toward_e.tolist()},
        "sky": sky_report,
        "balls": ball_report,
        "units": "radiance in engine units: sun lamp strength = engine direct-sun radiance (lux / 10000)",
        "seconds": {"import": import_s, "main": main_s, "sun_only": sun_s, "calib": calib_s, "total": time.time() - T0},
        "warnings": WARN,
        "files": sorted(os.listdir(out)) + ["report.json"],
    }
    with open(os.path.join(out, "report.json"), "w") as f:
        json.dump(report, f, indent=2)
    print("agf reference-render: ok in %.1f s" % (time.time() - T0))


try:
    main()
except Exception as e:  # noqa: BLE001 - report and fail the process
    import traceback
    traceback.print_exc()
    sys.exit(3)
