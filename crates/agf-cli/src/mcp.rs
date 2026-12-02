//! Standard Model Context Protocol (MCP 2024-11-05) JSON-RPC 2.0 stdio server (`agf mcp`).
//!
//! Runs a persistent silent headless GPU rendering session (`AgentUiSession`) with zero native
//! window popups. Enables Coding Agents (Claude Code, Cursor, Antigravity, Windsurf) to perform
//! Playwright-MCP-style semantic snapshots (`[ref=eN]` / `[ref=wN]`), real framebuffer
//! Visual-to-Code telemetry (`rge_visual_probe`), Set-of-Mark screenshots, millisecond hot-patching
//! with undo, AI mockup diffing, and AI 2D asset processing.

use agf_client::agent_session::AgentUiSession;
use anyhow::Result;
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::path::Path;

pub fn serve_stdio() -> Result<()> {
    let mut session = AgentUiSession::new();
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();

    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                });
                writeln!(stdout, "{resp}")?;
                stdout.flush()?;
                continue;
            }
        };
        let Some(resp) = handle_rpc(&mut session, &req) else {
            // Notification (no `id`) expects no response.
            continue;
        };
        writeln!(stdout, "{resp}")?;
        stdout.flush()?;
    }
    Ok(())
}

pub fn handle_rpc(session: &mut AgentUiSession, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req["method"].as_str().unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    // Notifications have no `id`
    if id.is_none() {
        return None;
    }
    let id = id.unwrap();

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {
                "tools": {}
            },
            "serverInfo": {
                "name": "rge-mcp",
                "version": env!("CARGO_PKG_VERSION")
            },
            "instructions": "RGE Headless GPU UI Engine MCP server. Call `rge_open` first to load a `.ui.json` (with optional theme/3D scene/backdrop) into the persistent silent GPU session. Use `rge_snapshot` for Playwright-style YAML + short `[ref=eN]`/`[ref=wN]`, `rge_visual_probe` for real framebuffer pixel contrast/composition/palette telemetry, `rge_patch`/`rge_undo` for millisecond hot edits, `rge_screenshot` (with optional `som: true` or `crop`) for multimodal inspection, and `rge_save` to persist changes."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            Ok(call_tool(session, name, &args))
        }
        other => Err((-32601, format!("Method not found: {other}"))),
    };

    Some(match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
        Err((code, msg)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": msg }
        }),
    })
}

fn call_tool(session: &mut AgentUiSession, name: &str, args: &Value) -> Value {
    let inline_img = args["inline_image"].as_bool().unwrap_or(false);
    let res: Result<Value> = match name {
        "rge_open" => session.open(args),
        "rge_snapshot" => session.snapshot(),
        "rge_visual_probe" => session.visual_probe(),
        "rge_screenshot" => session.screenshot(args),
        "rge_act" => session.act(args),
        "rge_patch" => session.patch(args),
        "rge_undo" => session.undo(),
        "rge_diff_mockup" => session.diff_mockup(args),
        "rge_save" => session.save(args),
        "rge_asset_9slice" => (|| {
            let src = args["source"].as_str().ok_or_else(|| anyhow::anyhow!("missing `source`"))?;
            agf_assets::ui_tools::infer_9slice(
                Path::new(src),
                args["guide_out"].as_str().map(Path::new),
            )
        })(),
        "rge_asset_slice" => (|| {
            let src = args["source"].as_str().ok_or_else(|| anyhow::anyhow!("missing `source`"))?;
            let out = args["out"].as_str().ok_or_else(|| anyhow::anyhow!("missing `out`"))?;
            agf_assets::ui_tools::slice_sheet(
                Path::new(src),
                Path::new(out),
                args["mode"].as_str().unwrap_or("components"),
                args["cols"].as_u64().map(|v| v as u32),
                args["rows"].as_u64().map(|v| v as u32),
                args["min_area"].as_u64().map(|v| v as u32).unwrap_or(32),
            )
        })(),
        "rge_theme_palette" => (|| {
            let src = args["source"].as_str().ok_or_else(|| anyhow::anyhow!("missing `source`"))?;
            agf_assets::ui_tools::extract_palette(
                Path::new(src),
                args["out"].as_str().map(Path::new),
            )
        })(),
        "rge_build_candidate" => session.build_candidate(args),
        "rge_preview" => session.preview(args),
        "rge_audio_play" => session.audio_play(args),
        "rge_world_load" => session.world_command("load_world", args),
        "rge_world_set" => session.world_command("set", args),
        "rge_world_reload" => session.world_command("reload", args),
        "rge_world_capture" => session.world_command("capture", args),
        "rge_world_status" => session.world_command("status", args),
        "rge_world_release_gpu" => session.world_command("release_gpu", args),
        other => Err(anyhow::anyhow!("unknown tool `{other}`")),
    };

    match res {
        Ok(val) => {
            let mut content = vec![json!({
                "type": "text",
                "text": serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string())
            })];
            if inline_img
                && let Some(path_str) = val["path"]
                    .as_str()
                    .or_else(|| val["heatmap"].as_str())
                && let Ok(bytes) = std::fs::read(path_str)
            {
                content.push(json!({
                    "type": "image",
                    "data": encode_base64(&bytes),
                    "mimeType": "image/png"
                }));
            }
            json!({ "content": content, "isError": false })
        }
        Err(err) => json!({
            "content": [{ "type": "text", "text": format!("ERROR: {err:#}") }],
            "isError": true
        }),
    }
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "rge_open",
            "description": "Open a declarative `.ui.json` document (plus optional theme, viewport size, 3D/2D scene snapshot, or backdrop) in the silent persistent headless GPU session.",
            "inputSchema": {
                "type": "object",
                "required": ["ui"],
                "properties": {
                    "ui": { "type": "string", "description": "Path to .ui.json file" },
                    "theme": { "type": "string", "description": "Optional override .theme.json path" },
                    "width": { "type": "number", "description": "Logical viewport width (default design_size[0])" },
                    "height": { "type": "number", "description": "Logical viewport height (default design_size[1])" },
                    "scale": { "type": "number", "description": "DPI scale factor (default 2.0)" },
                    "scene_project": { "type": "string", "description": "Optional AGF project.agf.json for <Viewport>" },
                    "scene_snapshot": { "type": "string", "description": "Optional AGF view snapshot JSON" },
                    "scene_profile": { "type": "string", "enum": ["2d", "3d"] },
                    "backdrop": { "type": "string", "description": "Optional static PNG/JPG backdrop for <Viewport>" },
                    "data": { "type": "object", "description": "Optional initial key->value bindings for bind_*" }
                }
            }
        },
        {
            "name": "rge_snapshot",
            "description": "Playwright-MCP-style compact semantic YAML tree with deterministic short refs (`[ref=eN]` for UI nodes, `[ref=wN]` for projected 3D/2D entities), source classes/bindings, and layout diagnostics.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "rge_visual_probe",
            "description": "Translate the ACTUAL GPU-rendered RGBA framebuffer into machine-readable Visual-to-Code telemetry: per-text real WCAG contrast (through blur & 3D), quadrant HUD coverage & center viewport clear %, Top-8 rendered hex palette, alignment/touch-target/offscreen audit, and 0-100 visual score.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "rge_screenshot",
            "description": "Capture the silent headless GPU framebuffer as PNG (full frame, Set-of-Mark `som: true` numbered badges, tight `crop` around a ref/node, wireframe `debug`, or multi-state `states` 2x2 Contact Sheet).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "out": { "type": "string", "description": "Optional output PNG path (defaults to session temp dir)" },
                    "som": { "type": "boolean", "description": "Overlay Set-of-Mark [eN] numbered badges for multimodal visual grounding" },
                    "crop": { "type": "string", "description": "Optional node ref (e.g. e12) or node_id to crop closely with 16px padding" },
                    "debug": { "type": "string", "description": "Debug wireframe layers: layout,overflow,9slice,hit,all" },
                    "states": { "type": "array", "items": { "type": "string" }, "description": "Render 2x2 Contact Sheet across states, e.g. ['default','hover:btn_sword','toggle:pause_modal']" },
                    "inline_image": { "type": "boolean", "description": "If true, also return base64 MCP image block inline" }
                }
            }
        },
        {
            "name": "rge_act",
            "description": "Simulate real user interaction on UI controls (`[ref=eN]`) or 3D/2D world entities (`[ref=wN]`), re-rendering and returning fired actions, pixel delta %, visual score, and updated YAML.",
            "inputSchema": {
                "type": "object",
                "required": ["op"],
                "properties": {
                    "op": { "type": "string", "enum": ["click", "hover", "type", "submit", "slider", "switch", "tab", "scroll", "escape", "wait_ms", "orbit", "zoom", "click_world"] },
                    "ref": { "type": "string", "description": "Short ref (e12 / w0) or node_id" },
                    "text": { "type": "string" },
                    "value": { "type": "number" },
                    "tab_id": { "type": "string" },
                    "delta_y": { "type": "number" },
                    "dx": { "type": "number" },
                    "dy": { "type": "number" },
                    "ms": { "type": "number" }
                }
            }
        },
        {
            "name": "rge_patch",
            "description": "Millisecond in-memory hot-patch of node style/text/visible/image, theme tokens, theme class styles, or data bindings. Automatically records Undo checkpoint and returns `pixel_delta_pct`, `score_before -> score_after`, and updated `visual_issues`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ref": { "type": "string", "description": "Target UI node ref (e.g. e12) or node_id" },
                    "style": { "type": "object", "description": "StylePatch JSON merged onto target node" },
                    "text": { "type": "string" },
                    "visible": { "type": "boolean" },
                    "disabled": { "type": "boolean" },
                    "image": { "type": "string" },
                    "tokens": { "type": "object", "description": "Theme token key->value overrides" },
                    "class_name": { "type": "string", "description": "Theme class name to patch" },
                    "class_style": { "type": "object", "description": "StylePatch merged onto theme class" },
                    "data": { "type": "object", "description": "Runtime data bindings for bind_*" }
                }
            }
        },
        {
            "name": "rge_undo",
            "description": "Instantly revert the most recent `rge_patch` and return restored visual score.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "rge_diff_mockup",
            "description": "Compare the current GPU render against an AI-generated reference mockup image, returning global match %, worst 4x3 grid regions, and optional diff heatmap PNG.",
            "inputSchema": {
                "type": "object",
                "required": ["mockup"],
                "properties": {
                    "mockup": { "type": "string", "description": "Path to reference PNG/JPG mockup" },
                    "heatmap_out": { "type": "string", "description": "Optional path to save visual diff heatmap PNG" },
                    "inline_image": { "type": "boolean" }
                }
            }
        },
        {
            "name": "rge_save",
            "description": "Atomically write the currently patched `.ui.json` (and modified `.theme.json`) back to disk.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "out_ui": { "type": "string", "description": "Optional destination .ui.json (defaults to opened path)" },
                    "out_theme": { "type": "string", "description": "Optional destination .theme.json" }
                }
            }
        },
        {
            "name": "rge_asset_9slice",
            "description": "Infer 9-slice border insets `[top, right, bottom, left]` from an AI-generated panel/frame PNG.",
            "inputSchema": {
                "type": "object",
                "required": ["source"],
                "properties": {
                    "source": { "type": "string" },
                    "guide_out": { "type": "string", "description": "Optional path to save visual 9-slice guide overlay PNG" }
                }
            }
        },
        {
            "name": "rge_asset_slice",
            "description": "Slice an AI-generated sprite/icon sheet into sub-rectangles by grid or alpha connected components.",
            "inputSchema": {
                "type": "object",
                "required": ["source", "out"],
                "properties": {
                    "source": { "type": "string" },
                    "out": { "type": "string" },
                    "mode": { "type": "string", "enum": ["grid", "components"] },
                    "cols": { "type": "integer" },
                    "rows": { "type": "integer" },
                    "min_area": { "type": "integer" }
                }
            }
        },
        {
            "name": "rge_theme_palette",
            "description": "Extract a dominant hex theme palette from an AI-generated concept image.",
            "inputSchema": {
                "type": "object",
                "required": ["source"],
                "properties": {
                    "source": { "type": "string" },
                    "out": { "type": "string", "description": "Optional path to save palette JSON" }
                }
            }
        },
        {
            "name": "rge_build_candidate",
            "description": "Build a deterministic content-addressed creative candidate (`mesh` GLB + geometry audit, `material` PBR maps, `sfx` pure-math WAV + acoustic probe, or `score` multi-stem adaptive music WAVs + probes).",
            "inputSchema": {
                "type": "object",
                "required": ["kind"],
                "properties": {
                    "kind": { "type": "string", "enum": ["mesh", "material", "sfx", "score"] },
                    "preset": { "type": "string", "description": "Built-in preset name (mesh: brazier|gothic_pillar|arcane_obelisk|dungeon_floor; material: dungeon_flagstone|hammered_bronze|obsidian_rune|charred_oak|glowing_coals|weathered_marble; sfx: coc_revolver_shot|arcane_fireball|brazier_crackle|steel_sword_clash; score: dungeon_score)" },
                    "recipe": { "type": "object", "description": "Optional custom JSON recipe IR (`agf-mesh/0.1`, `agf-mat/0.1`, `SfxRecipe`, or `ScoreRecipe`)" },
                    "param": { "type": "number", "description": "Optional scalar preset parameter (e.g. radius/height)" },
                    "seed": { "type": "integer", "description": "Deterministic PRNG seed" },
                    "size": { "type": "integer", "description": "Texture size in pixels for `material`" },
                    "out_dir": { "type": "string", "description": "Output directory for generated candidate artifacts" }
                }
            }
        },
        {
            "name": "rge_preview",
            "description": "Render an offscreen visual or acoustic contact-sheet preview for Coding Agent self-iteration (`mesh` 2x2 turntable PNG + audit, `vfx` 2x3 muted seek(t) storyboard PNG, or `audio` waveform+spectrogram PNG + LUFS/clip/seam probe).",
            "inputSchema": {
                "type": "object",
                "required": ["kind"],
                "properties": {
                    "kind": { "type": "string", "enum": ["mesh", "vfx", "audio"] },
                    "preset": { "type": "string", "description": "Preset name (mesh: brazier|gothic_pillar|arcane_obelisk|dungeon_floor; vfx: arcane_fireball|coc_gunshot|brazier_flame; audio: dungeon_score|coc_revolver_shot|arcane_fireball|brazier_crackle|steel_sword_clash)" },
                    "recipe": { "type": "object", "description": "Optional custom recipe IR" },
                    "param": { "type": "number" },
                    "seed": { "type": "integer" },
                    "out": { "type": "string", "description": "Destination PNG path" },
                    "scene_project": { "type": "string", "description": "Optional project.agf.json for `vfx` storyboard" },
                    "scene_snapshot": { "type": "string", "description": "Optional snapshot JSON for `vfx` storyboard" }
                }
            }
        },
        {
            "name": "rge_audio_play",
            "description": "Audition a synthesized pure-math preset or WAV file through the live adaptive audio engine for human listening.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "preset": { "type": "string", "description": "Built-in audio preset (coc_revolver_shot|arcane_fireball|brazier_crackle|steel_sword_clash|dungeon_score)" },
                    "path": { "type": "string", "description": "Optional path to a WAV file on disk" },
                    "seed": { "type": "integer" }
                }
            }
        },
        {
            "name": "rge_world_load",
            "description": "Load an agf-world/0.1 file into the resident world session (CPU-only; releases GPU ticket on idle).",
            "inputSchema": {
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "description": "Path to .world.json" },
                    "tod": { "type": "string", "description": "Optional time-of-day override (day|golden|dawn)" },
                    "samples": { "type": "integer", "description": "MSAA sample count (1 or 4)" },
                    "shader_dir": { "type": "string", "description": "Optional WGSL directory for shader-hot builds" }
                }
            }
        },
        {
            "name": "rge_world_set",
            "description": "Apply a tiered hot edit to the resident world: camera only, material uniform update, lighting/sky/water/clouds uniform update, incremental scatter layer rebuild, or terrain-cached rebuild.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Dot/bracket JSON path (e.g. sky.sun_elevation_deg, cameras.hero_castle.fov_deg, scatter.pines.density_per_ha)" },
                    "value": { "description": "New JSON value for `path`" },
                    "patch": { "type": "object", "description": "RFC 7396 merge patch on world JSON" },
                    "material": { "type": "object", "description": "Direct material uniform edit ({object, part?, base?, base_rgb?, roughness?, metallic?, emissive?, ...})" },
                    "camera": { "type": "object", "description": "Named camera update ({name, eye?, target?, fov_deg?, ...})" },
                    "edits": { "type": "array", "description": "Batch of set edits" },
                    "flush_gpu": { "type": "boolean", "description": "Flush material uniforms immediately if renderer is resident" }
                }
            }
        },
        {
            "name": "rge_world_reload",
            "description": "Reload edited world JSON from disk (tiered) and/or hot-reload changed WGSL shaders (naga-validated; old pipelines kept on error).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "world": { "type": "boolean", "description": "Reload world file from disk (default true)" },
                    "shaders": { "type": "boolean", "description": "Check and hot-reload changed WGSL shaders (default true)" },
                    "force_shaders": { "type": "boolean", "description": "Force validate/rebuild all shader units" }
                }
            }
        },
        {
            "name": "rge_world_capture",
            "description": "Capture a frame from the resident world session (acquires GPU ticket only during render+readback, releases before saving).",
            "inputSchema": {
                "type": "object",
                "required": ["out"],
                "properties": {
                    "out": { "type": "string", "description": "Destination .png or .jpg path" },
                    "camera": { "type": "string", "description": "Named camera from the loaded world (defaults to first)" },
                    "size": { "type": "array", "items": { "type": "integer" }, "description": "[width, height], default [1920, 1080]" },
                    "samples": { "type": "integer", "description": "MSAA sample count (1 or 4)" },
                    "time_s": { "type": "number", "description": "Animation time in seconds (default 4.0)" },
                    "warmup": { "type": "integer", "description": "Warm-up frames before capture" },
                    "grade": { "type": "boolean" },
                    "check_shaders": { "type": "boolean", "description": "Auto hot-reload changed WGSL before drawing (default true)" }
                }
            }
        },
        {
            "name": "rge_world_status",
            "description": "Inspect the resident world session state (loaded world, cameras, pipeline generation, GPU ticket state).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "rge_world_release_gpu",
            "description": "Release the resident renderer VRAM and ensure no GPU ticket is held.",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_jsonrpc_handshake_and_headless_self_iteration_loop() -> Result<()> {
        let mut sess = AgentUiSession::new();
        let init = handle_rpc(
            &mut sess,
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "rge-mcp");

        let list = handle_rpc(
            &mut sess,
            &json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
        )
        .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "rge_visual_probe"));
        assert!(tools.iter().any(|t| t["name"] == "rge_patch"));

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let ui = root.join("examples/ui-showcase/tactical.ui.json");
        let project = root.join("examples/archive-room/project.agf.json");
        let snap_path = root.join("examples/archive-room/initial-view.json");

        let opened = handle_rpc(
            &mut sess,
            &json!({
                "jsonrpc":"2.0","id":3,"method":"tools/call",
                "params":{
                    "name":"rge_open",
                    "arguments":{
                        "ui": ui.to_str().unwrap(),
                        "scene_project": project.to_str().unwrap(),
                        "scene_snapshot": snap_path.to_str().unwrap(),
                        "scale": 1.0
                    }
                }
            }),
        )
        .unwrap();
        assert_eq!(opened["result"]["isError"], false);
        let open_payload: Value =
            serde_json::from_str(opened["result"]["content"][0]["text"].as_str().unwrap())?;
        assert!(open_payload["yaml"].as_str().unwrap().contains("[ref=w0]"));

        // Run real GPU visual probe & verify structured metrics returned
        let probe_rpc = handle_rpc(
            &mut sess,
            &json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"rge_visual_probe","arguments":{}}}),
        )
        .unwrap();
        assert_eq!(probe_rpc["result"]["isError"], false);
        let probe: Value =
            serde_json::from_str(probe_rpc["result"]["content"][0]["text"].as_str().unwrap())?;
        assert!(probe["overall_score"].as_f64().unwrap() > 0.0);
        assert!(!probe["rendered_palette"].as_array().unwrap().is_empty());
        assert!(!probe["text_readability"].as_array().unwrap().is_empty());

        // Verify creative pipeline tools are advertised and functional over JSON-RPC
        assert!(tools.iter().any(|t| t["name"] == "rge_build_candidate"));
        assert!(tools.iter().any(|t| t["name"] == "rge_preview"));
        assert!(tools.iter().any(|t| t["name"] == "rge_audio_play"));

        let tmp_dir = std::env::temp_dir().join("rge-mcp-creative-test");
        let mesh_rpc = handle_rpc(
            &mut sess,
            &json!({
                "jsonrpc":"2.0","id":5,"method":"tools/call",
                "params":{
                    "name":"rge_build_candidate",
                    "arguments":{"kind":"mesh","preset":"brazier","out_dir": tmp_dir.to_str().unwrap()}
                }
            }),
        )
        .unwrap();
        assert_eq!(mesh_rpc["result"]["isError"], false);
        let mesh_payload: Value =
            serde_json::from_str(mesh_rpc["result"]["content"][0]["text"].as_str().unwrap())?;
        assert_eq!(mesh_payload["ok"], true);
        assert!(mesh_payload["candidate"]["triangles"].as_u64().unwrap() > 100);
        assert_eq!(mesh_payload["candidate"]["audit"]["valid"], true);

        let audio_preview_path = tmp_dir.join("gunshot_spec.png");
        let audio_rpc = handle_rpc(
            &mut sess,
            &json!({
                "jsonrpc":"2.0","id":6,"method":"tools/call",
                "params":{
                    "name":"rge_preview",
                    "arguments":{
                        "kind":"audio",
                        "preset":"coc_revolver_shot",
                        "out": audio_preview_path.to_str().unwrap()
                    }
                }
            }),
        )
        .unwrap();
        assert_eq!(audio_rpc["result"]["isError"], false);
        assert!(audio_preview_path.exists());
        let _ = std::fs::remove_dir_all(&tmp_dir);
        Ok(())
    }
}
