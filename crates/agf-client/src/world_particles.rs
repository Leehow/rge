//! Resolve ambient world placements, effect packs, and built-in seasonal ambient particles into
//! the same CPU system for all draws.
use agf_core::{
    particles::{
        Ambient, EffectDesc, ForceDesc, InitDesc, Material, OverLifeDesc, Range, RenderDesc,
        ShadingDesc, ShapeDesc, SpawnDesc, SunShadow, WorldParticlesDesc, parse_file,
        sim::{Emitter, MAX_PARTICLES, ParticleSystem, hash_u32},
    },
    season::SeasonState,
};
use anyhow::{Context, Result, ensure};
use glam::{Vec2, Vec3};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Pre-resolved authored particle placements retained on `RivervaleWorld` so toggling or morphing
/// seasonal ambient particles can cleanly rebuild the combined [`ParticleSystem`] without disk IO.
#[derive(Clone, Debug)]
pub(crate) struct AuthoredParticles {
    pub emitters: Vec<(EffectDesc, Vec3, f32, u32)>,
    pub wind: Vec3,
}

fn wind_velocity(grass_wind_dir: [f32; 2]) -> Vec3 {
    // Only direction is shared with the current procedural grass. It has no physical wind
    // speed; the effect's Wind force scales this prototype's 1.4 m/s reference velocity.
    let dir = Vec2::from_array(grass_wind_dir);
    let dir = if dir.length_squared() > 1e-6 {
        dir
    } else {
        Vec2::new(0.85, 0.52)
    };
    let dir = dir.normalize() * 1.4;
    Vec3::new(dir.x, 0.0, dir.y)
}

pub(crate) fn resolve_authored(
    desc: &WorldParticlesDesc,
    base_dir: &Path,
    grass_wind_dir: [f32; 2],
) -> Result<Option<AuthoredParticles>> {
    if desc.emitters.is_empty() {
        return Ok(None);
    }
    ensure!(
        desc.emitters.len() <= 32 && desc.files.len() <= 16,
        "too many ambient particle emitters or packs"
    );
    let mut effects = BTreeMap::new();
    for rel in &desc.files {
        ensure!(
            !rel.is_empty() && Path::new(rel).is_relative(),
            "particle pack path must be relative"
        );
        let path = base_dir.join(rel);
        let text =
            std::fs::read_to_string(path).with_context(|| format!("read particle pack {rel}"))?;
        let pack = parse_file(&text).with_context(|| format!("parse particle pack {rel}"))?;
        for (id, effect) in pack.effects {
            ensure!(
                effects.insert(id.clone(), effect).is_none(),
                "duplicate particle effect {id}"
            );
        }
    }
    let mut ids = BTreeSet::new();
    let mut emitters = Vec::with_capacity(desc.emitters.len());
    for d in &desc.emitters {
        ensure!(
            !d.id.is_empty() && ids.insert(&d.id),
            "empty or duplicate particle emitter {}",
            d.id
        );
        let effect = effects
            .get(&d.effect)
            .with_context(|| format!("unknown particle effect {}", d.effect))?;
        let id_hash = d.id.bytes().fold(0x811c_9dc5u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
        });
        // Validate eagerly against `Emitter::new` rules so invalid configs fail at load.
        let pos = Vec3::from_array(d.at.position);
        let seed = hash_u32(desc.seed ^ id_hash);
        let _ = Emitter::new(effect.clone(), pos, d.rate_scale, seed)
            .with_context(|| format!("particle emitter {}", d.id))?;
        emitters.push((effect.clone(), pos, d.rate_scale, seed));
    }
    Ok(Some(AuthoredParticles {
        emitters,
        wind: wind_velocity(grass_wind_dir),
    }))
}

pub(crate) fn build(
    desc: &WorldParticlesDesc,
    base_dir: &Path,
    grass_wind_dir: [f32; 2],
) -> Result<Option<ParticleSystem>> {
    let Some(authored) = resolve_authored(desc, base_dir, grass_wind_dir)? else {
        return Ok(None);
    };
    build_combined(Some(&authored), None, Vec3::ZERO, grass_wind_dir, desc.seed)
}

fn winter_snow_effect(capacity: u32, rate_per_s: f32) -> EffectDesc {
    EffectDesc {
        capacity,
        prewarm_s: 10.0,
        spawn: SpawnDesc { rate_per_s },
        shape: ShapeDesc::Disc {
            radius_m: 30.0,
            normal: [0.0, -1.0, 0.0],
        },
        init: InitDesc {
            speed_m_s: Range([0.65, 1.55]),
            direction_cone_deg: 24.0,
            lifetime_s: Range([7.0, 13.0]),
            size_m: Range([0.11, 0.23]),
            rotation_deg: Range([0.0, 360.0]),
            spin_deg_s: Range([10.0, 35.0]),
            color: "#eef5ff".into(),
            alpha: 0.85,
        },
        forces: vec![
            ForceDesc::Wind { scale: 1.05 },
            ForceDesc::Buoyancy {
                accel_m_s2: -0.85,
                decay_s: None,
            },
            ForceDesc::Drag { per_s: 0.72 },
            ForceDesc::CurlNoise {
                strength: 0.44,
                scale_m: 4.5,
            },
        ],
        over_life: OverLifeDesc {
            size: Some(vec![[0.0, 0.7], [0.15, 1.0], [0.85, 1.0], [1.0, 0.6]]),
            alpha: Some(vec![[0.0, 0.0], [0.10, 1.0], [0.82, 0.85], [1.0, 0.0]]),
            color: Some(vec![(0.0, "#f2f7ff".into()), (1.0, "#d8e8ff".into())]),
        },
        render: RenderDesc {
            material: Material::SmokeSoft,
            lit: true,
            soft_depth_m: 0.35,
        },
        shading: ShadingDesc {
            sun_shadow: SunShadow::VertexOneCascade,
            ambient: Ambient::SkyProbe,
            phase_g: 0.25,
            fog: true,
            density: 0.25,
        },
    }
}

fn autumn_leaf_effect(capacity: u32, rate_per_s: f32, start_hex: &str, end_hex: &str) -> EffectDesc {
    EffectDesc {
        capacity,
        prewarm_s: 10.0,
        spawn: SpawnDesc { rate_per_s },
        shape: ShapeDesc::Disc {
            radius_m: 28.0,
            normal: [0.0, -1.0, 0.0],
        },
        init: InitDesc {
            speed_m_s: Range([0.45, 1.15]),
            direction_cone_deg: 35.0,
            lifetime_s: Range([8.0, 14.0]),
            size_m: Range([0.16, 0.28]),
            rotation_deg: Range([0.0, 360.0]),
            spin_deg_s: Range([45.0, 145.0]),
            color: start_hex.into(),
            alpha: 0.88,
        },
        forces: vec![
            ForceDesc::Wind { scale: 1.25 },
            ForceDesc::Buoyancy {
                accel_m_s2: -0.60,
                decay_s: None,
            },
            ForceDesc::Drag { per_s: 0.88 },
            ForceDesc::CurlNoise {
                strength: 0.78,
                scale_m: 3.6,
            },
        ],
        over_life: OverLifeDesc {
            size: Some(vec![[0.0, 0.85], [0.2, 1.0], [0.85, 0.95], [1.0, 0.65]]),
            alpha: Some(vec![[0.0, 0.0], [0.08, 1.0], [0.82, 0.9], [1.0, 0.0]]),
            color: Some(vec![(0.0, start_hex.into()), (1.0, end_hex.into())]),
        },
        render: RenderDesc {
            material: Material::SmokeSoft,
            lit: true,
            soft_depth_m: 0.25,
        },
        shading: ShadingDesc {
            sun_shadow: SunShadow::VertexOneCascade,
            ambient: Ambient::SkyProbe,
            phase_g: 0.35,
            fog: true,
            density: 0.50,
        },
    }
}

fn spring_petal_effect(
    capacity: u32,
    rate_per_s: f32,
    size: [f32; 2],
    alpha: f32,
    start_hex: &str,
    end_hex: &str,
) -> EffectDesc {
    EffectDesc {
        capacity,
        prewarm_s: 10.0,
        spawn: SpawnDesc { rate_per_s },
        shape: ShapeDesc::Disc {
            radius_m: 28.0,
            normal: [0.0, -1.0, 0.0],
        },
        init: InitDesc {
            speed_m_s: Range([0.25, 0.75]),
            direction_cone_deg: 42.0,
            lifetime_s: Range([8.0, 14.0]),
            size_m: Range(size),
            rotation_deg: Range([0.0, 360.0]),
            spin_deg_s: Range([20.0, 75.0]),
            color: start_hex.into(),
            alpha,
        },
        forces: vec![
            ForceDesc::Wind { scale: 0.82 },
            ForceDesc::Buoyancy {
                accel_m_s2: -0.22,
                decay_s: None,
            },
            ForceDesc::Drag { per_s: 1.05 },
            ForceDesc::CurlNoise {
                strength: 0.56,
                scale_m: 4.0,
            },
        ],
        over_life: OverLifeDesc {
            size: Some(vec![[0.0, 0.75], [0.2, 1.0], [0.85, 0.95], [1.0, 0.6]]),
            alpha: Some(vec![[0.0, 0.0], [0.12, 1.0], [0.80, 0.85], [1.0, 0.0]]),
            color: Some(vec![(0.0, start_hex.into()), (1.0, end_hex.into())]),
        },
        render: RenderDesc {
            material: Material::SmokeSoft,
            lit: true,
            soft_depth_m: 0.25,
        },
        shading: ShadingDesc {
            sun_shadow: SunShadow::VertexOneCascade,
            ambient: Ambient::SkyProbe,
            phase_g: 0.45,
            fog: true,
            density: 0.22,
        },
    }
}

/// Synthesize built-in seasonal ambient emitters (winter snowflakes, autumn falling crimson/gold
/// leaves, spring drifting petals/pollen) centered around `anchor` within the remaining budget.
fn seasonal_emitters(
    season: &SeasonState,
    anchor: Vec3,
    seed: u32,
    remaining_slots: usize,
    remaining_capacity: usize,
) -> Result<Vec<Emitter>> {
    if !season.active || remaining_slots == 0 || remaining_capacity < 32 {
        return Ok(Vec::new());
    }
    let mut specs: Vec<(EffectDesc, Vec3, u32)> = Vec::new();
    let snow = season.snow_cover.clamp(0.0, 1.0);
    let autumn = season.autumn_foliage.clamp(0.0, 1.0);
    let spring = season.spring_bloom.clamp(0.0, 1.0);

    if snow > 0.12 {
        let offsets = [
            Vec3::new(0.0, 22.0, 0.0),
            Vec3::new(-22.0, 24.0, -18.0),
            Vec3::new(22.0, 24.0, 18.0),
        ];
        for (i, off) in offsets.into_iter().enumerate() {
            specs.push((
                winter_snow_effect(420, (36.0 * snow).clamp(4.0, 48.0)),
                anchor + off,
                hash_u32(seed ^ (0x5100_0001u32 + i as u32)),
            ));
        }
    }
    if autumn > 0.12 {
        specs.push((
            autumn_leaf_effect(280, (22.0 * autumn).clamp(3.0, 30.0), "#c63b20", "#8e2314"),
            anchor + Vec3::new(-6.0, 18.0, -4.0),
            hash_u32(seed ^ 0xA070_0001u32),
        ));
        specs.push((
            autumn_leaf_effect(280, (22.0 * autumn).clamp(3.0, 30.0), "#e09424", "#b55c18"),
            anchor + Vec3::new(8.0, 19.0, 6.0),
            hash_u32(seed ^ 0xA070_0002u32),
        ));
    }
    if spring > 0.12 {
        specs.push((
            spring_petal_effect(
                260,
                (20.0 * spring).clamp(3.0, 28.0),
                [0.11, 0.21],
                0.78,
                "#f7cdd8",
                "#fff2f6",
            ),
            anchor + Vec3::new(-4.0, 16.0, -4.0),
            hash_u32(seed ^ 0x5B10_0001u32),
        ));
        specs.push((
            spring_petal_effect(
                200,
                (15.0 * spring).clamp(2.0, 22.0),
                [0.07, 0.13],
                0.52,
                "#f5ea9e",
                "#fff7cf",
            ),
            anchor + Vec3::new(6.0, 14.0, 6.0),
            hash_u32(seed ^ 0x5B10_0002u32),
        ));
    }

    if specs.is_empty() {
        return Ok(Vec::new());
    }
    specs.truncate(remaining_slots);
    let wanted: usize = specs.iter().map(|(e, _, _)| e.capacity as usize).sum();
    let scale = if wanted > remaining_capacity {
        remaining_capacity as f32 / wanted as f32
    } else {
        1.0
    };
    let mut out = Vec::with_capacity(specs.len());
    for (mut effect, pos, s) in specs {
        if scale < 1.0 {
            effect.capacity = ((effect.capacity as f32 * scale).floor() as u32).max(16);
        }
        out.push(Emitter::new(effect, pos, 1.0, s)?);
    }
    Ok(out)
}

/// Build a combined [`ParticleSystem`] from optional authored emitters and optional built-in
/// seasonal ambient emitters. Returns `Ok(None)` when neither contributes any emitters.
pub(crate) fn build_combined(
    authored: Option<&AuthoredParticles>,
    season: Option<&SeasonState>,
    anchor: Vec3,
    grass_wind_dir: [f32; 2],
    seed: u32,
) -> Result<Option<ParticleSystem>> {
    let mut emitters = Vec::new();
    let mut used_cap = 0usize;
    let wind = authored.map_or_else(|| wind_velocity(grass_wind_dir), |a| a.wind);
    if let Some(a) = authored {
        for (effect, pos, rate_scale, s) in &a.emitters {
            used_cap += effect.capacity as usize;
            emitters.push(Emitter::new(effect.clone(), *pos, *rate_scale, *s)?);
        }
    }
    if let Some(s) = season {
        let rem_slots = 32usize.saturating_sub(emitters.len());
        let rem_cap = MAX_PARTICLES.saturating_sub(used_cap);
        emitters.extend(seasonal_emitters(s, anchor, seed, rem_slots, rem_cap)?);
    }
    if emitters.is_empty() {
        return Ok(None);
    }
    Ok(Some(ParticleSystem::new(emitters, wind)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_core::season::Season;
    use serde_json::json;

    const POSITION: [f32; 3] = [0.0, 10.0, 0.0];

    #[test]
    fn ambient_particle_pack_prewarm_and_grass_direction() -> Result<()> {
        let worlds = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/worlds");
        let mut desc: WorldParticlesDesc = serde_json::from_value(json!({
            "files": ["../fx/showcase-smoke.particles.json"], "seed": 42,
            "emitters": [{"id": "fixture", "effect": "chimney_smoke", "at": {"position": POSITION}}]
        }))?;
        let mut system = build(&desc, &worlds, [0.85, 0.52])?.unwrap();
        let mut instances = Vec::new();
        system.sample(0.0, &mut instances);
        assert!(
            !instances.is_empty(),
            "first draw must already contain live smoke"
        );
        let mean = |axis: usize| {
            instances
                .iter()
                .map(|p| -> f32 { p.pos_size[axis] })
                .sum::<f32>()
                / instances.len() as f32
        };
        assert!(mean(0) > 0.5 && mean(2) > 0.3 && mean(1) > POSITION[1]);
        let mut world: serde_json::Value =
            serde_json::from_str(include_str!("../../../examples/worlds/minimal.world.json"))?;
        world["particles"] = serde_json::to_value(&desc)?;
        let world = agf_assets::world::load_world_bytes(&serde_json::to_vec(&world)?)?;
        let bundle = crate::world_builder::build_world_in(world, None, &worlds)?;
        assert!(
            bundle.world.particles.is_some(),
            "world builder must bind the authored pack"
        );

        desc.emitters[0].effect = "does_not_exist".into();
        assert!(build(&desc, &worlds, [1.0, 0.0]).is_err());
        desc.emitters.clear();
        desc.files = vec!["unneeded-missing-pack.json".into()];
        assert!(build(&desc, &worlds, [1.0, 0.0])?.is_none());
        Ok(())
    }

    #[test]
    fn seasonal_particles_synthesize_for_winter_autumn_spring_and_merge_with_smoke() -> Result<()> {
        let anchor = Vec3::new(30.0, 12.0, 10.0);
        // Summer / inactive produce no seasonal precipitation.
        assert!(
            build_combined(None, Some(&SeasonState::default()), anchor, [0.85, 0.52], 7)?.is_none()
        );
        assert!(
            build_combined(
                None,
                Some(&SeasonState::from_season(Season::Summer)),
                anchor,
                [0.85, 0.52],
                7
            )?
            .is_none()
        );

        // Winter snowflakes fall downward with crisp white/blue-white color.
        let mut winter = build_combined(
            None,
            Some(&SeasonState::from_season(Season::Winter)),
            anchor,
            [0.85, 0.52],
            7,
        )?
        .expect("winter snowflakes");
        let mut pts = Vec::new();
        winter.sample(0.0, &mut pts);
        assert!(pts.len() >= 50, "winter must prewarm drifting snowflakes");
        let avg_vy = pts.iter().map(|p| p.vel_rot[1]).sum::<f32>() / pts.len() as f32;
        assert!(avg_vy < -0.2, "snowflakes must drift downward (avg_vy={avg_vy})");
        assert!(pts[0].color[2] >= pts[0].color[0], "snowflakes must stay cool-white");

        // Autumn leaves are warm crimson/gold and fall downward.
        let mut autumn = build_combined(
            None,
            Some(&SeasonState::from_season(Season::Autumn)),
            anchor,
            [0.85, 0.52],
            7,
        )?
        .expect("autumn leaves");
        autumn.sample(0.0, &mut pts);
        assert!(pts.len() >= 30, "autumn must prewarm falling leaves");
        let warm = pts.iter().filter(|p| p.color[0] > p.color[2] * 2.0).count();
        assert_eq!(warm, pts.len(), "all autumn leaves must be warm red/gold");

        // Spring petals/pollen prewarm cleanly.
        let mut spring = build_combined(
            None,
            Some(&SeasonState::from_season(Season::Spring)),
            anchor,
            [0.85, 0.52],
            7,
        )?
        .expect("spring petals");
        spring.sample(0.0, &mut pts);
        assert!(pts.len() >= 25, "spring must prewarm petals/pollen");

        // Merging authored chimney smoke + winter snowflakes succeeds cleanly within budget.
        let worlds = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/worlds");
        let desc: WorldParticlesDesc = serde_json::from_value(json!({
            "files": ["../fx/showcase-smoke.particles.json"], "seed": 42,
            "emitters": [{"id": "chimney", "effect": "chimney_smoke", "at": {"position": POSITION}}]
        }))?;
        let authored = resolve_authored(&desc, &worlds, [0.85, 0.52])?;
        let mut merged = build_combined(
            authored.as_ref(),
            Some(&SeasonState::from_season(Season::Winter)),
            anchor,
            [0.85, 0.52],
            42,
        )?
        .expect("merged smoke + snow");
        merged.sample(0.0, &mut pts);
        assert!(pts.len() >= 80);
        Ok(())
    }
}
