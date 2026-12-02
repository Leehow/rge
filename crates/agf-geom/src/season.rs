//! Pure-CPU global four-season model (Spring / Summer / Autumn / Winter).
//!
//! Strictly opt-in (`SeasonState::default()` has `active: false` and packs all-zero GPU uniforms),
//! deterministic, and free of IO/env/global state so every world-build stage closure stays pure.
use serde::{Deserialize, Serialize};

/// Discrete cardinal season corresponding to integer phases `0.0..4.0`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Season {
    Spring,
    #[default]
    Summer,
    Autumn,
    Winter,
}

impl Season {
    /// Continuous phase in `[0.0, 4.0)`: `0.0` Spring, `1.0` Summer, `2.0` Autumn, `3.0` Winter.
    pub const fn phase(self) -> f32 {
        match self {
            Self::Spring => 0.0,
            Self::Summer => 1.0,
            Self::Autumn => 2.0,
            Self::Winter => 3.0,
        }
    }

    /// Canonical lowercase identifier used in JSON, CLI flags, and Luau scripts.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spring => "spring",
            Self::Summer => "summer",
            Self::Autumn => "autumn",
            Self::Winter => "winter",
        }
    }

    /// Localized Chinese label for HUD display and toasts.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Spring => "春意盎然",
            Self::Summer => "盛夏葱郁",
            Self::Autumn => "金秋红叶",
            Self::Winter => "凛冬瑞雪",
        }
    }

    /// Next season in chronological order (`Spring -> Summer -> Autumn -> Winter -> Spring`).
    pub const fn next(self) -> Self {
        match self {
            Self::Spring => Self::Summer,
            Self::Summer => Self::Autumn,
            Self::Autumn => Self::Winter,
            Self::Winter => Self::Spring,
        }
    }

    /// Parse a season name (English or Chinese, case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "spring" | "春" | "春季" | "春意盎然" => Some(Self::Spring),
            "summer" | "夏" | "夏季" | "盛夏葱郁" => Some(Self::Summer),
            "autumn" | "fall" | "秋" | "秋季" | "金秋红叶" => Some(Self::Autumn),
            "winter" | "冬" | "冬季" | "凛冬瑞雪" => Some(Self::Winter),
            _ => None,
        }
    }

    /// Nearest discrete cardinal season for a continuous phase (wraps modulo `4.0`).
    pub fn from_phase(phase: f32) -> Self {
        let p = wrap_phase(phase);
        if !(0.5..3.5).contains(&p) {
            Self::Spring
        } else if p < 1.5 {
            Self::Summer
        } else if p < 2.5 {
            Self::Autumn
        } else {
            Self::Winter
        }
    }
}

/// Default altitude floor (m) below which seasonal snow fades out; `-1000.0` covers valleys.
pub const DEFAULT_SNOW_ALTITUDE_M: f32 = -1000.0;
/// Default slope falloff sharpness for seasonal snow accumulation.
pub const DEFAULT_SNOW_SLOPE_SHARPNESS: f32 = 1.0;
/// Default strength multiplier for seasonal foliage hue/bloom shifts.
pub const DEFAULT_LEAF_TINT_STRENGTH: f32 = 1.0;

/// Continuous GPU-ready seasonal shading parameters.
///
/// Default is strictly inactive (`active: false`), which packs `[0.0; 4]` into both `LightingData`
/// seasonal vectors so default-OFF shaders take their early-out and remain bit-identical.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeasonState {
    /// Continuous seasonal phase in `[0.0, 4.0)`: `0` Spring, `1` Summer, `2` Autumn, `3` Winter.
    pub season_phase: f32,
    /// Spring fresh emerald grass + blossom accent weight `[0, 1]`.
    pub spring_bloom: f32,
    /// Autumn crimson/orange/gold canopy + ochre meadow & leaf litter weight `[0, 1]`.
    pub autumn_foliage: f32,
    /// Winter snow blanket & roof/ledge/crown accumulation weight `[0, 1]`.
    pub snow_cover: f32,
    /// Winter glacial water tint & shoreline/shallow ice sheet weight `[0, 1]`.
    pub ice_cover: f32,
    /// World altitude (m) above which seasonal snow accumulates cleanly.
    pub snow_altitude_m: f32,
    /// Slope sharpness multiplier controlling how cleanly steep cliffs shed snow.
    pub snow_slope_sharpness: f32,
    /// Intensity multiplier for seasonal leaf tinting (default `1.0`).
    pub leaf_tint_strength: f32,
    /// Master enable flag; `false` forces all GPU uniform words to `0.0`.
    pub active: bool,
}

impl Default for SeasonState {
    fn default() -> Self {
        Self {
            season_phase: Season::Summer.phase(),
            spring_bloom: 0.0,
            autumn_foliage: 0.0,
            snow_cover: 0.0,
            ice_cover: 0.0,
            snow_altitude_m: DEFAULT_SNOW_ALTITUDE_M,
            snow_slope_sharpness: DEFAULT_SNOW_SLOPE_SHARPNESS,
            leaf_tint_strength: DEFAULT_LEAF_TINT_STRENGTH,
            active: false,
        }
    }
}

#[inline]
fn wrap_phase(phase: f32) -> f32 {
    if phase.is_finite() {
        phase.rem_euclid(4.0)
    } else {
        Season::Summer.phase()
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl SeasonState {
    /// Evaluate a smooth, periodic, C1-continuous seasonal state at `phase` in `[0.0, 4.0)`.
    ///
    /// Cardinal phases yield crisp pure seasons:
    /// - `0.0` (Spring): `spring_bloom = 1.0`, others `0.0`
    /// - `1.0` (Summer): all seasonal overlays `0.0` (lush green summer baseline)
    /// - `2.0` (Autumn): `autumn_foliage = 1.0`, others `0.0`
    /// - `3.0` (Winter): `snow_cover = 1.0`, `ice_cover = 1.0`, others `0.0`
    pub fn from_phase(phase: f32) -> Self {
        let p = wrap_phase(phase);
        // Spring bloom peaks at 0.0 / 4.0, eases cleanly to 0 before Summer (1.0),
        // and starts emerging as Winter thaws after 3.30.
        let spring_bloom = if p <= 1.0 {
            1.0 - smoothstep(0.0, 0.90, p)
        } else if p >= 3.30 {
            smoothstep(3.30, 4.0, p)
        } else {
            0.0
        };
        // Autumn foliage builds smoothly from Summer (1.0) to peak at Autumn (2.0),
        // then fades away into Winter (3.0).
        let autumn_foliage = if (1.0..=2.0).contains(&p) {
            smoothstep(1.0, 2.0, p)
        } else if (2.0..=3.0).contains(&p) {
            1.0 - smoothstep(2.0, 3.0, p)
        } else {
            0.0
        };
        // Winter snow rises from late Autumn (2.15) to full blanket at Winter (3.0),
        // then melts smoothly as Spring approaches (3.0 -> 3.92).
        let snow_cover = if (2.15..=3.0).contains(&p) {
            smoothstep(2.15, 3.0, p)
        } else if (3.0..=3.92).contains(&p) {
            1.0 - smoothstep(3.0, 3.92, p)
        } else {
            0.0
        };
        // River & shore ice freezes slightly after first snow (2.35 -> 3.0) and thaws earlier (3.0 -> 3.78).
        let ice_cover = if (2.35..=3.0).contains(&p) {
            smoothstep(2.35, 3.0, p)
        } else if (3.0..=3.78).contains(&p) {
            1.0 - smoothstep(3.0, 3.78, p)
        } else {
            0.0
        };
        Self {
            season_phase: p,
            spring_bloom,
            autumn_foliage,
            snow_cover,
            ice_cover,
            snow_altitude_m: DEFAULT_SNOW_ALTITUDE_M,
            snow_slope_sharpness: DEFAULT_SNOW_SLOPE_SHARPNESS,
            leaf_tint_strength: DEFAULT_LEAF_TINT_STRENGTH,
            active: true,
        }
    }

    /// Construct the cardinal active state for `season`.
    pub fn from_season(season: Season) -> Self {
        Self::from_phase(season.phase())
    }

    /// Nearest discrete cardinal season.
    pub fn current_season(&self) -> Season {
        Season::from_phase(self.season_phase)
    }

    /// Pack into `(season_a, season_b)` tail uniforms for `LightingData`.
    ///
    /// - `season_a = [snow_cover, autumn_foliage, spring_bloom, ice_cover]`
    /// - `season_b = [snow_altitude_m, snow_slope_sharpness, leaf_tint_strength, active]`
    ///
    /// Returns `([0.0; 4], [0.0; 4])` whenever `!self.active`.
    pub fn gpu_words(&self) -> ([f32; 4], [f32; 4]) {
        if !self.active {
            return ([0.0; 4], [0.0; 4]);
        }
        let clamp01 = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let alt = if self.snow_altitude_m.is_finite() {
            self.snow_altitude_m.clamp(-10_000.0, 10_000.0)
        } else {
            DEFAULT_SNOW_ALTITUDE_M
        };
        let sharp = if self.snow_slope_sharpness.is_finite() {
            self.snow_slope_sharpness.clamp(0.1, 4.0)
        } else {
            DEFAULT_SNOW_SLOPE_SHARPNESS
        };
        let leaf = if self.leaf_tint_strength.is_finite() {
            self.leaf_tint_strength.clamp(0.0, 2.0)
        } else {
            DEFAULT_LEAF_TINT_STRENGTH
        };
        (
            [
                clamp01(self.snow_cover),
                clamp01(self.autumn_foliage),
                clamp01(self.spring_bloom),
                clamp01(self.ice_cover),
            ],
            [alt, sharp, leaf, 1.0],
        )
    }

    /// Deterministic hash words for render-target caching; returns all zeros when inactive.
    pub fn key_bits(&self) -> [u32; 8] {
        let (a, b) = self.gpu_words();
        [
            a[0].to_bits(),
            a[1].to_bits(),
            a[2].to_bits(),
            a[3].to_bits(),
            b[0].to_bits(),
            b[1].to_bits(),
            b[2].to_bits(),
            b[3].to_bits(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_season_state_is_inactive_and_zero_packed() {
        let off = SeasonState::default();
        assert!(!off.active);
        assert_eq!(off.gpu_words(), ([0.0; 4], [0.0; 4]));
        assert_eq!(off.key_bits(), [0; 8]);
    }

    #[test]
    fn cardinal_seasons_and_labels() {
        let cases = [
            (Season::Spring, 0.0, "spring", "春意盎然", (1.0, 0.0, 0.0, 0.0)),
            (Season::Summer, 1.0, "summer", "盛夏葱郁", (0.0, 0.0, 0.0, 0.0)),
            (Season::Autumn, 2.0, "autumn", "金秋红叶", (0.0, 1.0, 0.0, 0.0)),
            (Season::Winter, 3.0, "winter", "凛冬瑞雪", (0.0, 0.0, 1.0, 1.0)),
        ];
        for (season, phase, name, zh, (bloom, autumn, snow, ice)) in cases {
            assert_eq!(season.phase(), phase);
            assert_eq!(season.as_str(), name);
            assert_eq!(season.label_zh(), zh);
            assert_eq!(Season::parse(name), Some(season));
            assert_eq!(Season::parse(zh), Some(season));
            let s = SeasonState::from_season(season);
            assert!(s.active);
            assert_eq!(s.current_season(), season);
            assert!((s.spring_bloom - bloom).abs() < 1e-6);
            assert!((s.autumn_foliage - autumn).abs() < 1e-6);
            assert!((s.snow_cover - snow).abs() < 1e-6);
            assert!((s.ice_cover - ice).abs() < 1e-6);
            let (a, b) = s.gpu_words();
            assert_eq!(a, [snow, autumn, bloom, ice]);
            assert_eq!(b[3], 1.0);
        }
        assert_eq!(Season::parse("fall"), Some(Season::Autumn));
        assert_eq!(Season::parse("monsoon"), None);
        assert_eq!(Season::Spring.next(), Season::Summer);
        assert_eq!(Season::Summer.next(), Season::Autumn);
        assert_eq!(Season::Autumn.next(), Season::Winter);
        assert_eq!(Season::Winter.next(), Season::Spring);
    }

    #[test]
    fn from_phase_is_periodic_and_continuous_across_full_cycle() {
        assert_eq!(SeasonState::from_phase(0.0), SeasonState::from_phase(4.0));
        assert_eq!(SeasonState::from_phase(1.25), SeasonState::from_phase(5.25));
        assert_eq!(SeasonState::from_phase(3.5), SeasonState::from_phase(-0.5));
        let steps = 400;
        let mut prev = SeasonState::from_phase(0.0);
        for i in 1..=steps {
            let p = 4.0 * i as f32 / steps as f32;
            let cur = SeasonState::from_phase(p);
            assert!(cur.active);
            for (v, old) in [
                (cur.spring_bloom, prev.spring_bloom),
                (cur.autumn_foliage, prev.autumn_foliage),
                (cur.snow_cover, prev.snow_cover),
                (cur.ice_cover, prev.ice_cover),
            ] {
                assert!((0.0..=1.0).contains(&v), "phase {p}: weight {v} out of range");
                assert!((v - old).abs() < 0.05, "phase {p}: jump {} -> {}", old, v);
            }
            prev = cur;
        }
    }
}
