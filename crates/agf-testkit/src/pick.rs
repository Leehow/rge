use agf_client::{Mode, Player, Scene, Shape, egui};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
pub struct Pick {
    scene: Scene,
    mode: Mode,
    pose: agf_core::camera::Pose,
    selection: Vec<String>,
    blocked: bool,
    ctx: egui::Context,
}
impl Pick {
    pub fn new(mode: Mode) -> Result<Self> {
        let mut project = agf_assets::Project::demo()?;
        let mut view: Value =
            serde_json::from_str(include_str!("../../../examples/valid/01-snapshot.json"))?;
        let view = &mut view["payload"]["view"];
        let mut entities = Vec::new();
        let mut camera = agf_client::projection::pose(&project, view, mode, None).unwrap();
        if mode == Mode::Diorama {
            camera.projection = agf_core::camera::Projection::Perspective;
            camera.distance = 10.;
            camera.pitch_rad = 0.;
            camera.yaw_rad = 0.;
            camera.focus.h = 1.5;
        }
        for (i, (prefab, id)) in [
            (
                "actor.investigator",
                if mode == Mode::Map {
                    "obj-back"
                } else {
                    "obj-hidden"
                },
            ),
            (
                "prop.door",
                if mode == Mode::Map {
                    "obj-front"
                } else {
                    "obj-wall"
                },
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let mut e = view["entities"][i].clone();
            e["object_id"] = json!(id);
            e["id"] = json!(format!("view-{id}"));
            e["prefab"] = json!(prefab);
            e["state"] = json!("default");
            e["actions"] = json!([]);
            e["pose"] =
                json!({"u":6,"v":if mode==Mode::Map{4.}else if i==0{5.}else{2.},"h":0,"yaw_rad":0});
            let key = if mode == Mode::Map { "2d" } else { "3d" };
            let b = &mut project.prefabs.get_mut(prefab).unwrap()["profiles"][key];
            let size = if mode == Mode::Map {
                json!([8, 6, 1])
            } else {
                json!([10, 4, 1])
            };
            b["size"] = size.clone();
            b["layer"] = json!(i);
            b["pivot"] = if mode == Mode::Map {
                json!([0.5, 0.5, 0])
            } else {
                json!([0.5, 0., 0.5])
            };
            b["states"] = json!({"default":{"tint":if i==0{[0.,0.,1.,1.]}else{[1.,0.,0.,1.]}}});
            b["pick"] = json!({"mode":"proxy","behavior":if mode==Mode::Diorama && i==1{"block"}else{"target"},
                "shape":if mode==Mode::Map{"rect"}else{"box"},"size":if mode==Mode::Map{json!([8,6])}else{size},"offset":if mode==Mode::Map{[0.,0.,0.]}else{[0.,2.,0.]}});
            entities.push(e);
        }
        // Reverse authored insertion; the 2D renderer must still put the higher layer in front.
        entities.reverse();
        view["entities"] = json!(entities);
        let (scene, _) = agf_client::projection::project(&project, view, mode, 0.)?;
        Ok(Self {
            scene,
            mode,
            pose: camera,
            selection: vec![],
            blocked: false,
            ctx: Default::default(),
        })
    }
    pub fn frame(
        &mut self,
        r: &mut agf_render::Renderer,
        events: Vec<egui::Event>,
    ) -> Result<wgpu::SubmissionIndex> {
        let ctx = self.ctx.clone();
        let size = r.size;
        let mut mode = self.mode;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size[0] as f32, size[1] as f32),
            )),
            time: Some(r.frame_id as f64 / 60.),
            events,
            ..Default::default()
        };
        let (out, vp) = agf_client::player_frame(&ctx, input, self, &mut mode, size);
        r.camera = Some(self.pose.camera(mode, [vp[2], vp[3]]));
        r.draw(&self.scene, mode, vp, true, Some((&ctx, out)), None)
    }
    pub fn input(
        &mut self,
        r: &mut agf_render::Renderer,
        e: &Value,
    ) -> Result<wgpu::SubmissionIndex> {
        let p = &e["position"];
        ensure!(p["kind"] == "pixel", "expected pixel");
        let x = p["x"].as_u64().context("x")?;
        let y = p["y"].as_u64().context("y")?;
        let pos = egui::pos2(x as f32, y as f32);
        let mut ticket = None;
        for pressed in [true, false] {
            ticket = Some(self.frame(
                r,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            )?);
        }
        if self.mode == Mode::Diorama {
            ensure!(
                self.blocked,
                "ray did not physically intersect the foreground blocker"
            )
        } else {
            let cap = r.capture()?;
            let off = (y as usize * cap.size[0] as usize + x as usize) * 4;
            ensure!(
                cap.pixels[off] > cap.pixels[off + 2],
                "rendered front color and pick order disagree"
            )
        }
        Ok(ticket.unwrap())
    }
    pub fn inspect(&self) -> Value {
        json!({"semantic":{"selection":self.selection},"input":{"hit_blocker":self.blocked}})
    }
}
impl Player for Pick {
    fn scene(&self) -> &Scene {
        &self.scene
    }
    fn pose(&self, _: Mode) -> Option<agf_core::camera::Pose> {
        Some(self.pose)
    }
    fn panel(&mut self, _: &mut egui::Ui) {}
    fn pick(&mut self, target: &Shape) {
        self.blocked = target.cell.is_none() && target.object.is_none();
        self.selection = target.object.iter().cloned().collect();
    }
}
