//! Offline scene-quality gate for the outdoor village (`agf scene-gate`).
//!
//! Renders the fixed hero cameras of the Rivervale scene without UI at a fixed resolution and
//! records per-pass GPU timings. The rendered frames are compared by a reviewer (agent or human)
//! against `docs/research/reference/target-reference.png` with the rubric in
//! `docs/12-agent-creative-pipeline.md`; this tool only produces the evidence, it does not score.
use crate::outdoor_world::{self, RivervaleWorld, TimeOfDay};
use agf_core::{
    Mode,
    camera::{Focus, Pose},
};
use agf_render::{AutoExposure, DepthOfField, Renderer, Temporal, TemporalBackend};
use anyhow::{Context, Result, bail};
use glam::Vec3;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

/// A fixed gate camera. `eye`/`target` are world meters; `None` heights snap to terrain + offset.
#[derive(Clone, Debug)]
pub struct GateCamera {
    pub name: &'static str,
    pub time: TimeOfDay,
    /// Optional continuous 24h clock hour (used when `world.day_cycle.enabled` is true).
    pub hour: Option<f32>,
    pub eye: [f32; 3],
    pub target: [f32; 3],
    pub fov_y_rad: f32,
    /// Eye-level hero shots are the primary quality evidence; elevated shots are legacy coverage.
    pub hero: bool,
    /// Per-shot grade (post chain): exposure bias in EV and an optional 3D LUT file.
    pub exposure_bias_ev: f32,
    pub lut: Option<PathBuf>,
    pub lut_strength: f32,
    /// Composition lint evaluated on the captured frame (docs/08 §8.3k).
    pub composition: Option<agf_assets::composition::CompositionDesc>,
    /// Physically based depth of field from the camera's lens data (`None` = pinhole).
    pub dof: Option<DepthOfField>,
    /// Follow an actor (orbit / chase); `eye`/`target` are recomputed per frame.
    pub rig: Option<agf_assets::world_cinematic::CameraRigDesc>,
    /// Per-shot light rig (docs/08 §8.3c): the shot's sun is solved relative to this camera.
    pub light_rig: Option<agf_assets::light_rig::LightRigDesc>,
}

impl GateCamera {
    fn plain(
        name: &'static str,
        time: TimeOfDay,
        eye: [f32; 3],
        target: [f32; 3],
        fov_y_rad: f32,
        hero: bool,
    ) -> Self {
        Self {
            name,
            time,
            hour: None,
            eye,
            target,
            fov_y_rad,
            hero,
            exposure_bias_ev: 0.0,
            lut: None,
            lut_strength: 1.0,
            composition: None,
            dof: None,
            rig: None,
            light_rig: None,
        }
    }

    /// Resolve a following rig against the world's actors at time `t` (no-op without a rig or
    /// when the actor is missing). A chase rig avoids occluders: when the line of sight to the
    /// actor is blocked anywhere in a +-1.5 s window, the eye rises smoothly by up to 30 m
    /// (by the blocked share of the window), so the camera clears roofs and towers without
    /// jumping between frames.
    pub fn at_time(&self, world: &RivervaleWorld, t: f32, aspect: f32) -> GateCamera {
        let mut c = self.clone();
        if let Some(rig) = &self.rig
            && let Some(a) = world.actors.iter().find(|a| a.id == rig.actor)
        {
            let at = |s: f64| {
                let centre = if rig.kind == "chase" {
                    a.camera_centre(s as f32)
                } else {
                    a.centre(s as f32)
                };
                centre.map(f64::from)
            };
            let clouds = world.clouds;
            let occluded = |s: f64, eye: [f64; 3], subject: [f64; 3]| {
                clouds.active()
                    && clouds.optical_depth_cpu(Vec3::from(eye.map(|v| v as f32)), Vec3::from(subject.map(|v| v as f32)), s as f32, 24) > 1.0
            };
            let frame = agf_assets::world_cinematic::RigFrame {
                fov_y_rad: c.fov_y_rad as f64,
                aspect: aspect as f64,
                subject_radius_m: a.radius() as f64,
                actor_at: &at,
                occluded: &occluded,
            };
            if let Ok((eye, target)) = rig.pose(t as f64, &frame) {
                let mut eye = Vec3::from(eye.map(|v| v as f32));
                if rig.kind == "chase" {
                    let mut blocked = 0.0;
                    let n = 7;
                    for k in 0..n {
                        let s = t + (k as f32 / (n - 1) as f32 - 0.5) * 3.0;
                        if let Ok((e, _)) = rig.pose(s as f64, &frame) {
                            let e = Vec3::from(e.map(|v| v as f32));
                            if subject_visible(world, a, e, s) < 0.6 {
                                blocked += 1.0;
                            }
                        }
                    }
                    eye.y += 30.0 * blocked / n as f32;
                }
                c.eye = eye.to_array();
                c.target = target.map(|v| v as f32);
                if let Some(d) = c.dof.as_mut() {
                    d.focus_distance_m = Vec3::from(c.eye).distance(Vec3::from(c.target));
                }
            }
        }
        c
    }
}

/// Share (0..1) of sight lines from `eye` to the actor's body (centre and four points around
/// it, at its current pose) that no other scene shape's world-space box blocks.
pub fn subject_visible(world: &RivervaleWorld, actor: &crate::actors::ActorInstance, eye: Vec3, t: f32) -> f32 {
    let m = actor.camera_transform(t);
    let Some(own) = world.scene.shapes.get(actor.shape_index) else { return 1.0 };
    let (lo, hi) = (Vec3::from(own.min), Vec3::from(own.max));
    let c = (lo + hi) * 0.5;
    let h = (hi - lo) * 0.3;
    let pts = [c, c + Vec3::X * h.x, c - Vec3::X * h.x, c + Vec3::Z * h.z, c + Vec3::Y * h.y];
    let shape_box = |sh: &agf_core::Shape| -> (Vec3, Vec3) {
        let mm = sh.placement.model;
        let (a, b) = (Vec3::from(sh.min), Vec3::from(sh.max));
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for i in 0..8 {
            let p = Vec3::new(if i & 1 == 0 { a.x } else { b.x }, if i & 2 == 0 { a.y } else { b.y }, if i & 4 == 0 { a.z } else { b.z });
            let w = mm.transform_point3(p);
            lo = lo.min(w);
            hi = hi.max(w);
        }
        (lo, hi)
    };
    let hits = |from: Vec3, to: Vec3| -> bool {
        let d = to - from;
        let len = d.length();
        if len < 1e-3 {
            return false;
        }
        let dir = d / len;
        // Stop short of the subject so its own neighbourhood (perch roof) does not count.
        let reach = (len - 4.0).max(0.0);
        world.scene.shapes.iter().enumerate().any(|(i, sh)| {
            if i == actor.shape_index || sh.placement.mesh.is_none() {
                return false;
            }
            let (lo, hi) = shape_box(sh);
            let inv = Vec3::ONE / dir;
            let (t1, t2) = ((lo - from) * inv, (hi - from) * inv);
            let tmin = t1.min(t2).max_element().max(0.0);
            let tmax = t1.max(t2).min_element().min(reach);
            tmin <= tmax
        })
    };
    let clear = pts.iter().filter(|p| !hits(eye, m.transform_point3(**p))).count();
    clear as f32 / pts.len() as f32
}

fn ground(x: f32, z: f32) -> f32 {
    outdoor_world::height_at(x, z).max(outdoor_world::WATER_LEVEL)
}

/// The gate camera set: 5 legacy elevated views plus 3 eye-level hero shots modelled on the
/// three panels of the target reference (alley, castle over water, lakeside cottages).
pub fn cameras() -> Vec<GateCamera> {
    let eye_at = |x: f32, z: f32, up: f32| [x, ground(x, z) + up, z];
    vec![
        GateCamera::plain(
            "overview_day",
            TimeOfDay::Daylight,
            [-6.2, 12.25, 52.8],
            [2.0, 5.0, 2.0],
            0.68,
            false,
        ),
        GateCamera::plain(
            "overview_golden",
            TimeOfDay::GoldenHour,
            [-6.2, 12.25, 52.8],
            [2.0, 5.0, 2.0],
            0.68,
            false,
        ),
        GateCamera::plain(
            "lakeside_high",
            TimeOfDay::Daylight,
            [6.0, 9.0, 34.0],
            [-11.0, 2.0, 16.0],
            0.68,
            false,
        ),
        GateCamera::plain(
            "village_high",
            TimeOfDay::Daylight,
            [-4.0, 13.0, 24.0],
            [-19.0, 2.5, 10.0],
            0.68,
            false,
        ),
        GateCamera::plain(
            "castle_high",
            TimeOfDay::Daylight,
            [6.0, 16.0, 14.0],
            [33.0, 9.0, -17.0],
            0.68,
            false,
        ),
        GateCamera::plain(
            "hero_alley",
            TimeOfDay::GoldenHour,
            eye_at(-12.6, 9.6, 1.65),
            [-21.0, ground(-21.0, 11.5) + 3.2, 11.5],
            0.80,
            true,
        ),
        GateCamera::plain(
            "hero_castle",
            TimeOfDay::GoldenHour,
            eye_at(4.0, 6.0, 2.2),
            [34.0, 11.5, -18.5],
            0.62,
            true,
        ),
        GateCamera::plain(
            "hero_lakeside",
            TimeOfDay::Daylight,
            [3.0, 1.15, 30.0],
            [-12.0, 2.4, 16.0],
            0.70,
            true,
        ),
    ]
}

/// Default camera table, resolved relative to the tool root.
pub fn default_cameras_path() -> PathBuf {
    agf_assets::tools_root().join("examples/scene-gate/rivervale.cameras.json")
}

/// Load the gate cameras from a JSON array. `eye[1] == null` snaps to terrain (clamped to the
/// water level) plus `eye_height_m`.
pub fn load_cameras(path: &std::path::Path) -> Result<Vec<GateCamera>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading cameras file {}", path.display()))?;
    let rows: Value = serde_json::from_str(&text)
        .with_context(|| format!("parsing cameras file {}", path.display()))?;
    let rows = rows.as_array().context("cameras file must be a JSON array")?;
    let base = path.parent().unwrap_or(Path::new("."));
    rows.iter()
        .map(|r| {
            let name = r["name"].as_str().context("camera name")?.to_owned();
            let time = match r["time_of_day"].as_str().unwrap_or("") {
                "day" => TimeOfDay::Daylight,
                "golden" => TimeOfDay::GoldenHour,
                "night" | "midnight" | "starlight" | "moonlit" => TimeOfDay::Night,
                "dawn" => TimeOfDay::MistyDawn,
                other => bail!("camera {name}: unknown time_of_day `{other}`"),
            };
            let num = |v: &Value, what: &str| -> Result<f32> {
                v.as_f64().map(|f| f as f32).with_context(|| format!("camera {name}: {what} must be a number"))
            };
            let eye = &r["eye"];
            let (x, z) = (num(&eye[0], "eye.x")?, num(&eye[2], "eye.z")?);
            let y = if eye[1].is_null() {
                ground(x, z) + num(&r["eye_height_m"], "eye_height_m")?
            } else {
                num(&eye[1], "eye.y")?
            };
            let t = &r["target"];
            Ok(GateCamera {
                name: Box::leak(name.clone().into_boxed_str()),
                time,
                hour: r["hour"].as_f64().map(|h| h as f32),
                eye: [x, y, z],
                target: [num(&t[0], "target.x")?, num(&t[1], "target.y")?, num(&t[2], "target.z")?],
                fov_y_rad: num(&r["fov_deg"], "fov_deg")?.to_radians(),
                hero: r["hero"].as_bool().unwrap_or(false),
                exposure_bias_ev: r["exposure_bias_ev"].as_f64().unwrap_or(0.0) as f32,
                lut: r["lut"].as_str().map(|p| base.join(p)),
                lut_strength: r["lut_strength"].as_f64().unwrap_or(1.0) as f32,
                composition: match r.get("composition") {
                    Some(c) => Some(serde_json::from_value(c.clone()).with_context(|| format!("camera {name}: composition"))?),
                    None => None,
                },
                dof: None,
                rig: None,
                light_rig: match r.get("light_rig") {
                    Some(v) => Some(serde_json::from_value(v.clone()).with_context(|| format!("camera {name}: light_rig"))?),
                    None => None,
                },
            })
        })
        .collect()
}

impl GateCamera {
    /// Apply this camera's time of day (or exact continuous 24h hour when set) to `world`.
    pub fn apply_time_to(&self, world: &mut RivervaleWorld) {
        if let Some(h) = self.hour {
            if !world.continuous_clock || (world.hour - h.rem_euclid(24.0)).abs() > 1e-4 {
                world.set_hour(h);
            }
        } else if world.time_of_day != self.time || world.continuous_clock {
            world.set_time_of_day(self.time);
        }
    }

    pub fn pose(&self) -> Pose {
        self.pose_range(0.1, 600.0)
    }

    /// Pose with explicit clip planes (worlds with a far ring need a ~30 km far plane; see
    /// docs/08 §8.3a on depth precision).
    pub fn pose_range(&self, near: f32, far: f32) -> Pose {
        let eye = Vec3::from(self.eye);
        let target = Vec3::from(self.target);
        let offset = eye - target;
        let distance = offset.length().max(0.5);
        let dir = offset / distance;
        let pitch = -dir.y.clamp(-1.0, 1.0).asin();
        let yaw = (-dir.x).atan2(-dir.z);
        let mut pose = outdoor_world::default_pose();
        pose.focus = Focus {
            u: target.x,
            v: target.z,
            h: target.y,
        };
        pose.distance = distance;
        pose.yaw_rad = yaw;
        pose.pitch_rad = pitch;
        pose.fov_y_rad = self.fov_y_rad;
        pose.near = near;
        pose.far = far;
        pose
    }
}

pub(crate) struct SceneGateArgs {
    pub(crate) out: PathBuf,
    pub(crate) size: [u32; 2],
    pub(crate) only: Vec<String>,
    pub(crate) profile_frames: usize,
    pub(crate) profile_cams: Vec<String>,
    pub(crate) profile_cams_explicit: bool,
    pub(crate) time_s: f32,
    /// `Renderer::profile_skip` mask applied to the captured frames (A/B evidence, default 0).
    pub(crate) skip: u16,
    /// `Renderer::surface_profile_skip` mask for the captures (1 decals, 2 weathering; A/B shots).
    pub(crate) surface_skip: u8,
    /// Profile only `full` plus the surface ablations (decals, weathering), interleaved.
    pub(crate) surface_ablation: bool,
    pub(crate) cameras: Option<PathBuf>,
    /// Build from an `agf-world/0.1` file instead of the legacy village builder.
    pub(crate) world: Option<PathBuf>,
    /// Optional resident session TCP address (`--session 127.0.0.1:PORT`).
    pub(crate) session: Option<String>,
    /// Temporal backend override (`off`, `wgsl`, `metalfx`, `dlss`); default from the world file.
    pub(crate) temporal: Option<String>,
    /// Render scale override (fraction or percent).
    pub(crate) render_scale: Option<f32>,
    /// Frames drawn before each capture so temporal history converges.
    pub(crate) warmup: Option<usize>,
    pub(crate) samples: u32,
    pub(crate) foliage: agf_render::FoliageOptions,
    pub(crate) probe_foliage_coverage: bool,
    pub(crate) auto_exposure: Option<bool>,
    /// Apply the per-camera grade (exposure bias + LUT) from the camera data.
    pub(crate) grade: bool,
    /// After each still, capture this many consecutive animated frames into `seq/`.
    pub(crate) sequence: usize,
    pub(crate) sequence_dt: f32,
    /// Profile only the full frame (skip the per-component ablations).
    pub(crate) no_ablation: bool,
    /// Add the chunked-terrain ablations (far ring, near field, prepass, shadows, flat shading).
    pub(crate) terrain_ablation: bool,
    /// Add the trees ablation (frame without any tree shape) and tree instance/card counts.
    pub(crate) tree_ablation: bool,
    /// Add the forest ablations (near tier, impostor tier, canopy) and per-tier counts.
    pub(crate) forest_ablation: bool,
    /// Measure the forest-coverage gate per shot (bare forest-biome ground fraction).
    pub(crate) forest_coverage: bool,
    /// Object ids removed in the `objects` ablation (an id also matches its `id#k` instances).
    pub(crate) object_ablation: Vec<String>,
    /// Interleaved profiling rounds per configuration.
    pub(crate) profile_rounds: usize,
    /// Evaluate camera `composition` lints on the captured frames (default on).
    pub(crate) composition: bool,
    /// Write each shot's probe-state counts to `<out>/<camera>.gi-probes.json`.
    pub(crate) gi_dump: bool,
    /// Override the world file's `gi.enabled` (`--gi on|off`).
    pub(crate) gi: Option<bool>,
    /// Overlay a cloud layer (`clouds` JSON, same shape as the world-file section) for A/B.
    pub(crate) clouds: Option<PathBuf>,
    /// Lighting calibration (grey / white / chrome balls at the subject) and the lighting lint
    /// on hero shots (`--calibrate on`, default off); `--calibrate all` also on non-hero shots.
    pub(crate) calibrate: bool,
    pub(crate) calibrate_all: bool,
    /// Lighting lint thresholds (default `examples/lighting/daylight.lint.json`).
    pub(crate) lighting_lint: Option<PathBuf>,
    /// Blender bridge export per shot (`<dir>/<shot>/scene.glb`, `view.json`, engine linear frames).
    pub(crate) blender_export: Option<PathBuf>,
    /// Render mode override (`--mode textured|massing`, or `--massing`): in massing mode all
    /// materials are overridden to one flat grey and material / texel lints are not run.
    pub(crate) massing: Option<bool>,
    /// Linear reflectance override (0..1) for the flat grey material in massing mode.
    pub(crate) massing_grey: Option<f32>,
    /// Optional cardinal season override (`spring` | `summer` | `autumn` | `winter`) for quick proofs.
    pub(crate) season: Option<agf_core::season::Season>,
}

pub(crate) fn parse_args(args: &[String]) -> Result<SceneGateArgs> {
    let mut a = SceneGateArgs {
        out: PathBuf::from("docs/research/renders/latest"),
        size: [2560, 1440],
        only: Vec::new(),
        profile_frames: 180,
        profile_cams: vec!["overview_day".into(), "hero_alley".into(), "hero_lakeside".into()],
        profile_cams_explicit: false,
        time_s: 4.0,
        skip: 0,
        surface_skip: 0,
        surface_ablation: false,
        cameras: None,
        world: None,
        session: None,
        temporal: None,
        render_scale: None,
        warmup: None,
        samples: 4,
        foliage: Default::default(),
        probe_foliage_coverage: false,
        auto_exposure: None,
        grade: true,
        sequence: 0,
        sequence_dt: 1.0 / 30.0,
        no_ablation: false,
        terrain_ablation: false,
        tree_ablation: false,
        forest_ablation: false,
        forest_coverage: false,
        object_ablation: Vec::new(),
        profile_rounds: 5,
        composition: true,
        gi_dump: false,
        gi: None,
        clouds: None,
        calibrate: false,
        calibrate_all: false,
        lighting_lint: None,
        blender_export: None,
        massing: None,
        massing_grey: None,
        season: None,
    };
    let on_off = |v: String| -> Result<bool> {
        match v.as_str() {
            "on" => Ok(true),
            "off" => Ok(false),
            other => bail!("expected on|off, got `{other}`"),
        }
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut next = || it.next().cloned().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--out" => a.out = PathBuf::from(next()?),
            "--size" => {
                let v = next()?;
                let (w, h) = v.split_once('x').context("--size WxH")?;
                a.size = [w.parse()?, h.parse()?];
            }
            "--only" => a.only = next()?.split(',').map(str::to_owned).collect(),
            "--profile-frames" => a.profile_frames = next()?.parse()?,
            "--profile-cams" => {
                a.profile_cams = next()?.split(',').map(str::to_owned).collect();
                a.profile_cams_explicit = true;
            }
            "--time-s" => a.time_s = next()?.parse()?,
            "--cameras" => a.cameras = Some(PathBuf::from(next()?)),
            "--world" => a.world = Some(PathBuf::from(next()?)),
            "--session" | "--resident-session" => a.session = Some(next()?),
            "--skip" => a.skip = next()?.parse()?,
            "--surface-skip" => a.surface_skip = next()?.parse()?,
            "--surface-ablation" => a.surface_ablation = true,
            "--temporal" => a.temporal = Some(next()?),
            "--render-scale" => {
                let v: f32 = next()?.parse()?;
                a.render_scale = Some(if v > 1.0 { v / 100.0 } else { v });
            }
            "--warmup" => a.warmup = Some(next()?.parse()?),
            "--samples" => a.samples = next()?.parse()?,
            "--stable-foliage" => a.foliage.stable_foliage = true,
            "--foliage-coverage-mips" => a.foliage.coverage_mips = true,
            "--probe-foliage-coverage" => a.probe_foliage_coverage = true,
            "--auto-exposure" => a.auto_exposure = Some(on_off(next()?)?),
            "--grade" => a.grade = on_off(next()?)?,
            "--sequence" => a.sequence = next()?.parse()?,
            "--sequence-dt" => a.sequence_dt = next()?.parse()?,
            "--no-ablation" => a.no_ablation = true,
            "--terrain-ablation" => a.terrain_ablation = true,
            "--tree-ablation" => a.tree_ablation = true,
            "--forest-ablation" => a.forest_ablation = true,
            "--forest-coverage" => a.forest_coverage = true,
            "--object-ablation" => a.object_ablation = next()?.split(',').map(str::to_owned).collect(),
            "--profile-rounds" => a.profile_rounds = next()?.parse::<usize>()?.max(1),
            "--composition" => a.composition = on_off(next()?)?,
            "--gi-dump" => a.gi_dump = true,
            "--gi" => a.gi = Some(on_off(next()?)?),
            "--clouds" => a.clouds = Some(PathBuf::from(next()?)),
            "--lighting-lint" => a.lighting_lint = Some(PathBuf::from(next()?)),
            "--blender-export" => a.blender_export = Some(PathBuf::from(next()?)),
            "--massing" => a.massing = Some(true),
            "--season" => {
                let raw = next()?;
                a.season = Some(
                    agf_core::season::Season::parse(&raw)
                        .with_context(|| format!("--season spring|summer|autumn|winter, got `{raw}`"))?,
                );
            }
            "--massing-grey" => {
                let v: f32 = next()?.parse()?;
                anyhow::ensure!((0.02..=0.98).contains(&v), "--massing-grey must be in 0.02..=0.98, got {v}");
                a.massing_grey = Some(v);
            }
            "--mode" => match next()?.as_str() {
                "textured" => a.massing = Some(false),
                "massing" => a.massing = Some(true),
                other => bail!("--mode textured|massing, got `{other}`"),
            },
            "--calibrate" => match next()?.as_str() {
                "on" => a.calibrate = true,
                "off" => a.calibrate = false,
                "all" => (a.calibrate, a.calibrate_all) = (true, true),
                other => bail!("--calibrate on|off|all, got `{other}`"),
            },
            other => bail!("unknown scene-gate argument `{other}`"),
        }
    }
    if a.probe_foliage_coverage {
        anyhow::ensure!(a.session.is_none(), "--probe-foliage-coverage is offline-only");
        validate_foliage_probe(&a, a.temporal.as_deref().is_some_and(|v| v != "off"))?;
    }
    Ok(a)
}

fn validate_foliage_probe(a: &SceneGateArgs, temporal_enabled: bool) -> Result<()> {
    anyhow::ensure!(
        !temporal_enabled && a.profile_frames == 0 && a.sequence == 0 && a.skip & 32 == 0,
        "--probe-foliage-coverage requires TAA off, post enabled and still-only capture"
    );
    Ok(())
}

/// Temporal stage, warm-up count and auto exposure from the world file's `render` section with
/// command-line overrides. Off unless the data or the command line asks for it.
fn render_settings(
    a: &SceneGateArgs,
    desc: Option<&agf_assets::world::RenderDesc>,
    clouds: bool,
) -> Result<(Temporal, usize, AutoExposure)> {
    let td = desc.and_then(|r| r.temporal.as_ref());
    let backend = a
        .temporal
        .clone()
        .or_else(|| td.and_then(|t| t.backend.clone()))
        .unwrap_or_else(|| "off".into());
    let mut temporal = Temporal::default();
    if backend != "off" {
        temporal.enabled = true;
        temporal.backend = TemporalBackend::parse(&backend)
            .with_context(|| format!("unknown temporal backend `{backend}`"))?;
    }
    if let Some(t) = td {
        if let Some(v) = t.render_scale {
            temporal.render_scale = v as f32;
        }
        if let Some(v) = t.sharpness {
            temporal.sharpness = v as f32;
        }
        if let Some(v) = t.history_blend {
            temporal.history_blend = v as f32;
        }
    }
    if let Some(v) = a.render_scale {
        temporal.render_scale = v;
    }
    let warmup = a
        .warmup
        .or_else(|| td.and_then(|t| t.warmup_frames.map(|v| v as usize)))
        // The cloud layer accumulates over frames too (ADR-025): stills need a warm-up.
        .unwrap_or(if temporal.enabled || clouds { 32 } else { 0 });
    let mut auto = crate::shot_look::auto_exposure(desc.and_then(|r| r.auto_exposure.as_ref()));
    if let Some(on) = a.auto_exposure {
        auto.enabled = on;
    }
    // Offline captures are single deterministic frames: converge exposure instantly.
    auto.instant = true;
    Ok((temporal, warmup, auto))
}

pub(crate) fn apply_world(renderer: &mut Renderer, world: &RivervaleWorld) {
    renderer.set_clouds(world.clouds);
    renderer.set_cloud_occluders(&world.actor_spheres());
    renderer.set_outdoor(Some(std::sync::Arc::clone(&world.outdoor)));
    renderer.set_surface(world.surface.clone());
    renderer.environment = Some(world.environment);
    renderer.clear_rgba = [0.02, 0.03, 0.05, 1.0];
    renderer.set_lighting_ext(world.lighting_ext.clone());
    renderer.set_season(world.season);
    renderer.set_soft_shadows(world.look.as_ref().map(|l| l.soft_shadows).unwrap_or_default());
    renderer.set_post_fx(world.post_fx);
    renderer.set_vfx(world.base_vfx.clone());
    renderer.set_world_particles(world.particles.clone());
}

fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Steady-state GPU-bound frame time: `frames` animated frames submitted back to back with one
/// wait at the end (keeps the GPU clocked up; per-frame waits let Apple GPUs down-clock).
fn throughput_ms(renderer: &mut Renderer, scene: &agf_core::Scene, frames: usize, t0: f32) -> Result<f64> {
    let size = renderer.size;
    let draw = |r: &mut Renderer, i: usize| {
        r.time_seconds = t0 + i as f32 / 60.0;
        r.draw(scene, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None)
    };
    for i in 0..8 {
        draw(renderer, i)?;
    }
    let warm = draw(renderer, 8)?;
    renderer.gpu.wait(warm)?;
    let start = std::time::Instant::now();
    let mut last = None;
    for i in 0..frames {
        last = Some(draw(renderer, 9 + i)?);
    }
    if let Some(t) = last {
        renderer.gpu.wait(t)?;
    }
    Ok(start.elapsed().as_secs_f64() * 1000.0 / frames.max(1) as f64)
}

/// Full-frame time plus each component's marginal cost by ablation (`full - frame without it`),
/// interleaved over `rounds` so thermal/clock drift hits every configuration equally.
/// `terrain` adds the chunked-terrain ablations (`Renderer::terrain_profile_skip`).
fn profile(
    renderer: &mut Renderer,
    world: &RivervaleWorld,
    frames: usize,
    t0: f32,
    ablate: bool,
    terrain: bool,
    surface: bool,
    trees: bool,
    forest: bool,
    objects: &[String],
    rounds: usize,
) -> Result<Value> {
    // `objects` ablation: the same frame without the named objects (e.g. the buildings).
    let no_objects = (!objects.is_empty()).then(|| {
        let hit = |o: &str| objects.iter().any(|id| o == id || o.strip_prefix(id.as_str()).is_some_and(|r| r.starts_with('#')));
        let keep: Vec<agf_core::Shape> = world.scene.shapes.iter().filter(|s| !s.object.as_deref().is_some_and(hit)).cloned().collect();
        let removed = world.scene.shapes.len() - keep.len();
        (agf_core::Scene { shapes: Arc::from(keep), ..world.scene.clone() }, removed)
    });
    // `trees` ablation: the same frame with every tree shape removed (P-8 cost table).
    let no_trees = trees.then(|| tree_free_scene(world));
    // (profile_skip, terrain_profile_skip, surface_profile_skip, name)
    const PARTS: [(u16, u16, u8, &str); 12] = [
        (0, 0, 0, "full"),
        (1, 0, 0, "shadow"),
        (2, 0, 0, "sky+terrain"),
        (4, 0, 0, "models"),
        (8, 0, 0, "grass"),
        (16, 0, 0, "water+vfx"),
        (32, 0, 0, "post"),
        (64, 0, 0, "prepass+gtao+contact"),
        (128, 0, 0, "sky_ibl"),
        (256, 0, 0, "gi_probes"),
        (512, 0, 0, "clouds"),
        (1024, 0, 0, "dof"),
    ];
    const TERRAIN_PARTS: [(u16, u16, u8, &str); 10] = [
        (0, agf_render::TERRAIN_SKIP_FAR, 0, "terrain:far_ring_main"),
        (0, agf_render::TERRAIN_SKIP_NEAR, 0, "terrain:near_field_main"),
        (0, agf_render::TERRAIN_SKIP_PREPASS, 0, "terrain:prepass"),
        (0, agf_render::TERRAIN_SKIP_FAR_PREPASS, 0, "terrain:far_ring_prepass"),
        (0, agf_render::TERRAIN_SKIP_SHADOW, 0, "terrain:shadow"),
        (0, agf_render::TERRAIN_SKIP_FAR_SHADOW, 0, "terrain:far_ring_shadow"),
        (0, agf_render::TERRAIN_FLAT_SHADING, 0, "terrain:layered_shading"),
        (0, agf_render::TERRAIN_NO_NOISE, 0, "terrain:shading_noise"),
        (0, agf_render::TERRAIN_NO_LAYER_TEXTURES, 0, "terrain:shading_layer_textures"),
        (0, agf_render::TERRAIN_SIMPLE_LIGHTING, 0, "terrain:shading_lighting"),
    ];
    // Surface (§8.3e): decals = tile pass + main-pass lookups (+ the prepass when nothing else
    // needs it); weathering = material terms (+ cavity in the GTAO pass); both together.
    const SURFACE_PARTS: [(u16, u16, u8, &str); 3] = [
        (0, 0, 1, "surface:decals"),
        (0, 0, 2, "surface:weathering"),
        (0, 0, 3, "surface:decals+weathering"),
    ];
    let mut parts: Vec<(u16, u16, u8, &str)> = if ablate && !surface { PARTS.to_vec() } else { PARTS[..1].to_vec() };
    if terrain {
        parts.extend_from_slice(&TERRAIN_PARTS);
    }
    if surface {
        parts.extend_from_slice(&SURFACE_PARTS);
    }
    if no_trees.is_some() {
        parts.push((0, 0, 0, "trees"));
    }
    // Forest tiers (P-14): the near tier is the shape tail `update_lod` appended last.
    let forest_near = world.forest_shapes;
    let no_forest_near = (forest && world.forest.is_some()).then(|| {
        let n = world.scene.shapes.len() - forest_near;
        agf_core::Scene { shapes: Arc::from(world.scene.shapes[..n].to_vec()), ..world.scene.clone() }
    });
    if no_forest_near.is_some() {
        parts.push((0, 0, 0, "forest:near_tier"));
        parts.push((0, agf_render::TERRAIN_SKIP_FOREST_IMPOSTORS, 0, "forest:impostor_tier"));
        parts.push((0, agf_render::TERRAIN_SKIP_CANOPY, 0, "forest:canopy"));
        parts.push((0, agf_render::TERRAIN_SKIP_FOREST_IMPOSTORS | agf_render::TERRAIN_SKIP_CANOPY, 0, "forest:far_vegetation"));
    }
    if no_objects.is_some() {
        parts.push((0, 0, 0, "objects"));
    }
    // Amortised probe bake: the same frame while the probes are re-traced continuously (an added
    // cost, reported separately as `gi_bake_amortized_ms`).
    let gi_on = renderer.gi_stats().is_some();
    if ablate && gi_on {
        parts.push((0, 0, 0, GI_BAKE_PART));
    }
    let mut samples = vec![Vec::new(); parts.len()];
    for _ in 0..rounds {
        for (i, (bit, tbit, sbit, name)) in parts.iter().enumerate() {
            renderer.profile_skip = *bit;
            renderer.terrain_profile_skip = *tbit;
            renderer.surface_profile_skip = *sbit;
            let scene = match (&no_trees, &no_objects, *name) {
                (Some((s, _)), _, "trees") => s,
                (_, Some((s, _)), "objects") => s,
                _ if *name == "forest:near_tier" => no_forest_near.as_ref().unwrap_or(&world.scene),
                _ => &world.scene,
            };
            renderer.set_gi_continuous(*name == GI_BAKE_PART);
            samples[i].push(throughput_ms(renderer, scene, frames, t0)?);
            renderer.set_gi_continuous(false);
        }
    }
    renderer.profile_skip = 0;
    renderer.terrain_profile_skip = 0;
    renderer.surface_profile_skip = 0;
    // Marginals use the per-configuration minimum: the least-disturbed run (other GPU clients,
    // clock ramps) is the most repeatable estimate of a component's own cost.
    let med: Vec<f64> = samples.iter_mut().map(|v| median(v)).collect();
    let best: Vec<f64> = samples.iter().map(|v| v.iter().copied().fold(f64::INFINITY, f64::min)).collect();
    let round3 = |v: f64| (v * 1000.0).round() / 1000.0;
    let mut marginal = serde_json::Map::new();
    let mut marginal_median = serde_json::Map::new();
    let mut gi_bake = Value::Null;
    for (i, (_, _, _, name)) in parts.iter().enumerate().skip(1) {
        if *name == GI_BAKE_PART {
            gi_bake = json!({"best": round3(best[i] - best[0]), "median": round3(med[i] - med[0])});
            continue;
        }
        marginal.insert((*name).into(), json!(round3(best[0] - best[i])));
        marginal_median.insert((*name).into(), json!(round3(med[0] - med[i])));
    }
    let spread: Vec<f64> = samples[0].iter().map(|v| round3(*v)).collect();
    let stats = renderer.terrain_chunk_stats().map(|s| {
        json!({
            "near": s.near,
            "far": s.far,
            "cut": s.cut,
            "shadow": s.shadow,
            "draw_calls": s.draw_calls,
        })
    });
    Ok(json!({
        "frame_ms_median": round3(med[0]),
        "frame_ms_best": round3(best[0]),
        "fps_median": (1000.0 / med[0]).round(),
        "full_frame_samples_ms": spread,
        "marginal_ms_by_ablation": marginal,
        "marginal_ms_by_ablation_median": marginal_median,
        "rounds": rounds,
        "terrain_chunks": stats,
        "gi_bake_amortized_ms": gi_bake,
        "tree_counts": no_trees.as_ref().map(|(_, c)| c.clone()),
        "forest": world.forest.as_ref().map(|f| json!({
            "tiers": f.counts(),
            "near_tier_shapes": forest_near,
            "impostor_tier": renderer.forest_stats().map(|s| json!({
                "tiles": s.tiles, "tiles_visible": s.tiles_visible, "instances": s.instances,
                "instances_drawn": s.instances_drawn, "draws": s.draws, "shadow_instances": s.shadow_instances,
            })),
        })),
        "object_ablation": no_objects.as_ref().map(|(_, n)| json!({"ids": objects, "shapes_removed": n})),
    }))
}

const GI_BAKE_PART: &str = "gi_bake_amortized";

/// Probe volume summary for gate.json (what was baked, not what was asked for).
fn gi_json(renderer: &Renderer) -> Value {
    let Some(s) = renderer.gi_stats() else {
        return Value::Null;
    };
    let g = renderer.gi_settings();
    json!({
        "probes": s.probes,
        "cascades": s.cascades.iter().map(|c| json!({"spacing_m": c.spacing_m, "dims": c.dims})).collect::<Vec<_>>(),
        "voxel_boxes": s.voxel_boxes.iter().map(|b| json!({"min": b.min, "voxel_m": b.voxel_m, "dims": b.dims})).collect::<Vec<_>>(),
        "gpu_mib": (s.gpu_bytes as f64 / 1048576.0 * 10.0).round() / 10.0,
        "rays_per_probe": g.rays_per_probe,
        "bounces": g.bounces,
        "probes_per_frame": g.probes_per_frame,
        "voxel_shapes": s.voxel_shapes,
    })
}

pub(crate) fn save_jpeg(renderer: &Renderer, path: &Path) -> Result<()> {
    save_jpeg_quality(renderer, path, 92)
}

pub(crate) fn save_jpeg_quality(renderer: &Renderer, path: &Path, quality: u8) -> Result<()> {
    let save_png = std::env::var("AGF_CAPTURE_PNG").is_ok_and(|v| v == "1");
    save_jpeg_with_png(renderer, path, quality, save_png)
}

pub(crate) fn save_jpeg_with_png(
    renderer: &Renderer,
    path: &Path,
    quality: u8,
    save_png: bool,
) -> Result<()> {
    write_capture(renderer.capture()?, path, quality, save_png)
}

fn write_capture(cap: agf_render::Capture, path: &Path, quality: u8, save_png: bool) -> Result<()> {
    let rgb = image::RgbaImage::from_raw(cap.size[0], cap.size[1], cap.pixels)
        .context("capture size mismatch")?;
    let rgb = image::DynamicImage::ImageRgba8(rgb).to_rgb8();
    // `AGF_CAPTURE_PNG=1` (or `png: true` in resident scene_gate): also a lossless PNG next to
    // the JPEG (pixel comparisons such as FXC/DXC or resident vs fresh parity, docs/09 start-up).
    if save_png {
        rgb.save_with_format(path.with_extension("png"), image::ImageFormat::Png)?;
    }
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, quality).encode_image(&rgb)?;
    Ok(())
}

/// Snapshot only after the first still's readback, before lint and later captures.
fn first_readback_gpu_profile(renderer: &Renderer, camera: &str, foliage_lighting: bool) -> Value {
    let counts = agf_render::pipeline_creations();
    let allocator = renderer.gpu.device.generate_allocator_report();
    json!({
        "sample": "after_first_capture_readback",
        "camera": camera,
        "foliage_lighting_enabled": foliage_lighting,
        "pipeline_creations": {
            "scope": "agf-render process-wide wgpu creation calls",
            "render": counts.render,
            "compute": counts.compute,
            "total": counts.render + counts.compute,
        },
        "allocator": allocator.map(|r| json!({
            "total_allocated_bytes": r.total_allocated_bytes,
            "total_reserved_bytes": r.total_reserved_bytes,
        })),
    })
}

pub(crate) struct LoadedSceneInput<'a> {
    pub args: &'a SceneGateArgs,
    pub renderer: &'a mut Renderer,
    pub adapter: &'a wgpu::AdapterInfo,
    pub world: &'a mut RivervaleWorld,
    pub materials: Option<&'a mut crate::world_hot::MaterialEdits>,
    pub cameras: Vec<GateCamera>,
    pub scene_id: String,
    pub world_stats: Value,
    pub clip: (f32, f32),
    pub render_desc: Option<&'a agf_assets::world::RenderDesc>,
    pub gi_settings: agf_render::GiSettings,
    pub world_kf: Option<[f64; 2]>,
    pub luts: &'a mut crate::shot_look::Luts,
    pub build_ms: f64,
    pub save_png: bool,
    pub release_ticket_after: bool,
    pub effective_massing: Option<(f32, f32)>,
}

/// Shared deterministic `scene-gate` rendering core used by both fresh `agf scene-gate` and
/// `ResidentSession::scene_gate` so resident vs fresh captures produce identical pixels and reports.
pub(crate) fn render_loaded_world(inp: LoadedSceneInput<'_>) -> Result<Value> {
    let a = inp.args;
    let renderer = inp.renderer;
    let adapter = inp.adapter;
    let world = inp.world;
    let mut materials = inp.materials;
    let cameras = inp.cameras;
    let scene_id = inp.scene_id;
    let world_stats = inp.world_stats;
    let clip = inp.clip;
    let render_desc = inp.render_desc;
    let mut gi_settings = inp.gi_settings;
    let world_kf = inp.world_kf;
    let luts = inp.luts;
    let build_ms = inp.build_ms;
    let save_png = inp.save_png;
    let effective_massing = inp.effective_massing;
    let massing_active = effective_massing.is_some();

    std::fs::create_dir_all(&a.out)?;
    let saved_override_clouds = if let Some(p) = &a.clouds {
        let prev = world.clouds;
        let desc: agf_assets::world_cinematic::CloudsDesc = serde_json::from_slice(
            &std::fs::read(p).with_context(|| format!("read {}", p.display()))?,
        )
        .with_context(|| format!("parse clouds {}", p.display()))?;
        desc.validate()?;
        world.clouds = crate::world_builder::cloud_layer(&desc)?;
        Some(prev)
    } else {
        None
    };

    // Reset per-camera LOD eye and skip masks so resident reuse starts from the exact same state
    // as a freshly constructed world & renderer.
    world.scatter_eye_reset();
    renderer.profile_skip = 0;
    renderer.surface_profile_skip = 0;
    renderer.terrain_profile_skip = 0;

    let (temporal, warmup, auto_exposure) =
        render_settings(a, render_desc, world.clouds.active())?;
    if a.probe_foliage_coverage {
        anyhow::ensure!(inp.release_ticket_after, "--probe-foliage-coverage is offline-only");
        validate_foliage_probe(a, temporal.enabled)?;
    }
    renderer.set_temporal(temporal);
    renderer.set_auto_exposure(auto_exposure);
    renderer.set_smaa(crate::shot_look::smaa_preset(
        render_desc.and_then(|r| r.smaa.as_deref()),
    )?);
    renderer.set_upscale(crate::shot_look::upscale_config(
        render_desc.and_then(|r| r.upscale.as_ref()),
    )?);
    let shadow_desc = render_desc.as_ref().and_then(|r| r.shadows.as_ref());
    renderer.set_soft_shadows(crate::world_builder::soft_shadows_from_desc(shadow_desc));
    if let Some(on) = a.gi {
        gi_settings.enabled = on;
    }
    renderer.set_gi(gi_settings);
    let lint_cfg = match &a.lighting_lint {
        Some(p) => crate::lighting_lint::load(p)?,
        None => crate::lighting_lint::daylight(),
    };
    let exposure_desc = render_desc.and_then(|r| r.auto_exposure.clone());
    let exposure_target = exposure_desc.as_ref().and_then(|e| e.target_display);
    let mut shots = Vec::new();
    let mut timings = serde_json::Map::new();
    let mut temporal_status = Value::Null;
    let mut first_readback_profile = None;
    let mut first_frame_s: Option<f64> = None;
    let mut first_frame_done_s = 0.0;
    let mut later_shot_s: Vec<f64> = Vec::new();
    if let Some(s) = a.season {
        world.season_particles = true;
        world.set_season(s);
    }
    for cam in cameras {
        if !a.only.is_empty() && !a.only.iter().any(|n| n == cam.name) {
            continue;
        }
        cam.apply_time_to(world);
        world.animate(a.time_s);
        let shot_start = std::time::Instant::now();
        let first_shot = first_frame_s.is_none();
        let mut ph = agf_core::timing::Phases::new(if first_shot { "frame 0" } else { "frame: later shot" });
        ph.next("lod + apply world");
        let cam = cam.at_time(world, a.time_s, a.size[0] as f32 / a.size[1] as f32);
        // Per-shot light rig: solve this shot's sun relative to the camera (restored below).
        let saved_look = world.look.clone();
        let saved_clouds = world.clouds;
        let shot_rig = match (&cam.light_rig, &world.look) {
            (Some(rig), Some(look)) => {
                let sun = agf_assets::light_rig::solve([cam.eye[0] as f64, cam.eye[2] as f64], [cam.target[0] as f64, cam.target[2] as f64], rig)
                    .with_context(|| format!("camera {}: light_rig needs a horizontal view", cam.name))?;
                let mut look = look.clone();
                look.set_rig(sun, rig);
                look.sun_preset = None;
                world.look = Some(look);
                world.set_time_of_day(cam.time);
                if rig.subject_in_sun {
                    let toward = Vec3::from(sun.toward().map(|v| v as f32));
                    let r = rig.subject_radius_m.unwrap_or(25.0) as f32;
                    if let Some((dt, off, _)) = crate::world_builder::cloud_gap_offset(&world.clouds, Vec3::from(cam.target), r, toward, a.time_s) {
                        eprintln!("scene-gate: {}: clouds drifted {dt:.0} s along the wind (light_rig.subject_in_sun)", cam.name);
                        world.clouds.field_offset_m = off;
                    }
                }
                true
            }
            _ => false,
        };
        let light = light_json(world, &cam);
        world.update_lod(glam::Vec3::from(cam.eye));
        crate::world_builder::apply_shadow_realism_overrides(
            shadow_desc,
            &mut world.lighting_ext.atmosphere.realism,
        );
        if let Some(materials) = materials.as_deref_mut() {
            materials.flush(renderer, &world.scene, true)?;
        }
        apply_world(renderer, world);
        // Exposure and grade from the same data as the play window (shot_look.rs).
        // Massing mode keeps flat neutral grey without camera LUT colour grading.
        let use_grade = a.grade && !massing_active;
        let grade = crate::shot_look::grade_for(Some(&cam), use_grade, luts)?;
        {
            let l = grade.lut.as_deref().map(|l| (l, grade.lut_strength));
            // Incident reference from the key that lights this shot and the declared key-to-fill.
            let kf = cam.light_rig.as_ref().and_then(|r| r.key_to_fill).or(world_kf).map_or(lint_cfg.key_to_fill, |b| [b[0] as f32, b[1] as f32]);
            let grey = crate::shot_look::incident_grey(world.environment.illuminance, 0.5 * (kf[0] + kf[1]), &world.post_fx);
            renderer.set_auto_exposure(crate::shot_look::exposure_for_view(auto_exposure, exposure_desc.as_ref(), &world.post_fx, l, Some((grey, lint_cfg.grey_target))));
        }
        let shot_grade = grade.clone();
        renderer.set_grade(grade);
        renderer.set_depth_of_field(cam.dof.unwrap_or_default());
        renderer.time_seconds = a.time_s;
        if let Some(system) = &world.particles {
            system.lock().unwrap().reset();
        }
        renderer.camera = Some(cam.pose_range(clip.0, clip.1).camera(Mode::Diorama, a.size));
        renderer.profile_skip = a.skip;
        let full = [0, 0, a.size[0], a.size[1]];
        // Deterministic capture: bake the probe volume to convergence for this scene and sun.
        ph.next("gi converge");
        let gi_bake = renderer.gi_converge(&world.scene, Mode::Diorama, full, 400)?;
        if a.gi_dump
            && let Some(states) = renderer.gi_probe_states()?
        {
            let count = |v: f32| states.iter().filter(|s| s[3] == v).count();
            let moved = states.iter().filter(|s| s[3] == 1.0 && (s[0] != 0.0 || s[1] != 0.0 || s[2] != 0.0)).count();
            let report = json!({"probes": states.len(), "valid": count(1.0), "inside": count(2.0), "unbaked": count(0.0), "valid_relocated": moved});
            std::fs::write(a.out.join(format!("{}.gi-probes.json", cam.name)), serde_json::to_vec_pretty(&report)?)?;
        }
        renderer.surface_profile_skip = a.surface_skip;
        // New shot: drop the temporal history, then let it converge on the static frame.
        renderer.reset_temporal_history();
        ph.next("warm-up draws");
        for _ in 0..warmup {
            renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
        }
        ph.next("draw + wait");
        let ticket = renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
        renderer.gpu.wait(ticket)?;
        ph.end();
        if first_shot {
            first_frame_s = Some(shot_start.elapsed().as_secs_f64());
            first_frame_done_s = agf_core::timing::now_s();
        } else {
            later_shot_s.push(shot_start.elapsed().as_secs_f64());
        }
        // JPEG q92 keeps eight 2560x1440 frames per round around 10 MB in docs/research/renders.
        let path = a.out.join(format!("{}.jpg", cam.name));
        if first_shot {
            let cap = renderer.capture()?;
            first_readback_profile = Some(first_readback_gpu_profile(
                renderer,
                cam.name,
                world.lighting_ext.atmosphere.foliage_lighting.enabled,
            ));
            write_capture(cap, &path, 92, save_png)?;
        } else {
            save_jpeg_with_png(renderer, &path, 92, save_png)?;
        }
        let frame_stats = if a.calibrate && !massing_active {
            let cap = renderer.capture()?;
            Some(crate::lighting_lint::frame_stats(&cap.pixels, cap.size, cap.stride, lint_cfg.black_level))
        } else {
            None
        };
        let exposure = if auto_exposure.enabled {
            let [factor, avg] = renderer.read_exposure()?;
            json!({"factor": factor, "average_luminance": avg, "key": renderer.auto_exposure().key})
        } else {
            Value::Null
        };
        let decal_overlap = if let Some(ov) = renderer.read_decal_overlap()? {
            json!({
                "visible_decals": ov.visible_decals,
                "tile_max": ov.tile_max,
                "tile_mean": (ov.tile_mean * 100.0).round() / 100.0,
                "pixel_max": ov.pixel_max,
                "pixel_mean_all": (ov.pixel_mean_all * 1000.0).round() / 1000.0,
                "pixel_mean_covered": (ov.pixel_mean_covered * 1000.0).round() / 1000.0,
                "covered_fraction": (ov.covered_fraction * 10000.0).round() / 10000.0,
            })
        } else {
            Value::Null
        };
        if let Some(st) = renderer.temporal_status() {
            temporal_status = temporal_json(st);
        }
        // Composition lint on this frame (before anything else redraws it).
        let composition = match (&cam.composition, a.composition) {
            (Some(desc), true) => crate::composition_gate::evaluate(renderer, world, &cam, desc, clip, a.size, &a.out)?,
            (Some(_), false) => json!({"status": "not_run", "reason": "--composition off"}),
            (None, _) => Value::Null,
        };
        let mut sequence = Vec::new();
        if a.sequence > 0 {
            let dir = a.out.join("seq");
            std::fs::create_dir_all(&dir)?;
            for i in 1..=a.sequence {
                let t = a.time_s + i as f32 * a.sequence_dt;
                world.animate(t);
                renderer.time_seconds = t;
                let ticket = renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
                renderer.gpu.wait(ticket)?;
                let p = dir.join(format!("{}_{i:02}.jpg", cam.name));
                save_jpeg_with_png(renderer, &p, 92, save_png)?;
                sequence.push(p.strip_prefix(&a.out).unwrap_or(&p).display().to_string());
            }
            world.animate(a.time_s);
            renderer.time_seconds = a.time_s;
        }
        let lighting = match (a.calibrate && !massing_active, cam.hero || a.calibrate_all) {
            (true, true) => crate::lighting_lint::calibrate(renderer, world, &cam, clip, a.size, &a.out, &lint_cfg, frame_stats)?,
            _ => Value::Null,
        };
        let blender = match &a.blender_export {
            Some(dir) => {
                let auto = exposure.get("factor").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                crate::blender_export::export_shot(renderer, world, &cam, clip, a.size, &shot_grade, auto, &lighting, &path, &dir.join(cam.name))?
            }
            None => Value::Null,
        };
        renderer.profile_skip = 0;
        renderer.surface_profile_skip = 0;
        let coverage = if a.forest_coverage && world.forest.is_some() {
            Some(forest_coverage(renderer, world, &cam, full, warmup, &a.out)?)
        } else {
            None
        };
        if a.profile_frames > 0 && a.profile_cams.iter().any(|n| n == cam.name) {
            let t = profile(
                renderer,
                world,
                a.profile_frames,
                a.time_s,
                !a.no_ablation,
                a.terrain_ablation,
                a.surface_ablation,
                a.tree_ablation,
                a.forest_ablation,
                &a.object_ablation,
                a.profile_rounds,
            )?;
            timings.insert(cam.name.into(), t);
        }
        shots.push(json!({
            "name": cam.name,
            "hero": cam.hero,
            "time_of_day": format!("{:?}", cam.time),
            "eye": cam.eye,
            "target": cam.target,
            "fov_y_rad": cam.fov_y_rad,
            "blender_export": blender,
            "image": path.file_name().map(|f| f.to_string_lossy().into_owned()),
            "grade": {
                "agx_look": crate::shot_look::agx_look_json(&world.post_fx),
                "exposure_bias_ev": if use_grade { cam.exposure_bias_ev } else { 0.0 },
                "lut": cam.lut.as_ref().filter(|_| use_grade).map(|p| p.display().to_string()),
                "lut_strength": cam.lut_strength,
            },
            "subject_framing": cam.rig.as_ref().and_then(|rig| {
                let actor = world.actors.iter().find(|x| x.id == rig.actor)?;
                let c = Vec3::from(actor.centre(a.time_s));
                let d = c.distance(Vec3::from(cam.eye)).max(1e-3);
                let ang = 2.0 * (actor.radius() / d).min(1.0).asin();
                let fov_h = 2.0 * ((cam.fov_y_rad * 0.5).tan() * a.size[0] as f32 / a.size[1] as f32).atan();
                Some(json!({"actor": rig.actor, "distance_m": d, "subject_width_fraction": ang / fov_h, "safe_frame": rig.safe_frame}))
            }),
            "depth_of_field": cam.dof.map(|d| json!({"focal_length_mm": d.focal_length_mm, "aperture_f": d.aperture_f, "focus_distance_m": d.focus_distance_m, "sensor_height_mm": d.sensor_height_mm})),
            "auto_exposure": exposure,
            "light": light,
            "lighting": lighting,
            "decal_overlap": decal_overlap,
            "forest_coverage": coverage,
            "sequence": sequence,
            "composition": composition,
            "gi_bake": gi_bake.map(|b| json!({
                "frames": b.frames, "wall_ms": (b.wall_ms * 10.0).round() / 10.0,
                "frame_ms_after": (b.frame_ms_after * 100.0).round() / 100.0,
                "bake_ms_estimate": (b.bake_ms() * 10.0).round() / 10.0,
                "probes_traced": b.probes_traced, "voxelizations": b.voxelizations,
            })),
        }));
        if a.probe_foliage_coverage {
            capture_foliage_probe(renderer, world, &cam, full, a)?;
        }
        if shot_rig {
            world.clouds = saved_clouds;
            world.look = saved_look;
            world.set_time_of_day(cam.time);
        }
    }
    if let Some(prev) = saved_override_clouds {
        world.clouds = prev;
    }
    renderer.profile_skip = 0;
    renderer.surface_profile_skip = 0;
    renderer.terrain_profile_skip = 0;

    let msaa = format!("{}x MSAA", a.samples);
    let temporal_label = if !temporal.enabled {
        "no temporal AA".to_owned()
    } else if temporal.scale() < 1.0 {
        format!("TAAU {:.0}%", temporal.scale() * 100.0)
    } else {
        "TAA 100%".to_owned()
    };
    let rock_albedo = match world.outdoor.terrain_layers.as_deref() {
        Some(layers) if layers.bedrock && !massing_active && layers.albedo.len() == 5 => {
            crate::lighting_lint::rock_albedo_check(&layers.albedo[4].rgba, lint_cfg.rock_mean_luminance)
        }
        Some(_) => json!({"status": "not_run", "reason": "terrain:bedrock off"}),
        None => json!({"status": "not_run", "reason": "no scanned terrain layers"}),
    };
    // Flush any lazy Vulkan pipeline cache entries before recording startup report & releasing GPU.
    renderer.gpu.save_pipeline_cache();
    let report = json!({
        "tool": "agf scene-gate",
        "mode": if massing_active { "massing" } else { "textured" },
        "massing": effective_massing.map(|(grey, roughness)| json!({
            "enabled": true,
            "grey": (grey as f64 * 1000.0).round() / 1000.0,
            "roughness": (roughness as f64 * 1000.0).round() / 1000.0,
            "material_lints": "not_run",
            "texel_lints": "not_run",
        })),
        "scene": scene_id,
        "world_file": a.world.as_ref().map(|p| p.display().to_string()),
        "world": world_stats,
        "rock_albedo": rock_albedo,
        "clip_planes_m": [clip.0, clip.1],
        "size": a.size,
        "capture_skip_mask": a.skip,
        "stable_foliage": a.foliage.stable_foliage,
        "foliage_coverage_mips": a.foliage.coverage_mips,
        "foliage_coverage_probe_scale": a.probe_foliage_coverage.then_some(FOLIAGE_PROBE_SCALE),
        "capture_surface_skip_mask": a.surface_skip,
        "render_profile": format!("standard_v1 ({msaa}, {temporal_label})"),
        "execution_path": "optimized",
        "temporal": {
            "enabled": temporal.enabled,
            "requested_backend": temporal.backend.name(),
            "render_scale": temporal.scale(),
            "sharpness": temporal.sharpness,
            "history_blend": temporal.history_blend,
            "warmup_frames": warmup,
            "status": temporal_status,
        },
        "clouds": {"enabled": world.clouds.active(), "bottom_m": world.clouds.bottom_m, "top_m": world.clouds.top_m, "coverage": world.clouds.coverage, "march_scale": world.clouds.march_scale},
        "msaa_samples": a.samples,
        "auto_exposure": {
            "enabled": auto_exposure.enabled,
            "key": auto_exposure.key,
            "target_display": exposure_target,
            "low_fraction": auto_exposure.low_fraction,
            "high_fraction": auto_exposure.high_fraction,
            "min_ev": auto_exposure.min_ev,
            "max_ev": auto_exposure.max_ev,
            "instant": auto_exposure.instant,
        },
        "build_profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "build": agf_core::build_stamp::json(),
        "adapter": {"name": adapter.name, "backend": format!("{:?}", adapter.backend), "driver": adapter.driver_info},
        "gpu_profile": first_readback_profile,
        "world_build_ms": (build_ms * 10.0).round() / 10.0,
        "startup": crate::startup::report(first_frame_done_s, first_frame_s.unwrap_or(0.0), &later_shot_s),
        "shape_count": world.scene.shapes.len(),
        "grass_instances": world.outdoor.grass.len(),
        "terrain_triangles": world.outdoor.terrain_indices.len() / 3,
        "gi": gi_json(renderer),
        "timing_note": "frame_ms = steady-state throughput of back-to-back scene frames (shadow..post, no UI; temporal resolve included when enabled), median (and best) of 5 interleaved rounds of N frames; marginal cost = best full frame minus best frame with that component skipped. Pass timestamps are not used for attribution because Apple TBDR overlaps passes and per-frame waits down-clock the GPU. Ablation noise is roughly +-0.3 ms.",
        "shots": shots,
        "timings": timings,
    });
    if inp.release_ticket_after {
        // Last readback is done: give the GPU ticket back before writing reports.
        agf_render::gpu_ticket::release();
    }
    std::fs::write(a.out.join("gate.json"), serde_json::to_vec_pretty(&report)?)?;
    Ok(report)
}

/// Entry point for `agf scene-gate [--out DIR] [--size WxH] [--only a,b] [--profile-frames N]
/// [--skip MASK] [--cameras PATH] [--world PATH] [--temporal off|wgsl|metalfx|dlss]
/// [--render-scale S] [--warmup N] [--samples 1|4] [--auto-exposure on|off] [--grade on|off]
/// [--sequence N] [--sequence-dt S] [--no-ablation] [--terrain-ablation] [--tree-ablation]
/// [--profile-rounds N] [--surface-skip MASK] [--surface-ablation] [--session ADDR]
/// [--stable-foliage] [--foliage-coverage-mips] [--probe-foliage-coverage]`
/// (MASK = `Renderer::profile_skip` bits applied to the
/// captures, for A/B shots). With `--world` the scene, cameras (unless `--cameras` is given),
/// lighting and render settings come from the world file; without it the legacy village
/// builder is used so earlier rounds stay comparable.
pub fn run(args: &[String]) -> Result<Value> {
    let a = parse_args(args)?;
    std::fs::create_dir_all(&a.out)?;
    // Overlap startup off-lane, but don't acquire a shared GPU ticket while the CPU builds the world.
    let renderer_job = (!agf_render::gpu_ticket::configured())
        .then(|| crate::startup::spawn_renderer_with_foliage(a.size, a.samples, a.foliage));
    let build_start = std::time::Instant::now();
    let mut gi_settings = agf_render::GiSettings::default();
    let mut world_kf: Option<[f64; 2]> = None;
    let build_opts = crate::world_builder::BuildOptions {
        massing: a.massing,
        massing_grey: a.massing_grey,
        massing_roughness: None,
    };
    let (mut world, cameras, scene_id, world_stats, clip, render_desc, effective_massing) = match &a.world {
        Some(path) => {
            let bundle = crate::world_builder::build_world_file_with(path, None, build_opts)?;
            let cameras = match &a.cameras {
                Some(p) => load_cameras(p)?,
                None => crate::world_builder::world_cameras(&bundle),
            };
            let clip = crate::world_builder::clip_planes(&bundle);
            for d in &bundle.diagnostics {
                eprintln!("scene-gate: world: {d}");
            }
            let render = bundle.desc.render.clone();
            let eff_massing = crate::world_builder::resolve_massing(&bundle.desc, build_opts);
            world_kf = bundle.desc.sky.as_ref().and_then(|s| s.light_rig.as_ref()).and_then(|r| r.rig.key_to_fill);
            gi_settings = bundle.gi.clone();
            (bundle.world, cameras, bundle.desc.id.clone(), bundle.stats, clip, render, eff_massing)
        }
        None => {
            let cameras = load_cameras(a.cameras.as_deref().unwrap_or(&default_cameras_path()))?;
            let mut world = outdoor_world::build_rivervale_world(TimeOfDay::Daylight)?;
            let eff_massing = if a.massing == Some(true) {
                let g = a.massing_grey.unwrap_or(agf_assets::world::DEFAULT_MASSING_GREY as f32);
                let r = agf_assets::world::DEFAULT_MASSING_ROUGHNESS as f32;
                crate::world_builder::apply_massing_materials(&mut world, g, r);
                Some((g, r))
            } else {
                None
            };
            (world, cameras, "rivervale_village".to_owned(), Value::Null, (0.1, 600.0), None, eff_massing)
        }
    };
    let build_ms = build_start.elapsed().as_secs_f64() * 1000.0;
    let renderer_job = renderer_job.unwrap_or_else(|| crate::startup::spawn_renderer_with_foliage(a.size, a.samples, a.foliage));
    let (adapter, mut renderer) = crate::startup::join_renderer(renderer_job)?;
    let mut luts = crate::shot_look::Luts::default();
    let save_png = std::env::var("AGF_CAPTURE_PNG").is_ok_and(|v| v == "1");
    render_loaded_world(LoadedSceneInput {
        args: &a,
        renderer: &mut renderer,
        adapter: &adapter,
        world: &mut world,
        materials: None,
        cameras,
        scene_id,
        world_stats,
        clip,
        render_desc: render_desc.as_ref(),
        gi_settings,
        world_kf,
        luts: &mut luts,
        build_ms,
        save_png,
        release_ticket_after: true,
        effective_massing,
    })
}

const FOLIAGE_PROBE_SCALE: f32 = 0.125;

fn capture_foliage_probe(
    renderer: &mut Renderer,
    world: &RivervaleWorld,
    cam: &GateCamera,
    full: [u32; 4],
    a: &SceneGateArgs,
) -> Result<()> {
    let post = renderer.post_fx();
    let exposure = renderer.auto_exposure();
    let dof = renderer.depth_of_field();
    let grade = renderer.grade().clone();
    let skips = (renderer.profile_skip, renderer.surface_profile_skip);
    let mut linear = post;
    linear.enabled = true;
    linear.exposure = 1.0;
    renderer.set_post_fx(linear);
    renderer.set_auto_exposure(Default::default());
    renderer.set_depth_of_field(Default::default());
    renderer.set_grade(Default::default());
    renderer.profile_skip = a.skip;
    renderer.surface_profile_skip = a.surface_skip;
    renderer.lighting_probe_scale = FOLIAGE_PROBE_SCALE;
    let result = (|| -> Result<()> {
        for (white, suffix) in [(false, "black"), (true, "white")] {
            renderer.foliage_coverage_probe = Some(white);
            let ticket = renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
            renderer.gpu.wait(ticket)?;
            renderer.capture()?.save(&a.out.join(format!("{}.foliage-{suffix}.png", cam.name)))?;
        }
        Ok(())
    })();
    renderer.foliage_coverage_probe = None;
    renderer.lighting_probe_scale = 0.0;
    renderer.set_post_fx(post);
    renderer.set_grade(grade);
    (renderer.profile_skip, renderer.surface_profile_skip) = skips;
    renderer.set_auto_exposure(exposure);
    renderer.set_depth_of_field(dof);
    result
}

#[test]
fn foliage_coverage_probe_requires_offline_stills() {
    let parse = |args: &[&str]| parse_args(&args.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>());
    assert_eq!(parse(&[]).unwrap().foliage, Default::default());
    let valid = parse(&["--probe-foliage-coverage", "--profile-frames", "0"]).unwrap();
    assert!(validate_foliage_probe(&valid, true).is_err()); // TAA inherited from the world.
    for (flag, value) in [("--sequence", "1"), ("--skip", "32"), ("--temporal", "wgsl"), ("--session", "local")] {
        assert!(parse(&["--probe-foliage-coverage", "--profile-frames", "0", flag, value]).is_err());
    }
    assert!(parse(&["--probe-foliage-coverage"]).is_err()); // Default profiling is on.
}

/// Forest-coverage gate (P-14) for the current shot: the share of forest-biome land pixels that
/// read as bare ground. Two debug frames (terrain shows forest-biome ground magenta when bare,
/// yellow under canopy): with both tree tiers, and without them (the denominator: all
/// forest-biome land in view). Trees only cover ground, so `bare(with trees) / land(without)`.
fn forest_coverage(
    renderer: &mut Renderer,
    world: &mut RivervaleWorld,
    cam: &GateCamera,
    full: [u32; 4],
    warmup: usize,
    out: &Path,
) -> Result<Value> {
    let forest = Arc::clone(world.forest.as_ref().unwrap());
    let eye = glam::Vec3::from(cam.eye);
    let frame = |renderer: &mut Renderer, world: &RivervaleWorld, name: &str| -> Result<[usize; 3]> {
        renderer.terrain_profile_skip = agf_render::TERRAIN_FOREST_DEBUG;
        apply_world(renderer, world);
        renderer.reset_temporal_history();
        for _ in 0..warmup.min(8) {
            renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
        }
        let ticket = renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
        renderer.gpu.wait(ticket)?;
        let cap = renderer.capture()?;
        renderer.terrain_profile_skip = 0;
        let mut n = [0usize; 3];
        for p in cap.pixels.chunks_exact(4) {
            let [r, g, b] = [p[0] as f32, p[1] as f32, p[2] as f32];
            if r > 40.0 && b > 40.0 && g < 0.5 * r.min(b) && (r - b).abs() < 0.35 * r.max(b) {
                n[0] += 1; // bare forest-biome ground
            } else if r > 40.0 && g > 40.0 && b < 0.5 * r.min(g) && (r - g).abs() < 0.35 * r.max(g) {
                n[1] += 1; // canopy
            } else {
                n[2] += 1;
            }
        }
        let img = image::RgbaImage::from_raw(cap.size[0], cap.size[1], cap.pixels).context("capture size")?;
        image::DynamicImage::ImageRgba8(img).to_rgb8().save(out.join(format!("{}.{name}.png", cam.name)))?;
        Ok(n)
    };
    let with_trees = frame(renderer, world, "forest-debug")?;
    forest.set_trees_visible(false);
    world.scatter_eye_reset();
    world.update_lod(eye);
    let without = frame(renderer, world, "forest-debug-notrees");
    forest.set_trees_visible(true);
    world.scatter_eye_reset();
    world.update_lod(eye);
    apply_world(renderer, world);
    let without = without?;
    let land = without[0] + without[1];
    let total = (full[2] * full[3]) as f64;
    Ok(json!({
        "bare_fraction": if land > 0 { with_trees[0] as f64 / land as f64 } else { 0.0 },
        "forest_land_fraction_of_frame": land as f64 / total,
        "bare_pixels_with_trees": with_trees[0],
        "forest_land_pixels": land,
        "bare_pixels_without_trees": without[0],
        "note": "magenta = forest-biome ground (mask density >= 0.3) without canopy, yellow = under canopy; bare_fraction = magenta with both tree tiers / (magenta + yellow) without them",
    }))
}

/// Where this shot's sun sits relative to its camera (rig terms, docs/08 §8.3c) and the key
/// colour actually used.
fn light_json(world: &RivervaleWorld, cam: &GateCamera) -> Value {
    let env = world.environment;
    let sun = agf_assets::light_rig::SolvedSun { azimuth_deg: (env.azimuth as f64).to_degrees(), elevation_deg: -(env.elevation as f64).to_degrees() };
    let rel = agf_assets::light_rig::describe([cam.eye[0] as f64, cam.eye[2] as f64], [cam.target[0] as f64, cam.target[2] as f64], sun);
    let mut c = world.lighting_ext.atmosphere.sun_color;
    // Physically based atmosphere (docs/08 §8.3o): the sun's colour and ground illuminance come
    // from its transmittance at this camera (same CPU function the renderer uses).
    let sc = world.lighting_ext.atmosphere.scattering;
    let atmosphere = sc.enabled.then(|| {
        let s = sc.sun(env.sun_dir(), env.illuminance, cam.eye[1]);
        c = s.color;
        json!({
            "transmittance": s.transmittance,
            "sun_color": s.color,
            "sun_cct_k": agf_assets::light_rig::linear_rgb_to_cct(s.color.map(f64::from)).map(|k| k.round()),
            "sun_top_of_atmosphere_lux": s.toa_engine * 10_000.0,
            "sun_ground_lux": s.ground_engine * 10_000.0,
            "sun_illuminance_at": format!("{:?}", sc.sun_reference),
        })
    });
    let hdri = world.look.as_ref().and_then(|l| l.sky_hdri.as_ref()).map(|h| {
        let active = world.outdoor.sky_hdri.as_ref();
        let eff_tint = active.map_or(h.hdri.ambient_tint, |a| a.ambient_tint);
        let eff_cct = agf_assets::light_rig::linear_rgb_to_cct(eff_tint.map(f64::from));
        json!({
            "preset": h.preset,
            "path": h.path,
            "size": [h.hdri.width, h.hdri.height],
            "hdri_sun_azimuth_deg": (h.analysis.sun_azimuth_deg * 10.0).round() / 10.0,
            "hdri_sun_elevation_deg": (h.analysis.sun_elevation_deg * 10.0).round() / 10.0,
            "world_yaw_deg": active.map(|a| (a.yaw_rad.to_degrees() as f64 * 10.0).round() / 10.0),
            "align_sun": h.align_sun,
            "radiance_scale": active.map(|a| a.radiance_scale),
            "upper_hemi_mean_rgb": h.analysis.upper_hemi_mean_rgb,
            "upper_hemi_mean_luminance": h.analysis.upper_hemi_mean_luminance,
            "upper_hemi_median_luminance": h.analysis.upper_hemi_median_luminance,
            "raw_sky_ambient_tint": h.analysis.sky_ambient_tint,
            "raw_sky_ambient_cct_k": h.analysis.sky_ambient_cct_k.map(|k| k.round()),
            "ambient_tint_strength": h.ambient_tint_strength,
            "sky_ambient_tint": eff_tint,
            "sky_ambient_cct_k": eff_cct.map(|k| k.round()),
            "ambient_tint_enabled": active.is_some_and(|a| a.ambient_tint_enabled),
            "replace_clouds": h.replace_clouds,
        })
    });
    json!({
        "atmosphere": atmosphere,
        "hdri": hdri,
        "sun_azimuth_deg": (sun.azimuth_deg.rem_euclid(360.0) * 10.0).round() / 10.0,
        "sun_elevation_deg": (sun.elevation_deg * 10.0).round() / 10.0,
        "key_azimuth_deg": rel.map(|r| (r.0 * 10.0).round() / 10.0),
        "rig": cam.light_rig.as_ref().map(|r| serde_json::to_value(r).unwrap_or(Value::Null)),
        "sun_illuminance": env.illuminance,
        "sun_color": c,
        "sun_cct_k": agf_assets::light_rig::linear_rgb_to_cct(c.map(f64::from)).map(|k| k.round()),
    })
}

/// Execution-path record of the temporal stage (what actually ran).
fn temporal_json(s: &agf_render::TemporalStatus) -> Value {
    json!({
        "requested_backend": s.requested.name(),
        "backend": s.backend.name(),
        "fallback_reason": s.fallback_reason,
        "render_scale": s.render_scale,
        "render_size": s.render_size,
        "output_size": s.output_size,
        "msaa_samples": s.msaa_samples,
        "hashed_alpha": s.hashed_alpha,
        "mip_bias": s.mip_bias,
        "jitter_phases": s.jitter_phases,
        "history_frames_at_capture": s.history_frames,
    })
}

/// The world's scene without tree shapes (legacy village trees in `tree_range`, growth-tree
/// LODs and impostors), plus per-LOD instance and card counts of the removed trees.
fn tree_free_scene(world: &RivervaleWorld) -> (agf_core::Scene, Value) {
    let mut lod_of: HashMap<usize, (usize, usize)> = HashMap::new();
    for sp in crate::tree_species::built_species().into_iter().chain(crate::scanned_trees::built()) {
        for v in &sp.variants {
            for (l, m) in v.lods.iter().enumerate() {
                let cards = if l < 3 { v.stats[l].cards } else { 1 };
                lod_of.insert(Arc::as_ptr(m) as usize, (l, cards));
            }
        }
    }
    let mut instances = [0usize; 5];
    let mut cards = [0usize; 5];
    let mut keep = Vec::with_capacity(world.scene.shapes.len());
    for (i, s) in world.scene.shapes.iter().enumerate() {
        if world.tree_range.contains(&i) {
            instances[4] += 1;
            continue;
        }
        if let Some(m) = &s.placement.mesh
            && let Some((l, c)) = lod_of.get(&(Arc::as_ptr(m) as usize))
        {
            instances[*l] += 1;
            cards[*l] += c;
            continue;
        }
        keep.push(s.clone());
    }
    let scene = agf_core::Scene { visibility: world.scene.visibility.clone(), bounds: world.scene.bounds, shapes: Arc::from(keep) };
    let counts = json!({
        "instances_by_lod": {"lod0": instances[0], "lod1": instances[1], "proxy": instances[2], "impostor": instances[3], "legacy": instances[4]},
        "cards_by_lod": {"lod0": cards[0], "lod1": cards[1], "proxy_lobes": cards[2], "impostor_quads": cards[3]},
        "note": "instances drawn this camera (cross-fade band trees count in both LODs); frustum culling happens later in the renderer",
    });
    (scene, counts)
}

/// `--check-args` for scene-gate: parse every option exactly as `run` does, check that the world and cameras files
/// exist and that every `--only` name and explicitly supplied profiling camera is present in
/// that world (or cameras file). Default profiling cameras are checked only when profiling
/// is enabled. Reads JSON only: no device, no world build.
pub fn check_args(args: &[String]) -> Result<Value> {
    let a = parse_args(args)?;
    let names: Vec<String> = match (&a.cameras, &a.world) {
        (Some(p), _) => load_cameras(p)?.iter().map(|c| c.name.to_owned()).collect(),
        (None, Some(w)) => agf_assets::world::load_world(w)
            .with_context(|| format!("world file {}", w.display()))?
            .cameras
            .iter()
            .map(|c| c.name.clone())
            .collect(),
        (None, None) => load_cameras(&default_cameras_path())?.iter().map(|c| c.name.to_owned()).collect(),
    };
    let check_profile_cams: &[String] = if a.profile_cams_explicit || a.profile_frames > 0 {
        &a.profile_cams
    } else {
        &[]
    };
    for n in a.only.iter().chain(check_profile_cams.iter()) {
        if !names.iter().any(|c| c == n) {
            anyhow::bail!("unknown camera `{n}`; this world has: {}", names.join(", "));
        }
    }
    Ok(serde_json::json!({"ok": true, "command": "scene-gate", "cameras": names.len(), "only": a.only, "mode": a.massing.map(|m| if m { "massing" } else { "textured" })}))
}

#[cfg(test)]
mod massing_args_tests {
    use super::*;

    #[test]
    fn parse_massing_mode_flags() {
        let to_s = |xs: &[&str]| xs.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let a = parse_args(&to_s(&["--mode", "massing", "--massing-grey", "0.45"])).unwrap();
        assert_eq!(a.massing, Some(true));
        assert_eq!(a.massing_grey, Some(0.45));
        let b = parse_args(&to_s(&["--massing"])).unwrap();
        assert_eq!(b.massing, Some(true));
        let c = parse_args(&to_s(&["--mode", "textured"])).unwrap();
        assert_eq!(c.massing, Some(false));
        assert!(parse_args(&to_s(&["--mode", "wireframe"])).is_err());
        assert!(parse_args(&to_s(&["--massing-grey", "2.0"])).is_err());
    }
}

#[cfg(test)]
mod check_args_tests {
    use super::*;

    fn write_tiny_world(dir: &Path) -> PathBuf {
        let p = dir.join("tiny.world.json");
        let body = serde_json::json!({
            "schema": "agf-world/0.1",
            "id": "tiny-check-args",
            "terrain": {
                "size_m": 256,
                "resolution": 65,
                "seed": 7,
                "base_height_m": 10,
                "noise": [],
                "water_level_m": 2
            },
            "cameras": [{"name": "cam0", "eye": [0, 12, 20], "target": [0, 10, 0], "fov_deg": 50}]
        });
        std::fs::write(&p, serde_json::to_vec(&body).unwrap()).unwrap();
        p
    }

    #[test]
    fn check_args_skips_unused_default_profile_cams_when_profile_frames_zero() {
        let dir = tempfile::tempdir().unwrap();
        let w = write_tiny_world(dir.path()).display().to_string();
        let ok = check_args(&[
            "--world".into(), w.clone(),
            "--only".into(), "cam0".into(),
            "--profile-frames".into(), "0".into(),
        ]);
        assert!(ok.is_ok(), "unexpected error: {ok:?}");

        // Explicit --profile-cams must still be validated even when --profile-frames 0 (0013 contract).
        let ok_explicit = check_args(&[
            "--world".into(), w.clone(),
            "--only".into(), "cam0".into(),
            "--profile-frames".into(), "0".into(),
            "--profile-cams".into(), "cam0".into(),
        ]);
        assert!(ok_explicit.is_ok(), "unexpected error: {ok_explicit:?}");

        let bad_explicit = check_args(&[
            "--world".into(), w.clone(),
            "--only".into(), "cam0".into(),
            "--profile-frames".into(), "0".into(),
            "--profile-cams".into(), "missing_cam".into(),
        ]);
        assert!(bad_explicit.is_err());

        // Non-zero profile frames still validates default profile_cams.
        let bad_default = check_args(&[
            "--world".into(), w,
            "--only".into(), "cam0".into(),
            "--profile-frames".into(), "10".into(),
        ]);
        assert!(bad_default.is_err());
    }

    #[test]
    fn stills_do_not_require_the_default_profile_cameras() {
        let dir = std::env::temp_dir().join(format!("agf-gate-cams-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cams = dir.join("cams.json");
        std::fs::write(
            &cams,
            r#"[{"name":"aerial_three_quarter","time_of_day":"day","eye":[182,128,82],"target":[50,52,-24],"fov_deg":40}]"#,
        )
        .unwrap();
        let path = cams.display().to_string();
        let still = check_args(&[
            "--cameras".into(),
            path.clone(),
            "--only".into(),
            "aerial_three_quarter".into(),
            "--profile-frames".into(),
            "0".into(),
        ])
        .unwrap();
        assert_eq!(still["ok"].as_bool(), Some(true));
        let profiled = check_args(&[
            "--cameras".into(),
            path.clone(),
            "--only".into(),
            "aerial_three_quarter".into(),
            "--profile-frames".into(),
            "1".into(),
        ])
        .unwrap_err();
        assert!(profiled.to_string().contains("overview_day"), "{profiled}");
        let missing = check_args(&[
            "--cameras".into(),
            path,
            "--only".into(),
            "nope".into(),
            "--profile-frames".into(),
            "0".into(),
        ])
        .unwrap_err();
        assert!(missing.to_string().contains("nope"), "{missing}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_gate_checks_capture_and_explicit_profile_cameras_with_profiling_disabled() {
        // This camera set omits the built-in profiling defaults.
        let cameras = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/scene-gate/showcase-sky-review.cameras.json");
        let check = |only: &str, frames: &str, profile_cams: Option<&str>| {
            let mut args = vec![
                "--cameras".to_owned(),
                cameras.to_string_lossy().into_owned(),
                "--only".to_owned(),
                only.to_owned(),
                "--profile-frames".to_owned(),
                frames.to_owned(),
            ];
            if let Some(names) = profile_cams {
                args.extend(["--profile-cams".to_owned(), names.to_owned()]);
            }
            check_args(&args)
        };

        let result = check("road_approach", "0", None).unwrap();
        assert_eq!(result["only"], json!(["road_approach"]));
        assert!(check("road_approach", "0", Some("road_approach")).is_ok());
        assert!(check("road_approach", "0", Some("missing_profile"))
            .unwrap_err().to_string().contains("unknown camera `missing_profile`"));
        assert!(check("missing_capture", "0", None)
            .unwrap_err().to_string().contains("unknown camera `missing_capture`"));
        assert!(check("road_approach", "1", None)
            .unwrap_err().to_string().contains("unknown camera `overview_day`"));
        assert!(check("road_approach", "1", Some("missing_profile"))
            .unwrap_err().to_string().contains("unknown camera `missing_profile`"));
        assert!(check("road_approach", "1", Some("road_approach")).is_ok());
    }
}
