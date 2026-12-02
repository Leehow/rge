//! Composition lint on the GPU frame (`agf scene-gate`, docs/08 §8.3k).
//!
//! The id/depth pass is built from the renderer's own prepass: the frame's prepass depth, plus
//! one prepass-only redraw per class (terrain alone, subject, anchor, foliage). A pixel belongs
//! to a class when that class's redraw reproduces the frame depth in front of the bare terrain.
//! Water is not in the prepass, so pixels whose ground lies below the water level become water
//! at the plane's depth. Luminance comes from the captured final image. The class buffer is
//! measured at a quarter of the render size.
use crate::outdoor_world::RivervaleWorld;
use crate::scene_gate::GateCamera;
use agf_assets::composition::{self, CompositionDesc, Frame, PixelClass};
use agf_core::{Mode, Scene, Shape};
use agf_render::Renderer;
use anyhow::Result;
use glam::Vec3;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

fn shape_class(s: &Shape, desc: &CompositionDesc) -> PixelClass {
    if let Some(id) = &s.object {
        if composition::matches(&desc.anchor, id) {
            return PixelClass::Anchor;
        }
        if composition::matches(&desc.subject, id) {
            return PixelClass::Subject;
        }
    }
    match &s.placement.mesh {
        Some(m) if m.parts.iter().any(|p| p.material.foliage || p.material.impostor > 0) => PixelClass::Foliage,
        _ => PixelClass::Other,
    }
}

/// sRGB8 -> linear luminance.
fn luminance(px: &[u8]) -> f32 {
    let lin = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(px[0]) + 0.7152 * lin(px[1]) + 0.0722 * lin(px[2])
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate(
    renderer: &mut Renderer,
    world: &RivervaleWorld,
    cam: &GateCamera,
    desc: &CompositionDesc,
    clip: (f32, f32),
    size: [u32; 2],
    out: &Path,
) -> Result<Value> {
    let Some((full, rsize)) = renderer.read_prepass_depth(clip.0, clip.1)? else {
        return Ok(json!({"status": "not_run", "reason": "frame drew no prepass (realism features off)"}));
    };
    let cap = renderer.capture()?;
    let viewport = [0, 0, size[0], size[1]];
    // Prepass-only redraws per class, each over the bare terrain.
    let mut depth_of = |keep: &dyn Fn(&Shape) -> bool| -> Result<Vec<f32>> {
        let shapes: Vec<Shape> = world.scene.shapes.iter().filter(|s| keep(s)).cloned().collect();
        let scene = Scene { visibility: None, bounds: world.scene.bounds, shapes: Arc::from(shapes) };
        let ticket = renderer.draw(&scene, Mode::Diorama, viewport, false, None, None)?;
        renderer.gpu.wait(ticket)?;
        Ok(renderer.read_prepass_depth(clip.0, clip.1)?.map(|d| d.0).unwrap_or_default())
    };
    let terrain = depth_of(&|_| false)?;
    let subject = depth_of(&|s| shape_class(s, desc) == PixelClass::Subject)?;
    let anchor = if desc.anchor.is_empty() { Vec::new() } else { depth_of(&|s| shape_class(s, desc) == PixelClass::Anchor)? };
    let foliage = depth_of(&|s| shape_class(s, desc) == PixelClass::Foliage)?;
    let water_level = world.look.as_ref().map_or(world.outdoor.water.level, |l| l.water_level);
    let (aw, ah) = ((rsize[0] / 4).max(1), (rsize[1] / 4).max(1));
    let vp = crate::shot_proxy::view_proj(cam, rsize, clip.0, clip.1);
    let inv = vp.inverse();
    let eye = Vec3::from(cam.eye);
    let fwd = (Vec3::from(cam.target) - eye).normalize();
    let mut class = Vec::with_capacity((aw * ah) as usize);
    let mut depth = Vec::with_capacity((aw * ah) as usize);
    let mut lum = Vec::with_capacity((aw * ah) as usize);
    let same = |a: f32, b: f32| (a - b).abs() <= 0.003 * b.min(a).max(1.0) + 0.05;
    for y in 0..ah {
        for x in 0..aw {
            let (sx, sy) = (x * 4 + 2, y * 4 + 2);
            let i = (sy.min(rsize[1] - 1) * rsize[0] + sx.min(rsize[0] - 1)) as usize;
            let d = full[i];
            let front = |v: &Vec<f32>| v.get(i).is_some_and(|&c| same(c, d) && c.is_finite() && !same(c, terrain[i]) && c < terrain[i]);
            let (mut c, mut dd) = if !d.is_finite() || d >= clip.1 * 0.98 {
                (PixelClass::Sky, f32::INFINITY)
            } else if front(&subject) {
                (PixelClass::Subject, d)
            } else if !anchor.is_empty() && front(&anchor) {
                (PixelClass::Anchor, d)
            } else if front(&foliage) {
                (PixelClass::Foliage, d)
            } else if same(terrain[i], d) {
                (PixelClass::Terrain, d)
            } else {
                (PixelClass::Other, d)
            };
            // Terrain under the water plane reads as water at the plane's depth.
            let ndc = [(sx as f32 + 0.5) / rsize[0] as f32 * 2.0 - 1.0, 1.0 - (sy as f32 + 0.5) / rsize[1] as f32 * 2.0];
            let dir = (inv.project_point3(Vec3::new(ndc[0], ndc[1], 1.0)) - eye).normalize();
            let cos = dir.dot(fwd).max(1e-3);
            if dir.y < 0.0 && matches!(c, PixelClass::Terrain | PixelClass::Sky) {
                let t_water = (water_level - eye.y) / dir.y;
                if t_water > 0.0 && t_water * cos < dd {
                    c = PixelClass::Water;
                    dd = t_water * cos;
                }
            }
            class.push(c);
            depth.push(dd);
            // Luminance from the output image at the same relative position.
            let ox = ((sx as f64 / rsize[0] as f64) * cap.size[0] as f64) as usize;
            let oy = ((sy as f64 / rsize[1] as f64) * cap.size[1] as f64) as usize;
            let o = (oy.min(cap.size[1] as usize - 1) * cap.size[0] as usize + ox.min(cap.size[0] as usize - 1)) * 4;
            lum.push(luminance(&cap.pixels[o..o + 4]));
        }
    }
    let frame = Frame { width: aw, height: ah, class, depth, luminance: Some(lum), horizon: crate::shot_proxy::horizon_fraction(cam) };
    let report = composition::evaluate(&frame, desc);
    let png = out.join(format!("{}-composition.png", cam.name));
    crate::shot_proxy::class_image(&frame).save(&png)?;
    Ok(json!({
        "status": "measured",
        "path": "gpu_prepass_depth+class_redraws",
        "analysis_size": [aw, ah],
        "report": report,
        "class_png": png.display().to_string(),
    }))
}
