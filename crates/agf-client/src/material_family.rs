//! Material families for compounds built from separately generated modules (P-9).
//!
//! A compound names one anchor module per family (`compounds[].families`); every other module
//! of the family gets its base-colour textures moved onto the anchor's colour statistics in CIE
//! Lab (per-channel mean and standard deviation, blended by `strength`), which keeps local detail
//! while the stone of the keep, towers, hall and gatehouse reads as one stone. Kit pieces of the
//! compound are tinted so their library albedo mean meets the anchor's. Every move is measured
//! (ΔE of the means before/after) and modules that need more than the allowed stretch are
//! reported as outliers (re-texture or regeneration candidates) instead of being forced.
use agf_core::mesh::{Image, Mesh};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::sync::Arc;

fn srgb_to_lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
fn lin_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

fn f_lab(t: f32) -> f32 {
    if t > 0.008_856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 }
}
fn f_inv(t: f32) -> f32 {
    let t3 = t * t * t;
    if t3 > 0.008_856 { t3 } else { (t - 16.0 / 116.0) / 7.787 }
}

/// sRGB8 -> CIE Lab (D65).
pub fn to_lab(px: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = px.map(|c| srgb_to_lin(c as f32 / 255.0));
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.950_47;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.088_83;
    let (fx, fy, fz) = (f_lab(x), f_lab(y), f_lab(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

pub fn from_lab(lab: [f32; 3]) -> [u8; 3] {
    let fy = (lab[0] + 16.0) / 116.0;
    let fx = fy + lab[1] / 500.0;
    let fz = fy - lab[2] / 200.0;
    let (x, y, z) = (f_inv(fx) * 0.950_47, f_inv(fy), f_inv(fz) * 1.088_83);
    let r = 3.2406 * x - 1.5372 * y - 0.4986 * z;
    let g = -0.9689 * x + 1.8758 * y + 0.0415 * z;
    let b = 0.0557 * x - 0.2040 * y + 1.0570 * z;
    [r, g, b].map(|c| (lin_to_srgb(c) * 255.0).round() as u8)
}

/// Lab mean and standard deviation of the opaque texels of `images` (sampled on a stride).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabStats {
    pub mean: [f32; 3],
    pub std: [f32; 3],
}

pub fn stats(images: &[&Image]) -> Option<LabStats> {
    stats_where(images, None, &|_| true)
}

/// A family label mask in UV space (`R` = library family index, 0 = none) with its names.
#[derive(Clone, Debug)]
pub struct FamilyMask {
    pub labels: Image,
    /// `(index, name)` from the manifest's `material_families.families[]`.
    pub names: Vec<(u8, String)>,
}

impl FamilyMask {
    /// Label of texel `i` of a `w`x`h` texture (nearest mask texel; masks may be smaller).
    fn label(&self, i: usize, w: u32, h: u32) -> u8 {
        let (x, y) = ((i as u32 % w) as u64, (i as u32 / w) as u64);
        let mx = (x * self.labels.width as u64 / w.max(1) as u64) as u32;
        let my = (y * self.labels.height as u64 / h.max(1) as u64) as u32;
        self.labels.rgba[((my * self.labels.width + mx) * 4) as usize]
    }

    pub fn indices(&self, names: &[String]) -> Vec<u8> {
        self.names.iter().filter(|(_, n)| names.contains(n)).map(|(i, _)| *i).collect()
    }
}

/// Texel selection for statistics / regrading: a mask and the labels that count
/// (`include` empty = all labels), minus `exclude`.
pub struct Select<'a> {
    pub mask: Option<&'a FamilyMask>,
    pub include: Vec<u8>,
    pub exclude: Vec<u8>,
}

impl Select<'_> {
    pub fn all() -> Self {
        Select { mask: None, include: Vec::new(), exclude: Vec::new() }
    }
    pub fn keep(&self, img: &Image, i: usize) -> bool {
        let Some(m) = self.mask else { return true };
        let l = m.label(i, img.width, img.height);
        (self.include.is_empty() || self.include.contains(&l)) && !self.exclude.contains(&l)
    }
}

/// Lab statistics of the opaque texels of `images` that `select` keeps (sampled on a stride).
pub fn stats_select(images: &[&Image], select: &Select) -> Option<LabStats> {
    let mut out: Option<LabStats> = None;
    for img in images {
        // One image at a time so the mask index is per image.
        let one = stats_where(&[img], Some(img), &|i| select.keep(img, i));
        out = match (out, one) {
            (None, o) => o,
            (Some(a), None) => Some(a),
            (Some(a), Some(b)) => Some(LabStats { mean: std::array::from_fn(|k| (a.mean[k] + b.mean[k]) * 0.5), std: std::array::from_fn(|k| (a.std[k] + b.std[k]) * 0.5) }),
        };
    }
    out
}

fn stats_where(images: &[&Image], _owner: Option<&Image>, keep: &dyn Fn(usize) -> bool) -> Option<LabStats> {
    let (mut n, mut s, mut s2) = (0f64, [0f64; 3], [0f64; 3]);
    for img in images {
        let px = (img.width * img.height) as usize;
        let stride = (px / 200_000).max(1);
        for i in (0..px).step_by(stride) {
            let p = &img.rgba[i * 4..i * 4 + 4];
            if p[3] < 128 || !keep(i) {
                continue;
            }
            let l = to_lab([p[0], p[1], p[2]]);
            for k in 0..3 {
                s[k] += l[k] as f64;
                s2[k] += (l[k] as f64).powi(2);
            }
            n += 1.0;
        }
    }
    (n > 0.0).then(|| {
        let mean = s.map(|v| (v / n) as f32);
        let std: [f32; 3] = std::array::from_fn(|k| ((s2[k] / n - (s[k] / n).powi(2)).max(0.0).sqrt()) as f32);
        LabStats { mean, std }
    })
}

/// Base-colour textures of a mesh (unique images).
pub fn base_textures(mesh: &Mesh) -> Vec<Arc<Image>> {
    let mut out: Vec<Arc<Image>> = Vec::new();
    for p in &mesh.parts {
        if let Some(t) = &p.material.texture
            && !out.iter().any(|o| Arc::ptr_eq(o, t))
        {
            out.push(Arc::clone(t));
        }
    }
    out
}

pub fn delta_e(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Move `mesh`'s base-colour textures onto `anchor` statistics (`strength` 0..1; the std ratio
/// is clamped to `[1/max_stretch, max_stretch]`). Returns the report row.
pub fn harmonise(name: &str, mesh: &mut Mesh, anchor: LabStats, strength: f32, max_stretch: f32) -> Value {
    harmonise_masked(name, mesh, anchor, strength, max_stretch, &Select::all(), &Select::all())
}

/// [`harmonise`] measured over the texels `measure` keeps and applied to the texels `apply`
/// keeps (the rest, e.g. a roof family on a stone module, stay as they are).
pub fn harmonise_masked(name: &str, mesh: &mut Mesh, anchor: LabStats, strength: f32, max_stretch: f32, measure: &Select, apply: &Select) -> Value {
    harmonise_full(name, mesh, anchor, strength, max_stretch, measure, apply, 0.0)
}

/// Remove large-scale baked light from `img` (generator AO, sun and shadow in the albedo):
/// Lab lightness minus `amount` times its deviation from the image mean at a 1/32 box blur,
/// only on texels `keep` selects. Local detail (the stones, the grain) stays.
///
/// Parallelised by rows with rayon; grid reduction runs in exact pixel order so output bytes
/// are bit-for-bit identical to the serial path regardless of thread count.
pub fn delight(img: &mut Image, amount: f32, keep: &(dyn Fn(usize) -> bool + Sync)) {
    if amount <= 0.0 {
        return;
    }
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 {
        return;
    }
    let bs = (w.max(h) / 32).max(1);
    let (gw, gh) = (w.div_ceil(bs), h.div_ceil(bs));
    let (mut sum, mut cnt) = (vec![0f64; gw * gh], vec![0u32; gw * gh]);
    let row_bytes = w * 4;
    let mut ls = vec![f32::NAN; w * h];
    img.rgba
        .par_chunks_exact(row_bytes)
        .zip(ls.par_chunks_exact_mut(w))
        .enumerate()
        .for_each(|(y, (rgba_row, ls_row))| {
            let row_start = y * w;
            for (x, p) in rgba_row.chunks_exact(4).enumerate() {
                if p[3] < 128 || !keep(row_start + x) {
                    continue;
                }
                ls_row[x] = to_lab([p[0], p[1], p[2]])[0];
            }
        });
    let (mut tot, mut tn) = (0f64, 0u64);
    for y in 0..h {
        let cy = (y / bs) * gw;
        let row = &ls[y * w..(y + 1) * w];
        for (x, &l) in row.iter().enumerate() {
            if l.is_nan() {
                continue;
            }
            let c = cy + x / bs;
            sum[c] += l as f64;
            cnt[c] += 1;
            tot += l as f64;
            tn += 1;
        }
    }
    if tn == 0 {
        return;
    }
    let mean = (tot / tn as f64) as f32;
    let cell = |cx: usize, cy: usize| -> Option<f32> {
        let c = cy.min(gh - 1) * gw + cx.min(gw - 1);
        (cnt[c] > 0).then(|| (sum[c] / cnt[c] as f64) as f32)
    };
    img.rgba
        .par_chunks_exact_mut(row_bytes)
        .enumerate()
        .for_each(|(y, row)| {
            let fy = (y as f32 / bs as f32 - 0.5).max(0.0);
            let y0 = fy as usize;
            let ty = fy - y0 as f32;
            let ls_row = &ls[y * w..(y + 1) * w];
            for (x, p) in row.chunks_exact_mut(4).enumerate() {
                if ls_row[x].is_nan() {
                    continue;
                }
                // Bilinear over cell centres; empty cells fall back to the mean.
                let fx = (x as f32 / bs as f32 - 0.5).max(0.0);
                let x0 = fx as usize;
                let tx = fx - x0 as f32;
                let g = |gx, gy| cell(gx, gy).unwrap_or(mean);
                let blur = (g(x0, y0) * (1.0 - tx) + g(x0 + 1, y0) * tx) * (1.0 - ty)
                    + (g(x0, y0 + 1) * (1.0 - tx) + g(x0 + 1, y0 + 1) * tx) * ty;
                let mut l = to_lab([p[0], p[1], p[2]]);
                l[0] -= amount * (blur - mean);
                let rgb = from_lab(l);
                p[0] = rgb[0];
                p[1] = rgb[1];
                p[2] = rgb[2];
            }
        });
}

/// Median linear luminance (Rec.709 Y of the decoded sRGB) of the texels `select` keeps: the
/// quantity the albedo lint bands are written in (tools/albedo_lint.py).
pub fn median_linear_y(images: &[&Image], select: &Select) -> Option<f32> {
    let mut v: Vec<f32> = Vec::new();
    for img in images {
        let px = (img.width * img.height) as usize;
        let stride = (px / 200_000).max(1);
        for i in (0..px).step_by(stride) {
            let p = &img.rgba[i * 4..i * 4 + 4];
            if p[3] < 128 || !select.keep(img, i) {
                continue;
            }
            let [r, g, b] = [p[0], p[1], p[2]].map(|c| srgb_to_lin(c as f32 / 255.0));
            v.push(0.2126 * r + 0.7152 * g + 0.0722 * b);
        }
    }
    if v.is_empty() {
        return None;
    }
    let m = v.len() / 2;
    v.select_nth_unstable_by(m, f32::total_cmp);
    Some(v[m])
}

/// [`harmonise_masked`] with a de-light pass (`delight` 0..1) before the regrade.
#[allow(clippy::too_many_arguments)]
pub fn harmonise_full(name: &str, mesh: &mut Mesh, anchor: LabStats, strength: f32, max_stretch: f32, measure: &Select, apply: &Select, delight_amount: f32) -> Value {
    let tex0 = base_textures(mesh);
    let y_before = median_linear_y(&tex0.iter().map(|t| t.as_ref()).collect::<Vec<_>>(), measure);
    if delight_amount > 0.0 {
        let mut swaps: Vec<(Arc<Image>, Arc<Image>)> = Vec::new();
        for t in &tex0 {
            let mut img = (**t).clone();
            delight(&mut img, delight_amount, &|i| apply.keep(t, i));
            swaps.push((Arc::clone(t), Arc::new(img)));
        }
        for part in &mut mesh.parts {
            if let Some(t) = &part.material.texture
                && let Some((_, new)) = swaps.iter().find(|(o, _)| Arc::ptr_eq(o, t))
            {
                part.material.texture = Some(Arc::clone(new));
            }
        }
    }
    let mut row = harmonise_inner(name, mesh, anchor, strength, max_stretch, measure, apply);
    let tex1 = base_textures(mesh);
    let y_after = median_linear_y(&tex1.iter().map(|t| t.as_ref()).collect::<Vec<_>>(), measure);
    let r3 = |v: Option<f32>| v.map(|v| (v * 1000.0).round() / 1000.0);
    row["median_linear_y_before"] = json!(r3(y_before));
    row["median_linear_y_after"] = json!(r3(y_after));
    row["delight"] = json!(delight_amount);
    row
}

fn harmonise_image_rows(img: &mut Image, orig: &Image, before_mean: [f32; 3], anchor_mean: [f32; 3], ratio: [f32; 3], strength: f32, apply: &Select) {
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 {
        return;
    }
    img.rgba
        .par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let row_start = y * w;
            for (x, p) in row.chunks_exact_mut(4).enumerate() {
                if !apply.keep(orig, row_start + x) {
                    continue;
                }
                let l = to_lab([p[0], p[1], p[2]]);
                let moved: [f32; 3] = std::array::from_fn(|k| (l[k] - before_mean[k]) * ratio[k] + anchor_mean[k]);
                let out: [f32; 3] = std::array::from_fn(|k| l[k] + (moved[k] - l[k]) * strength);
                let rgb = from_lab(out);
                p[0] = rgb[0];
                p[1] = rgb[1];
                p[2] = rgb[2];
            }
        });
}

fn harmonise_inner(name: &str, mesh: &mut Mesh, anchor: LabStats, strength: f32, max_stretch: f32, measure: &Select, apply: &Select) -> Value {
    let tex = base_textures(mesh);
    let refs: Vec<&Image> = tex.iter().map(|t| t.as_ref()).collect();
    let Some(before) = stats_select(&refs, measure) else {
        return json!({"module": name, "status": "no_base_texture"});
    };
    let mut clamped = false;
    let ratio: [f32; 3] = std::array::from_fn(|k| {
        let r = anchor.std[k] / before.std[k].max(1e-3);
        let c = r.clamp(1.0 / max_stretch, max_stretch);
        clamped |= (c - r).abs() > 1e-3;
        c
    });
    let mut replaced: Vec<(Arc<Image>, Arc<Image>)> = Vec::new();
    for t in &tex {
        let mut img = (**t).clone();
        harmonise_image_rows(&mut img, t, before.mean, anchor.mean, ratio, strength, apply);
        replaced.push((Arc::clone(t), Arc::new(img)));
    }
    for part in &mut mesh.parts {
        if let Some(t) = &part.material.texture
            && let Some((_, new)) = replaced.iter().find(|(o, _)| Arc::ptr_eq(o, t))
        {
            part.material.texture = Some(Arc::clone(new));
        }
    }
    let new_tex = base_textures(mesh);
    let after = stats_select(&new_tex.iter().map(|t| t.as_ref()).collect::<Vec<_>>(), measure).unwrap_or(before);
    let de_before = delta_e(before.mean, anchor.mean);
    let de_after = delta_e(after.mean, anchor.mean);
    json!({
        "module": name,
        "lab_mean_before": before.mean.map(|v| (v * 10.0).round() / 10.0),
        "lab_mean_after": after.mean.map(|v| (v * 10.0).round() / 10.0),
        "delta_e_before": (de_before * 10.0).round() / 10.0,
        "delta_e_after": (de_after * 10.0).round() / 10.0,
        "std_ratio": ratio.map(|v| (v * 100.0).round() / 100.0),
        "stretch_clamped": clamped,
        // A module whose contrast had to be clamped or that stays far off is a candidate for
        // re-texturing / regeneration from the master style sheet.
        "outlier": clamped || de_after > 6.0,
    })
}

/// Linear tint that moves a mean sRGB colour onto the anchor's mean (for kit pieces).
pub fn tint_to(mean_kit: LabStats, anchor: LabStats) -> [f32; 3] {
    let a = from_lab(anchor.mean).map(|c| srgb_to_lin(c as f32 / 255.0));
    let k = from_lab(mean_kit.mean).map(|c| srgb_to_lin(c as f32 / 255.0));
    std::array::from_fn(|i| (a[i] / k[i].max(1e-3)).clamp(0.5, 1.8))
}

/// Lab chroma and hue (degrees 0..360) of a Lab colour.
pub fn chroma_hue(lab: [f32; 3]) -> (f32, f32) {
    let c = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
    let h = lab[2].atan2(lab[1]).to_degrees().rem_euclid(360.0);
    (c, h)
}

fn hue_inside(h: f32, range: [f32; 2]) -> bool {
    let (a, b) = (range[0].rem_euclid(360.0), range[1].rem_euclid(360.0));
    if a <= b { h >= a && h <= b } else { h >= a || h <= b }
}

/// Gamut-clamped kit tint: the tinted kit mean takes the anchor's lightness and, when the
/// anchor's chroma is inside the allowed gamut (`max_chroma`, hue in `hue_deg`), its chroma;
/// otherwise its chroma is scaled down toward neutral until it is. The per-channel linear tint
/// is then applied to the kit colour, so no stretch can push a kit piece purple or green.
/// Returns the tint and the Lab of the tinted kit mean.
pub fn tint_to_clamped(mean_kit: LabStats, anchor: LabStats, max_chroma: f32, hue_deg: [f32; 2]) -> ([f32; 3], [f32; 3]) {
    let (c, h) = chroma_hue(anchor.mean);
    let mut target = anchor.mean;
    let limit = if hue_inside(h, hue_deg) { max_chroma } else { max_chroma.min(2.0) };
    if c > limit {
        let k = limit / c.max(1e-6);
        target[1] *= k;
        target[2] *= k;
    }
    let a = from_lab(target).map(|c| srgb_to_lin(c as f32 / 255.0));
    let k = from_lab(mean_kit.mean).map(|c| srgb_to_lin(c as f32 / 255.0));
    let mut tint: [f32; 3] = std::array::from_fn(|i| a[i] / k[i].max(1e-3));
    // Keep the overall gain sane but never clamp channels independently (that is what turned
    // the hue): scale all three together.
    let g = tint.iter().cloned().fold(0.0f32, f32::max);
    if g > 2.2 {
        tint = tint.map(|t| t * 2.2 / g);
    }
    // Channel spread: a strongly coloured kit mean (yellow-green stone in a mixed atlas) would
    // need a large blue gain, which turns every neutral texel of the piece purple. Pull the three
    // gains toward their luminance-weighted mean until max/min <= MAX_TINT_SPREAD; the piece then
    // keeps some of its own hue instead of shifting the rest of its texels.
    const MAX_TINT_SPREAD: f32 = 1.2;
    let g = 0.2126 * tint[0] + 0.7152 * tint[1] + 0.0722 * tint[2];
    let spread = |t: &[f32; 3]| t.iter().cloned().fold(0.0f32, f32::max) / t.iter().cloned().fold(f32::MAX, f32::min).max(1e-6);
    if spread(&tint) > MAX_TINT_SPREAD {
        let (mut lo_k, mut hi_k) = (0.0f32, 1.0f32);
        for _ in 0..24 {
            let k = 0.5 * (lo_k + hi_k);
            let t: [f32; 3] = std::array::from_fn(|i| g * (tint[i] / g).powf(k));
            if spread(&t) > MAX_TINT_SPREAD { hi_k = k } else { lo_k = k }
        }
        tint = std::array::from_fn(|i| g * (tint[i] / g).powf(lo_k));
    }
    let lo = tint.iter().cloned().fold(f32::MAX, f32::min);
    if lo < 0.35 {
        tint = tint.map(|t| t * 0.35 / lo.max(1e-6));
    }
    let tinted: [u8; 3] = std::array::from_fn(|i| (lin_to_srgb(k[i] * tint[i]) * 255.0).round() as u8);
    (tint, to_lab(tinted))
}

/// Kit-texel class mean: Lab statistics of the texels whose nearest hint (Lab distance) is
/// `family` among `hints` (display sRGB 0..1). `None` when the family has no hint or no texel.
pub fn stats_by_hint(images: &[&Image], hints: &std::collections::BTreeMap<String, [f64; 3]>, family: &str) -> Option<LabStats> {
    if !hints.contains_key(family) {
        return None;
    }
    let labs: Vec<(bool, [f32; 3])> = hints.iter().map(|(n, c)| (n == family, to_lab(c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)))).collect();
    let mut out: Option<LabStats> = None;
    for img in images {
        let keep = |i: usize| {
            let p = &img.rgba[i * 4..i * 4 + 3];
            let l = to_lab([p[0], p[1], p[2]]);
            labs.iter().min_by(|a, b| delta_e(a.1, l).total_cmp(&delta_e(b.1, l))).is_some_and(|h| h.0)
        };
        if let Some(st) = stats_where(&[img], Some(img), &keep) {
            out = Some(match out {
                None => st,
                Some(a) => LabStats { mean: std::array::from_fn(|k| (a.mean[k] + st.mean[k]) * 0.5), std: std::array::from_fn(|k| (a.std[k] + st.std[k]) * 0.5) },
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(c: [u8; 3], noise: u8) -> Image {
        let mut rgba = Vec::new();
        for i in 0..64 * 64 {
            let n = ((i * 37) % (noise as usize + 1)) as u8;
            rgba.extend([c[0].saturating_add(n), c[1].saturating_add(n), c[2].saturating_add(n), 255]);
        }
        Image { width: 64, height: 64, rgba }
    }

    #[test]
    fn clamped_tint_never_leaves_the_gamut() {
        // A blue-grey kit mean (stone + slate atlas) and a warm anchor; and a purple-ish anchor.
        let kit = stats(&[&img([110, 112, 128], 10)]).unwrap();
        for anchor_px in [[168u8, 156, 132], [150, 110, 170], [90, 160, 90]] {
            let anchor = stats(&[&img(anchor_px, 10)]).unwrap();
            let (tint, lab) = tint_to_clamped(kit, anchor, 14.0, [40.0, 105.0]);
            let (c, h) = chroma_hue(lab);
            assert!(c <= 14.5 + 1.5, "{anchor_px:?}: chroma {c}");
            // Either inside the warm gamut, or no more chromatic than the kit already was.
            assert!(c < 3.5 || hue_inside(h, [35.0, 110.0]) || c <= chroma_hue(kit.mean).0 + 1.0, "{anchor_px:?}: hue {h} chroma {c}");
            assert!(tint.iter().all(|t| *t > 0.3 && *t < 2.3), "{tint:?}");
            let spread = tint.iter().cloned().fold(0.0f32, f32::max) / tint.iter().cloned().fold(f32::MAX, f32::min);
            assert!(spread <= 1.2 + 1e-3, "{tint:?}");
            // Lightness follows the anchor.
            assert!((lab[0] - anchor.mean[0]).abs() < 3.0, "{lab:?} vs {:?}", anchor.mean);
        }
    }

    #[test]
    fn masked_harmonise_leaves_protected_texels() {
        // Left half label 1 (stone), right half label 2 (slate).
        let mut tex = img([90, 95, 120], 0);
        let mut labels = Image { width: 8, height: 8, rgba: vec![0; 8 * 8 * 4] };
        for y in 0..8 {
            for x in 0..8 {
                labels.rgba[(y * 8 + x) * 4] = if x < 4 { 1 } else { 2 };
            }
        }
        for y in 0..64 {
            for x in 32..64 {
                let i = (y * 64 + x) * 4;
                tex.rgba[i..i + 3].copy_from_slice(&[60, 62, 70]);
            }
        }
        let mask = FamilyMask { labels, names: vec![(1, "stone".into()), (2, "slate".into())] };
        let anchor = stats(&[&img([170, 160, 140], 8)]).unwrap();
        let mut mesh = Mesh { rig: None, parts: vec![agf_core::mesh::Part { weather_masks: None, vertices: Vec::new(), indices: Vec::new(), material: agf_core::mesh::Material { texture: Some(Arc::new(tex)), ..Default::default() } }], bounds: [[0.0; 3], [1.0; 3]], ..Default::default() };
        let sel = Select { mask: Some(&mask), include: mask.indices(&["stone".into()]), exclude: Vec::new() };
        let prot = Select { mask: Some(&mask), include: Vec::new(), exclude: mask.indices(&["slate".into()]) };
        let r = harmonise_masked("m", &mut mesh, anchor, 1.0, 3.0, &sel, &prot);
        assert!(r["delta_e_after"].as_f64().unwrap() < 2.5, "{r}");
        let t = mesh.parts[0].material.texture.as_ref().unwrap();
        assert_eq!(&t.rgba[(10 * 64 + 50) * 4..(10 * 64 + 50) * 4 + 3], &[60, 62, 70], "slate untouched");
    }

    #[test]
    fn delight_flattens_large_scale_shading_and_keeps_detail() {
        // Left half shaded darker (baked shadow) with fine checker detail everywhere.
        let mut im = Image { width: 128, height: 128, rgba: Vec::new() };
        for y in 0..128 {
            for x in 0..128 {
                let base: i32 = if x < 64 { 80 } else { 160 };
                let d: i32 = if (x + y) % 2 == 0 { 12 } else { -12 };
                let v = (base + d) as u8;
                im.rgba.extend([v, v, v, 255]);
            }
        }
        let l = |im: &Image, x: usize, y: usize| {
            let v = im.rgba[(y * 128 + x) * 4];
            to_lab([v, v, v])[0]
        };
        let gap0 = l(&im, 100, 64) - l(&im, 20, 64);
        delight(&mut im, 1.0, &|_| true);
        let gap1 = l(&im, 100, 64) - l(&im, 20, 64);
        assert!(gap1.abs() < gap0.abs() * 0.3, "{gap0} -> {gap1}");
        let detail = (l(&im, 20, 64) - l(&im, 21, 64)).abs();
        assert!(detail > 3.0, "detail kept {detail}");
    }

    #[test]
    fn lab_round_trips() {
        for c in [[0u8, 0, 0], [255, 255, 255], [120, 90, 60], [30, 60, 200]] {
            let back = from_lab(to_lab(c));
            for k in 0..3 {
                assert!((back[k] as i32 - c[k] as i32).abs() <= 1, "{c:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn harmonise_moves_the_mean_and_keeps_detail() {
        let anchor = stats(&[&img([170, 165, 150], 20)]).unwrap();
        let mut mesh = Mesh { rig: None, parts: vec![agf_core::mesh::Part { weather_masks: None, vertices: Vec::new(), indices: Vec::new(), material: agf_core::mesh::Material { texture: Some(Arc::new(img([90, 95, 120], 20))), ..Default::default() } }], bounds: [[0.0; 3], [1.0; 3]], ..Default::default() };
        let r = harmonise("tower", &mut mesh, anchor, 1.0, 3.0);
        assert!(r["delta_e_after"].as_f64().unwrap() < 2.0, "{r}");
        assert!(r["delta_e_before"].as_f64().unwrap() > 15.0);
        let after = stats(&[mesh.parts[0].material.texture.as_ref().unwrap()]).unwrap();
        assert!(after.std[0] > 1.0, "detail kept");
    }

    fn delight_serial(img: &mut Image, amount: f32, keep: &dyn Fn(usize) -> bool) {
        if amount <= 0.0 {
            return;
        }
        let (w, h) = (img.width as usize, img.height as usize);
        let bs = (w.max(h) / 32).max(1);
        let (gw, gh) = (w.div_ceil(bs), h.div_ceil(bs));
        let (mut sum, mut cnt) = (vec![0f64; gw * gh], vec![0u32; gw * gh]);
        let ls: Vec<f32> = img.rgba.chunks_exact(4).map(|p| to_lab([p[0], p[1], p[2]])[0]).collect();
        let (mut tot, mut tn) = (0f64, 0u64);
        for i in 0..w * h {
            if img.rgba[i * 4 + 3] < 128 || !keep(i) {
                continue;
            }
            let c = (i / w / bs) * gw + (i % w) / bs;
            sum[c] += ls[i] as f64;
            cnt[c] += 1;
            tot += ls[i] as f64;
            tn += 1;
        }
        if tn == 0 {
            return;
        }
        let mean = (tot / tn as f64) as f32;
        let cell = |cx: usize, cy: usize| -> Option<f32> {
            let c = cy.min(gh - 1) * gw + cx.min(gw - 1);
            (cnt[c] > 0).then(|| (sum[c] / cnt[c] as f64) as f32)
        };
        for i in 0..w * h {
            if img.rgba[i * 4 + 3] < 128 || !keep(i) {
                continue;
            }
            let fx = ((i % w) as f32 / bs as f32 - 0.5).max(0.0);
            let fy = ((i / w) as f32 / bs as f32 - 0.5).max(0.0);
            let (x0, y0) = (fx as usize, fy as usize);
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            let g = |x, y| cell(x, y).unwrap_or(mean);
            let blur = (g(x0, y0) * (1.0 - tx) + g(x0 + 1, y0) * tx) * (1.0 - ty)
                + (g(x0, y0 + 1) * (1.0 - tx) + g(x0 + 1, y0 + 1) * tx) * ty;
            let p = &mut img.rgba[i * 4..i * 4 + 3];
            let mut l = to_lab([p[0], p[1], p[2]]);
            l[0] -= amount * (blur - mean);
            let rgb = from_lab(l);
            p.copy_from_slice(&rgb);
        }
    }

    fn harmonise_image_serial(img: &mut Image, orig: &Image, before_mean: [f32; 3], anchor_mean: [f32; 3], ratio: [f32; 3], strength: f32, apply: &Select) {
        for (i, p) in img.rgba.chunks_exact_mut(4).enumerate() {
            if !apply.keep(orig, i) {
                continue;
            }
            let l = to_lab([p[0], p[1], p[2]]);
            let moved: [f32; 3] = std::array::from_fn(|k| (l[k] - before_mean[k]) * ratio[k] + anchor_mean[k]);
            let out: [f32; 3] = std::array::from_fn(|k| l[k] + (moved[k] - l[k]) * strength);
            let rgb = from_lab(out);
            p[0] = rgb[0];
            p[1] = rgb[1];
            p[2] = rgb[2];
        }
    }

    fn synthetic_lab_fixture() -> (Image, FamilyMask, LabStats) {
        let (w, h) = (197u32, 131u32);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let r = ((x * 5 + y * 3 + ((x ^ y) & 15) * 4) % 256) as u8;
                let g = ((x * 2 + y * 7 + ((x + y) & 1) * 19) % 256) as u8;
                let b = ((240 - (x * 3 % 180) + (y * 5 % 60)) % 256) as u8;
                let a = if (x + y * 3) % 29 == 0 { 64 } else { 255 };
                rgba.extend([r, g, b, a]);
            }
        }
        let image = Image { width: w, height: h, rgba };
        let (mw, mh) = (32u32, 24u32);
        let mut m_rgba = vec![0u8; (mw * mh * 4) as usize];
        for y in 0..mh {
            for x in 0..mw {
                let label = if x < 12 {
                    1
                } else if x < 22 {
                    2
                } else {
                    3
                };
                m_rgba[((y * mw + x) * 4) as usize] = label;
                m_rgba[((y * mw + x) * 4 + 3) as usize] = 255;
            }
        }
        let mask = FamilyMask {
            labels: Image { width: mw, height: mh, rgba: m_rgba },
            names: vec![(1, "castle_stone".into()), (2, "castle_slate".into()), (3, "castle_timber".into())],
        };
        let anchor = LabStats { mean: to_lab([168, 156, 133]), std: [11.5, 4.2, 5.8] };
        (image, mask, anchor)
    }

    fn assert_parallel_equals_serial_once() {
        let (src, mask, anchor) = synthetic_lab_fixture();
        let measure = Select { mask: Some(&mask), include: mask.indices(&["castle_stone".into()]), exclude: mask.indices(&["castle_slate".into()]) };
        let apply = Select { mask: Some(&mask), include: Vec::new(), exclude: mask.indices(&["castle_slate".into()]) };

        // 1. Delight (masked and unmasked).
        for (amount, use_mask) in [(0.6f32, true), (1.0f32, false)] {
            let mut par = src.clone();
            let mut ser = src.clone();
            if use_mask {
                delight(&mut par, amount, &|i| apply.keep(&src, i));
                delight_serial(&mut ser, amount, &|i| apply.keep(&src, i));
            } else {
                delight(&mut par, amount, &|_| true);
                delight_serial(&mut ser, amount, &|_| true);
            }
            assert_eq!(par.rgba, ser.rgba, "delight byte mismatch (amount={amount}, masked={use_mask})");
        }

        // 2. Full harmonise_full (delight + Lab regrade) vs serial pipeline.
        for (delight_amount, masked) in [(0.6f32, true), (0.0f32, false)] {
            let (m_sel, a_sel) = if masked {
                (&measure, &apply)
            } else {
                (&Select::all(), &Select::all())
            };
            let mut par_mesh = Mesh {
                rig: None,
                parts: vec![agf_core::mesh::Part {
                    weather_masks: None,
                    vertices: Vec::new(),
                    indices: Vec::new(),
                    material: agf_core::mesh::Material { texture: Some(Arc::new(src.clone())), ..Default::default() },
                }],
                bounds: [[0.0; 3], [1.0; 3]],
                ..Default::default()
            };
            let _ = harmonise_full("fixture", &mut par_mesh, anchor, 0.95, 2.0, m_sel, a_sel, delight_amount);
            let par_img = par_mesh.parts[0].material.texture.as_ref().unwrap();

            let mut ser_img = src.clone();
            if delight_amount > 0.0 {
                delight_serial(&mut ser_img, delight_amount, &|i| a_sel.keep(&src, i));
            }
            let before = stats_select(&[&ser_img], m_sel).unwrap();
            let ratio: [f32; 3] = std::array::from_fn(|k| (anchor.std[k] / before.std[k].max(1e-3)).clamp(0.5, 2.0));
            let orig_after_delight = ser_img.clone();
            harmonise_image_serial(&mut ser_img, &orig_after_delight, before.mean, anchor.mean, ratio, 0.95, a_sel);
            assert_eq!(par_img.rgba, ser_img.rgba, "harmonise_full byte mismatch (delight={delight_amount}, masked={masked})");
        }
    }

    #[test]
    fn parallel_lab_matches_serial_byte_for_byte() {
        if let Ok(expected) = std::env::var("AGF_ASSERT_RAYON_THREADS") {
            let expected: usize = expected.parse().expect("valid AGF_ASSERT_RAYON_THREADS");
            assert_eq!(rayon::current_num_threads(), expected, "unexpected rayon thread count");
        }
        assert_parallel_equals_serial_once();
    }

    #[test]
    fn parallel_lab_matches_serial_with_rayon_num_threads_1() {
        // Dedicated 1-thread and 4-thread rayon pools in-process, plus a fresh subprocess with
        // RAYON_NUM_THREADS=1 so the global rayon pool is explicitly tested at 1 thread.
        for threads in [1usize, 4] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            pool.install(assert_parallel_equals_serial_once);
        }
        if std::env::var("RAYON_NUM_THREADS").ok().as_deref() != Some("1") {
            let exe = std::env::current_exe().expect("current test executable");
            let status = std::process::Command::new(exe)
                .args(["--exact", "material_family::tests::parallel_lab_matches_serial_byte_for_byte", "--nocapture"])
                .env("RAYON_NUM_THREADS", "1")
                .env("AGF_ASSERT_RAYON_THREADS", "1")
                .status()
                .expect("spawn RAYON_NUM_THREADS=1 subprocess");
            assert!(status.success(), "RAYON_NUM_THREADS=1 subprocess failed: {status}");
        }
    }
}
