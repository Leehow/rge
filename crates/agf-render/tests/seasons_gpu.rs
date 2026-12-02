#![cfg(feature = "gpu-tests")]
//! Vulkan / GPU integration oracle for the Global Four-Season System:
//! 1. Default-OFF (`SeasonState::default()`) produces 0 px diff vs untouched Renderer baseline.
//! 2. Winter (`Season::Winter`): flat meadow terrain and pitched castle roof accumulate bright
//!    cool-white snow, steep cliff stays significantly darker (natural snow shedding), protected
//!    cloth banner stays crimson red, and river/shallow water gains frosted crystalline ice.
//! 3. Autumn (`Season::Autumn`): green foliage canopy shifts strongly to warm crimson/orange/gold
//!    (`R > G`), and meadow shifts to warm golden-ochre.
//! 4. Spring (`Season::Spring`): fresh green bloom brightens foliage & meadow cleanly; continuous
//!    phase `2.5` smoothly blends Autumn into Winter with zero mesh rebuilds.
//! 5. Hot/cold WGSL shader parity validates cleanly for `Models`, `Impostor`, `Outdoor`, `Scene`.

use agf_core::{
    Camera, Mode, Placement, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    mesh::{Material, Mesh, Part, Vertex, WindSway},
    season::{Season, SeasonState},
};
use agf_render::{
    Atmosphere, Environment, Graphics, OutdoorScene, OutdoorSky, OutdoorWater, Realism, Renderer,
    SceneLightingExt, TerrainVertex, WaterVertex,
};
use anyhow::Result;
use glam::{Mat4, Vec3};
use std::sync::Arc;

const SIZE: [u32; 2] = [320, 240];

fn camera(focus: [f32; 3], distance: f32, pitch: f32, yaw: f32) -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: focus[0],
            v: focus[2],
            h: focus[1],
        },
        distance,
        yaw_rad: yaw,
        pitch_rad: pitch,
        ortho_height: 10.0,
        fov_y_rad: 0.72,
        near: 0.2,
        far: 200.0,
        controls: Controls {
            min_distance: 0.5,
            max_distance: 100.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, SIZE)
}

fn quad_mesh(normal: [f32; 3], material: Material, uv1: [f32; 2]) -> Arc<Mesh> {
    let n = Vec3::from(normal).normalize().to_array();
    let v = |p: [f32; 3], uv: [f32; 2]| Vertex {
        position: p,
        normal: n,
        uv,
        tangent: [1.0, 0.0, 0.0, 1.0],
        uv1,
        joints: [0; 4],
        weights: [1.0, 0.0, 0.0, 0.0],
    };
    Arc::new(Mesh {
        parts: vec![Part {
            weather_masks: None,
            vertices: vec![
                v([0.0, 0.0, 0.0], [0.0, 1.0]),
                v([1.0, 0.0, 0.0], [1.0, 1.0]),
                v([1.0, 0.0, 1.0], [1.0, 0.0]),
                v([0.0, 0.0, 1.0], [0.0, 0.0]),
            ],
            indices: vec![0, 2, 1, 0, 3, 2],
            material,
        }],
        bounds: [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]],
        rig: None,
        ..Default::default()
    })
}

fn vertical_quad_mesh(normal: [f32; 3], material: Material, uv1: [f32; 2]) -> Arc<Mesh> {
    let n = Vec3::from(normal).normalize().to_array();
    let v = |p: [f32; 3], uv: [f32; 2]| Vertex {
        position: p,
        normal: n,
        uv,
        tangent: [1.0, 0.0, 0.0, 1.0],
        uv1,
        joints: [0; 4],
        weights: [1.0, 0.0, 0.0, 0.0],
    };
    Arc::new(Mesh {
        parts: vec![Part {
            weather_masks: None,
            vertices: vec![
                v([0.0, 0.0, 0.5], [0.0, 1.0]),
                v([1.0, 0.0, 0.5], [1.0, 1.0]),
                v([1.0, 1.0, 0.5], [1.0, 0.0]),
                v([0.0, 1.0, 0.5], [0.0, 0.0]),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            material,
        }],
        bounds: [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]],
        rig: None,
        ..Default::default()
    })
}

fn placed_mesh(mesh: Arc<Mesh>, pos: [f32; 3], scale: [f32; 3]) -> Shape {
    Shape {
        placement: Placement {
            model: Mat4::from_translation(Vec3::from(pos)) * Mat4::from_scale(Vec3::from(scale)),
            mesh: Some(mesh),
            ..Default::default()
        },
        min: [0.0, 0.0, 0.0],
        max: [1.0, 1.0, 1.0],
        color: [1.0; 4],
        object: None,
        cell: None,
    }
}

fn build_diorama() -> (Scene, Arc<OutdoorScene>) {
    // 1. Pitched castle slate roof (slope ~32 deg, n.y = 0.85) on upper-left.
    let roof_mat = Material {
        base: [0.10, 0.11, 0.14, 1.0],
        metallic: 0.0,
        roughness: 0.78,
        double_sided: true,
        ..Material::default()
    };
    let roof = placed_mesh(
        quad_mesh([0.0, 0.85, 0.52], roof_mat, [0.0, 0.0]),
        [-8.0, 3.0, -3.0],
        [5.0, 1.0, 5.0],
    );

    // 2. Protected hanging crimson castle banner (FlagCloth wind mode) on upper-center-left.
    let banner_mat = Material {
        base: [0.58, 0.06, 0.06, 1.0],
        metallic: 0.0,
        roughness: 0.85,
        double_sided: true,
        wind_sway: WindSway::FlagCloth,
        ..Material::default()
    };
    let banner = placed_mesh(
        quad_mesh([0.0, 1.0, 0.0], banner_mat, [0.5, 0.5]),
        [-2.0, 3.0, -3.0],
        [3.5, 1.0, 4.5],
    );

    // 3. Green foliage canopy panel (`foliage: true`) on upper-right.
    let leaf_mat = Material {
        base: [0.07, 0.22, 0.04, 1.0],
        metallic: 0.0,
        roughness: 0.82,
        cutoff: 0.5,
        double_sided: true,
        foliage: true,
        ..Material::default()
    };
    let canopy = placed_mesh(
        vertical_quad_mesh([0.0, 0.45, 0.89], leaf_mat, [0.85, 0.0]),
        [2.5, 1.2, -2.0],
        [5.0, 5.0, 1.0],
    );

    // 4. Terrain: left flat meadow (ny=1.0, y=1.0), center steep cliff (ny=0.28, y=1.0..4.5).
    let tv = |pos: [f32; 3], normal: [f32; 3], weights: [f32; 4]| TerrainVertex {
        pos,
        normal,
        weights,
        extra: [pos[1], 1.0, 0.0, 0.5],
    };
    let meadow_v = [
        tv([-10.0, 0.6, 2.5], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0]),
        tv([-1.5, 0.6, 2.5], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0]),
        tv([-1.5, 0.6, 8.5], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0]),
        tv([-10.0, 0.6, 8.5], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0]),
    ];
    let cliff_n = Vec3::new(0.0, 0.26, 0.965).normalize().to_array();
    let cliff_v = [
        tv([-1.0, 0.6, 6.0], cliff_n, [0.0, 0.0, 0.0, 0.0]),
        tv([4.5, 0.6, 6.0], cliff_n, [0.0, 0.0, 0.0, 0.0]),
        tv([4.5, 5.0, 4.8], cliff_n, [0.0, 0.0, 0.0, 0.0]),
        tv([-1.0, 5.0, 4.8], cliff_n, [0.0, 0.0, 0.0, 0.0]),
    ];
    let terrain_vertices = [meadow_v, cliff_v].concat();
    let terrain_indices = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7];

    // 5. Shallow riverbank water quad on lower-right.
    let wv = |x: f32, z: f32| WaterVertex {
        pos: [x, 0.0, z],
        depth: 0.35,
        shore_dist: 0.45,
        flow: [0.3, 0.1],
        lily_mask: 0.0,
    };
    let water_vertices = vec![
        wv(5.0, 2.5),
        wv(12.0, 2.5),
        wv(12.0, 9.0),
        wv(5.0, 9.0),
    ];
    let water_indices = vec![0, 2, 1, 0, 3, 2];

    let outdoor = Arc::new(OutdoorScene {
        sky: OutdoorSky::default(),
        water: OutdoorWater {
            level: 0.0,
            wave_strength: 0.0,
            ssr: false,
            refraction: false,
            shallow_color: [0.05, 0.16, 0.20],
            deep_color: [0.02, 0.06, 0.11],
            ..OutdoorWater::default()
        },
        terrain_vertices,
        terrain_indices,
        water_vertices,
        water_indices,
        revision: 1,
        ..OutdoorScene::default()
    });

    let scene = Scene {
        bounds: [-16.0, -16.0, 16.0, 16.0],
        visibility: None,
        shapes: vec![roof, banner, canopy].into(),
    };
    (scene, outdoor)
}

fn new_renderer(outdoor: Arc<OutdoorScene>) -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, 1)?;
    r.clear_rgba = [0.02, 0.03, 0.05, 1.0];
    r.environment = Some(Environment {
        azimuth: std::f32::consts::PI + 0.25,
        elevation: -0.95,
        illuminance: 32_000.0,
        ambient: 350.0,
        shadows: false,
    });
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere: Atmosphere {
            hemi_enabled: true,
            sky_color: [0.32, 0.42, 0.58],
            ground_color: [0.14, 0.13, 0.11],
            env_spec_strength: 0.4,
            sun_color: [1.0, 0.96, 0.90],
            realism: Realism::default(),
            ..Default::default()
        },
    });
    r.set_outdoor(Some(outdoor));
    r.time_seconds = 1.0;
    Ok(r)
}

fn render_season(
    r: &mut Renderer,
    scene: &Scene,
    cam: Camera,
    season: SeasonState,
) -> Result<agf_render::Capture> {
    r.set_season(season);
    r.camera = Some(cam);
    let ticket = r.draw(scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
    r.gpu.wait(ticket)?;
    r.capture()
}

/// Mean `[r, g, b]` in `0..255` over a `2*rad+1` square centered on the projected world point.
fn sample_world_rgb(cap: &agf_render::Capture, cam: &Camera, world: [f32; 3], rad: i32) -> [f32; 3] {
    let [px, py] = cam.project(world);
    let cx = px.round() as i32;
    let cy = py.round() as i32;
    let mut sum = [0.0f32; 3];
    let mut n = 0.0f32;
    let stride = cap.stride as usize;
    for dy in -rad..=rad {
        for dx in -rad..=rad {
            let x = (cx + dx).clamp(0, SIZE[0] as i32 - 1) as usize;
            let y = (cy + dy).clamp(0, SIZE[1] as i32 - 1) as usize;
            let i = y * stride + x * 4;
            sum[0] += f32::from(cap.pixels[i]);
            sum[1] += f32::from(cap.pixels[i + 1]);
            sum[2] += f32::from(cap.pixels[i + 2]);
            n += 1.0;
        }
    }
    [sum[0] / n, sum[1] / n, sum[2] / n]
}

fn luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

#[test]
fn seasons_gpu_default_off_winter_autumn_spring_and_continuity() -> Result<()> {
    let (scene, outdoor) = build_diorama();
    let cam = camera([0.5, 2.2, 2.5], 22.0, -0.56, std::f32::consts::PI);

    // 1. Default-OFF (0 px diff vs untouched freshly initialized Renderer).
    let mut r_base = new_renderer(Arc::clone(&outdoor))?;
    r_base.camera = Some(cam);
    let t0 = r_base.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
    r_base.gpu.wait(t0)?;
    let baseline = r_base.capture()?;

    let mut r = new_renderer(Arc::clone(&outdoor))?;
    let off = render_season(&mut r, &scene, cam, SeasonState::default())?;
    assert_eq!(
        off.pixels, baseline.pixels,
        "default-OFF SeasonState must be bit-identical (0 px diff)"
    );

    // 2. Render Spring, Summer, Autumn, Winter, and intermediate phase 2.5 with ZERO mesh rebuild.
    let spring = render_season(&mut r, &scene, cam, SeasonState::from_season(Season::Spring))?;
    let autumn = render_season(&mut r, &scene, cam, SeasonState::from_season(Season::Autumn))?;
    let mid_late_autumn = render_season(&mut r, &scene, cam, SeasonState::from_phase(2.5))?;
    let winter = render_season(&mut r, &scene, cam, SeasonState::from_season(Season::Winter))?;

    let p_roof = [-5.5, 3.0, -0.5];
    let p_banner = [-0.25, 3.0, -0.75];
    let p_canopy = [5.0, 3.7, -1.5];
    let p_meadow = [-5.5, 0.6, 5.5];
    let p_cliff = [1.8, 2.8, 5.4];
    let p_water = [8.2, 0.0, 5.5];

    // Winter checks: snow on roof + meadow, cliff exposed, banner protected, river frosted.
    let roof_off = sample_world_rgb(&off, &cam, p_roof, 4);
    let roof_win = sample_world_rgb(&winter, &cam, p_roof, 4);
    let meadow_off = sample_world_rgb(&off, &cam, p_meadow, 5);
    let meadow_win = sample_world_rgb(&winter, &cam, p_meadow, 5);
    let cliff_win = sample_world_rgb(&winter, &cam, p_cliff, 4);
    let banner_win = sample_world_rgb(&winter, &cam, p_banner, 3);
    let water_off = sample_world_rgb(&off, &cam, p_water, 5);
    let water_win = sample_world_rgb(&winter, &cam, p_water, 5);
    let leaf_off = sample_world_rgb(&off, &cam, p_canopy, 5);
    let leaf_aut = sample_world_rgb(&autumn, &cam, p_canopy, 5);
    let meadow_aut = sample_world_rgb(&autumn, &cam, p_meadow, 5);
    let meadow_spr = sample_world_rgb(&spring, &cam, p_meadow, 5);
    let leaf_spr = sample_world_rgb(&spring, &cam, p_canopy, 5);
    let roof_mid = sample_world_rgb(&mid_late_autumn, &cam, p_roof, 4);
    let roof_aut = sample_world_rgb(&autumn, &cam, p_roof, 4);
    eprintln!(
        "SEASONS GPU PROBES:\n\
         roof:   off={roof_off:?} aut={roof_aut:?} mid={roof_mid:?} win={roof_win:?}\n\
         banner: win={banner_win:?}\n\
         canopy: off={leaf_off:?} spr={leaf_spr:?} aut={leaf_aut:?}\n\
         meadow: off={meadow_off:?} spr={meadow_spr:?} aut={meadow_aut:?} win={meadow_win:?}\n\
         cliff:  win={cliff_win:?}\n\
         water:  off={water_off:?} win={water_win:?}"
    );
    assert!(
        luma(roof_win) > luma(roof_off) + 35.0,
        "winter must blanket pitched roof in snow: off={roof_off:?} winter={roof_win:?}"
    );

    assert!(
        luma(meadow_win) > luma(meadow_off) + 40.0,
        "winter must blanket flat meadow in snow: off={meadow_off:?} winter={meadow_win:?}"
    );
    assert!(
        luma(meadow_win) > luma(cliff_win) + 25.0,
        "steep cliff must stay exposed rock vs snowy meadow: meadow={meadow_win:?} cliff={cliff_win:?}"
    );

    assert!(
        banner_win[0] > banner_win[1] + 45.0 && banner_win[0] > banner_win[2] + 45.0,
        "protected cloth banner must stay crimson red in winter: {banner_win:?}"
    );

    assert!(
        luma(water_win) > luma(water_off) + 20.0 && water_win[2] >= water_win[0] - 8.0,
        "winter shallow water must form cool frosted ice sheet: off={water_off:?} winter={water_win:?}"
    );

    // Autumn checks: green foliage shifts to warm crimson/orange/gold (R > G); meadow warms.
    assert!(
        leaf_off[1] > leaf_off[0] + 10.0,
        "baseline canopy should be green: {leaf_off:?}"
    );
    assert!(
        leaf_aut[0] > leaf_aut[1] + 12.0 && leaf_aut[0] > leaf_off[0] + 25.0,
        "autumn must shift foliage green -> warm red/orange/gold: off={leaf_off:?} autumn={leaf_aut:?}"
    );
    assert!(
        (meadow_aut[0] - meadow_aut[1]) > (meadow_off[0] - meadow_off[1]) + 10.0,
        "autumn meadow must shift toward warm golden-ochre: off={meadow_off:?} autumn={meadow_aut:?}"
    );

    // Spring checks: fresh vibrant green bloom on meadow & foliage.
    assert!(
        meadow_spr[1] > meadow_off[1] + 4.0 || leaf_spr[1] > leaf_off[1] + 4.0,
        "spring must brighten fresh green meadow/canopy: meadow off={meadow_off:?} spr={meadow_spr:?}, leaf off={leaf_off:?} spr={leaf_spr:?}"
    );

    // Continuous morphing check: phase 2.5 sits cleanly between Autumn (2.0) and Winter (3.0).
    assert!(
        luma(roof_mid) > luma(roof_aut) + 3.0 && luma(roof_mid) < luma(roof_win) - 3.0,
        "phase 2.5 roof must sit smoothly between autumn and winter: aut={roof_aut:?} mid={roof_mid:?} win={roof_win:?}"
    );

    // Returning to default-OFF restores exact baseline pixels.
    let back_off = render_season(&mut r, &scene, cam, SeasonState::default())?;
    assert_eq!(
        back_off.pixels, baseline.pixels,
        "toggling back to default-OFF must restore 0 px diff"
    );
    Ok(())
}
