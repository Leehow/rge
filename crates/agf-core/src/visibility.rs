//! Observer-visible map cells. GPU upload and picking use the same axis order.
use anyhow::{Context, Result, ensure};
use serde_json::Value;

#[derive(Debug, PartialEq)]
pub struct VisibilityGrid {
    pub size: [u32; 2],
    pub origin: [f32; 2],
    pub cell_size: f32,
    pub cells: Vec<u8>,
}
impl VisibilityGrid {
    pub fn read(v: &Value) -> Result<Option<Self>> {
        if v["mode"] != "grid" {
            return Ok(None);
        }
        let dimension = |k: &str| -> Result<u32> {
            let n = v[k].as_u64().context("visibility grid dimension")?;
            ensure!((1..=256).contains(&n), "invalid visibility grid dimension");
            Ok(n as u32)
        };
        let size = [dimension("width")?, dimension("height")?];
        let mut cells = vec![0; (size[0] * size[1]) as usize];
        for (key, level) in [("explored_cells", 1), ("visible_cells", 2)] {
            for id in v[key].as_array().context("visibility cells")? {
                let i = usize::try_from(id.as_u64().context("visibility cell index")?)?;
                *cells.get_mut(i).context("visibility cell outside grid")? = level;
            }
        }
        let cell_size = v["cell_size"].as_f64().context("visibility cell size")? as f32;
        let origin = [
            v["origin"]["u"].as_f64().context("visibility origin u")? as f32,
            v["origin"]["v"].as_f64().context("visibility origin v")? as f32,
        ];
        ensure!(
            cell_size.is_finite() && cell_size > 0. && origin.into_iter().all(f32::is_finite),
            "invalid visibility coordinates"
        );
        Ok(Some(Self {
            size,
            origin,
            cell_size,
            cells,
        }))
    }
    pub fn visible(&self, u: f32, v: f32) -> bool {
        let [x, y] = self.cell([u, v]);
        self.visible_cell(x, y)
    }
    fn cell(&self, uv: [f32; 2]) -> [i32; 2] {
        std::array::from_fn(|a| ((uv[a] - self.origin[a]) / self.cell_size).floor() as i32)
    }
    fn visible_cell(&self, x: i32, y: i32) -> bool {
        x >= 0
            && y >= 0
            && x < self.size[0] as i32
            && y < self.size[1] as i32
            && self.cells[(y as u32 * self.size[0] + x as u32) as usize] == 2
    }
    /// Traverse the cells actually crossed by an overlay segment.
    pub fn visible_segment(&self, a: [f32; 2], b: [f32; 2]) -> bool {
        if !self.visible(a[0], a[1]) || !self.visible(b[0], b[1]) {
            return false;
        }
        let mut pos = self.cell(a);
        let end = self.cell(b);
        let delta = [b[0] - a[0], b[1] - a[1]];
        let step = delta.map(|v| v.signum() as i32);
        while pos != end {
            let crossing = |i: usize| {
                if pos[i] == end[i] {
                    return f64::INFINITY;
                }
                let edge = pos[i] + i32::from(step[i] > 0);
                (f64::from(self.origin[i]) + f64::from(edge) * f64::from(self.cell_size)
                    - f64::from(a[i]))
                    / f64::from(delta[i])
            };
            let x = crossing(0);
            let y = crossing(1);
            if x <= y {
                pos[0] += step[0];
            }
            if y <= x {
                pos[1] += step[1];
            }
            if !self.visible_cell(pos[0], pos[1]) {
                return false;
            }
        }
        true
    }
}
