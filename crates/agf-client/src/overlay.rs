use crate::{Camera, egui};
use agf_core::transient::Cue;
use serde_json::Value;
pub struct Canvas<'a> {
    pub painter: &'a egui::Painter,
    pub camera: Camera,
    pub origin: [u32; 2],
    pub scale: f32,
}
impl Canvas<'_> {
    pub(crate) fn bounds(&self, shape: &crate::Shape) -> Option<egui::Rect> {
        let mut region = egui::Rect::NOTHING;
        let matrix = glam::Mat4::from_cols_array(&self.camera.matrix());
        for x in [shape.min[0], shape.max[0]] {
            for y in [shape.min[1], shape.max[1]] {
                for z in [shape.min[2], shape.max[2]] {
                    let world = shape.placement.model.transform_point3(glam::vec3(x, y, z));
                    let clip = matrix * world.extend(1.);
                    if clip.w <= 0. || clip.z < 0. || clip.z > clip.w {
                        continue;
                    }
                    let [u, v] = self.camera.project(world.to_array());
                    region.extend_with(egui::pos2(
                        (u + self.origin[0] as f32) / self.scale,
                        (v + self.origin[1] as f32) / self.scale,
                    ));
                }
            }
        }
        region.is_positive().then_some(region)
    }
    fn point(&self, p: &Value) -> Option<egui::Pos2> {
        let xy = self.camera.project([
            p["u"].as_f64()? as f32,
            p["h"].as_f64().unwrap_or(0.) as f32,
            p["v"].as_f64()? as f32,
        ]);
        Some(egui::pos2(
            (xy[0] + self.origin[0] as f32) / self.scale,
            (xy[1] + self.origin[1] as f32) / self.scale,
        ))
    }
    pub fn draw<'b>(&self, view: &Value, cues: impl Iterator<Item = &'b Cue>, now: u64) {
        let Ok(grid) = agf_core::visibility::VisibilityGrid::read(&view["visibility"]) else {
            return;
        };
        let visible = |p: &Value| {
            grid.as_ref().is_none_or(|g| {
                g.visible(
                    p["u"].as_f64().unwrap_or_default() as f32,
                    p["v"].as_f64().unwrap_or_default() as f32,
                )
            })
        };
        for layer in view["overlays"].as_array().into_iter().flatten() {
            let Some(points) = layer["points"].as_array() else {
                continue;
            };
            let uv = |p: &Value| {
                [
                    p["u"].as_f64().unwrap_or_default() as f32,
                    p["v"].as_f64().unwrap_or_default() as f32,
                ]
            };
            let closed = matches!(layer["kind"].as_str(), Some("polygon" | "range"));
            let crosses_fog = grid.as_ref().is_some_and(|g| {
                points
                    .windows(2)
                    .any(|pair| !g.visible_segment(uv(&pair[0]), uv(&pair[1])))
                    || (closed
                        && points.len() > 2
                        && !g.visible_segment(uv(points.last().unwrap()), uv(&points[0])))
            });
            if points.is_empty() || !points.iter().all(&visible) || crosses_fog {
                continue;
            }
            let rgba = serde_json::from_value::<[f32; 4]>(layer["rgba"].clone())
                .unwrap_or([1.; 4])
                .map(|c| (c * 255.).round() as u8);
            let color = egui::Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]);
            let stroke = egui::Stroke::new(2., color);
            let path: Vec<_> = points.iter().filter_map(|p| self.point(p)).collect();
            if path.is_empty() {
                continue;
            }
            match layer["kind"].as_str() {
                Some("label") => {
                    self.painter.text(
                        path[0],
                        egui::Align2::CENTER_BOTTOM,
                        layer["text"].as_str().unwrap_or_default(),
                        egui::FontId::proportional(15.),
                        color,
                    );
                }
                Some("polygon" | "range") if path.len() > 2 => {
                    self.painter.add(egui::Shape::closed_line(path, stroke));
                }
                _ => {
                    self.painter.add(egui::Shape::line(path, stroke));
                }
            }
        }
        for c in cues.filter(|c| c.payload["kind"] == "float_text" && c.until_ms > now) {
            let Some(p) = view["entities"]
                .as_array()
                .and_then(|v| v.iter().find(|v| v["id"] == c.payload["target_view_id"]))
                .map(|e| &e["pose"])
            else {
                continue;
            };
            if visible(p)
                && let Some(mut pos) = self.point(p)
            {
                pos.y -= 18. + (now.saturating_sub(c.started_ms) as f32 * 0.015).min(30.);
                self.painter.text(
                    pos,
                    egui::Align2::CENTER_BOTTOM,
                    c.payload["text"].as_str().unwrap_or_default(),
                    egui::FontId::proportional(16.),
                    egui::Color32::WHITE,
                );
            }
        }
    }
}
