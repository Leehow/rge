//! Tiered hot-edit engine for `agf-world/0.1` scenes, materials, and cameras.
//!
//! Classifies incoming world JSON edits into the cheapest valid rebuild tier:
//! - [`RebuildTier::None`]: no effective change;
//! - [`RebuildTier::CameraOnly`]: re-resolves camera poses/lenses/paths without touching the scene;
//! - [`RebuildTier::MaterialUniform`]: updates GPU material uniform buffers in-place (`queue.write_buffer`);
//! - [`RebuildTier::UniformOnly`]: updates foliage lighting or sky/atmosphere/water look/clouds/render/GI/weathering/layer rules in-place;
//! - [`RebuildTier::ScatterLayer`]: rebuilds ONLY changed scatter rules (plus overlapping subsequent rules for 100% parity);
//! - [`RebuildTier::TerrainCached`]: full structural rebuild backed by the SHA-256 terrain heightfield cache.
use crate::{
    outdoor_world::TimeOfDay,
    scene_gate::GateCamera,
    world_builder::{self, WorldBundle},
};
use agf_assets::world::{
    AtmosphereDesc, CameraDesc, CorridorDesc, FrameDressing, RenderDesc, ScatteringDesc,
    SunShaftDebugView, SunShaftMethod, SunShaftResolution, SunShaftsDesc, TreesDesc, ValleyFogDesc,
    WorldChainEntry, WorldDesc,
};
use agf_core::{
    Scene, Shape,
    mesh::{Material, Mesh},
};
use agf_geom::Polyline;
use agf_render::Renderer;
use agf_wb_scatter::{ScatterDesc, ScatterSource, ScatterWorld};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

/// Tier of work performed to apply a hot edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RebuildTier {
    None,
    CameraOnly,
    MaterialUniform,
    UniformOnly,
    ScatterLayer,
    TerrainCached,
}

impl RebuildTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::CameraOnly => "camera_only",
            Self::MaterialUniform => "material_uniform",
            Self::UniformOnly => "uniform_only",
            Self::ScatterLayer => "scatter_layer",
            Self::TerrainCached => "terrain_cached",
        }
    }
}

/// Classification of the differences between two [`WorldDesc`] values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldDiffPlan {
    pub tier: RebuildTier,
    pub changed_fields: Vec<&'static str>,
    pub changed_scatter_ids: Vec<String>,
    pub cameras_changed: bool,
    pub uniform_fields_changed: bool,
    pub layers_changed: bool,
    foliage_lighting_changed: bool,
    look_uniforms_changed: bool,
}

fn has_grass_generator(desc: &WorldDesc) -> bool {
    desc.scatter.iter().any(|r| {
        matches!(
            &r.source,
            Some(ScatterSource::Generator { generator, .. }) if generator == "grass"
        )
    })
}

// The cold builder consumes camera data for vegetation/geometry as well as poses. Compare
// ordered build inputs, not entire cameras: a follow-rig edit must not invalidate geometry.
fn camera_build_inputs_changed(old: &[CameraDesc], new: &[CameraDesc]) -> bool {
    fn corridors(cams: &[CameraDesc]) -> impl Iterator<Item = ([f64; 2], [f64; 2], &CorridorDesc)> {
        cams.iter().filter_map(|cam| {
            // New camera fields must be classified instead of inheriting CameraOnly.
            let CameraDesc {
                name: _,
                eye,
                target,
                fov_deg: _,
                time_of_day: _,
                focal_length_mm: _,
                sensor_height_mm: _,
                aperture_f: _,
                focus_distance_m: _,
                rig: _,
                eye_height_m: _,
                hero: _,
                exposure_bias_ev: _,
                lut: _,
                lut_strength: _,
                composition: _,
                light_rig: _,
                corridor,
                frame_dressing: _,
            } = cam;
            corridor.as_ref().map(|corridor| {
                (
                    [eye[0].unwrap_or(0.0), eye[2].unwrap_or(0.0)],
                    corridor.to_m.unwrap_or([target[0], target[2]]),
                    corridor,
                )
            })
        })
    }

    fn dressing(
        cams: &[CameraDesc],
    ) -> impl Iterator<Item = ([Option<f64>; 2], [f64; 2], f64, &[FrameDressing])> {
        cams.iter().filter_map(|cam| {
            (!cam.frame_dressing.is_empty()).then(|| {
                (
                    [cam.eye[0], cam.eye[2]],
                    [cam.target[0], cam.target[2]],
                    cam.fov_y_rad(),
                    cam.frame_dressing.as_slice(),
                )
            })
        })
    }

    fn c1_composition(
        cams: &[CameraDesc],
    ) -> impl Iterator<Item = (&str, Option<f64>, &[agf_assets::composition::ElementDesc])> {
        cams.iter().filter_map(|cam| {
            let c = cam.composition.as_ref()?;
            (c.value_separation_min.is_some() || !c.elements.is_empty()).then_some((
                cam.name.as_str(),
                c.value_separation_min,
                c.elements.as_slice(),
            ))
        })
    }

    corridors(old).ne(corridors(new))
        || dressing(old).ne(dressing(new))
        || c1_composition(old).ne(c1_composition(new))
}

/// Classify the exact minimal [`RebuildTier`] required to transition from `old` to `new`.
pub fn classify_world_diff(old: &WorldDesc, new: &WorldDesc) -> WorldDiffPlan {
    let mut changed_fields: Vec<&'static str> = Vec::new();
    let mut structural = false;

    // Fields in an entirely structural subtree are compared as a whole, so newly added
    // descendants inherit the safe tier. Mixed-tier roots must be classified explicitly.
    macro_rules! classify_fields {
        (structural: [$($s:ident),*]; uniform: [$($u:ident),*]; special: [$($x:ident),*]) => {{
            let WorldDesc { $($s: _,)* $($u: _,)* $($x: _,)* } = new;
            $(if old.$s != new.$s {
                changed_fields.push(stringify!($s));
                structural = true;
            })*
            let mut uniform_changed = false;
            $(if old.$u != new.$u {
                changed_fields.push(stringify!($u));
                uniform_changed = true;
            })*
            uniform_changed
        }};
    }
    let mut look_uniforms_changed = {
        classify_fields! {
            structural: [schema, id, terrain, roads, settlements, patches, buildings, decals,
                forest, compounds, relief, clearings, props, grounding, windmills,
                ground, model_libraries, prop_lines, weather_families,
                wildlife, wind, flags, particles, extends_chain];
            uniform: [sky, day_cycle, water, weathering, gi, clouds, season_fx];
            special: [trees, actors, atmosphere, layers, scatter, render, cameras, camera_paths, gpu_scatter]
        }
    };

    // A missing trees block uses the same generation defaults as an empty one.
    // Keep this destructure exhaustive so future fields cannot silently bypass classification.
    let default_trees = TreesDesc::default();
    let old_trees = old.trees.as_ref().unwrap_or(&default_trees);
    let new_trees = new.trees.as_ref().unwrap_or(&default_trees);
    let TreesDesc {
        species,
        variants,
        lod,
        season,
        season_variants,
        foliage_lighting,
    } = new_trees;
    if &old_trees.species != species
        || &old_trees.variants != variants
        || &old_trees.lod != lod
        || &old_trees.season != season
        || &old_trees.season_variants != season_variants
    {
        changed_fields.push("trees");
        structural = true;
    }
    let foliage_lighting_changed = &old_trees.foliage_lighting != foliage_lighting;
    if foliage_lighting_changed {
        changed_fields.push("trees.foliage_lighting");
    }

    if old.actors != new.actors {
        use agf_assets::world_cinematic::{ActorDesc, ActorLookAtDesc};
        fn look_at_layers(actors: &[ActorDesc]) -> BTreeMap<&str, &ActorLookAtDesc> {
            actors
                .iter()
                .filter_map(|actor| Some((actor.id.as_str(), actor.look_at.as_ref()?)))
                .collect()
        }
        if look_at_layers(&old.actors) != look_at_layers(&new.actors) {
            changed_fields.push("actors[].look_at");
        }
        let other_actor_fields_changed = old.actors.len() != new.actors.len()
            || old.actors.iter().zip(&new.actors).any(|(old, new)| {
                if old.look_at == new.look_at {
                    old != new
                } else {
                    let mut old = old.clone();
                    old.look_at = new.look_at.clone();
                    &old != new
                }
            });
        if other_actor_fields_changed {
            changed_fields.push("actors");
        }
        // Rebuild the actor bundle, including target bindings and fixed-tick solver history.
        structural = true;
    }

    // Explicit classification for atmosphere.valley_fog and atmosphere.scattering.sun_shafts:
    // on/off toggles, method, step count, resolution, and debug_view trigger a structural rebuild;
    // pure numeric medium parameters stay UniformOnly.
    fn valley_structural(v: Option<&ValleyFogDesc>) -> bool {
        let Some(v) = v else {
            return false;
        };
        let ValleyFogDesc {
            enabled,
            base_height_m: _,
            scale_height_m: _,
            extinction_per_m: _,
            start_m: _,
            anisotropy: _,
        } = *v;
        enabled
    }
    fn shafts_structural(
        s: Option<&SunShaftsDesc>,
    ) -> (
        bool,
        Option<SunShaftMethod>,
        Option<u32>,
        Option<SunShaftResolution>,
        Option<SunShaftDebugView>,
    ) {
        let Some(s) = s else {
            return (false, None, None, None, None);
        };
        let SunShaftsDesc {
            enabled,
            method,
            steps,
            resolution,
            debug_view,
            extinction_per_m: _,
            base_height_m: _,
            scale_height_m: _,
            max_distance_m: _,
            anisotropy: _,
            albedo: _,
            absorption: _,
            scattering: _,
            density_factor: _,
            fog_color: _,
            light_tint: _,
            light_intensity: _,
            ambient_color: _,
            ambient_intensity: _,
            jitter: _,
            shadow_depth_bias: _,
            near_focus: _,
            volume_min: _,
            volume_max: _,
        } = *s;
        (enabled, method, steps, resolution, debug_view)
    }
    fn atmosphere_structural(
        a: Option<&AtmosphereDesc>,
    ) -> (
        bool,
        (
            bool,
            Option<SunShaftMethod>,
            Option<u32>,
            Option<SunShaftResolution>,
            Option<SunShaftDebugView>,
        ),
    ) {
        let Some(a) = a else {
            return (false, (false, None, None, None, None));
        };
        let AtmosphereDesc {
            valley_fog,
            aerial_perspective: _,
            ground_color: _,
            scattering,
            realism: _,
        } = a;
        let shafts = scattering.as_ref().and_then(|sc| {
            let ScatteringDesc {
                enabled: _,
                sun_shafts,
                planet_radius_km: _,
                atmosphere_height_km: _,
                sea_level_m: _,
                ground_albedo: _,
                rayleigh_scattering_per_km: _,
                rayleigh_scale_height_km: _,
                mie_scattering_per_km: _,
                mie_absorption_per_km: _,
                mie_scale_height_km: _,
                mie_g: _,
                ozone_absorption_per_km: _,
                ozone_center_km: _,
                ozone_width_km: _,
                aerial_max_distance_km: _,
                sun_illuminance_at: _,
                sun_disc_radiance_cap: _,
                sky_exposure_ev: _,
            } = sc;
            sun_shafts.as_ref()
        });
        (valley_structural(valley_fog.as_ref()), shafts_structural(shafts))
    }
    if old.atmosphere != new.atmosphere {
        changed_fields.push("atmosphere");
        if atmosphere_structural(old.atmosphere.as_ref())
            != atmosphere_structural(new.atmosphere.as_ref())
        {
            structural = true;
        } else {
            look_uniforms_changed = true;
        }
    }

    // GPU scatter: toggling enabled, region_m, or max_instances requires a structural rebuild
    // (skips/restores CPU grass & scatter rules and bakes the height/mask field). Pure density,
    // distance falloff, scale, clumping, flower, slope, hue, and seed tuning runs on UniformOnly.
    fn gpu_scatter_structural(
        g: Option<&agf_assets::world::GpuScatterDesc>,
    ) -> (bool, Option<[f64; 4]>, u32) {
        match g {
            Some(agf_assets::world::GpuScatterDesc {
                enabled,
                region_m,
                max_instances,
                density_per_m2: _,
                radius_m: _,
                fade_m: _,
                scale: _,
                height_scale: _,
                clumping: _,
                flowers: _,
                min_normal_y: _,
                hue_bias: _,
                seed: _,
            }) => (*enabled, *region_m, *max_instances),
            None => (false, None, 0),
        }
    }
    if old.gpu_scatter != new.gpu_scatter {
        changed_fields.push("gpu_scatter");
        if gpu_scatter_structural(old.gpu_scatter.as_ref())
            != gpu_scatter_structural(new.gpu_scatter.as_ref())
            || old.gpu_scatter_enabled() != new.gpu_scatter_enabled()
        {
            structural = true;
        } else {
            look_uniforms_changed = true;
        }
    }

    // Massing and the contract-only S05 fields retain their structural tier.
    // The already-wired soft shadow settings and AgX look stay on the uniform tier.
    fn structural_render(
        render: &RenderDesc,
    ) -> (Option<&agf_assets::world::MassingDesc>, Option<u32>, Option<f64>, Option<bool>) {
        let RenderDesc {
            temporal: _,
            auto_exposure: _,
            look: _,
            smaa: _,
            upscale: _,
            massing,
            shadows,
        } = render;
        let (resolution, max_distance_m, pcss) = match shadows {
            Some(agf_assets::world::ShadowDesc {
                enabled: _,
                sun_angular_diameter_deg: _,
                max_blocker_distance_m: _,
                min_filter_texels: _,
                max_filter_texels: _,
                cascade_blend: _,
                shadow_distance_m: _,
                far_terrain_shadows: _,
                far_terrain_max_distance_m: _,
                far_terrain_softness: _,
                contact_shadows: _,
                contact_length_m: _,
                contact_thickness_m: _,
                contact_max_distance_m: _,
                resolution,
                max_distance_m,
                pcss,
            }) => (*resolution, *max_distance_m, *pcss),
            None => (None, None, None),
        };
        (massing.as_ref(), resolution, max_distance_m, pcss)
    }
    if old.render != new.render {
        changed_fields.push("render");
        if old.render.as_ref().map(structural_render).unwrap_or_default()
            != new.render.as_ref().map(structural_render).unwrap_or_default()
        {
            structural = true;
        } else {
            look_uniforms_changed = true;
        }
    }

    let layers_changed = old.layers != new.layers;
    if layers_changed {
        changed_fields.push("layers");
    }

    let scatter_changed = old.scatter != new.scatter;
    let mut changed_scatter_ids = Vec::new();
    if scatter_changed {
        changed_fields.push("scatter");
        // Switching the village patch's grass-card density or toggling GPU scatter changes the
        // patch's grass buffer and scatter stage skip state.
        if (!new.patches.is_empty() && has_grass_generator(old) != has_grass_generator(new))
            || old.gpu_scatter_enabled() != new.gpu_scatter_enabled()
        {
            structural = true;
        }
        let old_map: HashMap<&str, &ScatterDesc> =
            old.scatter.iter().map(|s| (s.id.as_str(), s)).collect();
        let new_map: HashMap<&str, &ScatterDesc> =
            new.scatter.iter().map(|s| (s.id.as_str(), s)).collect();
        for s in &new.scatter {
            if old_map.get(s.id.as_str()) != Some(&s) {
                changed_scatter_ids.push(s.id.clone());
            }
        }
        for s in &old.scatter {
            if !new_map.contains_key(s.id.as_str()) {
                changed_scatter_ids.push(s.id.clone());
            }
        }
    }

    // If terrain layers changed AND any scatter rule filters on `on_layers`, scatter must update too.
    let scatter_depends_on_layers =
        layers_changed && new.scatter.iter().any(|s| !s.on_layers.is_empty());

    look_uniforms_changed |= layers_changed;
    // These incremental paths do not apply the cold builder's massing material/surface overrides.
    if new
        .render
        .as_ref()
        .and_then(|render| render.massing.as_ref())
        .is_some_and(|m| m.enabled)
        && (scatter_changed
            || layers_changed
            || old.weathering != new.weathering
            || old.water != new.water
            || old.gpu_scatter != new.gpu_scatter)
    {
        structural = true;
    }

    let mut cameras_changed = false;
    if old.cameras != new.cameras {
        changed_fields.push("cameras");
        cameras_changed = true;
        structural |= camera_build_inputs_changed(&old.cameras, &new.cameras);
        // Only eye/target enter the world light rig; lens or follow-rig tuning alone stays camera-only.
        if let Some(rig_cam) = new
            .sky
            .as_ref()
            .and_then(|s| s.light_rig.as_ref())
            .and_then(|r| r.camera.as_deref())
        {
            let view = |cams: &[CameraDesc]| {
                cams.iter()
                    .find(|c| c.name == rig_cam)
                    .map(|c| (c.eye, c.target))
            };
            look_uniforms_changed |= view(&old.cameras) != view(&new.cameras);
        }
    }
    if old.camera_paths != new.camera_paths {
        changed_fields.push("camera_paths");
        cameras_changed = true;
    }

    let uniform_fields_changed = look_uniforms_changed || foliage_lighting_changed;
    let tier = if changed_fields.is_empty() {
        RebuildTier::None
    } else if structural {
        RebuildTier::TerrainCached
    } else if scatter_changed || scatter_depends_on_layers {
        RebuildTier::ScatterLayer
    } else if uniform_fields_changed {
        RebuildTier::UniformOnly
    } else {
        RebuildTier::CameraOnly
    };

    WorldDiffPlan {
        tier,
        changed_fields,
        changed_scatter_ids,
        cameras_changed,
        uniform_fields_changed,
        layers_changed,
        foliage_lighting_changed,
        look_uniforms_changed,
    }
}

/// Scalar material parameters that can be hot-updated directly on GPU uniform buffers without
/// re-uploading geometry or textures.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MaterialEdit {
    /// Target shape `object` id (exact match, prefix `id:`/`id#`, or `*` for all meshes).
    pub object: String,
    /// Optional mesh part index (`None` = apply to all parts of matched mesh).
    #[serde(default)]
    pub part: Option<usize>,
    #[serde(default)]
    pub base: Option<[f32; 4]>,
    #[serde(default)]
    pub base_rgb: Option<[f32; 3]>,
    #[serde(default)]
    pub alpha: Option<f32>,
    #[serde(default)]
    pub roughness: Option<f32>,
    #[serde(default)]
    pub metallic: Option<f32>,
    #[serde(default)]
    pub emissive: Option<[f32; 3]>,
    #[serde(default)]
    pub normal_scale: Option<f32>,
    #[serde(default)]
    pub occlusion: Option<f32>,
    #[serde(default)]
    pub cutoff: Option<f32>,
    #[serde(default)]
    pub blend: Option<bool>,
    #[serde(default)]
    pub double_sided: Option<bool>,
    #[serde(default)]
    pub unlit: Option<bool>,
    #[serde(default)]
    pub transmission: Option<f32>,
    #[serde(default)]
    pub transmission_color: Option<[f32; 3]>,
    #[serde(default)]
    pub thickness: Option<f32>,
    #[serde(default)]
    pub detail_tiling: Option<f32>,
    #[serde(default)]
    pub detail_strength: Option<f32>,
    #[serde(default)]
    pub specular_occlusion: Option<bool>,
    #[serde(default)]
    pub gloss: Option<f32>,
    #[serde(default)]
    pub gloss_roughness: Option<f32>,
    #[serde(default)]
    pub gloss_variation: Option<f32>,
    #[serde(default)]
    pub gloss_noise_tiling: Option<f32>,
}

impl MaterialEdit {
    fn split_base(&mut self) {
        if let Some([r, g, b, a]) = self.base.take() {
            self.base_rgb.get_or_insert([r, g, b]);
            self.alpha.get_or_insert(a);
        }
    }

    // Both commands have the same selector and have split RGBA into RGB and alpha.
    fn retain_fields_not_set_by(&mut self, later: &Self) -> bool {
        macro_rules! retain_fields {
            ($($field:ident),+ $(,)?) => {{
                let Self { object: _, part: _, base: _, $($field),+ } = later;
                $(if $field.is_some() {
                    self.$field = None;
                })+
                false $(|| self.$field.is_some())+
            }};
        }
        retain_fields!(
            base_rgb,
            alpha,
            roughness,
            metallic,
            emissive,
            normal_scale,
            occlusion,
            cutoff,
            blend,
            double_sided,
            unlit,
            transmission,
            transmission_color,
            thickness,
            detail_tiling,
            detail_strength,
            specular_occlusion,
            gloss,
            gloss_roughness,
            gloss_variation,
            gloss_noise_tiling,
        )
    }

    pub fn apply_to(&self, m: &mut Material) {
        if let Some(b) = self.base {
            m.base = b;
        }
        if let Some(rgb) = self.base_rgb {
            m.base[0] = rgb[0];
            m.base[1] = rgb[1];
            m.base[2] = rgb[2];
        }
        if let Some(a) = self.alpha {
            m.base[3] = a;
        }
        if let Some(v) = self.roughness {
            m.roughness = v;
        }
        if let Some(v) = self.metallic {
            m.metallic = v;
        }
        if let Some(v) = self.emissive {
            m.emissive = v;
        }
        if let Some(v) = self.normal_scale {
            m.normal_scale = v;
        }
        if let Some(v) = self.occlusion {
            m.occlusion = v;
        }
        if let Some(v) = self.cutoff {
            m.cutoff = v;
        }
        if let Some(v) = self.blend {
            m.blend = v;
        }
        if let Some(v) = self.double_sided {
            m.double_sided = v;
        }
        if let Some(v) = self.unlit {
            m.unlit = v;
        }
        if let Some(v) = self.transmission {
            m.surface.transmission = v;
        }
        if let Some(v) = self.transmission_color {
            m.surface.transmission_color = v;
        }
        if let Some(v) = self.thickness {
            m.surface.thickness = v;
        }
        if let Some(v) = self.detail_tiling {
            m.surface.detail_tiling = v;
        }
        if let Some(v) = self.detail_strength {
            m.surface.detail_strength = v;
        }
        if let Some(v) = self.specular_occlusion {
            m.surface.specular_occlusion = v;
        }
        if let Some(v) = self.gloss {
            m.surface.gloss = v;
        }
        if let Some(v) = self.gloss_roughness {
            m.surface.gloss_roughness = v;
        }
        if let Some(v) = self.gloss_variation {
            m.surface.gloss_variation = v;
        }
        if let Some(v) = self.gloss_noise_tiling {
            m.surface.gloss_noise_tiling = v;
        }
    }
}

/// Structured result of applying a hot edit to a [`HotWorld`].
#[derive(Clone, Debug, Serialize)]
pub struct HotEditReport {
    pub tier: RebuildTier,
    pub changed_fields: Vec<String>,
    pub rebuilt_scatter_rules: Vec<String>,
    pub reused_scatter_rules: Vec<String>,
    pub terrain_cache_hit: Option<bool>,
    pub materials_updated: usize,
    pub elapsed_ms: f64,
    pub diagnostics: Vec<String>,
}

/// Apply a dot/bracket path edit onto a mutable JSON value (e.g. `sky.sun_elevation_deg`,
/// `cameras[0].fov_deg`, `cameras.hero_castle.fov_deg`, `scatter.pines.density_per_ha`).
pub fn apply_json_path(root: &mut Value, path: &str, new_val: Value) -> Result<()> {
    let tokens: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    ensure!(!tokens.is_empty(), "empty set path");
    apply_tokens(root, &tokens, new_val)
}

fn parse_bracket(seg: &str) -> Result<(&str, Option<usize>)> {
    if let Some((head, tail)) = seg.split_once('[') {
        let idx_str = tail
            .strip_suffix(']')
            .with_context(|| format!("unclosed bracket in `{seg}`"))?;
        let idx: usize = idx_str
            .parse()
            .with_context(|| format!("invalid array index `{idx_str}` in `{seg}`"))?;
        Ok((head, Some(idx)))
    } else {
        Ok((seg, None))
    }
}

fn apply_tokens(cur: &mut Value, tokens: &[&str], new_val: Value) -> Result<()> {
    let (seg, rest) = tokens.split_first().context("empty path")?;
    let (key, idx) = parse_bracket(seg)?;
    let next = if key.is_empty() {
        let i = idx.context("index required")?;
        let arr = cur.as_array_mut().context("expected JSON array")?;
        let len = arr.len();
        arr.get_mut(i)
            .with_context(|| format!("array index {i} out of bounds (len {len})"))?
    } else if let Some(arr) = cur.as_array_mut() {
        // Support named lookup on arrays of objects with `id` or `name` (e.g. `cameras.hero_castle`, `scatter.pines`).
        let found = arr.iter().position(|item| {
            item.get("id").and_then(Value::as_str) == Some(key)
                || item.get("name").and_then(Value::as_str) == Some(key)
        });
        let pos = found.with_context(|| format!("no array item with id/name `{key}`"))?;
        let item = &mut arr[pos];
        if let Some(i) = idx {
            item.as_array_mut()
                .context("expected nested JSON array")?
                .get_mut(i)
                .with_context(|| format!("index {i} out of bounds"))?
        } else {
            item
        }
    } else {
        let obj = cur
            .as_object_mut()
            .with_context(|| format!("cannot descend into non-object at `{seg}`"))?;
        let slot = obj
            .entry(key.to_owned())
            .or_insert_with(|| if rest.is_empty() && idx.is_none() { Value::Null } else { json!({}) });
        if let Some(i) = idx {
            let arr = slot
                .as_array_mut()
                .with_context(|| format!("field `{key}` is not a JSON array"))?;
            let len = arr.len();
            arr.get_mut(i)
                .with_context(|| format!("`{key}[{i}]` out of bounds (len {len})"))?
        } else {
            slot
        }
    };
    if rest.is_empty() {
        *next = new_val;
        Ok(())
    } else {
        apply_tokens(next, rest, new_val)
    }
}

/// Remove `null` properties from JSON objects (while keeping `null` inside arrays such as
/// `cameras[].eye[1]`), matching `agf-world/0.1` schema expectations when round-tripping
/// [`WorldDesc`] through `serde_json::to_value`.
fn strip_null_object_fields(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.retain(|_, val| !val.is_null());
            for val in map.values_mut() {
                strip_null_object_fields(val);
            }
        }
        Value::Array(arr) => {
            for val in arr.iter_mut() {
                strip_null_object_fields(val);
            }
        }
        _ => {}
    }
}

/// Deep JSON merge patch (RFC 7396-style: objects merge recursively; arrays and scalars replace).
pub fn merge_json_patch(target: &mut Value, patch: Value) {
    match (target, patch) {
        (Value::Object(dst), Value::Object(src)) => {
            for (k, v) in src {
                if v.is_null() {
                    dst.remove(&k);
                } else {
                    match dst.get_mut(&k) {
                        Some(existing) if existing.is_object() && v.is_object() => {
                            merge_json_patch(existing, v);
                        }
                        _ => {
                            dst.insert(k, v);
                        }
                    }
                }
            }
        }
        (dst, src) => *dst = src,
    }
}

/// Granularity window for racy-mtime protection (e.g. Windows NTFS coarse 15.6 ms timestamp tick):
/// if a file's mtime is within this window of capture time, verify its content hash until the clock
/// moves past the window; all older files use pure `size + mtime` metadata checks with zero reads.
const RACY_MTIME_WINDOW: Duration = Duration::from_millis(100);

/// Fast filesystem metadata snapshot for a tracked pack/library file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStat {
    pub exists: bool,
    pub size: u64,
    pub mtime: Option<SystemTime>,
}

impl FileStat {
    fn of(path: &Path) -> Self {
        match std::fs::metadata(path) {
            Ok(m) if m.is_file() => Self {
                exists: true,
                size: m.len(),
                mtime: m.modified().ok(),
            },
            _ => Self {
                exists: false,
                size: 0,
                mtime: None,
            },
        }
    }

    fn is_racily_clean(self, captured_at: SystemTime) -> bool {
        if !self.exists {
            return false;
        }
        let Some(mtime) = self.mtime else {
            return true;
        };
        match captured_at.duration_since(mtime) {
            Ok(age) => age < RACY_MTIME_WINDOW,
            Err(_) => true,
        }
    }
}

/// Kind of resolved asset pack or library watched by [`HotWorld`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackKind {
    Project,
    InstalledPack,
    Pbr,
    PbrOverlay,
    Props,
    Models,
}

/// Fingerprint entry for one resolved pack or library: tracked files' `(size, mtime)` plus the
/// SHA-256 content hash computed using the same inputs as the asset/scatter cache keys.
#[derive(Clone, Debug)]
pub struct PackFingerprintEntry {
    pub id: String,
    pub kind: PackKind,
    pub root_dir: PathBuf,
    pub lib_dir: Option<PathBuf>,
    pub cache_manifest_fp: Option<String>,
    pub files: BTreeMap<PathBuf, FileStat>,
    pub content_hash: String,
    pub captured_at: SystemTime,
}

/// One pack whose verified content hash changed (or which was added/removed).
#[derive(Clone, Debug)]
pub struct ChangedPack {
    pub id: String,
    pub kind: PackKind,
    pub root_dir: Option<PathBuf>,
    pub lib_dir: Option<PathBuf>,
    pub old_cache_manifest_fp: Option<String>,
}

/// Outcome of a quick `(size, mtime)` check followed by lazy content-hash verification.
#[derive(Clone, Debug)]
pub struct PackCheckOutcome {
    pub changed: Vec<ChangedPack>,
    pub refreshed_table: Option<PackFingerprintTable>,
    pub quick_check_ms: f64,
    pub files_statted: usize,
}

/// Result of [`HotWorld::check_and_reload_packs`] (used at the start of resident session requests).
#[derive(Clone, Debug)]
pub struct PackSyncReport {
    pub quick_check_ms: f64,
    pub files_statted: usize,
    pub reload: Option<HotEditReport>,
}

/// Resolved pack fingerprint table maintained by [`HotWorld`].
///
/// Tracks `pack.json`, `manifest.json`, `assets.lock.json`, `asset-policy.json`, and all payload
/// files across the project, installed packs, PBR library (+ overlay), prop library, and model
/// library. Quick checks stat only `(exists, size, mtime)` and active environment roots; content
/// hashes are computed only when size, mtime, existence, or resolved roots change, using the exact
/// same inputs as the process asset/scatter caches.
#[derive(Clone, Debug)]
pub struct PackFingerprintTable {
    pub base_dir: PathBuf,
    pub world_id: String,
    pub entries: BTreeMap<String, PackFingerprintEntry>,
    pbr_dir: Option<PathBuf>,
    pbr_overlay_dir: Option<PathBuf>,
    props_dir: PathBuf,
    models_dir: PathBuf,
    world_model_specs: Vec<String>,
    world_model_dirs: Vec<PathBuf>,
    policy_env: Option<String>,
    project_assets_env: Option<PathBuf>,
    pack_dir_env: Option<PathBuf>,
}

fn sha_hex_digest(h: Sha256) -> String {
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_live_file(h: &mut Sha256, path: &Path) {
    match std::fs::read(path) {
        Ok(bytes) => {
            h.update((bytes.len() as u64).to_le_bytes());
            h.update(Sha256::digest(&bytes));
        }
        Err(_) => h.update(b"missing"),
    }
}

fn active_env_roots() -> (
    Option<PathBuf>,
    Option<PathBuf>,
    PathBuf,
    PathBuf,
    Option<String>,
    Option<PathBuf>,
    Option<PathBuf>,
) {
    (
        agf_assets::pbr_library::library_dir(),
        std::env::var_os("AGF_PBR_OVERLAY")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
        agf_assets::props::library_dir(),
        agf_assets::model_library::library_dir(),
        std::env::var("AGF_ASSET_POLICY")
            .ok()
            .filter(|v| !v.is_empty()),
        std::env::var_os("AGF_PROJECT_ASSETS")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
        agf_assets::project_assets::ProjectAssets::pack_root_override(),
    )
}

fn capture_pbr_entry(
    id: &str,
    kind: PackKind,
    dir: &Path,
    combined_cache_manifest_fp: Option<String>,
) -> PackFingerprintEntry {
    let captured_at = SystemTime::now();
    let mut files = BTreeMap::new();
    let manifest_path = dir.join("manifest.json");
    files.insert(manifest_path.clone(), FileStat::of(&manifest_path));

    let mut h = Sha256::new();
    h.update(id.as_bytes());
    h.update([0]);
    h.update(crate::cache_check::canonical_path(dir).as_bytes());
    h.update([0]);
    match agf_assets::pbr_library::Library::open(dir, None) {
        Ok(lib) => {
            h.update(b"ok\0");
            h.update(lib.manifest_fingerprint().as_bytes());
            h.update([0]);
            for (set_id, set) in &lib.manifest().sets {
                for fe in set.files.values() {
                    let fp = dir.join(set_id).join(&fe.path);
                    files.insert(fp.clone(), FileStat::of(&fp));
                }
                h.update(set_id.as_bytes());
                h.update([0]);
                h.update(lib.set_fingerprint(set_id).as_bytes());
                h.update([0]);
            }
        }
        Err(e) => {
            h.update(b"err\0");
            hash_live_file(&mut h, &manifest_path);
            h.update([0]);
            h.update(format!("{e:#}").as_bytes());
        }
    }

    PackFingerprintEntry {
        id: id.to_owned(),
        kind,
        root_dir: dir.to_path_buf(),
        lib_dir: None,
        cache_manifest_fp: combined_cache_manifest_fp,
        files,
        content_hash: sha_hex_digest(h),
        captured_at,
    }
}

fn capture_props_entry(dir: &Path) -> PackFingerprintEntry {
    let captured_at = SystemTime::now();
    let mut files = BTreeMap::new();
    let manifest_path = dir.join("manifest.json");
    files.insert(manifest_path.clone(), FileStat::of(&manifest_path));

    let mut h = Sha256::new();
    h.update(b"props\0");
    h.update(crate::cache_check::canonical_path(dir).as_bytes());
    h.update([0]);
    let mut cache_manifest_fp = None;
    match agf_assets::props::PropLibrary::open(dir) {
        Ok(lib) => {
            cache_manifest_fp = Some(lib.manifest_sha256().to_owned());
            h.update(b"ok\0");
            h.update(lib.manifest_sha256().as_bytes());
            h.update([0]);
            for (prop_id, prop) in &lib.manifest.props {
                match &prop.source {
                    agf_assets::props::PropSourceEntry::Recipe { recipe, .. } => {
                        let p = dir.join(recipe);
                        files.insert(p.clone(), FileStat::of(&p));
                    }
                    agf_assets::props::PropSourceEntry::Glb { glb, .. } => {
                        let p = dir.join(glb);
                        files.insert(p.clone(), FileStat::of(&p));
                    }
                    agf_assets::props::PropSourceEntry::Model { .. } => {}
                }
                h.update(prop_id.as_bytes());
                h.update([0]);
                match lib.entry_fingerprint(prop_id) {
                    Ok(fp) => h.update(fp.as_bytes()),
                    Err(e) => h.update(format!("err:{e:#}").as_bytes()),
                }
                h.update([0]);
            }
        }
        Err(e) => {
            h.update(b"err\0");
            hash_live_file(&mut h, &manifest_path);
            h.update([0]);
            h.update(format!("{e:#}").as_bytes());
        }
    }

    PackFingerprintEntry {
        id: "props".to_owned(),
        kind: PackKind::Props,
        root_dir: dir.to_path_buf(),
        lib_dir: None,
        cache_manifest_fp,
        files,
        content_hash: sha_hex_digest(h),
        captured_at,
    }
}

fn capture_models_entry(dir: &Path) -> PackFingerprintEntry {
    let captured_at = SystemTime::now();
    let mut files = BTreeMap::new();
    let manifest_path = dir.join("manifest.json");
    files.insert(manifest_path.clone(), FileStat::of(&manifest_path));

    let mut h = Sha256::new();
    h.update(b"models\0");
    h.update(crate::cache_check::canonical_path(dir).as_bytes());
    h.update([0]);
    let mut cache_manifest_fp = None;
    match agf_assets::model_library::ModelLibrary::open(dir) {
        Ok(lib) => {
            let mf = lib.manifest_fingerprint();
            cache_manifest_fp = Some(mf.clone());
            h.update(b"ok\0");
            h.update(mf.as_bytes());
            h.update([0]);
            for rel in lib.manifest.shared.keys() {
                let p = dir.join("_shared").join(rel);
                files.insert(p.clone(), FileStat::of(&p));
            }
            for (model_id, entry) in &lib.manifest.models {
                for rel in entry.files.keys() {
                    let p = dir.join(model_id).join(rel);
                    files.insert(p.clone(), FileStat::of(&p));
                }
                h.update(model_id.as_bytes());
                h.update([0]);
                match lib.entry_fingerprint(model_id) {
                    Ok(fp) => h.update(fp.as_bytes()),
                    Err(e) => h.update(format!("err:{e:#}").as_bytes()),
                }
                h.update([0]);
            }
        }
        Err(e) => {
            h.update(b"err\0");
            hash_live_file(&mut h, &manifest_path);
            h.update([0]);
            h.update(format!("{e:#}").as_bytes());
        }
    }

    PackFingerprintEntry {
        id: "models".to_owned(),
        kind: PackKind::Models,
        root_dir: dir.to_path_buf(),
        lib_dir: Some(dir.to_path_buf()),
        cache_manifest_fp,
        files,
        content_hash: sha_hex_digest(h),
        captured_at,
    }
}

/// Ordinal ids preserve the same first-match order as the world builder.
fn capture_ordered_model_entry(slot: usize, dir: &Path) -> PackFingerprintEntry {
    let mut entry = capture_models_entry(dir);
    entry.id = format!("world-models:{slot}");
    entry
}

fn capture_project_and_packs(
    base_dir: &Path,
    world_id: &str,
    policy_env: Option<&str>,
) -> Vec<PackFingerprintEntry> {
    let captured_at = SystemTime::now();
    let mut out = Vec::new();
    let mut proj_files = BTreeMap::new();
    let lock_path = base_dir.join(agf_assets::project_assets::LOCK_FILE);
    let world_policy_path = base_dir.join(format!("{world_id}.asset-policy.json"));
    let default_policy_path = base_dir.join("asset-policy.json");
    proj_files.insert(lock_path.clone(), FileStat::of(&lock_path));
    proj_files.insert(world_policy_path.clone(), FileStat::of(&world_policy_path));
    proj_files.insert(
        default_policy_path.clone(),
        FileStat::of(&default_policy_path),
    );
    if let Some(p) = policy_env.filter(|v| *v != "default") {
        let ep = PathBuf::from(p);
        proj_files.insert(ep.clone(), FileStat::of(&ep));
    }

    let mut proj_h = Sha256::new();
    proj_h.update(b"project\0");
    proj_h.update(crate::cache_check::canonical_path(base_dir).as_bytes());
    proj_h.update([0]);
    match agf_assets::asset_resolve::Policy::for_world(base_dir, world_id) {
        Ok((policy, source)) => {
            proj_h.update(b"policy_ok\0");
            proj_h.update(source.as_bytes());
            proj_h.update([0]);
            if let Ok(pb) = serde_json::to_vec(&policy) {
                proj_h.update(Sha256::digest(&pb));
            }
            if Path::new(&source).is_file() {
                hash_live_file(&mut proj_h, Path::new(&source));
            }
        }
        Err(e) => {
            proj_h.update(b"policy_err\0");
            proj_h.update(format!("{e:#}").as_bytes());
        }
    }
    proj_h.update([0]);

    let mut proj_lib_dir = None;
    let mut proj_manifest_fp = None;
    let mut used_ids: BTreeSet<String> = ["project", "pbr", "pbr-overlay", "props", "models"]
        .into_iter()
        .map(str::to_owned)
        .collect();

    match agf_assets::project_assets::ProjectAssets::open(base_dir) {
        Ok(Some(pa)) => {
            proj_lib_dir = Some(pa.library.dir.clone());
            let mf = pa.library.manifest_fingerprint();
            proj_manifest_fp = Some(mf.clone());
            proj_h.update(b"lock_ok\0");
            proj_h.update(crate::cache_check::canonical_path(&pa.library.dir).as_bytes());
            proj_h.update([0]);
            proj_h.update(mf.as_bytes());
            proj_h.update([0]);
            for rel in pa.library.manifest.shared.keys() {
                let p = pa.library.dir.join("_shared").join(rel);
                proj_files.insert(p.clone(), FileStat::of(&p));
            }
            for (asset_id, entry) in &pa.library.manifest.models {
                for rel in entry.files.keys() {
                    let p = pa.library.dir.join(asset_id).join(rel);
                    proj_files.insert(p.clone(), FileStat::of(&p));
                }
                proj_h.update(asset_id.as_bytes());
                proj_h.update([0]);
                match pa.library.entry_fingerprint(asset_id) {
                    Ok(fp) => proj_h.update(fp.as_bytes()),
                    Err(e) => proj_h.update(format!("err:{e:#}").as_bytes()),
                }
                proj_h.update([0]);
            }
            for (k, why) in &pa.pack_problems {
                proj_h.update(b"pack_problem:");
                proj_h.update(k.as_bytes());
                proj_h.update([0]);
                proj_h.update(why.as_bytes());
                proj_h.update([0]);
            }
            for pm in &pa.pack_manifest_watches {
                proj_files.insert(pm.clone(), FileStat::of(pm));
            }
            for pack in &pa.packs {
                let mut pack_id = pack.manifest.id.clone();
                if !used_ids.insert(pack_id.clone()) {
                    pack_id = format!("{}@{}", pack.manifest.id, pack.manifest.version);
                    used_ids.insert(pack_id.clone());
                }
                let mut files = BTreeMap::new();
                files.insert(lock_path.clone(), FileStat::of(&lock_path));
                let pack_manifest_path = pack.dir.join(agf_assets::asset_pack::MANIFEST_FILE);
                files.insert(pack_manifest_path.clone(), FileStat::of(&pack_manifest_path));
                for rel in pack.library.manifest.shared.keys() {
                    let p = pack.library.dir.join("_shared").join(rel);
                    files.insert(p.clone(), FileStat::of(&p));
                }
                for (asset_id, entry) in &pack.library.manifest.models {
                    for rel in entry.files.keys() {
                        let p = pack.library.dir.join(asset_id).join(rel);
                        files.insert(p.clone(), FileStat::of(&p));
                    }
                }
                for rel in pack.manifest.data.keys() {
                    let p = pack.dir.join(rel);
                    files.insert(p.clone(), FileStat::of(&p));
                }

                let mut ph = Sha256::new();
                ph.update(b"installed_pack\0");
                ph.update(pack.reference().as_bytes());
                ph.update([0]);
                ph.update(crate::cache_check::canonical_path(&pack.dir).as_bytes());
                ph.update([0]);
                if let Some(r) = pa.lock.packs.get(&pack.reference()) {
                    ph.update(r.pack_sha256.as_bytes());
                    ph.update(r.bytes.to_le_bytes());
                    ph.update(r.path.as_bytes());
                }
                ph.update([0]);
                ph.update(pack.manifest_sha256.as_bytes());
                ph.update([0]);
                let lib_mf = pack.library.manifest_fingerprint();
                ph.update(lib_mf.as_bytes());
                ph.update([0]);
                for asset_id in pack.library.manifest.models.keys() {
                    ph.update(asset_id.as_bytes());
                    ph.update([0]);
                    match pack.library.entry_fingerprint(asset_id) {
                        Ok(fp) => ph.update(fp.as_bytes()),
                        Err(e) => ph.update(format!("err:{e:#}").as_bytes()),
                    }
                    ph.update([0]);
                }
                for (rel, df) in &pack.manifest.data {
                    ph.update(b"data:");
                    ph.update(rel.as_bytes());
                    ph.update([0]);
                    ph.update(df.sha256.as_bytes());
                    ph.update(df.bytes.to_le_bytes());
                    hash_live_file(&mut ph, &pack.dir.join(rel));
                    ph.update([0]);
                }
                for (missing_id, why) in &pack.missing {
                    ph.update(b"missing:");
                    ph.update(missing_id.as_bytes());
                    ph.update([0]);
                    ph.update(why.as_bytes());
                    ph.update([0]);
                }

                out.push(PackFingerprintEntry {
                    id: pack_id,
                    kind: PackKind::InstalledPack,
                    root_dir: pack.dir.clone(),
                    lib_dir: Some(pack.library.dir.clone()),
                    cache_manifest_fp: Some(lib_mf),
                    files,
                    content_hash: sha_hex_digest(ph),
                    captured_at,
                });
            }
        }
        Ok(None) => {
            proj_h.update(b"lock_absent\0");
        }
        Err(e) => {
            proj_h.update(b"lock_err\0");
            hash_live_file(&mut proj_h, &lock_path);
            proj_h.update([0]);
            proj_h.update(format!("{e:#}").as_bytes());
        }
    }

    out.push(PackFingerprintEntry {
        id: "project".to_owned(),
        kind: PackKind::Project,
        root_dir: base_dir.to_path_buf(),
        lib_dir: proj_lib_dir,
        cache_manifest_fp: proj_manifest_fp,
        files: proj_files,
        content_hash: sha_hex_digest(proj_h),
        captured_at,
    });
    out
}

fn watched_model_dirs(base_dir: &Path, specs: &[String]) -> Vec<PathBuf> {
    // Installed packs are covered by capture_project_and_packs, including the lock and
    // manifest candidates. Only standalone model libraries need extra entries here.
    let mut seen = BTreeSet::new();
    world_builder::world_model_library_dirs(base_dir, specs)
        .chain(agf_assets::model_library::module_library_dirs())
        .filter(|dir| seen.insert(dir.clone()))
        .collect()
}

impl PackFingerprintTable {
    /// Capture the full resolved pack fingerprint table for `(base_dir, world_id)`.
    pub fn capture(base_dir: &Path, world_id: &str) -> Self {
        Self::capture_with_models(base_dir, world_id, &[])
    }

    fn capture_with_models(base_dir: &Path, world_id: &str, model_specs: &[String]) -> Self {
        let (
            pbr_dir,
            pbr_overlay_dir,
            props_dir,
            models_dir,
            policy_env,
            project_assets_env,
            pack_dir_env,
        ) = active_env_roots();
        let combined_pbr_fp = agf_assets::pbr_library::Library::current()
            .map(|l| l.manifest_fingerprint());

        let mut entries = BTreeMap::new();
        for entry in capture_project_and_packs(base_dir, world_id, policy_env.as_deref()) {
            entries.insert(entry.id.clone(), entry);
        }
        if let Some(dir) = &pbr_dir {
            let entry = capture_pbr_entry("pbr", PackKind::Pbr, dir, combined_pbr_fp.clone());
            entries.insert(entry.id.clone(), entry);
        }
        if let Some(odir) = &pbr_overlay_dir {
            let entry = capture_pbr_entry(
                "pbr-overlay",
                PackKind::PbrOverlay,
                odir,
                combined_pbr_fp.clone(),
            );
            entries.insert(entry.id.clone(), entry);
        }
        let props_entry = capture_props_entry(&props_dir);
        entries.insert(props_entry.id.clone(), props_entry);
        let models_entry = capture_models_entry(&models_dir);
        entries.insert(models_entry.id.clone(), models_entry);
        let world_model_dirs = watched_model_dirs(base_dir, model_specs);
        for (slot, dir) in world_model_dirs.iter().enumerate() {
            let entry = capture_ordered_model_entry(slot, dir);
            entries.insert(entry.id.clone(), entry);
        }

        Self {
            base_dir: base_dir.to_path_buf(),
            world_id: world_id.to_owned(),
            entries,
            pbr_dir,
            pbr_overlay_dir,
            props_dir,
            models_dir,
            world_model_specs: model_specs.to_vec(),
            world_model_dirs,
            policy_env,
            project_assets_env,
            pack_dir_env,
        }
    }

    /// Number of unique tracked pack/library files in this table.
    pub fn tracked_file_count(&self) -> usize {
        self.entries.values().map(|e| e.files.len()).sum()
    }

    /// Fast `(exists, size, mtime)` check across all tracked files, computing content hashes only
    /// for entries whose metadata or active library roots changed.
    pub fn check_changes(&self) -> PackCheckOutcome {
        let quick_start = Instant::now();
        let (
            pbr_dir,
            pbr_overlay_dir,
            props_dir,
            models_dir,
            policy_env,
            project_assets_env,
            pack_dir_env,
        ) = active_env_roots();

        let world_model_dirs = watched_model_dirs(&self.base_dir, &self.world_model_specs);
        let world_model_roots_changed = world_model_dirs != self.world_model_dirs;
        let mut suspect_ids: BTreeSet<String> = BTreeSet::new();
        let mut rescan_project = self.policy_env != policy_env
            || self.project_assets_env != project_assets_env
            || self.pack_dir_env != pack_dir_env;
        let pbr_env_changed = self.pbr_dir != pbr_dir;
        let pbr_overlay_env_changed = self.pbr_overlay_dir != pbr_overlay_dir;
        let props_env_changed = self.props_dir != props_dir;
        let models_env_changed = self.models_dir != models_dir;

        if pbr_env_changed {
            suspect_ids.insert("pbr".to_owned());
        }
        if pbr_overlay_env_changed {
            suspect_ids.insert("pbr-overlay".to_owned());
        }
        if props_env_changed {
            suspect_ids.insert("props".to_owned());
        }
        if models_env_changed {
            suspect_ids.insert("models".to_owned());
        }

        let mut files_statted = 0usize;
        for (id, entry) in &self.entries {
            if suspect_ids.contains(id) {
                continue;
            }
            for (path, prev_stat) in &entry.files {
                files_statted += 1;
                let cur_stat = FileStat::of(path);
                if cur_stat != *prev_stat || prev_stat.is_racily_clean(entry.captured_at) {
                    suspect_ids.insert(id.clone());
                    if entry.kind == PackKind::Project {
                        rescan_project = true;
                    }
                    break;
                }
            }
        }
        let quick_check_ms = round_us_ms(quick_start);

        if suspect_ids.is_empty() && !rescan_project && !world_model_roots_changed {
            return PackCheckOutcome {
                changed: Vec::new(),
                refreshed_table: None,
                quick_check_ms,
                files_statted,
            };
        }

        // Only recompute content hashes for entries whose size/mtime/roots changed.
        let mut next = self.clone();
        next.pbr_dir = pbr_dir.clone();
        next.pbr_overlay_dir = pbr_overlay_dir.clone();
        next.props_dir = props_dir.clone();
        next.models_dir = models_dir.clone();
        next.policy_env = policy_env.clone();
        next.project_assets_env = project_assets_env;
        next.pack_dir_env = pack_dir_env;

        let mut changed = Vec::new();

        // 1. Project & installed packs.
        let any_installed_suspect = suspect_ids.iter().any(|id| {
            self.entries
                .get(id)
                .is_some_and(|e| e.kind == PackKind::InstalledPack)
        });
        if rescan_project || any_installed_suspect {
            let fresh_list =
                capture_project_and_packs(&self.base_dir, &self.world_id, policy_env.as_deref());
            let fresh_map: BTreeMap<String, PackFingerprintEntry> = fresh_list
                .into_iter()
                .map(|e| (e.id.clone(), e))
                .collect();

            let old_project_ids: BTreeSet<String> = self
                .entries
                .iter()
                .filter(|(_, e)| matches!(e.kind, PackKind::Project | PackKind::InstalledPack))
                .map(|(k, _)| k.clone())
                .collect();
            let new_project_ids: BTreeSet<String> = fresh_map.keys().cloned().collect();

            for id in old_project_ids.union(&new_project_ids) {
                match (self.entries.get(id), fresh_map.get(id)) {
                    (Some(old), Some(new)) => {
                        if old.content_hash != new.content_hash {
                            changed.push(ChangedPack {
                                id: id.clone(),
                                kind: new.kind,
                                root_dir: Some(old.root_dir.clone()),
                                lib_dir: old.lib_dir.clone().or_else(|| new.lib_dir.clone()),
                                old_cache_manifest_fp: old.cache_manifest_fp.clone(),
                            });
                        }
                        next.entries.insert(id.clone(), new.clone());
                    }
                    (Some(old), None) => {
                        changed.push(ChangedPack {
                            id: id.clone(),
                            kind: old.kind,
                            root_dir: Some(old.root_dir.clone()),
                            lib_dir: old.lib_dir.clone(),
                            old_cache_manifest_fp: old.cache_manifest_fp.clone(),
                        });
                        next.entries.remove(id);
                    }
                    (None, Some(new)) => {
                        changed.push(ChangedPack {
                            id: id.clone(),
                            kind: new.kind,
                            root_dir: Some(new.root_dir.clone()),
                            lib_dir: new.lib_dir.clone(),
                            old_cache_manifest_fp: None,
                        });
                        next.entries.insert(id.clone(), new.clone());
                    }
                    (None, None) => {}
                }
            }
        }

        // 2. PBR library & overlay.
        let pbr_suspect = suspect_ids.contains("pbr");
        let overlay_suspect = suspect_ids.contains("pbr-overlay");
        if pbr_suspect || overlay_suspect {
            let combined_pbr_fp = agf_assets::pbr_library::Library::current()
                .map(|l| l.manifest_fingerprint());
            if pbr_suspect {
                match (self.entries.get("pbr"), &pbr_dir) {
                    (Some(old), Some(dir)) => {
                        let new =
                            capture_pbr_entry("pbr", PackKind::Pbr, dir, combined_pbr_fp.clone());
                        if old.content_hash != new.content_hash {
                            changed.push(ChangedPack {
                                id: "pbr".to_owned(),
                                kind: PackKind::Pbr,
                                root_dir: Some(old.root_dir.clone()),
                                lib_dir: None,
                                old_cache_manifest_fp: old.cache_manifest_fp.clone(),
                            });
                        }
                        next.entries.insert("pbr".to_owned(), new);
                    }
                    (Some(old), None) => {
                        changed.push(ChangedPack {
                            id: "pbr".to_owned(),
                            kind: PackKind::Pbr,
                            root_dir: Some(old.root_dir.clone()),
                            lib_dir: None,
                            old_cache_manifest_fp: old.cache_manifest_fp.clone(),
                        });
                        next.entries.remove("pbr");
                    }
                    (None, Some(dir)) => {
                        let new =
                            capture_pbr_entry("pbr", PackKind::Pbr, dir, combined_pbr_fp.clone());
                        changed.push(ChangedPack {
                            id: "pbr".to_owned(),
                            kind: PackKind::Pbr,
                            root_dir: Some(dir.clone()),
                            lib_dir: None,
                            old_cache_manifest_fp: None,
                        });
                        next.entries.insert("pbr".to_owned(), new);
                    }
                    (None, None) => {}
                }
            }
            if overlay_suspect {
                match (self.entries.get("pbr-overlay"), &pbr_overlay_dir) {
                    (Some(old), Some(dir)) => {
                        let new = capture_pbr_entry(
                            "pbr-overlay",
                            PackKind::PbrOverlay,
                            dir,
                            combined_pbr_fp.clone(),
                        );
                        if old.content_hash != new.content_hash {
                            changed.push(ChangedPack {
                                id: "pbr-overlay".to_owned(),
                                kind: PackKind::PbrOverlay,
                                root_dir: Some(old.root_dir.clone()),
                                lib_dir: None,
                                old_cache_manifest_fp: old.cache_manifest_fp.clone(),
                            });
                        }
                        next.entries.insert("pbr-overlay".to_owned(), new);
                    }
                    (Some(old), None) => {
                        changed.push(ChangedPack {
                            id: "pbr-overlay".to_owned(),
                            kind: PackKind::PbrOverlay,
                            root_dir: Some(old.root_dir.clone()),
                            lib_dir: None,
                            old_cache_manifest_fp: old.cache_manifest_fp.clone(),
                        });
                        next.entries.remove("pbr-overlay");
                    }
                    (None, Some(dir)) => {
                        let new = capture_pbr_entry(
                            "pbr-overlay",
                            PackKind::PbrOverlay,
                            dir,
                            combined_pbr_fp.clone(),
                        );
                        changed.push(ChangedPack {
                            id: "pbr-overlay".to_owned(),
                            kind: PackKind::PbrOverlay,
                            root_dir: Some(dir.clone()),
                            lib_dir: None,
                            old_cache_manifest_fp: None,
                        });
                        next.entries.insert("pbr-overlay".to_owned(), new);
                    }
                    (None, None) => {}
                }
            }
        }

        // 3. Prop library.
        if suspect_ids.contains("props") {
            let new = capture_props_entry(&props_dir);
            let old = self.entries.get("props");
            if old.is_none_or(|o| o.content_hash != new.content_hash) {
                changed.push(ChangedPack {
                    id: "props".to_owned(),
                    kind: PackKind::Props,
                    root_dir: Some(old.map_or_else(|| props_dir.clone(), |o| o.root_dir.clone())),
                    lib_dir: None,
                    old_cache_manifest_fp: old.and_then(|o| o.cache_manifest_fp.clone()),
                });
            }
            next.entries.insert("props".to_owned(), new);
        }

        // 4. Model library.
        if suspect_ids.contains("models") {
            let new = capture_models_entry(&models_dir);
            let old = self.entries.get("models");
            if old.is_none_or(|o| o.content_hash != new.content_hash) {
                changed.push(ChangedPack {
                    id: "models".to_owned(),
                    kind: PackKind::Models,
                    root_dir: Some(old.map_or_else(|| models_dir.clone(), |o| o.root_dir.clone())),
                    lib_dir: Some(old.map_or_else(|| models_dir.clone(), |o| o.root_dir.clone())),
                    old_cache_manifest_fp: old.and_then(|o| o.cache_manifest_fp.clone()),
                });
            }
            next.entries.insert("models".to_owned(), new);
        }

        // 5. Standalone module libraries. Pack resolution and invalidation stay with the lock.
        for slot in 0..self.world_model_dirs.len().max(world_model_dirs.len()) {
            let id = format!("world-models:{slot}");
            let old_dir = self.world_model_dirs.get(slot);
            let new_dir = world_model_dirs.get(slot);
            if old_dir == new_dir && !suspect_ids.contains(&id) {
                continue;
            }
            let old = self.entries.get(&id);
            let new = new_dir.map(|dir| capture_ordered_model_entry(slot, dir));
            if old_dir != new_dir || old.map(|e| &e.content_hash) != new.as_ref().map(|e| &e.content_hash) {
                changed.push(ChangedPack {
                    id: id.clone(),
                    kind: PackKind::Models,
                    root_dir: old_dir.or(new_dir).cloned(),
                    lib_dir: old_dir.or(new_dir).cloned(),
                    old_cache_manifest_fp: old.and_then(|e| e.cache_manifest_fp.clone()),
                });
            }
            if let Some(entry) = new {
                next.entries.insert(id, entry);
            } else {
                next.entries.remove(&id);
            }
        }
        next.world_model_dirs = world_model_dirs;

        changed.sort_by(|a, b| a.id.cmp(&b.id));
        PackCheckOutcome {
            changed,
            refreshed_table: Some(next),
            quick_check_ms,
            files_statted,
        }
    }
}

type ResolvedMaterials = HashMap<(usize, usize), (Arc<Mesh>, Material)>;

#[derive(Default)]
pub(crate) struct MaterialEdits {
    // Mesh identities change with camera LOD and world rebuilds. Keep the logical edits
    // (including wildcard edits on unlabelled scatter) in submission order instead.
    commands: Vec<MaterialEdit>,
    reported_parts: HashSet<(String, usize)>,
    pending: bool,
}

impl MaterialEdits {
    pub(crate) fn reported_parts(&self) -> usize {
        self.reported_parts.len()
    }

    fn push(&mut self, mut edit: MaterialEdit) {
        edit.split_base();
        // Different selectors can overlap, including through shared meshes. Leave
        // surviving fields at their original positions relative to those edits.
        self.commands.retain_mut(|earlier| {
            earlier.object != edit.object
                || earlier.part != edit.part
                || earlier.retain_fields_not_set_by(&edit)
        });
        self.commands.push(edit);
        self.pending = true;
    }

    fn resolve(&self, shapes: &[Shape]) -> ResolvedMaterials {
        let mut resolved = HashMap::new();
        for edit in &self.commands {
            for (mesh, _) in edit.matching_meshes(shapes) {
                // This LOD may have fewer parts than the mesh validated by set.
                for part in edit.parts(mesh) {
                    let (_, material) = resolved
                        .entry((Arc::as_ptr(mesh) as usize, part))
                        .or_insert_with(|| (Arc::clone(mesh), mesh.parts[part].material.clone()));
                    edit.apply_to(material);
                }
            }
        }
        resolved
    }

    /// Re-resolve against each draw's selected meshes, even without new edits: a camera
    /// cut or a fresh device can require writes to a different set of GPU buffers.
    pub(crate) fn flush(
        &mut self,
        renderer: &mut Renderer,
        scene: &Scene,
        for_draw: bool,
    ) -> Result<usize> {
        if self.commands.is_empty() || (!for_draw && !self.pending) {
            return Ok(0);
        }
        let resolved = self.resolve(&scene.shapes);
        if !resolved.is_empty() {
            renderer.prepare_meshes(scene)?;
        }
        let count = resolved
            .into_iter()
            .filter(|((_, part), (mesh, material))| {
                renderer.update_material_uniform(mesh, *part, material)
            })
            .count();
        self.pending = false;
        Ok(count)
    }
}

impl MaterialEdit {
    fn matches(&self, shape: &Shape) -> bool {
        self.object == "*"
            || shape.object.as_deref().is_some_and(|object| {
                object
                    .strip_prefix(self.object.as_str())
                    .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with([':', '#', '/']))
            })
    }

    fn matching_meshes<'a>(
        &'a self,
        shapes: &'a [Shape],
    ) -> impl Iterator<Item = (&'a Arc<Mesh>, Option<&'a str>)> + 'a {
        let mut seen = HashSet::new();
        shapes
            .iter()
            .filter(|shape| self.matches(shape))
            .filter_map(move |shape| {
                let mesh = shape.placement.mesh.as_ref()?;
                seen.insert(Arc::as_ptr(mesh))
                    .then_some((mesh, shape.object.as_deref()))
            })
    }

    fn parts(&self, mesh: &Mesh) -> std::ops::Range<usize> {
        match self.part {
            Some(part) if part < mesh.parts.len() => part..part + 1,
            Some(_) => 0..0,
            None => 0..mesh.parts.len(),
        }
    }
}

/// Running-world state supporting incremental tiered hot edits and GPU material uniform updates.
pub struct HotWorld {
    pub path: Option<PathBuf>,
    pub bundle: WorldBundle,
    pub cameras: Vec<GateCamera>,
    pub clip: (f32, f32),
    /// Resolved JSON value backing `bundle.desc`, kept in sync for dot-path / merge-patch edits.
    pub desc_json: Value,
    /// Optional explicit time-of-day passed at load time.
    tod: Option<TimeOfDay>,
    /// Resolved pack fingerprint table watched across reloads and resident requests.
    pub pack_fingerprints: PackFingerprintTable,
    /// Duration (ms) of the most recent pack quick-check.
    pub last_pack_check_ms: f64,
    pub(crate) materials: MaterialEdits,
    /// Fingerprint of every asset-policy file along `bundle.desc.extends_chain` at last build.
    policy_fingerprint: String,
}

impl HotWorld {
    pub fn load_file(path: impl AsRef<Path>, tod: Option<TimeOfDay>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let (desc_json, chain) = agf_assets::world::resolve_extends_with_chain(&path, 0)?;
        let bytes = serde_json::to_vec(&desc_json)?;
        let mut desc = agf_assets::world::load_world_bytes(&bytes)
            .with_context(|| format!("world {}", path.display()))?;
        desc.extends_chain = chain;
        let base_dir = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let policy_fingerprint =
            agf_assets::asset_resolve::Policy::fingerprint_chain(&desc.policy_chain(base_dir));
        let pack_fingerprints = PackFingerprintTable::capture_with_models(base_dir, &desc.id, &desc.model_libraries);
        let bundle = world_builder::build_world_in(desc, tod, base_dir)?;
        let cameras = world_builder::world_cameras(&bundle);
        let clip = world_builder::clip_planes(&bundle);
        Ok(Self {
            path: Some(path),
            bundle,
            cameras,
            clip,
            desc_json,
            tod,
            pack_fingerprints,
            last_pack_check_ms: 0.0,
            materials: MaterialEdits::default(),
            policy_fingerprint,
        })
    }

    pub fn from_desc(desc: WorldDesc, base_dir: impl AsRef<Path>, tod: Option<TimeOfDay>) -> Result<Self> {
        let mut desc_json = serde_json::to_value(&desc)?;
        strip_null_object_fields(&mut desc_json);
        let pack_fingerprints = PackFingerprintTable::capture_with_models(base_dir.as_ref(), &desc.id, &desc.model_libraries);
        let policy_fingerprint = agf_assets::asset_resolve::Policy::fingerprint_chain(
            &desc.policy_chain(base_dir.as_ref()),
        );
        let bundle = world_builder::build_world_in(desc, tod, base_dir.as_ref())?;
        let cameras = world_builder::world_cameras(&bundle);
        let clip = world_builder::clip_planes(&bundle);
        Ok(Self {
            path: None,
            bundle,
            cameras,
            clip,
            desc_json,
            tod,
            pack_fingerprints,
            last_pack_check_ms: 0.0,
            materials: MaterialEdits::default(),
            policy_fingerprint,
        })
    }

    fn invalidate_caches_for_packs(base_dir: &Path, changed: &[ChangedPack]) -> usize {
        let canon_base = crate::cache_check::canonical_path(base_dir);
        let mut evicted = 0usize;
        for ch in changed {
            let old_manifest_fp = ch.old_cache_manifest_fp.as_deref();
            let canon_root = ch
                .root_dir
                .as_deref()
                .map(crate::cache_check::canonical_path);
            let canon_lib = ch
                .lib_dir
                .as_deref()
                .map(crate::cache_check::canonical_path);
            match ch.kind {
                PackKind::Pbr | PackKind::PbrOverlay => {
                    agf_assets::pbr_library::Library::invalidate_current();
                    evicted += crate::tree_species::invalidate_cache_matching(
                        Some(&canon_base),
                        old_manifest_fp,
                    );
                    evicted += crate::world_scatter::invalidate_grass_groups_matching(
                        Some(&canon_base),
                        old_manifest_fp,
                    );
                    evicted += crate::world_scatter::invalidate_prop_lods_matching(
                        Some(&canon_base),
                        None,
                        None,
                        old_manifest_fp,
                    );
                }
                PackKind::Props => {
                    evicted += crate::world_scatter::invalidate_prop_lods_matching(
                        Some(&canon_base),
                        canon_root.as_deref(),
                        None,
                        None,
                    );
                }
                PackKind::Models => {
                    crate::world_scatter::invalidate_current_model_library();
                    evicted += crate::world_scatter::invalidate_prop_lods_matching(
                        Some(&canon_base),
                        None,
                        canon_root.as_deref(),
                        None,
                    );
                }
                PackKind::InstalledPack | PackKind::Project => {
                    evicted += crate::scanned_trees::invalidate_cache_matching(
                        Some(&canon_base),
                        canon_lib.as_deref(),
                        old_manifest_fp,
                    );
                    evicted += crate::world_scatter::invalidate_prop_lods_matching(
                        Some(&canon_base),
                        None,
                        canon_lib.as_deref(),
                        None,
                    );
                    if ch.kind == PackKind::Project {
                        evicted += crate::tree_species::invalidate_cache_matching(
                            Some(&canon_base),
                            None,
                        );
                        evicted += crate::world_scatter::invalidate_grass_groups_matching(
                            Some(&canon_base),
                            None,
                        );
                    }
                }
            }
        }
        evicted
    }

    /// Quick pack fingerprint check (`size + mtime` only unless changed) and automatic
    /// `TerrainCached` rebuild if any resolved pack's content hash changed.
    /// Keeps in-memory `desc_json` edits (`set`) intact rather than reloading `.world.json`.
    pub fn check_and_reload_packs(&mut self) -> Result<PackSyncReport> {
        let start = Instant::now();
        let check = self.pack_fingerprints.check_changes();
        let quick_check_ms = check.quick_check_ms;
        let files_statted = check.files_statted;
        self.last_pack_check_ms = quick_check_ms;
        if check.changed.is_empty() {
            if let Some(table) = check.refreshed_table {
                self.pack_fingerprints = table;
            }
            return Ok(PackSyncReport {
                quick_check_ms,
                files_statted,
                reload: None,
            });
        }

        let base_dir = self.bundle.base_dir.clone();
        let changed_fields: Vec<String> = check
            .changed
            .iter()
            .map(|c| format!("packs:{}", c.id))
            .collect();
        Self::invalidate_caches_for_packs(&base_dir, &check.changed);

        let next_desc = self.bundle.desc.clone();
        let next_policy_fp =
            agf_assets::asset_resolve::Policy::fingerprint_chain(&next_desc.policy_chain(&base_dir));
        let next_bundle = world_builder::build_world_in(next_desc, self.tod, &base_dir)?;
        let hit = next_bundle.terrain_cache_hit;
        self.cameras = world_builder::world_cameras(&next_bundle);
        self.clip = world_builder::clip_planes(&next_bundle);
        self.bundle = next_bundle;
        if let Some(table) = check.refreshed_table {
            self.pack_fingerprints = table;
        }
        self.policy_fingerprint = next_policy_fp;
        self.materials.pending = true;

        Ok(PackSyncReport {
            quick_check_ms,
            files_statted,
            reload: Some(HotEditReport {
                tier: RebuildTier::TerrainCached,
                changed_fields,
                rebuilt_scatter_rules: Vec::new(),
                reused_scatter_rules: Vec::new(),
                terrain_cache_hit: Some(hit),
                materials_updated: 0,
                elapsed_ms: round_ms(start),
                diagnostics: self.bundle.diagnostics.clone(),
            }),
        })
    }

    /// Reload the `.world.json` from disk (comparing world.json first, then the resolved pack
    /// fingerprint table) and apply the minimal valid rebuild tier.
    pub fn reload_from_disk(&mut self) -> Result<HotEditReport> {
        let path = self
            .path
            .as_ref()
            .context("world was not loaded from a file; cannot reload from disk")?;
        let (next_json, chain) = agf_assets::world::resolve_extends_with_chain(path, 0)?;
        self.apply_world_json_with_pack_check(next_json, chain)
    }

    /// Apply already-resolved disk JSON, its extends chain, and pack changes in one rebuild.
    pub(crate) fn apply_world_json_with_pack_check(
        &mut self,
        next_json: Value,
        chain: Vec<WorldChainEntry>,
    ) -> Result<HotEditReport> {
        self.apply_world_json_with_chain(next_json, Some(chain))
    }

    /// Apply a dot-path edit (e.g. `sky.sun_elevation_deg = 22.0`, `cameras.hero_castle.fov_deg = 45`).
    pub fn set_path(&mut self, path: &str, value: Value) -> Result<HotEditReport> {
        let mut candidate = self.desc_json.clone();
        apply_json_path(&mut candidate, path, value)?;
        self.apply_world_json(candidate)
    }

    /// Apply a JSON merge patch onto the current world description.
    pub fn apply_merge_patch(&mut self, patch: Value) -> Result<HotEditReport> {
        let mut candidate = self.desc_json.clone();
        merge_json_patch(&mut candidate, patch);
        self.apply_world_json(candidate)
    }

    /// Validate `candidate_json` as an `agf-world/0.1` document and apply the minimal rebuild tier.
    /// On validation error, the existing world state is preserved untouched.
    pub fn apply_world_json(&mut self, candidate_json: Value) -> Result<HotEditReport> {
        self.apply_world_json_with_chain(candidate_json, None)
    }

    fn apply_world_json_with_chain(
        &mut self,
        candidate_json: Value,
        disk_chain: Option<Vec<WorldChainEntry>>,
    ) -> Result<HotEditReport> {
        let start = Instant::now();
        let bytes = serde_json::to_vec(&candidate_json)?;
        let mut next_desc = agf_assets::world::load_world_bytes(&bytes)
            .context("hot world edit failed schema/semantic validation; previous world kept")?;
        let disk_chain_is_present = disk_chain.is_some();
        match disk_chain {
            Some(chain) => next_desc.extends_chain = chain,
            None => {
                next_desc.extends_chain = self.bundle.desc.extends_chain.clone();
                if let Some(last) = next_desc.extends_chain.last_mut() {
                    last.world_id = next_desc.id.clone();
                }
            }
        }
        let plan = classify_world_diff(&self.bundle.desc, &next_desc);
        let pack_check = disk_chain_is_present.then(|| self.pack_fingerprints.check_changes());
        if let Some(check) = &pack_check {
            self.last_pack_check_ms = check.quick_check_ms;
        }
        let mut changed_fields: Vec<String> = plan
            .changed_fields
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let (changed_packs, refreshed_table) = match pack_check {
            Some(pc) => (pc.changed, pc.refreshed_table),
            None => (Vec::new(), None),
        };
        let packs_changed = !changed_packs.is_empty();
        for ch in &changed_packs {
            changed_fields.push(format!("packs:{}", ch.id));
        }

        let next_policy_fp = agf_assets::asset_resolve::Policy::fingerprint_chain(
            &next_desc.policy_chain(&self.bundle.base_dir),
        );
        let policy_changed = next_policy_fp != self.policy_fingerprint;
        if policy_changed {
            changed_fields.push("asset_policy".to_owned());
        }
        // The sidecar can change while the world JSON and packs are byte-identical.
        let weather_changed = disk_chain_is_present
            && self.bundle.desc.weather_families == next_desc.weather_families
            && world_builder::read_weather_families(
                &next_desc,
                &self.bundle.base_dir,
                self.bundle.stats["mode"] == "massing",
            )? != self.bundle.weather_families;
        if weather_changed {
            changed_fields.push("weather_families".to_owned());
        }
        let effective_tier = if policy_changed || packs_changed || weather_changed {
            RebuildTier::TerrainCached
        } else {
            plan.tier
        };

        if effective_tier != RebuildTier::TerrainCached
            && let Some(table) = &refreshed_table
        {
            self.pack_fingerprints = table.clone();
        }

        match effective_tier {
            RebuildTier::None => Ok(HotEditReport {
                tier: RebuildTier::None,
                changed_fields,
                rebuilt_scatter_rules: Vec::new(),
                reused_scatter_rules: Vec::new(),
                terrain_cache_hit: None,
                materials_updated: 0,
                elapsed_ms: round_ms(start),
                diagnostics: Vec::new(),
            }),
            RebuildTier::CameraOnly => {
                self.bundle.desc.cameras = next_desc.cameras;
                self.bundle.desc.camera_paths = next_desc.camera_paths;
                self.cameras = world_builder::world_cameras(&self.bundle);
                self.desc_json = candidate_json;
                Ok(HotEditReport {
                    tier: RebuildTier::CameraOnly,
                    changed_fields,
                    rebuilt_scatter_rules: Vec::new(),
                    reused_scatter_rules: Vec::new(),
                    terrain_cache_hit: None,
                    materials_updated: 0,
                    elapsed_ms: round_ms(start),
                    diagnostics: Vec::new(),
                })
            }
            RebuildTier::UniformOnly => {
                let diags = self.apply_uniform_updates(&next_desc, &plan)?;
                self.bundle.desc = next_desc;
                if plan.cameras_changed {
                    self.cameras = world_builder::world_cameras(&self.bundle);
                }
                self.desc_json = candidate_json;
                Ok(HotEditReport {
                    tier: RebuildTier::UniformOnly,
                    changed_fields,
                    rebuilt_scatter_rules: Vec::new(),
                    reused_scatter_rules: Vec::new(),
                    terrain_cache_hit: None,
                    materials_updated: 0,
                    elapsed_ms: round_ms(start),
                    diagnostics: diags,
                })
            }
            RebuildTier::ScatterLayer => {
                let mut diags = Vec::new();
                if plan.uniform_fields_changed {
                    diags.extend(self.apply_uniform_updates(&next_desc, &plan)?);
                }
                let (rebuilt, reused, scatter_diags) = self.apply_scatter_updates(&next_desc)?;
                diags.extend(scatter_diags);
                self.bundle.desc = next_desc;
                if plan.cameras_changed {
                    self.cameras = world_builder::world_cameras(&self.bundle);
                }
                self.desc_json = candidate_json;
                Ok(HotEditReport {
                    tier: RebuildTier::ScatterLayer,
                    changed_fields,
                    rebuilt_scatter_rules: rebuilt,
                    reused_scatter_rules: reused,
                    terrain_cache_hit: None,
                    materials_updated: 0,
                    elapsed_ms: round_ms(start),
                    diagnostics: diags,
                })
            }
            RebuildTier::TerrainCached => {
                let base_dir = self.bundle.base_dir.clone();
                let asset_inputs_changed = next_desc.id != self.bundle.desc.id
                    || next_desc.model_libraries != self.bundle.desc.model_libraries;
                if packs_changed {
                    Self::invalidate_caches_for_packs(&base_dir, &changed_packs);
                }
                let next_table = if asset_inputs_changed {
                    Some(PackFingerprintTable::capture_with_models(
                        &base_dir, &next_desc.id, &next_desc.model_libraries,
                    ))
                } else {
                    refreshed_table
                };
                let next_bundle = world_builder::build_world_in(next_desc, self.tod, &base_dir)?;
                let hit = next_bundle.terrain_cache_hit;
                self.cameras = world_builder::world_cameras(&next_bundle);
                self.clip = world_builder::clip_planes(&next_bundle);
                self.bundle = next_bundle;
                self.desc_json = candidate_json;
                if let Some(table) = next_table {
                    self.pack_fingerprints = table;
                }
                self.policy_fingerprint = next_policy_fp;
                self.materials.pending = true;
                Ok(HotEditReport {
                    tier: RebuildTier::TerrainCached,
                    changed_fields,
                    rebuilt_scatter_rules: Vec::new(),
                    reused_scatter_rules: Vec::new(),
                    terrain_cache_hit: Some(hit),
                    materials_updated: 0,
                    elapsed_ms: round_ms(start),
                    diagnostics: self.bundle.diagnostics.clone(),
                })
            }
            RebuildTier::MaterialUniform => unreachable!("world diff never returns MaterialUniform"),
        }
    }

    /// Hot-edit scalar material parameters on matched scene shapes. Only writes GPU material
    /// uniform buffers (`queue.write_buffer`) when flushed to a [`Renderer`].
    pub fn apply_material_edit(&mut self, edit: MaterialEdit) -> Result<HotEditReport> {
        let start = Instant::now();
        let mut updated = 0;
        let mut reported_parts = Vec::new();
        for (mesh, id) in edit.matching_meshes(&self.bundle.world.scene.shapes) {
            if let Some(part) = edit.part {
                ensure!(
                    part < mesh.parts.len(),
                    "material edit `{}`: part index {part} out of bounds (mesh has {} parts)",
                    edit.object,
                    mesh.parts.len()
                );
            }
            for part in edit.parts(mesh) {
                updated += 1;
                if let Some(id) = id {
                    reported_parts.push((id.to_owned(), part));
                }
            }
        }
        ensure!(
            updated > 0,
            "material edit matched no mesh shapes for object `{}`",
            edit.object
        );
        self.materials.reported_parts.extend(reported_parts);
        let field = format!("material.{}", edit.object);
        self.materials.push(edit);

        Ok(HotEditReport {
            tier: RebuildTier::MaterialUniform,
            changed_fields: vec![field],
            rebuilt_scatter_rules: Vec::new(),
            reused_scatter_rules: Vec::new(),
            terrain_cache_hit: None,
            materials_updated: updated,
            elapsed_ms: round_ms(start),
            diagnostics: Vec::new(),
        })
    }

    /// Inspect the effective material (including any hot overrides) for `(object_id, part_index)`.
    pub fn effective_material(&self, object_id: &str, part_index: usize) -> Option<Material> {
        let shapes = &self.bundle.world.scene.shapes;
        let mesh = shapes
            .iter()
            .filter(|shape| shape.object.as_deref() == Some(object_id))
            .filter_map(|shape| shape.placement.mesh.as_ref())
            .find(|mesh| part_index < mesh.parts.len())?;
        Some(
            self.materials
                .resolve(shapes)
                .remove(&(Arc::as_ptr(mesh) as usize, part_index))
                .map_or_else(
                    || mesh.parts[part_index].material.clone(),
                    |(_, material)| material,
                ),
        )
    }

    fn apply_uniform_updates(
        &mut self,
        next: &WorldDesc,
        plan: &WorldDiffPlan,
    ) -> Result<Vec<String>> {
        let diagnostics = if plan.look_uniforms_changed {
            self.apply_look_uniform_updates(next, plan.layers_changed)?
        } else {
            Vec::new()
        };
        if plan.foliage_lighting_changed {
            self.bundle.world.lighting_ext.atmosphere.foliage_lighting =
                world_builder::world_foliage_lighting(next);
        }
        Ok(diagnostics)
    }

    fn apply_look_uniform_updates(
        &mut self,
        next: &WorldDesc,
        layers_changed: bool,
    ) -> Result<Vec<String>> {
        let mut diagnostics = Vec::new();
        let sky_tod = world_builder::sky_preset_time(
            next.sky.as_ref().map(|s| s.preset.as_str()),
            &mut diagnostics,
        );
        let mut look = world_builder::resolve_world_look(
            next,
            &self.bundle.base_dir,
            sky_tod,
            &mut diagnostics,
        )?;
        if self.bundle.stats["mode"] == "massing" {
            // The cold builder replaces several water look values; uniform-only edits in massing
            // cannot change water, so retain the already resolved clay overrides.
            look.water = self
                .bundle
                .world
                .look
                .as_ref()
                .and_then(|look| look.water.clone());
        }
        self.bundle.world.look = Some(look);
        self.bundle.world.day_cycle = next.day_cycle.unwrap_or_default();
        if self.bundle.world.day_cycle.enabled {
            self.bundle.world.set_hour(self.bundle.world.day_cycle.start_hour);
        } else {
            self.bundle.world.set_time_of_day(sky_tod);
        }

        // Clouds uniform state.
        self.bundle.world.clouds = match &next.clouds {
            Some(c) => world_builder::cloud_layer(c)?,
            None => Default::default(),
        };
        if self.bundle.stats["mode"] != "massing" {
            match &next.season_fx {
                Some(sfx) => self.bundle.world.set_season_state(
                    sfx.resolve(),
                    sfx.cycle_length_s.max(0.0),
                    sfx.particles,
                ),
                None => self.bundle.world.set_season_state(
                    agf_core::season::SeasonState::default(),
                    0.0,
                    false,
                ),
            }
        }
        if self
            .bundle
            .world
            .look
            .as_ref()
            .and_then(|l| l.sky_hdri.as_ref())
            .is_some_and(|h| h.replace_clouds)
            && self.bundle.world.clouds.enabled
        {
            self.bundle.world.clouds.enabled = false;
            diagnostics.push("sky.hdri: volumetric clouds suppressed (replace_clouds=true)".into());
        }
        if let Some(rig) = next
            .sky
            .as_ref()
            .and_then(|s| s.light_rig.as_ref())
            .filter(|r| r.rig.subject_in_sun)
            && let Ok(sun) = world_builder::world_rig_sun(next, rig)
        {
            let subject = match (&rig.camera, &rig.approach) {
                (Some(name), _) => next
                    .cameras
                    .iter()
                    .find(|c| &c.name == name)
                    .map(|c| glam::Vec3::from(c.target.map(|v| v as f32))),
                (None, Some([_, b])) => Some(glam::Vec3::new(b[0] as f32, 10.0, b[1] as f32)),
                _ => None,
            };
            let toward = glam::Vec3::from(sun.toward().map(|v| v as f32));
            if let Some(p) = subject
                && let Some((dt, off, _)) = world_builder::cloud_gap_offset(
                    &self.bundle.world.clouds,
                    p,
                    rig.rig.subject_radius_m.unwrap_or(25.0) as f32,
                    toward,
                    0.0,
                )
            {
                self.bundle.world.clouds.field_offset_m = off;
                diagnostics.push(format!(
                    "sky.light_rig: clouds drifted {dt:.0} s along the wind to put the subject in sun"
                ));
            }
        }

        // GI and weathering scalars.
        self.bundle.gi = world_builder::gi_settings(next.gi.as_ref());
        if self.bundle.stats["mode"] != "massing" {
            self.bundle.world.surface.weathering =
                crate::world_surface::weathering(next.weathering.as_ref());
        }

        // Terrain surface blending rules (rock/sand/snow slope & height uniforms) without touching heightfield.
        if layers_changed {
            let mut o = (*self.bundle.world.outdoor).clone();
            if let Some(hf) = &o.heightfield {
                let mut next_hf = (**hf).clone();
                next_hf.surface = world_builder::surface_rule(
                    &next.layers,
                    next.forest.as_ref(),
                    next.terrain.water_level_m,
                    next.terrain.far_ring.as_ref(),
                    &mut diagnostics,
                );
                o.heightfield = Some(Arc::new(next_hf));
                o.revision = o.revision.wrapping_add(1);
                self.bundle.world.outdoor = Arc::new(o);
            }
        }

        // GPU scatter uniform-tier parameter updates (reuses the baked height/mask field).
        if self.bundle.stats["mode"] != "massing"
            && next.gpu_scatter_enabled()
            && let Some(existing) = &self.bundle.world.outdoor.gpu_grass
        {
            let next_params = world_builder::gpu_grass_params(
                next,
                Arc::clone(&existing.field),
                next.terrain.water_level_m as f32,
            );
            if *existing != next_params {
                let mut o = (*self.bundle.world.outdoor).clone();
                o.gpu_grass = Some(next_params);
                o.revision = o.revision.wrapping_add(1);
                self.bundle.world.outdoor = Arc::new(o);
            }
        }
        Ok(diagnostics)
    }

    fn apply_scatter_updates(
        &mut self,
        next: &WorldDesc,
    ) -> Result<(Vec<String>, Vec<String>, Vec<String>)> {
        let assets =
            crate::world_assets::WorldAssets::for_world(&self.bundle.base_dir, next)?;
        let half = self.bundle.near.size_m * 0.5;
        let margin = self.bundle.near.cell_m() * 2.0;
        let water_level = next.terrain.water_level_m as f32;
        let mut roads: Vec<Polyline> = next
            .roads
            .iter()
            .map(|r| Polyline {
                points: r.points.iter().map(|p| [p[0] as f32, p[1] as f32]).collect(),
                half_width: r.width_m as f32 * 0.5,
            })
            .collect();
        roads.extend(self.bundle.world.anchors.roads.iter().cloned());

        let mut cache = std::mem::take(&mut self.bundle.scatter_cache);
        let res = {
            let ground = |x: f32, z: f32| self.bundle.terrain(x, z);
            let sw = ScatterWorld {
                height: &ground,
                bounds: [-half + margin, -half + margin, half - margin, half - margin],
                water_level: Some(water_level),
                layers: &next.layers,
                buildings: &self.bundle.world.anchors.buildings,
                roads: &roads,
                obstacles: &self.bundle.world.anchors.obstacles,
            };
            crate::world_scatter::build_scatter_incremental_with_options(
                &next.scatter,
                sw,
                next.terrain.seed,
                &self.bundle.base_dir,
                next.trees.as_ref(),
                &assets,
                &mut cache,
                next.gpu_scatter_enabled(),
            )
        };
        self.bundle.scatter_cache = cache;
        let (mut layer, stats, diags, report) = res?;
        let stones = crate::world_scatter::add_configured_river_stones(
            &mut layer, self.bundle.river.as_deref(), |x, z| self.bundle.terrain(x, z),
        )?;
        self.bundle.stats["scatter"] = json!({
            "rules": stats,
            "instances": layer.items.len(),
            "rebuilt_rules": report.rebuilt,
            "reused_rules": report.reused,
        });
        if let Some((placements, instances)) = stones {
            self.bundle.stats["scatter"]["river_stone_placements"] = json!(placements);
            self.bundle.stats["scatter"]["river_stones"] = json!(instances);
        }
        if next.scatter.is_empty() && stones.is_none() {
            self.bundle.world.scatter = None;
            let mut shapes = self.bundle.world.scene.shapes.to_vec();
            shapes.truncate(self.bundle.world.scatter_start);
            if let Some(t) = &self.bundle.world.trees {
                shapes.extend(t.shapes(None));
            }
            self.bundle.world.scene.shapes = Arc::from(shapes);
            self.bundle.world.scatter_eye_reset();
        } else {
            self.bundle.world.set_scatter(layer);
        }
        Ok((report.rebuilt, report.reused, diags))
    }
}

fn round_ms(start: Instant) -> f64 {
    (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0
}

fn round_us_ms(start: Instant) -> f64 {
    (start.elapsed().as_secs_f64() * 1_000_000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_digest::world_digest;

    #[test]
    fn s03_resident_tracks_world_library_manifest_changes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let library = temp.path().join("local-models");
        std::fs::create_dir(&library)?;
        let table = PackFingerprintTable::capture_with_models(
            temp.path(), "sample", &["local-models".to_owned()],
        );
        std::fs::write(
            library.join("manifest.json"),
            br#"{"schema":"rge-model-library/0.1","models":{}}"#,
        )?;
        let change = table.check_changes();
        assert!(change.changed.iter().any(|entry| entry.id == "world-models:0"));
        let refreshed = change.refreshed_table.context("updated library fingerprints")?;
        assert_eq!(refreshed.entries["world-models:0"].root_dir, library);
        assert!(!refreshed.check_changes().changed.iter().any(|entry| entry.id == "world-models:0"));
        Ok(())
    }

    #[test]
    fn s03_resident_tracks_a_locked_pack_arriving_at_its_recorded_path() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let pack = temp.path().join(".assets/fixture");
        let raw = serde_json::to_vec(&json!({
            "schema": "agf-pack/0.1", "id": "fixture", "version": "0.1.0",
            "visibility": "public",
            "compat": {"engine_min": "0.0.0", "engine_max_exclusive": "99.0.0", "schemas": {}},
            "assets": {}, "roles": {}, "data": {}, "redistribution": {}, "totals": {}
        }))?;
        std::fs::write(temp.path().join("assets.lock.json"), serde_json::to_vec(&json!({
            "schema": "rge-project-assets/0.1", "assets": {}, "packs": {"pack:fixture@0.1.0": {
                "path": "fixture", "from": "fixture", "bytes": raw.len(),
                "pack_sha256": format!("{:x}", Sha256::digest(&raw))
            }}
        }))?)?;
        let table = PackFingerprintTable::capture_with_models(temp.path(), "sample", &["pack:fixture".into()]);
        assert!(!table.entries.contains_key("fixture"));
        std::fs::create_dir_all(&pack)?;
        std::fs::write(pack.join("pack.json"), raw)?;
        let change = table.check_changes();
        assert!(change.changed.iter().any(|ch| ch.id == "fixture" && ch.kind == PackKind::InstalledPack));
        let refreshed = change.refreshed_table.context("installed pack fingerprint")?;
        assert_eq!(refreshed.entries["fixture"].lib_dir, Some(pack.join("assets")));
        Ok(())
    }

    #[test]
    fn s01_all_example_worlds_parse_and_self_diff_is_none() -> Result<()> {
        const SHAFT_GATE_WORLDS: [&str; 4] = [
            "showcase-v6-shaft-clouds.world.json",
            "showcase-v6-shafts-side-back-off.world.json",
            "showcase-v6-shafts-side-back.world.json",
            "showcase-v6-sun-shafts.world.json",
        ];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/worlds");
        let mut paths = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(".world.json")) {
                paths.push(path);
            }
        }
        paths.sort();
        for name in SHAFT_GATE_WORLDS {
            assert!(paths.contains(&dir.join(name)), "missing shaft gate world: {name}");
        }
        let mut extends = 0;
        for path in &paths {
            let world = agf_assets::world::load_world(path)
                .with_context(|| format!("fixture {}", path.display()))?;
            if path.file_name().and_then(|n| n.to_str()).is_some_and(|name| {
                SHAFT_GATE_WORLDS.contains(&name)
                    || matches!(name, "rivervale.world.json" | "castle-dragon.world.json")
            }) {
                let scattering = world.atmosphere.as_ref().and_then(|a| a.scattering.as_ref());
                assert!(
                    scattering
                        .and_then(|s| s.sun_shafts.as_ref())
                        .and_then(|s| s.debug_view)
                        .is_none(),
                    "shaft diagnostics must not be authored in gate world {}",
                    path.display()
                );
            }
            extends += usize::from(world.extends_chain.len() > 1);
            let plan = classify_world_diff(&world, &world);
            assert_eq!(plan.tier, RebuildTier::None, "{}: {plan:?}", path.display());
            assert!(plan.changed_fields.is_empty(), "{}: {plan:?}", path.display());
        }
        assert!(!paths.is_empty(), "world fixture discovery found nothing");
        assert!(extends > 0, "no example extends chain was exercised");
        println!("parsed {} example worlds, including {extends} with extends", paths.len());
        Ok(())
    }

    fn s01_world_field_base() -> Value {
        json!({
            "schema": "agf-world/0.1",
            "id": "world-field-contract",
            "terrain": {"size_m": 256, "resolution": 65, "seed": 17},
            "sky": {"preset": "day"},
            "clouds": {
                "enabled": false, "altitude_m": [800, 1600], "cloud_type": "cumulus",
                "lighting": {}
            },
            "cameras": [{
                "name": "main", "eye": [0, 20, 40], "target": [0, 18, 0], "fov_deg": 50,
                "frame_dressing": [{"id": "edge", "model": "test-edge", "frame_x": 0.2, "distance_m": 9}]
            }],
            "props": [{"id": "prop", "tree": "pine", "at_m": [4, 5]}]
        })
    }

    #[test]
    fn weather_sidecar_reload_is_atomic_at_the_same_path() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let world = dir.path().join("test.world.json");
        let sidecar = dir.path().join("weather.json");
        let mut input = s01_world_field_base();
        input["weather_families"] = json!("weather.json");
        std::fs::write(&world, serde_json::to_vec(&input)?)?;
        std::fs::write(&sidecar, r#"{"families":{"stone":{"lichen":0.4}}}"#)?;
        let mut hot = HotWorld::load_file(&world, None)?;
        let first = hot.bundle.weather_families.clone();

        std::fs::write(&sidecar, "{bad json")?;
        assert!(hot.reload_from_disk().is_err());
        assert_eq!(hot.bundle.weather_families, first);

        std::fs::write(&sidecar, r#"{"families":{"stone":{"lichen":0.6}}}"#)?;
        let report = hot.reload_from_disk()?;
        assert_eq!(report.tier, RebuildTier::TerrainCached);
        assert!(report.changed_fields.iter().any(|f| f == "weather_families"));
        assert_ne!(hot.bundle.weather_families, first);
        let cold = HotWorld::load_file(&world, None)?;
        assert_eq!(hot.bundle.weather_families, cold.bundle.weather_families);
        assert_eq!(hot.reload_from_disk()?.tier, RebuildTier::None);
        Ok(())
    }

    #[test]
    fn s01_world_fields_hot_and_cold_match() -> Result<()> {
        use RebuildTier::{TerrainCached, UniformOnly};
        let fixture: Value =
            serde_json::from_str(include_str!("../tests/fixtures/s01-world-fields.json"))?;
        let original = s01_world_field_base();
        let parse = |v: &Value| agf_assets::world::load_world_bytes(&serde_json::to_vec(v)?);
        let old = parse(&original)?;
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("test-weather.json"), r#"{"families":{"test":{"lichen":0.4}}}"#)?;
        let mut hot = HotWorld::from_desc(old.clone(), dir.path(), None)?;
        // Compare independently authored values, not a descriptor cloned out of the hot path.
        // Test reversibility as well as acceptance: even dormant values must survive hot edits.
        for (path, value, field, tier) in [
            (
                "atmosphere.scattering.sky_exposure_ev",
                json!(-1.5),
                "atmosphere",
                UniformOnly,
            ),
            (
                "cameras[0].frame_dressing[0].variant",
                json!(2),
                "cameras",
                TerrainCached,
            ),
            (
                "cameras[0].frame_dressing[0]",
                json!({
                    "id": "edge", "asset": "test-tree", "frame_x": 0.2, "distance_m": 9
                }),
                "cameras",
                TerrainCached,
            ),
            ("props[0].variant", json!(2), "props", TerrainCached),
            ("props[0].height_m", json!(3.5), "props", TerrainCached),
            ("props[0].tilt_deg", json!([12, -5]), "props", TerrainCached),
            (
                "props[0]",
                json!({"id": "prop", "asset": "test-tree", "at_m": [4, 5]}),
                "props",
                TerrainCached,
            ),
            (
                "props[0]",
                json!({"id": "prop", "model": "test-stone", "at_m": [4, 5]}),
                "props",
                TerrainCached,
            ),
            (
                "grounding.embedded",
                json!(["test-ledge"]),
                "grounding",
                TerrainCached,
            ),
            (
                "model_libraries",
                fixture["model_libraries"].clone(),
                "model_libraries",
                TerrainCached,
            ),
            (
                "prop_lines",
                fixture["prop_lines"].clone(),
                "prop_lines",
                TerrainCached,
            ),
            ("ground", fixture["ground"].clone(), "ground", TerrainCached),
            (
                "weather_families",
                fixture["weather_families"].clone(),
                "weather_families",
                TerrainCached,
            ),
            (
                "render.look",
                fixture["render"]["look"].clone(),
                "render",
                UniformOnly,
            ),
            (
                "render.shadows",
                fixture["render"]["shadows"].clone(),
                "render",
                TerrainCached,
            ),
            (
                "render.shadows",
                json!({
                    "enabled": true,
                    "sun_angular_diameter_deg": 0.6,
                    "contact_shadows": true,
                    "resolution": 2048,
                    "max_distance_m": 120,
                    "pcss": false
                }),
                "render",
                TerrainCached,
            ),
            (
                "render.shadows",
                json!({
                    "enabled": true,
                    "sun_angular_diameter_deg": 0.6,
                    "contact_shadows": true
                }),
                "render",
                UniformOnly,
            ),
            ("render.shadows.resolution", json!(2048), "render", TerrainCached),
            ("render.shadows.max_distance_m", json!(120), "render", TerrainCached),
            ("render.shadows.pcss", json!(false), "render", TerrainCached),
            (
                "clouds.cloud_type",
                json!("cumulonimbus"),
                "clouds",
                UniformOnly,
            ),
            ("clouds.cloud_type", json!(1.75), "clouds", UniformOnly),
            ("clouds.curl_strength", json!(0.8), "clouds", UniformOnly),
            (
                "clouds.lighting.sun_scale",
                json!(1.25),
                "clouds",
                UniformOnly,
            ),
            (
                "season_fx",
                json!({
                    "season": "winter",
                    "cycle_length_s": 120.0,
                    "snow_cover": 0.85,
                    "particles": true
                }),
                "season_fx",
                UniformOnly,
            ),
            (
                "season_fx",
                json!({
                    "phase": 2.25,
                    "autumn_foliage": 0.9,
                    "ice_cover": 0.25,
                    "particles": false
                }),
                "season_fx",
                UniformOnly,
            ),
        ] {
            let mut candidate = original.clone();
            apply_json_path(&mut candidate, path, value)?;
            let new = parse(&candidate).with_context(|| format!("cold decode for {path}"))?;
            assert_ne!(old, new, "{path}: authored edit lost");
            let mut serialized = serde_json::to_value(&new)?;
            strip_null_object_fields(&mut serialized);
            assert_eq!(new, parse(&serialized)?, "{path}: round trip");

            for (phase, json, expected) in [
                ("apply", candidate, new),
                ("revert", original.clone(), old.clone()),
            ] {
                let report = hot
                    .apply_world_json(json)
                    .with_context(|| format!("hot edit {path}"))?;
                assert_eq!(report.tier, tier, "{path}: {report:?}");
                assert_eq!(report.changed_fields, [field], "{path}");
                let cold = world_builder::build_world_in(expected, None, dir.path())?;
                assert_eq!(hot.bundle.desc, cold.desc, "{path}: descriptor");
                assert_eq!(hot.bundle.weather_families, cold.weather_families, "{path}: loaded weather data");
                let hot_digest = world_digest(&hot.bundle.world);
                let cold_digest = world_digest(&cold.world);
                assert_eq!(
                    hot_digest["all"], cold_digest["all"],
                    "{path} ({phase}): scene\nhot:  {hot_digest}\ncold: {cold_digest}"
                );
                assert_eq!(hot.bundle.world.look, cold.world.look, "{path}: world look");
                assert_eq!(
                    hot.bundle.world.clouds, cold.world.clouds,
                    "{path}: cloud layer"
                );
                assert_eq!(
                    hot.bundle.world.season, cold.world.season,
                    "{path}: season state"
                );
                assert_eq!(
                    hot.bundle.world.season_particles, cold.world.season_particles,
                    "{path}: season particles flag"
                );
                assert_eq!(
                    hot.bundle.world.particles.is_some(),
                    cold.world.particles.is_some(),
                    "{path}: active particle system presence"
                );
                assert_eq!(
                    classify_world_diff(&hot.bundle.desc, &cold.desc).tier,
                    RebuildTier::None
                );
            }
        }
        Ok(())
    }

    #[test]
    fn actor_look_at_resident_round_trip_matches_cold() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path();
        let models =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/archive-room/models");
        // Actor motion loads a self-contained GLB. Embed the archive Knight's sidecar
        // into the temporary copy, preserving the mesh, skin, and animation accessors.
        let mut knight =
            agf_assets::skinned_glb::Glb::parse(&std::fs::read(models.join("Knight.glb"))?)?;
        let images = knight.json["images"]
            .as_array()
            .context("Knight fixture images")?;
        anyhow::ensure!(
            images.len() == 1 && images[0]["uri"] == "knight_texture.png",
            "Knight fixture must have the expected single PNG sidecar"
        );
        let png = std::fs::read(models.join("knight_texture.png"))?;
        knight.bin.resize(knight.bin.len().next_multiple_of(4), 0);
        let views = knight.json["bufferViews"]
            .as_array_mut()
            .context("Knight fixture buffer views")?;
        let image_view = views.len();
        views.push(json!({"buffer": 0, "byteOffset": knight.bin.len(), "byteLength": png.len()}));
        knight.bin.extend_from_slice(&png);
        knight.json["buffers"][0]["byteLength"] = json!(knight.bin.len());
        knight.json["images"][0] = json!({"bufferView": image_view, "mimeType": "image/png"});
        std::fs::write(base.join("Knight.glb"), knight.to_bytes()?)?;
        std::fs::write(
            base.join("knight-map.json"),
            serde_json::to_vec(&json!({
                "schema": "agf-skeleton-map/0.1", "kind": "humanoid",
                "forward": [0, 0, 1], "up": [0, 1, 0],
                "pelvis": "hips", "spine": ["spine", "chest"], "head": "head"
            }))?,
        )?;
        let a = json!({
            "schema": "agf-world/0.1", "id": "resident-look-at",
            "terrain": {"size_m": 64, "resolution": 65, "seed": 1},
            "actors": [
                {"id":"hero", "model":"Knight.glb", "position":[0,0,0], "clip":"Idle",
                 "motion":{"skeleton_map":"knight-map.json"},
                 "look_at":{"target":"target","smooth_s":0.35}},
                {"id":"target", "model":"Knight.glb", "position":[5,2,10],
                 "path":{"keys":[{"t":0,"position":[5,2,10]}, {"t":4,"position":[-6,2,10]}]}}
            ]
        });
        let mut b = a.clone();
        b["actors"][0]["look_at"]["weight"] = json!(0.5);
        let path = base.join("resident-look-at.world.json");
        let write = |world: &Value| -> Result<()> {
            std::fs::write(&path, serde_json::to_vec(world)?)?;
            Ok(())
        };
        write(&a)?;
        let mut hot = HotWorld::load_file(&path, None)?;

        fn actor<'a>(
            bundle: &'a WorldBundle,
            id: &str,
        ) -> Result<&'a crate::actors::ActorInstance> {
            bundle
                .world
                .actors
                .iter()
                .find(|a| a.id == id)
                .with_context(|| format!("fixture actor {id} not loaded: {:?}", bundle.diagnostics))
        }
        fn state(bundle: &WorldBundle) -> Result<&Arc<agf_core::look_at::LookAt>> {
            actor(bundle, "hero")?
                .motion()
                .and_then(|m| m.look_at.as_ref())
                .with_context(|| {
                    format!(
                        "fixture hero has no live look-at solver: {:?}",
                        bundle.diagnostics
                    )
                })
        }
        fn sample(bundle: &WorldBundle, t: f32) -> Result<([u32; 2], Vec<[u32; 16]>)> {
            actor(bundle, "target")?;
            let actor = actor(bundle, "hero")?;
            let placement = &bundle.world.scene.shapes[actor.shape_index].placement;
            let rig = placement
                .mesh
                .as_ref()
                .and_then(|mesh| mesh.rig.as_ref())
                .context("fixture hero has no skinned mesh")?;
            let angles = state(bundle)?.resolved_angles(t).map(f32::to_bits);
            let palette = rig
                .palette(placement.playback, t)
                .into_iter()
                .map(|joint| joint.to_cols_array().map(f32::to_bits))
                .collect();
            Ok((angles, palette))
        }

        let t = 1.375;
        let cold_a = HotWorld::load_file(&path, None)?;
        let a_sample = sample(&cold_a.bundle, t)?;
        assert_ne!(a_sample.0, [0; 2], "fixture must apply look-at");
        assert_eq!(sample(&hot.bundle, t)?, a_sample);
        sample(&hot.bundle, 4.0)?;

        let mut previous = Arc::downgrade(state(&hot.bundle)?);
        for (candidate, expected_a) in [(b, false), (a, true)] {
            write(&candidate)?;
            let report = hot.reload_from_disk()?;
            assert_eq!(report.tier, RebuildTier::TerrainCached);
            assert_eq!(report.changed_fields, ["actors[].look_at"]);
            assert!(
                previous.upgrade().is_none(),
                "old solver retained after reload"
            );
            let cold = HotWorld::load_file(&path, None)?;
            assert_eq!(
                world_digest(&hot.bundle.world)["all"],
                world_digest(&cold.bundle.world)["all"]
            );
            let actual = sample(&hot.bundle, t)?;
            assert_eq!(actual, sample(&cold.bundle, t)?);
            if expected_a {
                assert_eq!(actual, a_sample);
            } else {
                assert_eq!(
                    actual.0,
                    a_sample
                        .0
                        .map(|bits| (f32::from_bits(bits) * 0.5).to_bits())
                );
                assert_ne!(
                    actual.1, a_sample.1,
                    "edited weight must affect the palette"
                );
            }
            // Leave the resident cache warmed well past the next query.
            sample(&hot.bundle, 4.0)?;
            previous = Arc::downgrade(state(&hot.bundle)?);
        }
        Ok(())
    }

    #[test]
    fn s01_world_fields_reject_invalid_edits_and_keep_the_legacy_contract() -> Result<()> {
        let base = s01_world_field_base();
        let parse = |v: &Value| agf_assets::world::load_world_bytes(&serde_json::to_vec(v)?);
        let mut legacy = base.clone();
        legacy["props"] = json!([{"id": "prop", "model": "stone", "at_m": [4, 5]}]);
        let old = parse(&legacy)?;
        let serialized = serde_json::to_value(&old)?;
        assert_eq!(old.props[0].model.as_deref(), Some("stone"));
        assert!(serialized["props"][0].get("tilt_deg").is_none());
        assert!(serialized.get("model_libraries").is_none());
        assert!(old.ground.is_none());

        for (path, value) in [
            ("atmosphere.scattering.sky_exposure_ev", json!(-6.1)),
            ("atmosphere.scattering.sky_exposur_ev", json!(0)),
            ("cameras[0].frame_dressing[0].asset", json!("mixed-source")),
            ("cameras[0].frame_dressing[0].variant", json!(-1)),
            ("props[0].model", json!("mixed-source")),
            ("props[0].tilt_deg", json!([90, 0])),
            ("ground.maps", json!({"biome": "missing-road.png"})),
            ("ground.layers.road", json!({"library": "missing-set"})),
            ("ground.grass.height_m", json!([0.8, 0.2])),
            (
                "prop_lines",
                json!([{"id": "bad", "models": [], "points_m": [[0, 0], [1, 1]], "spacing_m": 1}]),
            ),
            ("render.look.power", json!([1, 0, 1])),
            ("render.shadows.resolution", json!(512)),
            ("clouds.cloud_type", json!(2.1)),
            ("clouds.curl_strength", json!(2.1)),
            ("clouds.lighting.sun_scale", json!(16.1)),
        ] {
            let mut invalid = base.clone();
            apply_json_path(&mut invalid, path, value)?;
            assert!(parse(&invalid).is_err(), "accepted invalid {path}");
        }
        Ok(())
    }

    #[test]
    fn wind_rotors_and_flags_require_structural_reload() {
        let old = sample_world();
        for (field, value) in [
            ("wind", json!({"speed_m_s": 5, "rotors": [{"node": "mill", "rpm_per_m_s": 1.65}]})),
            ("flags", json!([{"id": "pennant", "at_m": [0, 0, 0], "motion": "cloth"}])),
        ] {
            let mut edit = serde_json::to_value(&old).unwrap();
            edit[field] = value;
            let new: WorldDesc = serde_json::from_value(edit).unwrap();
            let plan = classify_world_diff(&old, &new);
            assert_eq!(plan.tier, RebuildTier::TerrainCached);
            assert_eq!(plan.changed_fields, [field]);
        }
    }

    fn sample_world_json() -> Value {
        json!({
            "schema": "agf-world/0.1",
            "id": "hot-test",
            "terrain": {
                "size_m": 256,
                "resolution": 65,
                "seed": 17,
                "base_height_m": 15,
                "noise": [{"kind": "fbm", "frequency_per_km": 4, "amplitude_m": 12, "octaves": 3}],
                "water_level_m": 5
            },
            "layers": [
                {"id": "rock", "role": "terrain:rock", "rules": {"slope_deg": [35, 90]}},
                {"id": "snow", "role": "terrain:snow", "rules": {"height_m": [200, 1000], "blend_m": 40}}
            ],
            "scatter": [
                {
                    "id": "west-pines",
                    "source": {"generator": "tree", "params": {"species": "pine"}},
                    "density_per_ha": 25,
                    "region_m": [-100, -100, -10, 100],
                    "constraints": {"min_distance_m": 5}
                },
                {
                    "id": "east-pines",
                    "source": {"generator": "tree", "params": {"species": "pine"}},
                    "density_per_ha": 25,
                    "region_m": [10, -100, 100, 100],
                    "constraints": {"min_distance_m": 5}
                }
            ],
            "sky": {"preset": "day", "sun_elevation_deg": 35},
            "water": {"reflection_strength": 0.75},
            "cameras": [
                {"name": "main", "eye": [0, null, 40], "target": [0, 18, 0], "fov_deg": 50}
            ]
        })
    }

    fn sample_world() -> WorldDesc {
        agf_assets::world::load_world_bytes(&serde_json::to_vec(&sample_world_json()).unwrap())
            .unwrap()
    }

    fn assert_edit_tier(base: &Value, path: &str, value: Value, tier: RebuildTier) -> Result<()> {
        let mut candidate = base.clone();
        apply_json_path(&mut candidate, path, value)?;
        let parse = |v: &Value| agf_assets::world::load_world_bytes(&serde_json::to_vec(v)?);
        let old = parse(base).with_context(|| format!("fixture for {path}"))?;
        let new = parse(&candidate).with_context(|| format!("mutation for {path}"))?;
        assert_ne!(old, new, "{path} must change the parsed DTO");
        let plan = classify_world_diff(&old, &new);
        assert_eq!(plan.tier, tier, "{path}: {plan:?}");
        Ok(())
    }

    #[test]
    fn c1_world_diff_gate() -> Result<()> {
        // Start with authored JSON rather than reserializing defaults not present in the schema.
        let base = json!({
            "schema": "agf-world/0.1",
            "id": "c1-classification",
            "terrain": {"size_m": 256, "resolution": 65, "seed": 17},
            "render": {"massing": {"enabled": true}},
            "trees": {},
            "props": [{"id": "tower", "model": "tower", "at_m": [0, 0],
                "hulls": [{"role": "wall", "box": {"min": [0, 0, 0], "max": [1, 1, 1]},
                           "cylinder": {"center_xz": [0, 0], "radius": 1, "y": [0, 1]},
                           "cone": {"center_xz": [0, 0], "radius": 1, "y": [0, 1]}}]}],
            "compounds": [{"id": "keep", "plan": "keep.json",
                "road_surface": {"role": "road", "fence": {"role": "fence", "side_m": 2, "length_m": 8}},
                "cliff_dressing": {"models": ["rock"], "slope": {"slope_deg": [30, 60], "height_m": [1, 3]}}}],
            "cameras": [{"name": "main", "eye": [0, null, 40], "target": [0, 18, 0], "fov_deg": 50,
                "corridor": {"width_m": 3},
                "frame_dressing": [{"id": "pine", "tree": "pine", "frame_x": 0.2, "distance_m": 9}],
                "composition": {"elements": [{"name": "tower", "ids": ["tower"], "box": [0, 0, 1, 1]}]}}]
        });
        let full = RebuildTier::TerrainCached;
        for (path, value) in [
            ("render.massing", json!({"enabled": false, "grey": 0.3})),
            ("render.massing.enabled", json!(false)),
            ("render.massing.grey", json!(0.3)),
            ("render.massing.roughness", json!(0.6)),
            ("trees.season", json!("autumn")),
            (
                "trees.season_variants",
                json!({"pine": {"autumn": "pine-gold"}}),
            ),
            ("props[0].y_m", json!(21)),
            ("props[0].hulls", json!([])),
            ("props[0].hulls[0].role", json!("roof")),
            (
                "props[0].hulls[0].box",
                json!({"min": [0,0,0], "max": [2,2,2]}),
            ),
            ("props[0].hulls[0].box.min", json!([-1, 0, 0])),
            ("props[0].hulls[0].box.max", json!([2, 1, 1])),
            ("compounds[0].skip_parts", json!(["road_fence"])),
            (
                "compounds[0].road_surface.fence",
                json!({"role": "other", "side_m": -2, "length_m": 9}),
            ),
            ("compounds[0].road_surface.fence.role", json!("rail")),
            ("compounds[0].road_surface.fence.side_m", json!(-2)),
            ("compounds[0].road_surface.fence.length_m", json!(10)),
            (
                "compounds[0].cliff_dressing.slope",
                json!({"slope_deg": [20, 60], "height_m": [1, 2]}),
            ),
            (
                "compounds[0].cliff_dressing.slope.slope_deg",
                json!([25, 60]),
            ),
            (
                "compounds[0].cliff_dressing.slope.region_m",
                json!([-20, -15, 20, 15]),
            ),
            ("compounds[0].cliff_dressing.slope.spacing_m", json!(9)),
            ("compounds[0].cliff_dressing.slope.height_m", json!([2, 4])),
            (
                "compounds[0].cliff_dressing.slope.face_toward_m",
                json!([4, 8]),
            ),
            ("compounds[0].cliff_dressing.slope.min_facing", json!(0.5)),
            ("compounds[0].cliff_dressing.slope.proud_m", json!(0.5)),
            ("compounds[0].cliff_dressing.slope.sink_m", json!(0.5)),
            ("compounds[0].cliff_dressing.slope.ward_margin_m", json!(5)),
            ("compounds[0].cliff_dressing.slope.road_clear_m", json!(5)),
            (
                "compounds[0].cliff_dressing.slope.yaw_jitter_deg",
                json!(15),
            ),
            ("compounds[0].cliff_dressing.slope.min_ground_m", json!(4)),
            ("cameras[0].corridor", json!({"width_m": 4})),
            ("cameras[0].corridor.width_m", json!(4)),
            ("cameras[0].corridor.to_m", json!([8, 4])),
            ("cameras[0].corridor.also_to_m", json!([[8, 4]])),
            ("cameras[0].frame_dressing", json!([])),
            ("cameras[0].frame_dressing[0].id", json!("edge-pine")),
            ("cameras[0].frame_dressing[0].tree", json!("birch")),
            ("cameras[0].frame_dressing[0].frame_x", json!(0.4)),
            ("cameras[0].frame_dressing[0].distance_m", json!(12)),
            ("cameras[0].frame_dressing[0].height_m", json!(6)),
            ("cameras[0].frame_dressing[0].scale", json!(2)),
            ("cameras[0].frame_dressing[0].yaw_deg", json!(20)),
            ("cameras[0].frame_dressing[0].sink_m", json!(0.3)),
            ("cameras[0].frame_dressing[0].aspect", json!(1.4)),
            ("cameras[0].eye", json!([8, null, 40])),
            ("cameras[0].target", json!([5, 18, 0])),
            ("cameras[0].fov_deg", json!(60)),
            ("cameras[0].focal_length_mm", json!(45)),
            ("cameras[0].composition.value_separation_min", json!(0.3)),
            ("cameras[0].composition.elements", json!([])),
            ("cameras[0].composition.elements[0].name", json!("keep")),
            ("cameras[0].composition.elements[0].ids", json!(["keep"])),
            (
                "cameras[0].composition.elements[0].box",
                json!([0.2, 0.2, 0.8, 0.8]),
            ),
        ] {
            assert_edit_tier(&base, path, value, full)?;
        }
        let mut mesh_fixture = base.clone();
        mesh_fixture["cameras"][0]["frame_dressing"][0] =
            json!({"id": "rock", "model": "rock", "frame_x": 0.2, "distance_m": 9});
        assert_edit_tier(
            &mesh_fixture,
            "cameras[0].frame_dressing[0].model",
            json!("boulder"),
            full,
        )?;
        for shape in ["cylinder", "cone"] {
            for (leaf, value) in [
                ("", json!({"center_xz": [1, 0], "radius": 2, "y": [0, 1]})),
                (".center_xz", json!([1, 0])),
                (".radius", json!(2)),
                (".y", json!([0, 2])),
            ] {
                assert_edit_tier(
                    &base,
                    &format!("props[0].hulls[0].{shape}{leaf}"),
                    value,
                    full,
                )?;
            }
        }

        let relief = json!({
            "id": "crag", "center_m": [0, 0], "radii_m": [20, 10], "lift_m": 5,
            "crag": {"ridge_deg": 15},
            "plateau": {"polygon_m": [[0, 0], [5, 0], [0, 5]], "level_m": 6, "shoulder_m": 3},
            "ramp": {"path_m": [[0, 0, 5], [0, 10, 8]], "half_width_m": 2, "shoulder_m": 4}
        });
        let mut relief_fixture = base.clone();
        relief_fixture["relief"] = json!([relief]);
        relief_fixture["patches"] = json!([{
            "id": "patch", "source": "builtin:rivervale", "rect_m": [-32, -32, 32, 32],
            "blend_m": [0, 5], "relief": [relief]
        }]);
        for prefix in ["relief[0]", "patches[0].relief[0]"] {
            for (leaf, value) in [
                (
                    "plateau",
                    json!({"polygon_m": [[0, 0], [5, 0], [0, 5]], "level_m": 8, "shoulder_m": 3}),
                ),
                ("plateau.polygon_m", json!([[0, 0], [6, 0], [0, 6]])),
                ("plateau.level_m", json!(8)),
                ("plateau.shoulder_m", json!(5)),
                ("plateau.mode", json!("cut")),
                ("plateau.slope_m_per_m", json!([0.1, 0.0])),
                ("plateau.roughness_m", json!(0.4)),
                ("plateau.seed", json!(33)),
                ("crag.flank_cliff_band_m", json!(5)),
                ("crag.front_cliff_band_m", json!(6)),
                ("crag.plan_irregularity", json!(0.2)),
                ("crag.crag_roughness_m", json!(0.5)),
                ("crag.ridge_tilt", json!(0.1)),
                (
                    "ramp",
                    json!({"path_m": [[0, 0, 5], [0, 10, 8]], "half_width_m": 3, "shoulder_m": 4}),
                ),
                ("ramp.path_m", json!([[0, 0, 6], [0, 10, 8]])),
                ("ramp.half_width_m", json!(3)),
                ("ramp.shoulder_m", json!(6)),
                ("ramp.shoulder_left_m", json!(3)),
                ("ramp.shoulder_right_m", json!(3)),
                ("ramp.mode", json!("fill")),
            ] {
                assert_edit_tier(&relief_fixture, &format!("{prefix}.{leaf}"), value, full)?;
            }
        }
        let mut coupled = base.clone();
        coupled["sky"] = json!({"preset": "day", "light_rig": {"camera": "main"}});
        assert_edit_tier(
            &coupled,
            "cameras[0].focus_distance_m",
            json!(20),
            RebuildTier::CameraOnly,
        )?;
        assert_edit_tier(
            &coupled,
            "cameras[0].rig",
            json!({"kind": "orbit", "actor": "subject"}),
            RebuildTier::CameraOnly,
        )?;
        assert_edit_tier(
            &coupled,
            "render.auto_exposure",
            json!({"enabled": true}),
            RebuildTier::UniformOnly,
        )?;
        assert_edit_tier(
            &coupled,
            "render.temporal",
            json!({"backend": "wgsl", "render_scale": 0.75}),
            RebuildTier::UniformOnly,
        )?;
        // Explicit classification for atmosphere.valley_fog and atmosphere.scattering.sun_shafts:
        // structural controls -> TerrainCached, pure numeric medium params -> UniformOnly (all != None).
        let mut atm_fixture = base.clone();
        atm_fixture["atmosphere"] = json!({
            "valley_fog": {
                "enabled": true,
                "base_height_m": 10.0,
                "scale_height_m": 40.0,
                "extinction_per_m": 0.002,
                "start_m": 50.0,
                "anisotropy": 0.4
            },
            "scattering": {
                "sun_shafts": {
                    "enabled": true,
                    "method": "world_space",
                    "steps": 40,
                    "resolution": "half",
                    "debug_view": "none",
                    "extinction_per_m": 0.0015,
                    "base_height_m": 0.0,
                    "scale_height_m": 45.0,
                    "max_distance_m": 140.0,
                    "anisotropy": 0.45,
                    "albedo": 0.9,
                    "absorption": 0.1,
                    "scattering": 0.3,
                    "density_factor": 0.01,
                    "fog_color": [1.0, 0.96, 0.9],
                    "light_tint": [1.0, 0.92, 0.78],
                    "light_intensity": 1.0,
                    "ambient_color": [1.0, 1.0, 1.0],
                    "ambient_intensity": 0.0,
                    "jitter": 1.0,
                    "shadow_depth_bias": 0.0,
                    "near_focus": 0.5,
                    "volume_min": [-40.0, 0.0, -90.0],
                    "volume_max": [40.0, 45.0, 10.0]
                }
            }
        });
        for (path, value) in [
            ("atmosphere.valley_fog.enabled", json!(false)),
            ("atmosphere.scattering.sun_shafts.enabled", json!(false)),
            ("atmosphere.scattering.sun_shafts.method", json!("screen_space")),
            ("atmosphere.scattering.sun_shafts.steps", json!(64)),
            ("atmosphere.scattering.sun_shafts.resolution", json!("full")),
            ("atmosphere.scattering.sun_shafts.debug_view", json!("visibility")),
        ] {
            assert_edit_tier(&atm_fixture, path, value, full)?;
        }
        for (path, value) in [
            ("atmosphere.valley_fog.base_height_m", json!(18.0)),
            ("atmosphere.valley_fog.scale_height_m", json!(60.0)),
            ("atmosphere.valley_fog.extinction_per_m", json!(0.004)),
            ("atmosphere.valley_fog.start_m", json!(90.0)),
            ("atmosphere.valley_fog.anisotropy", json!(0.6)),
            ("atmosphere.scattering.sun_shafts.extinction_per_m", json!(0.003)),
            ("atmosphere.scattering.sun_shafts.base_height_m", json!(12.0)),
            ("atmosphere.scattering.sun_shafts.scale_height_m", json!(90.0)),
            ("atmosphere.scattering.sun_shafts.max_distance_m", json!(600.0)),
            ("atmosphere.scattering.sun_shafts.anisotropy", json!(0.75)),
            ("atmosphere.scattering.sun_shafts.albedo", json!(0.75)),
            ("atmosphere.scattering.sun_shafts.absorption", json!(0.2)),
            ("atmosphere.scattering.sun_shafts.scattering", json!(0.4)),
            ("atmosphere.scattering.sun_shafts.density_factor", json!(0.02)),
            ("atmosphere.scattering.sun_shafts.fog_color", json!([0.9, 0.9, 1.0])),
            ("atmosphere.scattering.sun_shafts.light_tint", json!([1.0, 0.85, 0.6])),
            ("atmosphere.scattering.sun_shafts.light_intensity", json!(2.0)),
            ("atmosphere.scattering.sun_shafts.ambient_color", json!([0.8, 0.9, 1.0])),
            ("atmosphere.scattering.sun_shafts.ambient_intensity", json!(0.2)),
            ("atmosphere.scattering.sun_shafts.jitter", json!(0.5)),
            ("atmosphere.scattering.sun_shafts.shadow_depth_bias", json!(0.15)),
            ("atmosphere.scattering.sun_shafts.near_focus", json!(0.25)),
            ("atmosphere.scattering.sun_shafts.volume_min", json!([-50.0, 0.0, -90.0])),
            ("atmosphere.scattering.sun_shafts.volume_max", json!([50.0, 55.0, 10.0])),
        ] {
            assert_edit_tier(&atm_fixture, path, value, RebuildTier::UniformOnly)?;
        }
        assert_edit_tier(
            &coupled,
            "render.shadows",
            json!({"enabled": true, "sun_angular_diameter_deg": 0.533, "contact_shadows": true}),
            RebuildTier::UniformOnly,
        )?;
        let mut invalid = base;
        invalid["not_a_world_field"] = json!(1);
        assert!(agf_assets::world::load_world_bytes(&serde_json::to_vec(&invalid)?).is_err());
        Ok(())
    }

    #[test]
    fn s07_render_look_uniform_hot_matches_cold_and_restores_legacy() -> Result<()> {
        use agf_render::{AgxLook, tone};

        let mut hot = HotWorld::from_desc(sample_world(), ".", None)?;
        let baseline = hot.bundle.world.post_fx;
        assert!(baseline.agx && baseline.look.is_none());
        let geom = world_digest(&hot.bundle.world)["all"].clone();
        let sample = [0.18, 0.42, 0.1];
        let mut actual = AgxLook::BASE;
        let mut check = |path: &str, value: Value, expected: Option<AgxLook>| -> Result<()> {
            let report = hot.set_path(path, value)?;
            assert_eq!(report.tier, RebuildTier::UniformOnly, "{path}");
            let cold = world_builder::build_world(hot.bundle.desc.clone(), None)?;
            let fx = hot.bundle.world.post_fx;
            assert_eq!(fx.look, expected, "{path}");
            assert_eq!(fx, cold.world.post_fx, "{path}");
            assert_eq!(world_digest(&hot.bundle.world)["all"], geom, "{path}");
            assert_eq!(
                tone::display(sample, &fx, None).map(f32::to_bits),
                tone::display(sample, &cold.world.post_fx, None).map(f32::to_bits)
            );
            if expected.is_some() {
                assert_ne!(tone::display(sample, &fx, None), tone::display(sample, &baseline, None));
            } else {
                assert_eq!(fx, baseline);
            }
            Ok(())
        };
        check("render.look", json!({"preset": "base"}), None)?;
        check("render.look.enabled", json!(true), Some(actual))?;
        actual = AgxLook::GOLDEN;
        check("render.look.preset", json!("golden"), Some(actual))?;
        actual.slope = [0.9, 0.8, 0.7];
        check("render.look.slope", json!(actual.slope), Some(actual))?;
        actual.offset = [0.01, 0.02, 0.03];
        check("render.look.offset", json!(actual.offset), Some(actual))?;
        actual.power = [1.1, 1.2, 1.3];
        check("render.look.power", json!(actual.power), Some(actual))?;
        actual.saturation = 0.85;
        check("render.look.saturation", json!(actual.saturation), Some(actual))?;
        check("render.look.enabled", json!(false), None)?;
        assert_eq!(hot.apply_merge_patch(json!({"render": {"look": null}}))?.tier, RebuildTier::UniformOnly);
        assert_eq!(hot.bundle.world.post_fx, baseline);
        Ok(())
    }

    #[test]
    fn c1_massing_rebuild_matches_cold_builder() -> Result<()> {
        let mut hot = HotWorld::from_desc(sample_world(), ".", None)?;
        let report = hot.set_path("render.massing", json!({"enabled": true, "grey": 0.33}))?;
        assert_eq!(report.tier, RebuildTier::TerrainCached);
        assert_eq!(hot.bundle.stats["mode"], "massing");
        let cold = world_builder::build_world(hot.bundle.desc.clone(), None)?;
        assert_eq!(
            world_digest(&hot.bundle.world)["all"],
            world_digest(&cold.world)["all"]
        );
        assert_eq!(hot.bundle.world.look, cold.world.look);
        let report = hot.set_path("sky.sun_elevation_deg", json!(20.0))?;
        assert_eq!(report.tier, RebuildTier::UniformOnly);
        let cold = world_builder::build_world(hot.bundle.desc.clone(), None)?;
        assert_eq!(hot.bundle.world.look, cold.world.look);
        let no_change = hot.set_path("render.massing.grey", json!(0.33))?;
        assert_eq!(no_change.tier, RebuildTier::None);
        Ok(())
    }

    #[test]
    fn c1_camera_corridor_rebuilds_before_reusing_pose_path() -> Result<()> {
        let mut hot = HotWorld::from_desc(sample_world(), ".", None)?;
        assert_eq!(
            hot.set_path("cameras.main.corridor", json!({"width_m": 3}))?
                .tier,
            RebuildTier::TerrainCached
        );
        assert!(!hot.bundle.world.anchors.obstacles.is_empty());
        let old_outdoor = Arc::clone(&hot.bundle.world.outdoor);
        let old_scene = Arc::clone(&hot.bundle.world.scene.shapes);
        assert_eq!(
            hot.set_path("cameras.main.fov_deg", json!(42))?.tier,
            RebuildTier::CameraOnly
        );
        assert!((hot.cameras[0].fov_y_rad - 42.0f32.to_radians()).abs() < 1e-5);
        assert!(Arc::ptr_eq(&old_outdoor, &hot.bundle.world.outdoor));
        assert!(Arc::ptr_eq(&old_scene, &hot.bundle.world.scene.shapes));
        assert_eq!(
            hot.set_path("cameras.main.target", json!([10, 18, 0]))?
                .tier,
            RebuildTier::TerrainCached
        );
        Ok(())
    }

    #[test]
    fn smaa_world_edit_is_uniform_only() -> Result<()> {
        let mut hot = HotWorld::from_desc(sample_world(), ".", None)?;
        let report = hot.apply_merge_patch(json!({"render": {"smaa": "high"}}))?;
        assert_eq!(report.tier, RebuildTier::UniformOnly);
        let preset = |hot: &HotWorld| {
            crate::shot_look::smaa_preset(
                hot.bundle.desc.render.as_ref().and_then(|r| r.smaa.as_deref()),
            )
        };
        assert_eq!(preset(&hot)?, agf_render::SmaaPreset::High);
        assert!(hot.apply_merge_patch(json!({"render": {"smaa": "invalid"}})).is_err());
        assert_eq!(preset(&hot)?, agf_render::SmaaPreset::High);
        let report = hot.apply_merge_patch(json!({"render": {"smaa": null}}))?;
        assert_eq!(report.tier, RebuildTier::UniformOnly);
        assert_eq!(preset(&hot)?, agf_render::SmaaPreset::Off);
        Ok(())
    }

    #[test]
    fn upscale_world_edit_is_uniform_only() -> Result<()> {
        let mut hot = HotWorld::from_desc(sample_world(), ".", None)?;
        let cfg = |hot: &HotWorld| {
            crate::shot_look::upscale_config(
                hot.bundle.desc.render.as_ref().and_then(|r| r.upscale.as_ref()),
            )
        };
        assert_eq!(cfg(&hot)?.mode, agf_render::UpscaleMode::Off);
        let report = hot.apply_merge_patch(json!({
            "render": {
                "upscale": {
                    "mode": "fsr1",
                    "quality": "balanced",
                    "sharpness": 0.65,
                    "fallback": "strict"
                }
            }
        }))?;
        assert_eq!(report.tier, RebuildTier::UniformOnly);
        let enabled = cfg(&hot)?;
        assert_eq!(enabled.mode, agf_render::UpscaleMode::Fsr1);
        assert_eq!(enabled.quality, agf_render::UpscaleQuality::Balanced);
        assert!((enabled.sharpness - 0.65).abs() < 1e-6);
        assert_eq!(enabled.fallback, agf_render::UpscaleFallback::Strict);

        // Switching to temporal FSR 2 / TAAU with explicit fsr2 fallback stays UniformOnly.
        let report_fsr2 = hot.apply_merge_patch(json!({
            "render": {
                "upscale": {
                    "mode": "fsr2",
                    "quality": "quality",
                    "sharpness": 0.4,
                    "fallback": "fsr2"
                }
            }
        }))?;
        assert_eq!(report_fsr2.tier, RebuildTier::UniformOnly);
        let enabled_fsr2 = cfg(&hot)?;
        assert_eq!(enabled_fsr2.mode, agf_render::UpscaleMode::Fsr2);
        assert_eq!(enabled_fsr2.quality, agf_render::UpscaleQuality::Quality);
        assert_eq!(enabled_fsr2.fallback, agf_render::UpscaleFallback::Fsr2);

        // Invalid upscale mode is rejected and leaves previous valid state intact.
        assert!(
            hot.apply_merge_patch(json!({"render": {"upscale": {"mode": "invalid"}}}))
                .is_err()
        );
        assert_eq!(cfg(&hot)?.mode, agf_render::UpscaleMode::Fsr2);

        // Removing render.upscale returns cleanly to default Off via UniformOnly.
        let report = hot.apply_merge_patch(json!({"render": {"upscale": null}}))?;
        assert_eq!(report.tier, RebuildTier::UniformOnly);
        assert_eq!(cfg(&hot)?.mode, agf_render::UpscaleMode::Off);
        Ok(())
    }

    #[test]
    fn tiered_hot_edits_classify_and_match_cold_build() -> Result<()> {
        let base = sample_world();
        let mut hot = HotWorld::from_desc(base, ".", None)?;

        // 1. Camera edit -> CameraOnly
        let cam_rep = hot.set_path("cameras.main.fov_deg", json!(38.0))?;
        assert_eq!(cam_rep.tier, RebuildTier::CameraOnly);
        assert!((hot.cameras[0].fov_y_rad - 38.0f32.to_radians()).abs() < 1e-5);

        // 2. Sky + water look edit -> UniformOnly
        let uni_rep = hot.apply_merge_patch(json!({
            "sky": {"sun_elevation_deg": 18.0},
            "water": {"reflection_strength": 0.9}
        }))?;
        assert_eq!(uni_rep.tier, RebuildTier::UniformOnly);
        assert!(((-hot.bundle.world.environment.elevation).to_degrees() - 18.0).abs() < 1e-3);
        assert!((hot.bundle.world.outdoor.water.reflection_strength - 0.9).abs() < 1e-5);

        // 3. Single scatter rule edit -> ScatterLayer, reuses unchanged west-pines, rebuilds only east-pines!
        let sc_rep = hot.set_path("scatter.east-pines.density_per_ha", json!(45.0))?;
        assert_eq!(sc_rep.tier, RebuildTier::ScatterLayer);
        assert_eq!(sc_rep.reused_scatter_rules, vec!["west-pines".to_owned()]);
        assert_eq!(sc_rep.rebuilt_scatter_rules, vec!["east-pines".to_owned()]);

        // Parity check: incremental scatter rebuild must produce the EXACT same world digest as a cold build!
        let cold = world_builder::build_world(hot.bundle.desc.clone(), None)?;
        let hot_digest = world_digest(&hot.bundle.world);
        let cold_digest = world_digest(&cold.world);
        if hot_digest["all"] != cold_digest["all"] {
            let hot_lines = crate::world_digest::shape_lines(&hot.bundle.world);
            let cold_lines = crate::world_digest::shape_lines(&cold.world);
            let first_diff = hot_lines
                .iter()
                .zip(cold_lines.iter())
                .enumerate()
                .find(|(_, (a, b))| a != b)
                .map(|(i, (a, b))| format!("shape[{i}]:\n  hot:  {a}\n  cold: {b}"))
                .unwrap_or_else(|| {
                    format!(
                        "shape len {} != {}",
                        hot_lines.len(),
                        cold_lines.len()
                    )
                });
            panic!(
                "incremental scatter hot-edit must match cold world build bit-for-bit\nhot:  {hot_digest}\ncold: {cold_digest}\n{first_diff}"
            );
        }

        // 4. Terrain cache hit on non-terrain structural change (adding a clearing keeps terrain hash cached!).
        let st_rep = hot.set_path("clearings", json!([[0.0, 0.0, 5.0]]))?;
        assert_eq!(st_rep.tier, RebuildTier::TerrainCached);
        assert_eq!(st_rep.terrain_cache_hit, Some(true));

        // 5. Invalid edit fails validation and preserves previous valid world untouched.
        let prev_fov = hot.cameras[0].fov_y_rad;
        assert!(hot.set_path("cameras.main.fov_deg", json!(999.0)).is_err());
        assert_eq!(hot.cameras[0].fov_y_rad, prev_fov);
        Ok(())
    }

    #[test]
    fn hot_far_terrain_layer_edit_matches_cold_surface_rule() -> Result<()> {
        let mut desc = sample_world_json();
        desc["terrain"]["far_ring"] = json!({
            "size_m": 4096, "resolution": 129, "blend_m": 400,
            "mountains": [{"kind":"ridged","frequency_per_km":0.8,"amplitude_m":1500,"octaves":5}],
            "mountain_rise_m": [600, 1800]
        });
        let mut hot = HotWorld::from_desc(
            agf_assets::world::load_world_bytes(&serde_json::to_vec(&desc)?)?,
            ".",
            None,
        )?;
        let previous = Arc::clone(hot.bundle.world.outdoor.heightfield.as_ref().unwrap());
        assert!(previous.far_ring.is_some());
        assert!(!previous.surface.far_material.enabled);
        let enable = hot.set_path("layers.rock.material", json!({"roughness": 0.88}))?;
        assert_eq!(enable.tier, RebuildTier::UniformOnly);

        let report = hot.set_path("layers.rock.rules.slope_deg", json!([27, 90]))?;
        assert_eq!(report.tier, RebuildTier::UniformOnly);
        let cold = world_builder::build_world(hot.bundle.desc.clone(), None)?;
        let updated = hot.bundle.world.outdoor.heightfield.as_ref().unwrap();
        let rebuilt = cold.world.outdoor.heightfield.as_ref().unwrap();
        assert_eq!(updated.surface, rebuilt.surface);
        assert!(updated.surface.far_material.enabled);
        assert_eq!(updated.surface.far_material.rock.slope_deg, [27.0, 90.0]);
        assert!(Arc::ptr_eq(&updated.heights, &previous.heights));
        assert!(Arc::ptr_eq(
            &updated.far_ring.as_ref().unwrap().heights,
            &previous.far_ring.as_ref().unwrap().heights,
        ));
        Ok(())
    }

    #[test]
    fn material_uniform_hot_edit_updates_effective_material_without_rebuilding_world() -> Result<()> {
        let mut hot = HotWorld::from_desc(sample_world(), ".", None)?;
        // Attach a labelled mesh shape to verify object-targeted material scalar edits.
        let mesh = Arc::new(Mesh {
            rig: None,
            bounds: [[-1.0, 0.0, -1.0], [1.0, 2.0, 1.0]],
            parts: vec![agf_core::mesh::Part {
                weather_masks: None,
                vertices: Vec::new(),
                indices: Vec::new(),
                material: Material::default(),
            }],
            ..Default::default()
        });
        let mut shapes = hot.bundle.world.scene.shapes.to_vec();
        shapes.push(agf_core::Shape {
            placement: agf_core::Placement {
                mesh: Some(Arc::clone(&mesh)),
                ..Default::default()
            },
            min: [-1.0, 0.0, -1.0],
            max: [1.0, 2.0, 1.0],
            color: [1.0; 4],
            object: Some("hero_keep".into()),
            cell: None,
        });
        hot.bundle.world.scene.shapes = Arc::from(shapes);

        let rep = hot.apply_material_edit(MaterialEdit {
            object: "hero_keep".into(),
            roughness: Some(0.28),
            metallic: Some(0.65),
            base_rgb: Some([0.4, 0.5, 0.6]),
            ..Default::default()
        })?;
        assert_eq!(rep.tier, RebuildTier::MaterialUniform);
        assert_eq!(rep.materials_updated, 1);

        let mat = hot.effective_material("hero_keep", 0).unwrap();
        assert!((mat.roughness - 0.28).abs() < 1e-6);
        assert!((mat.metallic - 0.65).abs() < 1e-6);
        assert_eq!([mat.base[0], mat.base[1], mat.base[2]], [0.4, 0.5, 0.6]);
        // Underlying Arc<Mesh> pointer is preserved (zero geometry/texture re-upload!).
        assert!(Arc::ptr_eq(
            hot.bundle
                .world
                .scene
                .shapes
                .last()
                .unwrap()
                .placement
                .mesh
                .as_ref()
                .unwrap(),
            &mesh
        ));
        Ok(())
    }

    #[test]
    fn material_uniform_replays_ordered_edits_after_scatter_lod_selection() -> Result<()> {
        use crate::world_scatter::{ScatterGroup, ScatterItem, ScatterLayer};
        use glam::{Mat4, Vec3};

        let mut hot = HotWorld::from_desc(sample_world(), ".", None)?;
        let mesh = || {
            Arc::new(Mesh {
                rig: None,
                bounds: [[-1.0, 0.0, -1.0], [1.0, 2.0, 1.0]],
                parts: vec![agf_core::mesh::Part {
                    weather_masks: None,
                    vertices: Vec::new(),
                    indices: Vec::new(),
                    material: Material::default(),
                }],
                ..Default::default()
            })
        };
        let (near, far) = (mesh(), mesh());
        hot.bundle.world.set_scatter(ScatterLayer {
            groups: vec![ScatterGroup {
                lods: vec![near.clone(), far.clone()],
                switch_m: vec![20.0, 80.0],
                fade_last_m: 0.0,
                label: None,
                is_tree: false,
            }],
            items: vec![ScatterItem {
                group: 0,
                model: Mat4::IDENTITY,
                pos: Vec3::ZERO,
                tint: [1.0; 4],
            }],
        });

        for (base_rgb, emissive) in [
            (Some([0.9, 0.2, 0.1]), None),
            (None, Some([0.1, 0.2, 0.5])),
            (Some([0.8, 0.3, 0.2]), None),
        ] {
            hot.apply_material_edit(MaterialEdit {
                object: "*".into(),
                base_rgb,
                emissive,
                ..Default::default()
            })?;
        }
        assert_eq!(hot.materials.commands.len(), 2);
        for (eye, selected, absent) in [
            (Vec3::ZERO, &near, &far),
            (Vec3::Z * 40.0, &far, &near),
            (Vec3::ZERO, &near, &far),
        ] {
            hot.bundle.world.update_lod(eye);
            let resolved = hot.materials.resolve(&hot.bundle.world.scene.shapes);
            let (_, placed) = &resolved[&(Arc::as_ptr(selected) as usize, 0)];
            assert_eq!(placed.base[..3], [0.8, 0.3, 0.2]);
            assert_eq!(placed.emissive, [0.1, 0.2, 0.5]);
            assert!(!resolved.contains_key(&(Arc::as_ptr(absent) as usize, 0)));
            assert_ne!(selected.parts[0].material.emissive, placed.emissive);
        }
        Ok(())
    }

    #[test]
    fn missing_locked_asset_pack_watch_uses_resolved_asset_root() -> Result<()> {
        use agf_assets::project_assets::{LOCK_FILE, LOCK_SCHEMA, ProjectAssets};

        let tmp = tempfile::tempdir()?;
        let project = tmp.path();
        let rel = format!("packs/{}", project.file_name().unwrap().to_string_lossy());
        std::fs::write(project.join(LOCK_FILE), json!({
            "schema": LOCK_SCHEMA,
            "asset_dir": "installed",
            "assets": {},
            "packs": {"pack:fixture@0.1.0": {
                "path": rel, "from": rel, "pack_sha256": "00".repeat(32), "bytes": 0
            }}
        }).to_string())?;
        let opened = ProjectAssets::open(project)?.context("fixture lock missing")?;
        let manifest = opened.library.dir.join(rel).join("pack.json");
        let entries = capture_project_and_packs(project, "test", Some("default"));
        let entry = entries.iter().find(|entry| entry.kind == PackKind::Project).unwrap();
        assert!(entry.files.contains_key(&manifest), "must track the asset-root-relative manifest");
        assert!(!entries.iter().any(|entry| entry.kind == PackKind::InstalledPack));
        Ok(())
    }

    #[test]
    fn material_uniform_compaction_preserves_selector_order() -> Result<()> {
        let mut hot = HotWorld::from_desc(sample_world(), ".", None)?;
        let mesh = Arc::new(Mesh {
            rig: None,
            bounds: [[0.0; 3], [1.0; 3]],
            parts: (0..2)
                .map(|_| agf_core::mesh::Part {
                    weather_masks: None,
                    vertices: Vec::new(),
                    indices: Vec::new(),
                    material: Material::default(),
                })
                .collect(),
            ..Default::default()
        });
        hot.bundle.world.scene.shapes = Arc::from(["keep:wall", "alias"].map(|object| Shape {
            placement: agf_core::Placement {
                mesh: Some(Arc::clone(&mesh)),
                ..Default::default()
            },
            min: [0.0; 3],
            max: [1.0; 3],
            color: [1.0; 4],
            object: Some(object.into()),
            cell: None,
        }));
        for edit in [
            MaterialEdit {
                object: "keep".into(),
                base: Some([0.1, 0.2, 0.3, 0.9]),
                base_rgb: Some([0.2, 0.3, 0.4]),
                alpha: Some(0.4),
                metallic: Some(0.6),
                ..Default::default()
            },
            MaterialEdit {
                object: "*".into(),
                part: Some(1),
                alpha: Some(0.7),
                ..Default::default()
            },
            MaterialEdit {
                object: "alias".into(),
                part: Some(0),
                metallic: Some(0.8),
                ..Default::default()
            },
        ] {
            hot.apply_material_edit(edit)?;
        }
        assert_eq!(
            hot.effective_material("keep:wall", 0).unwrap().base,
            [0.2, 0.3, 0.4, 0.4]
        );
        for step in 0..50 {
            hot.apply_material_edit(MaterialEdit {
                object: "keep".into(),
                base_rgb: Some([step as f32 / 50.0, 0.2, 0.1]),
                ..Default::default()
            })?;
        }
        assert_eq!(hot.materials.commands.len(), 4);
        assert_eq!(hot.materials.reported_parts(), 3);
        let first = hot.effective_material("keep:wall", 0).unwrap();
        let second = hot.effective_material("keep:wall", 1).unwrap();
        assert_eq!(first.base, [0.98, 0.2, 0.1, 0.4]);
        assert_eq!(first.metallic, 0.8);
        assert_eq!(second.base, [0.98, 0.2, 0.1, 0.7]);
        assert_eq!(second.metallic, 0.6);

        if let Some(out) = std::env::var_os("AGF_HOT_RELOAD_EVIDENCE_DIR") {
            measure_showcase_material_resolution(Path::new(&out))?;
        }
        Ok(())
    }

    fn measure_showcase_material_resolution(out: &Path) -> Result<()> {
        use std::hint::black_box;

        const WORLD: &str = "examples/worlds/showcase-v6.world.json";
        const CAMERA: &str = "hero_castle";
        const SAMPLES: usize = 64;
        let mut hot = HotWorld::load_file(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(WORLD),
            None,
        )?;
        let camera = hot
            .cameras
            .iter()
            .find(|cam| cam.name == CAMERA)
            .context("showcase camera")?;
        hot.bundle.world.update_lod(glam::Vec3::from(camera.eye));
        let mut uncompressed = MaterialEdits::default();
        for step in 0..50 {
            let edit = MaterialEdit {
                object: "*".into(),
                roughness: Some(step as f32 / 50.0),
                ..Default::default()
            };
            uncompressed.commands.push(edit.clone());
            hot.apply_material_edit(edit)?;
        }
        assert_eq!(hot.materials.commands.len(), 1);
        let shapes = &hot.bundle.world.scene.shapes;
        let before = uncompressed.resolve(shapes);
        let after = hot.materials.resolve(shapes);
        assert!(!before.is_empty());
        assert_eq!(before.len(), after.len());
        for (key, (_, material)) in &before {
            assert_eq!(material.roughness, after[key].1.roughness);
        }

        let measure = |edits: &MaterialEdits| {
            let start = Instant::now();
            let resolved = black_box(edits.resolve(black_box(shapes)));
            let elapsed = start.elapsed();
            drop(resolved);
            elapsed.as_secs_f64() * 1000.0
        };
        let mut before_ms = Vec::with_capacity(SAMPLES);
        let mut after_ms = Vec::with_capacity(SAMPLES);
        let cpu_before = host_cpu_percent();
        for sample in 0..SAMPLES {
            if sample % 2 == 0 {
                before_ms.push(measure(&uncompressed));
                after_ms.push(measure(&hot.materials));
            } else {
                after_ms.push(measure(&hot.materials));
                before_ms.push(measure(&uncompressed));
            }
        }
        let cpu_after = host_cpu_percent();
        before_ms.sort_by(f64::total_cmp);
        after_ms.sort_by(f64::total_cmp);
        let asset_env_set = ["AGF_PACK_DIR", "AGF_PROJECT_ASSETS", "AGF_DECAL_ATLAS"]
            .map(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
        let report = json!({
            "world": WORLD,
            "camera": CAMERA,
            "shapes": shapes.len(),
            "resolved_mesh_parts": after.len(),
            "submitted_edits": uncompressed.commands.len(),
            "retained_edits": hot.materials.commands.len(),
            "samples_per_variant": SAMPLES,
            "host_cpu_percent_before": cpu_before,
            "host_cpu_percent_after": cpu_after,
            "asset_env_set": asset_env_set,
            "world_diagnostic_count": hot.bundle.diagnostics.len(),
            "uncompressed_ms": { "p50": before_ms[31], "p95": before_ms[60] },
            "compacted_ms": { "p50": after_ms[31], "p95": after_ms[60] }
        });
        std::fs::create_dir_all(out)?;
        std::fs::write(
            out.join("material-resolution.json"),
            serde_json::to_vec_pretty(&report)?,
        )?;
        println!("{report}");
        Ok(())
    }

    fn host_cpu_percent() -> Option<u8> {
        if !cfg!(windows) {
            return None;
        }
        let output = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor | Where-Object Name -eq '_Total' | Select-Object -ExpandProperty PercentProcessorTime",
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        String::from_utf8_lossy(&output.stdout).trim().parse().ok()
    }

    fn write_solid_png(path: &Path, rgba: [u8; 4]) -> Result<String> {
        let img = image::RgbaImage::from_pixel(16, 16, image::Rgba(rgba));
        let mut buf = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, &buf)?;
        Ok(crate::cache_check::sha256_hex(&buf))
    }

    fn write_test_pbr_pack(dir: &Path, rgba: [u8; 4]) -> Result<()> {
        let bark_sha = write_solid_png(&dir.join("test_bark/albedo.png"), rgba)?;
        let needles_sha = write_solid_png(&dir.join("test_needles/albedo.png"), rgba)?;
        let grass_sha = write_solid_png(&dir.join("test_grass/albedo.png"), rgba)?;
        let manifest = json!({
            "schema": "rge-pbr-library/0.1",
            "sets": {
                "test_bark": {
                    "source": "fixture",
                    "source_url": "https://example.invalid/bark",
                    "license": "CC0-1.0",
                    "world_size_m": 1.0,
                    "roles": ["mat:rough_bark"],
                    "files": {"albedo": {"path": "albedo.png", "sha256": bark_sha}}
                },
                "test_needles": {
                    "source": "fixture",
                    "source_url": "https://example.invalid/needles",
                    "license": "CC0-1.0",
                    "world_size_m": 1.0,
                    "roles": ["leaf:needles"],
                    "files": {"albedo": {"path": "albedo.png", "sha256": needles_sha}}
                },
                "test_grass": {
                    "source": "fixture",
                    "source_url": "https://example.invalid/grass",
                    "license": "CC0-1.0",
                    "world_size_m": 1.0,
                    "roles": ["card:grass"],
                    "files": {"albedo": {"path": "albedo.png", "sha256": grass_sha}}
                }
            }
        });
        std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&manifest)?)?;
        Ok(())
    }

    fn write_test_prop_pack(dir: &Path, boulder_seed: u32) -> Result<()> {
        let recipe = json!({
            "schema": "agf-prop-recipe/0.1",
            "preset": "village_gen:boulder",
            "params": {"seed": boulder_seed}
        });
        let recipe_bytes = serde_json::to_vec_pretty(&recipe)?;
        let recipe_sha = crate::cache_check::sha256_hex(&recipe_bytes);
        std::fs::create_dir_all(dir.join("recipes"))?;
        std::fs::write(dir.join("recipes/test_rock.json"), &recipe_bytes)?;
        let manifest = json!({
            "schema": "rge-prop-library/0.1",
            "props": {
                "test_rock": {
                    "tags": ["rock"],
                    "footprint_m": [2.0, 2.0],
                    "source": {
                        "recipe": "recipes/test_rock.json",
                        "sha256": recipe_sha
                    }
                }
            }
        });
        std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&manifest)?)?;
        Ok(())
    }

    fn write_test_tree_pack(project_dir: &Path, pack_dir: &Path, bowl_radius: f32) -> Result<()> {
        let recipe = agf_assets::mesh_gen::preset_brazier(bowl_radius);
        let built = agf_assets::mesh_gen::build_glb(&recipe)?;
        let root_node = agf_assets::model::root_mesh_nodes(&built.glb_bytes)?
            .into_iter()
            .next()
            .context("generated test GLB has no root mesh node")?;
        let glb_sha = crate::cache_check::sha256_hex(&built.glb_bytes);
        let asset_dir = pack_dir.join("assets/hero_pine");
        std::fs::create_dir_all(&asset_dir)?;
        std::fs::write(asset_dir.join("hero_pine.glb"), &built.glb_bytes)?;

        let pack_manifest = json!({
            "schema": agf_assets::asset_pack::PACK_SCHEMA,
            "id": "test-tree-pack",
            "version": "0.1.0",
            "description": "cache invalidation fixture",
            "visibility": "public",
            "compat": {
                "engine_min": agf_assets::asset_pack::engine_version(),
                "engine_max_exclusive": "99.0.0",
                "schemas": {
                    "model_library": agf_assets::model_library::MANIFEST_SCHEMA
                }
            },
            "roles": {
                "tree:pine": ["hero_pine"]
            },
            "assets": {
                "hero_pine": {
                    "role": "tree:pine",
                    "also_roles": [],
                    "tags": ["conifer"],
                    "license": "CC0-1.0",
                    "source": "https://example.invalid/hero_pine",
                    "author": "fixture",
                    "redistribution": "allowed",
                    "bytes": built.glb_bytes.len(),
                    "provenance": {},
                    "library": {
                        "source": "project-import",
                        "source_url": "https://example.invalid/hero_pine",
                        "license": "CC0-1.0",
                        "author": "fixture",
                        "gltf": "hero_pine.glb",
                        "tags": ["conifer"],
                        "files": {
                            "hero_pine.glb": {
                                "sha256": glb_sha,
                                "bytes": built.glb_bytes.len()
                            }
                        },
                        "variants": [{
                            "name": "v0",
                            "lods": [{
                                "node": root_node,
                                "triangles": built.triangles
                            }]
                        }]
                    }
                }
            },
            "data": {},
            "redistribution": {},
            "totals": {}
        });
        let pack_bytes = serde_json::to_vec_pretty(&pack_manifest)?;
        let pack_sha = crate::cache_check::sha256_hex(&pack_bytes);
        std::fs::write(pack_dir.join("pack.json"), &pack_bytes)?;

        let lock = json!({
            "schema": agf_assets::project_assets::LOCK_SCHEMA,
            "assets": {},
            "packs": {
                "pack:test-tree-pack@0.1.0": {
                    "from": pack_dir.to_string_lossy(),
                    "path": pack_dir.to_string_lossy(),
                    "pack_sha256": pack_sha,
                    "bytes": pack_bytes.len()
                }
            }
        });
        std::fs::write(
            project_dir.join(agf_assets::project_assets::LOCK_FILE),
            serde_json::to_vec_pretty(&lock)?,
        )?;
        Ok(())
    }

    fn fast_test_tree_lod() -> crate::tree_species::TreeLod {
        crate::tree_species::TreeLod {
            impostor: agf_wb_impostor::ImpostorSettings {
                frames: 2,
                frame_px: 16,
            },
            ..Default::default()
        }
    }

    fn clone_mesh_with_offset(src: &Mesh, dx: f32) -> Mesh {
        let mut parts = Vec::with_capacity(src.parts.len());
        for p in &src.parts {
            let mut vertices = p.vertices.clone();
            if dx != 0.0
                && let Some(v) = vertices.first_mut()
            {
                v.position[0] += dx;
            }
            parts.push(agf_core::mesh::Part {
                weather_masks: None,
                vertices,
                indices: p.indices.clone(),
                material: p.material.clone(),
            });
        }
        Mesh {
            rig: src.rig.clone(),
            parts,
            bounds: src.bounds,
            ..Default::default()
        }
    }

    fn clone_species_with_mutated_vertex(src: &crate::tree_species::Species, dx: f32) -> crate::tree_species::Species {
        let mut variants = Vec::with_capacity(src.variants.len());
        for (vi, v) in src.variants.iter().enumerate() {
            let mut lods = v.lods.clone();
            if vi == 0
                && let Some(lod0) = lods.first_mut()
            {
                *lod0 = Arc::new(clone_mesh_with_offset(lod0, dx));
            }
            variants.push(crate::tree_species::SpeciesVariant {
                lods,
                stats: v.stats,
                seed: v.seed,
                impostor_cached: v.impostor_cached,
            });
        }
        crate::tree_species::Species {
            id: src.id.clone(),
            params: src.params.clone(),
            variants,
            lod: src.lod,
            build_ms: src.build_ms,
            bake_ms: src.bake_ms,
        }
    }

    fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
        if let Some(s) = payload.downcast_ref::<&str>() {
            (*s).to_owned()
        } else if let Some(s) = payload.downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic>".to_owned()
        }
    }

    #[test]
    fn same_key_rebuilds_are_byte_identical_across_all_four_caches() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let pbr_dir = tmp.path().join("pbr");
        let prop_dir = tmp.path().join("props");
        let proj_dir = tmp.path().join("proj");
        let pack_dir = proj_dir.join("pack");
        std::fs::create_dir_all(&proj_dir)?;
        write_test_pbr_pack(&pbr_dir, [40, 180, 60, 255])?;
        write_test_prop_pack(&prop_dir, 7)?;
        write_test_tree_pack(&proj_dir, &pack_dir, 0.44)?;

        let pbr = agf_assets::pbr_library::Library::open(&pbr_dir, None)?;
        let prop_lib = agf_assets::props::PropLibrary::open(&prop_dir)?;
        let pack = agf_assets::asset_pack::InstalledPack::open(&pack_dir)?;
        let lod = fast_test_tree_lod();
        let mut params = agf_assets::tree_growth::TreeParams::preset("pine").expect("pine preset");
        params.height_m = 13.37;

        // 1. tree_species::species — two uncached builds + 4-thread concurrent builds for the same key.
        let tree_key = crate::tree_species::cache_key(
            "pine",
            &params,
            1,
            &lod,
            Some(&pbr),
            Some(&proj_dir),
            Some("summer"),
        )?;
        let ts_a = crate::tree_species::build_species_uncached("pine", &params, 1, &lod, Some(&pbr))?;
        let ts_b = crate::tree_species::build_species_uncached("pine", &params, 1, &lod, Some(&pbr))?;
        if let Some(diff) = crate::cache_check::diff_species("tree_species", &ts_a, &ts_b) {
            panic!("tree_species same-key builds differed!\nkey: {tree_key}\ndiff: {diff}");
        }

        let barrier = Arc::new(std::sync::Barrier::new(4));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let p = params.clone();
                let b = Arc::clone(&barrier);
                let pd = pbr_dir.clone();
                let rd = proj_dir.clone();
                std::thread::spawn(move || -> Result<Arc<crate::tree_species::Species>> {
                    let lib = agf_assets::pbr_library::Library::open(&pd, None)?;
                    b.wait();
                    crate::tree_species::species_with(
                        "pine",
                        &p,
                        1,
                        &lod,
                        Some(&lib),
                        Some(&rd),
                        Some("summer"),
                    )
                })
            })
            .collect();
        let mut concurrent = Vec::with_capacity(handles.len());
        for h in handles {
            concurrent.push(h.join().expect("species thread panicked")?);
        }
        for (idx, sp) in concurrent.iter().enumerate().skip(1) {
            if let Some(diff) = crate::cache_check::diff_species("concurrent_tree_species", &concurrent[0], sp) {
                panic!("concurrent tree_species thread {idx} differed!\nkey: {tree_key}\ndiff: {diff}");
            }
        }

        // 2. scanned_trees::species — two uncached builds for the same key.
        let ids = vec!["hero_pine".to_owned()];
        let scanned_key = crate::scanned_trees::cache_key(
            &pack.library,
            &ids,
            "pine",
            &params,
            false,
            &lod,
            Some(&proj_dir),
            Some("summer"),
        )?;
        let st_a = crate::scanned_trees::build_species_uncached(&pack.library, &ids, "pine", &params, false, &lod)?;
        let st_b = crate::scanned_trees::build_species_uncached(&pack.library, &ids, "pine", &params, false, &lod)?;
        if let Some(diff) = crate::cache_check::diff_species("scanned_trees", &st_a, &st_b) {
            panic!("scanned_trees same-key builds differed!\nkey: {scanned_key}\ndiff: {diff}");
        }

        // 3. world_scatter::prop_lods — two uncached builds for the same key.
        let prop_key = crate::world_scatter::prop_lods_cache_key(
            &prop_lib,
            "test_rock",
            None,
            Some(&pbr),
            Some(&proj_dir),
        )?;
        let pl_a = crate::world_scatter::build_prop_lods_uncached(&prop_lib, "test_rock", None, Some(&pbr))?;
        let pl_b = crate::world_scatter::build_prop_lods_uncached(&prop_lib, "test_rock", None, Some(&pbr))?;
        if let Some(diff) = crate::cache_check::diff_mesh_vec("prop_lods", &pl_a, &pl_b) {
            panic!("prop_lods same-key builds differed!\nkey: {prop_key}\ndiff: {diff}");
        }

        // 4. world_scatter::grass_groups — two uncached builds for the same key.
        let grass_key = crate::world_scatter::grass_groups_cache_key("meadow", &pbr, Some(&proj_dir))?;
        let gg_a = crate::world_scatter::build_grass_groups_uncached("meadow", Some(&pbr))?
            .context("expected meadow grass groups")?;
        let gg_b = crate::world_scatter::build_grass_groups_uncached("meadow", Some(&pbr))?
            .context("expected meadow grass groups")?;
        if let Some(diff) = crate::cache_check::diff_grass_groups("grass_groups", &gg_a, &gg_b) {
            panic!("grass_groups same-key builds differed!\nkey: {grass_key}\ndiff: {diff}");
        }
        Ok(())
    }

    #[test]
    fn cache_keys_cover_root_manifest_season_and_seeds() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root_a = tmp.path().join("root_a");
        let root_b = tmp.path().join("root_b");
        let pbr_dir = tmp.path().join("pbr");
        let prop_dir = tmp.path().join("props");
        let pack_dir = root_a.join("pack");
        std::fs::create_dir_all(&root_a)?;
        std::fs::create_dir_all(&root_b)?;
        write_test_pbr_pack(&pbr_dir, [40, 180, 60, 255])?;
        write_test_prop_pack(&prop_dir, 7)?;
        write_test_tree_pack(&root_a, &pack_dir, 0.44)?;

        let pbr = agf_assets::pbr_library::Library::open(&pbr_dir, None)?;
        let prop_lib = agf_assets::props::PropLibrary::open(&prop_dir)?;
        let pack = agf_assets::asset_pack::InstalledPack::open(&pack_dir)?;
        let lod = fast_test_tree_lod();
        let params = agf_assets::tree_growth::TreeParams::preset("pine").expect("pine preset");

        // tree_species: root, season, variants/seeds, and params all enter the key.
        let tk_base = crate::tree_species::cache_key("pine", &params, 1, &lod, Some(&pbr), Some(&root_a), Some("summer"))?;
        assert_ne!(tk_base, crate::tree_species::cache_key("pine", &params, 1, &lod, Some(&pbr), Some(&root_b), Some("summer"))?);
        assert_ne!(tk_base, crate::tree_species::cache_key("pine", &params, 1, &lod, Some(&pbr), Some(&root_a), Some("autumn"))?);
        assert_ne!(tk_base, crate::tree_species::cache_key("pine", &params, 2, &lod, Some(&pbr), Some(&root_a), Some("summer"))?);
        assert_ne!(tk_base, crate::tree_species::cache_key("spruce", &params, 1, &lod, Some(&pbr), Some(&root_a), Some("summer"))?);

        // scanned_trees: root, season, non-height params, and match_height all enter the key.
        let ids = vec!["hero_pine".to_owned()];
        let sk_base = crate::scanned_trees::cache_key(&pack.library, &ids, "pine", &params, false, &lod, Some(&root_a), Some("summer"))?;
        assert_ne!(sk_base, crate::scanned_trees::cache_key(&pack.library, &ids, "pine", &params, false, &lod, Some(&root_b), Some("summer"))?);
        assert_ne!(sk_base, crate::scanned_trees::cache_key(&pack.library, &ids, "pine", &params, false, &lod, Some(&root_a), Some("autumn"))?);
        let mut tinted = params.clone();
        tinted.bark.tint = [0.2, 0.3, 0.4];
        assert_ne!(sk_base, crate::scanned_trees::cache_key(&pack.library, &ids, "pine", &tinted, false, &lod, Some(&root_a), Some("summer"))?);

        // prop_lods: root enters the key.
        let pk_a = crate::world_scatter::prop_lods_cache_key(&prop_lib, "test_rock", None, Some(&pbr), Some(&root_a))?;
        let pk_b = crate::world_scatter::prop_lods_cache_key(&prop_lib, "test_rock", None, Some(&pbr), Some(&root_b))?;
        assert_ne!(pk_a, pk_b);

        // grass_groups: root and species/seeds enter the key.
        let gk_a = crate::world_scatter::grass_groups_cache_key("meadow", &pbr, Some(&root_a))?;
        let gk_b = crate::world_scatter::grass_groups_cache_key("meadow", &pbr, Some(&root_b))?;
        let gk_reed = crate::world_scatter::grass_groups_cache_key("reed", &pbr, Some(&root_a))?;
        assert_ne!(gk_a, gk_b);
        assert_ne!(gk_a, gk_reed);
        Ok(())
    }

    #[test]
    fn duplicate_cache_insert_panics_on_value_mismatch_and_allows_equal() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let pbr_dir = tmp.path().join("pbr");
        let prop_dir = tmp.path().join("props");
        let proj_dir = tmp.path().join("proj");
        let pack_dir = proj_dir.join("pack");
        std::fs::create_dir_all(&proj_dir)?;
        write_test_pbr_pack(&pbr_dir, [40, 180, 60, 255])?;
        write_test_prop_pack(&prop_dir, 7)?;
        write_test_tree_pack(&proj_dir, &pack_dir, 0.44)?;

        let pbr = agf_assets::pbr_library::Library::open(&pbr_dir, None)?;
        let prop_lib = agf_assets::props::PropLibrary::open(&prop_dir)?;
        let pack = agf_assets::asset_pack::InstalledPack::open(&pack_dir)?;
        let lod = fast_test_tree_lod();
        let params = agf_assets::tree_growth::TreeParams::preset("pine").expect("pine preset");

        // 1. tree_species: equal duplicate succeeds; mutated duplicate panics naming key & field.
        let ts_key = format!("test-dup-tree-species-{}", tmp.path().display());
        let ts_v1 = crate::tree_species::build_species_uncached("pine", &params, 1, &lod, Some(&pbr))?;
        let ts_eq = Arc::new(clone_species_with_mutated_vertex(&ts_v1, 0.0));
        let ts_bad = Arc::new(clone_species_with_mutated_vertex(&ts_v1, 0.25));
        let _ = crate::tree_species::insert_for_test(ts_key.clone(), ts_v1);
        let _ = crate::tree_species::insert_for_test(ts_key.clone(), ts_eq);
        let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = crate::tree_species::insert_for_test(ts_key.clone(), ts_bad);
        }))
        .expect_err("mutated second insert into tree_species cache must panic");
        let msg = panic_message(err);
        assert!(msg.contains(&ts_key) && msg.contains("vertices[0].position[0]"), "{msg}");

        // 2. scanned_trees: equal duplicate succeeds; mutated duplicate panics naming key & field.
        let st_key = format!("test-dup-scanned-trees-{}", tmp.path().display());
        let ids = vec!["hero_pine".to_owned()];
        let st_v1 = crate::scanned_trees::build_species_uncached(&pack.library, &ids, "pine", &params, false, &lod)?;
        let st_eq = Arc::new(clone_species_with_mutated_vertex(&st_v1, 0.0));
        let st_bad = Arc::new(clone_species_with_mutated_vertex(&st_v1, 0.5));
        let _ = crate::scanned_trees::insert_for_test(st_key.clone(), st_v1);
        let _ = crate::scanned_trees::insert_for_test(st_key.clone(), st_eq);
        let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = crate::scanned_trees::insert_for_test(st_key.clone(), st_bad);
        }))
        .expect_err("mutated second insert into scanned_trees cache must panic");
        let msg = panic_message(err);
        assert!(msg.contains(&st_key) && msg.contains("vertices[0].position[0]"), "{msg}");

        // 3. prop_lods: equal duplicate succeeds; mutated duplicate panics naming key & field.
        let pl_key = format!("test-dup-prop-lods-{}", tmp.path().display());
        let pl_v1 = crate::world_scatter::build_prop_lods_uncached(&prop_lib, "test_rock", None, Some(&pbr))?;
        let pl_eq = vec![Arc::new(clone_mesh_with_offset(&pl_v1[0], 0.0))];
        let pl_bad = vec![Arc::new(clone_mesh_with_offset(&pl_v1[0], 0.125))];
        let _ = crate::world_scatter::insert_prop_lods_for_test(pl_key.clone(), pl_v1);
        let _ = crate::world_scatter::insert_prop_lods_for_test(pl_key.clone(), pl_eq);
        let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = crate::world_scatter::insert_prop_lods_for_test(pl_key.clone(), pl_bad);
        }))
        .expect_err("mutated second insert into prop_lods cache must panic");
        let msg = panic_message(err);
        assert!(msg.contains(&pl_key) && msg.contains("vertices[0].position[0]"), "{msg}");

        // 4. grass_groups: equal duplicate succeeds; mutated duplicate panics naming key & field.
        let gg_key = format!("test-dup-grass-groups-{}", tmp.path().display());
        let gg_v1 = crate::world_scatter::build_grass_groups_uncached("meadow", Some(&pbr))?
            .context("expected grass groups")?;
        let gg_eq: Vec<_> = gg_v1
            .iter()
            .map(|(m, fp)| (Arc::new(clone_mesh_with_offset(m, 0.0)), *fp))
            .collect();
        let mut gg_bad = gg_eq.clone();
        gg_bad[0].1 += 0.1;
        let _ = crate::world_scatter::insert_grass_groups_for_test(gg_key.clone(), gg_v1);
        let _ = crate::world_scatter::insert_grass_groups_for_test(gg_key.clone(), gg_eq);
        let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = crate::world_scatter::insert_grass_groups_for_test(gg_key.clone(), gg_bad);
        }))
        .expect_err("mutated second insert into grass_groups cache must panic");
        let msg = panic_message(err);
        assert!(msg.contains(&gg_key) && msg.contains("footprint"), "{msg}");
        Ok(())
    }

    #[test]
    fn hot_editing_pack_files_invalidates_all_four_caches() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let pbr_dir = tmp.path().join("pbr");
        let prop_dir = tmp.path().join("props");
        let proj_dir = tmp.path().join("proj");
        let pack_dir = proj_dir.join("pack");
        std::fs::create_dir_all(&proj_dir)?;

        // 1. scanned_trees::species via InstalledPack + WorldAssets::for_project in the SAME dir.
        write_test_tree_pack(&proj_dir, &pack_dir, 0.44)?;
        let lod = fast_test_tree_lod();
        let params = agf_assets::tree_growth::TreeParams::preset("pine").expect("pine preset");
        let ids = vec!["hero_pine".to_owned()];

        let assets_v1 = crate::world_assets::WorldAssets::for_project(&proj_dir, "pack-hot-test")?;
        let pack_v1 = agf_assets::asset_pack::InstalledPack::open(&pack_dir)?;
        let sk_v1 = crate::scanned_trees::cache_key(&pack_v1.library, &ids, "pine", &params, true, &lod, Some(&proj_dir), None)?;
        let sp_v1 = assets_v1.tree_species("hot-pack-v1", None, "pine", 1, &lod)?;
        assert!(sp_v1.id.contains("imported hero_pine"), "expected pack tree, got {}", sp_v1.id);

        // Hot-edit the pack IN PLACE (same directory, updated GLB geometry + pack.json + lockfile).
        write_test_tree_pack(&proj_dir, &pack_dir, 0.95)?;
        let assets_v2 = crate::world_assets::WorldAssets::for_project(&proj_dir, "pack-hot-test")?;
        let pack_v2 = agf_assets::asset_pack::InstalledPack::open(&pack_dir)?;
        let sk_v2 = crate::scanned_trees::cache_key(&pack_v2.library, &ids, "pine", &params, true, &lod, Some(&proj_dir), None)?;
        assert_ne!(sk_v1, sk_v2, "hot-editing tree pack must change scanned_trees cache key");
        let sp_v2 = assets_v2.tree_species("hot-pack-v2", None, "pine", 1, &lod)?;
        assert!(
            crate::cache_check::diff_species("pack_tree_edit", &sp_v1, &sp_v2).is_some(),
            "hot-editing tree pack must invalidate scanned_trees cache and load updated geometry"
        );
        let w1 = sp_v1.variants[0].lods[0].bounds[1][0] - sp_v1.variants[0].lods[0].bounds[0][0];
        let w2 = sp_v2.variants[0].lods[0].bounds[1][0] - sp_v2.variants[0].lods[0].bounds[0][0];
        assert!(w2 > w1 * 1.2, "updated tree pack geometry should widen bounds: v1={w1} v2={w2}");

        // 2. world_scatter::prop_lods: hot-edit recipe + manifest in the SAME prop library dir.
        write_test_prop_pack(&prop_dir, 7)?;
        let prop_v1 = agf_assets::props::PropLibrary::open(&prop_dir)?;
        let pk_v1 = crate::world_scatter::prop_lods_cache_key(&prop_v1, "test_rock", None, None, Some(&proj_dir))?;
        let lods_v1 = crate::world_scatter::prop_lods_with(&prop_v1, "test_rock", None, None, Some(&proj_dir))?;

        write_test_prop_pack(&prop_dir, 19)?;
        let prop_v2 = agf_assets::props::PropLibrary::open(&prop_dir)?;
        let pk_v2 = crate::world_scatter::prop_lods_cache_key(&prop_v2, "test_rock", None, None, Some(&proj_dir))?;
        assert_ne!(pk_v1, pk_v2, "hot-editing prop pack must change prop_lods cache key");
        let lods_v2 = crate::world_scatter::prop_lods_with(&prop_v2, "test_rock", None, None, Some(&proj_dir))?;
        assert!(
            crate::cache_check::diff_mesh_vec("prop_pack_edit", &lods_v1, &lods_v2).is_some(),
            "hot-editing prop pack must invalidate prop_lods cache and return new mesh"
        );

        // 3 & 4. tree_species::species & world_scatter::grass_groups: hot-edit PBR pack in the SAME dir.
        write_test_pbr_pack(&pbr_dir, [40, 180, 60, 255])?;
        let pbr_v1 = agf_assets::pbr_library::Library::open(&pbr_dir, None)?;
        let tk_v1 = crate::tree_species::cache_key("pine", &params, 1, &lod, Some(&pbr_v1), Some(&proj_dir), None)?;
        let tree_v1 = crate::tree_species::species_with("pine", &params, 1, &lod, Some(&pbr_v1), Some(&proj_dir), None)?;
        let gk_v1 = crate::world_scatter::grass_groups_cache_key("meadow", &pbr_v1, Some(&proj_dir))?;
        let grass_v1 = crate::world_scatter::grass_groups_with("meadow", Some(&pbr_v1), Some(&proj_dir))?
            .context("expected v1 grass groups")?;

        write_test_pbr_pack(&pbr_dir, [220, 170, 30, 255])?;
        let pbr_v2 = agf_assets::pbr_library::Library::open(&pbr_dir, None)?;
        let tk_v2 = crate::tree_species::cache_key("pine", &params, 1, &lod, Some(&pbr_v2), Some(&proj_dir), None)?;
        let tree_v2 = crate::tree_species::species_with("pine", &params, 1, &lod, Some(&pbr_v2), Some(&proj_dir), None)?;
        let gk_v2 = crate::world_scatter::grass_groups_cache_key("meadow", &pbr_v2, Some(&proj_dir))?;
        let grass_v2 = crate::world_scatter::grass_groups_with("meadow", Some(&pbr_v2), Some(&proj_dir))?
            .context("expected v2 grass groups")?;

        assert_ne!(tk_v1, tk_v2, "hot-editing PBR pack must change tree_species cache key");
        assert!(
            crate::cache_check::diff_species("pbr_tree_edit", &tree_v1, &tree_v2).is_some(),
            "hot-editing PBR pack must invalidate tree_species cache"
        );
        assert_ne!(gk_v1, gk_v2, "hot-editing PBR pack must change grass_groups cache key");
        assert!(
            crate::cache_check::diff_grass_groups("pbr_grass_edit", &grass_v1, &grass_v2).is_some(),
            "hot-editing PBR pack must invalidate grass_groups cache"
        );
        Ok(())
    }

    fn scatter_lods(world: &crate::outdoor_world::RivervaleWorld) -> Result<Vec<Arc<Mesh>>> {
        let layer = world.scatter.as_ref().context("world has no scatter layer")?;
        ensure!(!layer.groups.is_empty(), "scatter layer has no groups");
        ensure!(!layer.items.is_empty(), "scatter layer has no instances");
        Ok(layer
            .groups
            .iter()
            .flat_map(|g| g.lods.iter().cloned())
            .collect())
    }

    fn first_tree_albedo_rgba(world: &crate::outdoor_world::RivervaleWorld) -> Result<[u8; 4]> {
        let layer = world.scatter.as_ref().context("world has no scatter layer")?;
        let lod0 = layer
            .groups
            .first()
            .and_then(|g| g.lods.first())
            .context("tree scatter group has no LOD0 mesh")?;
        let tex = lod0
            .parts
            .iter()
            .find_map(|p| p.material.texture.as_ref())
            .context("tree LOD0 mesh has no albedo texture")?;
        ensure!(tex.rgba.len() >= 4, "tree albedo texture is empty");
        Ok([tex.rgba[0], tex.rgba[1], tex.rgba[2], tex.rgba[3]])
    }

    #[test]
    fn hot_world_reload_from_disk_invalidates_tree_species_pbr_pack() -> Result<()> {
        const CHILD_ROOT: &str = "AGF_TEST_PBR_RELOAD_ROOT";
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            return check_tree_species_pbr_pack_reload(Path::new(&root));
        }

        // Override assets only in the child: parallel tests must not observe this fixture's PBR
        // library or have their cached libraries invalidated by the fixture reload.
        let tmp = tempfile::tempdir()?;
        let child = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "world_hot::tests::hot_world_reload_from_disk_invalidates_tree_species_pbr_pack",
            ])
            .env(CHILD_ROOT, tmp.path())
            .env("AGF_PBR_LIBRARY", tmp.path().join("pbr"))
            .env_remove("AGF_PBR_OVERLAY")
            .output()
            .context("run isolated tree PBR reload test")?;
        ensure!(
            child.status.success(),
            "isolated tree PBR reload test failed ({}):\n{}\n{}",
            child.status,
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr),
        );
        ensure!(
            tmp.path().join("proj/e2e-pbr-pack.world.json").is_file(),
            "isolated tree PBR reload test did not run"
        );
        Ok(())
    }

    fn check_tree_species_pbr_pack_reload(root: &Path) -> Result<()> {
        let pbr_dir = root.join("pbr");
        let proj_dir = root.join("proj");
        std::fs::create_dir_all(&proj_dir)?;
        std::fs::write(
            proj_dir.join("asset-policy.json"),
            r#"{"schema":"rge-asset-policy/0.1","order":["procedural"]}"#,
        )?;
        write_test_pbr_pack(&pbr_dir, [40, 180, 60, 255])?;

        let world_path = proj_dir.join("e2e-pbr-pack.world.json");
        let world_json = json!({
            "schema": "agf-world/0.1",
            "id": "e2e-pbr-pack-reload",
            "terrain": {
                "size_m": 256,
                "resolution": 65,
                "seed": 17,
                "base_height_m": 15,
                "noise": [{"kind": "fbm", "frequency_per_km": 4, "amplitude_m": 12, "octaves": 3}],
                "water_level_m": 5
            },
            "trees": {
                "variants": 1,
                "lod": {
                    "impostor": {"frames": 2, "frame_px": 16}
                }
            },
            "scatter": [
                {
                    "id": "pines",
                    "source": {"generator": "tree", "params": {"species": "pine", "variants": 1}},
                    "density_per_ha": 25,
                    "region_m": [-60, -60, 60, 60],
                    "constraints": {"min_distance_m": 5}
                }
            ],
            "sky": {"preset": "day", "sun_elevation_deg": 35},
            "cameras": [
                {"name": "main", "eye": [0, null, 40], "target": [0, 18, 0], "fov_deg": 50}
            ]
        });
        std::fs::write(&world_path, serde_json::to_vec_pretty(&world_json)?)?;

        // 1. Cold initial load through HotWorld::load_file (resident-session path).
        let mut hot = HotWorld::load_file(&world_path, None)?;
        let old_rgba = first_tree_albedo_rgba(&hot.bundle.world)?;
        assert_eq!(
            old_rgba,
            [40, 180, 60, 255],
            "initial HotWorld::load_file must read v1 PBR pack albedo"
        );
        let old_lods = scatter_lods(&hot.bundle.world)?;

        // 2. Edit the PBR pack IN PLACE in the same directory; keep .world.json untouched.
        write_test_pbr_pack(&pbr_dir, [220, 170, 30, 255])?;

        // 3. Reload via HotWorld::reload_from_disk (the path resident sessions use).
        let reload_report = hot.reload_from_disk()?;

        // 4. Cold build of the same content on disk must read the updated v2 PBR pack.
        let cold = world_builder::build_world_file(&world_path, None)?;
        let cold_rgba = first_tree_albedo_rgba(&cold.world)?;
        assert_eq!(
            cold_rgba,
            [220, 170, 30, 255],
            "cold build after in-place PBR pack edit must read v2 PBR pack albedo"
        );
        let cold_lods = scatter_lods(&cold.world)?;
        assert!(
            crate::cache_check::diff_mesh_vec("cold_vs_old", &old_lods, &cold_lods).is_some(),
            "cold build tree_species meshes must differ from v1 after in-place PBR pack edit"
        );

        // 5. Assert HotWorld::reload_from_disk updated tree_species and matches the cold build byte-for-byte.
        let new_rgba = first_tree_albedo_rgba(&hot.bundle.world)?;
        let new_lods = scatter_lods(&hot.bundle.world)?;
        assert!(
            crate::cache_check::diff_mesh_vec("hot_reload_vs_old", &old_lods, &new_lods).is_some(),
            "HotWorld::reload_from_disk did not invalidate tree_species after in-place PBR pack edit \
             (tier={:?}, changed_fields={:?}, old_rgba={old_rgba:?}, hot_rgba={new_rgba:?}, cold_rgba={cold_rgba:?})",
            reload_report.tier,
            reload_report.changed_fields,
        );
        assert_eq!(
            new_rgba,
            [220, 170, 30, 255],
            "reloaded HotWorld must read v2 PBR pack albedo (tier={:?})",
            reload_report.tier,
        );
        if let Some(diff) = crate::cache_check::diff_mesh_vec("hot_reload_vs_cold", &new_lods, &cold_lods) {
            panic!("HotWorld::reload_from_disk tree_species meshes must be byte-identical to cold build: {diff}");
        }
        let hot_digest = world_digest(&hot.bundle.world);
        let cold_digest = world_digest(&cold.world);
        assert_eq!(
            hot_digest["all"],
            cold_digest["all"],
            "HotWorld::reload_from_disk world must be byte-identical to cold build\nhot:  {hot_digest}\ncold: {cold_digest}",
        );
        Ok(())
    }

    #[test]
    fn gpu_scatter_changed_field_is_never_noop_and_toggling_rebuilds() -> Result<()> {
        let base_on = json!({
            "schema": "agf-world/0.1",
            "id": "gpu-scatter-classify",
            "terrain": {"size_m": 256, "resolution": 65, "seed": 17, "base_height_m": 15, "water_level_m": 5},
            "scatter": [{
                "id": "meadow-grass",
                "source": {"generator": "grass", "params": {"species": "meadow"}},
                "density_per_100m2": 30,
                "region_m": [-40, -40, 40, 40]
            }],
            "gpu_scatter": {
                "enabled": true,
                "region_m": [-40, -40, 40, 40],
                "density_per_m2": 12.0,
                "radius_m": 110.0,
                "fade_m": 45.0,
                "scale": [0.54, 0.90],
                "height_scale": [0.42, 0.85],
                "clumping": 0.62,
                "flowers": 0.11,
                "min_normal_y": 0.78,
                "hue_bias": 0.0,
                "seed": 17,
                "max_instances": 524288
            }
        });

        // Structural fields: toggling enabled, changing region_m, or changing max_instances MUST rebuild.
        for (path, value) in [
            ("gpu_scatter.enabled", json!(false)),
            ("gpu_scatter.region_m", json!([-32, -32, 32, 32])),
            ("gpu_scatter.max_instances", json!(262144)),
        ] {
            assert_edit_tier(&base_on, path, value, RebuildTier::TerrainCached)?;
        }

        // Pure GPU compute uniform parameters: MUST use UniformOnly and NEVER RebuildTier::None.
        for (path, value) in [
            ("gpu_scatter.density_per_m2", json!(18.5)),
            ("gpu_scatter.radius_m", json!(95.0)),
            ("gpu_scatter.fade_m", json!(35.0)),
            ("gpu_scatter.scale", json!([0.60, 1.05])),
            ("gpu_scatter.height_scale", json!([0.50, 0.95])),
            ("gpu_scatter.clumping", json!(0.40)),
            ("gpu_scatter.flowers", json!(0.22)),
            ("gpu_scatter.min_normal_y", json!(0.72)),
            ("gpu_scatter.hue_bias", json!(0.15)),
            ("gpu_scatter.seed", json!(99)),
        ] {
            assert_edit_tier(&base_on, path, value, RebuildTier::UniformOnly)?;
        }

        // Toggling scatter[0].gpu_scatter when world.gpu_scatter is absent MUST rebuild.
        let mut base_off = base_on.clone();
        base_off.as_object_mut().unwrap().remove("gpu_scatter");
        assert_edit_tier(&base_off, "scatter[0].gpu_scatter", json!(true), RebuildTier::TerrainCached)?;
        assert_edit_tier(&base_off, "gpu_scatter", json!({"enabled": true}), RebuildTier::TerrainCached)?;
        // Even adding a disabled gpu_scatter block must never classify as NoOp.
        let old = agf_assets::world::load_world_bytes(&serde_json::to_vec(&base_off)?)?;
        let mut with_off = base_off.clone();
        with_off["gpu_scatter"] = json!({"enabled": false});
        let new = agf_assets::world::load_world_bytes(&serde_json::to_vec(&with_off)?)?;
        assert_ne!(classify_world_diff(&old, &new).tier, RebuildTier::None);
        Ok(())
    }

    #[test]
    fn hot_world_reload_invalidates_when_any_policy_file_on_extends_chain_changes() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        std::fs::write(
            dir.join("gp.world.json"),
            json!({
                "schema": "agf-world/0.1",
                "id": "gp",
                "terrain": {"size_m": 256, "resolution": 65, "seed": 17},
                "layers": [{"id": "meadow", "role": "terrain:grass"}],
                "scatter": [{
                    "id": "barrels",
                    "tags": ["barrel"],
                    "density_per_ha": 4.0
                }]
            })
            .to_string(),
        )?;
        std::fs::write(dir.join("parent.world.json"), json!({"extends": "gp.world.json", "id": "parent"}).to_string())?;
        std::fs::write(dir.join("child.world.json"), json!({"extends": "parent.world.json", "id": "child"}).to_string())?;

        let gp_policy = dir.join("gp.asset-policy.json");
        let parent_policy = dir.join("parent.asset-policy.json");
        let child_policy = dir.join("child.asset-policy.json");
        std::fs::write(&gp_policy, json!({"schema": "rge-asset-policy/0.1", "order": ["procedural"]}).to_string())?;
        std::fs::write(&parent_policy, json!({"schema": "rge-asset-policy/0.1", "allow_licenses": ["CC0-1.0"]}).to_string())?;

        let mut hot = HotWorld::load_file(dir.join("child.world.json"), None)?;
        assert_eq!(hot.bundle.stats["asset_resolution"]["order"], json!(["procedural"]));
        assert_eq!(hot.bundle.stats["asset_resolution"]["allow_licenses"], json!(["CC0-1.0"]));

        // Unchanged reload is a no-op.
        let r_noop = hot.reload_from_disk()?;
        assert_eq!(r_noop.tier, RebuildTier::None);

        // 1. Edit grandparent policy on chain -> triggers rebuild.
        std::fs::write(&gp_policy, json!({"schema": "rge-asset-policy/0.1", "order": ["scanned", "generated", "procedural"]}).to_string())?;
        let r_gp = hot.reload_from_disk()?;
        assert_eq!(r_gp.tier, RebuildTier::TerrainCached);
        assert!(r_gp.changed_fields.iter().any(|f| f == "asset_policy"), "{:?}", r_gp.changed_fields);
        assert_eq!(hot.bundle.stats["asset_resolution"]["order"], json!(["scanned", "generated", "procedural"]));

        // 2. Edit parent policy on chain -> triggers rebuild.
        std::fs::write(&parent_policy, json!({"schema": "rge-asset-policy/0.1", "allow_licenses": []}).to_string())?;
        let r_parent = hot.reload_from_disk()?;
        assert_eq!(r_parent.tier, RebuildTier::TerrainCached);
        assert!(r_parent.changed_fields.iter().any(|f| f == "asset_policy"), "{:?}", r_parent.changed_fields);
        assert_eq!(hot.bundle.stats["asset_resolution"]["allow_licenses"], json!([]));

        // 3. Create child policy overriding grandparent order -> triggers rebuild and applies override.
        std::fs::write(&child_policy, json!({"schema": "rge-asset-policy/0.1", "order": ["procedural"]}).to_string())?;
        let r_child = hot.reload_from_disk()?;
        assert_eq!(r_child.tier, RebuildTier::TerrainCached);
        assert!(r_child.changed_fields.iter().any(|f| f == "asset_policy"), "{:?}", r_child.changed_fields);
        assert_eq!(hot.bundle.stats["asset_resolution"]["order"], json!(["procedural"]));
        assert_eq!(hot.bundle.stats["asset_resolution"]["policy_files"].as_array().unwrap().len(), 3);

        // 4. Delete child policy -> triggers rebuild and restores grandparent order.
        std::fs::remove_file(&child_policy)?;
        let r_del = hot.reload_from_disk()?;
        assert_eq!(r_del.tier, RebuildTier::TerrainCached);
        assert!(r_del.changed_fields.iter().any(|f| f == "asset_policy"), "{:?}", r_del.changed_fields);
        assert_eq!(hot.bundle.stats["asset_resolution"]["order"], json!(["scanned", "generated", "procedural"]));
        Ok(())
    }

    #[test]
    fn gpu_scatter_uniform_hot_edit_matches_cold_build_bit_for_bit() -> Result<()> {
        let mut base = sample_world();
        base.gpu_scatter = Some(agf_assets::world::GpuScatterDesc {
            enabled: true,
            region_m: Some([-40.0, -40.0, 40.0, 40.0]),
            ..Default::default()
        });
        let mut hot = HotWorld::from_desc(base, ".", None)?;
        assert!(hot.bundle.world.outdoor.gpu_grass.is_some());
        assert!(hot.bundle.world.outdoor.grass.is_empty());

        // Uniform-tier edits to density, colour (hue_bias), flowers, falloff & seed must NOT rebuild
        // the world and must match a fresh cold build bit-for-bit.
        let rep = hot.apply_merge_patch(json!({
            "gpu_scatter": {
                "density_per_m2": 18.0,
                "hue_bias": 0.12,
                "flowers": 0.20,
                "fade_m": 32.0,
                "radius_m": 90.0,
                "seed": 123
            }
        }))?;
        assert_eq!(rep.tier, RebuildTier::UniformOnly);
        let cold = world_builder::build_world(hot.bundle.desc.clone(), None)?;
        assert_eq!(
            world_digest(&hot.bundle.world)["all"],
            world_digest(&cold.world)["all"],
            "uniform-tier gpu_scatter hot-edit must match cold build bit-for-bit"
        );

        // Toggling gpu_scatter.enabled off triggers a structural rebuild and matches cold build.
        let rep_off = hot.set_path("gpu_scatter.enabled", json!(false))?;
        assert_eq!(rep_off.tier, RebuildTier::TerrainCached);
        assert!(hot.bundle.world.outdoor.gpu_grass.is_none());
        let cold_off = world_builder::build_world(hot.bundle.desc.clone(), None)?;
        assert_eq!(
            world_digest(&hot.bundle.world)["all"],
            world_digest(&cold_off.world)["all"],
            "structural gpu_scatter toggle must match cold build bit-for-bit"
        );
        Ok(())
    }

    #[test]
    fn day_cycle_edit_is_uniform_only() -> Result<()> {
        let base_json = json!({
            "schema": "agf-world/0.1",
            "id": "day-cycle-hot-test",
            "terrain": { "size_m": 128, "resolution": 65, "seed": 7 },
            "sky": { "preset": "day" }
        });
        let desc = agf_assets::world::load_world_bytes(&serde_json::to_vec(&base_json)?)?;
        let mut hot = HotWorld::from_desc(desc, Path::new("."), None)?;
        assert_eq!(hot.bundle.world.time_of_day, TimeOfDay::Daylight);
        assert!(hot.bundle.world.outdoor.sky.is_night_default());

        let rep = hot.apply_merge_patch(json!({
            "day_cycle": {
                "enabled": true,
                "start_hour": 22.5,
                "day_length_s": 180.0,
                "moon_phase": 0.5,
                "star_intensity": 1.1
            }
        }))?;
        assert_eq!(rep.tier, RebuildTier::UniformOnly);
        assert_eq!(hot.bundle.world.time_of_day, TimeOfDay::Night);
        assert!((hot.bundle.world.hour - 22.5).abs() < 1e-4);
        assert!(hot.bundle.world.outdoor.sky.night_factor > 0.95);
        assert_eq!(hot.bundle.world.day_cycle.day_length_s, 180.0);
        Ok(())
    }
}
