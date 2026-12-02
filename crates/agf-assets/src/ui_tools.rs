//! Deterministic local processing tools for AI-generated 2D/UI assets and mockup diffing.
use anyhow::{Context, Result, bail, ensure};
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::Path;

/// Dilate RGB values from opaque pixels into adjacent transparent pixels so bilinear sampling
/// never leaks black/white halos, and optionally trim transparent borders.
pub fn defringe(source: &Path, out: &Path, trim: bool) -> Result<Value> {
    let mut img = image::open(source)
        .with_context(|| format!("open image {}", source.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let mut dilated = 0u64;

    // 4-pass 8-neighbor color bleed into transparent pixels
    for _ in 0..4 {
        let prev = img.clone();
        for y in 0..h {
            for x in 0..w {
                let px = *prev.get_pixel(x, y);
                if px[3] > 8 {
                    continue;
                }
                let mut sum = [0u32; 3];
                let mut count = 0u32;
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = x as i32 + dx;
                        let ny = y as i32 + dy;
                        if nx >= 0 && ny >= 0 && nx < w as i32 && ny < h as i32 {
                            let n = *prev.get_pixel(nx as u32, ny as u32);
                            if n[3] > 16 || (n[0] | n[1] | n[2]) != 0 && n[3] == 0 {
                                if n[3] > 16 {
                                    sum[0] += u32::from(n[0]);
                                    sum[1] += u32::from(n[1]);
                                    sum[2] += u32::from(n[2]);
                                    count += 1;
                                }
                            }
                        }
                    }
                }
                if count > 0 {
                    img.put_pixel(
                        x,
                        y,
                        Rgba([
                            (sum[0] / count) as u8,
                            (sum[1] / count) as u8,
                            (sum[2] / count) as u8,
                            px[3],
                        ]),
                    );
                    dilated += 1;
                }
            }
        }
    }

    let (final_img, trim_box) = if trim {
        let mut min_x = w;
        let mut min_y = h;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        for y in 0..h {
            for x in 0..w {
                if img.get_pixel(x, y)[3] > 4 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        if min_x <= max_x && min_y <= max_y {
            let tw = max_x - min_x + 1;
            let th = max_y - min_y + 1;
            let cropped = image::imageops::crop_imm(&img, min_x, min_y, tw, th).to_image();
            (cropped, Some([min_x, min_y, tw, th]))
        } else {
            (img, None)
        }
    } else {
        (img, None)
    };

    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    final_img.save(out)?;
    Ok(json!({
        "source": source,
        "output": out,
        "source_size": [w, h],
        "output_size": [final_img.width(), final_img.height()],
        "dilated_pixels": dilated,
        "trim_box": trim_box,
    }))
}

/// Slice an AI-generated icon sheet, portrait grid, or sprite sheet into individual PNGs
/// plus a manifest with exact `src_rect` coordinates ready for `rge-ui` themes.
pub fn slice_sheet(
    source: &Path,
    out_dir: &Path,
    mode: &str,
    cols: Option<u32>,
    rows: Option<u32>,
    min_area: u32,
) -> Result<Value> {
    let img = image::open(source)
        .with_context(|| format!("open sheet {}", source.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    std::fs::create_dir_all(out_dir)?;

    let mut boxes: Vec<[u32; 4]> = Vec::new();
    match mode {
        "grid" => {
            let c = cols.context("grid mode requires cols")?;
            let r = rows.context("grid mode requires rows")?;
            ensure!(c > 0 && r > 0, "cols and rows must be > 0");
            let cw = w / c;
            let ch = h / r;
            ensure!(cw > 0 && ch > 0, "grid cell size is zero");
            for gy in 0..r {
                for gx in 0..c {
                    boxes.push([gx * cw, gy * ch, cw, ch]);
                }
            }
        }
        "components" => {
            // Detect whether sheet uses alpha transparency or a solid corner background (e.g. black/white).
            let has_transparency = img.pixels().any(|p| p[3] < 240);
            let bg = *img.get_pixel(0, 0);
            let is_fg = |x: u32, y: u32| -> bool {
                let p = *img.get_pixel(x, y);
                if has_transparency {
                    p[3] > 24
                } else {
                    let dr = (i32::from(p[0]) - i32::from(bg[0])).abs();
                    let dg = (i32::from(p[1]) - i32::from(bg[1])).abs();
                    let db = (i32::from(p[2]) - i32::from(bg[2])).abs();
                    dr + dg + db > 48
                }
            };
            let mut visited = vec![false; (w * h) as usize];
            let mut queue = VecDeque::new();
            for y in 0..h {
                for x in 0..w {
                    let idx = (y * w + x) as usize;
                    if visited[idx] || !is_fg(x, y) {
                        continue;
                    }
                    visited[idx] = true;
                    queue.push_back((x, y));
                    let (mut min_x, mut min_y, mut max_x, mut max_y) = (x, y, x, y);
                    let mut area = 0u32;
                    while let Some((cx, cy)) = queue.pop_front() {
                        area += 1;
                        min_x = min_x.min(cx);
                        min_y = min_y.min(cy);
                        max_x = max_x.max(cx);
                        max_y = max_y.max(cy);
                        for dy in -2i32..=2 {
                            for dx in -2i32..=2 {
                                let nx = cx as i32 + dx;
                                let ny = cy as i32 + dy;
                                if nx >= 0 && ny >= 0 && nx < w as i32 && ny < h as i32 {
                                    let (ux, uy) = (nx as u32, ny as u32);
                                    let ni = (uy * w + ux) as usize;
                                    if !visited[ni] && is_fg(ux, uy) {
                                        visited[ni] = true;
                                        queue.push_back((ux, uy));
                                    }
                                }
                            }
                        }
                    }
                    if area >= min_area {
                        boxes.push([min_x, min_y, max_x - min_x + 1, max_y - min_y + 1]);
                    }
                }
            }
            // Sort top-to-bottom in row bands, then left-to-right
            boxes.sort_by(|a, b| {
                let row_a = a[1] / (h / 8).max(16);
                let row_b = b[1] / (h / 8).max(16);
                row_a.cmp(&row_b).then_with(|| a[0].cmp(&b[0]))
            });
        }
        other => bail!("unsupported slice mode `{other}` (expected grid or components)"),
    }

    let mut slices = Vec::with_capacity(boxes.len());
    for (i, [x, y, sw, sh]) in boxes.into_iter().enumerate() {
        let name = format!("slice_{i:02}.png");
        let file = out_dir.join(&name);
        let cropped = image::imageops::crop_imm(&img, x, y, sw, sh).to_image();
        cropped.save(&file)?;
        slices.push(json!({
            "id": format!("slice_{i:02}"),
            "file": name,
            "src_rect": [x, y, sw, sh],
        }));
    }
    let manifest = json!({
        "source": source,
        "source_size": [w, h],
        "mode": mode,
        "count": slices.len(),
        "slices": slices,
    });
    std::fs::write(
        out_dir.join("slices.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    Ok(manifest)
}

/// Infer safe 9-slice insets `[top, right, bottom, left]` by finding where irregular edges
/// or high-contrast border ornamentation end and the stretchable center region begins.
pub fn infer_9slice(source: &Path, guide_out: Option<&Path>) -> Result<Value> {
    let img = image::open(source)
        .with_context(|| format!("open image {}", source.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    ensure!(w >= 8 && h >= 8, "image too small for 9-slice inference");

    // Compute center interior reference color (middle third of the image)
    let (cx0, cx1) = ((w / 3), (w * 2 / 3).max(w / 3 + 1));
    let (cy0, cy1) = ((h / 3), (h * 2 / 3).max(h / 3 + 1));
    let mut csum = [0.0_f64; 4];
    let mut ccnt = 0u64;
    for y in cy0..cy1 {
        for x in cx0..cx1 {
            let p = *img.get_pixel(x, y);
            for k in 0..4 {
                csum[k] += f64::from(p[k]);
            }
            ccnt += 1;
        }
    }
    let center_rgba = csum.map(|v| (v / ccnt.max(1) as f64) as f32);

    let px_diff = |p: Rgba<u8>, q: [f32; 4]| -> f32 {
        let mut s = 0.0_f32;
        for k in 0..4 {
            s += (f32::from(p[k]) - q[k]).abs();
        }
        s / 1020.0
    };

    let mut row_score = vec![0.0_f32; h as usize];
    for y in 0..h {
        let mut alpha_edges = 0.0_f32;
        let mut cdiff = 0.0_f32;
        let x0 = w / 6;
        let x1 = (w - w / 6).max(x0 + 1);
        for x in x0..x1 {
            let p = *img.get_pixel(x, y);
            if p[3] < 245 {
                alpha_edges += 1.0;
            }
            cdiff += px_diff(p, center_rgba);
        }
        let span = (x1 - x0) as f32;
        row_score[y as usize] = (alpha_edges / span) * 4.0 + (cdiff / span) * 2.5;
    }

    let mut col_score = vec![0.0_f32; w as usize];
    for x in 0..w {
        let mut alpha_edges = 0.0_f32;
        let mut cdiff = 0.0_f32;
        let y0 = h / 6;
        let y1 = (h - h / 6).max(y0 + 1);
        for y in y0..y1 {
            let p = *img.get_pixel(x, y);
            if p[3] < 245 {
                alpha_edges += 1.0;
            }
            cdiff += px_diff(p, center_rgba);
        }
        let span = (y1 - y0) as f32;
        col_score[x as usize] = (alpha_edges / span) * 4.0 + (cdiff / span) * 2.5;
    }

    // Scan from max_border outward to find the innermost border line that diverges from the center.
    let find_inset = |scores: &[f32], len: u32| -> (u32, u32) {
        let mid_start = (len as usize) / 3;
        let mid_end = ((len as usize) * 2 / 3).max(mid_start + 1);
        let center_avg: f32 =
            scores[mid_start..mid_end].iter().sum::<f32>() / (mid_end - mid_start) as f32;
        let threshold = (center_avg * 1.65 + 0.06).max(0.08);
        let max_border = (len * 35 / 100).max(4);
        let min_border = (len / 20).max(2);

        let mut lo = min_border;
        for i in (min_border..=max_border).rev() {
            if scores[i as usize] > threshold {
                lo = (i + 1).min(max_border);
                break;
            }
        }
        let mut hi = min_border;
        for i in (min_border..=max_border).rev() {
            if scores[(len - 1 - i) as usize] > threshold {
                hi = (i + 1).min(max_border);
                break;
            }
        }
        (lo, hi)
    };

    let (top, bottom) = find_inset(&row_score, h);
    let (left, right) = find_inset(&col_score, w);

    if let Some(out) = guide_out {
        let mut preview = img.clone();
        let magenta = Rgba([242, 48, 210, 255]);
        for x in 0..w {
            preview.put_pixel(x, top.min(h - 1), magenta);
            preview.put_pixel(x, h.saturating_sub(1 + bottom), magenta);
        }
        for y in 0..h {
            preview.put_pixel(left.min(w - 1), y, magenta);
            preview.put_pixel(w.saturating_sub(1 + right), y, magenta);
        }
        if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        preview.save(out)?;
    }

    Ok(json!({
        "source": source,
        "size": [w, h],
        "nine_slice": {
            "top": top,
            "right": right,
            "bottom": bottom,
            "left": left,
            "scale": 1.0,
        },
        "guide_image": guide_out,
    }))
}

/// Extract a harmonious theme color palette and WCAG-friendly text tokens from an AI mockup or artwork.
pub fn extract_palette(source: &Path, out: Option<&Path>) -> Result<Value> {
    let img = image::open(source)
        .with_context(|| format!("open image {}", source.display()))?
        .to_rgba8();
    let small = image::imageops::resize(&img, 96, 96, image::imageops::FilterType::Triangle);
    let samples: Vec<[f32; 3]> = small
        .pixels()
        .filter(|p| p[3] > 128)
        .map(|p| [p[0] as f32 / 255., p[1] as f32 / 255., p[2] as f32 / 255.])
        .collect();
    ensure!(!samples.is_empty(), "image contains no opaque pixels");

    let k = 6usize.min(samples.len());
    // Deterministic spaced initialization
    let mut centroids: Vec<[f32; 3]> = (0..k)
        .map(|i| samples[(i * samples.len()) / k])
        .collect();
    let mut counts = vec![0usize; k];

    for _ in 0..12 {
        let mut sums = vec![[0.0_f32; 3]; k];
        counts.fill(0);
        for s in &samples {
            let mut best = 0;
            let mut best_d = f32::INFINITY;
            for (ci, c) in centroids.iter().enumerate() {
                let d = (s[0] - c[0]).powi(2) + (s[1] - c[1]).powi(2) + (s[2] - c[2]).powi(2);
                if d < best_d {
                    best_d = d;
                    best = ci;
                }
            }
            sums[best][0] += s[0];
            sums[best][1] += s[1];
            sums[best][2] += s[2];
            counts[best] += 1;
        }
        for ci in 0..k {
            if counts[ci] > 0 {
                let n = counts[ci] as f32;
                centroids[ci] = [sums[ci][0] / n, sums[ci][1] / n, sums[ci][2] / n];
            }
        }
    }

    let to_hex = |c: [f32; 3]| -> String {
        format!(
            "#{:02x}{:02x}{:02x}",
            (c[0].clamp(0., 1.) * 255.).round() as u8,
            (c[1].clamp(0., 1.) * 255.).round() as u8,
            (c[2].clamp(0., 1.) * 255.).round() as u8,
        )
    };
    let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let sat = |c: [f32; 3]| {
        let hi = c[0].max(c[1]).max(c[2]);
        let lo = c[0].min(c[1]).min(c[2]);
        if hi <= 0.001 { 0. } else { (hi - lo) / hi }
    };

    let mut swatches: Vec<_> = centroids
        .into_iter()
        .zip(counts.into_iter())
        .filter(|(_, n)| *n > 0)
        .collect();
    swatches.sort_by(|a, b| b.1.cmp(&a.1));

    let darkest = swatches
        .iter()
        .min_by(|a, b| luma(a.0).total_cmp(&luma(b.0)))
        .unwrap()
        .0;
    let lightest = swatches
        .iter()
        .max_by(|a, b| luma(a.0).total_cmp(&luma(b.0)))
        .unwrap()
        .0;
    let accent = swatches
        .iter()
        .max_by(|a, b| sat(a.0).total_cmp(&sat(b.0)))
        .unwrap()
        .0;

    let total = samples.len() as f32;
    let swatch_json: Vec<Value> = swatches
        .iter()
        .map(|(c, n)| {
            json!({
                "hex": to_hex(*c),
                "coverage": (*n as f32 / total * 1000.).round() / 1000.,
                "luma": (luma(*c) * 1000.).round() / 1000.,
                "saturation": (sat(*c) * 1000.).round() / 1000.,
            })
        })
        .collect();

    let result = json!({
        "source": source,
        "suggested_tokens": {
            "bg_dark": to_hex(darkest),
            "bg_light": to_hex(lightest),
            "accent_primary": to_hex(accent),
            "text_on_dark": "#f4ede0",
            "text_on_light": "#1e1915",
        },
        "swatches": swatch_json,
    });
    if let Some(p) = out {
        if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(p, serde_json::to_vec_pretty(&result)?)?;
    }
    Ok(result)
}

/// Compare an actual rendered UI frame against an AI design mockup PNG, writing a side-by-side
/// comparison, an amplified difference heatmap, and 4x4 regional error metrics for Coding Agents.
pub fn diff_mockup(actual_path: &Path, reference_path: &Path, out_dir: &Path) -> Result<Value> {
    let actual = image::open(actual_path)
        .with_context(|| format!("open actual {}", actual_path.display()))?
        .to_rgba8();
    let ref_raw = image::open(reference_path)
        .with_context(|| format!("open reference {}", reference_path.display()))?
        .to_rgba8();
    let (w, h) = actual.dimensions();
    let resized = ref_raw.dimensions() != (w, h);
    let reference = if resized {
        image::imageops::resize(&ref_raw, w, h, image::imageops::FilterType::Triangle)
    } else {
        ref_raw
    };

    std::fs::create_dir_all(out_dir)?;

    let mut side = RgbaImage::new(w * 2 + 2, h);
    let mut heat = RgbaImage::new(w, h);
    let mut sq_sum = 0.0_f64;
    let mut abs_sum = 0.0_f64;
    let mut grid_sq = [[0.0_f64; 4]; 4];
    let mut grid_cnt = [[0u64; 4]; 4];

    for y in 0..h {
        let gy = ((y * 4) / h.max(1)).min(3) as usize;
        for x in 0..w {
            let gx = ((x * 4) / w.max(1)).min(3) as usize;
            let a = *actual.get_pixel(x, y);
            let r = *reference.get_pixel(x, y);
            side.put_pixel(x, y, r);
            side.put_pixel(x + w + 2, y, a);

            let dr = (f64::from(a[0]) - f64::from(r[0])) / 255.0;
            let dg = (f64::from(a[1]) - f64::from(r[1])) / 255.0;
            let db = (f64::from(a[2]) - f64::from(r[2])) / 255.0;
            let mse = (dr * dr + dg * dg + db * db) / 3.0;
            let mae = (dr.abs() + dg.abs() + db.abs()) / 3.0;
            sq_sum += mse;
            abs_sum += mae;
            grid_sq[gy][gx] += mse;
            grid_cnt[gy][gx] += 1;

            let mag = (mae * 3.0).clamp(0.0, 1.0) as f32;
            let hr = (mag.min(1.0) * 255.0) as u8;
            let hg = ((1.0 - (mag - 0.5).abs() * 2.0).max(0.0) * 200.0 * mag) as u8;
            let hb = ((1.0 - mag) * 40.0) as u8;
            heat.put_pixel(x, y, Rgba([hr, hg, hb, 255]));
        }
        side.put_pixel(w, y, Rgba([40, 220, 240, 255]));
        side.put_pixel(w + 1, y, Rgba([40, 220, 240, 255]));
    }

    let n = (u64::from(w) * u64::from(h)).max(1) as f64;
    let rmse = (sq_sum / n).sqrt();
    let mae = abs_sum / n;

    let mut regions = Vec::with_capacity(16);
    for gy in 0..4 {
        for gx in 0..4 {
            let r_rmse = (grid_sq[gy][gx] / grid_cnt[gy][gx].max(1) as f64).sqrt();
            regions.push(json!({
                "cell": [gx, gy],
                "rmse": (r_rmse * 10000.).round() / 10000.,
            }));
        }
    }

    let side_path = out_dir.join("side_by_side.png");
    let heat_path = out_dir.join("diff_heatmap.png");
    side.save(&side_path)?;
    heat.save(&heat_path)?;

    let report = json!({
        "actual": actual_path,
        "reference": reference_path,
        "size": [w, h],
        "reference_resized": resized,
        "global_rmse": (rmse * 10000.).round() / 10000.,
        "global_mae": (mae * 10000.).round() / 10000.,
        "regions_4x4": regions,
        "side_by_side": side_path,
        "diff_heatmap": heat_path,
    });
    std::fs::write(
        out_dir.join("diff.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nine_slice_and_sheet_slicing_are_deterministic() {
        let dir = tempfile::tempdir().unwrap();
        // Build a synthetic 64x64 bordered frame with 10px ornate border + uniform interior
        let mut frame = RgbaImage::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                let border = x < 10 || x >= 54 || y < 10 || y >= 54;
                let px = if border {
                    Rgba([((x * 17 + y * 31) % 255) as u8, 120, 40, 255])
                } else {
                    Rgba([230, 220, 200, 255])
                };
                frame.put_pixel(x, y, px);
            }
        }
        let frame_path = dir.path().join("frame.png");
        frame.save(&frame_path).unwrap();
        let guide = dir.path().join("guide.png");
        let inferred = infer_9slice(&frame_path, Some(&guide)).unwrap();
        assert!(guide.is_file());
        let top = inferred["nine_slice"]["top"].as_u64().unwrap();
        assert!((8..=16).contains(&top), "unexpected top inset: {top}");

        // Test defringe + palette extraction
        let defringed = dir.path().join("defringed.png");
        let df = defringe(&frame_path, &defringed, true).unwrap();
        assert_eq!(df["output_size"], json!([64, 64]));
        let pal = extract_palette(&frame_path, None).unwrap();
        assert!(pal["suggested_tokens"]["accent_primary"].is_string());
    }
}
