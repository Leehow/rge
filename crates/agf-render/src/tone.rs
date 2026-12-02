//! CPU mirror of the post chain's tone path (post.wgsl `composite`, docs/08 §8.3c): exposure,
//! white balance, AgX / ACES tonemap, saturation, contrast about mid grey, sRGB encode and the
//! optional per-shot LUT. Bloom and vignette are left out (centre pixel, no glare).
//!
//! Used to turn a *display* target (the frame median the viewer should see) into the
//! scene-referred exposure key the auto exposure meters against, and by the tests that pin the
//! toe: nothing above black may be crushed to black.
use crate::{AgxLook, Lut3d, PostFx};

/// Pivot of the contrast curve (display-linear), mirrors `CONTRAST_PIVOT` in post.wgsl.
pub const CONTRAST_PIVOT: f32 = 0.18;

fn mul(m: [[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    // `m` is given as WGSL columns.
    std::array::from_fn(|i| m[0][i] * v[0] + m[1][i] * v[1] + m[2][i] * v[2])
}

/// Legacy AgX (post.wgsl `legacy_agx`), linear sRGB in, display-linear out.
pub fn agx(col: [f32; 3]) -> [f32; 3] {
    const INSET: [[f32; 3]; 3] = [
        [0.842479062253094, 0.0423282422610123, 0.0423756549057051],
        [0.0784335999999992, 0.878468636469772, 0.0784336],
        [0.0792237451477643, 0.0791661274605434, 0.879142973793104],
    ];
    const OUTSET: [[f32; 3]; 3] = [
        [1.19687900512017, -0.0528968517574562, -0.0529716355144438],
        [-0.0980208811401368, 1.15190312990417, -0.0980434501171241],
        [-0.0990297440797205, -0.0989611768448433, 1.15107367264116],
    ];
    let (min_ev, max_ev) = (-12.47393f32, 4.026069f32);
    let v = mul(INSET, col.map(|c| c.max(1e-10)));
    let v = v.map(|c| {
        let x = (c.log2().clamp(min_ev, max_ev) - min_ev) / (max_ev - min_ev);
        let (x2, x4) = (x * x, x * x * x * x);
        15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - 0.00232
    });
    mul(OUTSET, v).map(|c| c.max(0.0).powf(2.2).clamp(0.0, 1.0))
}

/// AgX with a look (post.wgsl `agx`, Filament `agxLook` between the sigmoid and the outset).
pub fn agx_look(col: [f32; 3], look: &AgxLook) -> [f32; 3] {
    const SRGB_TO_REC2020: [[f32; 3]; 3] = [
        [0.627507418, 0.069107737, 0.016396480],
        [0.329277710, 0.919504431, 0.088024341],
        [0.043303871, 0.011359082, 0.895513524],
    ];
    const INSET: [[f32; 3]; 3] = [
        [0.856627153315983, 0.137318972929847, 0.11189821299995],
        [0.0951212405381588, 0.761241990602591, 0.0767994186031903],
        [0.0482516061458583, 0.101439036467562, 0.811302368396859],
    ];
    const OUTSET: [[f32; 3]; 3] = [
        [1.127100582, -0.141329763, -0.141329763],
        [-0.110606643, 1.157823702, -0.110606643],
        [-0.016493939, -0.016493939, 1.251936407],
    ];
    const REC2020_TO_SRGB: [[f32; 3]; 3] = [
        [1.660213353, -0.124552039, -0.018155027],
        [-0.587564311, 1.132946193, -0.100604791],
        [-0.072827582, -0.008348330, 1.118831672],
    ];
    let (min_ev, max_ev) = (-12.47393f32, 4.026069f32);
    let v = mul(INSET, mul(SRGB_TO_REC2020, col.map(|c| c.max(0.0))));
    let v = v.map(|c| {
        let x = ((c.max(1e-10).log2() - min_ev) / (max_ev - min_ev)).clamp(0.0, 1.0);
        let (x2, x4) = (x * x, x * x * x * x);
        let x6 = x4 * x2;
        -17.86 * x6 * x + 78.01 * x6 - 126.7 * x4 * x + 92.06 * x4 - 28.72 * x2 * x + 4.361 * x2 - 0.1718 * x
            + 0.002857
    });
    let v: [f32; 3] = std::array::from_fn(|i| (v[i] * look.slope[i] + look.offset[i]).max(0.0).powf(look.power[i]));
    let l = v[0] * 0.2126 + v[1] * 0.7152 + v[2] * 0.0722;
    let finish = |k: f32| -> [f32; 3] {
        let s = v.map(|c| l + k * (c - l));
        mul(REC2020_TO_SRGB, mul(OUTSET, s).map(|c| c.max(0.0).powf(2.2)))
    };
    let out_of = |o: &[f32; 3]| o.iter().any(|c| *c < 0.0 || *c > 1.0);
    let k = look.saturation;
    let mut out = finish(k);
    if k > 1.0 && out_of(&out) {
        let (mut lo, mut hi) = (1.0f32, k);
        for _ in 0..6 {
            let m = 0.5 * (lo + hi);
            if out_of(&finish(m)) {
                hi = m;
            } else {
                lo = m;
            }
        }
        out = finish(lo);
    }
    out.map(|c| c.clamp(0.0, 1.0))
}

pub fn aces_filmic(x: [f32; 3]) -> [f32; 3] {
    x.map(|x| ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0))
}

/// Contrast about the mid-grey pivot: power toe below, mirrored power shoulder above, slope `c`
/// at the pivot; 0 and 1 are fixed points and the curve is strictly increasing for c > 0.
pub fn grade_contrast(x: f32, c: f32) -> f32 {
    let p = CONTRAST_PIVOT;
    let x = x.clamp(0.0, 1.0);
    if x <= p {
        p * (x / p).powf(c)
    } else {
        1.0 - (1.0 - p) * ((1.0 - x) / (1.0 - p)).powf(c)
    }
}

pub fn encode_srgb(v: f32) -> f32 {
    let c = v.clamp(0.0, 1.0);
    if c > 0.0031308 { 1.055 * c.powf(1.0 / 2.4) - 0.055 } else { 12.92 * c }
}

pub fn decode_srgb(v: f32) -> f32 {
    let c = v.clamp(0.0, 1.0);
    if c > 0.04045 { ((c + 0.055) / 1.055).powf(2.4) } else { c / 12.92 }
}

/// Display-encoded output of the post chain for a scene-referred colour that already includes
/// auto exposure and the bias (the post `exposure` multiplier is applied here).
pub fn display(scene: [f32; 3], fx: &PostFx, lut: Option<(&Lut3d, f32)>) -> [f32; 3] {
    let e = fx.exposure.max(0.0);
    let t = fx.temperature;
    let wb = [1.0 + t * 0.14, 1.0 + t * 0.02, 1.0 - t * 0.14].map(|v| v.max(0.0));
    let col: [f32; 3] = std::array::from_fn(|i| scene[i].max(0.0) * e * wb[i]);
    let mut out = if let Some(look) = fx.agx_look() {
        agx_look(col, &look).map(encode_srgb)
    } else {
        let mapped = if fx.agx { agx(col) } else { aces_filmic(col) };
        let luma = mapped[0] * 0.2126 + mapped[1] * 0.7152 + mapped[2] * 0.0722;
        let sat = mapped.map(|m| (luma + (m - luma) * fx.saturation).max(0.0));
        sat.map(|m| encode_srgb(grade_contrast(m, fx.contrast)))
    };
    if let Some((lut, strength)) = lut.filter(|(_, s)| *s > 0.0) {
        let g = lut.apply(out);
        let s = strength.clamp(0.0, 1.0);
        out = std::array::from_fn(|i| out[i] + (g[i].clamp(0.0, 1.0) - out[i]) * s);
    }
    out
}

/// Display-linear luminance of a neutral scene value `x` (scene-referred, after exposure).
pub fn display_grey(x: f32, fx: &PostFx, lut: Option<(&Lut3d, f32)>) -> f32 {
    let d = display([x; 3], fx, lut).map(decode_srgb);
    d[0] * 0.2126 + d[1] * 0.7152 + d[2] * 0.0722
}

/// Scene-referred neutral value (before the post `exposure` multiplier is applied inside
/// [`display`]) whose display-linear luminance is `target`: the inverse of [`display_grey`] by
/// bisection in log space (the curve is monotonic).
pub fn scene_for_display(target: f32, fx: &PostFx, lut: Option<(&Lut3d, f32)>) -> f32 {
    let (mut lo, mut hi) = (-16.0f32, 8.0f32);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if display_grey(mid.exp2(), fx, lut) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (0.5 * (lo + hi)).exp2()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outdoor_fx() -> PostFx {
        // The Daylight preset's post settings (agf-client lighting_preset).
        PostFx {
            enabled: true,
            exposure: 1.25,
            bloom_threshold: 1.6,
            bloom_intensity: 0.12,
            contrast: 1.08,
            saturation: 1.08,
            temperature: 0.03,
            vignette: 0.12,
            agx: true,
            look: None,
        }
    }

    /// Reference values from a float64 transcription of Filament's `AgxToneMapper::operator()`
    /// (look NONE) wrapped in its ColorGrading sRGB -> Rec.2020 -> sRGB transforms.
    #[test]
    fn agx_matches_the_filament_reference() {
        let cases: [([f32; 3], [f32; 3]); 5] = [
            ([0.18; 3], [0.214837, 0.214851, 0.214851]),
            ([1.0; 3], [0.582853, 0.582938, 0.582947]),
            ([0.02; 3], [0.017808, 0.017807, 0.017806]),
            ([4.0, 0.5, 0.1], [0.969382, 0.519294, 0.353388]),
            ([0.05, 0.2, 0.9], [0.122723, 0.291925, 0.619641]),
        ];
        for (input, want) in cases {
            let got = agx_look(input, &AgxLook::BASE);
            for k in 0..3 {
                assert!((got[k] - want[k]).abs() < 2e-4, "agx({input:?}) = {got:?}, Filament {want:?}");
            }
        }
    }

    /// post.wgsl and this mirror carry the same AgX constants (no third fit sneaks in).
    #[test]
    fn agx_wgsl_constants_match_the_cpu_mirror() {
        let wgsl = include_str!("post.wgsl");
        let body = &wgsl[wgsl.find("fn agx_contrast").unwrap()..wgsl.find("fn encode_srgb").unwrap()];
        let me = include_str!("tone.rs");
        let mine = &me[me.find("pub fn agx_look(").unwrap()..me.find("pub fn aces_filmic").unwrap()];
        let nums = |s: &str| -> Vec<String> {
            s.split(|c: char| !(c.is_ascii_digit() || c == '.'))
                .filter(|t| t.contains('.') && t.len() > 3 && t.starts_with(|c: char| c.is_ascii_digit()) && !t.contains(".."))
                .map(str::to_owned)
                .collect()
        };
        let (mut a, mut b) = (nums(body), nums(mine));
        a.sort();
        b.sort();
        assert_eq!(a, b, "AgX constants differ between post.wgsl and tone.rs");
    }

    /// Linear reflectances of the 24 ColorChecker patches (sRGB 8-bit chart values decoded).
    fn colour_chart() -> Vec<[f32; 3]> {
        const CC: [[u8; 3]; 24] = [
            [115, 82, 68], [194, 150, 130], [98, 122, 157], [87, 108, 67], [133, 128, 177], [103, 189, 170],
            [214, 126, 44], [80, 91, 166], [193, 90, 99], [94, 60, 108], [157, 188, 64], [224, 163, 46],
            [56, 61, 150], [70, 148, 73], [175, 54, 60], [231, 199, 31], [187, 86, 149], [8, 133, 161],
            [243, 243, 242], [200, 200, 200], [160, 160, 160], [122, 122, 121], [85, 85, 85], [52, 52, 52],
        ];
        CC.iter().map(|c| c.map(|v| decode_srgb(v as f32 / 255.0))).collect()
    }

    fn hue_deg(c: [f32; 3]) -> Option<f32> {
        let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        if mx <= 0.0 || (mx - mn) / mx < 0.25 {
            return None;
        }
        let d = mx - mn;
        let h = if mx == c[0] {
            ((c[1] - c[2]) / d).rem_euclid(6.0)
        } else if mx == c[1] {
            (c[2] - c[0]) / d + 2.0
        } else {
            (c[0] - c[1]) / d + 4.0
        };
        Some(h * 60.0)
    }

    /// The colour chart through the full post tone path (`display`: exposure, white balance,
    /// AgX + look, sRGB encode; the shader is tied to it by the constant-parity test): every patch
    /// matches a float64 transcription of Filament's AgX + look (+ the gamut-limited boost) within
    /// 0.004, chromatic patches keep their hue within 15 degrees (AgX itself turns the blue patch
    /// by ~11), and no channel clips to 0 or 1, for the identity look, the rivervale look and the
    /// a Daylight-inspired explicit look.
    #[test]
    fn colour_chart_keeps_values_hue_and_gamut() {
        let chart = colour_chart();
        let base: [[f32; 3]; 24] = [[0.4931, 0.3643, 0.3075], [0.6981, 0.5972, 0.5486], [0.4424, 0.5272, 0.6210], [0.3944, 0.4555, 0.3066], [0.5484, 0.5522, 0.6666], [0.5150, 0.6828, 0.6466], [0.7532, 0.5352, 0.3327], [0.3663, 0.4441, 0.6573], [0.7162, 0.4404, 0.4495], [0.4086, 0.2976, 0.4731], [0.6264, 0.6686, 0.3953], [0.7601, 0.6225, 0.3794], [0.2481, 0.3372, 0.6281], [0.3815, 0.5800, 0.3535], [0.6896, 0.3107, 0.3023], [0.7655, 0.6917, 0.4076], [0.6960, 0.4492, 0.5969], [0.2520, 0.5612, 0.6365], [0.7720, 0.7720, 0.7708], [0.7052, 0.7052, 0.7052], [0.6216, 0.6216, 0.6216], [0.5151, 0.5148, 0.5119], [0.3763, 0.3763, 0.3763], [0.2156, 0.2155, 0.2155]];
        let rivervale: [[f32; 3]; 24] = [[0.4849, 0.3180, 0.2436], [0.6965, 0.5600, 0.4936], [0.3788, 0.4963, 0.6227], [0.3447, 0.4268, 0.2272], [0.5110, 0.5166, 0.6717], [0.4293, 0.6678, 0.6186], [0.7783, 0.4870, 0.1989], [0.2952, 0.4065, 0.6906], [0.7445, 0.3767, 0.3928], [0.3892, 0.2467, 0.4756], [0.5911, 0.6507, 0.2632], [0.7724, 0.5874, 0.2399], [0.1555, 0.2957, 0.6773], [0.2801, 0.5646, 0.2540], [0.7289, 0.2234, 0.2253], [0.7662, 0.6670, 0.2575], [0.7157, 0.3856, 0.5879], [0.0020, 0.5382, 0.6349], [0.7522, 0.7521, 0.7504], [0.6807, 0.6807, 0.6807], [0.5922, 0.5922, 0.5922], [0.4813, 0.4808, 0.4769], [0.3394, 0.3394, 0.3394], [0.1811, 0.1811, 0.1811]];
        let legacy: [[f32; 3]; 24] = [[0.4919, 0.3252, 0.2508], [0.7014, 0.5661, 0.5002], [0.3863, 0.5029, 0.6283], [0.3519, 0.4338, 0.2347], [0.5175, 0.5230, 0.6768], [0.4372, 0.6729, 0.6241], [0.7829, 0.4939, 0.2085], [0.3032, 0.4135, 0.6960], [0.7497, 0.3843, 0.4001], [0.3965, 0.2539, 0.4826], [0.5970, 0.6560, 0.2726], [0.7766, 0.5934, 0.2497], [0.1650, 0.3030, 0.6835], [0.2893, 0.5708, 0.2621], [0.7352, 0.2323, 0.2330], [0.7703, 0.6721, 0.2677], [0.7210, 0.3931, 0.5938], [0.0062, 0.5454, 0.6428], [0.7562, 0.7560, 0.7544], [0.6855, 0.6855, 0.6855], [0.5980, 0.5980, 0.5980], [0.4879, 0.4875, 0.4836], [0.3465, 0.3465, 0.3465], [0.1877, 0.1876, 0.1876]];
        let fx = |look: AgxLook| PostFx { enabled: true, exposure: 1.0, temperature: 0.0, agx: true, look: Some(look), ..PostFx::default() };
        let cases = [
            ("base", fx(AgxLook::BASE), base),
            ("rivervale", fx(AgxLook { power: [1.1; 3], saturation: 1.3, ..AgxLook::PUNCHY }), rivervale),
            ("daylight", fx(AgxLook { power: [1.08; 3], saturation: 1.3, ..AgxLook::BASE }), legacy),
        ];
        for (name, fx, want) in cases {
            for (i, (c, w)) in chart.iter().zip(want).enumerate() {
                let d = display(*c, &fx, None);
                for k in 0..3 {
                    assert!((d[k] - w[k]).abs() < 0.004, "{name} patch {i}: {d:?} vs reference {w:?}");
                    assert!(d[k] > 0.0 && d[k] < 1.0, "{name} patch {i} clips: {d:?}");
                }
                let src = c.map(encode_srgb);
                if let (Some(h0), Some(h1)) = (hue_deg(src), hue_deg(d)) {
                    let dh = (h1 - h0).abs().min(360.0 - (h1 - h0).abs());
                    assert!(dh < 15.0, "{name} patch {i}: hue {h0:.1} -> {h1:.1}");
                }
            }
        }
    }

    #[test]
    fn s07_filament_look_leaves_aces_and_explicit_lut_independent() {
        let input = [0.18, 0.42, 0.1];
        let mut fx = PostFx { look: Some(AgxLook::GOLDEN), ..outdoor_fx() };
        let mut lut = Lut3d::identity(2);
        lut.data.fill([0.25, 0.5, 0.75]);
        let graded = display(input, &fx, None);
        let with_lut = display(input, &fx, Some((&lut, 1.0)));
        for (got, want) in with_lut.into_iter().zip([0.25, 0.5, 0.75]) {
            assert!((got - want).abs() < 1e-6, "{with_lut:?}");
        }
        assert_ne!(graded, with_lut);

        fx.agx = false;
        let aces = display(input, &fx, None);
        let key = fx.key_bits();
        fx.look = None;
        assert_eq!(aces, display(input, &fx, None));
        assert_eq!(key, fx.key_bits(), "an inactive look must not invalidate ACES");
    }

    #[test]
    fn contrast_curve_keeps_ends_pivot_and_never_crushes() {
        for c in [0.9f32, 1.0, 1.08, 1.3] {
            assert!(grade_contrast(0.0, c).abs() < 1e-7);
            assert!((grade_contrast(1.0, c) - 1.0).abs() < 1e-6);
            assert!((grade_contrast(CONTRAST_PIVOT, c) - CONTRAST_PIVOT).abs() < 1e-6);
            let mut prev = 0.0;
            for i in 1..=1000 {
                let x = i as f32 / 1000.0;
                let y = grade_contrast(x, c);
                assert!(y > prev, "not increasing at {x} (c {c})");
                assert!(y > 0.0 && (x == 1.0 || y < 1.0));
                prev = y;
            }
        }
        // The old linear contrast about 0.5 sent 0.03 to 0 at c = 1.08; the new one keeps it.
        assert!(grade_contrast(0.03, 1.08) > 0.025);
    }

    #[test]
    fn tone_toe_does_not_crush_dark_scene_values() {
        // Gate for daylight exteriors: p5 above ~0.004 display-linear. A scene value of 0.01
        // (a deep shadow under 1/16 of mid grey) must stay visibly above black.
        let fx = outdoor_fx();
        let legacy = |x: f32| display_grey(x, &fx, None);
        assert!(legacy(0.01) > 0.004 && legacy(0.003) > 0.0005);
        let mut prev = 0.0;
        for i in 0..200 {
            let x = (i as f32 * 0.1 - 14.0).exp2();
            let y = legacy(x);
            assert!(y >= prev, "legacy display not monotonic at {x}");
            prev = y;
        }
        let g = legacy(0.18 / fx.exposure);
        assert!((g / 0.18).log2().abs() < 0.34, "legacy mid grey -> {g}");
        let fx = PostFx {
            look: Some(AgxLook {power: [1.08; 3], saturation: 1.3, ..AgxLook::BASE}),
            ..fx
        };
        let d = |x: f32| display_grey(x, &fx, None);
        assert!(d(0.01) > 0.004, "0.01 -> {}", d(0.01));
        assert!(d(0.003) > 0.0005, "0.003 -> {}", d(0.003));
        // Filament's AgX sigmoid fit starts at 0.002857 with slope -0.17, so the curve dips by
        // ~2e-6 display-linear at the very bottom (x < 0.02 of the log range) before rising. That
        // is below 1/30 of the first 8-bit sRGB code (3.0e-4); allow it, nothing larger.
        let mut prev = 0.0;
        for i in 0..200 {
            let x = (i as f32 * 0.1 - 14.0).exp2();
            let y = d(x);
            assert!(y >= prev - 1e-5, "display not monotonic at {x}: {y} after {prev}");
            prev = prev.max(y);
        }
        // Mid grey stays mid grey within a third of a stop.
        let g = d(0.18 / fx.exposure);
        assert!((g / 0.18).log2().abs() < 0.34, "mid grey -> {g}");
    }

    #[test]
    fn scene_for_display_inverts_display() {
        let fx = outdoor_fx();
        for t in [0.02f32, 0.06, 0.115, 0.3] {
            let x = scene_for_display(t, &fx, None);
            assert!((display_grey(x, &fx, None) / t - 1.0).abs() < 1e-3, "{t}");
        }
        let lut = Lut3d::identity(17);
        let x = scene_for_display(0.115, &fx, Some((&lut, 1.0)));
        assert!((display_grey(x, &fx, None) / 0.115 - 1.0).abs() < 1e-2);
    }
}
