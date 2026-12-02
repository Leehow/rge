//! Build commands strictly from the actions exposed by the current observer view.
use crate::egui;
use serde_json::{Value, json};

pub fn targets(
    kind: &str,
    object: Option<&str>,
    selected: &[String],
    point: Option<[f32; 2]>,
    scene: &Value,
) -> Option<Value> {
    match kind {
        "none" => Some(json!([])),
        "object" => Some(json!([{"kind":"object","object_id":object?}])),
        "point" => {
            let [u, v] = point?;
            Some(json!([{"kind":"point","scene_id":scene,"position":{"u":u,"v":v,"h":0}}]))
        }
        "selection" if !selected.is_empty() => Some(json!(
            selected
                .iter()
                .map(|s| json!({"kind":"object","object_id":s}))
                .collect::<Vec<_>>()
        )),
        _ => None,
    }
}
fn parse(field: &Value, text: &str) -> Option<Value> {
    let num = |v: f64| {
        v.is_finite()
            && field["minimum"].as_f64().is_none_or(|n| v >= n)
            && field["maximum"].as_f64().is_none_or(|n| v <= n)
    };
    match field["value_type"].as_str()? {
        "integer" => {
            let n = text.parse::<i64>().ok()?;
            num(n as f64).then(|| json!(n))
        }
        "number" => {
            let n = text.parse::<f64>().ok()?;
            num(n).then(|| json!(n))
        }
        "boolean" => Some(json!(text.parse::<bool>().ok()?)),
        "enum" => field["options"]
            .as_array()?
            .iter()
            .any(|v| v == text)
            .then(|| json!(text)),
        "string" if !text.is_empty() || field["required"] != true => Some(json!(text)),
        _ => None,
    }
}
pub fn action(ui: &mut egui::Ui, a: &Value, target: Option<Value>, enabled: bool) -> Option<Value> {
    let label = a["label"].as_str()?;
    let fields = a["fields"].as_array()?;
    let mut args = json!({});
    let mut valid = true;
    for field in fields {
        let key = field["key"].as_str()?;
        let id = ui.make_persistent_id((key, field.to_string()));
        let default = &field["default"];
        let mut included = field["required"] == true
            || ui
                .ctx()
                .data_mut(|d| d.get_temp::<bool>(id.with("include")))
                .unwrap_or(!default.is_null());
        let mut text = ui
            .ctx()
            .data_mut(|d| d.get_temp::<String>(id))
            .unwrap_or_else(|| {
                if let Some(s) = default.as_str() {
                    s.into()
                } else if !default.is_null() {
                    default.to_string()
                } else {
                    match field["value_type"].as_str() {
                        Some("boolean") => "false".into(),
                        Some("enum") => field["options"][0].as_str().unwrap_or_default().into(),
                        _ => String::new(),
                    }
                }
            });
        let field_label = field["label"].as_str()?;
        if field["required"] == true {
            ui.label(field_label);
        } else {
            ui.checkbox(&mut included, field_label);
        }
        ui.ctx()
            .data_mut(|d| d.insert_temp(id.with("include"), included));
        if !included {
            continue;
        }
        match field["value_type"].as_str()? {
            "boolean" => {
                let mut b = text == "true";
                ui.checkbox(&mut b, "是");
                text = b.to_string();
            }
            "enum" => {
                egui::ComboBox::from_id_salt(id)
                    .selected_text(&text)
                    .show_ui(ui, |ui| {
                        for opt in field["options"].as_array().unwrap() {
                            let s = opt.as_str().unwrap();
                            ui.selectable_value(&mut text, s.to_owned(), s);
                        }
                    });
            }
            _ => {
                ui.add(egui::TextEdit::singleline(&mut text).id(id.with("value")));
            }
        }
        if let Some(value) = parse(field, &text) {
            args[key] = value;
        } else {
            valid = false;
        }
        ui.ctx().data_mut(|d| d.insert_temp(id, text));
    }
    let button = ui.add_enabled(
        enabled && a["enabled"] == true && target.is_some() && valid,
        egui::Button::new(label),
    );
    if let Some(reason) = a["disabled_reason"].as_str() {
        button.clone().on_disabled_hover_text(reason);
    }
    button
        .clicked()
        .then(|| json!({"kind":"action","action_id":a["action_id"],"targets":target,"args":args}))
}

pub fn details(ui: &mut egui::Ui, view: &Value) {
    let data = &view["ui"];
    if let Some(status) = data["status_text"].as_str().filter(|s| !s.is_empty()) {
        ui.label(status);
    }
    let inspect = &data["inspection"];
    if let Some(title) = inspect["title"].as_str() {
        ui.collapsing(title, |ui| {
            for f in inspect["fields"].as_array().into_iter().flatten() {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(f["label"].as_str().unwrap_or_default());
                    ui.label(f["value"].as_str().unwrap_or_default());
                });
            }
        });
    }
    if let Some(items) = data["inventory"].as_array().filter(|v| !v.is_empty()) {
        ui.collapsing("物品", |ui| {
            for item in items {
                ui.label(format!(
                    "{} × {}",
                    item["label"].as_str().unwrap_or_default(),
                    item["count"]
                ));
            }
        });
    }
}
pub(crate) fn select_object(
    selection: &mut Vec<String>,
    target: Option<&crate::Shape>,
    shift: bool,
) {
    if !shift {
        selection.clear();
    }
    if let Some(id) = target.and_then(|s| s.object.as_ref()) {
        if let Some(i) = selection.iter().position(|s| s == id) {
            selection.remove(i);
        } else if selection.len() < 256 {
            selection.push(id.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_inputs_and_targets_obey_descriptor() {
        let f = json!({"value_type":"integer","minimum":2,"maximum":4});
        assert_eq!(parse(&f, "3"), Some(json!(3)));
        assert!(parse(&f, "1").is_none());
        assert!(parse(&f, "2.5").is_none());
        assert!(parse(&json!({"value_type":"number"}), "NaN").is_none());
        assert!(parse(&json!({"value_type":"enum","options":["A","B"]}), "C").is_none());
        assert_eq!(
            targets(
                "selection",
                None,
                &["b".into(), "a".into()],
                None,
                &json!("scene")
            )
            .unwrap(),
            json!([{"kind":"object","object_id":"b"},{"kind":"object","object_id":"a"}])
        );
        assert!(targets("point", None, &[], None, &json!("scene")).is_none());
    }
}
