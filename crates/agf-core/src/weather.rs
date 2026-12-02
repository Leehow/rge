//! Weathering layers of a material family (WEATHER lane, docs/08 §8.3w).
//!
//! Pure data types and packing live in `agf_geom::weather` (leaf crate shared with `agf_geom::mesh`);
//! this module re-exports them and provides the JSON mapping helper for legacy P-2 / P-9b
//! `weathering` blocks.

pub use agf_geom::weather::*;

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Map a P-2 / P-9b world `weathering` block (`growth`, `grime`, `moss`; docs/08 §8.3e,
/// `surface.wgsl`) onto [`WeatherLayers`], so worlds written for that model-weathering path keep
/// working when `weather.wgsl` replaces it (docs/08 §8.3w table). Keys that have no
/// model-weathering meaning here (`wet`, `parallax`, `receivers`, decals) are ignored.
/// The mapping is at least as strong: P-9b's variation `w` was +-0.6 w on a narrow fbm
/// (p5..p95 about +-0.13 at w = 0.5); here `macro_value = 0.5 w` on the widened patch
/// (about +-0.22 at w = 0.5).
pub fn from_surface_weathering(v: &serde_json::Value) -> WeatherLayers {
    let f = |p: &str, d: f32| {
        v.pointer(p)
            .and_then(serde_json::Value::as_f64)
            .map_or(d, |x| x as f32)
    };
    let rgb = |p: &str, d: [f32; 3]| {
        v.pointer(p)
            .and_then(serde_json::Value::as_array)
            .filter(|a| a.len() >= 3)
            .map_or(d, |a| {
                [0, 1, 2].map(|i| linear_to_srgb(a[i].as_f64().unwrap_or(0.0) as f32))
            })
    };
    let d = WeatherLayers::default();
    let grime = f("/grime/strength", 0.0);
    WeatherLayers {
        macro_value: 0.5 * f("/growth/variation", 0.0),
        macro_scale_m: f("/growth/variation_scale_m", d.macro_scale_m),
        streaks: f("/growth/streaks", 0.0),
        streak_scale_m: 0.3 * f("/growth/streak_scale_m", d.streak_scale_m / 0.3),
        moss_shade: f("/growth/north", 0.0),
        cavity_dirt: grime * f("/grime/cavity", 1.0).max(f("/grime/occlusion", 0.0)),
        base_damp: grime,
        base_height_m: f("/grime/height_m", d.base_height_m),
        dirt_srgb: rgb("/grime/color", d.dirt_srgb),
        moss: f("/moss/strength", 0.0),
        moss_coverage: f("/moss/coverage", d.moss_coverage),
        moss_scale_m: f("/moss/noise_scale_m", d.moss_scale_m),
        moss_srgb: rgb("/moss/color", d.moss_srgb),
        ..d
    }
    .sanitized()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_off_and_packs_off() {
        let d = WeatherLayers::default();
        assert!(!d.is_active());
        assert_eq!(d.pack()[7][3], 0.0);
    }

    #[test]
    fn data_is_clamped_and_colours_are_linear() {
        let w: WeatherLayers = serde_json::from_str(
            r#"{"macro_value": 9, "macro_scale_m": 0, "moss": 0.5, "moss_srgb": [0.5, 0.5, 0.5]}"#,
        )
        .unwrap();
        let p = w.pack();
        assert_eq!(p[0][0], 0.5);
        assert_eq!(p[0][3], 1.0 / 0.25);
        assert!((p[5][0] - 0.2140).abs() < 1e-3);
        assert!(w.sanitized().is_active());
    }

    #[test]
    fn weather_pack_repeats_exactly_across_interleaved_inputs() {
        let a = WeatherLayers {
            macro_value: 0.2,
            moss: 0.45,
            streaks: 0.35,
            masks: true,
            masks_height_ref_m: 2.8,
            ..WeatherLayers::default()
        };
        let b = WeatherLayers { streaks: 0.7, ..a };
        let packed = |w: WeatherLayers| w.pack().map(|row| row.map(f32::to_bits));
        let first_a = packed(a);
        assert!(a.is_active());
        assert_ne!(first_a, packed(b), "explicit layer parameters change the result");
        assert_eq!(first_a, packed(a), "independent packing must not affect a later call");
    }

    #[test]
    fn unknown_fields_and_dangling_rules_are_rejected() {
        assert!(serde_json::from_str::<WeatherLayers>(r#"{"mos": 1}"#).is_err());
        let f: WeatherFamilies = serde_json::from_str(
            r#"{"families": {"stone": {"moss": 0.4}}, "roles": {"mat:x": "rock"}}"#,
        )
        .unwrap();
        assert!(f.validate().is_err());
    }

    #[test]
    fn p9b_weathering_block_maps_at_least_as_strong() {
        let v: serde_json::Value = serde_json::from_str(r#"{"growth": {"north": 0.6, "streaks": 0.35, "streak_scale_m": 2.2, "variation": 0.5, "variation_scale_m": 4.0},
            "grime": {"strength": 0.45, "height_m": 1.5, "cavity": 0.85, "occlusion": 0.6, "color": [0.56, 0.51, 0.44]},
            "moss": {"strength": 0.6, "coverage": 0.32, "noise_scale_m": 0.7, "color": [0.075, 0.105, 0.035]}, "wet": {"wetness": 0.2}}"#).unwrap();
        let w = from_surface_weathering(&v);
        assert_eq!((w.macro_value, w.macro_scale_m), (0.25, 4.0));
        assert!((w.streak_scale_m - 0.66).abs() < 1e-4 && w.streaks == 0.35 && w.moss_shade == 0.6);
        assert!(
            (w.cavity_dirt - 0.3825).abs() < 1e-4 && w.base_damp == 0.45 && w.base_height_m == 1.5
        );
        assert!(w.moss == 0.6 && w.moss_coverage == 0.32 && w.moss_srgb[1] > 0.3);
        assert!(w.is_active());
    }

    #[test]
    fn weather_family_fixture_parses_and_validates() {
        let f: WeatherFamilies = serde_json::from_str(r#"{"families":{"stone":{"moss":0.4}},"roles":{"mat:fieldstone_wall":"stone"},"models":{"test_keep":"stone"}}"#).unwrap();
        f.validate().unwrap();
        assert!(
            f.for_role("mat:fieldstone_wall")
                .is_some_and(|w| w.is_active())
        );
        assert!(f.for_model("test_keep").is_some());
    }

    #[test]
    fn model_prefix_rules_match_longest_and_validate() {
        let f: WeatherFamilies = serde_json::from_str(
            r#"{
            "families": {"stone": {"moss": 0.4}, "rock": {"moss": 0.6}},
            "models": {"arch_special": "rock"},
            "model_prefixes": {"arch_": "stone", "fabcliff_": "rock"}
        }"#,
        )
        .unwrap();
        f.validate().unwrap();
        assert_eq!(f.for_model("arch_wall_1").unwrap().moss, 0.4);
        assert_eq!(f.for_model("arch_special").unwrap().moss, 0.6);
        assert_eq!(f.for_model("fabcliff_face_wall").unwrap().moss, 0.6);
        assert!(f.for_model("other_prop").is_none());
        let bad: WeatherFamilies = serde_json::from_str(
            r#"{
            "families": {"stone": {"moss": 0.4}},
            "model_prefixes": {"fabcliff_": "missing"}
        }"#,
        )
        .unwrap();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn protected_parts_stay_off() {
        let p = WeatherLayers {
            moss: 0.5,
            protect: true,
            ..Default::default()
        };
        assert!(!p.is_active());
        assert_eq!(p.pack()[7][3], 0.0);
    }

    #[test]
    fn block_variation_and_top_wash_pack_into_slot_8() {
        let w: WeatherLayers = serde_json::from_str(r#"{"block_value": 0.14, "block_scale_m": 0.4, "top_wash": 0.28, "top_wash_height_m": 2.0}"#).unwrap();
        assert!(w.is_active());
        let p = w.pack();
        assert!((p[8][0] - 0.14).abs() < 1e-6);
        assert!((p[8][1] - 2.5).abs() < 1e-6);
        assert!((p[8][2] - 0.28).abs() < 1e-6);
        assert!((p[8][3] - 0.5).abs() < 1e-6);
    }
}
