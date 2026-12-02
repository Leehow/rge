//! Weathering layers of a material family (WEATHER lane, docs/08 §8.3w).
//!
//! One `WeatherLayers` value describes how a whole family of materials (castle stone, cliff rock,
//! slate roof, ...) ages: world-space macro variation, mask-driven dirt / wear / damp, direction-
//! driven moss, lichen and rain streaks, and a per-instance tint. It is data: worlds and material
//! assignments name a family and the loader copies its layers onto every material of that family.
//! The model shader (`weather.wgsl`) reads the packed form from the material uniform; nothing here
//! is a GPU handle and nothing crosses the wire.
//! Packing and family application are pure functions of the supplied material and layer data.
//! Model weathering is spatial, with no elapsed-time input or wall-clock reads.
//!
//! Every field defaults to "off" so an unassigned material shades exactly as before.

/// Weathering layers of one material family. Colours are sRGB 0..1 in data, linear on the GPU.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct WeatherLayers {
    /// World-space macro variation: albedo value amplitude (fraction, applied as
    /// `1 + 2 * value * (patch - 0.5)` with `patch` in 0..1, so 0.25 is about +-25 %).
    pub macro_value: f32,
    /// Warm/cool shift amplitude of the same patches (fraction per channel, red vs blue).
    pub macro_hue: f32,
    /// Roughness amplitude (absolute, +-).
    pub macro_roughness: f32,
    /// Patch size in metres (2..6 m is the castle-wall band).
    pub macro_scale_m: f32,
    /// Pale grey lichen patches on exposed faces: coverage 0..1 and strength 0..1.
    pub lichen: f32,
    pub lichen_coverage: f32,
    pub lichen_scale_m: f32,
    pub lichen_srgb: [f32; 3],
    /// Dirt in joints and under ledges (cavity mask, or material occlusion without masks).
    pub cavity_dirt: f32,
    pub dirt_srgb: [f32; 3],
    /// Pale wear on arrises (edge mask; needs `masks`).
    pub edge_wear: f32,
    /// Damp darkening band above the object's base, metres, and its strength.
    pub base_height_m: f32,
    pub base_damp: f32,
    /// Moss strength, and how much up-facing / shaded (away from the sun) faces attract it.
    pub moss: f32,
    pub moss_up: f32,
    pub moss_shade: f32,
    pub moss_coverage: f32,
    pub moss_scale_m: f32,
    pub moss_srgb: [f32; 3],
    /// Dark rain streaks on steep faces, running down `streak_length_m` from the object's top
    /// (parapets, embrasures) and from cavities (sills, corbels); `streak_scale_m` = column width.
    pub streaks: f32,
    pub streak_length_m: f32,
    pub streak_scale_m: f32,
    /// Per-instance value and warm/cool offset amplitude (two identical pieces never match).
    pub instance_value: f32,
    pub instance_hue: f32,
    /// Per-stone-block world-space value variation amplitude (fraction, gated on proud stone
    /// texels so each block reads slightly lighter/darker without soft cloudy blotches).
    pub block_value: f32,
    /// Stone course height scale in metres for per-block variation (e.g. 0.40 m for 30-50 cm
    /// castle wall courses).
    pub block_scale_m: f32,
    /// Lighter rain/lime wash band strength under the object/parapet top (0..1), cut through by
    /// dark rain streaks and modulated by proud stone texels.
    pub top_wash: f32,
    /// Vertical reach of the top wash band below the object top, metres.
    pub top_wash_height_m: f32,
    /// The mesh carries baked weather masks (docs/04 §11.3w, `agf-weather-masks/0.1`: glTF
    /// `COLOR_0` RGBA = edge wear, cavity/AO, height-above-ground gradient, streak source), stored
    /// in a separate optional mesh-part stream. Without them cavity falls back to material
    /// occlusion, height to the object's base, streaks to the object's top; edge wear is off.
    /// Set by the importer from the mesh, not by family data ([`apply`] keeps the part's own).
    pub masks: bool,
    /// Height over which the baked B channel falls from 1 (ground) to 0 (library entry
    /// `weather_masks.height_ref_m`, default 2.5 m).
    pub masks_height_ref_m: f32,
    /// Never weathered (flags, banners, glass, metal fittings; glTF material
    /// `extras.agf_weather = "protect"`). Set by the importer, kept by [`apply`].
    pub protect: bool,
}

impl Default for WeatherLayers {
    fn default() -> Self {
        Self {
            macro_value: 0.0,
            macro_hue: 0.0,
            macro_roughness: 0.0,
            macro_scale_m: 4.0,
            lichen: 0.0,
            lichen_coverage: 0.25,
            lichen_scale_m: 2.0,
            lichen_srgb: [0.62, 0.62, 0.58],
            cavity_dirt: 0.0,
            dirt_srgb: [0.45, 0.42, 0.38],
            edge_wear: 0.0,
            base_height_m: 1.5,
            base_damp: 0.0,
            moss: 0.0,
            moss_up: 1.0,
            moss_shade: 0.5,
            moss_coverage: 0.3,
            moss_scale_m: 0.8,
            moss_srgb: [0.30, 0.34, 0.20],
            streaks: 0.0,
            streak_length_m: 4.0,
            streak_scale_m: 0.6,
            instance_value: 0.0,
            instance_hue: 0.0,
            block_value: 0.0,
            block_scale_m: 0.4,
            top_wash: 0.0,
            top_wash_height_m: 1.6,
            masks: false,
            masks_height_ref_m: 2.5,
            protect: false,
        }
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn lin3(c: [f32; 3]) -> [f32; 3] {
    c.map(srgb_to_linear)
}

fn inv(m: f32) -> f32 {
    if m > 1e-3 { 1.0 / m } else { 0.0 }
}

impl WeatherLayers {
    /// Any layer on (the shader skips the whole stack otherwise).
    pub fn is_active(&self) -> bool {
        !self.protect
            && [
                self.macro_value,
                self.macro_hue,
                self.macro_roughness,
                self.lichen,
                self.cavity_dirt,
                self.edge_wear,
                self.base_damp,
                self.moss,
                self.streaks,
                self.instance_value,
                self.instance_hue,
                self.block_value,
                self.top_wash,
            ]
            .iter()
            .any(|v| *v > 0.0)
    }

    /// Range-checked copy (bad data cannot blow out a material).
    pub fn sanitized(&self) -> Self {
        let u = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let m = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        let c = |v: [f32; 3]| v.map(u);
        Self {
            macro_value: m(self.macro_value, 0.0, 0.5, 0.0),
            macro_hue: m(self.macro_hue, 0.0, 0.3, 0.0),
            macro_roughness: m(self.macro_roughness, 0.0, 0.5, 0.0),
            macro_scale_m: m(self.macro_scale_m, 0.25, 64.0, 4.0),
            lichen: u(self.lichen),
            lichen_coverage: u(self.lichen_coverage),
            lichen_scale_m: m(self.lichen_scale_m, 0.1, 32.0, 2.0),
            lichen_srgb: c(self.lichen_srgb),
            cavity_dirt: u(self.cavity_dirt),
            dirt_srgb: c(self.dirt_srgb),
            edge_wear: u(self.edge_wear),
            base_height_m: m(self.base_height_m, 0.0, 20.0, 1.5),
            base_damp: u(self.base_damp),
            moss: u(self.moss),
            moss_up: u(self.moss_up),
            moss_shade: u(self.moss_shade),
            moss_coverage: u(self.moss_coverage),
            moss_scale_m: m(self.moss_scale_m, 0.05, 16.0, 0.8),
            moss_srgb: c(self.moss_srgb),
            streaks: u(self.streaks),
            streak_length_m: m(self.streak_length_m, 0.1, 40.0, 4.0),
            streak_scale_m: m(self.streak_scale_m, 0.05, 8.0, 0.6),
            instance_value: m(self.instance_value, 0.0, 0.3, 0.0),
            instance_hue: m(self.instance_hue, 0.0, 0.2, 0.0),
            block_value: m(self.block_value, 0.0, 0.35, 0.0),
            block_scale_m: m(self.block_scale_m, 0.1, 2.0, 0.4),
            top_wash: u(self.top_wash),
            top_wash_height_m: m(self.top_wash_height_m, 0.2, 8.0, 1.6),
            masks: self.masks,
            masks_height_ref_m: m(self.masks_height_ref_m, 0.1, 20.0, 2.5),
            protect: self.protect,
        }
    }

    /// Packed form read by `weather.wgsl` (`WeatherGpu`, 9 x vec4f). Layout:
    /// 0 macro (value, hue, roughness, 1/scale), 1 lichen (strength, coverage, 1/scale, edge wear),
    /// 2 lichen rgb + cavity dirt, 3 dirt rgb + base damp, 4 moss (strength, up, shade, coverage),
    /// 5 moss rgb + 1/moss scale, 6 streaks (strength, 1/length, 1/scale, base height m),
    /// 7 (instance value, instance hue, mask height ref m, reserved),
    /// 8 (block value, 1/block scale, top wash, 1/top wash height).
    pub fn pack(&self) -> [[f32; 4]; 9] {
        let s = self.sanitized();
        let [lr, lg, lb] = lin3(s.lichen_srgb);
        let [dr, dg, db] = lin3(s.dirt_srgb);
        let [mr, mg, mb] = lin3(s.moss_srgb);
        [
            [
                s.macro_value,
                s.macro_hue,
                s.macro_roughness,
                inv(s.macro_scale_m),
            ],
            [
                s.lichen,
                s.lichen_coverage,
                inv(s.lichen_scale_m),
                s.edge_wear,
            ],
            [lr, lg, lb, s.cavity_dirt],
            [dr, dg, db, s.base_damp],
            [s.moss, s.moss_up, s.moss_shade, s.moss_coverage],
            [mr, mg, mb, inv(s.moss_scale_m)],
            [
                s.streaks,
                inv(s.streak_length_m),
                inv(s.streak_scale_m),
                s.base_height_m,
            ],
            [s.instance_value, s.instance_hue, s.masks_height_ref_m, 0.0],
            [
                s.block_value,
                inv(s.block_scale_m),
                s.top_wash,
                inv(s.top_wash_height_m),
            ],
        ]
    }
}

/// Named families plus the rules that pick a family for a material (world / assignment data).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct WeatherFamilies {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub families: std::collections::BTreeMap<String, WeatherLayers>,
    /// PBR role (e.g. `mat:fieldstone_wall`) -> family.
    pub roles: std::collections::BTreeMap<String, String>,
    /// Model library id (e.g. `tripo_castle_aged_keep`) -> family.
    pub models: std::collections::BTreeMap<String, String>,
    /// Model library id prefix (e.g. `arch_`, `fabcliff_`) -> family (longest prefix wins when no
    /// exact `models` entry matches).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub model_prefixes: std::collections::BTreeMap<String, String>,
    /// Model family -> exact glTF material name -> override; other parts retain the model family.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub materials:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, WeatherMaterial>>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WeatherMaterial {
    pub family: String,
    /// Replace opaque base-colour RGB (not normals or roughness), in sRGB 0..1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_srgb: Option<[f32; 3]>,
}

impl WeatherMaterial {
    pub fn base_linear(&self) -> Option<[f32; 3]> {
        self.base_srgb.map(lin3)
    }
}

impl WeatherFamilies {
    pub fn for_role(&self, role: &str) -> Option<WeatherLayers> {
        self.roles
            .get(role)
            .and_then(|f| self.families.get(f))
            .copied()
    }
    pub fn for_model(&self, id: &str) -> Option<WeatherLayers> {
        self.model_family(id)
            .and_then(|f| self.families.get(f))
            .copied()
    }
    pub fn model_family(&self, id: &str) -> Option<&str> {
        if let Some(f) = self.models.get(id) {
            return Some(f);
        }
        self.model_prefixes
            .iter()
            .filter(|(p, _)| id.starts_with(p.as_str()))
            .max_by_key(|(p, _)| p.len())
            .map(|(_, f)| f.as_str())
    }
    /// Every rule names a known family.
    pub fn validate(&self) -> Result<(), String> {
        for (k, f) in self
            .roles
            .iter()
            .chain(self.models.iter())
            .chain(self.model_prefixes.iter())
        {
            if !self.families.contains_key(f) {
                return Err(format!("weathering rule `{k}` names unknown family `{f}`"));
            }
        }
        for (source, materials) in &self.materials {
            if !self.families.contains_key(source) {
                return Err(format!(
                    "material overrides name unknown model family `{source}`"
                ));
            }
            for (name, material) in materials {
                if !self.families.contains_key(&material.family) {
                    return Err(format!(
                        "material `{source}/{name}` names unknown family `{}`",
                        material.family
                    ));
                }
                if material
                    .base_srgb
                    .is_some_and(|rgb| rgb.iter().any(|v| !(0.0..=1.0).contains(v)))
                {
                    return Err(format!(
                        "material `{source}/{name}` has base_srgb outside 0..1"
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Apply a family's `layers` to every opaque, non-foliage, unprotected part of a mesh (the shader
/// skips blended and metal materials anyway). The part's own `masks` / `protect` (mesh data) are
/// kept.
pub fn apply(mesh: &mut crate::mesh::Mesh, layers: &WeatherLayers) {
    for p in &mut mesh.parts {
        apply_material(&mut p.material, layers);
    }
}

pub fn apply_material(material: &mut crate::mesh::Material, layers: &WeatherLayers) {
    let own = material.weather;
    if own.protect || material.foliage || material.blend || material.impostor > 0 {
        return;
    }
    material.weather = WeatherLayers {
        masks: own.masks,
        masks_height_ref_m: own.masks_height_ref_m,
        protect: false,
        ..*layers
    };
}
