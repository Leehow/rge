//! Validation for the shared wire contract. Only protocol counters require integer tokens.
use super::{WIRE, count};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::LazyLock;

fn validator(view_only: bool) -> jsonschema::Validator {
    let mut schema: Value =
        serde_json::from_str(include_str!("../../../schemas/agf-v0.1.schema.json"))
            .expect("bundled wire schema");
    if view_only {
        schema.as_object_mut().unwrap().remove("oneOf");
        schema["$ref"] = json!("#/$defs/View");
    }
    jsonschema::draft202012::new(&schema).expect("valid bundled wire schema")
}
static WIRE_SCHEMA: LazyLock<jsonschema::Validator> = LazyLock::new(|| validator(false));
static VIEW_SCHEMA: LazyLock<jsonschema::Validator> = LazyLock::new(|| validator(true));

// Each PatchOp alternative has a different required constant discriminator. Compile
// those original branches once so a busy stream need not try the other five shapes.
struct PatchValidators {
    envelope: jsonschema::Validator,
    ops: std::collections::HashMap<String, jsonschema::Validator>,
}
static PATCH: LazyLock<PatchValidators> = LazyLock::new(|| {
    let mut doc: Value =
        serde_json::from_str(include_str!("../../../schemas/agf-v0.1.schema.json")).unwrap();
    doc.as_object_mut().unwrap().remove("oneOf");
    let variants = doc["$defs"]["PatchOp"]["oneOf"].as_array().unwrap();
    let mut ops = std::collections::HashMap::new();
    for op in variants {
        let mut branch = op.clone();
        branch["$defs"] = doc["$defs"].clone();
        let kind = op["properties"]["op"]["const"].as_str().unwrap();
        assert!(op["required"].as_array().unwrap().contains(&json!("op")));
        assert!(
            ops.insert(kind.into(), jsonschema::draft202012::new(&branch).unwrap())
                .is_none()
        );
    }
    doc["$ref"] = json!("#/$defs/PatchEnvelope");
    doc["$defs"]["Patch"]["properties"]["ops"]["items"] = Value::Bool(true);
    PatchValidators {
        envelope: jsonschema::draft202012::new(&doc).unwrap(),
        ops,
    }
});

static COMMAND_SCHEMA: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let mut schema: Value = serde_json::from_str(include_str!("../../../schemas/agf-v0.1.schema.json")).expect("bundled wire schema");
    schema.as_object_mut().unwrap().remove("oneOf");
    schema["$ref"] = json!("#/$defs/PlayerCommand");
    jsonschema::draft202012::new(&schema).expect("valid bundled wire schema")
});

/// Validate a client `player.command` (tactical `move` / `action` inputs included).
pub fn validate_command(value: &Value) -> Result<()> {
    COMMAND_SCHEMA.validate(value).map_err(|e| anyhow::anyhow!("invalid player.command at {}: {e}", e.instance_path()))
}

pub fn validate_view(value: &Value) -> Result<()> {
    VIEW_SCHEMA
        .validate(value)
        .map_err(|e| anyhow::anyhow!("invalid view at {}", e.instance_path()))
}
pub fn validate(value: &Value) -> Result<()> {
    let valid = if value["type"] == "view.patch" {
        PATCH.envelope.is_valid(value)
            && value["payload"]["ops"].as_array().is_some_and(|ops| {
                ops.iter().all(|op| {
                    op["op"]
                        .as_str()
                        .and_then(|kind| PATCH.ops.get(kind))
                        .is_some_and(|v| v.is_valid(op))
                })
            })
    } else {
        WIRE_SCHEMA.is_valid(value)
    };
    if !valid {
        WIRE_SCHEMA
            .validate(value)
            .map_err(|e| anyhow::anyhow!("invalid wire document at {}", e.instance_path()))?;
        anyhow::bail!("wire validator dispatch mismatch");
    }
    let p = &value["payload"];
    if value.get("seq").is_some() {
        count(&value["seq"])?;
    }
    match value["type"].as_str() {
        Some("view.snapshot") => {
            count(&p["revision"])?;
        }
        Some("view.patch") => {
            count(&p["revision"])?;
            count(&p["base_revision"])?;
        }
        Some("presentation") => {
            count(&p["after_revision"])?;
        }
        Some("narration.delta") => {
            count(&p["chunk_index"])?;
        }
        Some("command.result") if !p["applied_revision"].is_null() => {
            count(&p["applied_revision"])?;
        }
        Some("command.status") if !value["result"]["applied_revision"].is_null() => {
            count(&value["result"]["applied_revision"])?;
        }
        Some("player.command") => {
            count(&value["observed_revision"])?;
        }
        _ => {}
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize)]
pub struct Limits {
    pub max_snapshot_bytes: usize,
    pub max_patch_bytes: usize,
    pub max_ops: usize,
    pub max_pending_commands: usize,
    pub dedup_retention_ms: u64,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Session {
    pub session_id: String,
    pub epoch: String,
    pub capabilities: Vec<String>,
    pub controlled_actor_ids: Vec<String>,
    pub heartbeat_ms: u64,
    pub limits: Limits,
}
impl Session {
    pub fn accept(value: Value, request: &Value) -> Result<Self> {
        validate(&value)?;
        ensure!(
            value["type"] == "session.accepted" && value["protocol"] == WIRE,
            "unexpected session reply"
        );
        ensure!(
            value["content_hash"] == request["content_hash"],
            "CONTENT_HASH_MISMATCH"
        );
        let session: Self = serde_json::from_value(value)?;
        let offered = request["capabilities"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("invalid capability offer"))?;
        ensure!(
            session
                .capabilities
                .iter()
                .all(|cap| offered.iter().any(|v| v == cap)),
            "server selected an unoffered capability"
        );
        Ok(session)
    }
    pub fn command(&self, id: &str, revision: u64, input: Value) -> Result<Value> {
        let doc = json!({"type":"player.command","protocol":WIRE,"session_id":self.session_id,"epoch":self.epoch,
            "command_id":id,"observed_revision":revision,"actor_ids":self.controlled_actor_ids,"input":input});
        validate(&doc)?;
        Ok(doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};
    #[test]
    fn official_positive_documents_and_wire_negatives() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        for file in fs::read_dir(root.join("valid")).unwrap() {
            let file = file.unwrap().path();
            let v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            validate(&v).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        }
        let index: Value =
            serde_json::from_slice(&fs::read(root.join("invalid/index.json")).unwrap()).unwrap();
        for case in index["cases"].as_array().unwrap() {
            if matches!(case["level"].as_str(), Some("schema" | "lexical")) {
                let path = case["file"].as_str().unwrap();
                let v = serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap();
                assert!(validate(&v).is_err(), "accepted {path}");
            }
        }
    }
}
