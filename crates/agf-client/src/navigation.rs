use crate::{Camera, Mode, Player, egui};
use agf_core::camera::{Pose, Projection};
#[derive(Clone, Copy)]
struct State {
    initial: Pose,
    current: Pose,
}
fn key(mode: Mode) -> egui::Id {
    egui::Id::unique(("viewport-camera", mode == Mode::Diorama))
}
pub fn camera(ctx: &egui::Context, player: &impl Player, mode: Mode, size: [u32; 2]) -> Camera {
    current(ctx, player, mode).map_or_else(|| player.camera(mode, size), |p| p.camera(mode, size))
}
pub(super) fn current(ctx: &egui::Context, player: &impl Player, mode: Mode) -> Option<Pose> {
    let base = player.pose(mode)?;
    let state = ctx.data_mut(|d| d.get_temp::<State>(key(mode)));
    Some(
        state
            .filter(|s| s.initial == base)
            .map_or(base, |s| s.current),
    )
}
pub fn control(
    ui: &egui::Ui,
    response: &egui::Response,
    player: &impl Player,
    mode: Mode,
    vp: [u32; 4],
    scale: f32,
) {
    let Some(base) = player.pose(mode) else {
        return;
    };
    let id = key(mode);
    let mut pose = ui
        .ctx()
        .data_mut(|d| d.get_temp::<State>(id))
        .filter(|s| s.initial == base)
        .map_or(base, |s| s.current);
    if response.has_focus() {
        for (key, [du, dv]) in [
            (egui::Key::W, [0., -1.]),
            (egui::Key::S, [0., 1.]),
            (egui::Key::A, [-1., 0.]),
            (egui::Key::D, [1., 0.]),
        ] {
            if ui.input(|i| i.key_pressed(key)) {
                pose.focus.u += du;
                pose.focus.v += dv;
                #[cfg(feature = "window-tests")]
                ui.ctx().data_mut(|d| {
                    d.get_temp_mut_or_default::<(u64, u64)>(egui::Id::unique("agf-map-events"))
                        .0 += 1
                });
            }
        }
    }
    let size = [vp[2], vp[3]];
    if response.hovered()
        && let Some(pos) = response.hover_pos()
    {
        let coords = [pos.x * scale - vp[0] as f32, pos.y * scale - vp[1] as f32];
        let zoom = ui.input(|i| i.smooth_scroll_delta.y);
        if zoom != 0. {
            let before = pose.camera(mode, size).ground(coords);
            let factor = (-zoom * 0.004).exp();
            if pose.projection == Projection::Perspective {
                pose.distance = (pose.distance * factor)
                    .clamp(pose.controls.min_distance, pose.controls.max_distance);
            } else {
                pose.ortho_height = (pose.ortho_height * factor).clamp(
                    pose.controls.min_ortho_height,
                    pose.controls.max_ortho_height,
                );
            }
            if let (Some(a), Some(b)) = (before, pose.camera(mode, size).ground(coords)) {
                pose.focus.u += a[0] - b[0];
                pose.focus.v += a[1] - b[1];
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Home))
            || response.double_clicked_by(egui::PointerButton::Middle)
        {
            pose = base
        }
    }
    let secondary = response.dragged_by(egui::PointerButton::Secondary);
    let pan = response.dragged_by(egui::PointerButton::Middle) || secondary && mode == Mode::Map;
    if pan || secondary {
        let delta = ui.input(|i| i.pointer.delta()) * scale;
        if pan {
            let camera = pose.camera(mode, size);
            let center = [size[0] as f32 * 0.5, size[1] as f32 * 0.5];
            if let (Some(a), Some(b)) = (
                camera.ground(center),
                camera.ground([center[0] + delta.x, center[1] + delta.y]),
            ) {
                pose.focus.u += a[0] - b[0];
                pose.focus.v += a[1] - b[1];
            }
        } else {
            pose.yaw_rad -= delta.x * 0.006 / scale;
            pose.pitch_rad = (pose.pitch_rad + delta.y * 0.005 / scale)
                .clamp(pose.controls.min_pitch_rad, pose.controls.max_pitch_rad);
        }
    }
    let bounds = player.scene().bounds;
    pose.focus.u = pose.focus.u.clamp(bounds[0], bounds[2]);
    pose.focus.v = pose.focus.v.clamp(bounds[1], bounds[3]);
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            id,
            State {
                initial: base,
                current: pose,
            },
        )
    });
}
