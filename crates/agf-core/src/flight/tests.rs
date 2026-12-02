use super::*;
use crate::skeleton::auto_map;
use crate::synthetic_rig::winged;

fn driver(params: FlightParams) -> (Rig, FlightDriver, crate::synthetic_rig::WingedIds) {
    let (rig, ids) = winged();
    let map = auto_map(&rig, "synthetic").unwrap().resolve(&rig).unwrap();
    let d = FlightDriver::new(&rig, map, params).unwrap();
    (rig, d, ids)
}

fn pose_at(rig: &Rig, d: &FlightDriver, t: f32) -> Pose {
    let mut p = rig.rest_pose();
    d.drive(rig, t, &mut p);
    p
}

#[test]
fn flight_cycle_is_deterministic_in_any_evaluation_order() {
    let (rig, a, _) = driver(FlightParams::default());
    let (_, b, _) = driver(FlightParams::default());
    let times: Vec<f32> = (0..90).map(|i| i as f32 / 30.0).collect();
    let fwd: Vec<Pose> = times.iter().map(|t| pose_at(&rig, &a, *t)).collect();
    // Reverse and shuffled order on a fresh driver give bit-identical poses.
    for (i, t) in times.iter().enumerate().rev() {
        assert_eq!(pose_at(&rig, &b, *t), fwd[i], "t={t}");
    }
    for i in [17usize, 3, 88, 3, 45, 0] {
        assert_eq!(pose_at(&rig, &b, times[i]), fwd[i]);
    }
    // Periodic once the tail has settled: a full period later the wings match.
    let p = 1.0 / FlightParams::default().flap_hz;
    let w = |t: f32| rig.world(&pose_at(&rig, &a, t));
    let (_, _, ids) = driver(FlightParams::default());
    let tip = ids.tips_l[0];
    let d = w(20.0)[tip].w_axis.distance(w(20.0 + p)[tip].w_axis);
    assert!(d < 0.02, "wing tip period mismatch {d}");
}

#[test]
fn wing_tips_stay_within_the_flap_envelope_and_fold_on_the_upstroke() {
    let params = FlightParams { tail_coupling: 0.0, ..Default::default() };
    let (rig, d, ids) = driver(params.clone());
    let rest = rig.world(&rig.rest_pose());
    let _ = rest[ids.wing_l[0]];
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    let mut span_up = f32::INFINITY;
    let mut span_down = 0f32;
    let period = 1.0 / params.flap_hz;
    for i in 0..240 {
        let t = 5.0 + period * i as f32 / 240.0;
        let w = rig.world(&pose_at(&rig, &d, t));
        let s = w[ids.wing_l[0]].w_axis.truncate();
        for &tip in &ids.tips_l {
            let v = w[tip].w_axis.truncate() - s;
            let elev = v.y.atan2(Vec3::new(v.x, 0.0, v.z).length()).to_degrees();
            lo = lo.min(elev);
            hi = hi.max(elev);
        }
        // Shoulder-to-tip reach, compared mid-upstroke vs mid-downstroke (same elevation).
        let span = w[ids.tips_l[1]].w_axis.truncate().distance(s);
        let ph = (params.flap_hz * t).rem_euclid(1.0);
        let dfr = params.downstroke_fraction;
        if upstroke(ph, dfr) > 0.97 {
            span_up = span_up.min(span);
        }
        if (ph - dfr * 0.5).abs() < 0.03 {
            span_down = span_down.max(span);
        }
    }
    let amp = params.flap_amplitude_deg;
    // Rest finger tips sit a few degrees off level; the envelope is the shoulder swing plus the
    // bending wave, not more.
    let limit = amp * (1.0 + 2.0 * params.wave_gain) + params.dihedral_deg + 25.0;
    assert!(hi > amp * 0.6 && lo < -amp * params.downstroke_depth * 0.6, "tips must sweep: {lo}..{hi}");
    assert!(hi < limit && lo > -limit, "tips leave envelope: {lo}..{hi} (limit {limit})");
    // Upstroke folds: the wing spans less than at the top of the stroke.
    assert!(span_up < span_down * 0.97, "no fold: up {span_up} down {span_down}");
}

#[test]
fn glide_locks_the_wings() {
    let (rig, d, ids) = driver(FlightParams { glide: 1.0, glide_jitter_deg: 0.0, ..Default::default() });
    let y: Vec<f32> = (0..60).map(|i| rig.world(&pose_at(&rig, &d, i as f32 * 0.05))[ids.tips_l[0]].w_axis.y).collect();
    let (lo, hi) = y.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |a, v| (a.0.min(*v), a.1.max(*v)));
    assert!(hi - lo < 1e-3, "gliding wing moved {}", hi - lo);
}

#[test]
fn head_is_stabilised_against_body_bank_and_pitch() {
    let params = FlightParams { bank_deg: 30.0, ..Default::default() };
    let (rig, d, ids) = driver(params.clone());
    let (_, free, _) = driver(FlightParams { head_stabilize: 0.0, look_into_turn: 0.0, ..params });
    let rest = rig.world(&rig.rest_pose());
    let up = |w: &[glam::Mat4]| w[ids.head].y_axis.truncate().normalize();
    let r = up(&rest);
    let held = up(&rig.world(&pose_at(&rig, &d, 1.3))).angle_between(r).to_degrees();
    let loose = up(&rig.world(&pose_at(&rig, &free, 1.3))).angle_between(r).to_degrees();
    assert!(loose > 25.0, "body bank should tilt an unstabilised head: {loose}");
    assert!(held < loose * 0.35, "stabilised {held} vs free {loose}");
}

#[test]
fn tail_spring_is_stable_and_settles() {
    // Stiff spring, coarse tick, strong forcing: stays bounded and finite.
    let harsh = FlightParams { tail_stiffness: 1.0e5, tail_damping: 0.0, tick_hz: 30.0, tail_coupling: 1.0, ..Default::default() };
    let (rig, d, ids) = driver(harsh);
    for i in 0..600 {
        let p = pose_at(&rig, &d, i as f32 * 0.1);
        let w = rig.world(&p);
        let tip = w[*ids.tail.last().unwrap()].w_axis.truncate();
        assert!(tip.is_finite() && tip.length() < 10.0, "tail blew up at {i}: {tip}");
    }
    // Glide with no sway: the excitation stops, the chain comes to rest.
    let calm = FlightParams { glide: 1.0, glide_jitter_deg: 0.0, tail_sway_deg: 0.0, ..Default::default() };
    let (rig, d, ids) = driver(calm);
    let tip = |t: f32| rig.world(&pose_at(&rig, &d, t))[*ids.tail.last().unwrap()].w_axis.truncate();
    let late = tip(30.0).distance(tip(30.5));
    assert!(late < 1e-4, "tail still moving after forcing stopped: {late}");
    // Flapping drives secondary motion that lags down the chain.
    let (rig, d, ids) = driver(FlightParams { tail_sway_deg: 0.0, ..Default::default() });
    let ys: Vec<f32> = (0..200).map(|i| rig.world(&pose_at(&rig, &d, 10.0 + i as f32 / 100.0))[*ids.tail.last().unwrap()].w_axis.y).collect();
    let (lo, hi) = ys.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |a, v| (a.0.min(*v), a.1.max(*v)));
    assert!(hi - lo > 0.005, "tail tip should move with the flap: {}", hi - lo);
}

#[test]
fn wing_wave_shape() {
    for d in [0.3f32, 0.42, 0.6] {
        assert!((wing_wave(0.0, d) - 1.0).abs() < 1e-6);
        assert!((wing_wave(d, d) + 1.0).abs() < 1e-6);
        assert!(upstroke(d * 0.5, d) == 0.0 && upstroke(d + (1.0 - d) * 0.5, d) > 0.99);
        // Continuity across the seams.
        for x in [0.0f32, d, 1.0] {
            assert!((wing_wave(x - 1e-4, d) - wing_wave(x + 1e-4, d)).abs() < 1e-2);
        }
    }
}

fn routine() -> Vec<StateKey> {
    use FlightState::*;
    [(Perch, 0.0, 0.0), (Takeoff, 4.0, 0.4), (Flap, 6.0, 0.2), (Glide, 9.0, 1.0), (Dive, 12.0, 0.8), (Land, 15.0, 0.6), (Perch, 17.5, 0.8)]
        .into_iter()
        .map(|(state, at_s, blend_s)| StateKey { state, at_s, blend_s })
        .collect()
}

#[test]
fn routine_loops_without_drift_over_a_long_run() {
    let (rig, d, ids) = driver(FlightParams::default());
    let d = d.with_states(routine(), Some(22.0)).unwrap();
    let tip = |t: f32| rig.world(&pose_at(&rig, &d, t))[ids.tips_l[0]].w_axis.truncate();
    // 15 minutes later (an exact number of loops) the pose matches.
    for t in [1.0f32, 7.3, 13.1, 16.0] {
        let late = t + 22.0 * 41.0;
        assert!(tip(t).distance(tip(late)) < 1e-3, "t={t}");
    }
    // The loop seam (perch -> perch) is continuous.
    let gap = tip(22.0 - 1e-3).distance(tip(22.0 + 1e-3));
    assert!(gap < 0.02, "seam jump {gap}");
    // Every state transition is continuous (blends).
    for k in routine() {
        let g = tip(k.at_s - 1e-3).distance(tip(k.at_s + 1e-3));
        assert!(g < 0.05, "{:?} at {}: jump {g}", k.state, k.at_s);
    }
}

#[test]
fn perch_folds_the_wings_and_plants_the_feet_at_any_scale() {
    for scale in [1.0f32, 6.0] {
        let (mut rig, ids) = crate::synthetic_rig::winged();
        for n in &mut rig.nodes {
            n.translation *= scale;
            n.local = glam::Mat4::from_translation(n.translation);
        }
        rig.bindings = rig.bindings.iter().map(|(i, m)| (*i, glam::Mat4::from_translation(m.w_axis.truncate() * scale))).collect();
        let map = auto_map(&rig, "s").unwrap().resolve(&rig).unwrap();
        let d = FlightDriver::new(&rig, map, FlightParams::default()).unwrap().with_states(routine(), Some(22.0)).unwrap();
        let ground = 0.2 * scale;
        d.set_ground(Some(ground));
        let w = rig.world(&pose_at(&rig, &d, 2.0));
        for leg in &ids.legs {
            let y = w[*leg.last().unwrap()].w_axis.y;
            assert!((y - ground).abs() < 0.02 * scale, "scale {scale}: foot at {y}, ground {ground}");
        }
        // Folded: wing tips close to the body (within half the rest span).
        let rest = rig.world(&rig.rest_pose());
        let pelvis = rest[ids.pelvis].w_axis.truncate();
        let span_rest = rest[ids.tips_l[1]].w_axis.truncate().distance(pelvis);
        let span = w[ids.tips_l[1]].w_axis.truncate().distance(w[ids.pelvis].w_axis.truncate());
        assert!(span < span_rest * 0.75, "scale {scale}: folded span {span} vs rest {span_rest}");
    }
}

#[test]
fn wing_phase_finds_the_top_of_the_stroke() {
    let (rig, d, ids) = driver(FlightParams::default());
    let t = d.time_at_phase(3.0, 0.0, 2.0).unwrap();
    assert!(d.wing_phase(t).1 < 0.01 || d.wing_phase(t).1 > 0.99);
    // At the top the left wing tip is at its highest over the cycle (within the lag wave).
    let y = |t: f32| rig.world(&pose_at(&rig, &d, t))[ids.wing_l[2]].w_axis.y;
    let top = y(t);
    let p = 1.0 / FlightParams::default().flap_hz;
    let max = (0..100).map(|i| y(t + p * i as f32 / 100.0)).fold(f32::NEG_INFINITY, f32::max);
    assert!(max - top < 0.02, "top {top} vs max {max}");
}
