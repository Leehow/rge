//! CPU rasterizer for `rge_ui::DisplayList` (tiny-skia).
//!
//! Purpose: let agents and CI see a UI without a GPU (cloud containers, review loops). It aims to
//! be close to `agf-render::ui`, not pixel-identical: shadows are box-blurred, backdrop blur and
//! custom WGSL effects are skipped, nine-slice images are stretched. The GPU path stays the
//! reference for final captures.

use anyhow::{Context, Result};
use rge_ui::{Color, DrawCommand, ImageFit, Radius, Rect, UiEngine};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tiny_skia as sk;

pub struct RasterOptions {
    /// Image used to fill `<Viewport>` nodes (cover-fit). `None` draws a neutral placeholder.
    pub viewport_image: Option<PathBuf>,
    pub background: Color,
}

impl Default for RasterOptions {
    fn default() -> Self {
        Self {
            viewport_image: None,
            background: Color::rgba(0.1, 0.1, 0.1, 1.),
        }
    }
}

fn col(c: Color) -> sk::Color {
    sk::Color::from_rgba(c.r.clamp(0., 1.), c.g.clamp(0., 1.), c.b.clamp(0., 1.), c.a.clamp(0., 1.))
        .unwrap_or(sk::Color::TRANSPARENT)
}

fn rrect_path(r: Rect, rad: Radius, s: f32) -> Option<sk::Path> {
    let (x, y, w, h) = (r.x * s, r.y * s, r.w * s, r.h * s);
    if w <= 0. || h <= 0. {
        return None;
    }
    let lim = 0.5 * w.min(h);
    let [tl, tr, br, bl] = rad.0.map(|v| (v * s).clamp(0., lim));
    let k = 0.552_284_8_f32;
    let mut pb = sk::PathBuilder::new();
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    if tr > 0. {
        pb.cubic_to(x + w - tr + tr * k, y, x + w, y + tr - tr * k, x + w, y + tr);
    }
    pb.line_to(x + w, y + h - br);
    if br > 0. {
        pb.cubic_to(x + w, y + h - br + br * k, x + w - br + br * k, y + h, x + w - br, y + h);
    }
    pb.line_to(x + bl, y + h);
    if bl > 0. {
        pb.cubic_to(x + bl - bl * k, y + h, x, y + h - bl + bl * k, x, y + h - bl);
    }
    pb.line_to(x, y + tl);
    if tl > 0. {
        pb.cubic_to(x, y + tl - tl * k, x + tl - tl * k, y, x + tl, y);
    }
    pb.close();
    pb.finish()
}

fn shrink(r: Rect, d: f32) -> Rect {
    Rect::new(r.x + d, r.y + d, (r.w - 2. * d).max(0.), (r.h - 2. * d).max(0.))
}

fn shrink_radius(rad: Radius, d: f32) -> Radius {
    Radius(rad.0.map(|v| (v - d).max(0.)))
}

struct Ctx<'a> {
    pix: sk::Pixmap,
    scale: f32,
    clips: Vec<sk::Mask>,
    images: HashMap<String, Option<sk::Pixmap>>,
    engine: &'a UiEngine,
    viewport_img: Option<sk::Pixmap>,
}

impl Ctx<'_> {
    fn mask(&self) -> Option<&sk::Mask> {
        self.clips.last()
    }

    fn fill(&mut self, path: &sk::Path, paint: &sk::Paint) {
        let m = self.clips.last();
        self.pix
            .fill_path(path, paint, sk::FillRule::Winding, sk::Transform::identity(), m);
    }

    fn quad(&mut self, rect: Rect, radius: Radius, color: Color, grad: Option<(Color, f32)>, bw: f32, bc: Color) {
        let s = self.scale;
        if let Some(path) = rrect_path(rect, radius, s) {
            let mut paint = sk::Paint {
                anti_alias: true,
                ..Default::default()
            };
            match grad {
                Some((to, angle)) => {
                    // angle 90 = top→bottom (matches the WGSL convention used by the GPU renderer).
                    let a = angle.to_radians();
                    let (dx, dy) = (a.cos(), a.sin());
                    let cx = (rect.x + rect.w * 0.5) * s;
                    let cy = (rect.y + rect.h * 0.5) * s;
                    let half = 0.5 * ((rect.w * dx).abs() + (rect.h * dy).abs()) * s;
                    let shader = sk::LinearGradient::new(
                        sk::Point::from_xy(cx - dx * half, cy - dy * half),
                        sk::Point::from_xy(cx + dx * half, cy + dy * half),
                        vec![sk::GradientStop::new(0., col(color)), sk::GradientStop::new(1., col(to))],
                        sk::SpreadMode::Pad,
                        sk::Transform::identity(),
                    );
                    paint.shader = shader.unwrap_or(sk::Shader::SolidColor(col(color)));
                }
                None => paint.set_color(col(color)),
            }
            if color.a > 0.001 || grad.is_some_and(|(t, _)| t.a > 0.001) {
                self.fill(&path, &paint);
            }
        }
        if bw > 0. && bc.a > 0.001 {
            // Border drawn inside the rect, like the SDF quad.
            let inner = shrink(rect, bw * 0.5);
            if let Some(path) = rrect_path(inner, shrink_radius(radius, bw * 0.5), s) {
                let mut paint = sk::Paint {
                    anti_alias: true,
                    ..Default::default()
                };
                paint.set_color(col(bc));
                let stroke = sk::Stroke {
                    width: bw * s,
                    ..Default::default()
                };
                let m = self.clips.last();
                self.pix
                    .stroke_path(&path, &paint, &stroke, sk::Transform::identity(), m);
            }
        }
    }

    fn shadow(&mut self, rect: Rect, radius: Radius, color: Color, offset: [f32; 2], blur: f32, spread: f32) {
        if color.a <= 0.001 {
            return;
        }
        let s = self.scale;
        let pad = (blur * 2. + spread.abs() + 2.) * s;
        let r = Rect::new(rect.x - spread + offset[0], rect.y - spread + offset[1], rect.w + spread * 2., rect.h + spread * 2.);
        let w = (r.w * s + pad * 2.).ceil().max(1.) as u32;
        let h = (r.h * s + pad * 2.).ceil().max(1.) as u32;
        let Some(mut tmp) = sk::Pixmap::new(w, h) else { return };
        let local = Rect::new(pad / s, pad / s, r.w, r.h);
        if let Some(path) = rrect_path(local, Radius(radius.0.map(|v| v + spread.max(0.))), s) {
            let mut paint = sk::Paint::default();
            paint.set_color(col(Color { a: 1., ..color }));
            paint.anti_alias = true;
            tmp.fill_path(&path, &paint, sk::FillRule::Winding, sk::Transform::identity(), None);
        }
        let sigma = (blur * 0.5 * s).max(0.);
        if sigma > 0.3 {
            box_blur(&mut tmp, sigma);
        }
        let paint = sk::PixmapPaint {
            opacity: color.a.clamp(0., 1.),
            ..Default::default()
        };
        let x = (r.x * s - pad).round() as i32;
        let y = (r.y * s - pad).round() as i32;
        let m = self.clips.last();
        self.pix
            .draw_pixmap(x, y, tmp.as_ref(), &paint, sk::Transform::identity(), m);
    }

    fn line(&mut self, p0: [f32; 2], p1: [f32; 2], thickness: f32, color: Color) {
        let s = self.scale;
        let mut pb = sk::PathBuilder::new();
        pb.move_to(p0[0] * s, p0[1] * s);
        pb.line_to(p1[0] * s, p1[1] * s);
        if let Some(path) = pb.finish() {
            let mut paint = sk::Paint::default();
            paint.set_color(col(color));
            paint.anti_alias = true;
            let stroke = sk::Stroke {
                width: thickness * s,
                line_cap: sk::LineCap::Round,
                ..Default::default()
            };
            let m = self.clips.last();
            self.pix
                .stroke_path(&path, &paint, &stroke, sk::Transform::identity(), m);
        }
    }

    fn arc(&mut self, rect: Rect, start: f32, sweep: f32, thickness: f32, color: Color, round: bool) {
        let s = self.scale;
        let cx = (rect.x + rect.w * 0.5) * s;
        let cy = (rect.y + rect.h * 0.5) * s;
        let rr = (rect.w.min(rect.h) * 0.5 - thickness * 0.5) * s;
        let steps = ((sweep.abs() / 4.).ceil() as usize).max(2);
        let mut pb = sk::PathBuilder::new();
        for i in 0..=steps {
            let a = (start + sweep * i as f32 / steps as f32).to_radians();
            let (x, y) = (cx + rr * a.cos(), cy + rr * a.sin());
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        if let Some(path) = pb.finish() {
            let mut paint = sk::Paint::default();
            paint.set_color(col(color));
            paint.anti_alias = true;
            let stroke = sk::Stroke {
                width: thickness * s,
                line_cap: if round { sk::LineCap::Round } else { sk::LineCap::Butt },
                ..Default::default()
            };
            let m = self.clips.last();
            self.pix
                .stroke_path(&path, &paint, &stroke, sk::Transform::identity(), m);
        }
    }

    fn image_pixmap(&mut self, id: &str) -> Option<&sk::Pixmap> {
        if !self.images.contains_key(id) {
            let loaded = self.engine.theme.images.get(id).and_then(|asset| {
                let p = self.engine.base_dir.join(&asset.path);
                sk::Pixmap::load_png(&p).ok()
            });
            self.images.insert(id.to_string(), loaded);
        }
        self.images.get(id).and_then(Option::as_ref)
    }

    fn blit(&mut self, img: &sk::Pixmap, src: Option<[f32; 4]>, dst: Rect, radius: Radius, fit: ImageFit, opacity: f32) {
        let s = self.scale;
        let [sx, sy, sw, sh] = src.unwrap_or([0., 0., img.width() as f32, img.height() as f32]);
        if sw <= 0. || sh <= 0. {
            return;
        }
        let (dw, dh) = (dst.w * s, dst.h * s);
        let (kx, ky) = match fit {
            ImageFit::Cover => {
                let k = (dw / sw).max(dh / sh);
                (k, k)
            }
            ImageFit::Contain => {
                let k = (dw / sw).min(dh / sh);
                (k, k)
            }
            _ => (dw / sw, dh / sh),
        };
        let ox = dst.x * s + (dw - sw * kx) * 0.5;
        let oy = dst.y * s + (dh - sh * ky) * 0.5;
        let tf = sk::Transform::from_row(kx, 0., 0., ky, ox - sx * kx, oy - sy * ky);
        let shader = sk::Pattern::new(img.as_ref(), sk::SpreadMode::Pad, sk::FilterQuality::Bilinear, opacity, tf);
        let paint = sk::Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        let clip_rect = if matches!(fit, ImageFit::Contain) {
            Rect::new(ox / s, oy / s, sw * kx / s, sh * ky / s)
        } else {
            dst
        };
        if let Some(path) = rrect_path(clip_rect, radius, s) {
            let m = self.clips.last();
            self.pix
                .fill_path(&path, &paint, sk::FillRule::Winding, sk::Transform::identity(), m);
        }
    }

    fn glyphs(&mut self, origin: [f32; 2], scale: f32, glyphs: &[rge_ui::PositionedGlyph], shadow: Option<(Color, [f32; 2])>) {
        let ox = (origin[0] * scale).round();
        let oy = (origin[1] * scale).round();
        let k = self.scale / scale;
        let passes: Vec<(Option<Color>, [f32; 2])> = match shadow {
            Some((c, off)) => vec![(Some(c), [(off[0] * scale).round(), (off[1] * scale).round()]), (None, [0., 0.])],
            None => vec![(None, [0., 0.])],
        };
        for (override_col, off) in passes {
            for g in glyphs {
                let Some(bmp) = self.engine.text.glyph_bitmap(&g.key) else { continue };
                if bmp.width == 0 || bmp.height == 0 {
                    continue;
                }
                let c = override_col.unwrap_or(g.color);
                let mut data = Vec::with_capacity((bmp.width * bmp.height * 4) as usize);
                if bmp.is_color && override_col.is_none() {
                    for px in bmp.data.as_chunks::<4>().0 {
                        let a = px[3] as f32 / 255.;
                        data.extend_from_slice(&[
                            (px[0] as f32 * a) as u8,
                            (px[1] as f32 * a) as u8,
                            (px[2] as f32 * a) as u8,
                            px[3],
                        ]);
                    }
                } else {
                    let alpha_of = |i: usize| -> u8 {
                        if bmp.is_color { bmp.data[i * 4 + 3] } else { bmp.data[i] }
                    };
                    for i in 0..(bmp.width * bmp.height) as usize {
                        let a = alpha_of(i) as f32 / 255. * c.a;
                        data.extend_from_slice(&[
                            (c.r * a * 255.) as u8,
                            (c.g * a * 255.) as u8,
                            (c.b * a * 255.) as u8,
                            (a * 255.) as u8,
                        ]);
                    }
                }
                let Some(size) = sk::IntSize::from_wh(bmp.width, bmp.height) else { continue };
                let Some(gp) = sk::Pixmap::from_vec(data, size) else { continue };
                let x = (ox + g.x + off[0]).round();
                let y = (oy + g.y + off[1]).round();
                let tf = if (k - 1.).abs() < 1e-3 {
                    sk::Transform::identity()
                } else {
                    sk::Transform::from_scale(k, k)
                };
                let m = self.clips.last();
                if (k - 1.).abs() < 1e-3 {
                    self.pix
                        .draw_pixmap(x as i32, y as i32, gp.as_ref(), &sk::PixmapPaint::default(), tf, m);
                } else {
                    self.pix.draw_pixmap(
                        (x * k) as i32,
                        (y * k) as i32,
                        gp.as_ref(),
                        &sk::PixmapPaint::default(),
                        sk::Transform::identity(),
                        m,
                    );
                }
            }
        }
    }

    fn viewport(&mut self, rect: Rect, radius: Radius) {
        if let Some(img) = self.viewport_img.take() {
            self.blit(&img, None, rect, radius, ImageFit::Cover, 1.);
            self.viewport_img = Some(img);
            return;
        }
        // Neutral placeholder: soft vertical gradient + faint grid, so layouts read as "world here".
        self.quad(rect, radius, Color::rgba(0.42, 0.47, 0.40, 1.), Some((Color::rgba(0.30, 0.33, 0.29, 1.), 90.)), 0., Color::TRANSPARENT);
        let step = 48.;
        let mut x = rect.x + step;
        while x < rect.x + rect.w {
            self.line([x, rect.y], [x, rect.y + rect.h], 1., Color::rgba(1., 1., 1., 0.05));
            x += step;
        }
        let mut y = rect.y + step;
        while y < rect.y + rect.h {
            self.line([rect.x, y], [rect.x + rect.w, y], 1., Color::rgba(1., 1., 1., 0.05));
            y += step;
        }
    }
}

/// Three-pass box blur on a premultiplied RGBA pixmap (≈ gaussian with the given sigma).
fn box_blur(p: &mut sk::Pixmap, sigma: f32) {
    let w = p.width() as usize;
    let h = p.height() as usize;
    let r = ((sigma * 3.0_f32.sqrt()).round() as usize).max(1);
    let data = p.data_mut();
    let mut buf = vec![0u8; data.len()];
    for _ in 0..3 {
        // horizontal
        for y in 0..h {
            for c in 0..4 {
                let mut acc: u32 = 0;
                let idx = |x: usize| (y * w + x) * 4 + c;
                for x in 0..=r.min(w - 1) {
                    acc += data[idx(x)] as u32;
                }
                for x in 0..w {
                    let cnt = (x + r).min(w - 1) - x.saturating_sub(r) + 1;
                    buf[idx(x)] = (acc / cnt as u32) as u8;
                    if x + r + 1 < w {
                        acc += data[idx(x + r + 1)] as u32;
                    }
                    if x >= r {
                        acc -= data[idx(x - r)] as u32;
                    }
                }
            }
        }
        // vertical
        for x in 0..w {
            for c in 0..4 {
                let mut acc: u32 = 0;
                let idx = |y: usize| (y * w + x) * 4 + c;
                for y in 0..=r.min(h - 1) {
                    acc += buf[idx(y)] as u32;
                }
                for y in 0..h {
                    let cnt = (y + r).min(h - 1) - y.saturating_sub(r) + 1;
                    data[idx(y)] = (acc / cnt as u32) as u8;
                    if y + r + 1 < h {
                        acc += buf[idx(y + r + 1)] as u32;
                    }
                    if y >= r {
                        acc -= buf[idx(y - r)] as u32;
                    }
                }
            }
        }
    }
}

/// Render the engine at `viewport` logical size and `scale` into an RGBA pixmap.
pub fn render(engine: &mut UiEngine, viewport: [f32; 2], scale: f32, opts: &RasterOptions) -> Result<sk::Pixmap> {
    let display = engine.render_frame(viewport, scale, Default::default());
    let w = (viewport[0] * scale).round() as u32;
    let h = (viewport[1] * scale).round() as u32;
    let mut pix = sk::Pixmap::new(w, h).context("allocate pixmap")?;
    pix.fill(col(opts.background));
    let viewport_img = match &opts.viewport_image {
        Some(p) => Some(sk::Pixmap::load_png(p).with_context(|| format!("load viewport image {}", p.display()))?),
        None => None,
    };
    let mut ctx = Ctx {
        pix,
        scale,
        clips: Vec::new(),
        images: HashMap::new(),
        engine,
        viewport_img,
    };
    for cmd in &display.commands {
        match cmd {
            DrawCommand::PushClip { rect, radius } => {
                let mut m = match ctx.mask() {
                    Some(m) => m.clone(),
                    None => {
                        let mut m = sk::Mask::new(w, h).context("mask")?;
                        m.data_mut().fill(255);
                        m
                    }
                };
                if let Some(path) = rrect_path(*rect, *radius, scale) {
                    m.intersect_path(&path, sk::FillRule::Winding, true, sk::Transform::identity());
                } else {
                    m.data_mut().fill(0);
                }
                ctx.clips.push(m);
            }
            DrawCommand::PopClip => {
                ctx.clips.pop();
            }
            DrawCommand::Shadow { rect, radius, color, offset, blur, spread } => {
                ctx.shadow(*rect, *radius, *color, *offset, *blur, *spread)
            }
            DrawCommand::BackdropBlur { .. } => {}
            DrawCommand::Quad { rect, radius, color, gradient_to, gradient_angle_deg, border_width, border_color } => {
                ctx.quad(*rect, *radius, *color, gradient_to.map(|g| (g, *gradient_angle_deg)), *border_width, *border_color)
            }
            DrawCommand::Arc { rect, start_deg, sweep_deg, thickness, color_from, rounded_caps, .. } => {
                ctx.arc(*rect, *start_deg, *sweep_deg, *thickness, *color_from, *rounded_caps)
            }
            DrawCommand::Line { p0, p1, thickness, color_from, .. } => ctx.line(*p0, *p1, *thickness, *color_from),
            DrawCommand::Image { rect, image_id, src_rect, radius, tint, fit, .. } => {
                if let Some(img) = ctx.image_pixmap(image_id).cloned() {
                    ctx.blit(&img, *src_rect, *rect, *radius, *fit, tint.a);
                }
            }
            DrawCommand::CustomShader { .. } => {}
            DrawCommand::Text { origin, scale: ts, glyphs, shadow_color, shadow_offset } => {
                ctx.glyphs(*origin, *ts, glyphs, shadow_color.map(|c| (c, *shadow_offset)))
            }
            DrawCommand::Viewport { rect, radius, .. } => ctx.viewport(*rect, *radius),
        }
    }
    Ok(ctx.pix)
}

/// Load a UI file and render it to PNG. Returns the engine for further inspection.
pub fn render_file(ui: &Path, theme: Option<&Path>, viewport: [f32; 2], scale: f32, opts: &RasterOptions, out: &Path) -> Result<UiEngine> {
    let mut engine = UiEngine::load_files(ui, theme)?;
    // Lay out once so text shaping has populated the glyph cache, then render.
    let pix = render(&mut engine, viewport, scale, opts)?;
    pix.save_png(out).with_context(|| format!("write {}", out.display()))?;
    Ok(engine)
}

/// Stack several pixmaps vertically with a gap (contact sheet).
pub fn contact_sheet(images: &[sk::Pixmap], gap: u32, bg: Color) -> Option<sk::Pixmap> {
    let w = images.iter().map(|p| p.width()).max()?;
    let h = images.iter().map(|p| p.height()).sum::<u32>() + gap * (images.len() as u32 + 1);
    let mut sheet = sk::Pixmap::new(w + gap * 2, h)?;
    sheet.fill(col(bg));
    let mut y = gap;
    for img in images {
        sheet.draw_pixmap(gap as i32, y as i32, img.as_ref(), &sk::PixmapPaint::default(), sk::Transform::identity(), None);
        y += img.height() + gap;
    }
    Some(sheet)
}

/// Reference image on the left, render on the right, both at the render's height.
pub fn side_by_side(reference: &sk::Pixmap, shot: &sk::Pixmap, gap: u32, bg: Color) -> Option<sk::Pixmap> {
    let h = shot.height();
    let k = h as f32 / reference.height().max(1) as f32;
    let rw = (reference.width() as f32 * k).round() as u32;
    let mut sheet = sk::Pixmap::new(rw + shot.width() + gap * 3, h + gap * 2)?;
    sheet.fill(col(bg));
    let paint = sk::PixmapPaint { quality: sk::FilterQuality::Bicubic, ..Default::default() };
    sheet.draw_pixmap(0, 0, reference.as_ref(), &paint, sk::Transform::from_row(k, 0., 0., k, gap as f32, gap as f32), None);
    sheet.draw_pixmap((rw + gap * 2) as i32, gap as i32, shot.as_ref(), &sk::PixmapPaint::default(), sk::Transform::identity(), None);
    Some(sheet)
}

pub use tiny_skia::Pixmap;
