//! Validate a complete ordered edit set, then commit by moving validated records.
//! Read-only view snapshots held by the player remain stable through Arc copy-on-write.
use super::replay::{unique, validate_fog, values};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

#[derive(Default)]
pub(super) struct Indices {
    entities: HashMap<String, usize>,
    overlays: HashMap<String, usize>,
}
fn index(items: &[Value]) -> HashMap<String, usize> {
    items
        .iter()
        .enumerate()
        .map(|(i, v)| (v["id"].as_str().unwrap().into(), i))
        .collect()
}
struct Changes<'a> {
    current: &'a HashMap<String, usize>,
    modified: HashMap<&'a str, bool>,
    count: usize,
}
impl<'a> Changes<'a> {
    fn new(current: &'a HashMap<String, usize>) -> Self {
        Self {
            current,
            modified: HashMap::new(),
            count: current.len(),
        }
    }
    fn apply(&mut self, id: &'a str, present: bool, missing: &str) -> Result<()> {
        let existed = self
            .modified
            .get(id)
            .copied()
            .unwrap_or_else(|| self.current.contains_key(id));
        ensure!(present || existed, "{missing}");
        if existed != present {
            self.modified.insert(id, present);
            if present {
                self.count += 1
            } else {
                self.count -= 1
            }
        }
        Ok(())
    }
}
impl Indices {
    pub(super) fn from_view(v: &Value) -> Self {
        Self {
            entities: index(v["entities"].as_array().unwrap()),
            overlays: index(v["overlays"].as_array().unwrap()),
        }
    }
    pub(super) fn patch(&mut self, view: &mut Arc<Value>, ops: Vec<Value>) -> Result<()> {
        let mut entities = Changes::new(&self.entities);
        let mut overlays = Changes::new(&self.overlays);
        let mut ui = None;
        let mut visibility = None;
        for op in &ops {
            match op["op"].as_str().unwrap() {
                "ui.replace" => ui = Some(&op["ui"]),
                "visibility.replace" => visibility = Some(&op["visibility"]),
                "entity.upsert" => entities.apply(
                    op["entity"]["id"].as_str().unwrap(),
                    true,
                    "UNKNOWN_VIEW_ENTITY",
                )?,
                "entity.remove" => {
                    entities.apply(op["id"].as_str().unwrap(), false, "UNKNOWN_VIEW_ENTITY")?
                }
                "overlay.upsert" => overlays.apply(
                    op["overlay"]["id"].as_str().unwrap(),
                    true,
                    "UNKNOWN_OVERLAY",
                )?,
                "overlay.remove" => {
                    overlays.apply(op["id"].as_str().unwrap(), false, "UNKNOWN_OVERLAY")?
                }
                _ => unreachable!("wire schema only admits six operations"),
            }
        }
        ensure!(
            entities.count <= 10000 && overlays.count <= 128,
            "view collection budget exceeded"
        );
        if let Some(ui) = ui {
            unique(values(ui, "log")?, "message_id")?
        }
        if let Some(fog) = visibility {
            validate_fog(fog)?
        }
        let view = Arc::make_mut(view);
        for mut op in ops {
            let category = op["op"].as_str().unwrap();
            let (indices, array, field, upsert) = match category {
                "entity.upsert" => (&mut self.entities, "entities", "entity", true),
                "entity.remove" => (&mut self.entities, "entities", "entity", false),
                "overlay.upsert" => (&mut self.overlays, "overlays", "overlay", true),
                "overlay.remove" => (&mut self.overlays, "overlays", "overlay", false),
                "ui.replace" => {
                    view["ui"] = op["ui"].take();
                    continue;
                }
                "visibility.replace" => {
                    view["visibility"] = op["visibility"].take();
                    continue;
                }
                _ => unreachable!(),
            };
            let items = view[array].as_array_mut().unwrap();
            if upsert {
                let item = op[field].take();
                let id = item["id"].as_str().unwrap();
                if let Some(&i) = indices.get(id) {
                    items[i] = item
                } else {
                    indices.insert(id.into(), items.len());
                    items.push(item)
                }
            } else {
                let i = indices.remove(op["id"].as_str().unwrap()).unwrap();
                items.remove(i);
                for (n, item) in items[i..].iter().enumerate() {
                    *indices.get_mut(item["id"].as_str().unwrap()).unwrap() = i + n;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_protocol::Envelope;
    use serde_json::json;
    #[test]
    fn ordered_removal_reinsertion_and_late_failure_preserve_snapshots() {
        let mut r = crate::replay::Replica::default();
        r.apply(
            Envelope::decode(include_str!("../../../examples/valid/01-snapshot.json")).unwrap(),
        )
        .unwrap();
        let before = r.shared_view();
        let mut door = before["entities"][1].clone();
        door["state"] = json!("open");
        let mut extra = door.clone();
        extra["id"] = json!("third");
        let envelope = |seq, base, rev, ops: Value| {
            Envelope::decode(&json!({"protocol":"agf/0.1","session_id":"session-demo-001","epoch":"2b65442c-2d8d-4d16-9916-2bbac7f10001","seq":seq,"delivery":"live","type":"view.patch","payload":{"base_revision":base,"revision":rev,"ops":ops}}).to_string()).unwrap()
        };
        r.apply(envelope(2,0,1,json!([{"op":"entity.remove","id":door["id"]},{"op":"entity.upsert","entity":extra},{"op":"entity.upsert","entity":door}]))).unwrap();
        assert_eq!(before["entities"].as_array().unwrap().len(), 2);
        assert_eq!(before["entities"][1]["state"], "closed");
        assert_eq!(r.view()["entities"][1]["id"], "third");
        assert_eq!(r.view()["entities"][2]["state"], "open");
        let stable = r.shared_view();
        let invalid = envelope(
            3,
            1,
            2,
            json!([{"op":"entity.remove","id":"third"},{"op":"entity.remove","id":"third"}]),
        );
        assert!(r.apply(invalid).is_err());
        assert!(Arc::ptr_eq(&stable, &r.shared_view()));
        assert_eq!(r.revision, Some(1));
    }
}
